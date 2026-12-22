// Model catalog: loaded from ui/public/catalog/models.json (AG5) with a bundled sample as fallback.
import { cleanPins } from './pinclean';
import { originOf } from './origin';
import { pspiceAvailable, pspiceSteps } from '@/agent/desktop-shell';
import { isDesktop } from '@/agent/desktop';
import { signal, computed } from '@preact/signals';
import { rememberPref } from '@/state/ui';
import sample from '@/shell/samples/models.json';
import { CATEGORIES } from './categories';
import { ensureFits, fitOf, loadFit, type Fit } from './fits';
import { resolveModelId } from './aliases';
import { KIND_TO, kindsForType } from './kinds';
export { kindsForType };

export interface Model {
  mpn: string; desc: string; mfr: string; dialect: string;
  /** Validation in ngspice (`bspice models validate`, baked into the catalog as `st`): ok = runs unmodified,
   *  cv = runs after dialect conversion, enc = encrypted (PSpice / LTspice only, cannot run here), bad = fails */
  status: 'ok' | 'enc' | 'cv' | 'bad';
  /** Cadence-encrypted model that passed its benches in PSpice (`st: "p"`): Simulate runs it in PSpice (desktop, PSpice
   *  for TI installed), the live view uses values fitted from those PSpice benches. `status` is then `ok`. */
  pspice?: boolean;
  /** subcircuit pin names in order (catalog entries) */
  pins?: string[];
  /** catalog SPICE card: `subckt` or `model:<TYPE>` */
  card?: string;
  /** why the entry cannot be used as listed (bspice models check: missing include, malformed header) */
  issue?: string;
  /** line of the definition in `file` (Simulate picks it when the file defines the name more than once) */
  line?: number;
  /** where the model file comes from (library/raw folder, "KiCad library", "LTspice library"): tells copies apart */
  origin?: string;
  /** vendor file a datasheet-corrected entry was made from (catalog `original.file`) */
  originalFile?: string;
  cat: string; type: string; variant?: string; file?: string;
  /** squashed part number (lower case, no spaces / dashes / underscores / dots), filled on first search */
  nm?: string;
  /** lower-case haystack for search */
  hay: string;
  /** index of the library category */
  ci: number;
  /** catalog kind (nmos, diode, zener, regulator, …) used by the taxonomy */
  kind: string;
  /** catalog id (model-params / model-status key, Simulate's modelId) and source root of `file` */
  id?: string; source?: string;
  /** a broken or encrypted entry's working copy of the same part (tools/model-index/replace.py, baked by bake.py):
   *  placing or assigning this entry uses that one */
  replacedBy?: Replacement;
  /** identical definitions of this model across the sources (catalog `copies`): how common the part is */
  copies?: number;
}

/** The working catalog entry that stands in for a broken / encrypted one. */
export interface Replacement { id: string; mpn: string; kind?: string; origin?: string; reason?: string }

type Raw = Record<string, unknown>;
const str = (v: unknown) => (typeof v === 'string' ? v : v == null ? '' : String(v));

const catIndex = new Map<string, number>();
CATEGORIES.forEach((c, i) => c.modelCats.forEach(m => catIndex.set(m, i)));
const typeToCat: Record<string, string> = { nmos: 'mosfet', pmos: 'mosfet', npn: 'bjt', pnp: 'bjt', njf: 'jfet', pjf: 'jfet', led: 'diode', reg: 'regulator', vref: 'reference', timer555: 'timer', opamp: 'opamp', comparator: 'comparator', cap: 'capacitor', ind: 'inductor', res: 'resistor', xfmr: 'transformer' };

const TYPE_KIND: Record<string, string> = {
  nmos: 'nmos', pmos: 'pmos', npn: 'npn', pnp: 'pnp', njf: 'jfet', pjf: 'jfet', led: 'led', diode: 'diode', 'diode|zener': 'zener', 'diode|schottky': 'schottky',
  'diode|tvs': 'tvs', reg: 'regulator', vref: 'reference', timer555: 'timer', opamp: 'opamp', comparator: 'comparator', cap: 'capacitor', ind: 'inductor',
  res: 'resistor', xfmr: 'transformer', igbt: 'igbt', vswitch: 'relay', relay: 'relay', battery: 'battery',
};

/** Search text: lower case, and the micro sign (µ U+00B5, μ U+03BC) as the "u" it is typed as, so "10µF", "10μF" and "10uF"
 *  find the same models (the app writes values with µ, a model's name or description may use either). */
export const foldSearch = (s: string) => s.toLowerCase().replace(/[µμ]/g, 'u');

