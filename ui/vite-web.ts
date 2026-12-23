// The hosted web app build (`npm run build:web`, vite --mode web): builds the model catalog and writes the notices page.
// Nothing here runs in the desktop build or the plain browser build.
//
// The web app ships the model catalog and our own generic model data for every source: the model index rows, the fitted
// live-view parameters, the equivalents, the bench figures, the picker rows, the fragments and their fits. It never
// ships vendor model text: the vendor model files stay on the desktop, and desktop Simulate runs them there. The web
// live view and the web Simulate run our generic data instead. The licence ledger (library/licenses/sources.json) still
// records each source's licence for the notices page; a source marked not allowed or unknown ships the same way, because
// nothing shipped here is vendor text. File formats stay as they are, so the UI reads them unchanged. Source files in
// public/catalog are never touched; the output is filtered to our data (a generic record whose id has no catalog row and
// no fragment row is left out, and an example's edited copy of a vendor model is dropped).
import type { Plugin } from 'vite';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync, statSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';
import { shareTags } from '../web/share-tags.js';

interface Source {
  source: string; origin: string; models: number; status: 'allowed' | 'not-allowed' | 'unknown';
  licence: string; evidence: string; notice?: string; url?: string; texts?: string[];
  allow_prefixes?: string[]; exclude_prefixes?: string[];
}
type Entry = Record<string, any>;

/** Ledger key of a catalog entry: raw -> top folder, rawfix -> rawfix/<top folder>, kicad / ltspice -> the origin. */
export const sourceKey = (src: string, file: string): string => { const top = file.split('/')[0]; return src === 'raw' ? top : src === 'rawfix' ? 'rawfix/' + top : src; };

export interface WebStats {
  /** catalog rows in the source catalog */
  total: number; /** rows shipped (every row, every source) */
  kept: number; keptByKind: Record<string, number>;
  /** generic records left out because their id has no catalog row and no fragment row (a stale old id), and model
   *  descriptions dropped because they are a line of vendor model text rather than prose */
  dropped: { records: number; descriptions: number };
  unknownSources: string[];
  /** allowed sources and their shipped counts (the notices page) */
  allowedSources: { source: string; models: number }[];
  /** every source with shipped rows, its count and the ledger status */
  shippedSources: { source: string; models: number; status: string }[];
  /** catalog models with a live generic model of our own (a fitted device or a non-placeholder equivalent): the
   *  live-cover count of crates/bs-models/src/live_cover.rs (a non-part is never live) */
  generic: number;
  /** Cadence-encrypted catalog entries (the catalog's `encrypted` flag), and how many have no live generic stand-in
   *  (desktop only) */
  encrypted: { total: number; desktopOnly: number };
  files: Record<string, number>;
}

const readJson = (p: string) => JSON.parse(readFileSync(p, 'utf8'));
const writeJson = (p: string, v: unknown) => { mkdirSync(join(p, '..'), { recursive: true }); writeFileSync(p, JSON.stringify(v)); };

/** The web host takes no file over 25 MiB. */
const MAX_RECORDS_FILE = 15_000_000;
/** Write the records of one kind: `<kind>.json`, and over `max` characters also `<kind>-2..n.json`. The first file keeps
 *  its plain name and carries `parts`, which is how the page finds the others (fits.ts, equivs.ts), so it asks for no
 *  file that is not there. Returns the number of files. */
function writeRecords(dir: string, kind: string, j: Entry, max: number): number {
  const parts: Entry[] = [{}];
  let size = 0;
  for (const [id, v] of Object.entries(j.models)) {
    const s = id.length + JSON.stringify(v).length + 4;
    if (size + s > max && size) { parts.push({}); size = 0; }
    size += s; parts[parts.length - 1][id] = v;
  }
  parts.forEach((models, i) => writeJson(join(dir, i ? `${kind}-${i + 1}.json` : `${kind}.json`), parts.length > 1 ? { ...j, part: i + 1, parts: parts.length, models } : j));
  return parts.length;
}

/** Words that mark a line after the value as prose ("R10 changed from 1k to 10") rather than a SPICE element card. */
const PROSE_WORDS = new Set(('a an the and or of to from in on at by for with is are was were be been has have had this that these those it its as all any new old changed added removed updated fixed note notes model models version versions see use used using can may will should not no if then else when where which who what how why only also more less than about into over under after before between other others same different value values output input pin pins pinout order configuration connections terminal terminals package diode transistor voltage current power noise low high fast amp amplifier opamp date rev release range typical maximum minimum absolute recommended operating conditions ground supply positive negative temperature').split(' '));

/** `s` with every SPICE card in it cut down to its name: a .MODEL card's parameters and a .SUBCKT card's pins are vendor
 *  model text. Simulator messages and change notes quote such cards in the middle of a sentence. */
