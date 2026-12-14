// J6 group A: the node tests of this group's ports (see ../js-fallback-j6.test.mjs): uc384x, subckt (equiv, auto_equiv,
// open pins, nport, multi) and the JsEngine changes they needed (DC gmin stepping, a source's current at the solution, the
// floating-net warning).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { JsEngine, wasm, noWasm, load, P, doc, example, jsRun, wasmRun, at, worstAt, assertClose, rising, falling } from './harness.mjs';

test('harness: a divider in both engines', { skip: noWasm }, () => {
  const d = doc('div', 1e-6, [P('V1', 'vdc', [[0, 0], [0, 10]], { v: 5 }), P('R1', 'res', [[0, 0], [4, 0]], { r: 1000 }), P('R2', 'res', [[4, 0], [4, 10]], { r: 1000 }), P('G1', 'gnd', [[0, 10]])], [[0, 10, 4, 10]], [['A', [4, 0]]]);
  const j = jsRun(d, 1e-4, ['A'], [['R1', 0]]), w = wasmRun(d, 1e-4, ['A'], [['R1', 0]]);
  assertClose(j.rows, w.rows, ['A', 'I(R1)'], 1e-12);
  assert.ok(Math.abs(at(j.rows, 5e-5) - 2.5) < 1e-12);
});

// ------------------------------------------------------------------ uc384x (ctrl_uc.rs Uc384x)
/** uc384x pins COMP FB CS RTCT GND OUT VCC VREF */
const UC_PINS = [[0, 0], [0, 2], [0, 4], [0, 6], [0, 8], [6, 0], [6, 2], [6, 4]];
/** A UC3843 on its own: VCC from a ramp (or 12 V), VREF with 100 nF, RT 10 k from VREF to RTCT, CT 1.5 nF, FB 10 k to ground
 *  (COMP held high), CS through 10 k / 1 nF from OUT (the current comparator trips about 1 us into each on-time), OUT into
 *  1 k. `asSub`: the same part as a subckt whose equiv is uc384x, its pins in another order (pinout and equiv.pins). */
function ucDoc(asSub = false, vccRamp = true) {
  const parts = [
    vccRamp ? P('V1', 'vpwl', [[20, 2], [20, 40]], { points: [[0, 0], [2e-4, 12], [1, 12]] }) : P('V1', 'vdc', [[20, 2], [20, 40]], { v: 12 }),
    P('CR', 'cap', [[6, 4], [6, 40]], { c: 1e-7 }), P('RT', 'res', [[6, 4], [-10, 6]], { r: 1e4 }), P('CT', 'cap', [[-10, 6], [-10, 40]], { c: 1.5e-9 }),
    P('RFB', 'res', [[0, 2], [-4, 40]], { r: 1e4 }), P('RCS', 'res', [[6, 0], [-14, 4]], { r: 1e4 }), P('CCS', 'cap', [[-14, 4], [-14, 40]], { c: 1e-9 }),
    P('RL', 'res', [[6, 0], [30, 40]], { r: 1e3 }), P('G1', 'gnd', [[0, 40]]),
  ];
  if (!asSub) parts.push(P('U1', 'uc384x', UC_PINS, {}));
  else {
    // subckt pin order VCC OUT GND COMP FB CS RTCT VREF; equiv.pins[k] = the subckt pin of uc384x pin k
    const order = [6, 5, 4, 0, 1, 2, 3, 7];
    parts.push(P('U1', 'subckt', order.map(k => UC_PINS[k]), { model: 'uc3843', modelId: 'x', pinout: 'Vcc:t Out:r Com:b Err:l Vfb:l Ifb:l Osc:l Ref:r', equiv: { type: 'uc384x', pins: [3, 4, 5, 6, 2, 1, 0, 7], p: {}, approx: true, how: 'a UC384x controller' } }));
  }
  return doc('uc', 2e-8, parts, [[0, 8, 0, 40], [0, 40, 20, 40], [20, 2, 6, 2], [-10, 40, 0, 40], [-14, 40, -10, 40], [-4, 40, -10, 40], [6, 40, 20, 40], [20, 40, 30, 40], [-10, 6, 0, 6], [-14, 4, 0, 4]],
    [['COMP', [0, 0]], ['RTCT', [-10, 6]], ['CS', [-14, 4]], ['OUT', [6, 0]], ['VCC', [6, 2]], ['VREF', [6, 4]]]);
}
const UC_NAMES = ['COMP', 'RTCT', 'CS', 'OUT', 'VCC', 'VREF'];

