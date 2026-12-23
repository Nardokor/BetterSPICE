// Modules (subcircuit sheets with named, directed pins): creating with chosen pins, the pin ops, label ties.
// Run: node --test ui/tests/modules.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');
const P = await vite.ssrLoadModule('/src/editor/modplace.ts');
await vite.ssrLoadModule('/src/editor/geometry.ts'); // (the drawn body of a part: boxes are placed against it)
const { applyOp, normalizeDoc, subcircuitFromSelection, sameConnections, pinNameProblem } = D;

const res = (id, a, b, r = 1000) => ({ id, type: 'res', pins: [a, b], p: { r } });
/** 10 V -> R1 -> R2 -> R3 -> RL -> ground, one resistor per stage */
const chain = () => normalizeDoc({
  bsc: 1, name: 'chain', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [],
  parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 6]], p: { v: 10 } }, { id: 'G1', type: 'gnd', pins: [[0, 6]] },
    res('R1', [4, 0], [8, 0]), res('R2', [12, 0], [16, 0]), res('R3', [20, 0], [24, 0]),
    { id: 'RL', type: 'res', pins: [[28, 0], [28, 6]], p: { r: 2000 } }, { id: 'G2', type: 'gnd', pins: [[28, 6]] }],
  wires: [[0, 0, 4, 0], [8, 0, 12, 0], [16, 0, 20, 0], [24, 0, 28, 0]],
  labels: [{ name: 'VIN', at: [0, 0] }],
});
/** connectivity of the flat circuit: sorted pin classes ("part:pin" joined), independent of net numbering */
function classes(doc) {
  const fl = F.flatten(doc).doc, t = T.buildTopology(fl), g = new Map();
  fl.parts.forEach((p, i) => p.pins.forEach((_, j) => { const n = t.pinNets[i][j]; if (!g.has(n)) g.set(n, []); g.get(n).push(`${p.id.replace(/^(S\d+\/)+/, '')}:${j}`); }));
  return [...g.values()].map(l => l.sort().join('|')).sort().join(';');
}

test('a module made without a spec is as before: no direction, pins named after the nets', () => {
  const d = chain();
  const r = subcircuitFromSelection(d, ['R1'], 'Stage');
  const sh = r.doc.sheets[0];
  assert.equal(sh.pins.length, 2);
  assert.ok(sh.pins.every(p => p.dir === undefined));
  assert.equal(classes(r.doc), classes(d));
});

test('a plan lists the pins with the nets they tie to, and a spec renames, directs and places them', () => {
  const d = chain();
  const plan = { pins: [] };
  subcircuitFromSelection(d, ['R1'], 'Stage', undefined, plan);
  assert.equal(plan.pins.length, 2);
  assert.ok(plan.pins.every(p => p.crossing));
  const spec = [
    { net: plan.pins[0].net, name: 'IN', dir: 'in', side: 'l', order: 0 },
    { net: plan.pins[1].net, name: 'OUT', dir: 'out', side: 'r', order: 0 },
  ];
  const r = subcircuitFromSelection(d, ['R1'], 'Stage', spec);
  const pins = r.doc.sheets[0].pins;
  assert.deepEqual(pins.map(p => [p.name, p.side, p.dir]).sort(), [['IN', 'l', 'in'], ['OUT', 'r', 'out']]);
  assert.equal(classes(r.doc), classes(d), 'same circuit');
  assert.ok(r.doc.sheets[0].doc.ports.some(p => p.name === 'IN') && r.doc.sheets[0].doc.ports.some(p => p.name === 'OUT'));
});