export function withoutCards(s: string): string {
  return s
    .replace(/(\.model\s+[^\s|;(`]+)\s+\w+\s*(?:\([^)|]*\)?|\w+\s*=[^|;]*)/gi, '$1')
    .replace(/(\.subckt\s+(?!\.|\S+:\s)[^\s|;`]+)[ \t]+(?!\.ends)[^|;\n]+/gi, '$1');
}
/** withoutCards on every string inside `v`, in place. */
function dropCards(v: unknown): void {
  if (!v || typeof v !== 'object') return;
  for (const [k, x] of Object.entries(v)) {
    if (typeof x === 'string') { const y = withoutCards(x); if (y !== x) (v as Entry)[k] = y; } else dropCards(x);
  }
}

/** A model description that is a line of vendor model text (a SPICE card, an element line or a continuation) rather
 *  than prose. The indexer sometimes takes such a line from a vendor file as a description (".SUBCKT LM193 1 3 2 4 5",
 *  ".ic v(snap_c_N)=0", "R_par2 d2 a 10Meg", "G_TH 0 Tj VALUE = {...}", "E3 toutp toutn POLY(1) (105,0) 0 0",
 *  "Bicc 3 4 i=uramp(...)", "D2 vss in2 DD"); the web app never ships vendor model text, so the description is dropped
 *  (the library's junkDesc() already treats these as junk and shows none of them). A prose description ("R10 changed
 *  from 1k to 10", "Si 625mW 30V 1000mA pkg:TO-92", a pin table like "D1 G1 S1 D2 G2 S2") stays as it is. */
function vendorTextDescription(d: unknown): boolean {
  const s = String(d ?? '').trim();
  if (!s) return false;
  if (withoutCards(s) !== s) return true; // a card behind a prefix ("PSPICE: .MODEL BC856A PNP(IS=1.17E-14 ...")
  if (/^\.\w/.test(s) || s.startsWith('+')) return true; // .SUBCKT / .MODEL / .ic ..., or a continuation line
  if (/^SRC=/i.test(s)) return false; // the indexer's metadata form ("SRC=<part>;<part>;..."), not model text
  const t = s.split(/\s+/);
  if (t.length < 4) return false;
  const id = /^[A-Za-z_][\w.$]*$/;
  const num = (x: string) => /^[+-]?\d+$/.test(x);
  const node = (x: string) => num(x) || id.test(x); // a node is a number or a name, never a value with a unit (600mW, 1k)
  const value = (x: string) => /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?[a-zA-Zµ]*$/.test(x) || /^\{.*\}$/.test(x) || /^[A-Za-z_][\w$]*=.*$/.test(x);
  // a source keyword in the 4th token: "G_TH 0 Tj VALUE = {...}", "E3 toutp toutn POLY(1) ...", "... TABLE ..."
  const keyword = (x: string) => /^(value|poly|table|laplace|freq|chebyshev)(\s*\(|=|$)/i.test(x);
  if (!/^[A-Za-z_:][\w:.$]*$/.test(t[0]) || /[=;]/.test(t[0])) return false;
  const desig = t[0];
  const hasDigit = /[0-9]/.test(desig), hasUnd = desig.includes('_');
  const expr = t.some(x => x.includes('{') || x.includes('}')); // VALUE={...}, Value={...}, a parameter expression
  const keyed = /^[A-Za-z_][\w$]*=/.test(t[3]) && !expr;
  const star = t.indexOf('*', 4); // a trailing * comment ("... * this equation sucks")
  const tail = star >= 0 ? t.slice(4, star) : t.slice(4);
  const proseWord = (x: string) => x.length >= 2 && /^[A-Za-z]+$/.test(x) && PROSE_WORDS.has(x.toLowerCase());
  const tailOk = (x: string) => !proseWord(x)
    && (value(x) || id.test(x) || x === '=' || /^[+-]?\d*\.?\d+[a-zA-Zµ]*$/.test(x) || /^\([^)]*\)$/.test(x) || (expr && !/[;!?]/.test(x)));
  /** A named-node element line: a device designator (D2, Q1, M1, J1, X1) with at least one node that is a name (not a
   *  number) and a model or subcircuit name ("D2 vss in2 DD", "M1 d g s b NMOS", "Q1 c b e QMOD", "X1 in out VDD OPA").
   *  A pin table ("D1 G1 S1 D2 G2 S2") and a numeric-node line ("D2 2 3 D148") do not match. */
  const namedNode = (() => {
    if (!/^[DdQqMmJjXx]\d+$/.test(t[0])) return false;
    const dev = t[0][0].toLowerCase();
    const name = (x: string) => id.test(x) && !num(x) && !proseWord(x); // a named node, not a number or a prose word
    const nodesOk = (a: string[]) => a.every(x => node(x)) && a.some(name); // nodes may be called in / out / vss / in2
    const model = (i: number) => typeof t[i] === 'string' && id.test(t[i]) && !num(t[i]) && !proseWord(t[i]);
    const args = (from: number) => t.slice(from).every(x => value(x) || num(x) || x === '=');
    if (dev === 'd') return t.length >= 4 && node(t[1]) && node(t[2]) && nodesOk([t[1], t[2]]) && model(3) && args(4);
    if (dev === 'q') {
      if (t.length >= 5 && nodesOk(t.slice(1, 4)) && model(4) && args(5)) return true;
      return t.length >= 6 && nodesOk(t.slice(1, 5)) && model(5) && args(6);
    }
    if (dev === 'm') return t.length >= 6 && nodesOk(t.slice(1, 5)) && model(5) && args(6);
    if (dev === 'j') return t.length >= 5 && nodesOk(t.slice(1, 4)) && model(4) && args(5);
    return t.length >= 4 && nodesOk(t.slice(1, -1)) && model(t.length - 1); // X: nodes, then the subcircuit name
  })();
  if (!node(t[1]) || !node(t[2]) || !(value(t[3]) || keyword(t[3]) || namedNode)) return false;
  if (/^(configuration|order|pinout|connections|terminals)$/i.test(t[1])) return false; // "PIN CONFIGURATION 1 2 3"
  if (expr) return (hasDigit || hasUnd || desig.length <= 3 || /^[A-Z]{2,5}$/.test(desig)) && tail.every(tailOk);
  // keyed: a device name may be longer than two characters ("Bicc 3 4 i=uramp(...)") when the nodes are numbers
  if (keyed) return (hasDigit || hasUnd || (!PROSE_WORDS.has(desig.toLowerCase()) && (num(t[1]) || num(t[2])))) && tail.every(tailOk);
  return (hasDigit || hasUnd || desig.length <= 3) && tail.every(tailOk);
}

/** Does this generic record give the model a live view of our own? The one definition is `class_of` in
 *  crates/bs-models/src/live_cover.rs, mirrored here: a model-params fit classed exact or approx; a model-equiv record
 *  that is not a bare loading N-port (a stored live `class`, a built_from_datasheet stand-in and an N-port with a
 *  measured table or function payload all count as live). A non-part id is never live (see `nonParts` in the build). */
const LIVE_CLASSES = new Set(['exact', 'approx', 'equivalent', 'functional']);
function liveRecord(dir: 'model-params' | 'model-equiv', v: Entry): boolean {
  if (!v || typeof v !== 'object') return false;
  if (dir === 'model-params') return v.class === 'exact' || v.class === 'approx';
  const e = v.equiv && typeof v.equiv === 'object' ? v.equiv : (typeof v.type === 'string' ? v : null);
  if (!e || typeof e.type !== 'string' || !e.type) return false;
  if (typeof v.class === 'string' && LIVE_CLASSES.has(v.class)) return true;
  if (e.type !== 'nport') return true;
  if (v.built_from_datasheet === true) return true;
  const has = (o: Entry | undefined) => !!o && typeof o === 'object' && ['table', 'function', 'outputs', 'func'].some(k => o[k] !== undefined && o[k] !== null);
  return has(e) || has(e.p as Entry | undefined);
}

/** Build the hosted web catalog: every catalog row and our generic model data for every source, never vendor model
 *  text. Filter `ui/public/catalog` (or `srcDir`) into `outDir`. Exported for tests and for `node`-driven checks. */
export function buildWebCatalog(srcDir: string, outDir: string, ledgerFile: string, maxFile = MAX_RECORDS_FILE): WebStats {
  const ledger = new Map<string, Source>();
  for (const s of (readJson(ledgerFile).sources as Source[])) ledger.set(s.source, s);
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });
  const stats: WebStats = {
    total: 0, kept: 0, keptByKind: {}, dropped: { records: 0, descriptions: 0 },
    unknownSources: [], allowedSources: [], shippedSources: [], generic: 0, encrypted: { total: 0, desktopOnly: 0 }, files: {},
  };
  const unknown = new Set<string>();
  const shippedKeys = new Set<string>();
  const keptBySource: Record<string, number> = {};

  // ---- models-*.json -> the same shard files: every row, every source; no source filter and no encrypted filter, since
  // no row is vendor model text (only a vendor-text description is dropped).
  const cats = existsSync(join(srcDir, 'categories.json')) ? readJson(join(srcDir, 'categories.json')) : null;
  // fragments.json and retired.json are read first: their ids are the second kind of source evidence for the derived
  // files, and their counts go into categories.json.
  const fragmentRows = existsSync(join(srcDir, 'fragments.json')) ? readJson(join(srcDir, 'fragments.json')) as Entry[] : [];
  const fragmentIds = new Set<string>();
  for (const e of fragmentRows) if (typeof e.id === 'string') fragmentIds.add(e.id);
  const retiredAll = existsSync(join(srcDir, 'retired.json')) ? readJson(join(srcDir, 'retired.json')) as Entry : null;

  const byKind: Record<string, Entry[]> = {};
  const byKindShards: Record<string, Record<string, Entry[]>> = {};
  const ids = new Set<string>();
  const encryptedIds = new Set<string>();
  const allKinds = new Set<string>(); // every kind in the source catalog (the page may ask for any)
  const modelFiles = readdirSync(srcDir).filter(f => /^models(-.*)?\.json$/.test(f)).sort();
  for (const f of modelFiles) {
    const arr = readJson(join(srcDir, f)) as Entry[];
    for (const e of arr) {
      stats.total++;
      if (e.kind) allKinds.add(e.kind);
      const key = sourceKey(e.source, e.file);
      if (!ledger.has(key)) unknown.add(key);
      shippedKeys.add(key);
      // no vendor model text in the bundle: a description that is a SPICE card, element or continuation line is dropped
      if (vendorTextDescription(e.description)) { e.description = ''; stats.dropped.descriptions++; }
      dropCards(e);
      // the catalog's encrypted flag, the one live_cover.rs `class_of` reads; `st` also marks PSpice-passed rows that
      // are not encrypted (3 TI rows with plain-text files), so it does not decide this
      if (e.encrypted === true) encryptedIds.add(e.id);
      (byKind[e.kind] ||= []).push(e); ((byKindShards[e.kind] ||= {})[f] ||= []).push(e); ids.add(e.id); keptBySource[key] = (keptBySource[key] || 0) + 1;
      stats.kept++; stats.keptByKind[e.kind] = (stats.keptByKind[e.kind] || 0) + 1;
    }
  }
  stats.unknownSources = [...unknown].sort();
  stats.shippedSources = Object.entries(keptBySource).map(([source, models]) => ({ source, models, status: ledger.get(source)?.status ?? 'unknown' })).sort((a, b) => b.models - a.models);
  stats.allowedSources = stats.shippedSources.filter(s => s.status === 'allowed').map(({ source, models }) => ({ source, models }));
  // a stand-in that was dropped must not stay referenced
  for (const arr of Object.values(byKind)) for (const e of arr) if (e.replacedBy && !ids.has(e.replacedBy.id)) delete e.replacedBy;
  // Shards stay as the catalog has them (each under 7.5 MB, loaded lazily per kind): every shard with rows is written
  // under its own name; a shard that is empty is left out and not listed in categories.files.
  const files: Record<string, string[]> = {};
  for (const k of Object.keys(byKind)) {
    const shards = Object.keys(byKindShards[k]).filter(f => byKindShards[k][f].length);
    files[k] = shards;
    for (const f of shards) writeJson(join(outDir, f), byKindShards[k][f]);
  }

  // ---- categories.json: same shape, counts of what is shipped ----
  if (cats) {
    const dialects: Record<string, number> = {}, byKD: Record<string, Record<string, number>> = {}, manu: Record<string, number> = {}, st: Record<string, number> = {};
    const srcCount: Record<string, number> = {};
    for (const [k, arr] of Object.entries(byKind)) for (const e of arr) {
      dialects[e.dialect] = (dialects[e.dialect] || 0) + 1;
      (byKD[k] ||= {})[e.dialect] = (byKD[k][e.dialect] || 0) + 1;
      const m = e.manufacturer || 'unknown'; manu[m] = (manu[m] || 0) + 1;
      st[e.st || 'none'] = (st[e.st || 'none'] || 0) + 1;
      srcCount[e.source] = (srcCount[e.source] || 0) + 1;
    }
    const c = { ...cats };
    c.total = stats.kept; c.kinds = Object.fromEntries(Object.entries(byKind).map(([k, a]) => [k, a.length]).sort((a, b) => (b[1] as number) - (a[1] as number)));
    c.dialects = dialects; c.by_kind_dialect = byKD; c.manufacturers = manu; c.files = files; c.encrypted = encryptedIds.size;
    c.status_counts = st;
    if (c.sources) for (const k of Object.keys(c.sources)) c.sources[k] = { ...c.sources[k], count: srcCount[k] || 0 };
    if (c.fragments !== undefined) c.fragments = fragmentRows.length;
    if (c.retired !== undefined) c.retired = Object.keys(retiredAll?.retired ?? {}).length;
    delete c.audit; delete c.scan;
    c.web = { about: 'every source, with our generic model data and no vendor model text', ledger: 'library/licenses/sources.json' };
    writeJson(join(outDir, 'categories.json'), c);
  }

  // ---- derived model data: our own records of every id that has a catalog row or a fragment row (every source) ----
  // `known` = the ids whose source we can name: a shipped catalog row or a shipped fragments.json row.
  const known = new Set<string>([...ids, ...fragmentIds]);
  // ids the catalog lists as non-parts (helper / fragment / thermal-network subcircuits): unique to `class_of` in
  // crates/bs-models/src/live_cover.rs, never live whatever generic record they carry
  const nonParts = new Set<string>(existsSync(join(srcDir, 'non-parts.json')) ? Object.keys(readJson(join(srcDir, 'non-parts.json')).non_parts ?? {}) : []);
  const liveIds = new Set<string>();
  const shardKind = (name: string, j: Entry) => (typeof j?.kind === 'string' ? j.kind : name.replace(/\.json$/, '').replace(/-\d+$/, ''));
  // model-params/<kind>[-n].json and model-equiv/<kind>[-n].json: { models: { id: ... }, ... } merged into <kind>.json
  for (const dir of ['model-params', 'model-equiv'] as const) {
    const d = join(srcDir, dir); if (!existsSync(d)) continue;
    const merged: Record<string, Entry> = {};
    for (const f of readdirSync(d).filter(f => f.endsWith('.json') && !f.startsWith('_') && f !== 'index.json').sort()) {
      const j = readJson(join(d, f)); const k = shardKind(f, j);
      const m = (merged[k] ||= { ...j, models: {} });
      for (const [id, v] of Object.entries(j.models || {})) {
        if (!known.has(id)) { stats.dropped.records++; continue; }
        m.models[id] = v;
        if (liveRecord(dir, v as Entry) && !nonParts.has(id)) liveIds.add(id);
      }
    }
    const idx: Record<string, number> = {};
    for (const [k, j] of Object.entries(merged)) {
      const n = Object.keys(j.models).length; if (!n) continue;
      delete j.part; delete j.parts;
      if ('count' in j) j.count = n;
      if (j.classes) { const cl: Record<string, number> = {}; for (const v of Object.values<Entry>(j.models)) cl[v.class] = (cl[v.class] || 0) + 1; j.classes = cl; }
      idx[k] = writeRecords(join(outDir, dir), k, j, maxFile);
    }
    if (dir === 'model-equiv' && existsSync(join(d, 'index.json'))) {
      const i0 = readJson(join(d, 'index.json'));
      writeJson(join(outDir, dir, 'index.json'), { ...i0, count: Object.values(merged).reduce((a, j) => a + Object.keys(j.models).length, 0), kinds: idx });
    }
  }
  // ids with a live generic model (the live-cover count), and the encrypted entries that have none: the vendor model of
  // those runs only in the desktop app (web-models.json `encrypted`, ui/src/web/vendorModels.ts).
  stats.generic = [...ids].filter(id => liveIds.has(id)).length;
  const desktopOnly = [...encryptedIds].filter(id => !liveIds.has(id));
  stats.encrypted = { total: encryptedIds.size, desktopOnly: desktopOnly.length };
  // model-figures/<kind>.json: { kind, models: { id }, total }
  if (existsSync(join(srcDir, 'model-figures'))) {
    const d = join(srcDir, 'model-figures');
    for (const f of readdirSync(d).filter(f => f.endsWith('.json'))) {
      const j = readJson(join(d, f)); const o: Record<string, unknown> = {};
      for (const [id, v] of Object.entries(j.models || {})) { if (!known.has(id)) { stats.dropped.records++; continue; } o[id] = v; }
      if (!Object.keys(o).length) continue;
      writeJson(join(outDir, 'model-figures', f), { ...j, models: o, ...(typeof j.total === 'number' ? { total: Object.keys(o).length } : {}) });
    }
  }
  // picker/<name>.json: { rows: [{ id, ... }], count }: the library's own parts (a fragment is no part to pick)
  if (existsSync(join(srcDir, 'picker'))) {
    const d = join(srcDir, 'picker');
    for (const f of readdirSync(d).filter(f => f.endsWith('.json'))) {
      const j = readJson(join(d, f));
      if (Array.isArray(j.rows)) { const rows = j.rows.filter((r: Entry) => ids.has(r.id)); writeJson(join(outDir, 'picker', f), { ...j, rows, count: rows.length }); }
    }
  }
  // duplicates/<kind>.json: { entries: [{ id, keeper }], count }
  if (existsSync(join(srcDir, 'duplicates'))) {
    const d = join(srcDir, 'duplicates');
    for (const f of readdirSync(d).filter(f => f.endsWith('.json'))) {
      const j = readJson(join(d, f)); const entries = (j.entries || []).filter((r: Entry) => known.has(r.keeper));
      if (entries.length) writeJson(join(outDir, 'duplicates', f), { ...j, entries, count: entries.length });
    }
  }
  // aliases.json: old id -> keeper id; kept only when the keeper ships
  if (existsSync(join(srcDir, 'aliases.json'))) {
    const j = readJson(join(srcDir, 'aliases.json')); const a: Record<string, string> = {};
    for (const [o, n] of Object.entries<string>(j.aliases || {})) if (known.has(n)) a[o] = n;
    writeJson(join(outDir, 'aliases.json'), { ...j, aliases: a, count: Object.keys(a).length });
  }
  // retired.json: every retired entry, so a circuit that names one says why it is gone (the web app lists none of them)
  dropCards(retiredAll);
  if (retiredAll) writeJson(join(outDir, 'retired.json'), { ...retiredAll, count: Object.keys(retiredAll.retired ?? {}).length });
  // fragments.json stays out of the web catalog: the page never asks for it. Its ids are the source evidence above.
  // fragment-params/<kind>[-n].json: { kind, about, models: { id: fit } }, the live-view fits of entries taken out of the
  // library as non-parts. Both the row and the fit are ours, so every fragment's fit ships.
  if (existsSync(join(srcDir, 'fragment-params'))) {
    const d = join(srcDir, 'fragment-params');
    const merged: Record<string, Entry> = {};
    for (const f of readdirSync(d).filter(f => f.endsWith('.json') && !f.startsWith('_') && f !== 'index.json').sort()) {
      const j = readJson(join(d, f)); const k = shardKind(f, j);
      const m = (merged[k] ||= { ...j, models: {} });
      for (const [id, v] of Object.entries(j.models || {})) {
        if (!fragmentIds.has(id)) { stats.dropped.records++; continue; }
        m.models[id] = v;
      }
    }
    for (const [k, j] of Object.entries(merged)) {
      if (!Object.keys(j.models).length) continue;
      writeJson(join(outDir, 'fragment-params', `${k}.json`), j);
    }
  }
  // The page asks for params, equivalents, figures and fragment parameters of every kind it loads (and the calculators and
  // the user's own models ask for any kind): a kind that has none left, or a catalog without that folder, gets an empty
  // file of the same shape, so the console shows no 404.
  for (const dir of ['model-params', 'model-equiv', 'model-figures', 'fragment-params']) {
    for (const k of new Set([...Object.keys(byKind), ...allKinds])) {
      const f = join(outDir, dir, `${k}.json`);
      if (!existsSync(f)) writeJson(f, dir === 'model-figures' ? { kind: k, models: {}, total: 0 } : dir === 'fragment-params' ? { kind: k, models: {} } : { kind: k, models: {}, ...(dir === 'model-equiv' ? { count: 0 } : { classes: {} }) });
    }
  }
  // a catalog without the audit files (older than the model audit) still gets them, empty, so the page gets no 404
  if (!existsSync(join(outDir, 'aliases.json'))) writeJson(join(outDir, 'aliases.json'), { count: 0, aliases: {} });
  if (!existsSync(join(outDir, 'retired.json'))) writeJson(join(outDir, 'retired.json'), { count: 0, retired: {} });
  // the page reads model-equiv/index.json (the kinds that have equivalents) even when the catalog has no equivalents
  if (!existsSync(join(outDir, 'model-equiv', 'index.json'))) { mkdirSync(join(outDir, 'model-equiv'), { recursive: true }); writeJson(join(outDir, 'model-equiv', 'index.json'), { kinds: {} }); }
  // What the page needs to tell a part whose generic model is not here from one that is (ui/src/web/vendorModels.ts):
  // the ids that ship, the encrypted ids with no live generic stand-in (desktop only), and the sources whose models ship.
  // There is never vendor model text in the web app, for any source; a source's licence is on the notices page.
  const rules = [...shippedKeys].sort().map(source => ({ source, origin: ledger.get(source)?.origin ?? 'raw' }));
  writeJson(join(outDir, 'web-models.json'), { version: 1, ids: [...ids], encrypted: desktopOnly, rules });
  // datasheet-check.json: the datasheet program's results by model id, kept for the models the web catalog ships
  if (existsSync(join(srcDir, 'datasheet-check.json'))) {
    const j = readJson(join(srcDir, 'datasheet-check.json')); const m: Record<string, unknown> = {};
    for (const [id, r] of Object.entries(j.models ?? {})) if (known.has(id)) m[id] = r;
    writeJson(join(outDir, 'datasheet-check.json'), { ...j, models: m, count: Object.keys(m).length });
  }
  // not model data: the category tree and the pin conventions
  for (const f of ['taxonomy.json', 'pinouts.json']) if (existsSync(join(srcDir, f))) writeFileSync(join(outDir, f), readFileSync(join(srcDir, f)));

  const walk = (d: string, base = ''): void => { for (const e of readdirSync(d, { withFileTypes: true })) { const p = join(d, e.name); if (e.isDirectory()) walk(p, base + e.name + '/'); else stats.files[base + e.name] = statSync(p).size; } };
  walk(outDir);
  return stats;
}

