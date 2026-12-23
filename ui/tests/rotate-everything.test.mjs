// Everything rotates (R / Ctrl+R / the rotate op, alone and inside a selection): every part type and variant of the
// catalog, power and ground flags, and every kind of graphic. Four quarter turns put each back exactly, with what it
// was connected to. Before: grounds, test points, connectors, holes, fiducials, antennas and the flags never turned.
// Run: node --test ui/tests/rotate-everything.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const Cat = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const Geo = await vite.ssrLoadModule('/src/editor/geometry.ts');
const blank = () => D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
const rot = (d, ids, dir = 1) => D.applyOp(d, { op: 'rotate', ids, dir }).doc;
const state = d => JSON.stringify({ parts: d.parts.map(p => [p.id, p.pins, p.rot ?? 0, p.mirror ?? false]), wires: d.wires.map(w => JSON.stringify([[w[0], w[1]], [w[2], w[3]]].sort((a, b) => a[0] - b[0] || a[1] - b[1]))).sort(), labels: d.labels.map(l => [l.name, l.at]), power: (d.power || []).map(p => [p.net, p.at, p.rot ?? 0, p.mirror ?? false]), graphics: d.graphics || [] });
/** what a part looks like on the canvas: its pins and the matrix that draws its symbol */
const look = d => JSON.stringify(d.parts.map((p, i) => [p.pins, Geo.partGeom(p, i).m.map(x => Math.round(x * 1000) / 1000)]));

test('every part type and variant turns, and four turns are the identity', () => {
  const refused = [];
  let n = 0;
  for (const [type, info] of Object.entries(Cat.CATALOG)) {
    for (const v of [undefined, ...(info.variants || []).map(x => x.id)]) {
      const d = D.applyOp(blank(), { op: 'add', part: { type, variant: v, at: [20, 20] } }).doc;
      const id = d.parts[0].id, before = look(d), s0 = state(d);
      n++;
      const once = rot(d, [id]);
      if (look(once) === before) refused.push(`${type}${v ? '/' + v : ''}`);
      let four = once; for (let k = 0; k < 3; k++) four = rot(four, [id]);
      assert.equal(state(four), s0, `${type}/${v}: four turns`);
      assert.equal(look(four), before, `${type}/${v}: four turns, drawn`);
      // and back the other way
      assert.equal(state(rot(once, [id], -1)), s0, `${type}/${v}: turn and turn back`);
    }
  }
  assert.ok(n > 300, `checked ${n}`);
  assert.deepEqual(refused, []);
});

test('a one-pin part keeps its wires when it turns, alone and inside a selection', () => {
  for (const type of ['gnd', 'tp', 'conn', 'antenna', 'fiducial', 'mhole']) {
    let d = D.applyOp(blank(), { op: 'add', part: { type, at: [10, 10] } }).doc;
    d = D.applyOp(d, { op: 'add', part: { type: 'res', pins: [[10, 4], [10, 8]] } }).doc;
    d = D.applyOp(d, { op: 'wire', a: [10, 8], b: [10, 10] }).doc;
    const s0 = state(d);
    let e = d; for (let k = 0; k < 4; k++) e = rot(e, D.elementIds(e));
    assert.equal(state(e), s0, `${type} with a resistor and a wire`);
    // alone: the wire follows the pin, the pin keeps its net
    const g = d.parts.find(p => p.type === type).id;
    const one = rot(d, [g]);
    assert.notEqual(look(one), look(d), type);
    assert.ok(one.wires.some(w => (w[0] === 10 && w[1] === 8) || (w[2] === 10 && w[3] === 8)), 'the wire still ends at the resistor');
  }
});

test('mirror flips a turned one-pin part and twice is the identity', () => {
  const d = D.applyOp(blank(), { op: 'add', part: { type: 'antenna', at: [10, 10] } }).doc;
  const id = d.parts[0].id, s0 = state(d);
  const m = D.applyOp(rot(d, [id]), { op: 'mirror', ids: [id] }).doc;
  assert.notEqual(state(m), s0);
  assert.equal(state(D.applyOp(D.applyOp(d, { op: 'mirror', ids: [id] }).doc, { op: 'mirror', ids: [id] }).doc), s0);
});

test('a part placed with a turn keeps it (the library tool turns before it places)', () => {
  const up = D.applyOp(blank(), { op: 'add', part: { type: 'gnd', at: [10, 10] } }).doc;
  const right = D.applyOp(blank(), { op: 'add', part: { type: 'gnd', at: [10, 10], rot: 1 } }).doc;
  assert.equal(right.parts[0].rot, 1);
  assert.notEqual(look(up), look(right));
});