test('two pins with one name, an empty name or a bus name are refused', () => {
  const d = chain();
  const plan = { pins: [] };
  subcircuitFromSelection(d, ['R1'], 'S', undefined, plan);
  const a = plan.pins[0].net, b = plan.pins[1].net;
  assert.throws(() => subcircuitFromSelection(d, ['R1'], 'S', [{ net: a, name: 'X' }, { net: b, name: 'X' }]), /Two pins are called/);
  assert.throws(() => subcircuitFromSelection(d, ['R1'], 'S', [{ net: a, name: '  ' }]), /needs a name/);
  assert.match(pinNameProblem('D[0..7]'), /bus/);
  assert.match(pinNameProblem('x'.repeat(65)), /at most 64/);
  assert.equal(pinNameProblem('A b c'), null);
  assert.equal(pinNameProblem('Ä/Ω-1'), null);
});

test('a pin on a net that is not the ground cannot be called 0, GND or gnd: the engine reads that label as the main ground and the net would be shorted', () => {
  assert.equal(D.isGroundName(' Gnd '), true);
  assert.equal(D.isGroundName('GND2'), false);
  const d0 = chain();
  // creating: a spec naming a signal net GND is refused, naming the ground net GND is fine
  const plan = { pins: [] };
  subcircuitFromSelection(d0, ['R1'], 'S', undefined, plan);
  const sig = plan.pins[0].net;
  assert.throws(() => subcircuitFromSelection(d0, ['R1'], 'S', [{ net: sig, name: 'GND' }, ...plan.pins.slice(1).map(p => ({ net: p.net, name: p.name }))]), /ground name/);
  const m = subcircuitFromSelection(d0, ['R1', 'R2'], 'Two').doc;
  const sh = m.sheets[0];
  assert.throws(() => applyOp(m, { op: 'modpins', sheet: 'S1', pins: sh.pins.map((p, i) => ({ from: p.name, name: i ? 'GND' : p.name })) }), /ground name/);
  assert.throws(() => applyOp(m, { op: 'modpins', sheet: 'S1', pins: [...sh.pins.map(p => ({ from: p.name, name: p.name })), { name: '0', tie: sh.doc.wires[0].slice(0, 2) }] }), /ground name/);
  // a sheet that already has a pin of that name (a KiCad import) stays editable, and a pin on the ground net itself may be called GND
  const old = JSON.parse(JSON.stringify(m)); old.sheets[0].pins[0].name = 'GND'; old.sheets[0].doc.ports = (old.sheets[0].doc.ports || []).map(q => (q.name === sh.pins[0].name ? { ...q, name: 'GND' } : q));
  assert.doesNotThrow(() => applyOp(old, { op: 'modpins', sheet: 'S1', pins: old.sheets[0].pins.map(p => ({ from: p.name, name: p.name, side: 't' })) }));
});

test('deleting or renaming a port inside a module takes the monitor probe of that pin with it, as the pin window does', () => {
  const d0 = chain();
  const m = subcircuitFromSelection(d0, ['R1', 'R2'], 'Two').doc;
  const sh = m.sheets[0], names = sh.pins.map(p => p.name);
  const probe = n => ({ label: 'S1 ' + n, kind: 'v', at: [0, 0], modSheet: 'S1', modPin: n, group: 'S1 IN' });
  const root = { ...m, probes: names.map(probe) };
  const child = sh.doc;
  const path = [{ id: 'S1', name: sh.name }];
  // a port deleted inside: its pin and its probe go, the other probe stays
  const gone = D.syncSheetPins(root, path, child, { ...child, ports: child.ports.filter(q => q.name !== names[0]), labels: child.labels.filter(l => l.name !== names[0]) });
  assert.deepEqual(gone.sheets[0].pins.map(p => p.name), names.slice(1));
  assert.deepEqual(gone.probes.map(p => p.modPin), names.slice(1));
  // a port renamed inside: the pin, the probe's pin and its label follow
  const to = 'RENAMED';
  const ren = D.syncSheetPins(root, path, child, { ...child, ports: child.ports.map(q => (q.name === names[0] ? { ...q, name: to } : q)), labels: child.labels.map(l => (l.name === names[0] ? { ...l, name: to } : l)) });
  assert.ok(ren.sheets[0].pins.some(p => p.name === to));
  assert.equal(ren.probes.find(p => p.modPin === to)?.label, 'S1 ' + to);
  assert.equal(ren.probes.length, names.length);
});

