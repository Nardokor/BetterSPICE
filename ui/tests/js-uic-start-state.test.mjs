// The JS fallback engine's stateful parts at a start from rest (N4): a transient with an ic on a capacitor or inductor, or
// `start: rest`, starts like ngspice `.tran uic` with every node at 0 V and no operating point (engine.rs uic_start,
// AcceptCtx uic). That all-zero point is not a settled DC point, so a part that would latch a current or a fault from it
// must start at rest instead. The battery was the first case (vp = i r1 from the 12 V surge at 0 V; crates/bs-engine,
// 6e00abdbf). Three more in the JS engine, each with its Rust twin:
// - battery protector: VCC = 0 there is every node at 0 V, not a flat cell; the DW01A's overdischarge delay t_od (40 ms)
//   had not run (ext_power2.rs::batprot_starts_without_an_overdischarge_fault_at_rest_with_uic);
// - battery charger controller: bat = 0 latched precharge, and the hysteresis (exit at vpre + 0.1) kept a 3.05 V cell in
//   precharge where a dc start is in CC (ctrl_pwm.rs Chg; phase readout only, the charge current is the same);
// - SCR: the secant from the all-zero point over the first (short) step read 12 V as a dv/dt above dvdt_crit and fired it
//   (prot.rs Thyristor); the GDT's 100 ns spark-over history keeps the point and needs no change.
// The other checks pin the rest of the JS audit: the battery's polarisation network (r1 || c1) starts uncharged and
// matches ngspice's 11.998800 V, and a solved operating point still latches the protector's fault at once.
// Run: node --test ui/tests/js-uic-start-state.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** parts: [id, type, params, [net names], variant?]; every pin has its own grid point and a label, net "0" gets a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets, variant], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p, ...(variant ? { variant } : {}) });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-6, ...sim } };
}
function make(d) {
  const e = new JsEngine();
  const diags = e.load(d);
  assert.deepEqual(diags.filter(x => x.severity === 'error'), [], 'JS load');
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  return { e, v, diags };
}
/** run to `stop` recording the named net voltages on every accepted step: [t, v...][] */
function run(m, names, stop) {
  const out = [[m.e.frame().t, ...names.map(m.v)]];
  m.e.onStep = () => out.push([m.e.frame().t, ...names.map(m.v)]);
  const r = m.e.advance(stop, 60000);
  m.e.onStep = null;
  assert.ok(!r.halted, JSON.stringify(r.diags));
  const last = out[out.length - 1][0];
  assert.ok(last >= stop * (1 - 1e-9), `the run reached ${last} s, asked for ${stop} s`);
  return out;
}
/** the recorded row nearest `t` */
function at(rows, t) { return rows.reduce((b, q) => (Math.abs(q[0] - t) < Math.abs(b[0] - t) ? q : b)); }
/** a third of the way from a healthy cell (3.7 V through 10 k) to a flat one: VCC = 3.7 (1 - e^-t/10 ms), v_od = 2.4 V */
function batprotBench(v = 3.7, ic = 0) {
  return doc([
    ['V1', 'vdc', { v }, ['SRC', '0']],
    ['R1', 'res', { r: 10000 }, ['SRC', 'VCC']],
    ['C1', 'cap', ic === null ? { c: 1e-6 } : { c: 1e-6, ic }, ['VCC', '0']],
    ['U1', 'batprot', {}, ['OD', '0', 'OC', '0', 'VCC', '0']],
    ['ROD', 'res', { r: 1e6 }, ['OD', '0']],
    ['ROC', 'res', { r: 1e6 }, ['OC', '0']],
  ], { dt: 2e-5 });
}

test('batprot: the all-zero uic start does not latch an overdischarge fault; OD stays high as VCC comes up', () => {
  // VCC = 3.7 (1 - e^-t/10 ms): 1.45 V at 5 ms, 2.03 V at 8 ms, 3.20 V at 20 ms; v_od is 2.4 V. The overdischarge delay
  // t_od is 40 ms, so the fault must not latch at t = 0 (or before the delay has run) while the supply comes up.
  // Before: the all-zero point read as a settled undervoltage and OD went low for the first ~11 ms (V(od) = 0 at 5 ms).
  const m = make(batprotBench());
  const rows = run(m, ['VCC', 'OD', 'OC'], 20e-3);
  for (const t of [5e-3, 8e-3]) {
    const [, vcc, od] = at(rows, t);
    assert.ok(vcc > 1.3 && vcc < 2.2, `V(vcc) at ${t} s: ${vcc}`);
    assert.ok(Math.abs(od - vcc) < 2e-2, `V(od) at ${t} s: ${od} with V(vcc) = ${vcc}: the all-zero uic point latched the overdischarge fault`);
  }
  // once the cell is up, OD is high at VCC; OC never dropped. (VCC is the RC ramp less the two 1 MOhm pull-downs' current
  // through the 10 k: about 3.13 V there rather than the unloaded 3.20 V.)
  const [, vcc20, od20, oc20] = at(rows, 20e-3);
  assert.ok(vcc20 > 3.0 && vcc20 < 3.3, `V(vcc) at 20 ms: ${vcc20}`);
  assert.ok(Math.abs(od20 - vcc20) < 2e-2, `V(od) at 20 ms: ${od20} with V(vcc) = ${vcc20}`);
  assert.ok(Math.abs(oc20 - vcc20) < 2e-2, `V(oc) at 20 ms: ${oc20} with V(vcc) = ${vcc20}`);
});

