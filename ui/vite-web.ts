// The hosted web app build (`npm run build:web`, vite --mode web): filters the model catalog at build time and writes the
// notices page. Nothing here runs in the desktop build or the plain browser build.
//
// The web app may ship only model data from sources the licence ledger (library/licenses/sources.json) marks "allowed",
// and no Cadence-encrypted model. Model data is the models-*.json entries and everything derived from a vendor model:
// model-params, model-equiv, model-figures, picker rows, fragments, fragment-params, aliases and duplicates. File formats
// stay as they are, so the UI reads them unchanged. Source files in public/catalog are never touched; the output is filtered.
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
  total: number; kept: number; keptByKind: Record<string, number>;
  dropped: { notAllowed: number; encrypted: number };
  droppedBySource: Record<string, { status: string; models: number }>;
  unknownSources: string[];
  allowedSources: { source: string; models: number }[];
  files: Record<string, number>;
}

const readJson = (p: string) => JSON.parse(readFileSync(p, 'utf8'));
const writeJson = (p: string, v: unknown) => { mkdirSync(join(p, '..'), { recursive: true }); writeFileSync(p, JSON.stringify(v)); };

/** Is this catalog entry's file inside what the ledger allows for its source? */
function fileAllowed(s: Source, e: Entry): boolean {
  const rel = e.source === 'raw' || e.source === 'rawfix' ? String(e.file).split('/').slice(1).join('/') : String(e.file);
  if (s.allow_prefixes && !s.allow_prefixes.some(p => rel.startsWith(p))) return false;
  if (s.exclude_prefixes && s.exclude_prefixes.some(p => rel.startsWith(p))) return false;
  return true;
}

