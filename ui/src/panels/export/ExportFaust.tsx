// File -> Export Faust: the circuit as a Faust program (.dsp), from the WASM engine's exportFaust. The options are the
// ones of `bspice export-faust` and of the MCP tool export_faust: method, inputs, outputs, live controls, sample rates.
import { useEffect, useRef, useState } from 'preact/hooks';
import { closeDialog, showToast, logActivity } from '@/state/ui';
import { downloadText } from '@/shell/files';
import { faustExportDoc } from '@/state/faust';
import * as C from '@/state/circuit';
import * as D from '@/agent/desktop';
import type { BscDoc } from '@/engine/types';
import type { FaustInterface, FaustOptions, FaustProgram } from '@/engine/wasm';
import type { FaustCompiled } from '@/faust/compile';

type Method = 'auto' | 'sos' | 'dk' | 'wdf';
const RATES = [44_100, 48_000, 88_200, 96_000, 192_000];
const DEFAULT_RATES = [44_100, 48_000, 88_200, 96_000];

function Seg<T extends string>({ value, options, onChange, label, cls }: { value: T; options: [T, string][]; onChange: (v: T) => void; label: string; cls?: string }) {
  return (
    <div class={cls ? 'seg ' + cls : 'seg'} role="group" aria-label={label}>
      {options.map(([v, l]) => <button key={v} aria-pressed={value === v} onClick={() => onChange(v)}>{l}</button>)}
    </div>
  );
}

/** Checkboxes over a list of names; `title` gives each one its tooltip. */
function Checks({ label, names, on, set, title }: { label: string; names: string[]; on: string[]; set: (v: string[]) => void; title?: (n: string) => string }) {
  return (
    <div class="fx-checks" role="group" aria-label={label}>
      {names.map(n => (
        <label key={n} title={title?.(n)}>
          <input type="checkbox" checked={on.includes(n)} onChange={e => set((e.currentTarget as HTMLInputElement).checked ? [...on, n] : on.filter(x => x !== n))} />{n}
        </label>
      ))}
    </div>
  );
}

/** What Compile found: the program compiled by libfaust (src/faust, in a worker), or its error. */
type Check = { state: 'busy'; stage: string } | { state: 'ok'; r: FaustCompiled } | { state: 'err'; message: string };

function checkLine(r: FaustCompiled): string {
  const s = r.summary, n = (k: number, w: string) => `${k} ${w}${k === 1 ? '' : 's'}`;
  const sliders = s.controls.filter(c => c.kind === 'hslider' || c.kind === 'vslider' || c.kind === 'nentry').map(c => c.label);
  return `Compiles with Faust ${r.version} in ${Math.round(r.ms)} ms: ${n(s.inputs, 'input')}, ${n(s.outputs, 'output')}${sliders.length ? `, sliders ${sliders.join(', ')}` : ''}.`;
}

const same = (a: string[], b: string[]) => a.length === b.length && a.every(x => b.includes(x));

// The engine is called after its import, not in the import's .then: Vite runs the callback of
// `import(x).then(m => m.f())` inside its preload helper, which reports an error of f as a file that did not load.
async function engineInterface(doc: BscDoc): Promise<FaustInterface> {
  const m = await import('@/engine/wasm');
  return m.faustInterface(doc);
}
async function engineProgram(doc: BscDoc, opts: FaustOptions): Promise<FaustProgram> {
  const m = await import('@/engine/wasm');
  return m.exportFaustProgram(doc, opts);
}

