// Hunt HA round 2: the paste free-spot search. For random crowded sheets: the spot pasteOffset returns joins nothing that was
// separate when any spot within 6 grid units does; it is the pointer itself when that joins nothing; otherwise no spot nearer to the
// pointer joins nothing (brute force with the real clone ops and the real topology).
// Run: node --test ui/tests/ha-paste-spot.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const Cn = await vite.ssrLoadModule('/src/editor/centring.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

let seed = 5; const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
const groups = (d, ids) => { const t = T.buildTopology(d); const g = new Map(); d.parts.forEach((p, i) => { if (!ids.has(p.id)) return; p.pins.forEach((_, j) => { const n = t.pinNets[i][j]; (g.get(n) ?? g.set(n, []).get(n)).push(p.id + ':' + j); }); }); return [...g.values()].map(l => l.sort().join('|')).sort().join(';'); };
// "lands on something": a copied pin shares its net with anything that was on the sheet (a pin, a wire, a label)
const joins = (doc, src, dx, dy, orig) => {
  const { ops, ids } = D.cloneOps(doc, src, dx, dy);
  let e = doc; for (const o of ops) e = D.applyOp(e, o).doc;
  const t = T.buildTopology(e), mine = new Set();
  e.parts.forEach((p, i) => { if (!orig.has(p.id)) p.pins.forEach((_, j) => mine.add(t.pinNets[i][j])); });
  const old = new Set();
  e.parts.forEach((p, i) => { if (orig.has(p.id)) p.pins.forEach((_, j) => old.add(t.pinNets[i][j])); });
  doc.wires.forEach(w => { old.add(t.netOf.get(w[0] + ',' + w[1])); old.add(t.netOf.get(w[2] + ',' + w[3])); });
  for (const n of mine) if (old.has(n)) return true;
  // two copied pins on one point of an original wire interior are caught above (the split joins them); a copied pin inside a wire
  return false;
};

test('paste spot: exact when free, else the nearest spot that joins nothing', () => {
  const bad = []; let nudged = 0, runs = 0;
  for (let run = 0; run < 120; run++) {
    let d = D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
    const n = 6 + rnd(10);
    for (let i = 0; i < n; i++) d = D.applyOp(d, { op: 'add', part: { id: 'R' + (i + 1), type: 'res', at: [rnd(12) * 3 + 2, rnd(10) * 3 + 2], rot: rnd(2) }, splice: false }).doc;
    for (let i = 0; i < 4; i++) d = D.applyOp(d, { op: 'wire', a: [rnd(40) + 1, rnd(32) + 1], b: [rnd(40) + 1, rnd(32) + 1] }).doc;
    const orig = new Set(d.parts.map(p => p.id));
    const pick = d.parts.filter(() => rnd(4) === 0).slice(0, 3); if (!pick.length) continue;
    const src = { parts: JSON.parse(JSON.stringify(pick)), wires: [], labels: [] };
    const at = [rnd(36) + 2, rnd(30) + 2];
    const { dx, dy, nudged: nd } = Cn.pasteOffset(d, src, at);
    runs++; if (nd) nudged++;
    const [x, y] = Cn.centreShift(Cn.clipPoints(src), at);
    const exactJoins = joins(d, src, x, y, orig);
    if (!exactJoins && (dx !== x || dy !== y)) { bad.push({ run, why: 'moved although the pointer spot joins nothing' }); continue; }
    if (exactJoins) {
      const chosenJoins = joins(d, src, dx, dy, orig);
      const dist = (a, b) => (a - x) ** 2 + (b - y) ** 2;
      let best = null;
      for (let i = -6; i <= 6; i++) for (let j = -6; j <= 6; j++) if (!joins(d, src, x + i, y + j, orig)) { const k = dist(x + i, y + j); if (best === null || k < best) best = k; }
      if (best === null) { if (dx !== x || dy !== y) bad.push({ run, why: 'none free but moved' }); }
      else if (chosenJoins) bad.push({ run, why: 'a free spot exists but the chosen one joins', best });
      else if (dist(dx, dy) > best) bad.push({ run, why: 'not the nearest free spot', got: dist(dx, dy), best });
    }
  }
  assert.ok(runs > 60, 'runs ' + runs + ' nudged ' + nudged);
  assert.deepEqual(bad.slice(0, 5), []);
});