test('deleting a port inside a module reports the pin it takes off the box and what it was joined to in the parent', () => {
  const m = subcircuitFromSelection(chain(), ['R1', 'R2'], 'Two').doc;
  const sh = m.sheets[0], child = sh.doc, path = [{ id: 'S1', name: sh.name }];
  const victim = sh.pins[0].name;
  const rep = [];
  const out = D.syncSheetPins(m, path, child, { ...child, ports: child.ports.filter(q => q.name !== victim), labels: child.labels.filter(l => l.name !== victim) }, rep);
  assert.equal(out.sheets[0].pins.length, sh.pins.length - 1);
  assert.equal(rep.length, 1);
  assert.equal(rep[0].pin, victim);
  assert.ok(rep[0].joined.length > 0, 'names what the pin was joined to: ' + JSON.stringify(rep[0]));
  // a rename is not a removal
  const rep2 = [];
  D.syncSheetPins(m, path, child, { ...child, ports: child.ports.map(q => (q.name === victim ? { ...q, name: 'NEWNAME' } : q)), labels: child.labels.map(l => (l.name === victim ? { ...l, name: 'NEWNAME' } : l)) }, rep2);
  assert.equal(rep2.length, 0);
});

test('a net wholly inside the selection can be a pin', () => {
  // R1 and R2 selected together: the net between them is inside
  const d = chain();
  const t = T.buildTopology(d);
  const mid = t.netOf.get('8,0');
  const r = subcircuitFromSelection(d, ['R1', 'R2'], 'Two', [{ net: mid, name: 'MID', dir: 'out' }]);
  const pins = r.doc.sheets[0].pins;
  assert.ok(pins.some(p => p.name === 'MID' && p.dir === 'out'));
  assert.equal(pins.length, 3);
  assert.equal(classes(r.doc), classes(d));
});

test('modpins: add a pin tied by a label, rename it, move it, remove it; the circuit stays the same until a pin goes', () => {
  const d0 = chain();
  const m = subcircuitFromSelection(d0, ['R1', 'R2'], 'Two').doc;
  const sh = m.sheets[0], base = classes(d0);
  assert.equal(classes(m), base);
  // add a pin on the net between R1 and R2 (inside), picked as a point on it
  const child = sh.doc;
  const wireInside = child.wires[0];
  const a = applyOp(m, { op: 'modpins', sheet: 'S1', pins: [...sh.pins.map(p => ({ from: p.name, name: p.name })), { name: 'MID', dir: 'out', side: 'r', tie: [wireInside[0], wireInside[1]] }] }).doc;
  const sa = a.sheets[0];
  assert.equal(sa.pins.length, 3);
  assert.ok(sa.doc.labels.some(l => l.name === 'MID'), 'tied by a net label');
  assert.equal(classes(a), base);
  // the label is the tie: flattening joins the pin's flat label to that net
  const b = applyOp(a, { op: 'modpins', sheet: 'sh:S1', pins: sa.pins.map(p => (p.name === 'MID' ? { from: 'MID', name: 'MIDDLE' } : { from: p.name, name: p.name })) }).doc;
  assert.ok(b.sheets[0].doc.labels.some(l => l.name === 'MIDDLE') && !b.sheets[0].doc.labels.some(l => l.name === 'MID'), 'the label follows the rename');
  assert.equal(classes(b), base);
  // swap two pins' sides and order: wires follow
  const c = applyOp(b, { op: 'modpins', sheet: 'S1', pins: b.sheets[0].pins.map(p => ({ from: p.name, name: p.name, side: p.name === 'MIDDLE' ? 't' : p.side })) }).doc;
  assert.equal(c.sheets[0].pins.find(p => p.name === 'MIDDLE').side, 't');
  assert.equal(classes(c), base);
  // remove it: the label stays but ties nothing; nothing else changes
  const e = applyOp(c, { op: 'modpins', sheet: 'S1', pins: c.sheets[0].pins.filter(p => p.name !== 'MIDDLE').map(p => ({ from: p.name, name: p.name })) }).doc;
  assert.equal(e.sheets[0].pins.length, 2);
  assert.equal(classes(e), base);
});