export function ExportFaust() {
  const [{ doc, missing }] = useState(faustExportDoc);
  const [iface, setIface] = useState<FaustInterface | null>(null);
  const [method, setMethod] = useState<Method>('auto');
  const [inputs, setInputs] = useState<string[]>([]);
  const [outputs, setOutputs] = useState<string[]>([]);
  const [live, setLive] = useState<string[]>([]);
  const [rates, setRates] = useState<string[]>(DEFAULT_RATES.map(String));
  const [os, setOs] = useState<'1' | '2' | '4' | '8'>('1');
  const [opamps, setOpamps] = useState<'linear' | 'rails'>('linear');
  const [solver, setSolver] = useState<'newton' | 'table' | 'omega'>('newton');
  const [prog, setProg] = useState<FaustProgram | null>(null);
  const [err, setErr] = useState('');
  const [check, setCheck] = useState<Check | null>(null);
  const base = C.exportBase();

  useEffect(() => {
    void engineInterface(doc).then(i => {
      setIface(i);
      setInputs(i.inputs.filter(p => p.default).map(p => p.name));
      setOutputs(i.outputs.filter(p => p.default).map(p => p.name));
      setLive(i.controls.filter(k => k.live).map(k => k.part));
    }, e => setErr((e as Error).message));
  }, []);

  const liveable = iface?.controls.filter(k => k.live).map(k => k.part) ?? [];
  const hasOpamps = (iface?.opamps?.length ?? 0) > 0;
  // auto takes dk for rail-clipping op-amps, as the engine does
  const effective: 'sos' | 'dk' | 'wdf' = method === 'auto' ? (hasOpamps && opamps === 'rails' ? 'dk' : (iface?.method ?? 'sos')) : method;
  const opts = (): FaustOptions => {
    const o: FaustOptions = { method, sourceName: `${base}.bsc` };
    if (inputs.length) o.source = inputs;
    if (outputs.length) o.outputs = outputs;
    if (effective === 'wdf' && !same(live, liveable)) o.controls = live.length ? live : 'none';
    if (effective === 'dk') {
      if (!same(live, liveable)) o.controls = live.length ? live : 'none';
      if (rates.length && !same(rates, DEFAULT_RATES.map(String))) o.sr = rates.map(Number).sort((a, b) => a - b);
      if (os !== '1') o.oversample = Number(os);
      if (hasOpamps && opamps === 'rails') o.opamps = 'rails';
      if (solver !== 'newton') o.solver = solver;
    }
    return o;
  };

  useEffect(() => {
    if (!iface) return;
    let gone = false;
    void engineProgram(doc, opts()).then(
      p => { if (!gone) { setProg(p); setErr(''); setCheck(null); } },
      e => { if (!gone) { setProg(null); setErr((e as Error).message); } });
    return () => { gone = true; };
  }, [iface, method, inputs.join(), outputs.join(), live.join(), rates.join(), os, opamps, solver]);

  // closing the dialog stops its own compile in flight (not the Faust tab's)
  const compiling = useRef(false);
  useEffect(() => () => { if (compiling.current) void import('@/faust/client').then(F => F.cancelFaust()); }, []);

  // Compile: the program through libfaust in the Faust worker, loaded on the first click (proposals/faust-web)
  const compile = async () => {
    const F = await import('@/faust/client');
    if (check?.state === 'busy') { F.cancelFaust(); return; }
    if (!prog) return;
    const text = prog.text;
    setCheck({ state: 'busy', stage: 'Loading the Faust compiler…' });
    compiling.current = true;
    try {
      const r = await F.compileFaust(text, base, { onStage: s => setCheck({ state: 'busy', stage: s === 'loading' ? 'Loading the Faust compiler…' : 'Compiling…' }) });
      setCheck(c => (c?.state === 'busy' ? { state: 'ok', r } : c));
    } catch (e) {
      const fe = e as { message: string; line?: number | null; cancelled?: boolean };
      setCheck(fe.cancelled ? null : { state: 'err', message: fe.line ? `Faust compile error at line ${fe.line}: ${fe.message}` : fe.message });
    } finally { compiling.current = false; }
  };

  // Listen: the program goes to the Faust tab of the dock, which plays it (state/faust.ts, proposals/faust-web)
  const listen = async () => {
    if (!prog || !iface) return;
    const def = (ps: { name: string; default: boolean }[]) => ps.filter(p => p.default).map(p => p.name);
    const { listenTo } = await import('@/state/faust');
    await listenTo({
      doc, opts: opts(), method: prog.method, text: prog.text, base,
      inputNames: inputs.length ? inputs : def(iface.inputs),
      outputNames: outputs.length ? outputs : def(iface.outputs),
    });
    logActivity('user', `Listened to the Faust program ${base}.dsp`);
    closeDialog();
  };

  const save = async () => {
    if (!prog) return;
    const name = base + '.dsp';
    try {
      if (D.isDesktop()) { const p = await D.saveFile(prog.text, null, name, [{ name: 'Faust program', extensions: ['dsp'] }]); if (!p) return; }
      else downloadText(name, prog.text, 'text/plain');
      showToast(`Exported ${name} (method ${prog.method}${prog.controls.length ? `, sliders ${prog.controls.join(', ')}` : ''})`);
      logActivity('user', `Exported Faust program ${name}`);
      closeDialog();
    } catch (e) { showToast(`Export failed: ${(e as Error).message}`); }
  };

  const copy = async () => {
    if (!prog) return;
    try {
      if (!navigator.clipboard?.writeText) throw new Error('this window has no clipboard');
      await navigator.clipboard.writeText(prog.text);
      showToast('Copied the Faust program'); logActivity('user', 'Copied the Faust program');
    } catch (e) { showToast(`Copy failed: ${(e as Error).message}. Use Export .dsp instead.`); }
  };

  const why = (list: { name: string; why: string }[]) => (n: string) => list.find(p => p.name === n)?.why ?? '';
  const ctl = (n: string) => { const k = iface?.controls.find(c => c.part === n); return k ? `${k.kind} ${k.key}, ${k.min} to ${k.max}${k.taper ? `, ${k.taper} taper` : ''}` : ''; };

  return (
    <div class="backdrop" onMouseDown={e => { if (e.target === e.currentTarget) closeDialog(); }}>
      <div class="dlg expimg expfaust" role="dialog" aria-label="Export Faust">
        <div class="dlg-h"><h2>Export Faust</h2><span class="x">Esc to close</span></div>
        <div class="exp-b">
          <div class="exp-opts">
            <label class="exp-row" title="Linear: the small-signal response. Nonlinear: keeps diodes, transistors and pots. Wave digital: a wdmodels.lib tree for series-parallel circuits with one diode port"><span>Method</span><Seg cls="methods" label="Method" value={method} onChange={setMethod} options={[['auto', `Auto (${iface?.method ?? '…'})`], ['sos', 'Linear (sos)'], ['dk', 'Nonlinear (dk)'], ['wdf', 'Wave digital (wdf)']]} /></label>
            {iface && iface.inputs.length > 0 && <div class="exp-row"><span>Inputs</span><Checks label="Inputs" names={iface.inputs.map(p => p.name)} on={inputs} set={setInputs} title={why(iface.inputs)} /></div>}
            {iface && iface.outputs.length > 0 && <div class="exp-row"><span>Outputs</span><Checks label="Outputs" names={iface.outputs.map(p => p.name)} on={outputs} set={setOutputs} title={why(iface.outputs)} /></div>}
            {(effective === 'dk' || effective === 'wdf') && liveable.length > 0 && <div class="exp-row"><span>Sliders (live controls)</span><Checks label="Live controls" names={liveable} on={live} set={setLive} title={ctl} /></div>}
            {effective === 'dk' && <div class="exp-row"><span>Sample rates</span><Checks label="Sample rates" names={RATES.map(String)} on={rates} set={setRates} /></div>}
            {method !== 'sos' && method !== 'wdf' && hasOpamps && <label class="exp-row" title="Linear: small-signal op-amps, no clipping. Rails: the output clips at the rails"><span>Op-amps</span><Seg label="Op-amps" value={opamps} onChange={setOpamps} options={[['linear', 'Linear'], ['rails', 'Clip at the rails']]} /></label>}
            {effective === 'dk' && ((iface?.ports.length ?? 0) > 0 || opamps === 'rails') && <label class="exp-row" title="How each sample solves the port voltages. Newton: iterates. Table: a table lookup, then one Newton step. Omega: closed form for one diode port"><span>Port solver</span><Seg label="Port solver" value={solver} onChange={setSolver} options={[['newton', 'Newton'], ['table', 'Table'], ['omega', 'Omega']]} /></label>}
            {effective === 'dk' && <label class="exp-row" title="Sub-steps per sample. Fewer aliases from clipping, 24 samples of latency"><span>Oversampling</span><Seg label="Oversampling" value={os} onChange={setOs} options={[['1', 'Off'], ['2', '2×'], ['4', '4×'], ['8', '8×']]} /></label>}
            {effective === 'sos' && iface && iface.linearized.length > 0 && <p class="muted">Linearized at the operating point: {iface.linearized.join(', ')}.</p>}
            {missing.length > 0 && <p class="badtxt">Sheet{missing.length > 1 ? 's' : ''} {missing.join(', ')} not loaded, left out.</p>}
          </div>
          <div class="exp-prev fx-prev">
            {err ? <p class="badtxt">{err}</p> : prog ? <pre aria-label="Faust program">{prog.text}</pre> : <p class="muted">Exporting…</p>}
            {prog && prog.notes.length > 0 && <ul class="fx-notes">{prog.notes.map((d, i) => <li key={i}>{d.message}{d.fix ? ` ${d.fix}` : ''}</li>)}</ul>}
            {check && <p class={check.state === 'err' ? 'badtxt fx-check' : 'muted fx-check'} role="status">{check.state === 'busy' ? check.stage : check.state === 'ok' ? checkLine(check.r) : check.message}</p>}
          </div>
        </div>
        <div class="dlg-f"><span class="grow" /><button class="btn2" onClick={closeDialog}>Cancel</button><button class="btn2" disabled={!prog} onClick={() => void compile()} title="Compile the program with the Faust compiler, in the app">{check?.state === 'busy' ? 'Stop' : 'Compile'}</button><button class="btn2" disabled={!prog} onClick={() => void listen()} title="Play the program in the app, in the Faust tab of the dock">Listen</button><button class="btn2" disabled={!prog} onClick={copy}>Copy</button><button class="btn2 pri" disabled={!prog} onClick={save}>Export .dsp</button></div>
      </div>
    </div>
  );
}
