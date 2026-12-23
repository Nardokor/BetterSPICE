// W3G (audit item 1.6): the editor's flattening (editor/flatten.ts) and netlisting (engine/topology.ts) against the shared
// vector file tests/fixtures/parity-hier.json, which crates/bs-engine/tests/parity_hier.rs reads for the Rust copy
// (hier.rs and the netlister). Each case is a hierarchical document and the nets docs/SYMBOLS.md "Connectivity rules" give it.
// Run: node --test ui/tests/parity-hier.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { flatten } = await vite.ssrLoadModule('/src/editor/flatten.ts');
const { buildTopology } = await vite.ssrLoadModule('/src/engine/topology.ts');
const vec = JSON.parse(readFileSync(new URL('../../tests/fixtures/parity-hier.json', import.meta.url), 'utf8'));

/** the nets of a flat document as sorted pin lists ("S1/R1.0"), only of the pins in `want`; and the pins on net 0 */
function netsOf(flat, want) {
  const t = buildTopology(flat), by = new Map(), ground = [];
  flat.parts.forEach((p, i) => p.pins.forEach((_, k) => {
    const key = `${p.id}.${k}`;
    if (!want.has(key)) return;
    const n = t.pinNets[i][k];
    if (n === 0 && t.hasGround) ground.push(key);
    else { if (!by.has(n)) by.set(n, []); by.get(n).push(key); }
  }));
  const nets = [...by.values()].map(g => g.sort()).sort((a, b) => a[0] < b[0] ? -1 : 1);
  return { nets, ground: ground.sort() };
}

test('flatten.ts and topology.ts give every vector net', () => {
  assert.ok(vec.cases.length >= 10, `the vector file lost cases: ${vec.cases.length}`);
  const bad = [];
  for (const c of vec.cases) {
    const flat = flatten(structuredClone(c.doc)).doc;
    const ids = flat.parts.filter(p => p.type !== 'gnd').map(p => p.id).sort();
    const want = new Set([...c.nets.flat(), ...c.ground]);
    const missing = c.parts.filter(id => !ids.includes(id)), extra = ids.filter(id => !c.parts.includes(id));
    if (missing.length || extra.length) bad.push(`${c.name}: parts missing ${missing}, not expected ${extra}`);
    const got = netsOf(flat, want), exp = [...c.nets].map(g => [...g].sort()).sort((a, b) => a[0] < b[0] ? -1 : 1);
    if (JSON.stringify(got.nets) !== JSON.stringify(exp)) bad.push(`${c.name}: nets ${JSON.stringify(got.nets)}, want ${JSON.stringify(exp)}`);
    if (JSON.stringify(got.ground) !== JSON.stringify(c.ground)) bad.push(`${c.name}: ground ${JSON.stringify(got.ground)}, want ${JSON.stringify(c.ground)}`);
  }
  assert.deepEqual(bad, []);
});