/** Part keys that name or frame a model rather than carry fitted values (a placed part holds the fit's numbers next to
 *  them); `equiv` is our generic stand-in and is checked on its own. */
const REF_KEYS = new Set(['model', 'modelId', 'modelLine', 'modelText', 'lib', 'libSource', 'title', 'pinout', 'pinmap', 'equiv', 'color', 'temp', 'dtemp', 'mult', 'area', 'r1', 'r2', 'sliders', 'userModel', 'note']);

/** Does this part carry our own generic model data? An equivalent, a fitted parameter, or a model card's own values. */
function hasGeneric(q: Entry): boolean {
  if (q.equiv !== undefined && q.equiv !== null) return true;
  return Object.keys(q).some(k => !REF_KEYS.has(k) && q[k] !== null && q[k] !== undefined && typeof q[k] !== 'string');
}

/** An example .bsc for the web app: an edited copy of a vendor model (`p.modelText`) is vendor model text and is dropped
 *  at any sheet depth; our own generic data (fitted values, an equivalent) stays and is what the web live view and the
 *  web Simulate run. Returns the text and whether the circuit names a vendor model that has no generic model in the web
 *  app (the desktop app runs the vendor model). The second argument is accepted for callers that still pass the ledger
 *  rules; the source no longer decides anything here. */
