// "Generic": a catalog model that runs on our own model instead of the vendor's (a fit in model-params, or a stand-in in
// model-equiv). The tag shows in the parts list, the part panel and the pinned live card, with the stored fit error.
// The live view of every app runs it. Simulate runs it in the browser only, the desktop app simulates the vendor model.
// No tag: a vendor .model card mapped one to one (class `exact`), which runs with ngspice's own equations.
//
// What the stored figures mean (docs/MODELS.md, live-cover):
// - `fit_err` of a fit: relative error per measurement, the largest is shown;
// - `err` of a stand-in: relative. A logic block stores 0 for "same truth table", so it shows no figure;
// - `dev.worst` counts verification tolerances, not a relative error: never shown as one;
// - an N-port without a function only loads the pins and stores 0: it shows "Loads pins only", never an error of 0.
import { signal } from '@preact/signals';
import { ensureFits, fitAny, fitsReady, onFitsLoaded, type Fit } from './fits';
import { ensureEquivs, equivOf, equivsReady, onEquivsLoaded, type EquivRec, type PartEquiv } from './equivs';
import { resolveModelIdNow } from './aliases';

/** fit: with an error figure when one is stored. logic: a block checked by truth table. pins: loads the pins, no function. */
export interface Generic { kind: 'fit' | 'logic' | 'pins'; err?: number; pspice?: boolean }

const LOGIC = new Set(['gate', 'not', 'and', 'or', 'nand', 'nor', 'xor', 'dff', 'counter4', 'tri', 'timer', 'timer555']);
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && v >= 0;

export function genericOfFit(f: Fit | undefined): Generic | null {
  if (!f || f.class !== 'approx' || !f.type) return null;
  const errs = Object.values(f.fit_err ?? {}).filter(finite);
  return { kind: 'fit', ...(errs.length ? { err: Math.max(...errs) } : {}), ...(f.sim === 'pspice' ? { pspice: true } : {}) };
}

export function genericOfEquiv(r: EquivRec | undefined): Generic | null {
  const e = r?.equiv as (EquivRec['equiv'] & Record<string, unknown>) | undefined;
  if (!r || !e?.type) return null;
  if (e.type === 'nport' && !['table', 'function', 'outputs', 'func'].some(k => k in e || k in (e.p ?? {}))) return { kind: 'pins' };
  if (LOGIC.has(e.type) || (e.units?.length && e.units.every(u => LOGIC.has(u.type)))) return { kind: 'logic' };
  return { kind: 'fit', ...(finite(r.err) ? { err: r.err } : {}) };
}

/** "0.7 %", "12 %", "< 0.1 %", "> 999 %". */
export function errText(err: number): string {
  const p = err * 100;
  return p < 0.1 ? '< 0.1 %' : p < 9.95 ? `${p.toFixed(1)} %` : p <= 999 ? `${Math.round(p)} %` : '> 999 %';
}

export const genericLabel = (g: Generic): string => (g.kind === 'pins' ? 'Loads pins only' : g.err === undefined ? 'Generic' : `Generic ${errText(g.err)}`);

/** `desktop`: the desktop app, whose Simulate keeps the vendor model. `noPspice`: that model needs PSpice, which is not here. */
export function genericTip(g: Generic, desktop: boolean, noPspice = false): string {
  const sim = desktop ? (noPspice ? 'The vendor model needs PSpice.' : 'Simulate runs the vendor model.') : 'The desktop app simulates the vendor model.';
  if (g.kind === 'pins') return `${desktop ? 'The live view' : 'This app'} only loads its pins. ${sim}`;
  const what = g.kind === 'logic' ? 'our generic logic, same truth table' : `our generic model, ${g.err === undefined ? 'error not measured' : `fit error ${errText(g.err)}`}`;
  return `${desktop ? 'Live view runs' : 'Live view and Simulate run'} ${what}. ${sim}`;
}

/* ------------------------------------------------------------ which models and parts */
/** Goes up when more fits or stand-ins have arrived, so a drawn tag redraws. */
export const genericSeen = signal(0);
const bump = () => { genericSeen.value = genericSeen.peek() + 1; };
let watching = false;
const asked = new Set<string>();
/** Ask once for a kind's records. A tag never retries a failed read: placing or opening the model does. */
function want(kind: string, equivs: boolean) {
  if (!watching) { watching = true; onFitsLoaded(bump); onEquivsLoaded(bump); }
  const key = (equivs ? 'e:' : 'f:') + kind;
  if (asked.has(key)) return;
  asked.add(key);
  void (equivs ? ensureEquivs(kind) : ensureFits(kind));
}

/** The generic model a catalog row runs on. Null: none, or not known yet (the records load on the first ask). */
export function genericOfModel(m: { id?: string; kind: string; card?: string; dialect?: string; pspice?: boolean }): Generic | null {
  void genericSeen.value;
  if (!m.id || m.dialect === 'BSPART') return null;
  if (!fitsReady(m.kind)) { want(m.kind, false); return null; }
  const f = fitAny(m);
  let g = genericOfFit(f);
  if (!g && f?.class !== 'exact' && m.card === 'subckt') {
    if (!equivsReady(m.kind)) { want(m.kind, true); return null; }
    g = genericOfEquiv(equivOf(m));
  }
  return g && m.pspice ? { ...g, pspice: true } : g;
}

/** The same for a placed part. `kinds`: the catalog kinds of its type. A part whose values differ from the fit keeps the
 *  tag and loses the figure, which belongs to the fit. An edited copy of the model has no stored figure either. */
export function genericOfPart(p: { type: string; p?: Record<string, unknown> }, kinds: string[]): Generic | null {
  void genericSeen.value;
  const q = p.p ?? {};
  if (typeof q.modelId !== 'string' || !q.modelId) return null;
  const edited = typeof q.modelText === 'string' && q.modelText.trim() !== '';
  const bare = (g: Generic | null): Generic | null => (g && edited ? { kind: g.kind, ...(g.pspice ? { pspice: true } : {}) } : g);
  if (p.type === 'subckt') {
    const e = q.equiv as PartEquiv | undefined;
    return e && typeof e === 'object' ? bare(genericOfEquiv({ equiv: e, err: e.err } as EquivRec)) : null;
  }
  const id = resolveModelIdNow(q.modelId);
  for (const kind of kinds) {
    if (!fitsReady(kind)) { want(kind, false); continue; }
    const f = fitAny({ kind, id });
    if (!f || f.type !== p.type) continue;
    const g = genericOfFit(f);
    const same = Object.entries(f.params).every(([k, v]) => q[k] === v);
    return bare(g && !same ? { kind: g.kind, ...(g.pspice ? { pspice: true } : {}) } : g);
  }
  return null;
}
