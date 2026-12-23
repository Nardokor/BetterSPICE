// One probe, a chosen quantity (ui/src/engine/probepair.ts) and the .bsc round trip of probes.
// Run: node --test ui/tests/probepair.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const P = await import('../src/engine/probepair.ts');
// docops.ts cannot be loaded by plain node (TypeScript parameter properties), so the probe rule of normalizeDoc is mirrored
// here (a probe without a kind gets one, the rest is kept as written). The real load and save of every example runs in
// tools/qa/probe-quantity.mjs, in the built UI.
const normalizeDoc = raw => ({ ...raw, probes: (raw.probes ?? []).map(p => (p.kind === 'v' || p.kind === 'vd' || p.kind === 'i' || (p.kind === 'q' && typeof p.part === 'string' && typeof p.q === 'string' && p.q !== '') ? p : { ...p, kind: p.part && !p.at ? 'i' : p.at && p.ref ? 'vd' : 'v' })) });

// V1 -- R1 -- R2 -- gnd, with a third part R3 hanging on the middle node (three pins on it)
const doc = () => normalizeDoc({
  bsc: 1, name: 't',
  parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 10]] },
    { id: 'R1', type: 'res', pins: [[4, 0], [8, 0]] },
    { id: 'R2', type: 'res', pins: [[8, 4], [8, 10]] },
    { id: 'R3', type: 'res', pins: [[12, 0], [12, 10]] },
    { id: 'U1', type: 'opamp', pins: [[20, 0], [20, 2], [24, 1]] },
    { id: 'G', type: 'gnd', pins: [[0, 10]] },
  ],
  wires: [], labels: [], probes: [],
});
// nets: A = R1 pin 0 and V1 pin 0 (2 pins), B = R1 pin 1, R2 pin 0, R3 pin 0 (3 pins), C = R2 pin 1 with ground, D = R3 pin 0 alone
const netOf = pt => ({ '4,0': 1, '0,0': 1, '8,0': 2, '8,4': 2, '12,0': 2, '8,10': 3, '0,10': 3, '12,10': 3, '20,0': 5, '20,2': 5, '24,1': 6, '99,99': 7 })[pt.join(',')];
const label = at => `V ${at.join(',')}`;
let n = 0;
const newPair = () => 'pr' + ++n;
const apply = (d, ops) => { let x = d; for (const o of ops) x = step(x, o); return x; };
// a tiny stand-in for the document ops this module emits: probe, set on p:label, del of p:label
function step(d, o) {
  const probes = d.probes.slice();
  if (o.op === 'probe') probes.push({ ...o.probe });
  else if (o.op === 'set') { const i = probes.findIndex(p => 'p:' + p.label === o.id); probes[i] = { ...probes[i], [o.key]: o.value }; if (o.value === undefined) delete probes[i][o.key]; }
  else if (o.op === 'del') o.ids.forEach(id => { const i = probes.findIndex(p => 'p:' + p.label === id); if (i >= 0) probes.splice(i, 1); });
  return { ...d, probes };
}

test('current is offered on a pin of a two-pin part and on a net with exactly two pins, with a reason elsewhere', () => {
  const d = doc();
  assert.deepEqual(P.currentOffer(d, netOf, [4, 0]), { part: 'R1' });
  assert.deepEqual(P.currentOffer(d, netOf, [8, 4]), { part: 'R2' });
  const wire = P.currentOffer(d, netOf, [0, 0]);   // net A: V1 pin and R1 pin, one of them a two-pin part (V1 too)
  assert.ok('part' in wire);
  const mid = P.currentOffer(d, { __proto__: null, ...{} } && (pt => ({ '5,5': 2 })[pt.join(',')] ?? netOf(pt)), [5, 5]); // a wire point on net B (three pins)
  assert.ok('why' in mid); assert.match(mid.why, /3 part pins/);
  assert.match(P.currentOffer(d, netOf, [99, 99]).why, /Only one|no current/);
  assert.match(P.currentOffer(d, () => undefined, [50, 50]).why, /no wire or pin/);
  // an op amp pin is not a two-pin part
  assert.ok('why' in P.currentOffer(d, netOf, [24, 1]));
});

