// Hunt HA round 2: hand-drawn wires (op wire without avoid) on random parts: the nets the app builds equal an independent
// reference model of the 0.7.0 rule: a wire joins every pin, wire end, label or flag its line touches, wires that only cross
// in their interiors stay apart, and the order the wires were drawn in does not matter.
// Run: node --test ui/tests/ha-wire-join.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

let seed = 99; const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
// reference: points = pins + label anchors + every drawn segment as a segment; union segment with each point lying ON it (end or interior),
// union two segments when an END of one lies on the other (T or end to end); interiors that cross do not join
const onSeg = (p, s) => (s[0] === s[2] ? p[0] === s[0] && p[1] >= Math.min(s[1], s[3]) && p[1] <= Math.max(s[1], s[3]) : s[1] === s[3] && p[1] === s[1] && p[0] >= Math.min(s[0], s[2]) && p[0] <= Math.max(s[0], s[2]));
function reference(parts, labels, segs) {
  const nodes = []; const id = new Map(); const par = [];
  const mk = k => { if (!id.has(k)) { id.set(k, par.length); par.push(par.length); } return id.get(k); };
  const f = x => { while (par[x] !== x) { par[x] = par[par[x]]; x = par[x]; } return x; };
  const u = (a, b) => { par[f(a)] = f(b); };
  const pts = [];
  parts.forEach(p => p.pins.forEach((q, j) => pts.push([q, mk(p.id + ':' + j)])));
  labels.forEach((l, i) => pts.push([l.at, mk('L' + i)]));
  const sg = segs.map((s, i) => mk('S' + i));
  segs.forEach((s, i) => {
    for (const [q, n] of pts) if (onSeg(q, s)) u(sg[i], n);
    segs.forEach((t, j) => { if (j !== i) { if (onSeg([s[0], s[1]], t) || onSeg([s[2], s[3]], t)) u(sg[i], sg[j]); } });
  });
  // points at the same place are one node (two pins on one point)
  for (let a = 0; a < pts.length; a++) for (let b = a + 1; b < pts.length; b++) if (pts[a][0][0] === pts[b][0][0] && pts[a][0][1] === pts[b][0][1]) u(pts[a][1], pts[b][1]);
  // labels of one name join
  labels.forEach((l, i) => labels.forEach((m, j) => { if (j > i && l.name === m.name) u(mk('L' + i), mk('L' + j)); }));
  const g = new Map();
  parts.forEach(p => p.pins.forEach((_, j) => { const r = f(id.get(p.id + ':' + j)); (g.get(r) ?? g.set(r, []).get(r)).push(p.id + ':' + j); }));
  return [...g.values()].map(l => l.sort().join('|')).sort().join(';');
}
const actual = d => { const t = T.buildTopology(d); const g = new Map(); d.parts.forEach((p, i) => p.pins.forEach((_, j) => { const n = t.pinNets[i][j]; (g.get(n) ?? g.set(n, []).get(n)).push(p.id + ':' + j); })); return [...g.values()].map(l => l.sort().join('|')).sort().join(';'); };

test('drawn wires on random parts: nets equal the reference, in any drawing order', () => {
  const bad = [];
  for (let run = 0; run < 400; run++) {
    let d = D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
    const nParts = 2 + rnd(5);
    for (let i = 0; i < nParts; i++) {
      d = D.applyOp(d, { op: 'add', part: { id: 'R' + (i + 1), type: 'res', at: [rnd(10) * 2 + 2, rnd(8) * 2 + 2], rot: rnd(2) }, splice: false }).doc;
    }
    const ops = [];
    for (let i = 0, n = 2 + rnd(6); i < n; i++) ops.push({ op: 'wire', a: [rnd(20) + 1, rnd(16) + 1], b: [rnd(20) + 1, rnd(16) + 1], via: rnd(2) ? 'hv' : 'vh' });
    const labels = rnd(3) === 0 ? [{ name: 'A', at: [rnd(20) + 1, rnd(16) + 1] }, { name: 'A', at: [rnd(20) + 1, rnd(16) + 1] }] : [];
    for (const l of labels) d = D.applyOp(d, { op: 'label', name: l.name, at: l.at }).doc;
    const parts0 = d.parts.map(p => ({ id: p.id, pins: p.pins }));
    let e = d;
    for (const o of ops) e = D.applyOp(e, o).doc;
    // the drawn segments as the ops lay them (an L is two segments)
    const segs = [];
    for (const o of ops) {
      const [a, b] = [o.a, o.b];
      if (a[0] === b[0] && a[1] === b[1]) continue;
      if (a[0] === b[0] || a[1] === b[1]) segs.push([a[0], a[1], b[0], b[1]]);
      else { const c = o.via === 'vh' ? [a[0], b[1]] : [b[0], a[1]]; segs.push([a[0], a[1], c[0], c[1]], [c[0], c[1], b[0], b[1]]); }
    }
    const want = reference(parts0, labels, segs), got = actual(e);
    if (want !== got) bad.push({ run, want, got, ops: JSON.stringify(ops) });
    // reversed order of drawing gives the same nets
    let r = d; for (const o of [...ops].reverse()) r = D.applyOp(r, o).doc;
    if (actual(r) !== got) bad.push({ run, order: true });
  }
  assert.deepEqual(bad.slice(0, 3), []);
});