test('uc384x: UVLO, the RT/CT oscillator, the latch reset by the current comparator and the output as WASM; the charge time RT CT ln((Vref - a) / (Vref - b))', { skip: noWasm }, () => {
  const d = ucDoc();
  const j = jsRun(d, 4e-4, UC_NAMES), w = wasmRun(d, 4e-4, UC_NAMES);
  // at the DC point (VCC 0 V, not running) COMP sits where its 25 k output resistance meets the soft low clamp 10 pos(0.7 -
  // V, 0.05): V / 25 k = 10 (0.7 - V)^2 / 0.1. WASM's DC point is 75 uV off it (within its Newton tolerance, 1e-3 of 0.7 V)
  // and relaxes onto it through the 5 pF in the first microseconds; every other node within 1 uV of WASM
  let vc = 0.7; for (let k = 0; k < 60; k++) vc = 0.7 - Math.sqrt(0.1 * vc / 25000 / 10);
  assert.ok(Math.abs(j.rows[0][1] - vc) < 1e-12, `COMP at the DC point ${j.rows[0][1]} V, closed form ${vc} V`);
  assertClose(j.rows, w.rows, UC_NAMES, [1e-4, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6]);
  assertClose(j.rows.filter(r => r[0] >= 1e-5), w.rows.filter(r => r[0] >= 1e-5), UC_NAMES, 1e-6);
  // UVLO: no output before VCC reaches uvlo_on 8.4 V (140 us on the ramp)
  const up = rising(j.rows, 5, 4), upW = rising(w.rows, 5, 4), dn = falling(j.rows, 5, 4), dnW = falling(w.rows, 5, 4);
  assert.ok(up.length > 20 && up[0] > 1.4e-4, `${up.length} OUT pulses, the first at ${up[0]} s, after VCC passes 8.4 V at 140 us`);
  assert.equal(up.length, upW.length, 'as many OUT pulses as WASM');
  for (let k = 0; k < up.length; k++) assert.ok(Math.abs(up[k] - upW[k]) < 1e-9, `OUT rise ${k} at ${up[k]} s, WASM ${upW[k]} s`);
  for (let k = 0; k < dn.length; k++) assert.ok(Math.abs(dn[k] - dnW[k]) < 1e-9, `OUT fall ${k} at ${dn[k]} s, WASM ${dnW[k]} s`);
  // the oscillator charges CT from VREF through RT: RTCT from 1.5 V to 2.5 V in RT CT ln((Vref - 1.5) / (Vref - 2.5))
  const vref = at(j.rows, 3.5e-4, 6), tc = 1e4 * 1.5e-9 * Math.log((vref - 1.5) / (vref - 2.5));
  const r15 = rising(j.rows, 1.5, 2).filter(t => t > 3e-4), r25 = rising(j.rows, 2.5, 2).filter(t => t > r15[0]);
  assert.ok(Math.abs((r25[0] - r15[0]) - tc) < 0.005 * tc, `RTCT 1.5 -> 2.5 V in ${r25[0] - r15[0]} s, closed form ${tc} s`);
  // COMP held high: the current threshold is cs_max 1 V; OUT falls tpd 150 ns (plus half its 20 ns edge) after CS passes 1.002 V
  const fx = j.frame.extra.U1;
  assert.equal(fx.run, 1); assert.equal(fx.cs_th, 1);
  for (const k of ['on', 'run', 'comp', 'cs_th', 'cycles']) assert.ok(Math.abs(fx[k] - w.frame.extra.U1[k]) <= 1e-6 * Math.max(1, Math.abs(fx[k])), `readout ${k} ${fx[k]}, WASM ${w.frame.extra.U1[k]}`);
  const lastUp = up[up.length - 2], csUp = rising(j.rows, 1.002, 3).filter(t => t > lastUp)[0], fall = dn.filter(t => t > lastUp)[0];
  assert.ok(fall - csUp > 1.5e-7 && fall - csUp < 1.8e-7, `OUT falls ${fall - csUp} s after CS reaches the threshold`);
});

