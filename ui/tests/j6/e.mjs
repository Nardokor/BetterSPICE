// J6 group E: the node tests of this group's ports (see ../js-fallback-j6.test.mjs).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { JsEngine, wasm, noWasm, P, doc, example, jsRun, wasmRun, at, worstAt, assertClose, rising, falling, since, withSet, VT } from './harness.mjs';

/** A circuit from nets by name: each part [id, type, [net per pin], p, extra]; every pin gets a point of its own and a label
 *  with its net's name joins them ('0' is ground: a gnd part on each such point) */
function circ(name, dt, list, sim = {}) {
  const parts = [], labels = [];
  let x = 0;
  for (const [id, type, nets, p = {}, extra = {}] of list) {
    const pins = nets.map((_, k) => [x, 3 * k]);
    parts.push(P(id, type, pins, p, extra));
    nets.forEach((nn, k) => { if (nn === '0') parts.push(P(`G_${id}_${k}`, 'gnd', [pins[k]])); else labels.push([nn, pins[k]]); });
    x += 7;
  }
  return doc(name, dt, parts, [], labels, sim);
}

test('loadsw loadsw: ON at 0.5 ms ramps VOUT over t_rise to 5 V x 10 / 10.03, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('lsw', 1e-6, [
    ['V1', 'vdc', ['IN', '0'], { v: 5 }],
    ['V2', 'vpulse', ['ON', '0'], { v1: 0, v2: 3.3, delay: 0.5e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }],
    ['U1', 'loadsw', ['IN', 'OUT', 'ON', '0'], { ron: 0.03, t_rise: 1e-3 }, { variant: 'loadsw' }],
    ['RL', 'res', ['OUT', '0'], { r: 10 }], ['CL', 'cap', ['OUT', '0'], { c: 10e-6 }],
  ]);
  const j = jsRun(d, 3e-3, ['OUT'], [['U1', 0]]), w = wasmRun(d, 3e-3, ['OUT'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VIN)'], [1e-6, 1e-6]);
  // the on switch: gon (5 - v) less smax's offset 0.5 w0 (w0 = 1e-4 A) equals v / 10
  const gon = 1 / 0.03, vf = (gon * 5 - 0.5e-4) / (gon + 0.1);
  assert.ok(Math.abs(at(j.rows, 2.9e-3) - vf) < 1e-6, `VOUT ${at(j.rows, 2.9e-3)} V, closed form ${vf} V`);
  assert.ok(at(j.rows, 0.45e-3) < 1e-3, `off before ON: ${at(j.rows, 0.45e-3)} V`);
  // halfway through the ramp the output follows s V(IN) with s = 0.5 (smoothstep at its middle), less the load's lag
  const mid = at(j.rows, 0.5e-3 + 1e-6 * 0.5 + 0.5e-3);
  assert.ok(mid > 2.2 && mid < 2.6, `mid-ramp ${mid} V`);
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});

test('loadsw loadsw: internal current limit, enable hysteresis and an active-low enable, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('lsw-ilim-hyst', 1e-6, [
    ['V1', 'vdc', ['IN', '0'], { v: 5 }],
    ['V2', 'vpwl', ['ON', '0'], { points: [[0, 3.3], [0.5e-3, 3.3], [0.501e-3, 0.9], [1e-3, 0.9], [1.001e-3, 0.7], [1.5e-3, 0.7], [1.501e-3, 0.9], [2e-3, 0.9], [2.001e-3, 1.3], [2.5e-3, 1.3]] }],
    ['U1', 'loadsw', ['IN', 'OUT', 'ON', '0'], { ron: 0.03, t_rise: 5e-5, von: 0.8, von_hys: 0.4, en_low: 1, ilim: 1.5, qod: 0 }, { variant: 'loadsw' }],
    ['RL', 'res', ['OUT', '0'], { r: 1 }],
  ]);
  const j = jsRun(d, 4e-3, ['OUT'], [['U1', 0]]), w = wasmRun(d, 4e-3, ['OUT'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VIN)'], [1e-5, 1e-5]);
  assert.ok(at(j.rows, 0.45e-3) < 1e-3, `off at ON 3.3 V: ${at(j.rows, 0.45e-3)} V`);
  assert.ok(at(j.rows, 0.75e-3) < 1e-3, `ON 0.9 V does not turn it on from off: ${at(j.rows, 0.75e-3)} V`);
  // 5 V into 1 ohm would be 5 A; the internal limit 1.5 A gives 1.5 A * 1 ohm = 1.5 V
  assert.ok(Math.abs(at(j.rows, 1.4e-3) - 1.5) < 0.03, `limited: ${at(j.rows, 1.4e-3)} V`);
  assert.ok(at(j.rows, 1.9e-3) > 1.45, `ON 0.9 V keeps it on: ${at(j.rows, 1.9e-3)} V`);
  assert.ok(at(j.rows, 2.4e-3) < 0.05, `ON 1.3 V turns it off: ${at(j.rows, 2.4e-3)} V`);
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});

