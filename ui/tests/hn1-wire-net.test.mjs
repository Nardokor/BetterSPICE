// Hunt HN1: random hand-drawn wires: the nets the editor derives equal an independent union-find over the drawn segments
// (ends meeting, an end on the inside of another wire is a T junction, two wires crossing inside are NOT joined).
// Run: node --test ui/tests/hn1-wire-net.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const Top = await vite.ssrLoadModule('/src/engine/topology.ts');
const empty = () => D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });

function reference(segs) {
  // union-find over the drawn segments
  const par = segs.map((_, i) => i);
  const find = i => (par[i] === i ? i : (par[i] = find(par[i])));
  const on = (p, s) => (s[0] === s[2] ? p[0] === s[0] && p[1] >= Math.min(s[1], s[3]) && p[1] <= Math.max(s[1], s[3]) : p[1] === s[1] && p[0] >= Math.min(s[0], s[2]) && p[0] <= Math.max(s[0], s[2]));
  for (let i = 0; i < segs.length; i++) for (let j = i + 1; j < segs.length; j++) {
    const a = segs[i], b = segs[j];
    if ([[a[0], a[1]], [a[2], a[3]]].some(p => on(p, b)) || [[b[0], b[1]], [b[2], b[3]]].some(p => on(p, a))) par[find(i)] = find(j);
  }
  return { find, segs };
}

test('random drawn wires: editor nets equal the union-find of the drawn segments', () => {
  const bad = [];
  for (let seed = 1; seed <= 150; seed++) {
    let s = seed * 2654435761 >>> 0; const rnd = () => (s = (s * 1664525 + 1013904223) >>> 0) / 4294967296;
    const ri = (a, b) => a + Math.floor(rnd() * (b - a + 1));
    let d = empty(); const drawn = [];
    const n = ri(3, 9);
    for (let k = 0; k < n; k++) {
      const a = [ri(0, 8), ri(0, 8)]; const horiz = rnd() < .5; const b = horiz ? [ri(0, 8), a[1]] : [a[0], ri(0, 8)];
      if (a[0] === b[0] && a[1] === b[1]) continue;
      d = D.applyOp(d, { op: 'wire', a, b }).doc;
      drawn.push([a[0], a[1], b[0], b[1]]);
    }
    if (!drawn.length) continue;
    const topo = Top.buildTopology(d);
    const ref = reference(drawn);
    // for every pair of drawn segments: same net in the editor <=> same group in the reference
    const inside = (p, w) => (w[0] === w[2] ? p[0] === w[0] && p[1] >= Math.min(w[1], w[3]) && p[1] <= Math.max(w[1], w[3]) : p[1] === w[1] && p[0] >= Math.min(w[0], w[2]) && p[0] <= Math.max(w[0], w[2]));
    const netAt = p => { const n = topo.netOf.get(`${p[0]},${p[1]}`); if (n !== undefined) return n; const k = d.wires.findIndex(w => inside(p, w)); return k >= 0 ? topo.wireNet[k] : undefined; };
    const netOfSeg = seg => netAt([seg[0], seg[1]]);
    for (let i = 0; i < drawn.length; i++) for (let j = i + 1; j < drawn.length; j++) {
      const sameE = netOfSeg(drawn[i]) !== undefined && netOfSeg(drawn[i]) === netOfSeg(drawn[j]);
      const sameR = ref.find(i) === ref.find(j);
      if (sameE !== sameR) { bad.push(`seed ${seed}: ${JSON.stringify(drawn[i])} ${JSON.stringify(drawn[j])} editor ${sameE} ref ${sameR}  wires=${JSON.stringify(drawn)}`); break; }
    }
  }
  assert.equal(bad.length, 0, bad.slice(0, 3).join('\n'));
});
