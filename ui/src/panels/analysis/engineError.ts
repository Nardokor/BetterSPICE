// Plain words for an engine failure (ngspice's log arrives as one long text with " | " between its lines): a one-line
// summary, the likely cause, what to try, and the log split into lines for the "Show full log" box.
import { eng } from '@/shell/format';

/** The Diag a failed run is worded by: its first error, not a warning listed before it (an open resistor pin's warning
 *  was the message of an operating point that failed on a current source with no DC path, HX2-6). */
export function leadDiag<T extends { severity?: string }>(ds: T[]): T | undefined {
  return ds.find(d => /^error$/i.test(d.severity ?? '')) ?? ds[0];
}

export interface ErrorDiag { code?: string; message: string; fix?: string; parts?: string[]; time?: number | null; severity?: string }

/** The engine throws "message fix" as one text. The language packs hold the two apart, so a page shows them apart: the message and the fix
 *  when one of the run's Diags says where they part (`show`: the wording the text already went through), else the text and ''. */
export function messageAndFix(said: string, diags: ErrorDiag[], show: (s: string) => string = s => s): [message: string, fix: string] {
  const d = diags.find(d => d.fix && said === show(`${d.message} ${d.fix}`));
  return d ? [show(d.message), show(d.fix!)] : [said, ''];
}

export interface EngineErrorSummary {
  /** "ngspice stopped at 2.158 ms: timestep too small near Q1" */
  summary: string;
  cause: string;
  tryThis: string;
  /** Parts the failure names (for highlighting). */
  parts: string[];
  /** The engine's log, one line per entry; null when the message is a single sentence. */
  log: string[] | null;
  /** The first error's own fix (the Diagnostics entry), when it says more than the mapping. */
  fix?: string;
  /** Simulate already re-ran with convergence aids and that failed too (W_CONVERGENCE_AIDS error). */
  retried?: string;
}

/** The part an ngspice name points at: `q1`, `qm_q1-instance q1`, `node "xu1.57"`, `d.xu1.d.xe_n.d1`. The exporter
 *  names an element by the part id, or a letter + the id (bs_engine::export::elem); same rule as the Rust side
 *  (bs_models::accurate::part_of_ngspice_name). */