test('batprot: from rest the overdischarge delay t_od still runs before OD goes low', () => {
  // A flat cell: VCC ramps to 2.0 V, below v_od = 2.4 V. The condition starts at the all-zero point but the DW01A holds
  // OD high for t_od = 40 ms, then drives it low. Before: OD was low at once (the uic point latched the fault).
  const m = make(batprotBench(2.0));
  const rows = run(m, ['VCC', 'OD'], 45e-3);
  for (const t of [5e-3, 30e-3]) {
    const [, vcc, od] = at(rows, t);
    assert.ok(vcc > 0.75 && vcc < 1.95, `V(vcc) at ${t} s: ${vcc}`);
    assert.ok(Math.abs(od - vcc) < 2e-2, `V(od) at ${t} s: ${od} with V(vcc) = ${vcc}: OD went low before t_od = 40 ms`);
  }
  const [, , od45] = at(rows, 45e-3);
  assert.ok(od45 < 5e-2, `V(od) at 45 ms: ${od45}: the overdischarge fault did not latch after t_od = 40 ms`);
});

test('batprot: a solved operating point (no uic start) still latches the overdischarge fault at once', () => {
  // Same flat cell with no ic and no start: rest: the operating point is solved and VCC = 2.0 V is a settled undervoltage,
  // so OD is low from the start, as on the base engine. A healthy 3.7 V cell has OD high. This guards the uic rule from
  // weakening the settled DC point.
  const flat = make(batprotBench(2.0, null));
  assert.equal(flat.e.frame().extra.U1.od, 0, 'OD at the flat cell operating point');
  const rows = run(flat, ['VCC', 'OD'], 5e-3);
  const [, vcc, od] = at(rows, 5e-3);
  assert.ok(Math.abs(vcc - 2.0) < 5e-2, `V(vcc): ${vcc}`);
  assert.ok(od < 5e-2, `V(od) at 5 ms: ${od}`);
  const healthy = make(batprotBench(3.7, null));
  assert.equal(healthy.e.frame().extra.U1.od, 1, 'OD at the healthy cell operating point');
  // OD is driven from VCC through the 1 kOhm output against its 1 MOhm pull-down: high at VCC (3.7 V less the 10 k's drop)
  assert.ok(healthy.v('VCC') > 3.4 && healthy.v('VCC') < 3.7, `V(vcc): ${healthy.v('VCC')}`);
  assert.ok(Math.abs(healthy.v('OD') - healthy.v('VCC')) < 2e-2, `V(od): ${healthy.v('OD')} with V(vcc) = ${healthy.v('VCC')}`);
});

test('chgctl: the all-zero uic start does not latch the precharge state; the first solved point decides', () => {
  // A 3.05 V cell is above vpre = 3.0 V but under the hysteresis exit vpre + 0.1 = 3.1 V: a dc start is in CC (phase 1),
  // while the all-zero point (bat = 0) latched pre = true and read precharge (phase 0) for the whole run. The charge
  // current is the same either way (the smooth blend does not use the state); the readout and the hysteresis are not.
  // Before: V(bat) 3.05 V, phase 0 on the uic start (the dc start reads 1). A 2.9 V cell is precharge either way.
  const bench = (vb, ic) => {
    const parts = [
      ['V1', 'vdc', { v: 5 }, ['IN', '0']],
      ['U1', 'chgctl', { ichg: 1, rsense: 0.1 }, ['IN', 'BAT', '0', 'CS', 'GATE']],
      ['RS', 'res', { r: 0.1 }, ['CS', 'BAT']],
      ['RB', 'res', { r: 0.1 }, ['BAT', 'CELL']],
      ['VB', 'vdc', { v: vb }, ['CELL', '0']],
    ];
    if (ic !== null) parts.push(['C1', 'cap', { c: 1e-9, ic }, ['IN', '0']]);
    return doc(parts, { dt: 2e-6 });
  };
  for (const [vb, want] of [[2.9, 0], [3.05, 1], [3.7, 1]]) {
    const m = make(bench(vb, 0));
    const rows = run(m, ['BAT'], 2e-4);
    const [, bat] = at(rows, 2e-4);
    assert.ok(Math.abs(bat - vb) < 2e-2, `V(bat) at 0.2 ms: ${bat}, want ${vb}`);
    assert.equal(m.e.frame().extra.U1.phase, want, `VB ${vb} from rest: phase (0 precharge, 1 CC, 3 done)`);
  }
  // the same 3.05 V cell from the solved operating point (no ic): CC, phase 1, as before
  const dc = make(bench(3.05, null));
  assert.equal(dc.e.frame().extra.U1.phase, 1, 'VB 3.05 from the operating point: phase');
});

