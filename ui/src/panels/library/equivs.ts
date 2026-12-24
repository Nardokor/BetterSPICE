// Live-view equivalents of vendor subcircuits (ui/public/catalog/model-equiv/<kind>[-n].json, written by
// `bspice models equiv`, see docs/MODELS.md). A vendor `.subckt` with no model-params fit is a generic IC box whose pins the
// live view leaves open; with an equivalent, the engine runs one of its own parts in its place (a capacitor with ESR / ESL,
// an inductor with DCR / Cp / Rp, a resistor, a diode) fitted to the vendor model's impedance or I-V curve. The equivalent is
// stored on the placed part as `p.equiv` ({type, variant?, p, pins?, approx, err, how}); Simulate keeps running the vendor
// model (the engine's accurate path ignores `equiv`). Placing a model from the library attaches it, and a circuit that is
// opened (or a part an agent adds) with a `modelId` and no `equiv` gets it from the catalog (watchEquivs.ts).
//
// The loaders touch fetch / import.meta only when called, and the file imports nothing, so
// `node --test ui/tests/equiv.test.mjs` runs the helpers.
/** One engine part of a `multi` equivalent (a package of several flip-flops or latches): its own pin map into the subcircuit's pins. */
export interface EquivUnit { type: string; variant?: string; p: Record<string, number | string>; pins: number[] }

/** One record of model-equiv/<kind>.json. `equiv.pins[k]` = the subcircuit pin that feeds pin k of the engine part. */
export interface EquivRec {
  /** `nodes`: internal nodes of a `multi` network package (a unit pin n + k of an n-pin box is internal node k) */
  equiv: { type: string; variant?: string; p: Record<string, number>; pins?: number[]; units?: EquivUnit[]; nodes?: number };
  /** fit error: RMS of |ln(Zmodel / Zvendor)| over `band` for passives, worst relative current error for diodes */
  err?: number; max?: number; band?: [number, number];
  /** the sentence the live view shows ("capacitor 100 nF, ESR 30 mΩ, ..., impedance fit within 3 % (100 Hz to 5 MHz)") */
  how?: string;
  /** pins the part's symbol leaves out and the part needs (neededPins.ts): it is drawn with all its pins */
  needs?: [index: number, name: string][];
}

/** What is stored on the part as `p.equiv`: the engine's equivalent plus the marks the live view reports it by. */
export interface PartEquiv {
  type: string; variant?: string; p: Record<string, number>; pins?: number[]; units?: EquivUnit[]; nodes?: number;
  approx: true; err?: number; how?: string;
}

export function partEquiv(rec: EquivRec): PartEquiv {
  const e = rec.equiv;
  const out: PartEquiv = { type: e.type, p: { ...e.p }, approx: true };
  if (e.variant) out.variant = e.variant;
  if (e.pins) out.pins = [...e.pins];
  if (e.units) out.units = e.units.map((u) => ({ ...u, p: { ...u.p }, pins: [...u.pins] }));
  if (typeof e.nodes === 'number' && e.nodes > 0) out.nodes = e.nodes;
  if (typeof rec.err === 'number') out.err = rec.err;
  if (rec.how) out.how = rec.how;
  return out;
}

/** The parameters that make a placed `subckt` box run as its equivalent: the box's own pins in the vendor header order
 *  (the order `equiv.pins` indexes; `pinout` = icPinout(m.pins)), the part number as title, and `p.equiv`. */
export function equivPlacement(m: { mpn: string }, pinout: string, rec: EquivRec): Record<string, unknown> {
  return { pinout, title: m.mpn, equiv: partEquiv(rec) };
}

export interface EquivPart { id: string; type: string; p?: Record<string, unknown> }

/** A vendor subcircuit part (catalog `modelId`) that has no `equiv` yet. */
export function needsEquiv(p: EquivPart): boolean {
  const id = p.p?.modelId;
  return p.type === 'subckt' && typeof id === 'string' && id !== '' && p.p?.equiv === undefined;
}

