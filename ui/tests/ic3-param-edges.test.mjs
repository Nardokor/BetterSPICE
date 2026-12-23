// IC3: the JS fallback twins of the four fixes behind the red ext_param_edges cases (crates/bs-engine/tests/
// ic3_param_edges.rs): the gas sensor's curve check and its live edit, the crystal's cm below c0 + cl, the ldo's fine
// difference step and the inamp's slew range floor. Closed forms.
// Run: node --test ui/tests/ic3-param-edges.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** A circuit from [id, type, variant, net names, params]: every pin on its own point with a label of its net, "0" the
 *  ground (one gnd part on a point labelled 0). */
function circuit(parts, dt = 1e-5) {
  let x = 0;
  const ps = [], labels = [];
  for (const [id, type, variant, nets, p] of parts) {
    const pins = nets.map(n => { x += 2; labels.push({ name: n, at: [x, 0] }); return [x, 0]; });
    ps.push({ id, type, ...(variant ? { variant } : {}), pins, p });
  }
  x += 2;
  ps.push({ id: 'GND', type: 'gnd', pins: [[x, 0]] });
  labels.push({ name: '0', at: [x, 0] });
  return { bsc: 1, name: 't', sim: { dt }, parts: ps, wires: [], labels, probes: [] };
}
const volt = (e, doc, n) => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(doc.labels.find(l => l.name === n).at.join(','))]; };
/** advance in whole live steps of `dt` to `stop`, in at most `cap` steps and 1 s of wall time per call (a run that
 *  crawls fails fast): the steps taken */
function run(e, stop, dt, cap) {
  let steps = 0;
  while (e.frame().t < stop - 0.5 * dt) {
    const r = e.advance(dt, 1000);
    assert.ok(!r.halted, JSON.stringify(r.diags));
    steps += r.steps;
    assert.ok(steps < cap, `${steps} steps reached only ${e.frame().t} s of ${stop} s`);
  }
  return steps;
}

const gasDoc = (variant, p) => circuit([['V1', 'vdc', null, ['h', '0'], { v: 5 }], ['V2', 'vdc', null, ['s', '0'], { v: 5 }], ['U1', 'gas', variant, ['h', '0', 's', 'a'], p], ['RL', 'res', null, ['a', '0'], { r: 10000 }]]);

test('gas: a curve with no finite Rs above 0 is refused, and a live ppm edit keeps the MQ-135 curve', () => {
  for (const [variant, k] of [[null, 1e6], [null, -1e6], ['mq135', 1e6], ['mq7', -1e6]]) {
    const d = new JsEngine().load(gasDoc(variant, { k }));
    assert.ok(d.some(x => x.code === 'E_PARAM' && x.message.includes('Rs must be finite and above 0')), `${variant} k ${k}: ${JSON.stringify(d)}`);
  }
  const doc = gasDoc('mq135', { ppm: 400 }), e = new JsEngine();
  assert.deepEqual(e.load(doc).filter(x => x.severity === 'error' || x.code === 'E_PARAM'), []);
  e.advance(1e-3, 60000);
  const at = ppm => 5 * 10e3 / (10e3 + 76.6e3 * Math.pow(ppm / 116.6, -1 / 2.769));
  assert.ok(Math.abs(volt(e, doc, 'a') / at(400) - 1) < 1e-4, `V(a) ${volt(e, doc, 'a')} want ${at(400)}`);
  assert.equal(e.setParam('U1', 'ppm', 2000), null);
  e.advance(1e-3, 60000);
  // the edit read 10 kOhm / 1000 ppm / 0.4 before (2.0 V instead of 1.33 V)
  assert.ok(Math.abs(volt(e, doc, 'a') / at(2000) - 1) < 1e-4, `live V(a) ${volt(e, doc, 'a')} want ${at(2000)}`);
  const err = e.setParam('U1', 'k', 1e6);
  assert.ok(err && err.code === 'E_PARAM', JSON.stringify(err));
});

test('xtal and resonator: cm must be below c0 + cl', () => {
  for (const [type, variant, nets, p] of [['xtal', null, ['a', 'b'], { cm: 1e6 }], ['xtal', null, ['a', 'b'], { c0: 0, cl: 0 }], ['resonator', '2pin', ['a', 'b'], { cm: 1e6 }], ['resonator', null, ['a', '0', 'b'], { cm: 3e-11 }]]) {
    const d = new JsEngine().load(circuit([['V1', 'vdc', null, ['a', '0'], { v: 1 }], ['U1', type, variant, nets, p], ['R1', 'res', null, ['b', '0'], { r: 1000 }]]));
    assert.ok(d.some(x => x.code === 'E_PARAM' && x.message.includes('must be below')), `${type} ${JSON.stringify(p)}: ${JSON.stringify(d)}`);
  }
  const d = new JsEngine().load(circuit([['V1', 'vdc', null, ['a', '0'], { v: 1 }], ['U1', 'xtal', '2pin', ['a', 'b'], { freq: 4e6, cl: 1.6e-11, c0: 3e-12, cm: 7e-15 }], ['R1', 'res', null, ['b', '0'], { r: 1000 }]]));
  assert.deepEqual(d.filter(x => x.code === 'E_PARAM'), []);
});

test('ldo: IN and OUT on the same edge (pass element between source and sink) steps normally', () => {
  const pulse = { v1: 0, v2: 3.3, delay: 1e-4, rise: 1e-6, fall: 1e-6, width: 1.75e-4, period: 3.5e-4 };
  for (const iq of [0, 1e-9, 5e-5]) {
    const doc = circuit([['P0', 'vpulse', null, ['p', '0'], pulse], ['R0', 'res', null, ['p', 'in'], { r: 1000 }], ['P2', 'vpulse', null, ['q', '0'], pulse], ['R2', 'res', null, ['q', 'out'], { r: 1000 }], ['U1', 'ldo', 'fixed3', ['in', '0', 'out'], { iq }]], 2e-5);
    const e = new JsEngine();
    assert.deepEqual(e.load(doc).filter(x => x.severity === 'error'), []);
    const n = run(e, 1.4e-3, 2e-5, 20000);
    // at 1.4 ms both pulses are low: 0 V
    assert.ok(Math.abs(volt(e, doc, 'out')) < 1e-3, `iq ${iq}: V(out) ${volt(e, doc, 'out')} after ${n} steps`);
  }
});

test('inamp: gbw at its 1 PHz limit steps normally and follows its gain', () => {
  const pulse = { v1: 0, v2: 1, delay: 1e-4, rise: 1e-6, fall: 1e-6, width: 2e-4, period: 5e-4 };
  const doc = circuit([['VS', 'vdc', null, ['vp', '0'], { v: 5 }], ['P0', 'vpulse', null, ['x', '0'], pulse], ['U1', 'inamp', 'diff', ['x', '0', '0', 'o', 'vp', '0'], { gbw: 1e15, gain: 2 }], ['RL', 'res', null, ['o', '0'], { r: 10000 }]], 2e-5);
  const e = new JsEngine();
  assert.deepEqual(e.load(doc).filter(x => x.severity === 'error'), []);
  const n = run(e, 2.5e-4, 2e-5, 20000);
  // out = ref + gain (in+ - in-) = 2 V through the 1 ohm output stage into 10 kOhm
  assert.ok(Math.abs(volt(e, doc, 'o') / (2 * 10e3 / (10e3 + 1)) - 1) < 1e-3, `V(o) ${volt(e, doc, 'o')} after ${n} steps`);
});
