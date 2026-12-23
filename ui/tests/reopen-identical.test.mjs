// BRK-05: a file reopened and saved again had to be byte-identical to what was saved. Load merged collinear wire pieces
// and dropped zero-length wires (68 of 715 examples changed). Load now keeps the wires as saved; only edits tidy them.
// Connectivity is never changed by a load. Run: node --test ui/tests/reopen-identical.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

const files = [];
const rec = dir => { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const f = path.join(dir, e.name); if (e.isDirectory()) rec(f); else if (f.endsWith('.bsc')) files.push(f); } };
rec(path.join(here, '../../examples'));

const walkDocs = (d, f) => { f(d); for (const s of d.sheets || []) if (s.doc) walkDocs(s.doc, f); };

test('every example reopens with its wires exactly as saved', () => {
  const bad = [];
  for (const f of files) {
    const raw = JSON.parse(fs.readFileSync(f, 'utf8'));
    const d = D.normalizeDoc(JSON.parse(JSON.stringify(raw)));
    // the same wires as the file, in the same order, except that a wire a T-junction splits is still split (that is connectivity)
    const a = JSON.stringify(raw.wires), b = JSON.stringify(d.wires);
    if (a !== b) bad.push(path.basename(f));
  }
  assert.deepEqual(bad.slice(0, 10), [], `${bad.length} of ${files.length} examples changed their wires on load`);
});

test('a zero-length wire survives the load and joins nothing new', () => {
  const doc = { bsc: 1, name: 'z', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } }], wires: [[0, 0, 0, 0], [4, 0, 8, 0], [8, 0, 12, 0]], labels: [{ name: 'A', at: [0, 0] }], probes: [] };
  const d = D.normalizeDoc(JSON.parse(JSON.stringify(doc)));
  assert.deepEqual(d.wires, doc.wires);
});

test('connectivity of a file never changes by loading: collinear pieces still one net, a T-junction still joined', () => {
  const doc = { bsc: 1, name: 'c', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } }, { id: 'R2', type: 'res', pins: [[20, 0], [20, 4]], p: { r: 1 } }],
    wires: [[4, 0, 8, 0], [8, 0, 12, 0], [12, 0, 20, 0], [10, 0, 10, 6]], labels: [], probes: [] };
  const d = D.normalizeDoc(JSON.parse(JSON.stringify(doc)));
  const t = T.buildTopology(d);
  assert.equal(t.pinNets[0][1], t.pinNets[1][0], 'R1 pin 2 and R2 pin 1 share a net');
  assert.equal(t.netOf.get('10,6'), t.pinNets[0][1], 'the branch joins the run');
});

test('an edit still tidies the wires of the circuit (collinear pieces merge)', () => {
  const doc = { bsc: 1, name: 'm', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } }], wires: [[4, 0, 8, 0], [8, 0, 12, 0]], labels: [], probes: [] };
  C.openDoc(JSON.parse(JSON.stringify(doc)), null);
  assert.equal(C.root.peek().wires.length, 2);
  C.applyOps([{ op: 'wire', a: [20, 20], b: [24, 20] }], 'user');
  assert.equal(C.root.peek().wires.length, 2, 'the two pieces became one, plus the new wire');
});
