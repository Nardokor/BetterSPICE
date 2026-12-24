// FV1 / HX4-9 in the JS fallback engine: an operating point whose discrete parts keep switching (W_DC_CYCLE: a 555 astable)
// stopped after the last accept had flipped the states, so the pin currents and the transient's start belonged to another
// state than the node voltages, and JS started the 555 in the other half of its cycle from WASM (j3: U1.q JS [0,1,0,1,0],
// WASM [1,0,1,0,1,0]). As engine.rs op_from, the parts now go back to the states the solution was solved with: Kirchhoff
// holds at every net of the first frame, U1 out carries R1's current, vcc what V1 supplies, and U1's q is WASM's (with a
// WASM package: BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg).
// Run: node --test ui/tests/js-dc-cycle-kcl.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const root = path.join(here, '..', '..');
const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));

/** The JS engine's first frame (the operating point): Kirchhoff at every net, each part's pin currents. */
function opOf(doc) {
  const e = new JsEngine();
  const diags = e.load(doc);
  const f = e.frame();
  const net = pt => f.netOfPoint.get(`${pt[0]},${pt[1]}`);
  const sum = new Map(), big = new Map();
  doc.parts.forEach((p, i) => p.pins.forEach((pt, k) => {
    const n = net(pt), cur = f.pinI[i]?.[k] ?? 0;
    if (n === undefined || n === 0) return;
    sum.set(n, (sum.get(n) ?? 0) + cur);
    big.set(n, Math.max(big.get(n) ?? 0, Math.abs(cur)));
  }));
  return { e, diags, f, net, sum, big, pin: (id, k) => f.pinI[doc.parts.findIndex(p => p.id === id)][k] };
}

for (const rel of ['oscillators/555-astable.bsc', 'timing/555-astable-duty-below-50-percent-steering-diode.bsc', 'latches-and-flip-flops/master-slave-d-flip-flop.bsc', 'control-systems/bang-bang-thermostat-hysteresis.bsc']) {
  test(`JS operating point that keeps switching: Kirchhoff holds at every net (${rel})`, () => {
    const { sum, big } = opOf(example(rel));
    for (const [n, s] of sum) assert.ok(Math.abs(s) <= 1e-9 + 1e-6 * big.get(n), `${rel}: the pin currents into net ${n} sum to ${s} A (largest ${big.get(n)} A)`);
  });
}

test('JS 555 astable operating point: W_DC_CYCLE, out carries R1\'s current, vcc what V1 supplies, tens of mW (engine.rs numbers)', () => {
  const doc = example('oscillators/555-astable.bsc');
  const { diags, f, net, pin } = opOf(doc);
  assert.ok(diags.some(d => d.code === 'W_DC_CYCLE'), JSON.stringify(diags.map(d => d.code)));
  const R1 = doc.parts.find(p => p.id === 'R1');
  const iR1 = (f.nodeV[net(R1.pins[0])] - f.nodeV[net(R1.pins[1])]) / 470;
  assert.ok(Math.abs(pin('U1', 2) + iR1) < 1e-9, `U1 out ${pin('U1', 2)} A, R1 carries ${iR1} A`);
  assert.ok(Math.abs(pin('U1', 7) + pin('V1', 0)) < 1e-7, `U1 vcc ${pin('U1', 7)} A, V1 ${pin('V1', 0)} A`);
  const U1 = doc.parts.find(p => p.id === 'U1');
  const pw = U1.pins.reduce((a, pt, k) => a + f.nodeV[net(pt)] * pin('U1', k), 0);
  assert.ok(pw > 0 && pw < 0.2, `U1 power ${pw} W`);
});

test('JS 555 astable: the transient starts in the state the operating point was solved with (U1.q 1, 0, 1, ... as WASM; it was 0, 1, 0, ...)', () => {
  const doc = example('oscillators/555-astable.bsc');
  const { e, pin } = opOf(doc);
  // out sources R1's and the LED's current at the operating point: q is 1 there
  assert.ok(pin('U1', 2) < -5e-3, `U1 out at the operating point ${pin('U1', 2)} A`);
  e.advance(3e-3, 1e9);
  const d = e.takeDigital();
  const v = Object.keys(d.value).map(k => d.value[k]);
  assert.deepEqual(v.slice(0, 5), [1, 0, 1, 0, 1], `U1.q ${JSON.stringify(v)} at ${JSON.stringify(Object.values(d.t))}`);
  assert.equal(d.t[0], 0);
});

test('JS 555 astable starts in the state WASM starts in (U1 out at the first frame)', { skip: wasm ? false : 'no WASM package' }, () => {
  const doc = example('oscillators/555-astable.bsc');
  const { pin } = opOf(doc);
  const w = new wasm.Engine(JSON.stringify(doc));
  const wf = w.frame(), ids = [...w.partIds()];
  const wpin = (id, k) => wf.pinI[ids.indexOf(id)][k];
  // out (pin 2) high drives R1 and the LED, low takes nothing from them: the two states differ by milliamps
  for (const k of [2, 7]) assert.ok(Math.abs(pin('U1', k) - wpin('U1', k)) < 1e-6, `U1 pin ${k}: JS ${pin('U1', k)} A, WASM ${wpin('U1', k)} A`);
});