test('uc384x: COMP pulled below its two diode drops holds OUT low with CS at 0 V (TI SLUS223 7.3.8, beta hunt HK2), as WASM', { skip: noWasm }, () => {
  // the same circuit with COMP held at 0.5 V by 100 ohm from a 0.5 V source, CS tied to ground through 1 ohm
  const d = ucDoc(false, false);
  d.parts = d.parts.filter(p => p.id !== 'RCS' && p.id !== 'CCS');
  d.parts.push(P('VCP', 'vdc', [[-20, 0], [-20, 40]], { v: 0.5 }), P('RCP', 'res', [[-20, 0], [0, 0]], { r: 100 }), P('RCZ', 'res', [[0, 4], [-24, 40]], { r: 1 }));
  d.wires.push([-20, 40, -14, 40], [-24, 40, -20, 40]);
  const j = jsRun(d, 2e-4, UC_NAMES), w = wasmRun(d, 2e-4, UC_NAMES);
  assertClose(j.rows, w.rows, UC_NAMES, [1e-4, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6]);
  assert.equal(rising(j.rows, 5, 4).length, 0, 'no OUT pulse with COMP at 0.5 V');
  assert.ok(rising(j.rows, 2.5, 2).length > 10, 'the oscillator runs');
});

// ------------------------------------------------------------------ subckt (subckt.rs Equiv, OpenPins, auto_equiv, diags)
test('subckt with a uc384x equiv: every step the same bits as the uc384x itself (its pins through the pin map), and as WASM with WASM\'s W_LIVE_GENERIC', { skip: noWasm }, () => {
  const a = jsRun(ucDoc(false, false), 1e-4, UC_NAMES), b = jsRun(ucDoc(true, false), 1e-4, UC_NAMES), w = wasmRun(ucDoc(true, false), 1e-4, UC_NAMES);
  assert.equal(b.rows.length, a.rows.length, 'as many steps as the bare uc384x');
  assert.deepEqual(b.rows, a.rows, 'every step the same bits as the bare uc384x');
  assertClose(b.rows, w.rows, UC_NAMES, 1e-6);
  const gj = b.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => [x.message, x.fix]), gw = w.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => [x.message, x.fix]);
  assert.equal(gj.length, 1);
  assert.deepEqual(gj, gw);
  // the pin currents land on the subckt pins: VCC is uc384x pin 6 and subckt pin 0
  const ja = jsRun(ucDoc(false, false), 2e-5, ['VCC'], [['U1', 6]]), jb = jsRun(ucDoc(true, false), 2e-5, ['VCC'], [['U1', 0]]);
  assert.deepEqual(jb.rows, ja.rows, 'I(VCC) of the box is I(VCC) of the part');
});

