// The Analysis plot's zoom kept per analysis tab and per way of showing it (panels/analysis/viewMemory.ts): another tab,
// view or layout and back shows the view as left; a key seen first takes its tab's last x window; a new run keeps the
// window where it covers it; another circuit forgets them. Run: node --test ui/tests/view-memory.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/panels/analysis/viewMemory.ts');

test('each tab and view keeps its own zoom: switching away and back gives it back exactly', () => {
  M.clearViews();
  const zoom = { x: [0.0013, 0.0024], y: [[1.8, 4.05], null], y2: [] };
  M.keepView('tran|analysis|unit', zoom);
  M.keepView('ac|analysis|', { x: [100, 1e5], y: [], y2: [] });
  assert.deepEqual(M.viewOf('tran|analysis|unit'), zoom);
  assert.deepEqual(M.viewOf('ac|analysis|'), { x: [100, 1e5], y: [], y2: [] });
  // the Split view's plot zoomed on its own; the Analysis view's stays as left
  M.keepView('tran|split|unit', { x: [0.002, 0.003], y: [], y2: [] });
  assert.deepEqual(M.viewOf('tran|analysis|unit'), zoom);
  assert.deepEqual(M.viewOf('tran|split|unit').x, [0.002, 0.003]);
});

test('a view never shown starts at the x window last shown for the same tab, its charts fitted; never another tab\'s', () => {
  M.clearViews();
  M.keepView('tran|analysis|unit', { x: [1, 2], y: [[0, 1]], y2: [] });
  assert.deepEqual(M.viewOf('tran|split|unit'), { x: [1, 2], y: [], y2: [] });
  assert.deepEqual(M.viewOf('tran|analysis|one'), { x: [1, 2], y: [], y2: [] });
  assert.deepEqual(M.viewOf('ac|analysis|'), { x: null, y: [], y2: [] });
  assert.deepEqual(M.viewOf('dc|popout|unit'), { x: null, y: [], y2: [] });
});

test('the kept view is a copy: later changes of the caller\'s arrays do not change it', () => {
  M.clearViews();
  const y = [[0, 1]];
  M.keepView('tran|analysis|unit', { x: [1, 2], y, y2: [] });
  y[0] = [5, 6];
  assert.deepEqual(M.viewOf('tran|analysis|unit').y, [[0, 1]]);
});

test('a new run: the window stays where the run covers it, is cut to what it covers, and fits when nothing is left', () => {
  assert.deepEqual(M.clipToSpan([0.001, 0.002], [0, 0.005]), [0.001, 0.002]);
  assert.deepEqual(M.clipToSpan([0.004, 0.006], [0, 0.005]), [0.004, 0.005]);
  assert.equal(M.clipToSpan([0.006, 0.007], [0, 0.005]), null);
  assert.equal(M.clipToSpan(null, [0, 0.005]), null);
  const w = [0.001, 0.002];
  assert.equal(M.clipToSpan(w, [0, 1]), w);
});

test('another circuit forgets every kept view', () => {
  M.keepView('tran|analysis|unit', { x: [1, 2], y: [], y2: [] });
  M.clearViews();
  assert.deepEqual(M.viewOf('tran|analysis|unit'), { x: null, y: [], y2: [] });
});