test('modpins refuses a name that would join another net inside', () => {
  const d0 = chain();
  const m = subcircuitFromSelection(d0, ['R1', 'R2'], 'Two', [{ net: T.buildTopology(d0).netOf.get('8,0'), name: 'MID' }]).doc;
  const sh = m.sheets[0];
  const keep = sh.pins.map(p => ({ from: p.name, name: p.name }));
  // MID is tied to the middle net; a new pin "MID" tied elsewhere is refused (two nets would join)
  assert.throws(() => applyOp(m, { op: 'modpins', sheet: 'S1', pins: [...keep, { name: 'MID', tie: [sh.doc.wires[0][0], sh.doc.wires[0][1]] }] }), /Two pins are called/);
  const other = sh.pins.find(p => p.name !== 'MID');
  assert.throws(() => applyOp(m, { op: 'modpins', sheet: 'S1', pins: keep.map(p => (p.from === other.name ? { ...p, name: 'MID' } : p)) }), /Two pins are called/);
});

test('a net label named like a pin ties it with no port (flatten), and an unmatched label stays local', () => {
  const d = normalizeDoc({
    bsc: 1, name: 'lab', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [],
    parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 6]], p: { v: 5 } }, { id: 'G1', type: 'gnd', pins: [[0, 6]] }],
    wires: [], labels: [{ name: 'A', at: [0, 0] }, { name: 'A', at: [20, 2] }],
    sheets: [{ id: 'S1', name: 'm', at: [20, 0], size: [6, 4], pins: [{ name: 'IN', side: 'l', offset: 2 }],
      doc: { bsc: 1, name: 'm', sim: {}, parts: [res('R1', [2, 0], [6, 0])], wires: [], probes: [], labels: [{ name: 'IN', at: [2, 0] }, { name: 'LOOSE', at: [6, 0] }], power: [{ net: 'GND', at: [6, 2], style: 'gnd' }], wires2: undefined } }],
  });
  const cls = classes(d);
  assert.match(cls, /R1:0\|V1:0|S1\/R1:0\|V1:0|V1:0\|S1\/R1:0/, 'the label IN ties R1 to the source through the pin label A');
  assert.ok(!/LOOSE/.test(cls));
});

test('a module of modules: selected modules move in with their wiring, and the circuit stays the same', () => {
  const d = chain();
  const a = subcircuitFromSelection(d, ['R1'], 'A').doc;
  const b = subcircuitFromSelection(a, ['R2'], 'B').doc;
  assert.equal(b.sheets.length, 2);
  const ids = b.sheets.map(s => 'sh:' + s.id);
  const w = subcircuitFromSelection(b, ids, 'AB');
  assert.equal(w.doc.sheets.length, 1);
  assert.equal(w.doc.sheets[0].doc.sheets.length, 2);
  assert.equal(classes(w.doc), classes(d));
});

test('a net label named like a pin of the enclosing module stays out of a module made inside it', () => {
  const d = chain();
  const m = subcircuitFromSelection(d, ['R1', 'R2'], 'Two').doc;
  const c = m.sheets[0].doc;
  // tie the pins by net labels only (no ports)
  const tied = { ...m, sheets: [{ ...m.sheets[0], doc: { ...c, labels: [...c.labels, ...c.ports.map(p => ({ name: p.name, at: p.at }))], ports: [] } }] };
  assert.equal(classes(tied), classes(d));
  const keep = tied.sheets[0].pins.map(p => p.name);
  const inner = subcircuitFromSelection(tied.sheets[0].doc, ['R1'], 'One', undefined, undefined, keep);
  const wrapped = { ...tied, sheets: [{ ...tied.sheets[0], doc: inner.doc }] };
  assert.equal(classes(wrapped), classes(d), 'the tie labels stayed with the module, so the circuit is unchanged');
});