test('voltage probe to both: a current probe is added, both share a pair, the first is the primary', () => {
  let d = doc();
  d = { ...d, probes: [{ label: 'V OUT', kind: 'v', at: [4, 0], scope: 1 }] };
  const r = P.quantityOps(d, d.probes[0], 'vi', netOf, label, newPair);
  assert.ok(r.ops);
  const out = apply(d, r.ops);
  assert.equal(out.probes.length, 2);
  const [v, i] = out.probes;
  assert.equal(v.kind, 'v'); assert.equal(i.kind, 'i'); assert.equal(i.part, 'R1'); assert.equal(i.scope, 1);
  assert.equal(v.pair, i.pair); assert.ok(v.pair);
  assert.equal(P.quantityOf(out.probes, v), 'vi'); assert.equal(P.quantityOf(out.probes, i), 'vi');
  assert.ok(P.isPrimary(out.probes, v)); assert.ok(!P.isPrimary(out.probes, i));
  assert.deepEqual(P.tagMembers(out.probes, v).map(p => p.kind), ['v', 'i']);
  v.tagShow = 'i'; assert.deepEqual(P.tagMembers(out.probes, v).map(p => p.kind), ['i']);
  v.tagShow = 'v'; assert.deepEqual(P.tagMembers(out.probes, v).map(p => p.kind), ['v']);
});

test('both back to voltage only: the current probe goes, the voltage probe is a plain one again; to current only: the tag moves', () => {
  let d = { ...doc(), probes: [{ label: 'V OUT', kind: 'v', at: [4, 0], value: true, tag: [3, 3] }] };
  d = apply(d, P.quantityOps(d, d.probes[0], 'vi', netOf, label, newPair).ops);
  d.probes[0].tagShow = 'vi'; d.probes[1].noScope = true;
  const onlyV = apply(d, P.quantityOps(d, d.probes[0], 'v', netOf, label, newPair).ops);
  assert.deepEqual(onlyV.probes.map(p => p.kind), ['v']);
  assert.equal(onlyV.probes[0].pair, undefined); assert.equal(onlyV.probes[0].tagShow, undefined);
  const onlyI = apply(d, P.quantityOps(d, d.probes[0], 'i', netOf, label, newPair).ops);
  assert.deepEqual(onlyI.probes.map(p => p.kind), ['i']);
  assert.equal(onlyI.probes[0].value, true); assert.deepEqual(onlyI.probes[0].tag, [3, 3]);
  assert.equal(onlyI.probes[0].pair, undefined); assert.equal(onlyI.probes[0].noScope, undefined);
  assert.equal(P.quantityOf(onlyI.probes, onlyI.probes[0]), 'i');
});

test('current probe to voltage and to both uses the part pin 0 for the voltage', () => {
  let d = { ...doc(), probes: [{ label: 'I R2', kind: 'i', part: 'R2' }] };
  const both = apply(d, P.quantityOps(d, d.probes[0], 'vi', netOf, label, newPair).ops);
  assert.deepEqual(both.probes.map(p => p.kind), ['i', 'v']);
  assert.deepEqual(both.probes[1].at, [8, 4]);
  const v = apply(d, P.quantityOps(d, d.probes[0], 'v', netOf, label, newPair).ops);
  assert.deepEqual(v.probes.map(p => p.kind), ['v']);
});

test('where there is no single current path only voltage is offered, with the reason', () => {
  let d = { ...doc(), probes: [{ label: 'V N', kind: 'v', at: [5, 5] }] };
  const nn = pt => ({ '5,5': 2 })[pt.join(',')] ?? netOf(pt);
  const r = P.quantityOps(d, d.probes[0], 'vi', nn, label, newPair);
  assert.ok(r.why && !r.ops); assert.match(r.why, /3 part pins meet on this net, so there is no single current\. Probe a part pin\./);
  const o = P.offerFor(d, d.probes[0], nn);
  assert.equal(o.v, true); assert.equal(o.i, false); assert.match(o.why, /so there is no single current. Probe a part pin./);
  const diff = { label: 'V D', kind: 'vd', at: [4, 0], ref: [0, 10] };
  assert.match(P.quantityOps({ ...d, probes: [diff] }, diff, 'vi', netOf, label, newPair).why, /voltage only/);
  assert.deepEqual(P.quantityOps(d, d.probes[0], 'v', nn, label, newPair).ops, []);
});

test('scope choice: the member that is not chosen is measured but marked noScope', () => {
  let d = { ...doc(), probes: [{ label: 'V OUT', kind: 'v', at: [4, 0] }] };
  d = apply(d, P.quantityOps(d, d.probes[0], 'vi', netOf, label, newPair).ops);
  assert.equal(P.scopeChoice(d.probes, d.probes[0]), 'vi');
  const v = apply(d, P.scopeOps(d.probes, d.probes[0], 'v'));
  assert.equal(P.scopeChoice(v.probes, v.probes[0]), 'v');
  assert.deepEqual(v.probes.map(P.onScope), [true, false]);
  const i = apply(v, P.scopeOps(v.probes, v.probes[0], 'i'));
  assert.deepEqual(i.probes.map(P.onScope), [false, true]);
  const both = apply(i, P.scopeOps(i.probes, i.probes[0], 'vi'));
  assert.deepEqual(both.probes.map(P.onScope), [true, true]); assert.ok(!('noScope' in both.probes[0]) || both.probes[0].noScope === undefined);
});