test('subckt auto_equiv, nominal_vout and tube_like answer what subckt.rs\'s own test asks', async () => {
  const S = await load('/src/engine/js/j6/subckt.ts');
  const ic = (pinout, model) => ({ id: 'U1', type: 'subckt', pins: pinout.split(' ').map((_, i) => [0, 2 * i]), p: { pinout, model } });
  const e = S.autoEquiv(ic('HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b', 'UCC27211'));
  assert.equal(e.variant, 'half_bridge'); assert.deepEqual(e.pins, [1, 4, 6, 7, 2, 3, 5, 0]);
  assert.equal(S.autoEquiv(ic('VCC:l IN:l COM:b HO:r VS:r VB:t', 'IR2117')).variant, 'high_boot');
  assert.equal(S.autoEquiv(ic('IN:l VDD:t GND:b OUT:r', 'UCC27517')).variant, 'low');
  assert.equal(S.autoEquiv(ic('IN+:l IN-:l OUT:r V+:t V-:b', 'LM358')), null);
  assert.equal(S.autoEquiv(ic('HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b', '')), null);
  const x = ic('HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b', 'UCC27211'); x.p.equiv = { type: 'gatedrv', variant: 'low', pins: [1, 6, 7, 2] };
  assert.equal(S.autoEquiv(x), null);
  assert.equal(S.autoEquiv(ic('A:t K:b G:l', '2N5060')).type, 'scr');
  assert.equal(S.autoEquiv(ic('A:t G:l K:b', '12AX7')), null);
  assert.equal(S.autoEquiv(ic('A:t G:l K:b', 'ECC83')), null);
  assert.equal(S.autoEquiv(ic('MT1:b MT2:t G:l', 'BT136')).type, 'triac');
  const o = S.autoEquiv(ic('A:l K:l C:r E:r', 'PC817'));
  assert.deepEqual([o.type, o.variant], ['opto', 'transistor']);
  assert.equal(S.autoEquiv(ic('A:l K:l NC:l C:r E:r B:r', '4N25')).variant, 'transistor_b');
  const r = S.autoEquiv(ic('IN:l OUT:r GND:b', 'LM7805'));
  assert.deepEqual([r.type, r.p.vset], ['reg', 5]);
  assert.equal(S.autoEquiv(ic('VIN:l VOUT:r GND:b', 'LM1117-3.3')).p.vset, 3.3);
  assert.equal(S.autoEquiv(ic('IN:l OUT:r ADJ:b', 'LM317')), null);
  assert.equal(S.autoEquiv(ic('IN:l OUT:r GND:b', 'LM1117ADJ')), null);
  assert.equal(S.autoEquiv(ic('IN:l OUT:r GND:b EN:l', 'TLV70033-3.3')), null);
  assert.deepEqual([S.nominalVout('UA78M12'), S.nominalVout('LP5907_3P8'), S.nominalVout('LP2985-33')], [12, 3.8, 3.3]);
  assert.deepEqual([S.nominalVout('UA78M33'), S.nominalVout('L78L33ACZ'), S.nominalVout('7833')], [3.3, 3.3, 3.3]);
  assert.equal(S.autoEquiv(ic('IN:l OUT:r GND:b', 'UA78M33')).p.vset, 3.3);
  // report 9HX8AGwmy8: TI current-sense amplifiers, gain from the part name
  const c = S.autoEquiv(ic('INP:l INN:l VCC:t GND:b REF:l OUT:r', 'INA181A1'));
  assert.deepEqual([c.type, c.variant, c.p.gain, c.pins], ['csa', 'bidir', 20, [0, 1, 5, 2, 3, 4]]);
  assert.equal(S.autoEquiv(ic('INP:l INN:l VCC:t GND:b OUT:r', 'INA180A3')).variant, 'uni');
  assert.equal(S.autoEquiv(ic('OUT:r INP:l INN:l REF1:l REF2:l VCC:t GND:b', 'INA240A4')).p.gain, 200);
  assert.equal(S.autoEquiv(ic('IN+:l IN-:l V+:t GND:b OUT:r REF:l', 'INA215')).p.gain, 75);
  assert.equal(S.autoEquiv(ic('INP:l INN:l VCC:t GND:b OUT:r', 'OPA350')), null);
  assert.equal(S.autoEquiv(ic('INP:l INN:l VCC:t GND:b OUT:r', 'INA180A9')), null);
  assert.deepEqual([S.csaGain('INA2128'), S.csaGain('INA181A2-Q1')], [null, 50]);
});

