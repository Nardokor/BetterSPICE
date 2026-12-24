// The loss model of MOSFET, IGBT and diode (`loss_model` = 1, crates/bs-engine/src/devices/loss.rs) in the JS live engine
// (ui/src/engine/js/loss.ts) and its figures for the Inspector (ui/src/engine/lossModel.ts). A buck's switching loss is the
// datasheet energy per cycle, scaled with the switched current and voltage, times the frequency: the same hand calculation
// as crates/bs-engine/tests/it/loss_model.rs, so both engines are held to the same numbers.
// Run: node --test ui/tests/loss-model.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const LM = await vite.ssrLoadModule('/src/engine/lossModel.ts');

const close = (what, got, want, rel) => assert.ok(Math.abs(got - want) <= rel * Math.abs(want), `${what}: got ${got}, expected ${want} (${(100 * (got / want - 1)).toFixed(3)} %)`);
const MOS = { loss_model: 1, lm_ron: 0.02, lm_eon: 4e-5, lm_eoff: 3e-5, lm_vf: 1.0, lm_err: 1e-5, lm_itest: 10, lm_vtest: 50, vto: 3 };
const DIO = { loss_model: 1, lm_vf: 0.8, lm_err: 2e-5, lm_itest: 10, lm_vtest: 50 };

/** 48 V buck, 100 kHz, 2.5 us on, 100 uH into a voltage source `vout`, the inductor starting at `io`. */
const buck = (io, vout, dt) => ({
  bsc: 1, name: 'buck', sim: { dt, start: 'rest' }, wires: [], labels: [], probes: [], parts: [
    { id: 'VIN', type: 'vdc', pins: [[0, 0], [0, 10]], p: { v: 48 } },
    { id: 'M1', type: 'nmos', variant: 'power', pins: [[0, 0], [4, 2], [8, 0]], p: { ...MOS } },
    { id: 'VG', type: 'vpulse', pins: [[4, 2], [8, 0]], p: { v1: 0, v2: 12, delay: 0, rise: 1e-8, fall: 1e-8, width: 2.48475e-6, period: 1e-5 } },
    { id: 'D1', type: 'diode', variant: 'fast', pins: [[0, 10], [8, 0]], p: { ...DIO } },
    { id: 'L1', type: 'ind', pins: [[8, 0], [14, 0]], p: { l: 1e-4, ic: io } },
    { id: 'VO', type: 'vdc', pins: [[14, 0], [14, 10]], p: { v: vout } },
    { id: 'G', type: 'gnd', pins: [[0, 10]] }, { id: 'G2', type: 'gnd', pins: [[14, 10]] }],
});
/** 400 V leg of two switches with 100 ns dead time, `io` out of the switch node. */
const leg = (type, io, extra = {}) => {
  const p = { loss_model: 1, lm_ron: 0.06, lm_vce: 1.5, lm_eon: 3e-4, lm_eoff: 4e-4, lm_vf: 1.6, lm_err: 1e-4, lm_itest: 20, lm_vtest: 400, fwd: 1, vto: 3, vth: 5, ...extra };
  const gate = (id, a, b, delay) => ({ id, type: 'vpulse', pins: [a, b], p: { v1: -5, v2: 15, delay, rise: 1e-9, fall: 1e-9, width: 4.9e-6, period: 1e-5 } });
  return { bsc: 1, name: 'leg', sim: { dt: 1e-7, start: 'rest' }, wires: [], labels: [], probes: [], parts: [
    { id: 'VIN', type: 'vdc', pins: [[0, 0], [0, 20]], p: { v: 400 } },
    { id: 'HI', type, pins: [[0, 0], [4, 2], [8, 10]], p }, { id: 'LO', type, pins: [[8, 10], [4, 12], [0, 20]], p: { ...p } },
    gate('VG1', [4, 2], [8, 10], 0), gate('VG2', [4, 12], [0, 20], 5e-6),
    { id: 'L1', type: 'ind', pins: [[8, 10], [14, 10]], p: { l: 0.1, ic: io } },
    { id: 'VO', type: 'vdc', pins: [[14, 10], [0, 20]], p: { v: 200 } }, { id: 'G', type: 'gnd', pins: [[0, 20]] }] };
};
function start(doc) {
  const e = new JsEngine();
  const bad = e.load(doc).filter(d => d.severity === 'error');
  assert.deepEqual(bad, []);
  return e;
}
function runTo(e, t) {
  while (e.frame().t < t * (1 - 1e-9)) {
    const r = e.advance(Math.min(1e-6, t - e.frame().t), 1000);
    const bad = r.diags.filter(d => d.severity === 'error');
    assert.deepEqual(bad, []);
  }
  return e.frame().extra;
}

