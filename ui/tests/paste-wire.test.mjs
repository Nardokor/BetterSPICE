// Paste, duplicate and placing go CENTRED on the mouse; a hand-drawn wire goes exactly where it was drawn and joins what lies
// on it (shorts and joined names are the user's call, shown by the diagnostics); automatic re-routes still go around pins.
// Run: node --test ui/tests/paste-wire.test.mjs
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
const W = await vite.ssrLoadModule('/src/editor/wireJoin.ts');
const Cat = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const Top = await vite.ssrLoadModule('/src/engine/topology.ts');

const empty = () => D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
const add = (d, part) => D.applyOp(d, { op: 'add', part, splice: false }).doc;
const centreOf = pts => { const xs = pts.map(p => p[0]), ys = pts.map(p => p[1]); return [(Math.min(...xs) + Math.max(...xs)) / 2, (Math.min(...ys) + Math.max(...ys)) / 2]; };
const clipOf = (d, ids) => ({ parts: d.parts.filter(p => ids.includes(p.id)), wires: [], labels: [] });
const apply = (d, ops) => { let e = d; for (const o of ops) e = D.applyOp(e, o).doc; return e; };

test('centreShift: even span lands the middle on the mouse, odd span rounds up the same way each time', () => {
  assert.deepEqual(Cn.centreShift([[0, 0], [4, 0]], [10, 10]), [8, 10]);
  assert.deepEqual(Cn.centreShift([[0, 0], [3, 0]], [10, 10]), [8, 10]); // middle 1.5 -> 2
  assert.deepEqual(Cn.centreShift([[-5, -2], [5, 6]], [0, 0]), [0, -2]);
  assert.deepEqual(Cn.centreShift([[7, 7]], [3, 3]), [-4, -4]); // one pin: the pin itself
});

test('placing a part: its pin middle is on the mouse for every turn and mirror', () => {
  for (const type of ['res', 'cap', 'diode', 'nmos', 'opamp']) for (const m of [false, true]) for (let r = 0; r < 4; r++) {
    const pins0 = Cat.placePins(type, undefined, [0, 0], { r, m });
    const at = Cn.partAnchor(pins0, [40, 30]);
    const pins = Cat.placePins(type, undefined, at, { r, m });
    const [cx, cy] = centreOf(pins);
    assert.ok(Math.abs(cx - 40) <= 0.5 && Math.abs(cy - 30) <= 0.5, `${type} r${r} m${m}: centre ${cx},${cy}`);
    assert.ok(pins.every(q => Number.isInteger(q[0]) && Number.isInteger(q[1])), 'pins on the grid');
  }
});

test('paste: the copy is centred on the mouse (free spot, odd and even sizes, a rotated part)', () => {
  let d = empty();
  d = add(d, { id: 'R1', type: 'res', at: [0, 0] });
  d = add(d, { id: 'R2', type: 'res', at: [0, 10], rot: 1 });
  for (const ids of [['R1'], ['R2'], ['R1', 'R2']]) {
    const src = clipOf(d, ids);
    const at = [60, 40];
    const { dx, dy, nudged } = Cn.pasteOffset(d, src, at);
    assert.equal(nudged, false);
    const pts = Cn.clipPoints(src).map(p => [p[0] + dx, p[1] + dy]);
    const [cx, cy] = centreOf(pts);
    assert.ok(Math.abs(cx - 60) <= 0.5 && Math.abs(cy - 40) <= 0.5, `${ids}: ${cx},${cy}`);
  }
  // a group with a wire: the box includes the wire
  let g = add(empty(), { id: 'R1', type: 'res', at: [0, 0] });
  g = D.applyOp(g, { op: 'wire', a: [4, 0], b: [4, 8] }).doc;
  const src = { parts: g.parts, wires: g.wires, labels: [] };
  const o = Cn.pasteOffset(empty(), src, [20, 20]);
  const pts = Cn.clipPoints(src).map(p => [p[0] + o.dx, p[1] + o.dy]);
  assert.deepEqual(centreOf(pts).map(Math.round), [20, 20]);
});