test('subckt auto_equiv in a circuit: a UCC27211 box runs as gatedrv half_bridge, HO, LO and HB as WASM, with WASM\'s notice', { skip: noWasm }, () => {
  // HB HI HO HS LI LO VDD VSS; HI and LI from pulses, VDD 12 V, HS 1 k to ground, CB 100 nF HB to HS
  const pins = [[0, 0], [0, 2], [0, 4], [0, 6], [0, 8], [0, 10], [0, 12], [0, 14]];
  const d = doc('gd', 1e-8, [
    P('U1', 'subckt', pins, { model: 'UCC27211', modelId: 'y', pinout: 'HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b' }),
    P('VH', 'vpulse', [[-10, 2], [-10, 40]], { v1: 0, v2: 5, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 4e-6, period: 1e-5 }),
    P('VL', 'vpulse', [[-14, 8], [-14, 40]], { v1: 0, v2: 5, delay: 6e-6, rise: 1e-8, fall: 1e-8, width: 3e-6, period: 1e-5 }),
    P('VD', 'vdc', [[-18, 12], [-18, 40]], { v: 12 }), P('CB', 'cap', [[0, 0], [0, 6]], { c: 1e-7 }), P('RS', 'res', [[0, 6], [10, 40]], { r: 1e3 }),
    P('RH', 'res', [[0, 4], [12, 40]], { r: 1e4 }), P('RLo', 'res', [[0, 10], [14, 40]], { r: 1e4 }), P('G1', 'gnd', [[0, 40]]),
  ], [[-10, 2, 0, 2], [-14, 8, 0, 8], [-18, 12, 0, 12], [0, 14, 0, 40], [-10, 40, 0, 40], [-14, 40, -10, 40], [-18, 40, -14, 40], [0, 40, 10, 40], [10, 40, 12, 40], [12, 40, 14, 40]],
    [['HO', [0, 4]], ['LO', [0, 10]], ['HB', [0, 0]]]);
  const j = jsRun(d, 3e-5, ['HO', 'LO', 'HB']), w = wasmRun(d, 3e-5, ['HO', 'LO', 'HB']);
  assertClose(j.rows, w.rows, ['HO', 'LO', 'HB'], 1e-6);
  const gj = j.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => x.message), gw = w.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => x.message);
  assert.deepEqual(gj, gw); assert.match(gj[0], /generic half-bridge gate driver/);
  assert.ok(at(j.rows, 3e-6, 2) < 0.1 && at(j.rows, 8e-6, 2) > 11, `LO low with LI low and high with LI high: ${at(j.rows, 3e-6, 2)} V, ${at(j.rows, 8e-6, 2)} V`);
});

test('subckt open pins and a generic nport: 1 mS from VCC to GND draws 1 mA at 1 V (subckt.rs test), the 1 GOhm leaks, the notices as WASM', { skip: noWasm }, () => {
  const mk = equiv => doc('np', 1e-6, [
    P('V1', 'vdc', [[0, 0], [0, 4]], { v: 1 }),
    P('U1', 'subckt', [[0, 0], [8, 0], [12, 0], [0, 4]], { model: 'X', modelId: 'x', pinout: 'VCC:t IN:l OUT:r GND:b', ...(equiv ? { equiv } : {}) }),
    P('R1', 'res', [[8, 0], [8, 4]], { r: 1e6 }), P('V2', 'vdc', [[12, 0], [12, 8]], { v: 2 }), P('G', 'gnd', [[0, 4]]),
  ], [[8, 4, 0, 4], [12, 8, 0, 8], [0, 8, 0, 4]], [['IN', [8, 0]]]);
  const pins = [['U1', 0], ['U1', 1], ['U1', 2], ['U1', 3]], cols = ['IN', 'I0', 'I1', 'I2', 'I3'], tol = [1e-12, 1e-15, 1e-18, 1e-18, 1e-15];
  const d = mk({ type: 'nport', p: { g0_3: 0.001, g1_n: 1e-9, g9_0: 1, g2_2: 1 }, approx: true, how: 'supply current 1 mA at 1 V' });
  const j = jsRun(d, 1e-5, ['IN'], pins), w = wasmRun(d, 1e-5, ['IN'], pins);
  assertClose(j.rows, w.rows, cols, tol);
  // VCC: 1 mS to GND and the 1 GOhm leak; OUT: 2 V over 1 GOhm; the GND pin returns them (g9_0 and g2_2 name no branch)
  const last = j.rows[j.rows.length - 1];
  assert.ok(Math.abs(last[2] - (1e-3 + 1e-9)) < 1e-15, `I(VCC) ${last[2]} A`);
  assert.ok(Math.abs(last[4] - 2e-9) < 1e-18, `I(OUT) ${last[4]} A`);
  assert.ok(Math.abs(last[2] + last[3] + last[4] + last[5]) < 1e-15, 'the pin currents of the box sum to 0');
  const msg = r => r.load.filter(x => x.code === 'W_LIVE_GENERIC' || x.code === 'E_MODEL' || x.code === 'W_NO_MODEL').map(x => [x.code, x.message, x.fix]);
  assert.deepEqual(msg(j), msg(w));
  assert.match(msg(j)[0][2], /does not compute/);
  // no equiv but a model: accurate-only (E_MODEL as a warning, the same text); no model either: W_NO_MODEL
  const a = mk(null), b = structuredClone(a); delete b.parts[1].p.model; delete b.parts[1].p.modelId;
  for (const x of [a, b]) {
    const jj = jsRun(x, 1e-5, ['IN'], pins, { allow: ['E_MODEL'] }), ww = wasmRun(x, 1e-5, ['IN'], pins);
    assert.equal(msg(jj).length, 1);
    assert.deepEqual(msg(jj), msg(ww));
    assertClose(jj.rows, ww.rows, cols, tol);
  }
});