for (const style of ['bar', 'arrow', 'gnd', 'chassis']) {
  test(`power flag "${style}" turns, mirrors, and four turns are the identity`, () => {
    let d = D.applyOp(blank(), { op: 'power', net: style === 'gnd' ? 'GND' : 'VCC', at: [10, 10], style }).doc;
    d = D.applyOp(d, { op: 'wire', a: [10, 10], b: [10, 14] }).doc;
    const id = D.powerId(d.power[0]), s0 = state(d);
    const once = rot(d, [id]);
    assert.equal(once.power[0].rot, 1);
    assert.deepEqual(once.power[0].at, [10, 10]);
    let four = once; for (let k = 0; k < 3; k++) four = rot(four, [id]);
    assert.equal(state(four), s0);
    assert.equal(four.power[0].rot, undefined);
    assert.equal(rot(once, [id], -1).power[0].rot, undefined);
    // in a selection with the wire and a resistor
    let e = D.applyOp(d, { op: 'add', part: { type: 'res', pins: [[10, 14], [10, 18]] } }).doc;
    const s1 = state(e);
    for (let k = 0; k < 4; k++) e = rot(e, D.elementIds(e));
    assert.equal(state(e), s1);
    const m = D.applyOp(d, { op: 'mirror', ids: [id] }).doc;
    assert.equal(m.power[0].mirror, true);
    assert.equal(state(D.applyOp(m, { op: 'mirror', ids: [id] }).doc), s0);
  });
}

test('the flag box follows the turn (it is the hit and label-avoid box)', async () => {
  const Ex = await vite.ssrLoadModule('/src/editor/extras.ts');
  const d = D.applyOp(blank(), { op: 'power', net: 'VCC', at: [10, 10], style: 'bar' }).doc;
  const measure = t => t.length * 6;
  const up = Ex.layoutExtras(d, measure).find(i => i.kind === 'power').box;
  const right = Ex.layoutExtras(rot(d, [D.powerId(d.power[0])]), measure).find(i => i.kind === 'power').box;
  assert.ok(up[1] < 200 - 20, 'a bar flag points up');
  assert.ok(right[2] > 200 + 20 && right[0] > 200 - 12, 'turned once it points right');
});

test('every kind of graphic turns; four turns are the identity', () => {
  const gs = [
    { kind: 'text', at: [4.5, 5.25], text: 'note' },
    { kind: 'text', at: [8, 8], text: 'turned', angle: 90 },
    { kind: 'line', at: [3, 3], to: [9, 6] },
    { kind: 'rect', at: [3, 3], to: [9, 6] },
    { kind: 'circle', at: [6, 6], to: [8, 6] },
    { kind: 'arc', at: [3, 3], pts: [[3, 3], [6, 1], [9, 3]] },
    { kind: 'polyline', at: [3, 3], pts: [[3, 3], [5, 6], [8, 4]] },
  ];
  for (const g of gs) {
    let d = D.applyOp(blank(), { op: 'graphic', g }).doc;
    d = D.applyOp(d, { op: 'add', part: { type: 'res', pins: [[3, 20], [3, 24]] } }).doc;
    const s0 = state(d);
    const once = rot(d, D.elementIds(d));
    assert.notEqual(state(once), s0, g.kind);
    let four = once; for (let k = 0; k < 3; k++) four = rot(four, D.elementIds(four));
    assert.equal(state(four), s0, g.kind);
  }
});

test('text turns with the circuit: its angle follows, a move leaves it', () => {
  let d = D.applyOp(blank(), { op: 'graphic', g: { kind: 'text', at: [6, 6], text: 'hello' } }).doc;
  d = D.applyOp(d, { op: 'add', part: { type: 'res', pins: [[3, 20], [3, 24]] } }).doc;
  const gid = D.graphicId(0), a = x => x.graphics[0].angle ?? 0;
  assert.equal(a(rot(d, [gid])), 270, 'a quarter turn clockwise reads downward');
  assert.equal(a(rot(rot(d, [gid]), [gid], -1)), 0);
  assert.equal(a(D.applyOp(d, { op: 'move', ids: [gid], dx: 2, dy: 2 }).doc), 0, 'a move leaves the angle');
});

test('labels and global labels turn four times back to where they were', () => {
  let d = D.applyOp(blank(), { op: 'label', name: 'A', at: [5, 5] }).doc;
  d = D.applyOp(d, { op: 'global', name: 'G', at: [9, 5] }).doc;
  d = D.applyOp(d, { op: 'add', part: { type: 'res', pins: [[5, 5], [5, 9]] } }).doc;
  const s0 = JSON.stringify([d.labels, d.globals, d.parts.map(p => p.pins)]);
  let e = d; for (let k = 0; k < 4; k++) e = rot(e, D.elementIds(e));
  assert.equal(JSON.stringify([e.labels, e.globals, e.parts.map(p => p.pins)]), s0);
});