test('loadsw loadsw: gate-input switch, threshold referenced to VIN (von_ref), as the WASM engine', { skip: noWasm }, () => {
  const d = circ('lsw-gate', 1e-6, [
    ['V1', 'vdc', ['IN', '0'], { v: 5 }],
    ['V2', 'vpwl', ['GATE', '0'], { points: [[0, 0], [0.5e-3, 0], [0.501e-3, 6.5], [1e-3, 6.5], [1.001e-3, 8.5], [1.5e-3, 8.5], [1.501e-3, 5], [2e-3, 5], [2.001e-3, 15], [2.5e-3, 15]] }],
    ['U1', 'loadsw', ['IN', 'OUT', 'GATE', '0'], { ron: 0.002, t_rise: 5e-5, von: 2.1, von_ref: 1, qod: 0 }, { variant: 'loadsw' }],
    ['RL', 'res', ['OUT', '0'], { r: 50 }],
  ]);
  const j = jsRun(d, 2.4e-3, ['OUT'], [['U1', 0]]), w = wasmRun(d, 2.4e-3, ['OUT'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VIN)'], [1e-5, 1e-5]);
  assert.ok(at(j.rows, 0.4e-3) < 1e-3, `gate 0 V: ${at(j.rows, 0.4e-3)} V`);
  assert.ok(at(j.rows, 0.9e-3) < 1e-3, `gate 1.5 V above VIN is below von: ${at(j.rows, 0.9e-3)} V`);
  assert.ok(at(j.rows, 1.4e-3) > 4.9, `gate 3.5 V above VIN: ${at(j.rows, 1.4e-3)} V`);
  assert.ok(at(j.rows, 1.9e-3) < 1e-3, `gate at the rail: ${at(j.rows, 1.9e-3)} V`);
  assert.ok(at(j.rows, 2.4e-3) > 4.9, `gate 10 V above VIN: ${at(j.rows, 2.4e-3)} V`);
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});

test('loadsw efuse: 12 V into 1 ohm limited to k_ilim / R(ILIM) = 2 A, tripped after t_flt, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('efuse', 5e-6, [
    ['V1', 'vdc', ['IN', '0'], { v: 12 }], ['V2', 'vdc', ['EN', '0'], { v: 5 }],
    ['U1', 'loadsw', ['IN', 'OUT', 'EN', 'IL', '0'], { ron: 0.03, k_ilim: 1e5, t_flt: 1e-3, t_rise: 2e-4 }, { variant: 'efuse' }],
    ['RI', 'res', ['IL', '0'], { r: 50e3 }], ['RL', 'res', ['OUT', '0'], { r: 1 }],
  ]);
  const j = jsRun(d, 3e-3, ['OUT'], [['U1', 1]]), w = wasmRun(d, 3e-3, ['OUT'], [['U1', 1]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VOUT)'], [1e-5, 1e-5]);
  // R(ILIM) = 50 k: the pin sits at 1 V x 50k / 51k, the limit k_ilim (1 - V) / (1k V) = 1e5 / 50k = 2 A
  const lim = 1e5 * (1 - 50 / 51) / (1e3 * 50 / 51);
  assert.ok(Math.abs(at(j.rows, 0.6e-3) - lim) < 2e-3 * lim, `limited output ${at(j.rows, 0.6e-3)} V into 1 ohm, closed form ${lim} A`);
  assert.ok(at(j.rows, 2.9e-3) < 1e-3, `tripped: ${at(j.rows, 2.9e-3)} V`);
  assert.equal(j.frame.extra.U1.fault, 1);
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});

test('loadsw efuse: the soft start is a linear ramp, 5 V over 2.5 ms (2 V/ms), as the WASM engine (report aYrpzZMKL5)', { skip: noWasm }, () => {
  const d = circ('efuse-ramp', 2e-6, [
    ['V1', 'vdc', ['IN', '0'], { v: 5 }],
    ['V2', 'vpulse', ['EN', '0'], { v1: 0, v2: 3.3, delay: 1e-3, rise: 1e-7, width: 1, period: 10 }],
    ['U1', 'loadsw', ['IN', 'OUT', 'EN', 'IL', '0'], { ron: 0.0282, t_rise: 2.5e-3, qod: 0 }, { variant: 'efuse' }],
    ['RI', 'res', ['IL', '0'], { r: 1e4 }], ['CO', 'cap', ['OUT', '0'], { c: 1e-4 }], ['RL', 'res', ['OUT', '0'], { r: 50 }],
  ]);
  const j = jsRun(d, 5e-3, ['OUT'], [['U1', 1]]), w = wasmRun(d, 5e-3, ['OUT'], [['U1', 1]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VOUT)'], [1e-5, 1e-5]);
  // 2 V/ms from EN on (a smoothstep gave 0.035 V at 0.125 ms and 3 V/ms at its middle)
  for (const [dt, v] of [[0.125e-3, 0.25], [1.25e-3, 2.5], [2.375e-3, 4.75]]) {
    const got = at(j.rows, 1e-3 + dt);
    assert.ok(Math.abs(got - v) < 0.02, `VOUT ${dt} s after EN: ${got} V, linear ramp ${v} V`);
  }
});

test('loadsw ideal_diode: two supplies ORed, the higher one carries the load, no reverse current, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('oring', 1e-6, [
    ['V1', 'vsin', ['A', '0'], { amp: 1, offset: 12, freq: 1000 }], ['V2', 'vdc', ['B', '0'], { v: 12.2 }], ['VC', 'vdc', ['CE', '0'], { v: 5 }],
    ['U1', 'loadsw', ['A', 'OUT', 'CE', '0'], {}, { variant: 'ideal_diode' }],
    ['U2', 'loadsw', ['B', 'OUT', 'CE', '0'], {}, { variant: 'ideal_diode' }],
    ['RL', 'res', ['OUT', '0'], { r: 12 }],
  ]);
  const j = jsRun(d, 2e-3, ['OUT'], [['U1', 0], ['U2', 0]]), w = wasmRun(d, 2e-3, ['OUT'], [['U1', 0], ['U2', 0]]);
  // the operating point: both within the Newton tolerance of the steep forward sigmoid (WASM's own point is 98 uV from the
  // one its first step settles on, the JS point is that one); every step after it within 1 uV
  assert.ok(Math.abs(j.rows[0][1] - w.rows[0][1]) < 1e-3 * 12, `DC ${j.rows[0][1]} V against ${w.rows[0][1]} V`);
  assertClose(j.rows.slice(1), w.rows.slice(1), ['OUT', 'I(U1)', 'I(U2)'], [1e-6, 1e-6, 1e-6]);
  // at the crest of A (13 V) U1 carries the load, U2 is reverse biased (a 1 nS leak only)
  const i2 = at(j.rows, 0.25e-3, 3);
  assert.ok(Math.abs(i2) < 1e-6, `U2 at A's crest ${i2} A`);
});