/** `set` ops that attach the catalog's equivalent to every part that needs one and has one (`lookup(modelId)`). */
export function equivOps(parts: EquivPart[], lookup: (modelId: string) => EquivRec | undefined): { op: 'set'; id: string; key: 'equiv'; value: PartEquiv }[] {
  const ops: { op: 'set'; id: string; key: 'equiv'; value: PartEquiv }[] = [];
  for (const p of parts) {
    if (!needsEquiv(p)) continue;
    const rec = lookup(String(p.p!.modelId));
    if (rec?.equiv?.type) ops.push({ op: 'set', id: p.id, key: 'equiv', value: partEquiv(rec) });
  }
  return ops;
}

/** Whether the equivalent stored on a part (`p.equiv`) still is the catalog's: 'same', 'changed' (the catalog refitted
 *  it, or a duplicate id now resolves to another record) or 'gone' (the catalog has none for the id any more: the fit
 *  was rejected, or the part was dropped). Only what the live view runs is compared (type, variant, values, pin map,
 *  units), not the sentence or the error. */
export function equivState(stored: unknown, rec: EquivRec | undefined): 'same' | 'changed' | 'gone' {
  if (!rec?.equiv?.type) return 'gone';
  const key = (e: any) => JSON.stringify([e?.type, e?.variant ?? null, sortedP(e?.p), e?.pins ?? null, (e?.units ?? null)?.map?.((u: EquivUnit) => [u.type, u.variant ?? null, sortedP(u.p), u.pins]), e?.nodes ?? 0]);
  return key(stored) === key(partEquiv(rec)) ? 'same' : 'changed';
}
const sortedP = (p: unknown) => Object.entries((p ?? {}) as Record<string, unknown>).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));

/** The vendor subcircuit parts of a document (and its sheets) that carry an equivalent the catalog no longer holds:
 *  `{id, sheet, state}` for each. `lookup` = the catalog's record for a model id. */
export function staleEquivs(d: { parts: EquivPart[]; sheets?: { name?: string; doc?: unknown }[] }, lookup: (modelId: string) => EquivRec | undefined, sheet = ''): { id: string; sheet: string; state: 'changed' | 'gone' }[] {
  const out: { id: string; sheet: string; state: 'changed' | 'gone' }[] = [];
  for (const p of d.parts) {
    const id = p.p?.modelId;
    if (p.type !== 'subckt' || typeof id !== 'string' || id === '' || p.p?.equiv === undefined || p.p.equiv === null) continue;
    const st = equivState(p.p.equiv, lookup(id));
    if (st !== 'same') out.push({ id: p.id, sheet, state: st });
  }
  for (const sh of d.sheets ?? []) {
    if (sh.doc && typeof sh.doc === 'object') out.push(...staleEquivs(sh.doc as { parts: EquivPart[]; sheets?: { name?: string; doc?: unknown }[] }, lookup, sheet ? `${sheet} / ${sh.name ?? ''}` : (sh.name ?? '')));
  }
  return out;
}

/** The record of catalog id `id`; an old id (a duplicate the model audit dropped) is looked up again as its keeper
 *  (`keeper` = aliases.ts resolveAlias bound to aliases.json). Own properties only. */
export function lookupIn(all: Record<string, EquivRec>, id: string, keeper: (id: string) => string = x => x): EquivRec | undefined {
  const own = (k: string) => (Object.prototype.hasOwnProperty.call(all, k) ? all[k] : undefined);
  return own(id) ?? own(keeper(id));
}

/* ------------------------------------------------------------ loading */
const base = () => (import.meta.env.BASE_URL || '/').replace(/\/?$/, '/');
const byKind = new Map<string, Record<string, EquivRec>>();
const loading = new Map<string, Promise<Record<string, EquivRec>>>();
let everything: Promise<Record<string, EquivRec>> | null = null;
let listeners: (() => void)[] = [];
/** Called when another kind's equivalents have arrived (the model dialog redraws its "Live view" row). */
export function onEquivsLoaded(f: () => void): () => void { listeners.push(f); return () => { listeners = listeners.filter(x => x !== f); }; }