export function normalise(r: Raw): Model {
  const mpn = str(r.mpn ?? r.name ?? r.model);
  const desc = str(r.desc ?? r.description ?? r.summary);
  const mfr = str(r.mfr ?? r.manufacturer ?? r.vendor);
  const dialect = str(r.dialect ?? r.format ?? 'SPICE');
  const type = str(r.type ?? r.kind ?? '');
  const cat = str(r.cat ?? r.category ?? typeToCat[type] ?? '').toLowerCase();
  const s = str(r.status ?? (r.verified === true ? 'ok' : r.encrypted ? 'enc' : 'ok'));
  const status = (s === 'enc' || s === 'encrypted' ? 'enc' : s === 'cv' || s === 'converted' ? 'cv' : s === 'bad' || s === 'broken' ? 'bad' : 'ok') as Model['status'];
  const ci = catIndex.get(cat) ?? catIndex.get(typeToCat[type] ?? '') ?? -1;
  const kind = str(r.kind) || TYPE_KIND[`${type}|${str(r.variant)}`] || TYPE_KIND[type] || cat;
  return { mpn, desc, mfr, dialect, status, cat, type, kind, variant: str(r.variant) || undefined, file: str(r.file) || undefined, id: str(r.id) || undefined, source: str(r.source) || undefined, ci, hay: foldSearch(`${mpn} ${desc} ${mfr} ${dialect} ${cat}`) };
}

export const models = signal<Model[]>((sample as Raw[]).map(normalise));
export const catalogSource = signal<'sample' | 'catalog'>('sample');

/** BetterSPICE parts from parts/library/*.bspart (AG5) appear as verified models with dialect "BSPART". */
const partFiles = import.meta.glob('../../../../parts/library/*.bspart', { query: '?raw', import: 'default' });
const KIND_MAP: Record<string, [string, string, string?]> = {
  'analog.comparator': ['comparator', 'comparator'], 'analog.opamp': ['opamp', 'opamp', '5pin'], 'analog.reference': ['reference', 'vref'],
  'analog.timer555': ['timer', 'timer555'], 'diode.led': ['diode', 'led'], 'diode.rectifier': ['diode', 'diode', 'rectifier'],
  'diode.schottky': ['diode', 'diode', 'schottky'], 'diode.tvs': ['diode', 'diode', 'tvs'], 'diode.zener': ['diode', 'diode', 'zener'],
  'diode.signal': ['diode', 'diode', 'signal'], 'passive.capacitor': ['capacitor', 'cap'], 'passive.inductor': ['inductor', 'ind'],
  'passive.resistor': ['resistor', 'res'], 'regulator.buck': ['regulator', 'reg', 'buck'], 'regulator.boost': ['regulator', 'reg', 'boost'],
  'regulator.ldo': ['regulator', 'reg', 'ldo'], 'transistor.nmos': ['mosfet', 'nmos', 'enh'], 'transistor.pmos': ['mosfet', 'pmos', 'enh'],
  'transistor.npn': ['bjt', 'npn'], 'transistor.pnp': ['bjt', 'pnp'], 'transistor.njf': ['jfet', 'njf'], 'transistor.igbt': ['igbt', 'igbt'],
};
/** Parsed .bspart documents by MPN (model dialog previews and assignment). */
export const partDocs = new Map<string, any>();
async function loadParts(): Promise<Model[]> {
  const out: Model[] = [];
  // all part files at once (one request each, ~30): awaited one by one they took ~250 ms of serial round trips
  const texts = await Promise.all(Object.keys(partFiles).map(k => partFiles[k]().then(t => [k, t as string] as const, () => [k, ''] as const)));
  for (const [k, text] of texts) {
    try {
      const j = JSON.parse(text);
      const m = KIND_MAP[j.kind as string];
      if (!m) continue;
      if (j.identity?.mpn) partDocs.set(j.identity.mpn, j);
      // a shunt reference (TL431) has three pins, cathode, anode and ref: the plain reference symbol has two (out, gnd)
      const variant = m[2] ?? (j.kind === 'analog.reference' && j.identity?.topology === 'shunt' ? 'shunt' : undefined);
      out.push(normalise({ mpn: j.identity?.mpn, desc: j.identity?.description ?? j.kind, mfr: j.identity?.manufacturer, dialect: 'BSPART', status: 'ok', cat: m[0], type: m[1], variant, file: k.split('/').pop() }));
    } catch { /* skip unreadable part */ }
  }
  return out;
}

// ---------- sharded catalog (ui/public/catalog: categories.json + models-<kind>[-n].json, AG5 indexer) ----------
interface CatalogIndex { total: number; kinds: Record<string, number>; files: Record<string, string[]>; dialects?: Record<string, number>; manufacturers?: Record<string, number> }
export const catalogIndex = signal<CatalogIndex | null>(null);
/** Kinds whose shard files are loaded, and a progress counter for "loading all" (search). */
const loadedKinds = new Set<string>();
const loadingKinds = new Map<string, Promise<void>>();
/** Shard files already loaded per kind, and when a kind last had a shard fail to load. */
const shardsDone = new Map<string, Set<string>>();
const failedShard = new Map<string, number>();
const RETRY_SHARDS_MS = 10_000;
export const catalogLoading = signal<{ done: number; total: number } | null>(null);
/** Catalog shard files that could not be loaded (file: reason); the library shows them above the results. */
export const catalogErrors = signal<string[]>([]);