test('charger tp4056: constant current k_prog / R(PROG) into a 3.7 V cell, a tenth below v_trickle, as the WASM engine', { skip: noWasm }, () => {
  for (const vb of [3.7, 2.5]) {
    const d = circ('chg', 2e-4, [
      ['V1', 'vdc', ['VCC', '0'], { v: 5 }], ['VB', 'vdc', ['CELL', '0'], { v: vb }], ['RB', 'res', ['CELL', 'BAT'], { r: 0.2 }],
      ['U1', 'charger', ['0', 'PROG', '0', 'VCC', 'BAT', 'SB', 'CH', 'VCC'], { vfloat: 4.2 }, { variant: 'tp4056' }],
      ['RP', 'res', ['PROG', '0'], { r: 2000 }], ['R1', 'res', ['VCC', 'SB'], { r: 1000 }], ['R2', 'res', ['VCC', 'CH'], { r: 1000 }],
    ]);
    const j = jsRun(d, 5e-3, ['BAT', 'CH', 'SB'], [['U1', 4]]), w = wasmRun(d, 5e-3, ['BAT', 'CH', 'SB'], [['U1', 4]]);
    assertClose(j.rows, w.rows, ['BAT', 'CH', 'SB', 'I(U1.BAT)'], [1e-6, 1e-6, 1e-6, 1e-7]);
    // PROG at 1 V: 0.5 mA, so 1200 x 0.5 mA = 0.6 A (0.06 A below v_trickle 2.9 V), out of BAT
    const ich = 1200 * 0.5e-3 * (vb > 2.9 ? 1 : 0.1), i = -at(j.rows, 4e-3, 4);
    assert.ok(Math.abs(i - ich) < 2e-3 * ich, `charge current ${i} A at a ${vb} V cell, closed form ${ich} A`);
    assert.ok(Math.abs(at(j.rows, 4e-3, 2) - 5 * 50 / 1050) < 1e-6 && at(j.rows, 4e-3, 3) > 4.99, `CHRG low, STDBY high: ${at(j.rows, 4e-3, 2)} / ${at(j.rows, 4e-3, 3)} V`);
    assert.deepEqual(j.frame.extra.U1.state, w.frame.extra.U1.state);
    assert.ok(Math.abs(j.frame.extra.U1.i_chg - w.frame.extra.U1.i_chg) < 1e-7);
  }
});

test('charger mcp73831: a full cell at vfloat terminates after the 1 ms deglitch (state 2, STAT released), as the WASM engine', { skip: noWasm }, () => {
  const d = circ('chg2', 1e-4, [
    ['V1', 'vdc', ['VDD', '0'], { v: 5 }], ['VB', 'vdc', ['CELL', '0'], { v: 4.2 }], ['RB', 'res', ['CELL', 'BAT'], { r: 0.2 }],
    ['U1', 'charger', ['ST', '0', 'BAT', 'VDD', 'PROG'], {}, { variant: 'mcp73831' }],
    ['RP', 'res', ['PROG', '0'], { r: 2000 }], ['R1', 'res', ['VDD', 'ST'], { r: 1000 }],
  ]);
  const j = jsRun(d, 4e-3, ['BAT', 'ST'], [['U1', 2]]), w = wasmRun(d, 4e-3, ['BAT', 'ST'], [['U1', 2]]);
  assertClose(j.rows, w.rows, ['BAT', 'ST', 'I(U1.VBAT)'], [1e-6, 1e-6, 1e-7]);
  const up = rising(j.rows, 2.5, 2), uw = rising(w.rows, 2.5, 2);
  assert.equal(up.length, 1); assert.equal(uw.length, 1);
  assert.ok(Math.abs(up[0] - uw[0]) < 1e-9 && up[0] > 1e-3 && up[0] < 1.1e-3, `STAT released at ${up[0]} s (WASM ${uw[0]} s), 1 ms after the start`);
  assert.equal(j.frame.extra.U1.state, 2); assert.equal(w.frame.extra.U1.state, 2);
});

test('batprot: VCC ramped through v_oc turns OC off t_oc after the crossing and back on 100 mV lower, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('bp', 1e-5, [
    ['V1', 'vpwl', ['VCC', '0'], { points: [[0, 3.7], [5e-3, 4.4], [10e-3, 4.4], [15e-3, 3.7]] }],
    ['U1', 'batprot', ['OD', '0', 'OC', '0', 'VCC', '0'], { t_oc: 1e-3 }],
    ['R1', 'res', ['OD', '0'], { r: 1e6 }], ['R2', 'res', ['OC', '0'], { r: 1e6 }],
  ]);
  const j = jsRun(d, 15e-3, ['OC', 'OD', 'VCC']), w = wasmRun(d, 15e-3, ['OC', 'OD', 'VCC']);
  assertClose(j.rows, w.rows, ['OC', 'OD', 'VCC'], 1e-6);
  // VCC crosses 4.25 V at (4.25 - 3.7) / 0.7 x 5 ms, OC falls 1 ms later; back on below 4.15 V on the way down
  const tx = (4.25 - 3.7) / 0.7 * 5e-3, tb = 10e-3 + (4.4 - 4.15) / 0.7 * 5e-3;
  const dn = falling(j.rows, 2, 1), up = rising(j.rows, 2, 1);
  assert.equal(dn.length, 1); assert.equal(up.length, 1);
  assert.ok(Math.abs(dn[0] - (tx + 1e-3)) < 2e-6, `OC off at ${dn[0]} s, closed form ${tx + 1e-3} s`);
  assert.ok(Math.abs(up[0] - tb) < 2e-6, `OC on at ${up[0]} s, closed form ${tb} s`);
  assert.ok(at(j.rows, 7e-3, 2) > 4.3, `OD stays high ${at(j.rows, 7e-3, 2)} V`);
});