test('subckt with a fitted capacitor equiv (an ESR on an inner node) charges as RC, and a multi of two dff divides the clock, as WASM', { skip: noWasm }, () => {
  const d = doc('cq', 1e-6, [
    P('V1', 'vpulse', [[0, 0], [0, 10]], { v1: 0, v2: 5, delay: 1e-5, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }), P('R1', 'res', [[0, 0], [6, 0]], { r: 1e3 }),
    P('C1', 'subckt', [[6, 0], [6, 10]], { model: 'GRM', modelId: 'c', pinout: 'PORT1:l PORT2:r', equiv: { type: 'cap', p: { c: 1e-7, esr: 0.03 }, approx: true, how: 'capacitor 100 nF, ESR 30 mOhm' } }), P('G', 'gnd', [[0, 10]]),
  ], [[0, 10, 6, 10]], [['C', [6, 0]]]);
  const j = jsRun(d, 6e-4, ['C']), w = wasmRun(d, 6e-4, ['C']);
  assertClose(j.rows, w.rows, ['C'], 1e-9);
  for (const t of [1e-4, 2e-4, 4e-4]) { const v = at(j.rows, 1e-5 + t), cf = 5 * (1 - Math.exp(-t / (1e3 * 1e-7))); assert.ok(Math.abs(v - cf) < 2e-3, `V(C) ${v} V ${t} s after the step, closed form ${cf} V`); }
  assert.deepEqual(j.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => x.message), w.load.filter(x => x.code === 'W_LIVE_GENERIC').map(x => x.message));
  // a dual flip-flop package as two dff units: D1 CLK Q1 QN1 D2 Q2 QN2 (CLK shared), each QN on its D
  const ff = doc('mf', 1e-8, [
    P('VC', 'vpulse', [[0, 0], [0, 20]], { v1: 0, v2: 5, delay: 1e-6, rise: 1e-8, fall: 1e-8, width: 1e-6, period: 2e-6 }),
    P('U1', 'subckt', [[4, 0], [4, 2], [4, 4], [4, 6], [4, 8], [4, 10], [4, 12]], { model: 'DUAL', modelId: 'd', pinout: 'D1:l CLK:l Q1:r QN1:r D2:l Q2:r QN2:r',
      equiv: { type: 'multi', units: [{ type: 'dff', p: {}, pins: [0, 1, 2, 3] }, { type: 'dff', p: {}, pins: [4, 1, 5, 6] }] } }),
    P('G', 'gnd', [[0, 20]]),
  ], [[0, 0, 4, 2], [4, 6, 4, 0], [4, 12, 4, 8]], [['CLK', [4, 2]], ['Q1', [4, 4]], ['Q2', [4, 10]]]);
  const jf = jsRun(ff, 1.2e-5, ['CLK', 'Q1', 'Q2']), wf = wasmRun(ff, 1.2e-5, ['CLK', 'Q1', 'Q2']);
  assertClose(jf.rows, wf.rows, ['CLK', 'Q1', 'Q2'], 1e-6);
  const c = rising(jf.rows, 2.5, 1).length, q1 = rising(jf.rows, 2.5, 2).length, q2 = rising(jf.rows, 2.5, 3).length;
  assert.ok(c >= 5 && Math.abs(q1 - c / 2) <= 1 && Math.abs(q2 - c / 2) <= 1, `${c} clock edges, Q1 ${q1} and Q2 ${q2} rising edges: each unit divides by 2`);
});