const DIALECT: Record<string, string> = { ltspice: 'LTspice', pspice: 'PSpice', hspice: 'HSPICE', generic: 'SPICE' };
const base = () => (import.meta.env.BASE_URL || '/').replace(/\/?$/, '/');

/** Comment lines the indexer took for descriptions: pin lists ("PINOUT ORDER 1 2 3 4 5", "5 NEGATIVE POWER SUPPLY",
 *  "5 - OUTPUT"), date / author stamps ("88-08-25 bam creation"), separators. The row then says "Subcircuit · 5 pins". */
export function junkDesc(d: string): boolean {
  return /\b(pinout|pin ?order|node ?order|connections?:?$|creation|created by|revision|copyright|all rights)\b/i.test(d)
    || /\b\d{2}[-/.]\d{2}[-/.]\d{2,4}\b/.test(d)
    || /^\d+\s+[-:]?\s*[A-Z][A-Z0-9 +\-/]*$/.test(d)
    // netlist lines, file paths and links: ".SUBCKT LM324/NS 1 2 99 50 28", "E2 110 0 Value=…", "c:\…\tl072.sub", "NE555.asc"
    || /^\s*\.\w|^[A-Z]\w*\s+\d+\s+\d+\b|[a-z]:\\|\/home\/|https?:\/\/|\.(asc|sub|lib|model|cir)\b/i.test(d)
    // pin lists: "1=drain 2=gate 3=source", "8= Vcc", "K A Ref", "Node 3 -> Out", parameter lists "RS=0 BV=infinite"
    || /^\s*\d+\s*=|^node\s+\d|^(anode|cathode|ref|k|a|in|out|gnd|vcc|vee|v\+|v-)(\s+(anode|cathode|ref|k|a|in|out|gnd|vcc|vee|v\+|v-))+$|^(\w+=\S+\s*)+$/i.test(d)
    // tool and author notes: "MODEL FORMAT: PSpice", "Simulator: PSPICE", "Changed by GMVT", "rename of Thomatronik model",
    // "Model developed by …", "made by …", "Doc. ID: …", "No attempts were made …", "1. This model characterizes …"
    || /^(model format|simulator|model type)\s*:/i.test(d)
    // dated changelog lines: "2/6/02 change to 0.5pF so as not to …"
    || /^\d{1,2}\/\d{1,2}\/\d{2,4}\s/.test(d)
    || /\b(nodes are|temperature dependen\w*|auto toggling|zero of output|changed by|rename of|developed by|made by|doc\. id|included spice model|begin spice netlist|proprietary|testing of the part|disclaims|warrant\w*|liability|without notice|the same type name|attempts were made|been tested with|not modeled|seems to be the same|adjusted to|estimated|derived using|dummy|esd cells|symbol definitions|component generator)\b/i.test(d)
    || /^\d+\.\s|^\d+\s*-\s*\w+$|^rev\b/i.test(d)
    // lone words the indexer took from comment headers
    || /^(models?|device models|models used|spice3|spice_net|just in case|release to web\.?|noise|limits\.?|bordodynov|cdnencfinish\w*|case=\S+|subcircuit \S+|\w+ dsq)$/i.test(d);
}

/** Description text worth keeping from a catalog comment: "SRC=1N4148;1N4148;Diodes;Si;100V 150mA 4.0ns Central Semi"
 *  becomes "Diodes · Si · 100V 150mA 4.0ns Central Semi"; pin maps after a package ("pkg:DIP8 (A:3,2,8,4,1)(B:…)",
 *  "pkg:DIODE0.4 1,2") are dropped. */
export function cleanDesc(d: string): string {
  const src = /^SRC=[^;]*;[^;]*;(.*)$/i.exec(d);
  if (src) d = src[1].split(';').map(s => s.trim()).filter(Boolean).join(' · ');
  return d.replace(/(\([A-H]:[\d,]+\))+/g, '').replace(/(pkg:\S+)\s+\d+(,\d+)+\s*$/, '$1').replace(/\s{2,}/g, ' ').trim();
}

/** Maker names as one company: "Analog Devices (Linear Technology)" is Analog Devices; library-collector tags such as
 *  "VishIH1907" or "Ca012111" are not makers (their known prefix is kept, the rest dropped). */
const MAKER_PREFIX: Record<string, string> = { vish: 'Vishay', inf: 'Infineon', dioinc: 'Diodes Incorporated', ti: 'Texas Instruments', nxp: 'NXP', st: 'STMicroelectronics' };
export function makerName(mfr: string): string {
  const n = mfr.replace(/\s*\(.*\)\s*$/, '').trim();
  if (!/\d{3,}/.test(n)) return n;
  const p = /^[a-z]+/i.exec(n)?.[0].toLowerCase() ?? '';
  return Object.entries(MAKER_PREFIX).find(([k]) => p.startsWith(k) && (p.length - k.length) <= 2)?.[1] ?? '';
}