test('a new file is a valid old file: kinds stay v and i, and the extra fields are plain data that survive JSON', () => {
  let d = { ...doc(), probes: [{ label: 'V OUT', kind: 'v', at: [4, 0] }] };
  d = apply(d, P.quantityOps(d, d.probes[0], 'vi', netOf, label, newPair).ops);
  d.probes[0].tagShow = 'v'; d.probes[1].noScope = true;
  const again = normalizeDoc(JSON.parse(JSON.stringify(d)));
  assert.deepEqual(again.probes, JSON.parse(JSON.stringify(d.probes)));
  assert.ok(again.probes.every(p => p.kind === 'v' || p.kind === 'i'));
  assert.ok(again.probes.every(p => p.kind === 'i' ? typeof p.part === 'string' : Array.isArray(p.at)));
});

test('all examples: load and save keep every probe exactly as it was', () => {
  // (fileURLToPath: the URL's path with its leading slash cut was relative on Linux, /root/bs/ui/root/bs/examples)
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../examples');
  let files = 0, probes = 0;
  for (const dir of fs.readdirSync(root)) {
    const dp = path.join(root, dir);
    if (!fs.statSync(dp).isDirectory()) continue;
    for (const f of fs.readdirSync(dp)) {
      if (!f.endsWith('.bsc')) continue;
      const raw = JSON.parse(fs.readFileSync(path.join(dp, f), 'utf8'));
      const d = normalizeDoc(JSON.parse(JSON.stringify(raw)));
      const saved = JSON.parse(JSON.stringify(d));
      const withKind = (raw.probes ?? []).map(p => (p.kind ? p : saved.probes[(raw.probes ?? []).indexOf(p)]));
      assert.deepEqual(saved.probes, withKind, `${dir}/${f}: probes changed by load and save`);
      // a part quantity (kind q) is no voltage or current: it is kept, and is not part of a pair
      for (const p of d.probes.filter(p => p.kind !== 'q')) { assert.ok(p.kind === 'v' || p.kind === 'vd' || p.kind === 'i', f); assert.equal(P.quantityOf(d.probes, p), p.kind === 'i' ? 'i' : 'v', `${f}: an old probe is single`); assert.ok(P.isPrimary(d.probes, p)); }
      files++; probes += d.probes.length;
    }
  }
  assert.ok(files >= 640, `examples found: ${files}`);
  console.log(`  ${files} examples, ${probes} probes unchanged`);
});

test('switching a selected probe to another quantity keeps a probe selected (voltage to current drops the voltage probe)', () => {
  const v = { label: 'VR1', kind: 'v', at: [4, 0] }, other = { label: 'V in', kind: 'v', at: [0, 0] };
  const i = { label: 'I R1', kind: 'i', part: 'R1' };
  // voltage -> current: the selected probe is gone, the new current probe takes the selection
  assert.equal(P.selectionAfter([other, v], [other, i], v), 'p:I R1');
  // a probe that is still there stays selected (voltage -> both)
  assert.equal(P.selectionAfter([other, v], [other, v, { ...i, pair: 'q1' }], v), 'p:VR1');
  // both -> current, the selected one being the voltage member of a pair: its companion is what is left
  const pv = { ...v, pair: 'q1' }, pi = { ...i, pair: 'q1' };
  assert.equal(P.selectionAfter([pv, pi], [pi], pv), 'p:I R1');
  // nothing left
  assert.equal(P.selectionAfter([v], [], v), null);
});

test('a current probe on a later pin of a part (I Q1 B) keeps that pin when it is switched to voltage or both', () => {
  // the probe of the current into pin 1 of a three-pin part: its voltage is the voltage of that same pin, not of pin 0
  const d = { ...doc(), parts: [...doc().parts, { id: 'U2', type: 'npn', pins: [[30, 0], [26, 2], [30, 6]] }], probes: [{ label: 'I U2 B', kind: 'i', part: 'U2', pin: 1 }] };
  const net = pt => ({ '30,0': 11, '26,2': 12, '30,6': 13 })[pt.join(',')];
  const p = d.probes[0];
  const v = P.quantityOps(d, p, 'v', net, at => `V ${at.join(',')}`, newPair);
  assert.ok(Array.isArray(v.ops), 'voltage is offered');
  const added = v.ops.find(o => o.op === 'probe').probe;
  assert.deepEqual(added.at, [26, 2], 'the voltage probe sits on the probed pin (the base)');
  const b = P.quantityOps(d, p, 'vi', net, at => `V ${at.join(',')}`, newPair);
  const addedV = b.ops.find(o => o.op === 'probe').probe;
  assert.deepEqual(addedV.at, [26, 2], 'Both: the voltage of the same pin as the current');
});