test('boostic async: 3.3 V to 5 V at 1.2 MHz, the switch edges and the output within the WASM run, the duty readout', { skip: noWasm }, () => {
  const d = circ('boost', 1e-7, [
    ['V1', 'vdc', ['VIN', '0'], { v: 3.3 }], ['L1', 'ind', ['VIN', 'SW'], { l: 4.7e-6 }],
    ['U1', 'boostic', ['SW', '0', 'FB', 'VIN', 'VIN'], { ss_time: 1e-4 }, { variant: 'async' }],
    ['D1', 'diode', ['SW', 'OUT'], { is: 1e-8, n: 1.05 }], ['C1', 'cap', ['OUT', '0'], { c: 22e-6 }], ['RL', 'res', ['OUT', '0'], { r: 50 }],
    ['RA', 'res', ['OUT', 'FB'], { r: 7330 }], ['RB', 'res', ['FB', '0'], { r: 1000 }],
  ]);
  const stop = 6e-5;
  const j = jsRun(d, stop, ['OUT', 'SW', 'FB'], [['U1', 0]]), w = wasmRun(d, stop, ['OUT', 'SW', 'FB'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['OUT', 'SW', 'FB', 'I(U1.SW)'], [1e-6, 1e-4, 1e-7, 1e-6]);
  // the switch closes on every clock tick of 1 / 1.2 MHz once the soft start lets the command above 1 mA x ilim
  const fall = falling(j.rows, 1.65, 2), fw = falling(w.rows, 1.65, 2);
  assert.equal(fall.length, fw.length);
  assert.ok(fall.length > 30, `${fall.length} switch edges`);
  for (let k = 0; k < fall.length; k++) assert.ok(Math.abs(fall[k] - fw[k]) < 1e-12, `switch edge ${k}: ${fall[k]} s, WASM ${fw[k]} s`);
  for (let k = 1; k < fall.length; k++) assert.ok(Math.abs(fall[k] - fall[k - 1] - 1 / 1.2e6) < 2e-9, `edge spacing ${fall[k] - fall[k - 1]} s`);
  assert.ok(Math.abs(j.frame.extra.U1.duty - w.frame.extra.U1.duty) < 1e-9);
  // sync: the rectifier switch with its 10 ns of dead time and the body diodes in place of D1
  const ds = structuredClone(d);
  const u = ds.parts.find(p => p.id === 'U1'); u.variant = 'sync'; u.pins.push([u.pins[0][0], 15]); ds.labels.push({ name: 'OUT', at: [u.pins[0][0], 15] });
  ds.parts = ds.parts.filter(p => p.id !== 'D1');
  const js = jsRun(ds, stop, ['OUT', 'SW'], [['U1', 5]]), ws = wasmRun(ds, stop, ['OUT', 'SW'], [['U1', 5]]);
  assertClose(js.rows, ws.rows, ['OUT', 'SW', 'I(U1.VOUT)'], [1e-6, 1e-4, 1e-6]);
  assert.ok(falling(js.rows, 1.65, 2).length > 30);
});

test('psu_module dcdc: 5 V behind rout with its 65 kHz ripple, the input drawing P / eff, EN low turns it off, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('psu', 1e-6, [
    ['V1', 'vdc', ['VIN', '0'], { v: 5 }], ['VE', 'vpulse', ['EN', '0'], { v1: 5, v2: 0, delay: 1e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }],
    ['U1', 'psu_module', ['VIN', '0', 'OUT', 'EN'], { vout: 3.3, vin_min: 4.5, vin_max: 5.5 }, { variant: 'dcdc' }],
    ['RL', 'res', ['OUT', '0'], { r: 10 }],
  ]);
  const j = jsRun(d, 1.5e-3, ['OUT'], [['U1', 0]]), w = wasmRun(d, 1.5e-3, ['OUT'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['OUT', 'I(U1.VIN)'], [1e-6, 1e-6]);
  // averaged: 3.3 x 10 / 10.05 V, the ripple 0.05 V p-p about it, the input current P / (eff VIN)
  const mean = j.rows.filter(r => r[0] > 0.2e-3 && r[0] < 0.9e-3).reduce((s, r, _, a) => s + r[1] / a.length, 0);
  assert.ok(Math.abs(mean - 3.3 * 10 / 10.05) < 2e-3, `mean ${mean} V`);
  const vo = 3.3 * 10 / 10.05, iin = vo * vo / 10 / (0.75 * 5);
  assert.ok(Math.abs(at(j.rows, 0.5e-3, 2) - iin) < 0.03 * iin, `input current ${at(j.rows, 0.5e-3, 2)} A, about ${iin} A`);
  assert.ok(Math.abs(at(j.rows, 1.4e-3)) < 1e-3, `off after EN: ${at(j.rows, 1.4e-3)} V`);
});

test('offline buck: the switch passes clamp(0.2 e + C, 0, ilim / 2) within its headroom over rds_on, BP regulated from D, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('off', 1e-5, [
    ['V1', 'vdc', ['D', '0'], { v: 100 }],
    ['U1', 'offline', ['D', 'S', 'FB', 'BP'], {}, { variant: 'buck' }],
    ['VF', 'vdc', ['FB', 'S'], { v: 1.0 }], ['CB', 'cap', ['BP', 'S'], { c: 1e-6 }], ['RBP', 'res', ['BP', 'S'], { r: 100e3 }], ['RL', 'res', ['S', '0'], { r: 100 }],
  ]);
  const j = jsRun(d, 5e-3, ['S', 'BP'], [['U1', 0]]), w = wasmRun(d, 5e-3, ['S', 'BP'], [['U1', 0]]);
  assertClose(j.rows, w.rows, ['S', 'BP', 'I(U1.D)'], [1e-6, 1e-6, 1e-9]);
  // the error 0.65 V holds the integrator past the clamp: the switch passes ilim / 2 = 125 mA into 100 ohm, and BP sits
  // 5.85 V x 100k / 101k above S (1 kOhm from D into the 100 kOhm load)
  const vbp = at(j.rows, 4.9e-3, 2) - at(j.rows, 4.9e-3, 1), vs = (0.125 + vbp / 100e3) * 100;
  // the load carries the switch current and the supply pin's current back through RBP
  assert.ok(Math.abs(at(j.rows, 4.9e-3) - vs) < 1e-4, `V(S) ${at(j.rows, 4.9e-3)} V, closed form ${vs} V`);
  assert.ok(Math.abs(vbp - 5.85 * 100 / 101) < 1e-3, `BP ${vbp} V above S, closed form ${5.85 * 100 / 101} V`);
  assert.ok(Math.abs(j.frame.extra.U1.i_sw - 0.125) < 1e-4, `i_sw ${j.frame.extra.U1.i_sw} A`);
});