test('paste onto a wire: the smallest nudge, and the copy joins nothing it overlaps', () => {
  let d = add(empty(), { id: 'R1', type: 'res', at: [0, 0] });
  d = D.applyOp(d, { op: 'wire', a: [30, 40], b: [50, 40] }).doc; // a wire through the mouse spot
  const src = clipOf(d, ['R1']);
  const o = Cn.pasteOffset(d, src, [40, 40]);
  assert.equal(o.nudged, true);
  const exact = Cn.centreShift(Cn.clipPoints(src), [40, 40]);
  assert.ok(Math.abs(o.dx - exact[0]) + Math.abs(o.dy - exact[1]) <= 2, `moved ${o.dx - exact[0]},${o.dy - exact[1]}`);
  const { ops } = D.cloneOps(d, src, o.dx, o.dy);
  const e = apply(d, ops);
  const t = Top.buildTopology(e);
  const copy = e.parts.find(p => p.id !== 'R1');
  const wireNet = t.netOf.get('30,40');
  assert.ok(!copy.pins.some((q, i) => t.pinNets[e.parts.indexOf(copy)][i] === wireNet), 'the copy is not on the wire');
});

test('paste in a crowded sheet where nothing is free: exactly at the mouse', () => {
  let d = empty();
  for (let y = 0; y <= 60; y += 1) d = D.applyOp(d, { op: 'wire', a: [0, y], b: [80, y] }).doc; // every row a wire
  d = add(d, { id: 'R1', type: 'res', at: [100, 0] });
  const src = clipOf(d, ['R1']);
  const o = Cn.pasteOffset(d, src, [40, 30]);
  const exact = Cn.centreShift(Cn.clipPoints(src), [40, 30]);
  assert.deepEqual([o.dx, o.dy], exact);
});

test('wire drawn over a part: straight, no detour, it joins both pins and shorts the part', () => {
  let d = add(empty(), { id: 'R1', type: 'res', at: [10, 10] });
  const [p0, p1] = d.parts[0].pins;
  const op = W.drawnWireOp([p0[0] - 4, p0[1]], [p1[0] + 4, p1[1]], 'hv');
  assert.equal(op.avoid, undefined);
  d = D.applyOp(d, op).doc;
  assert.ok(d.wires.every(w => w[1] === p0[1] && w[3] === p0[1]), 'every piece on the row: ' + JSON.stringify(d.wires));
  assert.ok(d.wires.length >= 3, 'split at both pins: ' + JSON.stringify(d.wires));
  const t = Top.buildTopology(d);
  assert.equal(t.pinNets[0][0], t.pinNets[0][1], 'both pins on one net (the engine reports W_PART_SHORTED for this)');
  assert.ok(!d.labels.length, 'no net labels tied');
});

test('the same wire with avoid (a re-route, an agent) still goes around: no short', () => {
  let d = add(empty(), { id: 'R1', type: 'res', at: [10, 10] });
  const [p0, p1] = d.parts[0].pins;
  d = D.applyOp(d, { op: 'wire', a: [p0[0] - 4, p0[1]], b: [p1[0] + 4, p1[1]], avoid: true }).doc;
  const t = Top.buildTopology(d);
  assert.notEqual(t.pinNets[0][0], t.pinNets[0][1]);
});

test('hand-drawn wire ending on the middle of another wire and passing a pin: joined', () => {
  let d = add(empty(), { id: 'R1', type: 'res', at: [10, 10] });
  const [p0] = d.parts[0].pins;
  d = D.applyOp(d, { op: 'wire', a: [p0[0] + 8, 0], b: [p0[0] + 8, 20] }).doc; // vertical wire right of the part
  d = D.applyOp(d, W.drawnWireOp([p0[0], p0[1]], [p0[0] + 8, p0[1]], 'hv')).doc;
  const t = Top.buildTopology(d);
  assert.equal(t.netOf.get(`${p0[0] + 8},0`), t.netOf.get(`${p0[0]},${p0[1]}`), 'T junction joined');
  assert.ok(d.wires.some(w => w[2] === p0[0] + 8 && w[3] === p0[1]) && d.wires.some(w => w[0] === p0[0] + 8 && w[1] === p0[1]), 'the vertical wire is split at the T');
});