/** The file as JSON; `json` is null when it does not exist (404, or the dev server's HTML page for it), and `failed` is
 *  set when it could not be read (no network, a 5xx, a cut-off body): a failed read is retried, a missing file is not. */
async function fetchJson(name: string): Promise<{ json: any | null; failed: boolean }> {
  try {
    const r = await fetch(base() + 'catalog/model-equiv/' + name);
    if (r.status >= 500) return { json: null, failed: true };
    if (!r.ok || !(r.headers.get('content-type') ?? '').includes('json')) return { json: null, failed: false };
    return { json: await r.json(), failed: false };
  } catch { return { json: null, failed: true }; }
}

/** A kind whose files failed to read is asked for again after this long (every keystroke of a search would otherwise
 *  fetch it again), and not cached as "none": it used to stay empty until the page was reloaded. */
const RETRY_AFTER_MS = 10_000;
const failedAt = new Map<string, number>();
const partial = new Map<string, Record<string, EquivRec>>();

/** Load the equivalents of a catalog kind (one file, or shards <kind>-1..n.json). {} when there are none. A read that
 *  failed is not remembered: the next call after a few seconds tries again. */
export function ensureEquivs(kind: string): Promise<Record<string, EquivRec>> {
  const have = byKind.get(kind);
  if (have) return Promise.resolve(have);
  let p = loading.get(kind);
  if (!p) {
    const t = failedAt.get(kind);
    if (t !== undefined && Date.now() - t < RETRY_AFTER_MS) return Promise.resolve(partial.get(kind) ?? {});
    p = (async () => {
      const out: Record<string, EquivRec> = {};
      let failed = false;
      const get = async (name: string) => { const r = await fetchJson(name); failed ||= r.failed; return r.json; };
      let first = await get(`${kind}.json`);
      if (!first) first = await get(`${kind}-1.json`);
      if (first?.models) Object.assign(out, first.models);
      const parts = typeof first?.parts === 'number' ? first.parts : 1;
      for (let i = 2; i <= parts; i++) { const j = await get(`${kind}-${i}.json`); if (j?.models) Object.assign(out, j.models); }
      loading.delete(kind);
      if (failed) { failedAt.set(kind, Date.now()); partial.set(kind, out); }
      else { failedAt.delete(kind); partial.delete(kind); byKind.set(kind, out); }
      listeners.forEach(f => f());
      return out;
    })();
    loading.set(kind, p);
  }
  return p;
}

/** True once the equivalents of a kind are loaded (so a missing one really means "none"). */
export const equivsReady = (kind: string) => byKind.has(kind);

/** The stored equivalent of a catalog model, if its kind is loaded. */
export function equivOf(m: { kind: string; id?: string }): EquivRec | undefined {
  const all = m.id ? byKind.get(m.kind) : undefined;
  return all && m.id && Object.prototype.hasOwnProperty.call(all, m.id) ? all[m.id] : undefined;
}

/** Load the model's kind first, then equivOf. */
export async function loadEquiv(m: { kind: string; id?: string }): Promise<EquivRec | undefined> {
  if (!m.id) return undefined;
  await ensureEquivs(m.kind);
  return equivOf(m);
}

/** Every kind's equivalents in one map (model-equiv/index.json lists the kinds), for a part that stores only its
 *  `modelId`. Fetched once; {} when the catalog has no model-equiv folder. */
/** After `ensureAllEquivs` has answered: every kind was read (false: its answer lacks some, and the next call asks again). */
export const allEquivsRead = () => everything !== null;

export function ensureAllEquivs(): Promise<Record<string, EquivRec>> {
  return (everything ??= (async () => {
    const idx = await fetchJson('index.json');
    const out: Record<string, EquivRec> = {};
    const kinds = Object.keys(idx.json?.kinds ?? {});
    for (const k of kinds) Object.assign(out, await ensureEquivs(k));
    // an index or a kind that could not be read: ask again on the next call instead of keeping this answer
    if (idx.failed || kinds.some(k => !byKind.has(k))) everything = null;
    return out;
  })());
}