test('tcouple K / J / T / E / N: the ITS-90 EMF behind r, t_hot set while running in place, as the WASM engine', { skip: noWasm }, () => {
  // NIST ITS-90 tables: type K 8.138 mV at 200 degC and 1.000 mV at 25 degC (open circuit through 1 MOhm)
  const table = { K: [200, 25, 8.138e-3 - 1.000e-3], J: [200, 25, 10.779e-3 - 1.277e-3], T: [-100, 25, -3.379e-3 - 0.992e-3], E: [-50, 25, -2.787e-3 - 1.495e-3], N: [900, 25, 32.371e-3 - 0.650e-3] };
  for (const [v, [th, tc, emf]] of Object.entries(table)) {
    const d = circ('tc', 1e-5, [['TC1', 'tcouple', ['P', '0'], { t_hot: th, t_cold: tc, r: 10 }, { variant: v }], ['RL', 'res', ['P', '0'], { r: 1e6 }]]);
    const j = jsRun(d, 1e-4, ['P']), w = wasmRun(d, 1e-4, ['P']);
    assertClose(j.rows, w.rows, ['P'], 1e-15);
    const vp = at(j.rows, 5e-5);
    // the tables give 1 uV; N's 900 degC entry is checked to 10 uV
    assert.ok(Math.abs(vp - emf * 1e6 / (1e6 + 10)) < (v === 'N' ? 1e-5 : 2e-6), `${v}: ${vp} V, NIST table ${emf} V`);
    assert.equal(j.frame.extra.TC1.emf, w.frame.extra.TC1.emf);
  }
  const d = circ('tc', 1e-5, [['TC1', 'tcouple', ['P', '0'], { t_hot: 200, t_cold: 25 }, { variant: 'K' }], ['RL', 'res', ['P', '0'], { r: 1e3 }]]);
  const { j, w } = withSet(d, ['P'], 1e-3, ['TC1', 't_hot', 400], 3e-3);
  assert.ok(Math.abs(j[j.length - 1][1] - w[w.length - 1][1]) < 1e-15, `JS ${j[j.length - 1][1]} V, WASM ${w[w.length - 1][1]} V`);
  assert.ok(Math.abs(j[j.length - 1][1] - (16.397e-3 - 1.000e-3) * 1000 / 1010) < 2e-6, `${j[j.length - 1][1]} V after t_hot = 400 degC`);
});

test('encoder 3pin at 60 rpm, 20 ppr: A and B in quadrature, 50 ms per cycle, the edges and the angle as the WASM engine', { skip: noWasm }, () => {
  const d = circ('enc', 1e-5, [
    ['V1', 'vdc', ['V5', '0'], { v: 5 }], ['SW1', 'encoder', ['A', '0', 'B'], { ppr: 20, rpm: 60 }, { variant: '3pin' }],
    ['RA', 'res', ['V5', 'A'], { r: 10e3 }], ['RB', 'res', ['V5', 'B'], { r: 10e3 }],
  ]);
  const stop = 0.12;
  const j = jsRun(d, stop, ['A', 'B']), w = wasmRun(d, stop, ['A', 'B']);
  assertClose(j.rows, w.rows, ['A', 'B'], 1e-6);
  const fa = falling(j.rows, 2.5, 1), fb = falling(j.rows, 2.5, 2), fw = falling(w.rows, 2.5, 1);
  assert.equal(fa.length, fw.length);
  for (let k = 0; k < fa.length; k++) assert.ok(Math.abs(fa[k] - fw[k]) < 1e-12, `A edge ${fa[k]} s, WASM ${fw[k]} s`);
  // 20 cycles per second: A closes at the quarter phase of each 50 ms cycle, B a quarter cycle (12.5 ms) later
  for (let k = 1; k < fa.length; k++) assert.ok(Math.abs(fa[k] - fa[k - 1] - 0.05) < 2e-6, `A period ${fa[k] - fa[k - 1]} s`);
  assert.ok(Math.abs(fb[0] - fa[0] - 0.0125) < 2e-6, `B lags A by ${fb[0] - fa[0]} s`);
  // the shaft turns 360 deg/s from 0: the angle readout at each engine's last accepted time
  for (const f of [j.frame, w.frame]) assert.ok(Math.abs(f.extra.SW1.angle - 360 * f.t) < 1e-6, `angle ${f.extra.SW1.angle} at ${f.t} s`);
});

test('solenoid: 12 V applied pulls in (the current dip as L rises), drops out when released, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('sol', 1e-5, [
    ['V1', 'vpulse', ['P', '0'], { v1: 0, v2: 12, delay: 1e-3, rise: 1e-6, fall: 1e-6, width: 40e-3, period: 1 }],
    ['L1', 'solenoid', ['P', 'N'], {}], ['RS', 'res', ['N', '0'], { r: 0.1 }],
  ]);
  const j = jsRun(d, 80e-3, ['N']), w = wasmRun(d, 80e-3, ['N']);
  assertClose(j.rows, w.rows, ['N'], 1e-6);
  // steady state 12 V / 24.1 ohm through the 0.1 ohm sense resistor
  assert.ok(Math.abs(at(j.rows, 40e-3) - 12 / 24.1 * 0.1) < 1e-5, `held current ${at(j.rows, 40e-3) / 0.1} A`);
  // the pull-in: the current falls while the armature moves in (the motional EMF i dL/dt), then rises again to its end
  const r = j.rows.filter(x => x[0] > 1e-3 && x[0] < 40e-3);
  const k = r.findIndex((x, q) => q > 0 && x[1] < r[q - 1][1] - 1e-6);
  const lo = Math.min(...r.slice(k).map(x => x[1]));
  assert.ok(k > 0 && lo < r[k][1] - 1e-3, `the dip from ${r[k]?.[1] / 0.1} A at ${r[k]?.[0]} s down to ${lo / 0.1} A`);
  assert.equal(j.frame.extra.L1.state, w.frame.extra.L1.state);
  assert.equal(j.frame.extra.L1.state, 0);
});