/** Filter ui/public/catalog (or `srcDir`) into `outDir`. Exported for tests and for `node`-driven checks. */
export function buildWebCatalog(srcDir: string, outDir: string, ledgerFile: string): WebStats {
  const ledger = new Map<string, Source>();
  for (const s of (readJson(ledgerFile).sources as Source[])) ledger.set(s.source, s);
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });
  const stats: WebStats = { total: 0, kept: 0, keptByKind: {}, dropped: { notAllowed: 0, encrypted: 0 }, droppedBySource: {}, unknownSources: [], allowedSources: [], files: {} };
  const unknown = new Set<string>();
  const allowedModels = (e: Entry) => { const s = ledger.get(sourceKey(e.source, e.file)); return !!s && s.status === 'allowed' && fileAllowed(s, e); };

  // ---- models-*.json -> models-<kind>.json, one file per kind (the first shard name of the kind) ----
  const cats = existsSync(join(srcDir, 'categories.json')) ? readJson(join(srcDir, 'categories.json')) : null;
  const byKind: Record<string, Entry[]> = {};
  const ids = new Set<string>();
  const keptBySource: Record<string, number> = {};
  const encryptedIds: string[] = [];
  const allKinds = new Set<string>(); // every kind in the source catalog, kept or not (the page may ask for any)
  const modelFiles = readdirSync(srcDir).filter(f => /^models(-.*)?\.json$/.test(f)).sort();
  for (const f of modelFiles) {
    const arr = readJson(join(srcDir, f)) as Entry[];
    for (const e of arr) {
      stats.total++;
      if (e.kind) allKinds.add(e.kind);
      const key = sourceKey(e.source, e.file);
      const s = ledger.get(key);
      if (!s) unknown.add(key);
      if (e.encrypted === true || e.st === 'e' || e.st === 'p') encryptedIds.push(e.id);
      const drop = (why: string) => {
        const d = (stats.droppedBySource[key] ||= { status: s ? s.status : 'unknown', models: 0 }); d.models++;
        if (why === 'enc') stats.dropped.encrypted++; else stats.dropped.notAllowed++;
      };
      if (!s || s.status !== 'allowed' || !fileAllowed(s, e)) { drop('src'); continue; }
      // Cadence-encrypted: the catalog's `encrypted` flag (models-*.json, "encrypted":true) and the baked `st` status
      // "e" (encrypted, no PSpice) or "p" (encrypted, runs in PSpice, desktop only) - categories.json "status_counts"
      if (e.encrypted === true || e.st === 'e' || e.st === 'p') { drop('enc'); continue; }
      (byKind[e.kind] ||= []).push(e); ids.add(e.id); keptBySource[key] = (keptBySource[key] || 0) + 1;
      stats.kept++; stats.keptByKind[e.kind] = (stats.keptByKind[e.kind] || 0) + 1;
    }
  }
  stats.unknownSources = [...unknown].sort();
  stats.allowedSources = Object.entries(keptBySource).map(([source, models]) => ({ source, models })).sort((a, b) => b.models - a.models);
  // a stand-in that was dropped must not stay referenced
  for (const arr of Object.values(byKind)) for (const e of arr) if (e.replacedBy && !ids.has(e.replacedBy.id)) delete e.replacedBy;
  const firstShard = (k: string) => (cats?.files?.[k]?.[0] as string | undefined) ?? `models-${k}.json`;
  const files: Record<string, string[]> = {};
  for (const [k, arr] of Object.entries(byKind)) { files[k] = [firstShard(k)]; writeJson(join(outDir, files[k][0]), arr); }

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
    c.dialects = dialects; c.by_kind_dialect = byKD; c.manufacturers = manu; c.files = files; c.encrypted = 0;
    c.status_counts = st;
    if (c.sources) for (const k of Object.keys(c.sources)) c.sources[k] = { ...c.sources[k], count: srcCount[k] || 0 };
    if (c.fragments !== undefined) c.fragments = 0;
    if (c.retired !== undefined) c.retired = 0;
    delete c.audit; delete c.scan;
    c.web = { about: 'filtered for the web app: only models from sources the licence ledger allows, no encrypted models', ledger: 'library/licenses/sources.json' };
    writeJson(join(outDir, 'categories.json'), c);
  }

  // ---- derived model data ----
  const shardKind = (name: string, j: Entry) => (typeof j?.kind === 'string' ? j.kind : name.replace(/\.json$/, '').replace(/-\d+$/, ''));
  // model-params/<kind>[-n].json and model-equiv/<kind>[-n].json: { models: { id: ... }, ... } merged into <kind>.json
  for (const dir of ['model-params', 'model-equiv']) {
    const d = join(srcDir, dir); if (!existsSync(d)) continue;
    const merged: Record<string, Entry> = {};
    for (const f of readdirSync(d).filter(f => f.endsWith('.json') && !f.startsWith('_') && f !== 'index.json').sort()) {
      const j = readJson(join(d, f)); const k = shardKind(f, j);
      const m = (merged[k] ||= { ...j, models: {} });
      for (const [id, v] of Object.entries(j.models || {})) if (ids.has(id)) m.models[id] = v;
    }
    const idx: Record<string, number> = {};
    for (const [k, j] of Object.entries(merged)) {
      const n = Object.keys(j.models).length; if (!n) continue;
      delete j.part; delete j.parts;
      if ('count' in j) j.count = n;
      if (j.classes) { const cl: Record<string, number> = {}; for (const v of Object.values<Entry>(j.models)) cl[v.class] = (cl[v.class] || 0) + 1; j.classes = cl; }
      writeJson(join(outDir, dir, `${k}.json`), j); idx[k] = 1;
    }
    if (dir === 'model-equiv' && existsSync(join(d, 'index.json'))) {
      const i0 = readJson(join(d, 'index.json'));
      writeJson(join(outDir, dir, 'index.json'), { ...i0, count: Object.values(merged).reduce((a, j) => a + Object.keys(j.models).length, 0), kinds: idx });
    }
  }
  // model-figures/<kind>.json: { kind, models: { id }, total }
  if (existsSync(join(srcDir, 'model-figures'))) {
    const d = join(srcDir, 'model-figures');
    for (const f of readdirSync(d).filter(f => f.endsWith('.json'))) {
      const j = readJson(join(d, f)); const o: Record<string, unknown> = {};
      for (const [id, v] of Object.entries(j.models || {})) if (ids.has(id)) o[id] = v;
      if (!Object.keys(o).length) continue;
      writeJson(join(outDir, 'model-figures', f), { ...j, models: o, ...(typeof j.total === 'number' ? { total: Object.keys(o).length } : {}) });
    }
  }
  // picker/<name>.json: { rows: [{ id, ... }], count }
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
      const j = readJson(join(d, f)); const entries = (j.entries || []).filter((r: Entry) => ids.has(r.keeper));
      if (entries.length) writeJson(join(outDir, 'duplicates', f), { ...j, entries, count: entries.length });
    }
  }
  // aliases.json: old id -> keeper id; kept only when the keeper ships
  if (existsSync(join(srcDir, 'aliases.json'))) {
    const j = readJson(join(srcDir, 'aliases.json')); const a: Record<string, string> = {};
    for (const [o, n] of Object.entries<string>(j.aliases || {})) if (ids.has(n)) a[o] = n;
    writeJson(join(outDir, 'aliases.json'), { ...j, aliases: a, count: Object.keys(a).length });
  }
  // retired.json: retired entries are vendor parts that were taken out of the catalog; the web app lists none of them
  if (existsSync(join(srcDir, 'retired.json'))) {
    const j = readJson(join(srcDir, 'retired.json'));
    writeJson(join(outDir, 'retired.json'), { ...j, retired: {}, count: 0 });
  }
  // fragments.json: [{ id, source, file, ... }], the pipeline's per-definition list; filtered by the same source rule.
  // The rows are also the licence evidence for fragment-params: those fits are keyed by catalog id, and a non-part
  // (tools/model-index/nonparts_apply.py) is in no models-*.json shard, so only its fragment row names its source.
  const fragmentIds = new Set<string>();
  if (existsSync(join(srcDir, 'fragments.json'))) {
    const j = readJson(join(srcDir, 'fragments.json')) as Entry[];
    const kept = j.filter(e => allowedModels(e) && e.encrypted !== true);
    for (const e of kept) if (typeof e.id === 'string') fragmentIds.add(e.id);
    writeJson(join(outDir, 'fragments.json'), kept);
  }
  // fragment-params/<kind>[-n].json: { kind, about, models: { id: fit } }, the live-view fits of entries taken out of the
  // library as non-parts. The page reads fragment-params/<kind>.json after model-params/<kind>.json; a fit ships only when
  // its entry is an allowed, non-encrypted fragment row (a fit whose id has no row has no licence evidence and is left out).
  if (existsSync(join(srcDir, 'fragment-params'))) {
    const d = join(srcDir, 'fragment-params');
    const merged: Record<string, Entry> = {};
    for (const f of readdirSync(d).filter(f => f.endsWith('.json') && !f.startsWith('_') && f !== 'index.json').sort()) {
      const j = readJson(join(d, f)); const k = shardKind(f, j);
      const m = (merged[k] ||= { ...j, models: {} });
      for (const [id, v] of Object.entries(j.models || {})) if (fragmentIds.has(id)) m.models[id] = v;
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
  // What the page needs to tell a part whose vendor model is not here from one that is (ui/src/web/vendorModels.ts):
  // the ids that ship, the ids of Cadence-encrypted entries (hashes only), and the rules of the allowed sources.
  const rules = [...ledger.values()].filter(s => s.status === 'allowed').map(s => ({ source: s.source, origin: s.origin, ...(s.allow_prefixes ? { allow: s.allow_prefixes } : {}), ...(s.exclude_prefixes ? { exclude: s.exclude_prefixes } : {}) }));
  writeJson(join(outDir, 'web-models.json'), { version: 1, ids: [...ids], encrypted: encryptedIds, rules });
  // datasheet-check.json: the datasheet program's results by model id, kept for the models the web catalog kept
  if (existsSync(join(srcDir, 'datasheet-check.json'))) {
    const j = readJson(join(srcDir, 'datasheet-check.json')); const m: Record<string, unknown> = {};
    for (const [id, r] of Object.entries(j.models ?? {})) if (ids.has(id)) m[id] = r;
    writeJson(join(outDir, 'datasheet-check.json'), { ...j, models: m, count: Object.keys(m).length });
  }
  // not model data: the category tree and the pin conventions
  for (const f of ['taxonomy.json', 'pinouts.json']) if (existsSync(join(srcDir, f))) writeFileSync(join(outDir, f), readFileSync(join(srcDir, f)));

  const walk = (d: string, base = ''): void => { for (const e of readdirSync(d, { withFileTypes: true })) { const p = join(d, e.name); if (e.isDirectory()) walk(p, base + e.name + '/'); else stats.files[base + e.name] = statSync(p).size; } };
  walk(outDir);
  return stats;
}

/** Does this part name a vendor model (lib path) that the web app does not ship? Parts that name no lib are not judged. */
function vendorMissing(rules: Map<string, Source>, p: Entry): boolean {
  const q = (p.p ?? {}) as Entry;
  if (typeof q.lib !== 'string' || !q.lib) return false;
  const src = typeof q.libSource === 'string' ? q.libSource : 'raw';
  const s = rules.get(sourceKey(src, q.lib));
  return !(s && s.status === 'allowed' && fileAllowed(s, { source: src, file: q.lib }));
}
const ledgerMap = (ledgerFile: string) => new Map((readJson(ledgerFile).sources as Source[]).map(s => [s.source, s]));

/** An example .bsc for the web app: a part with a vendor model that does not ship loses its embedded live-view
 *  equivalent (a fit made from that vendor model), so the web app holds no model data from it. Returns the text and
 *  whether the circuit needs a vendor model. */
export function webExample(text: string, rules: Map<string, Source>): { text: string; needsVendor: boolean } {
  let d: Entry;
  try { d = JSON.parse(text); } catch { return { text, needsVendor: false }; }
  let hit = false;
  for (const p of d.parts ?? []) if (vendorMissing(rules, p)) { hit = true; if (p.p && 'equiv' in p.p) delete p.p.equiv; }
  return hit ? { text: JSON.stringify(d, null, 2) + '\n', needsVendor: true } : { text, needsVendor: false };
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
<p>The web app has ${total} models, all from open sources. A source is included only when its licence allows redistribution. Models from makers (Texas Instruments, Murata, Infineon and others) are not included, and no Cadence-encrypted model is included. The desktop app can use the full vendor library. The licence ledger for this is <code>library/licenses/sources.json</code> in the source repository.</p>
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

/** The web mode plugin: runs after the bundle is written and replaces dist-web/catalog with the filtered one. */
export function webBuild(version: string): Plugin {
  let outDir = 'dist-web', root = '.';
  let rules: Map<string, Source> | null = null;
  const ledgerOf = () => (rules ||= ledgerMap(join(root, '..', 'library', 'licenses', 'sources.json')));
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
      if (f.endsWith('.bsc') && id.includes('?raw')) return `export default ${JSON.stringify(webExample(readFileSync(f, 'utf8'), ledgerOf()).text)};`;
      if (f === exampleRoot() + '/index.json') {
        const idx = JSON.parse(readFileSync(f, 'utf8')) as Entry[] | Entry;
        const list = Array.isArray(idx) ? idx : idx.examples;
        for (const e of list as Entry[]) {
          const file = join(exampleRoot(), String(e.file ?? e.path ?? '').replace(/^examples\//, ''));
          if (existsSync(file) && webExample(readFileSync(file, 'utf8'), ledgerOf()).needsVendor) e.needsVendor = true;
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
      // the served copy of the examples gets the same treatment as the bundled one
      let needs = 0;
      const walkEx = (d: string): void => {
        for (const e of readdirSync(d, { withFileTypes: true })) {
          const p = join(d, e.name);
          if (e.isDirectory()) walkEx(p);
          else if (e.name.endsWith('.bsc')) { const r = webExample(readFileSync(p, 'utf8'), ledgerOf()); if (r.needsVendor) { needs++; writeFileSync(p, r.text); } }
        }
      };
      if (existsSync(join(outDir, 'examples'))) walkEx(join(outDir, 'examples'));
      if (needs) console.log(`[web] examples: ${needs} circuits use a vendor model that is not in the web app`);
      writeFileSync(join(outDir, 'notices.html'), noticesPage(root, stats, ledger, version));
      const sz = Object.values(stats.files).reduce((a, b) => a + b, 0);
      const drop = Object.values(stats.droppedBySource).reduce((a, b) => a + b.models, 0);
      console.log(`[web] catalog: ${stats.kept.toLocaleString('en-US')} of ${stats.total.toLocaleString('en-US')} models kept (${(sz / 1048576).toFixed(1)} MiB in ${Object.keys(stats.files).length} files), dropped ${drop.toLocaleString('en-US')} (${stats.dropped.encrypted} encrypted of allowed sources)`);
      if (stats.unknownSources.length) console.log(`[web] sources missing from the ledger (treated as unknown): ${stats.unknownSources.join(', ')}`);
      writeFileSync(join(outDir, 'catalog', '_web-build.json'), JSON.stringify({ kept: stats.kept, total: stats.total, keptByKind: stats.keptByKind, dropped: stats.dropped, allowedSources: stats.allowedSources, unknownSources: stats.unknownSources }));
    },
  };
}