test('a buck loses energy per cycle times frequency, at any step', () => {
  const vin = 48, f = 1e5, ton = 2.5e-6, l = 1e-4, ron = 0.02, vd = 0.8;
  const vout = ton * f * (vin - ron * 10) - (1 - ton * f) * vd, ripple = (vin - ron * 10 - vout) * ton / l, valley = 10 - ripple / 2, peak = 10 + ripple / 2;
  const up = ripple / ton, down = ripple / (1e-5 - ton);
  const eon = 4e-5 * ((vin + vd) / 50) * ((valley + up * 1.6e-7) / 10), eoff = 3e-5 * ((vin + vd) / 50) * (peak / 10);
  const err = 2e-5 * ((vin - ron * valley) / 50) * ((valley + down * 0.8e-7) / 10);
  const got = [];
  for (const dt of [1e-7, 5e-8]) {
    const e = start(buck(valley, vout, dt));
    const a = structuredClone(runTo(e, 1e-4)), b = runTo(e, 4e-4);
    const rate = (id, k) => (b[id][k] - a[id][k]) / 3e-4;
    close('switching loss of M1', rate('M1', 'e_sw'), f * (eon + eoff), 0.01);
    close('recovery loss of D1', rate('D1', 'e_sw'), f * err, 0.01);
    close('conduction loss of M1', rate('M1', 'e_cond'), ton * f * ron * (100 + ripple * ripple / 12), 0.01);
    close('conduction loss of D1', rate('D1', 'e_cond'), (1 - ton * f) * vd * 10, 0.01);
    close('p_sw', b.M1.p_sw, f * (eon + eoff), 0.01);
    close('e_on', b.M1.e_on, eon, 0.01);
    close('e_off', b.M1.e_off, eoff, 0.01);
    close('e_rr', b.D1.e_rr, err, 0.01);
    assert.equal(b.M1.e_rr, 0, 'the body diode never conducted');
    assert.ok(!('e_on' in b.D1), 'a diode has no turn-on energy');
    got.push([rate('M1', 'e_sw'), rate('M1', 'e_cond'), rate('D1', 'e_sw')]);
  }
  got[0].forEach((x, k) => close('half the step', got[1][k], x, 0.002));
});

test('a leg pays each transition once, whichever way the current flows', () => {
  for (const type of ['nmos', 'igbt']) for (const [io, hard, soft] of [[20, 'HI', 'LO'], [-20, 'LO', 'HI']]) {
    const x = runTo(start(leg(type, io)), 2e-4);
    close(`${type} e_on`, x[hard].e_on, 3e-4 * 401.6 / 400, 0.01);
    close(`${type} e_off`, x[hard].e_off, 4e-4 * 401.6 / 400, 0.01);
    close(`${type} e_rr`, x[soft].e_rr, 1e-4, 0.01);
    assert.deepEqual([x[soft].e_on, x[soft].e_off, x[hard].e_rr], [0, 0, 0], `${type} ${io}`);
    close('leg', x.HI.p_sw + x.LO.p_sw, 1e5 * (7e-4 * 401.6 / 400 + 1e-4), 0.01);
  }
});

test('the loss model switches on and off while the circuit runs', () => {
  const e = start(buck(9, 11, 1e-7));
  runTo(e, 3e-5);
  assert.equal(e.setParam('M1', 'loss_model', 0), null);
  assert.ok(!('p_loss' in (runTo(e, 6e-5).M1 ?? {})), 'the analog model has no loss readout');
  assert.equal(e.setParam('M1', 'loss_model', 1), null);
  assert.ok(runTo(e, 1e-4).M1.p_sw > 1);
});

test('the junction temperature is the whole loss times Rth', () => {
  const x = runTo(start(leg('nmos', 20, { rth_ja: 0.5, tamb: 40 })), 1e-4).HI;
  assert.ok(x.p_loss > 80);
  close('tj', x.tj, 40 + 0.5 * x.p_loss, 1e-6);
});

test('a slope above the whole drop is refused', () => {
  const d = new JsEngine().load(leg('igbt', 20, { lm_rd: 0.1 }));
  assert.ok(d.some(x => x.code === 'E_PARAM' && x.fix.includes('lm_rd of HI')), JSON.stringify(d));
});

// the same vectors are read by crates/bs-engine/tests/it/loss_model.rs for the Rust table
test('the figures of a class are the shared vectors', () => {
  const { cases } = JSON.parse(fs.readFileSync(path.join(here, '../../tests/fixtures/parity-loss.json'), 'utf8'));
  assert.ok(cases.length >= 14, `${cases.length} cases`);
  for (const { type, variant, figures } of cases) {
    const f = LM.lossFigures({ id: 'X', type, variant, pins: [], p: {} });
    for (const [k, want] of Object.entries(figures)) assert.ok(Math.abs(f[k] - want) <= 1e-12 + 1e-9 * Math.abs(want), `${type} ${variant} ${k}: ${f[k]} against ${want}`);
  }
});

test('an open switch leaks 1 nS once at the operating point, as in loss.rs', () => {
  const at = vg => {
    const e = start({ bsc: 1, name: 'leak', sim: { dt: 1e-7 }, wires: [], labels: [], probes: [], parts: [
      { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 9]], p: { v: 48 } }, { id: 'VG', type: 'vdc', pins: [[2, 0], [0, 9]], p: { v: vg } },
      { id: 'M1', type: 'nmos', pins: [[0, 0], [2, 0], [0, 9]], p: { ...MOS } }, { id: 'G', type: 'gnd', pins: [[0, 9]] }] });
    return e.frame().pinI[2][0];
  };
  close('off', at(0), 48e-9, 1e-6);
  assert.ok(at(10) > 1);
});