test('supervisor reset / uvlo / window: RESET delay after VIN rises past vth + hys, low at once below vth, as the WASM engine', { skip: noWasm }, () => {
  for (const v of ['reset', 'uvlo', 'window']) {
    const d = circ('sup', 1e-6, [
      ['V1', 'vpwl', ['VIN', '0'], { points: [[0, 2], [2e-3, 3.4], [4e-3, 3.4], [6e-3, 2]] }],
      ['U1', 'supervisor', ['VIN', '0', 'OUT'], { vth: 2.93 }, { variant: v }], ['RL', 'res', ['OUT', '0'], { r: 100e3 }],
    ]);
    const j = jsRun(d, 6e-3, ['OUT']), w = wasmRun(d, 6e-3, ['OUT']);
    assertClose(j.rows, w.rows, [`${v} OUT`], 1e-6);
    const up = rising(j.rows, 1.5), dn = falling(j.rows, 1.5), uw = rising(w.rows, 1.5);
    assert.equal(up.length, uw.length);
    for (let k = 0; k < up.length; k++) assert.ok(Math.abs(up[k] - uw[k]) < 1e-11, `${v} rise ${up[k]} s, WASM ${uw[k]} s`);
    // VIN = 2 + 0.7 V/ms t: vth + hys = 2.9593 V at 1.3705 ms (reset: + 0.2 ms), down through vth 2.93 V at 4 + 0.67 / 0.7 ms
    const tu = (2.93 * 1.01 - 2) / 0.7e3, td = 4e-3 + (3.4 - 2.93) / 0.7e3;
    if (v === 'window') {
      // high while vth < VIN < vth_hi = 3.223 V: up at tu, down at vth_hi on the way up
      assert.ok(Math.abs(up[0] - tu) < 1e-6, `window rise ${up[0]} s, closed form ${tu} s`);
      assert.ok(Math.abs(dn[0] - (3.223 - 2) / 0.7e3) < 1e-6, `window fall ${dn[0]} s`);
    } else {
      const t1 = tu + (v === 'reset' ? 0.2e-3 : 0);
      assert.ok(Math.abs(up[0] - t1) < 1e-6, `${v} rise ${up[0]} s, closed form ${t1} s`);
      assert.ok(Math.abs(dn[0] - td) < 1e-6, `${v} fall ${dn[0]} s, closed form ${td} s`);
    }
  }
});

test('chgctl cccv: a PNP pass element (beta 100: the 1 mA sink carries up to 100 mA) held at ichg = V(CS, BAT) / rsense, precharge below vpre, as the WASM engine', { skip: noWasm }, () => {
  for (const vb of [3.7, 2.5]) {
    const d = circ('chgctl', 1e-5, [
      ['V1', 'vdc', ['VIN', '0'], { v: 5 }], ['VB', 'vdc', ['CELL', '0'], { v: vb }], ['RB', 'res', ['BAT', 'CELL'], { r: 0.05 }],
      ['Q1', 'pnp', ['CS', 'GATE', 'VIN'], { bf: 100 }], ['RS', 'res', ['CS', 'BAT'], { r: 0.1 }],
      ['U1', 'chgctl', ['VIN', 'BAT', '0', 'CS', 'GATE'], { ichg: 0.08 }, { variant: 'cccv' }],
    ]);
    const j = jsRun(d, 2e-3, ['BAT', 'CS', 'GATE']), w = wasmRun(d, 2e-3, ['BAT', 'CS', 'GATE']);
    assertClose(j.rows, w.rows, ['BAT', 'CS', 'GATE'], 1e-6);
    // the loop's own gain: the sink 20 mS (10 (iset rsense - V(CS, BAT)) - w / 2, past the 1 mV knee) carries the base current
    // I / 100 and the 100 kOhm pull-up's 7.5 uA, so I = (0.02 iset - 10 uA - 7.5 uA) / 0.03 (iset 80 mA, a tenth in precharge)
    const iset = vb > 3 ? 0.08 : 0.008, i = (at(j.rows, 1.9e-3, 2) - at(j.rows, 1.9e-3, 1)) / 0.1, want = (0.02 * iset - 1e-5 - 7.5e-6) / 0.03;
    assert.ok(Math.abs(i - want) < 0.02 * want, `charge current ${i} A at a ${vb} V cell, set to ${want} A`);
    assert.ok(Math.abs(j.frame.extra.U1.i_chg - w.frame.extra.U1.i_chg) < 1e-6 && j.frame.extra.U1.phase === w.frame.extra.U1.phase);
  }
});

test('bldc: three-phase drive spins the rotor, each winding current and the speed as the WASM engine, the RL rise at rest', { skip: noWasm }, () => {
  const ph = k => ({ amp: 6, freq: 50, phase: -120 * k, offset: 0 });
  const d = circ('bldc', 2e-6, [
    ['VU', 'vsin', ['U', '0'], ph(0)], ['VV', 'vsin', ['V', '0'], ph(1)], ['VW', 'vsin', ['W', '0'], ph(2)],
    // (kv 503.07: the motor of kv 1000 before 1.0.0 took kv per volt of phase back-EMF; per volt line to line, 1000 / 1.9878)
    ['M1', 'bldc', ['U', 'V', 'W'], { kv: 503.07, r_phase: 0.5, l_phase: 200e-6, poles: 4, j: 2e-6 }, { variant: 'sensorless' }],
  ]);
  const pins = [['M1', 0], ['M1', 1], ['M1', 2]];
  const j = jsRun(d, 20e-3, ['U'], pins), w = wasmRun(d, 20e-3, ['U'], pins);
  // the two engines' step times part by an ulp at the second step and their step sequences differ from there (10,012 and
  // 10,025 steps): the currents (12 A peak) within 0.1 mA (1e-5 of the scale, inside reltol), the speed within 1e-3
  assertClose(j.rows, w.rows, ['U', 'I(u)', 'I(v)', 'I(w)'], [1e-9, 1e-4, 1e-4, 1e-4]);
  assert.ok(j.frame.extra.M1.rpm > 1000 && Math.abs(j.frame.extra.M1.rpm / w.frame.extra.M1.rpm - 1) < 1e-3, `spinning at ${j.frame.extra.M1.rpm} rpm, WASM ${w.frame.extra.M1.rpm}`);
  // the sum of the star's currents is zero
  for (const r of j.rows.slice(1)) assert.ok(Math.abs(r[2] + r[3] + r[4]) < 1e-9);
  // a DC step from u to v: at rest the current starts at V / (2 L) per second
  const ds = circ('bldc2', 1e-7, [
    ['V1', 'vpulse', ['U', 'V'], { v1: 0, v2: 1, delay: 0, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }], ['RV', 'res', ['V', '0'], { r: 1e-3 }],
    ['M1', 'bldc', ['U', 'V', 'W'], { kv: 1000, r_phase: 0.5, l_phase: 200e-6, poles: 4, j: 2e-6 }, { variant: 'hall' }, ],
  ]);
  ds.parts.find(p => p.id === 'M1').pins.push(...[3, 4, 5, 6, 7].map(k => [ds.parts.find(p => p.id === 'M1').pins[0][0], 3 * k]));
  const x = ds.parts.find(p => p.id === 'M1').pins[0][0];
  ds.parts.push(P('VH', 'vdc', [[x, 18], [x, 21]], { v: 5 }), P('GH', 'gnd', [[x, 21]]));
  for (const k of [3, 4, 5]) ds.parts.push(P(`RH${k}`, 'res', [[x, 3 * k], [x, 18]], { r: 10e3 }));
  ds.labels.push({ name: 'HA', at: [x, 9] }, { name: 'HB', at: [x, 12] });
  const js = jsRun(ds, 20e-6, ['U', 'HA', 'HB'], [['M1', 0]]), ws = wasmRun(ds, 20e-6, ['U', 'HA', 'HB'], [['M1', 0]]);
  assertClose(js.rows, ws.rows, ['U', 'HA', 'HB', 'I(u)'], [1e-9, 1e-6, 1e-6, 1e-9]);
  // the two windings in series at rest: i = V / R (1 - exp(-t R / 2L)), R = 2 r_phase + 1 mOhm
  const i10 = at(js.rows, 10e-6, 4), R = 1.001, want = 1 / R * (1 - Math.exp(-10e-6 * R / 400e-6));
  assert.ok(Math.abs(i10 - want) < 1e-3 * want, `i(10 us) ${i10} A, closed form ${want} A`);
});

