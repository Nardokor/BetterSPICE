// W3G (audit item 1.6): the editor's document ops (editor/docops.ts) against the shared vector file
// tests/fixtures/parity-docops.json, which crates/bs-cli/tests/parity_docops.rs reads for the headless copy (doc.rs). Each
// case is a document, a batch of ops and the document they must give (or a refusal), by the op table of
// docs/AGENT_API.md and the symbol layouts of docs/SYMBOLS.md.
// Run: node --test ui/tests/parity-docops.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const vec = JSON.parse(readFileSync(new URL('../../tests/fixtures/parity-docops.json', import.meta.url), 'utf8'));

/** the compared part of a document: parts, undirected wires, labels and probes (a pair id only as "paired") */
export function project(d) {
  const parts = d.parts.map(p => ({ id: p.id, type: p.type, pins: p.pins, p: p.p ?? {}, ...(p.variant != null ? { variant: p.variant } : {}), ...(p.bypass != null ? { bypass: p.bypass } : {}) }));
  const wires = d.wires.map(w => { const a = [w[0], w[1]], b = [w[2], w[3]]; const [u, v] = a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1]) ? [a, b] : [b, a]; return `${u},${v}`; }).sort();
  const labels = d.labels.map(l => `${l.name}@${l.at[0]},${l.at[1]}`).sort();
  const probes = d.probes.map(p => ({ label: p.label, kind: p.kind, ...(p.at != null ? { at: p.at } : {}), ...(p.part != null ? { part: p.part } : {}), ...(p.pin != null ? { pin: p.pin } : {}), ...(p.pair != null ? { paired: true } : {}) }));
  return { parts, wires, labels, probes };
}
/** the keys of an object in sorted order all the way down, so two equal documents print the same */
const canon = v => Array.isArray(v) ? v.map(canon) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map(k => [k, canon(v[k])])) : v;

test('docops.ts gives every vector document', () => {
  assert.ok(vec.cases.length >= 25, `the vector file lost cases: ${vec.cases.length}`);
  const bad = [];
  for (const c of vec.cases) {
    let d = D.normalizeDoc(structuredClone(c.doc)), err = null;
    try { for (const op of c.ops) d = D.applyOp(d, structuredClone(op)).doc; } catch (e) { err = String(e?.message ?? e); }
    if (c.expect.error) { if (!err) bad.push(`${c.name}: applied, want a refusal`); continue; }
    if (err) { bad.push(`${c.name}: refused (${err}), want a document`); continue; }
    const got = project(d);
    for (const k of ['parts', 'wires', 'labels', 'probes']) {
      const g = JSON.stringify(canon(got[k])), w = JSON.stringify(canon(c.expect[k]));
      if (g !== w) bad.push(`${c.name}: ${k} ${g}, want ${w}`);
    }
  }
  assert.deepEqual(bad, []);
});
