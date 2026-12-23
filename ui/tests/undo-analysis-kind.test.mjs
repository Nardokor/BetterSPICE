// BRK-06: the Simulate analysis kind (doc.sim.analysis) is bookkeeping of the view, not an edit (it is set with history: false).
// Undo and Redo used to restore the kind the document had when each step was taken, so the file said "tran" while the panel
// showed "op", and undoing back to the saved state read as unsaved. It is carried through undo and redo like a slider range:
// the kind last chosen stays, whatever step you go to, and undoing back to the saved circuit still reads as saved.
// BRK-04: the undo history keeps up to 300 steps for a big circuit, more for a small one, and says once when it drops steps.
// Run: node --test ui/tests/undo-analysis-kind.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const U = await vite.ssrLoadModule('/src/state/ui.ts');

const base = () => ({ bsc: 1, name: 't', sim: { analysis: 'tran' }, parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [] });
const setR = v => C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: v }], 'user');
const kind = k => C.applyOps({ op: 'set', id: '$doc', key: 'sim.analysis', value: k }, 'user', { history: false, silent: true });
const strip = d => { const x = JSON.parse(JSON.stringify(d)); delete x.sim.analysis; return JSON.stringify(x); };

test('undo and redo keep the analysis kind last chosen, and the rest is exact', () => {
  C.openDoc(base(), 'C:/x/t.bsc');
  const start = strip(C.root.peek());
  setR(2000); const s1 = strip(C.root.peek());
  kind('op');
  setR(3000); const s2 = strip(C.root.peek());
  kind('ac');
  while (C.undo()) { assert.equal(C.root.peek().sim.analysis, 'ac'); }
  assert.equal(strip(C.root.peek()), start);
  assert.equal(C.dirty.peek(), false, 'undone back to the saved circuit: saved');
  C.redo(); assert.equal(strip(C.root.peek()), s1); assert.equal(C.root.peek().sim.analysis, 'ac');
  while (C.redo()) { assert.equal(C.root.peek().sim.analysis, 'ac'); }
  assert.equal(strip(C.root.peek()), s2);
  assert.equal(C.dirty.peek(), true);
});

test('a kind chosen on an unedited circuit stays unedited through edit and undo', () => {
  C.openDoc(base(), 'C:/x/t.bsc');
  kind('dc'); assert.equal(C.dirty.peek(), false);
  setR(5); C.undo();
  assert.equal(C.root.peek().sim.analysis, 'dc'); assert.equal(C.dirty.peek(), false);
});

test('the history keeps more than 300 steps of a small circuit and says once when it drops the oldest', () => {
  C.openDoc(base(), 'C:/x/t.bsc');
  const limit = C.historyLimit(C.root.peek());
  assert.ok(limit > 300 && limit <= 2000, `small circuit limit ${limit}`);
  const toasts0 = U.toasts.peek().length;
  for (let i = 0; i < limit + 20; i++) setR(1000 + i);
  let n = 0; while (C.undo()) n++;
  assert.equal(n, limit);
  const msgs = U.toasts.peek().filter(t => /undo history/i.test(t.text));
  assert.equal(msgs.length, 1, 'one notice');
  assert.match(msgs[0].text, new RegExp(String(limit)));
  void toasts0;
});

test('a big circuit keeps the old 300 so memory stays bounded', () => {
  const d = base();
  for (let i = 0; i < 1200; i++) d.wires.push([100 + i * 2, 0, 101 + i * 2, 0]);
  C.openDoc(d, 'C:/x/big.bsc');
  assert.equal(C.historyLimit(C.root.peek()), 300);
});