test('psu_module acdc and dcdc_iso: 230 V mains through the peak detector, an isolated output, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('acdc', 1e-5, [
    ['V1', 'vsin', ['L', 'N'], { amp: 325, freq: 50 }], ['RN', 'res', ['N', '0'], { r: 1 }],
    ['U1', 'psu_module', ['L', 'N', 'VP', 'VM'], { vout: 12, pout: 10 }, { variant: 'acdc' }],
    ['RL', 'res', ['VP', 'VM'], { r: 24 }], ['RG', 'res', ['VM', '0'], { r: 1e3 }],
    ['V2', 'vdc', ['IN', '0'], { v: 5 }],
    ['U2', 'psu_module', ['IN', '0', 'OP', 'OM'], { vout: 12, vin_min: 4.5, vin_max: 5.5 }, { variant: 'dcdc_iso' }],
    ['RL2', 'res', ['OP', 'OM'], { r: 100 }], ['RG2', 'res', ['OM', '0'], { r: 1e6 }],
  ]);
  const j = jsRun(d, 60e-3, ['VP', 'VM', 'OP', 'OM'], [['U1', 0], ['U2', 0]]), w = wasmRun(d, 60e-3, ['VP', 'VM', 'OP', 'OM'], [['U1', 0], ['U2', 0]]);
  assertClose(j.rows, w.rows, ['VP', 'VM', 'OP', 'OM', 'I(U1.L)', 'I(U2.VIN+)'], [1e-6, 1e-6, 1e-6, 1e-6, 1e-7, 1e-7]);
  // 12 V into 24 ohm (rout 50 mOhm): the mains side a conductance P / (eff Vrms^2), so its current peaks with the line
  const vo = at(j.rows, 50e-3, 1) - at(j.rows, 50e-3, 2);
  assert.ok(Math.abs(vo - 12 * 24 / 24.05) < 0.02, `acdc output ${vo} V`);
  // at the crest (45 ms) of the line
  const g = (12 * 24 / 24.05) ** 2 / 24 / (0.75 * (325 / Math.SQRT2) ** 2), ipk = at(j.rows, 45e-3, 5);
  assert.ok(Math.abs(ipk - g * 325) < 1e-3 * g * 325, `mains current at the crest ${ipk} A, P / (eff Vrms^2) x 325 V = ${g * 325} A`);
  assert.ok(Math.abs(at(j.rows, 50e-3, 3) - at(j.rows, 50e-3, 4) - 12 * 100 / 100.05) < 0.03, `iso output ${at(j.rows, 50e-3, 3) - at(j.rows, 50e-3, 4)} V`);
});

test('encoder 5pin: pos set while running turns the shaft one detent per 20 ms, the push switch with its bounce, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('enc5', 1e-5, [
    ['V1', 'vdc', ['V5', '0'], { v: 5 }], ['SW1', 'encoder', ['A', '0', 'B', 'S1', '0'], { ppr: 20, detents: 20, bounce: 1e-3 }, { variant: '5pin' }],
    ['RA', 'res', ['V5', 'A'], { r: 10e3 }], ['RB', 'res', ['V5', 'B'], { r: 10e3 }], ['RS', 'res', ['V5', 'S1'], { r: 10e3 }],
  ]);
  const pos = withSet(d, ['A', 'B'], 1e-3, ['SW1', 'pos', 3], 80e-3);
  const js = since(pos.j, pos.tsJ), ws = since(pos.w, pos.tsW);
  assertClose(js, ws, ['A', 'B'], 1e-6, 75e-3);
  // three detents = three electrical cycles in 60 ms: A closes three times, 20 ms apart, each closing chattering (four
  // makes in the 1 ms bounce)
  const fa = falling(js, 2.5, 1);
  assert.equal(fa.length, 12);
  for (const k of [4, 8]) assert.ok(Math.abs(fa[k] - fa[k - 4] - 20e-3) < 2e-6, `A closings ${fa[k - 4]} and ${fa[k]} s`);
  assert.ok(fa[3] - fa[0] < 1e-3, 'the chatter within the bounce time');
  const pu = withSet(d, ['S1'], 1e-3, ['SW1', 'push', 1], 6e-3);
  const jp = since(pu.j, pu.tsJ), wp = since(pu.w, pu.tsW);
  assertClose(jp, wp, ['S1'], 1e-6, 4e-3);
  assert.equal(falling(jp, 2.5, 1).length, 4);
});