function fromCatalog(r: Raw, kind: string): Model {
  const k = KIND_TO[kind] ?? ['other', 'subckt'];
  const d = str(r.dialect).toLowerCase();
  const pinCount = Array.isArray(r.pins) ? cleanPins((r.pins as unknown[]).map(str)).length : 0;
  const pins = pinCount ? ` · ${pinCount} pins` : '';
  let d0 = cleanDesc(str(r.description).replace(/SYM=\S+/g, '').replace(/[|*=_#~]{2,}/g, ' ').trim());
  if (!/[a-z]{3}/i.test(d0) || junkDesc(d0)) d0 = '';
  // status is the ngspice validation result (bake.py `st`); the dialect says nothing about whether a model runs
  const st = str(r.st);
  // `p`: Cadence-encrypted, runs in PSpice (bspice models validate through PSpice for TI): usable, not "encrypted"
  const status = st === 'p' ? 'ok' : r.encrypted || st === 'e' ? 'enc' : st === 'b' ? 'bad' : st === 'c' ? 'cv' : st === 'w' ? 'ok' : 'cv';
  // the jfet kind holds both channels: a `.model … PJF` card is a P-channel JFET (Assign model on a pjf part listed none,
  // and an njf part listed the P-channel cards)
  const type = kind === 'jfet' && str(r.type).toUpperCase() === 'MODEL:PJF' ? 'pjf' : k[1];
  const m = normalise({ kind, mpn: r.mpn, desc: (d0 || (str(r.type).startsWith('model:') ? `${str(r.type).slice(6)} model` : 'Subcircuit')) + pins, mfr: r.manufacturer ?? '',
    dialect: DIALECT[d] ?? (d || 'SPICE'), status, cat: k[0], type, variant: k[2], file: r.file, id: r.id, source: r.source });
  if (Array.isArray(r.pins)) m.pins = cleanPins((r.pins as unknown[]).map(str));
  if (st === 'p') m.pspice = true;
  m.card = str(r.type);
  if (r.issue) m.issue = str(r.issue);
  const rb = r.replacedBy as Raw | undefined;
  if (rb && typeof rb === 'object' && rb.id) m.replacedBy = { id: str(rb.id), mpn: str(rb.mpn), kind: str(rb.kind) || undefined, origin: str(rb.origin) || undefined, reason: str(rb.reason) || undefined };
  if (typeof r.line === 'number') m.line = r.line;
  if (typeof r.copies === 'number') m.copies = r.copies;
  const src = str(r.source);
  // a part number the model audit gave a renamed entry (its `mpn` stays the definition name Simulate looks up)
  if (r.part) { m.hay = `${foldSearch(str(r.part))} ${m.hay}`; m.desc = `${str(r.part)} · ${m.desc}`; }
  m.origin = originOf(src, str(r.file));
  const orig = r.original as Raw | undefined;
  if (orig && typeof orig === 'object' && orig.file) m.originalFile = str(orig.file);
  return m;
}

/** "replaced by BZX84C9V1TS from microcap-12" for an entry with a working stand-in, else undefined. */
export function replacedText(m: Pick<Model, 'replacedBy'>): string | undefined {
  const r = m.replacedBy;
  return r ? `replaced by ${r.mpn}${r.origin ? ` from ${r.origin}` : ''}` : undefined;
}

/** The working stand-in of a broken / encrypted entry, loading its kind's shards when needed. */
export async function replacementOf(m: Pick<Model, 'replacedBy'>): Promise<Model | undefined> {
  const r = m.replacedBy;
  if (!r) return undefined;
  // a stand-in that the model audit later dropped as a duplicate resolves to its keeper (aliases.json)
  const id = await resolveModelId(r.id);
  const find = () => models.peek().find(x => x.id === id);
  let hit = find();
  if (!hit && r.kind) { await ensureKinds([r.kind]); hit = find(); }
  if (!hit && id !== r.id) { await ensureAll(); hit = find(); }
  return hit;
}

/** Whether Simulate can run a Needs-PSpice model here, and what happens when it cannot. */
export function pspiceStatusLine(): string {
  const a = pspiceAvailable();
  if (a === true) return 'PSpice was found on this computer: Simulate runs the vendor model in PSpice. The live view uses values fitted from PSpice (approximate).';
  if (a === false) return `PSpice is not available on this computer: Simulate and the live view use the fitted behavioural model (approximate). To run the vendor model: ${pspiceSteps()}`;
  return 'In the browser the fitted behavioural model is used (approximate). The desktop app runs the vendor model in PSpice when PSpice for TI is installed.';
}
/** What Simulate runs for this vendor model here, next to what the live view runs (a browser has no ngspice or PSpice). */
export function simulateRuns(m: { pspice?: boolean }, fitted = true): string {
  const same = fitted ? 'uses the fitted model too' : 'leaves it out too';
  if (m.pspice) {
    const a = pspiceAvailable();
    return a === true ? 'Simulate runs the vendor model in PSpice' : a === false ? `Simulate ${same} (PSpice is not available here)` : `in the browser Simulate ${same}, and the desktop app runs the vendor model in PSpice`;
  }
  return isDesktop() ? 'Simulate runs the vendor model in ngspice' : `in the browser Simulate ${same}, and the desktop app runs the vendor model in ngspice`;
}
/** The Needs-PSpice badge text: says when PSpice is missing here. */
export function pspiceBadge(): string { return pspiceAvailable() === true ? 'Needs PSpice' : 'Needs PSpice · not found'; }

/** What a status means, for row tooltips and the model dialog. */
export function statusText(m: Pick<Model, 'status' | 'issue' | 'dialect'> & Partial<Pick<Model, 'replacedBy' | 'pspice'>>): string {
  const rep = replacedText(m);
  if (m.pspice && !m.issue) return `Needs PSpice: encrypted by Cadence, so only PSpice can run the vendor model (BetterSPICE never decrypts it). Verified in PSpice. ${pspiceStatusLine()}`;
  if (rep) return `${m.issue ? `Cannot be used as listed (${m.issue})` : m.status === 'enc' ? 'Encrypted vendor model' : 'Failed validation in ngspice'}: ${rep}${m.replacedBy?.reason ? ` (${m.replacedBy.reason})` : ''}, which is placed instead`;
  if (m.issue) return `Cannot be used as listed: ${m.issue}`;
  if (m.dialect === 'BSPART') return 'BetterSPICE part, verified';
  return m.status === 'ok' ? 'Verified: runs in ngspice unmodified' : m.status === 'cv' ? 'Verified after conversion to ngspice syntax'
    : m.status === 'enc' ? 'Encrypted vendor model: runs only in the vendor\'s simulator (PSpice / LTspice), not in BetterSPICE' : 'Failed validation in ngspice: Simulate will probably fail on it (bspice models show <name> gives the reason)';
}

/** Load the shard files of these catalog kinds (no-op when already loaded or no catalog), and start loading their
 *  live-view fits so placing a listed model does not wait (search-everything skips that: ~35 MB of fits). */
export function ensureKinds(kinds: string[], prefetchFits = true): Promise<void> {
  const idx = catalogIndex.peek();
  if (!idx) return Promise.resolve();
  // the fits (several MB per kind) are only needed once a model is placed: fetch them when the browser is idle, not
  // in the same burst as the shards and the WASM engine at startup
  if (prefetchFits) whenIdle(() => { for (const k of kinds) if (idx.files[k]) void ensureFits(k); }, 4000);
  return Promise.all(kinds.filter(k => idx.files[k] && !loadedKinds.has(k)).map(k => {
    let p = loadingKinds.get(k);
    if (!p) {
      // a shard that failed earlier is asked for again after a few seconds (not on every keystroke of a search)
      const t = failedShard.get(k);
      if (t !== undefined && Date.now() - t < RETRY_SHARDS_MS) return Promise.resolve();
      p = (async () => {
        const out: Model[] = [];
        const have = shardsDone.get(k) ?? new Set<string>();
        shardsDone.set(k, have);
        // shards of a kind load in parallel; a shard that fails is reported (catalogErrors), never skipped silently,
        // and only the shards that are still missing are fetched when the kind is asked for again (a failed load used
        // to stay failed until the page was reloaded)
        const todo = idx.files[k].filter(f => !have.has(f));
        const arrs = await Promise.all(todo.map(async f => {
          const tag = `${f}: `;
          try {
            const r = await fetch(base() + 'catalog/' + f);
            if (!r.ok) throw new Error(`HTTP ${r.status}`);
            const arr = (await r.json()) as Raw[];
            have.add(f);
            if (catalogErrors.peek().some(x => x.startsWith(tag))) catalogErrors.value = catalogErrors.peek().filter(x => !x.startsWith(tag));
            return arr;
          } catch (e) {
            catalogErrors.value = [...catalogErrors.peek().filter(x => !x.startsWith(tag)), `${tag}${e instanceof Error ? e.message : String(e)}`];
            return [] as Raw[];
          }
        }));
        for (const arr of arrs) for (const x of arr) out.push(fromCatalog(x, k));
        loadingKinds.delete(k);
        if (idx.files[k].every(f => have.has(f))) { loadedKinds.add(k); failedShard.delete(k); } else failedShard.set(k, Date.now());
        if (out.length) models.value = [...models.value, ...out];
      })();
      loadingKinds.set(k, p);
    }
    return p;
  })).then(() => {});
}

/** Whether every shard of a catalog kind is loaded (the library's sub-group counts are exact then). */
export const kindLoaded = (k: string) => loadedKinds.has(k);

/** Run `fn` when the browser is idle (at the latest after `timeout` ms). Returns a cancel function. */
export function whenIdle(fn: () => void, timeout = 2000): () => void {
  const w = globalThis as any;
  if (typeof w.requestIdleCallback === 'function') {
    const id = w.requestIdleCallback(fn, { timeout });
    return () => w.cancelIdleCallback(id);
  }
  const id = setTimeout(fn, Math.min(timeout, 300));
  return () => clearTimeout(id);
}

/** Load every shard (search across everything), reporting progress. One run at a time: the palette asks on every
 *  keystroke, and overlapping runs shared the counter ("loading catalog 35 of 8") and the first to end hid it. */
let allRun: Promise<void> | null = null;
export function ensureAll(): Promise<void> {
  return (allRun ??= ensureAllOnce().finally(() => { allRun = null; }));
}
async function ensureAllOnce() {
  const idx = catalogIndex.peek();
  if (!idx) return;
  const kinds = Object.keys(idx.files).filter(k => !loadedKinds.has(k));
  if (!kinds.length) return;
  catalogLoading.value = { done: 0, total: kinds.length };
  // four kinds in flight (fetch + parse overlap); one after the other took 2.2 s for the 350 k-entry catalog
  const queue = [...kinds];
  await Promise.all(Array.from({ length: Math.min(4, queue.length) }, async () => {
    for (let k = queue.shift(); k; k = queue.shift()) {
      await ensureKinds([k], false);
      catalogLoading.value = { done: (catalogLoading.peek()?.done ?? 0) + 1, total: kinds.length };
    }
  }));
  catalogLoading.value = null;
}

/** Catalog kinds that feed a library category id. */
export const CATEGORY_KINDS: Record<string, string[]> = {
  diodes: ['diode', 'zener', 'schottky', 'led'], bjt: ['npn', 'pnp'], mosfet: ['nmos', 'pmos'], jfet: ['jfet'], opamp: ['opamp', 'comparator'],
  regs: ['regulator', 'reference'], logic: ['timer', 'logic'], other: ['other'],
};
let catalogPromise: Promise<void> | null = null;
export function loadCatalog(): Promise<void> { return (catalogPromise ??= loadCatalogOnce()); }
async function loadCatalogOnce() {
  // .bspart parts load next to the index; loadCatalog() resolves when both are in, so a caller (placing, Assign model,
  // the palette) never sees the catalog without its BetterSPICE parts
  const parts = loadParts().then(ps => { if (ps.length) models.value = [...ps, ...models.value.filter(m => m.dialect !== 'BSPART')]; });
  try { await loadIndex(); } finally { await parts; }
}

async function loadIndex() {
  const big = new URLSearchParams(location.search).get('bigcatalog');
  if (big) { models.value = synthBig(Number(big) || 50000); return; }
  try {
    // without the index the library shows only the bundled sample: say so instead of looking like a small library
    const fail = (why: string) => { catalogErrors.value = [...catalogErrors.peek(), `categories.json: ${why} (showing the built-in sample models only)`]; };
    const r = await fetch(base() + 'catalog/categories.json');
    if (!r.ok || !(r.headers.get('content-type') ?? '').includes('json')) { fail(r.ok ? 'not JSON' : `HTTP ${r.status}`); return; }
    const j = (await r.json()) as CatalogIndex;
    if (!j.files || !j.kinds) { fail('no files / kinds'); return; }
    catalogIndex.value = j;
    catalogSource.value = 'catalog';
    models.value = models.value.filter(m => m.dialect === 'BSPART'); // drop the bundled sample
  } catch (e) {
    catalogErrors.value = [...catalogErrors.peek(), `categories.json: ${e instanceof Error ? e.message : String(e)} (showing the built-in sample models only)`];
  }
}

/** Stress-test catalog (?bigcatalog=50000) for the virtualized list. */
function synthBig(n: number): Model[] {
  const base = models.value;
  const out: Model[] = new Array(n);
  for (let i = 0; i < n; i++) {
    const b = base[i % base.length];
    out[i] = { ...b, mpn: `${b.mpn}-${(i / base.length) | 0}`, hay: `${b.hay} ${i}` };
  }
  return out;
}

export const countsByCat = computed(() => {
  const c = new Array(CATEGORIES.length).fill(0);
  const idx = catalogIndex.value;
  for (const m of models.value) if (m.ci >= 0 && (!idx || m.dialect === 'BSPART')) c[m.ci]++;
  if (idx) for (const [k, n] of Object.entries(idx.kinds)) { const ci = catIndex.get(KIND_TO[k]?.[0] ?? ''); if (ci !== undefined) c[ci] += n; }
  return c as number[];
});
/** Total models for the search placeholder. */
/** Number of models for a set of catalog kinds (index counts + .bspart parts) without loading shards. */
export function countForKinds(kinds: string[]): number {
  const idx = catalogIndex.value, ks = new Set(kinds);
  let n = 0;
  if (idx) for (const k of kinds) n += idx.kinds[k] ?? 0;
  for (const m of models.value) if (ks.has(m.kind) && (!idx || m.dialect === 'BSPART')) n++;
  return n;
}
export const totalModels = computed(() => (catalogIndex.value?.total ?? 0) + (catalogIndex.value ? models.value.filter(m => m.dialect === 'BSPART').length : models.value.length));

// ---------- filters ----------
export const CHIPS = ['All', 'BSPART', 'LTspice', 'PSpice', 'TI', 'ADI', 'HSPICE', 'Verified only', 'Datasheet checked'] as const;
export const chips = signal<string[]>(['All']);
rememberPref('libChips', chips, v => Array.isArray(v) && v.length > 0 && v.every(x => (CHIPS as readonly string[]).includes(x)));

export function toggleChip(c: string) {
  if (c === 'All') { chips.value = ['All']; return; }
  const cur = chips.value.filter(x => x !== 'All');
  const next = cur.includes(c) ? cur.filter(x => x !== c) : [...cur, c];
  chips.value = next.length ? next : ['All'];
}

// manufacturer names are normalised by tools/model-index (norm_vendor): "Texas Instruments (National)", "Analog Devices
// (Linear Technology)", "Maxim" ...; match whole words so "ti" does not catch "Tianjin"
const VENDOR_CHIPS: Record<string, string[]> = { TI: ['ti', 'texas instruments', 'burr-brown', 'national semiconductor'], ADI: ['adi', 'analog devices', 'linear technology', 'maxim'] };
const vendorIs = (f: string, v: string) => f === v || f.startsWith(v + ' ') || f.startsWith(v + ',');

/** "Verified only": the model ran in ngspice (as is or converted) and the catalog check found nothing wrong. */
export const isVerified = (m: Model) => (m.status === 'ok' || m.status === 'cv') && !m.issue;

export function passesChips(m: Model, active: string[]): boolean {
  if (active.includes('All')) return true;
  if (active.includes('Verified only') && !isVerified(m)) return false;
  if (active.includes('Datasheet checked') && !isChecked(m)) return false;
  const src = active.filter(a => a !== 'Verified only' && a !== 'Datasheet checked');
  if (!src.length) return true;
  const d = m.dialect.toLowerCase(), f = m.mfr.toLowerCase();
  return src.some(a => VENDOR_CHIPS[a] ? VENDOR_CHIPS[a].some(v => vendorIs(f, v)) : d === a.toLowerCase());
}

/** Part number without spaces, dashes, underscores and dots: "IRF 540", "irf-540" and "IRF540" are the same part. */
import { partLevel } from './partname';
import { isChecked } from './dsCheckStore';
export const squash = (s: string) => foldSearch(s).replace(/[\s\-_.]+/g, '');
const nmOf = (m: Model) => (m.nm ??= squash(m.mpn));

/** Edit distance between a and b if it is at most k, else k + 1 (banded Levenshtein). */
// two reusable rows: the typo pass calls this for every model, so no allocation per call (250 -> ~40 ms over 350 k)
let rowA = new Int32Array(64), rowB = new Int32Array(64);
export function editWithin(a: string, b: string, k: number): number {
  const n = a.length, m = b.length;
  if (Math.abs(n - m) > k) return k + 1;
  if (m + 1 > rowA.length) { rowA = new Int32Array(m + 1); rowB = new Int32Array(m + 1); }
  let prev = rowA, cur = rowB;
  const BIG = k + 1;
  for (let j = 0; j <= m; j++) prev[j] = j <= k ? j : BIG;
  for (let i = 1; i <= n; i++) {
    // only the band |i - j| <= k can stay within k edits
    const lo = Math.max(1, i - k), hi = Math.min(m, i + k);
    cur[0] = i <= k ? i : BIG;
    if (lo > 1) cur[lo - 1] = BIG;
    let best = BIG;
    const ac = a.charCodeAt(i - 1);
    for (let j = lo; j <= hi; j++) {
      let v = prev[j - 1] + (ac === b.charCodeAt(j - 1) ? 0 : 1);
      if (prev[j] + 1 < v) v = prev[j] + 1;
      if (cur[j - 1] + 1 < v) v = cur[j - 1] + 1;
      if (v > BIG) v = BIG;
      cur[j] = v;
      if (v < best) best = v;
    }
    if (hi < m) cur[hi + 1] = BIG;
    if (best > k) return k + 1;
    const t = prev; prev = cur; cur = t;
  }
  return prev[m];
}

/** Rank of a match: exact part number, part-number prefix, part number contains the query, then other fields. Within
 *  a rank, models that run come before encrypted or broken ones, and BetterSPICE parts first. */
function rank(m: Model, q: string, cq: string): number {
  const nm = nmOf(m), ml = m.mpn.toLowerCase();
  let r = ml === q || nm === cq ? 0 : nm.startsWith(cq) ? 1 : nm.includes(cq) ? 2 : 3;
  // a plain part number ranks its vendor-named models (M_1N5819, TPS54331_TRANS, 2N3904_C) with the exact ones, its variants as a prefix match
  if (r > 0 && cq.length >= 4) { const l = partLevel(q, m.mpn); if (l) r = Math.min(r, l.level === 1 ? 0 : 1); }
  const quality = m.dialect === 'BSPART' ? 0 : m.issue ? 3 : m.status === 'ok' || m.status === 'cv' ? 1 : 2;
  return r * 4 + quality;
}

/** Models matching a query, optionally limited to a library category index or a set of catalog kinds. Every term must
 *  appear (part number, description, maker, format); a query whose terms only match together ("irf 540") matches the
 *  squashed part number. With no match at all, part numbers one or two edits away are returned (typos: "lm3l7"). */
export function filterModels(q: string, scope: number | string[] | null, active: string[]): Model[] {
  const ql = foldSearch(q).trim();
  const terms = ql.split(/\s+/).filter(Boolean);
  const cq = squash(ql);
  const out: Model[] = [];
  const kinds = Array.isArray(scope) ? new Set(scope) : null;
  const inScope = (m: Model) => !(typeof scope === 'number' && m.ci !== scope) && !(kinds && !kinds.has(m.kind)) && passesChips(m, active);
  for (const m of models.value) {
    if (!inScope(m)) continue;
    let ok = true;
    for (const t of terms) if (!m.hay.includes(t)) { ok = false; break; }
    if (!ok && terms.length > 1 && cq.length >= 3 && nmOf(m).includes(cq)) ok = true;
    if (ok) out.push(m);
  }
  if (!out.length && cq.length >= 4 && terms.length <= 2) {
    // typo tolerance: whole part number, or its first cq.length characters, within 1 edit (2 for long queries)
    const k = cq.length >= 8 ? 2 : 1;
    for (const m of models.value) {
      if (!inScope(m)) continue;
      const nm = nmOf(m);
      if (Math.abs(nm.length - cq.length) <= k ? editWithin(cq, nm, k) <= k : nm.length > cq.length && editWithin(cq, nm.slice(0, cq.length), k) <= k) out.push(m);
    }
  }
  if (terms.length) {
    // counting sort on (rank, part-number length): linear, so a one-letter query over 350 k models stays fast
    // (a comparison sort with a Map lookup took 210 ms for "a")
    const key = (m: Model) => rank(m, ql, cq) * 64 + Math.min(m.mpn.length, 63);
    const keys = new Uint16Array(out.length);
    const count = new Uint32Array(16 * 64 + 1);
    for (let i = 0; i < out.length; i++) { keys[i] = key(out[i]); count[keys[i] + 1]++; }
    for (let k = 1; k < count.length; k++) count[k] += count[k - 1];
    const sorted: Model[] = new Array(out.length);
    for (let i = 0; i < out.length; i++) sorted[count[keys[i]]++] = out[i];
    return sorted;
  }
  return out;
}

// ---------- live-view fits for parts that name a catalog model without being placed from the library ----------
/** The fit of catalog id `id` for a part of device type `type` (agent add_part with p.modelId). Loads only fit files. */
export async function fitById(type: string, id: string): Promise<Fit | undefined> {
  // an id the model audit dropped as a duplicate (a circuit saved before) finds its keeper's fit (aliases.json)
  id = await resolveModelId(id);
  for (const k of kindsForType(type)) {
    await ensureFits(k);
    const f = fitOf({ kind: k, id });
    if (f) return f.type === type ? f : undefined;
  }
  return undefined;
}

/** The catalog entry with id `id` (an old id resolves to its keeper) among the kinds a device type `type` can take;
 *  loads those kinds' shards. */
export async function modelById(type: string, id: string): Promise<Model | undefined> {
  await loadCatalog();
  const want = await resolveModelId(id);
  const kinds = kindsForType(type);
  if (kinds.length) await ensureKinds(kinds, false);
  const hit = models.peek().find(m => m.id === want);
  if (hit || type !== 'subckt') return hit;
  // a generic IC box takes a vendor subcircuit of any kind (an op-amp, a regulator): look through every shard
  await ensureAll();
  return models.peek().find(m => m.id === want);
}

/** The fit of the best-ranked catalog model named `mpn` for device type `type` (imported parts that carry a model
 *  name and the project's own model file). Loads the type's catalog shards. */
export async function fitByMpn(type: string, mpn: string): Promise<{ model: Model; fit: Fit } | undefined> {
  await loadCatalog();
  const kinds = kindsForType(type);
  if (!kinds.length || !mpn) return undefined;
  await ensureKinds(kinds, false);
  const want = mpn.toLowerCase();
  for (const m of models.peek()) {
    if (m.mpn.toLowerCase() !== want || !kinds.includes(m.kind)) continue;
    const fit = await loadFit(m);
    if (fit && fit.type === type) return { model: m, fit };
  }
  return undefined;
}