// ------------------------------------------------------------------ JsEngine: DC gmin stepping, a source's current at the solution, the floating-net warning
test('JsEngine: the boost-uc3843 example\'s operating point by gmin stepping is WASM\'s (its reference current limit made the ramp fail: W_OP)', { skip: noWasm }, () => {
  const d = example('vendor-chip-regulators/boost-uc3843-12v-24v-current-limit');
  const e = new JsEngine(), ld = e.load(structuredClone(d));
  assert.deepEqual(ld.filter(x => x.code === 'W_OP' || x.severity === 'error'), []);
  const w = new wasm.Engine(JSON.stringify(d)), nn = w.netNames(), fw = w.frame(), fj = e.frame();
  let n = 0;
  for (const l of d.labels) { const k = nn.indexOf(l.name); if (k < 0) continue; n++; const vj = fj.nodeV[fj.netOfPoint.get(l.at.join(','))]; assert.ok(Math.abs(vj - fw.nodeV[k]) < 1e-9, `${l.name}: JS ${vj} V, WASM ${fw.nodeV[k]} V`); }
  assert.ok(n >= 8, `${n} labels compared`);
  w.free();
});

test('JsEngine: gmin stepping also finds the DC point of the chgctl charger with a high-beta PNP pass element (W_OP before at beta 1000 and 5000), as WASM', { skip: noWasm }, () => {
  for (const bf of [1000, 5000]) {
    // VIN 5 V, a 3.7 V cell through 50 mOhm, the PNP pass element with 0.1 ohm sense (pins in a column per part)
    const list = [['V1', 'vdc', ['VIN', '0'], { v: 5 }], ['VB', 'vdc', ['CELL', '0'], { v: 3.7 }], ['RB', 'res', ['BAT', 'CELL'], { r: 0.05 }],
      ['Q1', 'pnp', ['CS', 'GATE', 'VIN'], { bf }], ['RS', 'res', ['CS', 'BAT'], { r: 0.1 }], ['U1', 'chgctl', ['VIN', 'BAT', '0', 'CS', 'GATE'], { ichg: 0.08 }, { variant: 'cccv' }]];
    const parts = [], labels = [];
    list.forEach(([id, type, nets, p, extra = {}], i) => { const pins = nets.map((_, k) => [7 * i, 3 * k]); parts.push(P(id, type, pins, p, extra)); nets.forEach((nn, k) => { if (nn === '0') parts.push(P(`G_${id}_${k}`, 'gnd', [pins[k]])); else labels.push([nn, pins[k]]); }); });
    const d = doc('chg', 1e-5, parts, [], labels);
    const e = new JsEngine(), ld = e.load(structuredClone(d));
    assert.deepEqual(ld.filter(x => x.code === 'W_OP' || x.severity === 'error').map(x => x.code), [], `beta ${bf}`);
    const w = new wasm.Engine(JSON.stringify(d)), nn = w.netNames(), fw = w.frame(), fj = e.frame();
    for (const n of ['BAT', 'CS', 'GATE']) { const vj = fj.nodeV[fj.netOfPoint.get(d.labels.find(l => l.name === n).at.join(','))], vw = fw.nodeV[nn.indexOf(n)]; assert.ok(Math.abs(vj - vw) < 1e-9, `beta ${bf} ${n}: JS ${vj} V, WASM ${vw} V`); }
    w.free();
  }
});

test('JsEngine: a voltage source reports its current at the solution, as WASM (the multiplier tremolo example\'s supplies)', { skip: noWasm }, () => {
  const d = example('audio/tremolo-lfo-multiplier');
  const ids = d.parts.filter(p => p.type === 'vdc').map(p => [p.id, 0]);
  const j = jsRun(d, 2e-3, [], ids), w = wasmRun(d, 2e-3, [], ids);
  for (let k = 1; k <= ids.length; k++) { const [worst, when] = worstAt(j.rows, w.rows, k, 2e-3); assert.ok(worst < 1e-9, `I(${ids[k - 1][0]}) within 1 nA of WASM, worst ${worst} A at ${when} s`); }
});

test('JsEngine: a net with no DC path that is a ground or is held by a passthrough pin is the warning W_FLOATING_NET (checks.rs), as WASM', { skip: noWasm }, () => {
  const d = example('vendor-chip-regulators/offline-flyback-uc3843-230vac-12v');
  const e = new JsEngine(), ld = e.load(structuredClone(d));
  assert.deepEqual(ld.filter(x => x.severity === 'error'), []);
  assert.equal(ld.filter(x => x.code === 'W_FLOATING_NET').length, 1);
  const w = new wasm.Engine(JSON.stringify(d));
  assert.equal(w.diags().filter(x => x.code === 'W_FLOATING_NET').length, 1);
  w.free();
});