/** the hsctl bench circuit: a 12 V supply, the shunt, the external N-FET, a 100 uF output and the fault timer */
const hotswap = (name, rl, ct, u) => circ(name, 2e-6, [
  ['V1', 'vdc', ['IN', '0'], { v: 12 }], ['RS', 'res', ['IN', 'SENSE'], { r: 0.02 }],
  ['M1', 'nmos', ['SENSE', 'GATE', 'OUT'], { vto: 1.8, kp: 30, lambda: 0.01, bodyDiode: 1 }],
  ['CG', 'cap', ['GATE', 'OUT'], { c: 2.2e-9 }], ['CO', 'cap', ['OUT', '0'], { c: 100e-6 }], ['RL', 'res', ['OUT', '0'], { r: rl }],
  ['RT', 'res', ['OUT', 'FB'], { r: 100e3 }], ['RB', 'res', ['FB', '0'], { r: 12e3 }], ['CT', 'cap', ['TIMER', '0'], { c: ct }], ['RP', 'res', ['PGD', 'IN'], { r: 100e3 }],
  ['VE', 'vpulse', ['EN', '0'], { v1: 0, v2: 3.3, delay: 0.1e-3, rise: 1e-6, fall: 1e-6, width: 1, period: 2 }],
  ['U1', 'hsctl', ['IN', '0', 'GATE', 'SENSE', 'OUT', 'EN', 'TIMER', 'PGD', 'FB', '0', '0'], { vcl: 0.05, k_cl: 0.054, vg_max: 16.8, it_chg: 6e-6, v_en: 1.6, v_pgd: 1.17, ...u }, { variant: 'hotswap' }],
]);

test('hsctl hotswap: the in-rush is held at the current limit, then the output is up and PGD is released, as the WASM engine', { skip: noWasm }, () => {
  const d = hotswap('hs-on', 10, 47e-9, {});
  const nets = ['OUT', 'GATE', 'TIMER', 'PGD'], j = jsRun(d, 3e-3, nets, [['RS', 0], ['U1', 2]]), w = wasmRun(d, 3e-3, nets, [['RS', 0], ['U1', 2]]);
  assertClose(j.rows, w.rows, [...nets, 'I(RS)', 'I(U1.GATE)'], [2e-3, 5e-3, 2e-3, 0.05, 5e-3, 1e-6]);
  // the limit: vcl plus the overdrive that sinks ig_on, (0.05 V + 20 uA / 0.054 A/V) / 20 mOhm
  const lim = (0.05 + 20e-6 / 0.054) / 0.02, i = at(j.rows, 0.4e-3, 5);
  assert.ok(Math.abs(i - lim) < 0.02 * lim, `in-rush ${i} A, limit ${lim} A`);
  // the gate stands vg_max above OUT, PGD follows FB
  assert.ok(Math.abs(at(j.rows, 2.9e-3, 2) - at(j.rows, 2.9e-3, 1) - 16.8) < 0.05, `gate drive ${at(j.rows, 2.9e-3, 2) - at(j.rows, 2.9e-3, 1)} V`);
  assert.ok(at(j.rows, 0.05e-3, 4) < 0.1 && at(j.rows, 2.9e-3, 4) > 11, 'PGD low while off, released when the output is up');
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});

test('hsctl hotswap: an overload trips the fault timer, latched or with a restart, as the WASM engine', { skip: noWasm }, () => {
  for (const retry of [0, 1]) {
    const d = hotswap('hs-trip', 1, 2e-9, { retry, it_dis: 10e-6 });
    const nets = ['OUT', 'GATE', 'TIMER'], j = jsRun(d, 3e-3, nets), w = wasmRun(d, 3e-3, nets);
    assertClose(j.rows, w.rows, nets, [5e-3, 0.05, 0.02]);
    assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
    // 2 V on 2 nF at 6 uA: 0.67 ms of current limit, then the gate falls; a restart lifts it again once TIMER is below 0.3 V
    const later = j.rows.filter(r => r[0] > 1.2e-3).map(r => r[2]);
    assert.ok(at(j.rows, 0.6e-3, 2) > 1.8, `gate up in the current limit: ${at(j.rows, 0.6e-3, 2)} V`);
    assert.equal(Math.max(...later) > 1.5, retry === 1, `retry ${retry}: the gate reaches ${Math.max(...later)} V after the trip`);
  }
});

test('hsctl ideal_diode: the forward drop is regulated, the reverse current blocked and OFF opens the FET, as the WASM engine', { skip: noWasm }, () => {
  const d = circ('hs-oring', 1e-6, [
    ['V1', 'vpwl', ['IN', '0'], { points: [[0, 0], [0.05e-3, 12], [0.6e-3, 12], [0.601e-3, 8], [1, 8]] }], ['VS', 'vdc', ['VS', '0'], { v: 12 }], ['VO', 'vdc', ['OFF', '0'], { v: 0 }],
    ['M1', 'nmos', ['OUT', 'GATE', 'IN'], { vto: 1.8, kp: 30, lambda: 0.01, bodyDiode: 1 }], ['CG', 'cap', ['GATE', 'IN'], { c: 1e-9 }],
    ['CO', 'cap', ['OUT', '0'], { c: 100e-6 }], ['RL', 'res', ['OUT', '0'], { r: 10 }],
    ['U1', 'hsctl', ['VS', '0', 'GATE', 'IN', 'OUT', 'OFF', '0', '0', '0', '0', '0'], {}, { variant: 'ideal_diode' }],
  ]);
  const nets = ['OUT', 'GATE', 'IN'], j = jsRun(d, 0.9e-3, nets, [['V1', 0]]), w = wasmRun(d, 0.9e-3, nets, [['V1', 0]]);
  assertClose(j.rows, w.rows, [...nets, 'I(V1)'], [2e-3, 0.02, 1e-6, 5e-3]);
  // the drop settles at v_fwd - ig_on / k_fb = 19.4 mV or the FET's own drop when that is larger
  const drop = at(j.rows, 0.55e-3, 3) - at(j.rows, 0.55e-3, 1);
  assert.ok(drop > 0.015 && drop < 0.03, `forward drop ${drop} V`);
  assert.ok(Math.abs(at(j.rows, 0.8e-3, 4)) < 1e-3 && at(j.rows, 0.8e-3, 1) > 9, `reverse current ${at(j.rows, 0.8e-3, 4)} A, output held ${at(j.rows, 0.8e-3, 1)} V`);
  assert.deepEqual(j.frame.extra.U1, w.frame.extra.U1);
});
