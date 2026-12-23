// Updates the model counts in sources.json from a catalog folder and adds new catalog sources as "unknown".
// The corrected copies of `rawfix/dsfix` carry their original (`entry.original`): that source gets `made_from`, the copies
// per original source, and the strictest status among them ("allowed" only when every original is).
// Usage: node library/licenses/refresh-counts.mjs [catalog dir]   (default ui/public/catalog)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = process.argv[2] || path.join(here, '..', '..', 'ui', 'public', 'catalog');
const file = path.join(here, 'sources.json');
const doc = JSON.parse(fs.readFileSync(file, 'utf8'));
const keyOf = (src, f) => { const top = f.split('/')[0]; return src === 'raw' ? top : src === 'rawfix' ? 'rawfix/' + top : src; };

const COPIES = 'rawfix/dsfix';
const seen = new Map();
for (const f of fs.readdirSync(dir).filter(f => /^models-.*\.json$/.test(f))) {
  for (const e of JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'))) {
    const k = keyOf(e.source, e.file);
    const o = seen.get(k) || { n: 0, enc: 0, origin: e.source, from: {} };
    o.n++; if (e.encrypted) o.enc++;
    if (k === COPIES) { const from = e.original ? keyOf(e.original.source, e.original.file) : 'no original named'; o.from[from] = (o.from[from] || 0) + 1; }
    seen.set(k, o);
  }
}
const by = new Map(doc.sources.map(s => [s.source, s]));
let added = 0;
for (const [k, o] of seen) {
  let s = by.get(k);
  if (!s) {
    s = { source: k, origin: o.origin, models: 0, models_in_committed_catalog: 0, encrypted_models: 0, status: 'unknown', licence: 'none found', evidence: 'New source: no licence file or terms read yet.' };
    doc.sources.push(s); by.set(k, s); added++;
  }
  s.models = o.n; s.encrypted_models = o.enc;
  if (k === COPIES) {
    s.made_from = Object.fromEntries(Object.entries(o.from).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])));
    const st = Object.keys(s.made_from).map(f => by.get(f)?.status ?? 'unknown');
    s.status = st.includes('not-allowed') ? 'not-allowed' : st.includes('unknown') ? 'unknown' : 'allowed';
  }
}
for (const s of doc.sources) if (!seen.has(s.source)) { s.models = 0; s.encrypted_models = 0; }
doc.sources.sort((a, b) => b.models - a.models || a.source.localeCompare(b.source));
doc.generated = new Date().toISOString().slice(0, 10);
fs.writeFileSync(file, JSON.stringify(doc, null, 1) + '\n');
const tot = {};
for (const s of doc.sources) { const t = tot[s.status] || (tot[s.status] = { sources: 0, models: 0 }); t.sources++; t.models += s.models; }
console.log(`${doc.sources.length} sources (${added} new)`, JSON.stringify(tot));