export function partOfNgspiceName(name: string, partIds: string[]): string | null {
  let n = name.replace(/["\\]/g, '').trim().toUpperCase();
  n = n.replace(/^NODE\s+/, '');
  const inst = n.split('-INSTANCE ');
  n = inst[inst.length - 1].trim();
  const clean = (id: string) => id.toUpperCase().replace(/[^A-Z0-9_]/g, '_');
  const ids = partIds.map(id => [id, clean(id)] as const);
  for (const seg of n.split('.').filter(s => s.length > 1)) {
    const exact = ids.find(([, k]) => k === seg);
    if (exact) return exact[0];
    const pre = ids.find(([, k]) => seg.length === k.length + 1 && /^[A-Z]/.test(seg) && seg.slice(1) === k);
    if (pre) return pre[0];
  }
  return null;
}

/** Words for a node / element ngspice names that is not a part: an unnamed net N_x_y as `N@x,y` (the caller's
 *  prettyNetText turns that into "net R1 pin 2"), a named one as written. */
function netWords(name: string): string {
  const n = name.replace(/["\\]/g, '').trim().replace(/^node\s+/i, '');
  const m = /^n_(-?\d+)_(-?\d+)$/i.exec(n);
  return m ? `net N@${m[1]},${m[2]}` : `node ${n}`;
}

const near = (who: string | undefined, partIds: string[]) => {
  if (!who) return { text: '', parts: [] as string[] };
  const p = partOfNgspiceName(who, partIds);
  return p ? { text: ` near ${p}`, parts: [p] } : { text: ` near ${netWords(who)}`, parts: [] };
};

interface Rule {
  test: RegExp;
  make: (m: RegExpExecArray, partIds: string[], d?: ErrorDiag) => { summary: string; parts: string[] };
  cause: string;
  tryThis: string;
}

/** Common ngspice failures (docs: manual, "Fix it" > Simulate). First match wins. */
export const NGSPICE_FAILURES: Rule[] = [
  {
    test: /timestep too small;?\s*time\s*=\s*([-+0-9.eE]+)(?:,\s*timestep\s*=\s*[-+0-9.eE]+)?(?::\s*trouble with ([^|]+))?/i,
    make: (m, ids, d) => {
      const t = d?.time ?? Number(m[1]);
      const w = near(m[2]?.trim(), ids);
      return { summary: `ngspice stopped at ${isFinite(t) ? eng(t, 's', 4) : 'an early time'}: timestep too small${w.text}`, parts: d?.parts?.length ? d.parts : w.parts };
    },
    cause: 'Something there changes faster than the solver can follow: a hard switching edge, an op-amp leaving saturation or a supply outside a part\'s rating.',
    tryThis: 'In Setup (F6), lower the maximum step about ten times and set Integration method to Gear. Check the supplies against the parts\' ratings.',
  },
  {
    test: /singular matrix:?\s*check nodes?\s+([^\s|]+)(?:\s+and\s+([^\s|]+))?/i,
    make: (m, ids) => {
      const w = near(m[1], ids);
      return { summary: `ngspice could not solve the circuit: singular matrix${w.text.replace(' near ', ' at ')}`, parts: w.parts };
    },
    cause: 'A node has no DC path to ground, or voltage sources and inductors form a loop.',
    tryThis: 'Connect the node, or add a 1 GΩ resistor from it to ground. Check the pin map of vendor-model parts.',
  },
  {
    test: /(no convergence in [^|]*|iteration limit reached|operating point could not be simulated|transient op failed|gmin stepping failed[^]*source stepping failed)/i,
    make: () => ({ summary: 'ngspice found no DC operating point', parts: [] }),
    cause: 'ngspice cannot reach a DC solution from 0 V: a latch, a supply out of range or an open pin.',
    tryThis: 'For a transient, set Start from initial conditions to yes in Setup (F6). Check the supplies and the pin map of vendor models.',
  },
  {
    test: /(unable to find definition of model|could not find a valid modelname|unknown subckt|unknown model|subcircuit\s+\S+\s+not found|no such subcircuit|cannot find model)\s*:?\s*([^|]*)/i,
    make: (m, ids) => {
      // "unknown subckt: xu1 a b c NOSUCH" quotes the instance line: the model is its last word, the part its first
      const words = (m[2] ?? '').trim().split(/\s+/).filter(Boolean);
      const line = /unknown subckt/i.test(m[1]);
      const name = (line ? words[words.length - 1] : words[0])?.replace(/[^\w.+-]/g, '');
      const part = line && words[0] ? partOfNgspiceName(words[0], ids) : null;
      return { summary: `ngspice could not find model ${name || 'a model the netlist uses'}${part ? ` (used by ${part})` : ''}`, parts: part ? [part] : [] };
    },
    cause: 'The netlist uses a model or subcircuit that is not defined.',
    tryThis: 'Assign the model again, or check that its .lib file defines that name.',
  },
  {
    test: /(Error on line [^|]*|unknown parameter[^|]*|syntax error[^|]*)/i,
    make: m => ({ summary: `ngspice rejected the netlist: ${m[1].trim().slice(0, 120)}`, parts: [] }),
    cause: 'A vendor model uses syntax ngspice does not read, even after the BetterSPICE conversion.',
    tryThis: 'Pick another model of the same part, or report the model file.',
  },
];

/** Summary of a failed run. `message` is the error text (the first Diag's message); `diags` the run's Diags, when
 *  known (the part and time fields of the first, the convergence-aids note). Null when the message is not an
 *  ngspice failure and is short enough to show as it is. */
export function summarizeEngineError(message: string, partIds: string[], diags: ErrorDiag[] = []): EngineErrorSummary | null {
  const ng = /ngspice/i.test(message);
  const lines = message.split(/\s+\|\s+/).map(s => s.trim()).filter(Boolean);
  const first = diags.find(d => d.message === message) ?? diags[0];
  const retried = diags.find(d => d.code === 'W_CONVERGENCE_AIDS' && String(d.severity ?? '').toLowerCase() === 'error')?.message;
  for (const r of NGSPICE_FAILURES) {
    const m = r.test.exec(message);
    if (!m) continue;
    const { summary, parts } = r.make(m, partIds, first);
    return { summary, cause: r.cause, tryThis: r.tryThis, parts, log: lines.length > 1 ? lines : null, fix: first?.fix && !/^See the message/.test(first.fix) ? first.fix : undefined, retried };
  }
  if (!ng && lines.length <= 1 && message.length <= 300) return null;
  const head = (lines[0] ?? message).replace(/^ngspice \(accurate mode\) failed:\s*/i, '');
  return {
    summary: ng ? `ngspice failed: ${head.slice(0, 160)}${head.length > 160 ? '…' : ''}` : head.slice(0, 200) + (head.length > 200 ? '…' : ''),
    cause: ng ? 'ngspice stopped with an unknown message. See the full log.' : '',
    tryThis: ng ? 'Check the parts the log names, then the step and method in Setup (F6).' : '',
    parts: first?.parts ?? [],
    log: lines.length > 1 || message.length > 300 ? lines : null,
    fix: first?.fix && !/^See the message/.test(first.fix) ? first.fix : undefined,
    retried,
  };
}
