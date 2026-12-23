// The fallback JS engine's tline with the SPICE O/LTRA DC model (`ltra_dc`, j6/tline.ts = tline.rs dc_model) and the
// bounded slope of a division by zero (j6/bsrc.ts = bsrc.rs F2::Div). The reference numbers are the Rust engine's own on
// the same circuits, made with `bspice op`.
// Run: node --test ui/tests/js-vr.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { compileExpr, evalProg } = await vite.ssrLoadModule('/src/engine/js/j6/bsrc.ts');

/** parts: [id, type, params, [net names], extra?]; every pin its own grid point and a label, net "0" a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets, extra], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p, ...(extra ?? {}) });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-9, ...sim } };
}
function load(d) {
  const e = new JsEngine();
  const ld = e.load(structuredClone(d));
  assert.deepEqual(ld.filter(x => x.severity === 'error'), [], `load: ${JSON.stringify(ld)}`);
  return e;
}
/** the operating point: named node voltages and the currents into each part's pins */
function op(d) {
  const e = load(d), f = e.frame();
  const v = name => { const l = d.labels.find(l => l.name === name); assert.ok(l, `label ${name}`); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  const pin = id => { const k = d.parts.findIndex(p => p.id === id); assert.ok(k >= 0, `part ${id}`); return f.pinI[k]; };
  return { e, f, v, pin };
}
/** |got - want| <= rel |want| + abs */
function near(got, want, what, rel = 1e-3, abs = 1e-9) {
  assert.ok(Number.isFinite(got), `${what}: ${got}`);
  const err = Math.abs(got - want);
  assert.ok(err <= rel * Math.abs(want) + abs, `${what}: JS ${got} vs Rust ${want} (error ${err})`);
}
function nearVec(got, want, what, rel = 1e-3, abs = 1e-9) {
  assert.equal(got.length, want.length, `${what}: ${got.length} pins, want ${want.length}`);
  for (let k = 0; k < got.length; k++) near(got[k], want[k], `${what}[${k}]`, rel, abs);
}

// RG64A: an O/LTRA coax line as magnetics.rs emits it (z0, td, r, g = 0, len, rref = 0, ltra_dc = 1); 1 V through 1 Ohm.
const RG = { z0: 48.00011684127858, td: 2.4000058420639289e-9, r: 0.25382, g: 0, len: 0.30480370641307, rref: 0, ltra_dc: 1 };
const RG_DEFAULT = (({ ltra_dc, ...r }) => r)(RG);
/** T1 pins A+ A- B+ B-: open reference (A- and B+ grounded, B- through 1 GOhm to ground: the bench's pair 1-3), or the
 *  2-wire loop (A- and B- grounded, B+ through 50 Ohm) */
function rg(tpar, open) {
  const parts = [['V1', 'vdc', { v: 1 }, ['S', '0']], ['RS', 'res', { r: 1 }, ['S', 'A']],
    ['T1', 'tline', tpar, open ? ['A', '0', '0', 'Q'] : ['A', '0', 'B', '0']]];
  parts.push(open ? ['RL', 'res', { r: 1e9 }, ['Q', '0']] : ['RL', 'res', { r: 50 }, ['B', '0']]);
  return doc(parts);
}

test('RG64A O/LTRA line (ltra_dc = 1): open reference pins and the 2-wire loop are the Rust engine', () => {
  // open reference: the return current is an ideal current source, so B- = Q lifts to -i * 1 GOhm (i = 1 / (1 + r len))
  const i = 0.928190300513209, o = op(rg(RG, true));
  near(o.v('A'), 0.07180969948679061, 'open V(A)');
  near(o.v('Q'), -928190300.5132093, 'open V(Q)');
  nearVec(o.pin('T1'), [i, -i, -i, i], 'open I(T1)');
  nearVec(o.pin('RL'), [-i, i], 'open I(RL)');
  // 2-wire loop: identical to the line's own 2-port DC limit; i = 1 / (1 + r len + 50)
  const il = 0.0195781437547046, l = op(rg(RG, false));
  near(l.v('A'), 0.9804218562452954, 'loop V(A)');
  near(l.v('B'), 0.978907187735231, 'loop V(B)');
  nearVec(l.pin('T1'), [il, -il, -il, il], 'loop I(T1)');
  nearVec(l.pin('RL'), [il, -il], 'loop I(RL)');
});

test('without ltra_dc the line keeps its own 2-port DC limit (open reference passes ~1 nA, not a lifted pin)', () => {
  const o = op(rg(RG_DEFAULT, true));
  near(o.v('A'), 0.9999999989999999, 'default open V(A)', 0, 1e-9);
  near(o.v('Q'), -0.9999999989226347, 'default open V(Q)', 1e-3, 1e-9);
  nearVec(o.pin('T1'), [9.99999335302e-10, -9.99999998923e-10, -9.99999998923e-10, 9.99999998923e-10], 'default open I(T1)', 1e-2, 1e-12);
  // the 2-wire loop is the same in both models
  const l = op(rg(RG_DEFAULT, false));
  near(l.v('A'), 0.980421856245296, 'default loop V(A)');
  near(l.v('B'), 0.9789071877352317, 'default loop V(B)');
});

test('ltra_dc with r = 0 is a short through the ladder (nseg 1 and 2), as the Rust engine', () => {
  for (const nseg of [1, 2]) {
    const p = { z0: 50, td: 2e-9, r: 0, g: 0, len: 1, rref: 0, ltra_dc: 1, nseg };
    const l = op(rg(p, false)), il = 1 / 51;
    near(l.v('A'), 0.9803921568627451, `nseg ${nseg} loop V(A)`);
    near(l.v('B'), 0.9803921568627451, `nseg ${nseg} loop V(B)`);
    nearVec(l.pin('T1'), [il, -il, -il, il], `nseg ${nseg} loop I(T1)`);
    // open reference: i = 1 / (1 + 0) A, V(A) = 0, V(Q) = -i * 1 GOhm
    const o = op(rg(p, true));
    near(o.v('A'), 0, `nseg ${nseg} open V(A)`, 0, 1e-9);
    near(o.v('Q'), -999999999.9999999, `nseg ${nseg} open V(Q)`);
    nearVec(o.pin('T1'), [1, -1, -1, 1], `nseg ${nseg} open I(T1)`);
  }
});

test('a transient after the operating point starts at the O DC steady state (ladder internal nodes and branch currents)', () => {
  const d = rg(RG, false), dt = 0.05e-9;
  d.sim.dt = dt;
  const e = load(d), key = d.labels.find(l => l.name === 'B').at.join(',');
  const b = () => e.frame().nodeV[e.frame().netOfPoint.get(key)];
  const want = 50 / (51 + 0.25382 * 0.30480370641307);
  assert.ok(Math.abs(b() - want) < 1e-9, `OP V(B) ${b()} want ${want}`);
  const pts = [b()];
  e.setDt(dt); e.onStep = () => pts.push(b());
  for (let k = 0; k < 80 && e.frame().t < 1.9e-9; k++) { const r = e.advance(dt * 50, 20000); assert.ok(!r.halted, `halted at ${e.frame().t}: ${JSON.stringify(r.diags)}`); }
  assert.ok(pts.length > 10, `only ${pts.length} samples`);
  for (const x of pts) assert.ok(Math.abs(x - want) < 2e-4, `V(B) = ${x} want ${want} (${pts.length} samples to ${e.frame().t})`);
});

test('ltra_dc = 1 is refused off the constant-R ideal line (g = 0, rref = 0)', () => {
  const cases = [
    ['g = 1m', doc([['V1', 'vdc', { v: 1 }, ['S', '0']], ['T1', 'tline', { ...RG, g: 1e-3 }, ['A', '0', 'B', '0']]])],
    ['rref missing (1 mOhm)', doc([['V1', 'vdc', { v: 1 }, ['S', '0']], ['T1', 'tline', { ...RG, rref: undefined }, ['A', '0', 'B', '0']]])],
    ['rref = 1 mOhm', doc([['V1', 'vdc', { v: 1 }, ['S', '0']], ['T1', 'tline', { ...RG, rref: 1e-3 }, ['A', '0', 'B', '0']]])],
    ['coax geometry', doc([['V1', 'vdc', { v: 1 }, ['S', '0']], ['T1', 'tline', { ...RG, len: 1 }, ['A', '0', 'B', '0'], { variant: 'coax' }]])],
  ];
  const MSG = 'ltra_dc = 1 needs the ideal variant, g = 0 and rref = 0';
  for (const [name, d] of cases) {
    const e = new JsEngine(), ld = e.load(structuredClone(d));
    const diag = ld.find(x => x.code === 'E_PARAM' && x.severity === 'error');
    assert.ok(diag, `${name}: no E_PARAM in ${JSON.stringify(ld.map(x => [x.code, x.message]))}`);
    assert.ok(diag.message.includes(MSG), `${name}: ${diag.message}`);
  }
});

test('a zero divisor in bsrc keeps ngspice PTdivide value and takes a bounded 1e9 slope (bsrc.rs F2::Div)', () => {
  const p = compileExpr('v(2)/v(3)', 4, 0);
  const at = (a, b) => { const g = new Array(p.pins.length).fill(0); const v = evalProg(p, [a, b], 0, g); return [v, g]; };
  const m = 1 / 1e-9;
  assert.ok(m <= 1e9, `${m}`);
  const g = (got, want, what) => { for (let k = 0; k < want.length; k++) near(got[k], want[k], `${what} slope ${k}`, 1e-12, 1e-9); };
  // the first iterate of the NTC: both 0, the value is 0 / 1e-32 and the slopes are 1e9 and 0
  let [v, gr] = at(0, 0); assert.equal(v, 0, 'value 0/0'); g(gr, [m, 0], '0/0');
  // a nonzero numerator over a zero divisor: the value stays ngspice's PTdivide and the slopes stay within 1e9
  [v, gr] = at(1, 0); assert.ok(Math.abs(v - 1 / 1e-32) <= 1e-6 * 1e32, `${v}`); g(gr, [m, -m], '1/0');
  [v, gr] = at(-2, 0); assert.ok(Math.abs(v + 2 / 1e-32) <= 1e-6 * 2e32, `${v}`); g(gr, [m, m], '-2/0');
  // a divisor just under the floor on the negative side takes the negative floor
  [v, gr] = at(0.5, -1e-10); assert.ok(Math.abs(v + 5e9) <= 1e-6 * 5e9, `${v}`); g(gr, [-m, -m], '0.5/-1e-10');
  // a divisor under the floor with a nonzero numerator does not get the 1e18 slope: the largest entry stays m
  [v, gr] = at(1, 1e-12); assert.ok(Math.abs(v - 1e12) <= 1e-6 * 1e12, `${v}`); g(gr, [m, -m], '1/1e-12');
  // away from the floor: a / b with the exact derivatives 1 / b and -a / b^2
  [v, gr] = at(1, 2); near(v, 0.5, '1/2 value', 1e-12, 1e-15); g(gr, [0.5, -0.25], '1/2');
  [v, gr] = at(3, -0.5); near(v, -6, '3/-0.5 value', 1e-12, 1e-12); g(gr, [-2, -12], '3/-0.5');
});

test('NTC-bsrc deck (a division by a carrier that starts at 0 V) solves as the Rust engine', () => {
  // crates/bs-engine/tests/it/v4_bsrc.rs a_division_by_a_divisor_that_starts_at_zero_converges:
  // V1 2 V; R1 1k in-a; I1 1 A x-0; R2 1 x-0; B1 pins a,b,a,b,x out=i expr v(2,3)/v(4); RB 1e6 b-0
  const d = doc([
    ['V1', 'vdc', { v: 2 }, ['in', '0']],
    ['R1', 'res', { r: 1000 }, ['in', 'a']],
    ['I1', 'idc', { i: 1 }, ['x', '0']],
    ['R2', 'res', { r: 1 }, ['x', '0']],
    ['B1', 'bsrc', { out: 'i', expr: 'v(2,3)/v(4)' }, ['a', 'b', 'a', 'b', 'x']],
    ['RB', 'res', { r: 1e6 }, ['b', '0']],
  ]);
  const o = op(d);
  near(o.v('in'), 2, 'V(in)', 0, 1e-12);
  near(o.v('a'), 1.9980019999983438, 'V(a)');
  near(o.v('b'), 1.998000001998342, 'V(b)');
  near(o.v('x'), 1, 'V(x)');
  const i = 0.00000199800000189043;
  nearVec(o.pin('B1'), [i, -i, 0, 0, 0], 'I(B1)');
  nearVec(o.pin('R1'), [i, -i], 'I(R1)');
  nearVec(o.pin('I1'), [-1, 1], 'I(I1)');
  nearVec(o.pin('R2'), [1, -1], 'I(R2)');
  nearVec(o.pin('RB'), [i, -i], 'I(RB)');
});
