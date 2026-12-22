// Live-view parameters fitted or mapped per catalog model (ui/public/catalog/model-params/<kind>[-n].json, written by
// `bspice models validate`, see docs/MODELS.md). Loaded lazily per catalog kind and cached; placing or assigning a
// catalog model merges them into the part so the live engine runs the vendor model's behaviour, not the generic defaults.
import { CATALOG } from '@/editor/symbols/index';
import type { Model } from './catalog';

export interface Fit {
  /** engine device type ('' for accurate-only) and symbol variant */
  type: string; variant?: string;
  /** numeric engine parameters */
  params: Record<string, number>;
  class: 'exact' | 'approx' | 'accurate-only';
  /** pinmap[k] = subcircuit pin for our pin k (Simulate wires the vendor subcircuit with it) */
  pinmap?: number[];
  note?: string;
  /** relative error of the fit per measurement */
  fit_err?: Record<string, number>;
  /** 'pspice': fitted from PSpice runs (an encrypted model) */
  sim?: string;
}

const fits = new Map<string, Record<string, Fit>>();
const loading = new Map<string, Promise<Record<string, Fit>>>();
let listeners: (() => void)[] = [];
/** Called when another kind's fits have arrived. */
export function onFitsLoaded(f: () => void): () => void { listeners.push(f); return () => { listeners = listeners.filter(x => x !== f); }; }
const base = () => (import.meta.env.BASE_URL || '/').replace(/\/?$/, '/');

/** The file as JSON; `json` is null when it does not exist (404, or the dev server's HTML page for it), and `failed` is
 *  set when it could not be read (no network, a 5xx, a cut-off body): a failed read is retried, a missing file is not. */
async function fetchJson(name: string, dir = 'model-params'): Promise<{ json: any | null; failed: boolean }> {
  try {
    const r = await fetch(base() + 'catalog/' + dir + '/' + name);
    if (r.status >= 500) return { json: null, failed: true };
    if (!r.ok || !(r.headers.get('content-type') ?? '').includes('json')) return { json: null, failed: false };
    return { json: await r.json(), failed: false };
  } catch { return { json: null, failed: true }; }
}

/** A kind whose files failed to read is asked for again after this long (not on every call), and is not cached as
 *  "no fits": it used to stay empty, with `fitsReady` true, until the page was reloaded. */
const RETRY_AFTER_MS = 10_000;
const failedAt = new Map<string, number>();
const partial = new Map<string, Record<string, Fit>>();

/** Load the fits of a catalog kind (one file, or shards <kind>-1..n.json). Resolves to {} when there are none. A read
 *  that failed is not remembered (the result is partial, `fitsReady` stays false): a later call tries again. */
export function ensureFits(kind: string): Promise<Record<string, Fit>> {
  const have = fits.get(kind);
  if (have) return Promise.resolve(have);
  let p = loading.get(kind);
  if (!p) {
    const t = failedAt.get(kind);
    if (t !== undefined && Date.now() - t < RETRY_AFTER_MS) return Promise.resolve(partial.get(kind) ?? {});
    p = (async () => {
      const out: Record<string, Fit> = {};
      let failed = false;
      const get = async (name: string) => { const r = await fetchJson(name); failed ||= r.failed; return r.json; };
      let first = await get(`${kind}.json`);
      if (!first) first = await get(`${kind}-1.json`);
      if (first?.models) Object.assign(out, first.models);
      const parts = typeof first?.parts === 'number' ? first.parts : 1;
      for (let i = 2; i <= parts; i++) { const j = await get(`${kind}-${i}.json`); if (j?.models) Object.assign(out, j.models); }
      // entries taken out of the library as non-parts keep their fits in fragment-params/<kind>.json
      // (tools/model-index/nonparts_apply.py): a circuit saved with such a modelId gets the same live view as before.
      // Missing file: none (not a failed read). Library rows come from the catalog shards, so these list nothing.
      const frag = (await fetchJson(`${kind}.json`, 'fragment-params')).json;
      if (frag?.models) for (const [id, f] of Object.entries(frag.models)) if (!(id in out)) out[id] = f as Fit;
      for (const f of Object.values(out)) {
        // a 2-pin shunt reference (LM4040: cathode, anode) fitted as the 3-pin TL431 symbol would leave our ref pin
        // floating; the 2-pin series symbol (out, gnd) on the same pins clamps the same way in the live view
        if (f.type === 'vref' && f.variant === 'shunt' && f.pinmap?.length === 2) f.variant = 'default';
      }
      loading.delete(kind);
      if (failed) { failedAt.set(kind, Date.now()); partial.set(kind, out); }
      else { failedAt.delete(kind); partial.delete(kind); fits.set(kind, out); }
      listeners.forEach(f => f());
      return out;
    })();
    loading.set(kind, p);
  }
  return p;
}

/** True once the fits of a catalog kind are loaded (so a missing fit really means "none"). */
export const fitsReady = (kind: string) => fits.has(kind);

/** The record of a catalog model, accurate-only ones too, if its kind is loaded. */
export const fitAny = (m: { kind: string; id?: string }): Fit | undefined => (m.id ? fits.get(m.kind)?.[m.id] : undefined);

/** The usable fit of a catalog model, if its kind is loaded (accurate-only records carry no live parameters). */
export function fitOf(m: Pick<Model, 'kind'> & { id?: string }): Fit | undefined {
  const f = m.id ? fits.get(m.kind)?.[m.id] : undefined;
  return f && f.class !== 'accurate-only' && f.type && f.params ? f : undefined;
}

/** Load the model's kind first, then fitOf. */
export async function loadFit(m: Pick<Model, 'kind'> & { id?: string }): Promise<Fit | undefined> {
  if (!m.id) return undefined;
  await ensureFits(m.kind);
  return fitOf(m);
}

/** Device type and symbol variant to place a catalog model as: the fit's (a p-channel JFET listed under jfet, a power
 *  MOSFET) when the editor knows them, else the catalog's. */
export function placeAs(m: Model, f = fitOf(m)): { type: string; variant?: string } {
  const type = f && CATALOG[f.type] ? f.type : m.type;
  const variants = CATALOG[type]?.variants;
  const ok = (v?: string) => !!v && (!variants?.length || variants.some(x => x.id === v));
  // a VDMOS card is drawn as the power MOSFET (body diode); modelParams sets the engine's `vdmos` flag
  const fv = f?.variant === 'vdmos' && ok('power') ? 'power' : f?.variant;
  const variant = f?.type === type && ok(fv) ? fv : type === m.type ? m.variant : undefined;
  return { type, variant };
}