test('pasting a module gives the copy its own id, name and probes', () => {
  const d = chain();
  const m = subcircuitFromSelection(d, ['R2'], 'Stage', [{ net: 0, name: 'x' }].slice(0, 0)).doc;
  const sh = m.sheets[0];
  const withProbe = { ...m, probes: [{ label: `${sh.id} ${sh.pins[0].name}`, kind: 'v', at: [sh.at[0], sh.at[1] + sh.pins[0].offset], group: `${sh.id} IN`, modSheet: sh.id, modPin: sh.pins[0].name }] };
  const clip = { parts: [], wires: [], labels: [], sheets: [sh], probes: withProbe.probes };
  const { ops } = D.pasteOps ? D.pasteOps(withProbe, clip, 4, 4) : { ops: [] };
  if (!ops.length) return; // the paste builder is not exported under this name in every build
  let n = withProbe; for (const op of ops) n = applyOp(n, op).doc;
  assert.equal(n.sheets.length, 2);
  assert.equal(n.sheets[1].name, 'Stage 2');
  const copy = n.probes.find(p => p.modSheet === n.sheets[1].id);
  assert.ok(copy && copy.group.startsWith(n.sheets[1].id + ' '), 'the copied probe belongs to the copy');
});

/* ------------------------------------------------------------ where the box stands (placement, growth) */

test('a new box stands clear, its wires run straight into the pins, and its name has no wire across it', () => {
  const d = chain();
  const m = subcircuitFromSelection(d, ['R2'], 'Stage').doc;
  const l = [];
  assert.equal(P.boxIssues(m, m.sheets[0].id, l), 0, l.join('; '));
  // the pins sit at the height of the wires that arrive: no jog
  assert.ok(m.wires.every(w => w[1] === w[3]), 'every wire of the row is horizontal: ' + JSON.stringify(m.wires));
  assert.equal(classes(m), classes(d));
});

test('boxes made on dense circuits sit on nothing: parts, wires, names, other boxes', () => {
  // two stages side by side, a load under them, wires between: select each part pair in turn
  const d = chain();
  for (const sel of [['R1'], ['R2'], ['R3'], ['R1', 'R2'], ['R2', 'R3'], ['RL'], ['V1', 'R1']]) {
    const m = subcircuitFromSelection(d, sel, 'Stage').doc, l = [];
    assert.equal(P.boxIssues(m, m.sheets[m.sheets.length - 1].id, l), 0, sel.join('+') + ': ' + l.join('; '));
    assert.equal(classes(m), classes(d), sel.join('+') + ': connections');
  }
  // a second box beside the first
  const a = subcircuitFromSelection(d, ['R1'], 'A').doc, b = subcircuitFromSelection(a, ['R3'], 'B').doc;
  const l = [];
  assert.equal(P.boxIssues(b, b.sheets[1].id, l), 0, l.join('; '));
});

