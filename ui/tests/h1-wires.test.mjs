// Hunt H1: random wires drawn one by one: what is connected must match an independent model (endpoint touching a wire joins; a plain crossing does not).
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
let seed = 12345; const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
const onSeg = (w, x, y) => x >= Math.min(w[0], w[2]) && x <= Math.max(w[0], w[2]) && y >= Math.min(w[1], w[3]) && y <= Math.max(w[1], w[3]);
const isEnd = (w, x, y) => (w[0] === x && w[1] === y) || (w[2] === x && w[3] === y);
const touch = (a, b) => {
  for (const [x, y] of [[a[0], a[1]], [a[2], a[3]]]) if (onSeg(b, x, y)) return true;
  for (const [x, y] of [[b[0], b[1]], [b[2], b[3]]]) if (onSeg(a, x, y)) return true;
  // collinear overlap
  if (a[0] === a[2] && b[0] === b[2] && a[0] === b[0]) return Math.max(Math.min(a[1], a[3]), Math.min(b[1], b[3])) <= Math.min(Math.max(a[1], a[3]), Math.max(b[1], b[3]));
  if (a[1] === a[3] && b[1] === b[3] && a[1] === b[1]) return Math.max(Math.min(a[0], a[2]), Math.min(b[0], b[2])) <= Math.min(Math.max(a[0], a[2]), Math.max(b[0], b[2]));
  return false;
};
function comps(ws, pts) {
  const par = ws.map((_, i) => i); const f = i => par[i] === i ? i : (par[i] = f(par[i]));
  for (let i = 0; i < ws.length; i++) for (let j = i + 1; j < ws.length; j++) if (touch(ws[i], ws[j])) par[f(i)] = f(j);
  // label each probe point by component
  return pts.map(p => { const i = ws.findIndex(w => onSeg(w, p[0], p[1])); return i < 0 ? -1 : f(i); });
}
test('random wires: connectivity of grid points equals the independent model', () => {
  for (let round = 0; round < 150; round++) {
    let d = D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
    const raw = [];
    const n = 3 + rnd(7);
    for (let k = 0; k < n; k++) {
      const x = 2 + rnd(8), y = 2 + rnd(8), len = 1 + rnd(6), h = rnd(2) === 0;
      const w = h ? [x, y, x + len, y] : [x, y, x, y + len];
      raw.push(w);
      d = D.applyOp(d, { op: 'wire', a: [w[0], w[1]], b: [w[2], w[3]] }).doc;
    }
    const pts = []; for (let x = 1; x <= 14; x++) for (let y = 1; y <= 14; y++) pts.push([x, y]);
    // components as partitions of covered points
    const cm = comps(raw, pts), cd = comps(d.wires, pts);
    const part = (c) => { const m = new Map(); c.forEach((v, i) => { if (v >= 0) (m.get(v) ?? m.set(v, []).get(v)).push(i); }); return JSON.stringify([...m.values()].map(a => a.join(',')).sort()); };
    // points covered must match too
    assert.equal(JSON.stringify(cm.map(v => v >= 0)), JSON.stringify(cd.map(v => v >= 0)), `round ${round}: covered points ${JSON.stringify(raw)}`);
    assert.equal(part(cd), part(cm), `round ${round}: ${JSON.stringify(raw)} -> ${JSON.stringify(d.wires)}`);
  }
});