test('L wire: hv goes horizontal first, vh vertical first, exactly as chosen', () => {
  const hv = D.applyOp(empty(), W.drawnWireOp([0, 0], [6, 4], 'hv')).doc.wires;
  assert.deepEqual(hv, [[0, 0, 6, 0], [6, 0, 6, 4]]);
  const vh = D.applyOp(empty(), W.drawnWireOp([0, 0], [6, 4], 'vh')).doc.wires;
  assert.deepEqual(vh, [[0, 0, 0, 4], [0, 4, 6, 4]]);
  assert.deepEqual(D.applyOp(empty(), W.drawnWireOp([0, 0], [6, 4])).doc.wires, hv); // default hv
});

test('an L through another net\'s pin is drawn there (joined), where avoid would have gone round', () => {
  let d = add(empty(), { id: 'R1', type: 'res', at: [10, 10] });
  const pin = d.parts[0].pins[1];
  const a = [pin[0] - 6, pin[1]], b = [pin[0] + 2, pin[1] + 6];
  const drawn = D.applyOp(d, W.drawnWireOp(a, b, 'hv')).doc;
  assert.equal(Top.buildTopology(drawn).netOf.get(`${pin[0]},${pin[1]}`), Top.buildTopology(drawn).netOf.get(`${a[0]},${a[1]}`));
});

test('joined names: a wire between VIN and VOUT reports them; one inside a net reports nothing', () => {
  let d = empty();
  d = D.applyOp(d, { op: 'wire', a: [0, 0], b: [10, 0] }).doc;
  d = D.applyOp(d, { op: 'wire', a: [0, 10], b: [10, 10] }).doc;
  d = D.applyOp(d, { op: 'label', name: 'VIN', at: [0, 0] }).doc;
  d = D.applyOp(d, { op: 'label', name: 'VOUT', at: [0, 10] }).doc;
  const after = D.applyOp(d, W.drawnWireOp([5, 0], [5, 10], 'hv')).doc;
  assert.deepEqual(W.joinedNames(d, after), [['VIN', 'VOUT']]);
  const same = D.applyOp(d, { op: 'wire', a: [10, 0], b: [10, -4] }).doc;
  assert.deepEqual(W.joinedNames(d, same), []);
});

test('BUG-HN1-3: a copy keeps exactly its source values: a diode, op amp or ground saved without values gets no library defaults', () => {
  let d = empty();
  // a part as an example file or an agent writes it: no `p`, no variant (the engine reads its own defaults for it)
  d = { ...d, parts: [
    { id: 'D1', type: 'diode', pins: [[0, 0], [4, 0]] },
    { id: 'U1', type: 'opamp', pins: [[10, 0], [10, 2], [14, 1]] },
    { id: 'R1', type: 'res', pins: [[20, 0], [24, 0]], p: { r: 4700 } },
  ] };
  const { ops } = D.cloneOps(d, { parts: d.parts, wires: [], labels: [] }, 0, 10);
  const e = apply(d, ops);
  for (const [from, to] of [['D1', 'D2'], ['U1', 'U2'], ['R1', 'R2']]) {
    const a = d.parts.find(p => p.id === from), b = e.parts.find(p => p.id === to);
    assert.ok(b, to + ' exists');
    assert.deepEqual(b.p ?? {}, a.p ?? {}, `${to} values are those of ${from}`);
    assert.equal(b.variant, a.variant, `${to} variant`);
  }
  // a part placed from the palette still gets the catalog values
  const f = apply(empty(), [{ op: 'add', part: { type: 'diode', at: [0, 0] } }]);
  assert.ok(Object.keys(f.parts[0].p).length > 0);
});