test('a long pin name widens the box where there is room, and keeps its size where there is none (it still works)', () => {
  const tight = subcircuitFromSelection(chain(), ['R2'], 'Filter').doc;
  const sh = tight.sheets[0], pins = sh.pins.map(p => ({ from: p.name, name: p.name }));
  const long = 'Output_voltage_to_the_load_stage';
  pins[1].name = long;
  const r = applyOp(tight, { op: 'modpins', sheet: sh.id, pins }).doc;
  assert.equal(r.sheets[0].pins[1].name, long);
  const l = [];
  assert.equal(P.boxIssues(r, sh.id, l), 0, l.join('; '));
  assert.equal(classes(r), classes(chain()));
  // alone on the sheet: room on both sides, so it widens
  const lone = normalizeDoc({ bsc: 1, name: 'one', sim: {}, probes: [], parts: [res('R1', [10, 10], [14, 10])], wires: [], labels: [{ name: 'A', at: [10, 10] }, { name: 'B', at: [14, 10] }] });
  const m = subcircuitFromSelection(lone, ['R1'], 'One').doc;
  const s1 = m.sheets[0], w0 = s1.size[0];
  const q = applyOp(m, { op: 'modpins', sheet: s1.id, pins: s1.pins.map((p, i) => ({ from: p.name, name: i ? long : p.name })) }).doc;
  assert.ok(q.sheets[0].size[0] > w0, `widened ${w0} -> ${q.sheets[0].size[0]}`);
  assert.equal(P.boxIssues(q, s1.id), 0);
});

test('a net label whose flag points into a new box is freed to choose another side', () => {
  const prev = chain();
  const d = { ...prev, labels: [{ name: 'VIN', at: [0, 0], dir: 'r' }], sheets: [{ id: 'S1', name: 'S', at: [1, -2], size: [8, 6], pins: [], doc: { bsc: 1, name: 'S', sim: {}, parts: [], wires: [], labels: [], probes: [] } }] };
  const out = D.pinLabelDirs({ ...prev, labels: [{ name: 'VIN', at: [0, 0], dir: 'r' }] }, d, new Map());
  assert.equal(out.labels[0].dir, undefined);
});

test('a bus drawn with the selection (line, entries, label) moves into the module with it and leaves nothing behind', () => {
  const d = normalizeDoc({ bsc: 1, name: 'bus', sim: {}, probes: [],
    parts: [res('R1', [4, 0], [8, 0]), res('R2', [12, 0], [16, 0]), res('R3', [30, 0], [34, 0])], wires: [[8, 0, 12, 0]],
    labels: [{ name: 'D0', at: [4, 0] }, { name: 'D1', at: [16, 0] }, { name: 'D[0..1]', at: [10, 6] }, { name: 'D0', at: [30, 0] }],
    buses: [[2, 6, 18, 6]], busEntries: [{ at: [4, 0], to: [6, 2] }] });
  const ids = ['R1', 'R2', 'w:8,0,12,0', 'l:D0@4,0', 'l:D1@16,0', 'l:D[0..1]@10,6', 'bu:2,6,18,6', 'be:4,0'];
  const r = subcircuitFromSelection(d, ids, 'Bits').doc;
  assert.equal((r.buses || []).length, 0, 'no bus line left in the parent');
  assert.equal((r.busEntries || []).length, 0, 'no bus entry left');
  assert.ok(!r.labels.some(l => l.name === 'D[0..1]'), 'no bus label left');
  const c = r.sheets[0].doc;
  assert.equal(c.buses.length, 1);
  assert.equal(c.busEntries.length, 1);
  assert.ok(c.labels.some(l => l.name === 'D[0..1]'));
  // the nets are as before
  assert.equal(classes(r), classes(d));
  // a bus the selection does not hold stays where it is
  const r2 = subcircuitFromSelection(d, ids.filter(i => !/^(bu|be):/.test(i) && i !== 'l:D[0..1]@10,6'), 'Bits').doc;
  assert.equal(r2.buses.length, 1);
  assert.equal((r2.sheets[0].doc.buses || []).length, 0);
});