/** the operating point of parts given with their nets, as crates/bs-engine/tests/it/dc_cycle_kcl.rs builds them */
function point(parts) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  const diags = e.load({ bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] });
  const f = e.frame();
  return { cycle: [...diags, ...(f.diags ?? [])].some(d => d.code === 'W_DC_CYCLE'), v: n => f.nodeV[f.netOfPoint.get(L.find(l => l.name === n).at.join(','))] };
}
const supply = ['V1', 'vdc', null, { v: 5 }, ['vdd', '0']];
const driver = { vth: 2.5, vhys: 0.5, vdd_uvlo: 3, tpd: 0 };

test('a part without a saved state is no cycle', () => {
  const r = point([supply, ['U1', 'gatedrv', 'low', driver, ['vdd', 'vdd', '0', 'q']], ['S1', 'vswitch', null, { von: 3, voff: 2, ron: 1, roff: 1e9 }, ['o', '0', 'q', '0']],
    ['RL', 'res', null, { r: 1000 }, ['vdd', 'o']], ['U2', 'supervisor', 'reset', { vth: 7 }, ['vdd', '0', 'r']]]);
  assert.ok(!r.cycle && r.v('o') < 0.01, `${r.v('o')} V`);
});

test('a part that reports a change every time is settled', () => {
  assert.ok(!point([['V1', 'vdc', null, { v: 12 }, ['vin', '0']], ['VC', 'vdc', null, { v: 2 }, ['comp', '0']], ['RZ', 'res', null, { r: 1 }, ['z', '0']],
    ['U1', 'pwmctl', 'cmode', { fsw: 1e5 }, ['vin', '0', 'z', 'comp', '0', 'gate', 'n1', 'n2', 'n3']], ['RG', 'res', null, { r: 1000 }, ['gate', '0']]]).cycle);
});

test('the last digits of a sampled voltage are no cycle', () => {
  // an ADC saves the voltage it sampled, which differs in its last digits from round to round (112 of 300 input voltages warned)
  for (let k = 0; k < 60; k++) {
    const d = example('data-converters/programmable-gain-amplifier-4052-adc-code-bar.bsc'), v = 0.05 + 0.0155 * k;
    d.parts.find(p => p.id === 'VI').p.v = v;
    assert.ok(!new JsEngine().load(d).some(x => x.code === 'W_DC_CYCLE'), `${v} V`);
  }
});

test('saved states are compared by value: bigints, typed arrays, NaN and Infinity', async () => {
  const { sameState, copyState, unmoved } = await vite.ssrLoadModule('/src/engine/js/stateCompare.ts');
  const make = () => ({ n: 3n, big: 2n ** 63n - 1n, a: new Float64Array([1, NaN, Infinity]), m: new Map([['k', [1n, -0]]]), s: new Set(['x']), t: null, u: undefined });
  const a = make(), c = copyState(a);
  assert.ok(sameState(a, make()) && sameState(a, c));
  c.a[0] = 2; c.m.get('k')[0] = 2n;
  assert.ok(sameState(a, make()), 'the copy stands on its own');
  for (const [x, y] of [[3n, 4n], [3n, 3], [NaN, Infinity], [NaN, null], [new Float64Array([1]), [1]], [new Float64Array([1]), new Float32Array([1])], [[1, 2], [1]], [{ a: 1 }, { b: 1 }], [{ a: undefined }, {}]]) assert.ok(!sameState(x, y), `${x} ${y}`);
  const loop = { v: 1 }; loop.me = loop;
  assert.ok(sameState(loop, copyState(loop)));
  // rounding is no change where the caller says so, a bit is
  assert.ok(!sameState([0.40249339399830857], [0.4024933939983061]) && sameState([0.40249339399830857], [0.4024933939983061], unmoved) && !sameState([0], [1], unmoved));
});

test('a ring that never settles is a cycle', () => {
  const ring = [supply, ['U3', 'comparator', null, { hyst: 0.1 }, ['r', 'o', 'o', 'vdd', '0']], ['R1', 'res', null, { r: 1e4 }, ['vdd', 'r']], ['R2', 'res', null, { r: 1e4 }, ['r', '0']]];
  assert.ok(point(ring).cycle);
  assert.ok(point([...ring, ['U4', 'adc', null, { bits: 4, fs: 0, vref: 5 }, ['r', 'vdd', 'd0', 'd1', 'd2', 'd3', '0']]]).cycle, 'beside an ADC');
  assert.ok(point([...ring, ['U1', 'gatedrv', 'low', driver, ['vdd', 'vdd', '0', 'q']]]).cycle);
  assert.ok(point([supply, ['B1', 'bsrc', null, { out: 'v', expr: '5-v(2,3)' }, ['i', '0', 'q', '0']], ['U1', 'gatedrv', 'low', driver, ['i', 'vdd', '0', 'q']]]).cycle);
});