test('scr: the all-zero uic start is not a dv/dt that fires it; a gate pulse at 1 ms still fires it', () => {
  // 12 V DC through 100 ohm, gate at 0 V, 1 nF on the gate with ic = 0. The first step after the all-zero point is an
  // ideal-source step, not a slew the SCR was driven through: it must stay off at any max step. Before: max step 1e-5
  // put 12 V across the first 0.1 us step (120 V/us > dvdt_crit = 50 V/us) and it latched at t = 0 (state 1, V(a) 0.97 V),
  // while max step 1e-3 stayed off; the max step decided the result.
  for (const ms of [1e-5, 1e-3]) {
    const m = make(doc([
      ['VA', 'vdc', { v: 12 }, ['VA', '0']], ['RA', 'res', { r: 100 }, ['VA', 'A']],
      ['RG', 'res', { r: 1e5 }, ['G', '0']], ['C1', 'cap', { c: 1e-9, ic: 0 }, ['G', '0']], ['X1', 'scr', {}, ['A', '0', 'G']],
    ], { dt: ms }));
    const rows = run(m, ['A'], 2e-3);
    assert.equal(m.e.frame().extra.X1.state, 0, `max step ${ms}: the SCR latched at the uic start`);
    for (const t of [1e-3, 2e-3]) {
      const va = at(rows, t)[1];
      assert.ok(Math.abs(va - 12) < 1e-3, `max step ${ms}: V(A) at ${t} s = ${va}`);
    }
  }
  // a gate pulse after the start still fires it and it holds
  const gate = (stop) => {
    const m = make(doc([
      ['VA', 'vdc', { v: 12 }, ['VA', '0']], ['RA', 'res', { r: 100 }, ['VA', 'A']],
      ['VG', 'vpulse', { v1: 0, v2: 5, delay: 1e-3, rise: 1e-6, width: 2e-3, period: 10 }, ['GSRC', '0']],
      ['RGS', 'res', { r: 1000 }, ['GSRC', 'G']], ['RG', 'res', { r: 1e5 }, ['G', '0']],
      ['C1', 'cap', { c: 1e-9, ic: 0 }, ['G', '0']], ['X1', 'scr', {}, ['A', '0', 'G']],
    ], { dt: 1e-5 }));
    const rows = run(m, ['A'], stop);
    return { state: m.e.frame().extra.X1.state, va: at(rows, stop)[1] };
  };
  const before = gate(0.5e-3), after = gate(1.5e-3);
  assert.equal(before.state, 0, 'state before the gate pulse');
  assert.ok(before.va > 11.8, `V(A) before the gate pulse: ${before.va}`);
  assert.equal(after.state, 1, 'state after the gate pulse');
  assert.ok(after.va < 2, `V(A) after the gate pulse: ${after.va}`);
});

test('battery: the polarisation network starts uncharged at a uic start (ngspice 11.998800 V)', () => {
  // 12 V Li-ion behind 0.1 ohm with r1 || c1 (0.02 ohm, 2000 F) and a 10 uF capacitor with ic = 0: the 12 V / 0.12 ohm
  // surge at the all-zero point must not set vp = i r1 = -2 V (the battery read 10 V for 40 s). ngspice on the exported
  // netlist with .tran 1u 2m uic: V(p) 11.998800 V at 1 ms and 2 ms (N3, 6e00abdbf).
  const d = doc([
    ['B1', 'battery', { v: 12, r: 0.1 }, ['P', '0'], 'liion'],
    ['C1', 'cap', { c: 1e-5, ic: 0 }, ['P', '0']],
    ['R1', 'res', { r: 1000 }, ['P', '0']],
  ]);
  const m = make(d);
  const rows = run(m, ['P'], 2e-3);
  for (const t of [1e-3, 2e-3]) {
    const vp = at(rows, t)[1];
    assert.ok(Math.abs(vp - 11.998800) < 1e-5, `V(p) at ${t} s: ${vp}`);
  }
});