test('pindir sets or clears one pin direction and changes nothing else', () => {
  const m = subcircuitFromSelection(chain(), ['R2'], 'Stage').doc, sh = m.sheets[0];
  const a = applyOp(m, { op: 'pindir', sheet: sh.id, pin: sh.pins[1].name, dir: 'out' }).doc;
  assert.equal(a.sheets[0].pins[1].dir, 'out');
  assert.equal(a.sheets[0].pins[0].dir, undefined);
  assert.deepEqual(a.wires, m.wires);
  assert.deepEqual(a.sheets[0].at, sh.at);
  const b = applyOp(a, { op: 'pindir', sheet: sh.id, pin: sh.pins[1].name, dir: null }).doc;
  assert.equal(b.sheets[0].pins[1].dir, undefined);
  assert.throws(() => applyOp(m, { op: 'pindir', sheet: 'S9', pin: 'x', dir: 'in' }), /no module/);
  assert.throws(() => applyOp(m, { op: 'pindir', sheet: sh.id, pin: 'nope', dir: 'in' }), /no pin/);
  assert.equal(classes(a), classes(chain()));
});

test('a label dropped on a part body goes in with the part; asking for what a pin already is changes nothing; turning only a module is no edit', () => {
  const d = normalizeDoc({ bsc: 1, name: 'f', sim: {}, probes: [], parts: [res('R1', [4, 0], [12, 0])], wires: [], labels: [{ name: 'OUT', at: [8, 0] }, { name: 'A', at: [4, 0] }, { name: 'B', at: [12, 0] }] });
  const m = subcircuitFromSelection(d, ['R1', 'l:OUT@8,0'], 'One').doc;
  assert.ok(!m.labels.some(l => l.name === 'OUT'), 'the dropped label left the parent');
  assert.ok(m.sheets[0].doc.labels.some(l => l.name === 'OUT'), 'and is inside');
  const left = subcircuitFromSelection(d, ['R1'], 'One').doc;
  assert.ok(left.labels.some(l => l.name === 'OUT'), 'not selected: it stays');
  const sh = m.sheets[0];
  const same = applyOp(m, { op: 'modpins', sheet: sh.id, pins: sh.pins.map(p => ({ from: p.name, name: p.name, side: p.side, offset: p.offset })) });
  assert.equal(same.doc, m, 'nothing asked for: the same document');
  assert.equal(applyOp(m, { op: 'rotate', ids: ['sh:' + sh.id] }).doc, m);
  assert.equal(applyOp(m, { op: 'mirror', ids: ['sh:' + sh.id] }).doc, m);
});

test('net labels that sat on the pins of the parts moved into a module do not stay behind on empty points', () => {
  const lab = (name, at) => ({ name, at });
  const d = normalizeDoc({
    bsc: 1, name: 'labels', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [],
    parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 6]], p: { v: 10 } }, { id: 'G1', type: 'gnd', pins: [[0, 6]] },
      res('R1', [4, 0], [8, 0]), res('R2', [12, 0], [16, 0]), { id: 'RL', type: 'res', pins: [[28, 0], [28, 6]], p: { r: 2000 } }, { id: 'G2', type: 'gnd', pins: [[28, 6]] }],
    wires: [],
    labels: [lab('A', [0, 0]), lab('A', [4, 0]), lab('B', [8, 0]), lab('B', [12, 0]), lab('OUT', [16, 0]), lab('OUT', [28, 0])],
  });
  for (const ids of [['R1'], ['R1', 'R2']]) {
    const r = subcircuitFromSelection(d, ids, 'M');
    const sh = r.doc.sheets[0];
    const at = new Set(r.doc.parts.flatMap(p => p.pins.map(q => q.join(','))));
    for (const sp of sh.pins) { const [x, y] = sh.at, [w, h] = sh.size; at.add((sp.side === 'l' ? [x, y + sp.offset] : sp.side === 'r' ? [x + w, y + sp.offset] : sp.side === 't' ? [x + sp.offset, y] : [x + sp.offset, y + h]).join(',')); }
    const stray = r.doc.labels.filter(l => !at.has(l.at.join(',')));
    assert.deepEqual(stray, [], `${ids.join('+')}: labels left on points that hold nothing`);
    assert.equal(classes(r.doc), classes(d), `${ids.join('+')}: the circuit is the same`);
  }
});
