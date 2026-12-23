// BRK-01: the open file changing on disk. A touch (same text) never reloads; a real change reloads a clean tab; with
// unsaved edits the edits stay and a notice offers the disk version. Run: node --test ui/tests/disk-change.test.mjs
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

const base = () => ({ bsc: 1, name: 't', parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [] });
const r1 = () => C.root.peek().parts.find(p => p.id === 'R1').p.r;
const withR = r => { const d = base(); d.parts[1].p.r = r; return d; };
const open = () => { const d = base(); C.openDoc(d, 'C:/x/t.bsc'); return C.serialize(); };
const edit = () => C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 777 }], 'user');

test('a touch (same text as saved) changes nothing, even with unsaved edits', () => {
  const saved = open(); edit();
  assert.equal(C.dirty.peek(), true);
  assert.equal(C.diskChanged(saved), 'same');
  assert.equal(r1(), 777); assert.equal(C.dirty.peek(), true);
});

test('same content with other formatting changes nothing', () => {
  open(); edit();
  assert.equal(C.diskChanged(JSON.stringify(base())), 'same');
  assert.equal(r1(), 777);
});

test('a clean tab reloads when the disk really changed', () => {
  open();
  assert.equal(C.diskChanged(JSON.stringify(withR(999))), 'reloaded');
  assert.equal(r1(), 999); assert.equal(C.dirty.peek(), false);
});

test('with unsaved edits a real disk change keeps the edits and offers the disk version', () => {
  open(); edit();
  const before = U.toasts.peek().length;
  const text = JSON.stringify(withR(999));
  assert.equal(C.diskChanged(text), 'conflict');
  assert.equal(r1(), 777); assert.equal(C.dirty.peek(), true);
  const t = U.toasts.peek().at(-1);
  assert.equal(U.toasts.peek().length, Math.min(3, before + 1));
  assert.match(t.text, /unsaved edits/); assert.equal(t.action.label, 'Load the disk version');
  // the same disk version again does not stack another notice
  const n = U.toasts.peek().length;
  C.diskChanged(text);
  assert.equal(U.toasts.peek().length, n);
  // the action loads the disk version as one undo step
  t.action.run();
  assert.equal(r1(), 999);
  C.undo();
  assert.equal(r1(), 777);
});

test('the watcher in the bridge goes through diskChanged', async () => {
  const fs = await import('node:fs');
  const b = fs.readFileSync(path.join(here, '../src/agent/bridge.ts'), 'utf8');
  assert.ok(b.includes('C.diskChanged(text, path)'));
  assert.ok(!b.includes("text !== C.serialize()"));
});