export function webExample(text: string, _rules?: Map<string, Source>): { text: string; needsVendor: boolean } {
  let d: Entry;
  try { d = JSON.parse(text); } catch { return { text, needsVendor: false }; }
  let changed = false, needsVendor = false;
  const visit = (doc: Entry): void => {
    for (const p of (doc.parts ?? []) as Entry[]) {
      const q = (p?.p ?? {}) as Entry;
      const hadText = 'modelText' in q;
      if (hadText) { delete q.modelText; changed = true; }
      const vendor = hadText || typeof q.lib === 'string' || typeof q.modelId === 'string' || typeof q.model === 'string';
      if (vendor && (hadText || !hasGeneric(q))) needsVendor = true;
    }
    for (const sh of (doc.sheets ?? []) as Entry[]) if (sh?.doc && typeof sh.doc === 'object') visit(sh.doc as Entry);
  };
  visit(d);
  return changed ? { text: JSON.stringify(d, null, 2) + '\n', needsVendor } : { text, needsVendor };
}

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/** notices.html: the third-party parts of the web build and their licences. */
export function noticesPage(root: string, stats: WebStats, ledgerFile: string, version: string): string {
  const ledger = (readJson(ledgerFile).sources as Source[]).filter(s => s.status === 'allowed');
  const kept = new Map(stats.allowedSources.map(s => [s.source, s.models]));
  const lic = (rel: string) => { try { return readFileSync(join(root, '..', 'library', 'licenses', rel), 'utf8'); } catch { return ''; } };
  const models = ledger.map(s => `<section class="src"><h3>${esc(s.source)} <span class="n">${(kept.get(s.source) || 0).toLocaleString('en-US')} models in the web app</span></h3>
<p><b>Licence:</b> ${esc(s.licence)}${s.url ? ` · <a href="${esc(s.url)}" rel="noopener">${esc(s.url)}</a>` : ''}</p>
${s.notice ? `<p><b>Notice:</b> ${esc(s.notice)}</p>` : ''}
${(s.texts || []).map(t => `<details><summary>${esc(t.split('/').pop() || t)}</summary><pre>${esc(lic(t))}</pre></details>`).join('\n')}</section>`).join('\n');
  const total = stats.kept.toLocaleString('en-US');
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Notices - BetterSPICE web app</title>
<link rel="stylesheet" href="/fonts/fonts.css">
<style>
 :root{color-scheme:light dark;--bg:#fff;--fg:#1c1c1c;--mu:#5c5c5c;--ln:#d9d9d9;--ac:#c2590a}
 @media (prefers-color-scheme:dark){:root{--bg:#14161a;--fg:#e8e8e8;--mu:#a0a0a0;--ln:#34373d;--ac:#ff9a4a}}
 body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.55 Barlow,system-ui,sans-serif}
 main{max-width:860px;margin:0 auto;padding:28px 20px 60px}
 h1{font-size:26px;margin:0 0 4px} h2{font-size:19px;margin:34px 0 8px;border-bottom:1px solid var(--ln);padding-bottom:4px} h3{font-size:15px;margin:0 0 4px;font-family:"JetBrains Mono",monospace;word-break:break-all}
 .n{color:var(--mu);font:13px Barlow,sans-serif;margin-left:8px} p{margin:6px 0} a{color:var(--ac)}
 .src{border:1px solid var(--ln);border-radius:6px;padding:10px 14px;margin:10px 0} pre{white-space:pre-wrap;font:12px/1.4 "JetBrains Mono",monospace;max-height:340px;overflow:auto;background:rgba(128,128,128,.08);padding:10px;border-radius:4px}
 summary{cursor:pointer;color:var(--mu)} .back{display:inline-block;margin-bottom:14px}
</style></head><body><main>
<a class="back" href="/">&larr; Back to BetterSPICE</a>
<h1>Notices</h1>
<p>BetterSPICE web app ${esc(version)}. This page lists the third-party parts of the web app and their licences.</p>

<h2>The model library in the web app</h2>
<p>The web app lists ${total} models. ${stats.generic.toLocaleString('en-US')} of them run on our own generic models. The makers' model files are not included. The desktop app uses them.</p>
<p>These sources allow redistribution:</p>
${models}

<h2>Fonts</h2>
<p>Barlow, Copyright 2017 The Barlow Project Authors, and JetBrains Mono, Copyright 2020 The JetBrains Mono Project Authors, are licensed under the SIL Open Font License, Version 1.1. The licence texts: <a href="/fonts/LICENSE-Barlow.txt">Barlow</a>, <a href="/fonts/LICENSE-JetBrainsMono.txt">JetBrains Mono</a>.</p>

<h2>ngspice</h2>
<p>The device equations of the built-in engine (diode, bipolar, JFET, MOSFET and VDMOS models, and the voltage limiting functions) are ported from ngspice (BSD-3-Clause). The web app does not contain ngspice itself.</p>
<pre>Copyright 1985 - 2018, Regents of the University of California and others. All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.</pre>

<h2>Libraries</h2>
<p>The page is built with Preact and @preact/signals (MIT) and the Tauri JavaScript API (Apache-2.0 OR MIT). The Faust compiler of File &gt; Export Faust is libfaust in WebAssembly, from <a href="https://github.com/grame-cncm/faustwasm">faustwasm</a> (LGPL-2.1, GRAME), in a worker of its own that loads only when it is used. The engine is Rust code compiled to WebAssembly. The Rust crates it uses are permissive (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode) or MPL-2.0, as listed in the project's licence audit. A complete third-party list with every copyright line is planned.</p>
</main></body></html>
`;
}

/** The web mode plugin: runs after the bundle is written and replaces dist-web/catalog with the built one. */
export function webBuild(version: string): Plugin {
  let outDir = 'dist-web', root = '.';
  const exampleRoot = () => resolve(root, '..', 'examples').split(sep).join('/');
  return {
    name: 'betterspice-web-build',
    apply: 'build',
    enforce: 'pre',
    configResolved(c) { outDir = resolve(c.root, c.build.outDir); root = c.root; },
    // the share-preview tags (description, canonical, og:*, twitter) go into the web build's index.html only
    // and the page title a search engine shows before the app sets its own (the app then names the open file)
    transformIndexHtml: { order: 'pre', handler: (html: string) => html.replace('<title>BetterSPICE</title>', '<title>BetterSPICE: free circuit simulator in your browser</title>').replace('</head>', `  ${shareTags()}
</head>`) },
    // the examples are bundled into the page (import.meta.glob in panels/examples/data.ts): the .bsc text and the index
    load(id) {
      const f = id.split('?')[0].split(sep).join('/');
      if (!f.startsWith(exampleRoot() + '/')) return null;
      if (f.endsWith('.bsc') && id.includes('?raw')) return `export default ${JSON.stringify(webExample(readFileSync(f, 'utf8')).text)};`;
      if (f === exampleRoot() + '/index.json') {
        const idx = JSON.parse(readFileSync(f, 'utf8')) as Entry[] | Entry;
        const list = Array.isArray(idx) ? idx : idx.examples;
        for (const e of list as Entry[]) {
          const file = join(exampleRoot(), String(e.file ?? e.path ?? '').replace(/^examples\//, ''));
          if (existsSync(file) && webExample(readFileSync(file, 'utf8')).needsVendor) e.needsVendor = true;
        }
        return JSON.stringify(idx);
      }
      return null;
    },
    closeBundle() {
      const srcDir = process.env.BS_WEB_CATALOG_SRC ? resolve(process.env.BS_WEB_CATALOG_SRC) : join(root, 'public', 'catalog');
      const ledger = join(root, '..', 'library', 'licenses', 'sources.json');
      const stats = buildWebCatalog(srcDir, join(outDir, 'catalog'), ledger);
      // the PDF manual goes to R2: never in the static assets
      rmSync(join(outDir, 'manual'), { recursive: true, force: true });
      rmSync(join(outDir, 'browser-host.html'), { force: true }); // the desktop app's browser-mode host page
      copyFileSync(join(root, '..', 'web', 'og-app.png'), join(outDir, 'og-app.png')); // the share card, /og-app.png (web build only)
      // the served copy of the examples gets the same treatment as the bundled one: no vendor model text anywhere
      let needs = 0;
      const walkEx = (d: string): void => {
        for (const e of readdirSync(d, { withFileTypes: true })) {
          const p = join(d, e.name);
          if (e.isDirectory()) walkEx(p);
          else if (e.name.endsWith('.bsc')) {
            const raw = readFileSync(p, 'utf8'); const r = webExample(raw);
            if (r.needsVendor) needs++;
            if (r.text !== raw) writeFileSync(p, r.text);
          }
        }
      };
      if (existsSync(join(outDir, 'examples'))) walkEx(join(outDir, 'examples'));
      if (needs) console.log(`[web] examples: ${needs} circuits use a vendor model with no generic model in the web app`);
      writeFileSync(join(outDir, 'notices.html'), noticesPage(root, stats, ledger, version));
      const sz = Object.values(stats.files).reduce((a, b) => a + b, 0);
      console.log(`[web] catalog: ${stats.kept.toLocaleString('en-US')} models from ${stats.shippedSources.length} sources (${stats.generic.toLocaleString('en-US')} with our generic model, ${stats.encrypted.desktopOnly} encrypted desktop-only), ${(sz / 1048576).toFixed(1)} MiB in ${Object.keys(stats.files).length} files, no vendor model text`);
      if (stats.dropped.records || stats.dropped.descriptions) console.log(`[web] left out: ${stats.dropped.records.toLocaleString('en-US')} generic records with no catalog row or fragment row, ${stats.dropped.descriptions.toLocaleString('en-US')} descriptions that were vendor model text`);
      if (stats.unknownSources.length) console.log(`[web] sources missing from the ledger: ${stats.unknownSources.join(', ')}`);
      writeFileSync(join(outDir, 'catalog', '_web-build.json'), JSON.stringify({ kept: stats.kept, total: stats.total, keptByKind: stats.keptByKind, dropped: stats.dropped, generic: stats.generic, encrypted: stats.encrypted, shippedSources: stats.shippedSources, allowedSources: stats.allowedSources, unknownSources: stats.unknownSources }));
    },
  };
}
