// The JS fallback engine (ui/src/engine/js) against closed forms and the Rust engine's rules, beta F13: event location
// (a state change at the crossing, not a step later), source breakpoints, the operating point's state rounds, the battery's
// discharge, the regulator's lag node, the voltage-controlled switch in Newton and the single gate unit.
// Run: node --test ui/tests/js-fallback-f13.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine, EVENT_TOL } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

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
  assert.deepEqual(diags.filter(x => x.severity === 'error'), []);
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  const i = id => e.frame().pinI[d.parts.findIndex(p => p.id === id)][0];
  return { e, v, i, diags };
}
/** run to `stop` recording `name` on every accepted step; returns [t, v][] */
function trace(m, name, stop) {
  const out = [[m.e.frame().t, m.v(name)]];
  m.e.onStep = () => out.push([m.e.frame().t, m.v(name)]);
  m.e.advance(stop, 60000);
  m.e.onStep = null;
  return out;
}
/** times where the trace crosses `lvl` (rising or falling), linear between steps */
function crossings(tr, lvl) {
  const c = [];
  for (let k = 1; k < tr.length; k++) {
    const [t0, a] = tr[k - 1], [t1, b] = tr[k];
    if ((a < lvl) !== (b < lvl)) c.push(t0 + (t1 - t0) * (lvl - a) / (b - a));
  }
  return c;
}

test('event location: a comparator switches at the crossing (EVENT_TOL), not at the end of a 100 us step', () => {
  // in+ ramps 0 -> 10 V over 10 ms, in- = 5 V: the crossing is at 5 ms exactly; the output edge is the tpd (100 ns) smoothstep
  // that starts there, so the output's mid level is at 5 ms + 50 ns (ics.rs Comparator, Edge)
  const d = doc([['VI', 'vpwl', { points: [[0, 0], [0.01, 10]] }, ['IN', '0']], ['VR', 'vdc', { v: 5 }, ['REF', '0']], ['VP', 'vdc', { v: 5 }, ['VP', '0']],
    ['U1', 'comparator', {}, ['IN', 'REF', 'OUT', 'VP', '0']], ['RL', 'res', { r: 1e6 }, ['OUT', '0']]], { dt: 1e-4 });
  const m = make(d);
  const c = crossings(trace(m, 'OUT', 8e-3), 2.5);
  assert.equal(c.length, 1, `one edge, got ${c}`);
  assert.ok(Math.abs(c[0] - (5e-3 + 50e-9)) < 2 * EVENT_TOL, `edge at ${c[0]}`);
});

test('555 astable: period ln 2 (RA + 2 RB) C and the start state of the Rust operating point rounds', () => {
  // RA = RB = 10 k, C = 10 nF: high ln2 (RA + RB) C = 138.6 us, low ln2 (RB + rdis) C = 69.38 us (rdis 10 ohm)
  const d = doc([['VCC', 'vdc', { v: 5 }, ['VCC', '0']], ['RA', 'res', { r: 1e4 }, ['VCC', 'DIS']], ['RB', 'res', { r: 1e4 }, ['DIS', 'CAP']], ['C1', 'cap', { c: 1e-8 }, ['CAP', '0']],
    ['CC', 'cap', { c: 1e-8 }, ['CTRL', '0']], ['U1', 'timer555', {}, ['0', 'CAP', 'OUT', 'VCC', 'CTRL', 'CAP', 'DIS', 'VCC']], ['RL', 'res', { r: 1e4 }, ['OUT', '0']]], { dt: 2e-6 });
  const m = make(d);
  // engine.rs op_from: the latch starts low, the solution with the discharge on gives a low trigger, the latch sets, the
  // solution with it set charges the capacitor to Vcc (open at DC), the threshold resets it: a cycle, the last state kept
  assert.ok(m.diags.some(x => x.code === 'W_DC_CYCLE'), 'W_DC_CYCLE at the operating point');
  const c = crossings(trace(m, 'OUT', 2.2e-3), 1.7);
  const up = c.filter((_, k) => k % 2 === 1);
  assert.ok(up.length >= 8, `edges ${c.length}`);
  const per = (up[up.length - 1] - up[1]) / (up.length - 2);
  const want = Math.LN2 * (1e4 + 1e4) * 1e-8 + Math.LN2 * (1e4 + 10) * 1e-8;
  assert.ok(Math.abs(per / want - 1) < 3e-3, `period ${per} vs ${want}`);
});

test('breakpoints: a pulse edge off the step grid is a step end (RC charge from 105 us, 50 us steps)', () => {
  const d = doc([['V1', 'vpulse', { v1: 0, v2: 5, delay: 105e-6, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']], ['C1', 'cap', { c: 1e-6 }, ['B', '0']]], { dt: 5e-5 });
  const m = make(d);
  m.e.advance(1e-3, 60000);
  const tt = m.e.frame().t, want = 5 * (1 - Math.exp(-(tt - 105e-6 - 0.5e-9) / 1e-3));
  assert.ok(Math.abs(m.v('B') - want) < 1e-3, `V(B) ${m.v('B')} vs ${want}`);
});

test('battery: the charge falls by the integral of the current over the capacity (board.rs Battery)', () => {
  const d = doc([['B1', 'battery', { soc: 0.5, capacity_ah: 1e-3, r: 0.1 }, ['P', '0'], 'liion'], ['RL', 'res', { r: 10 }, ['P', '0']]], { dt: 1e-3 });
  const m = make(d);
  let q = 0, last = -m.i('B1'), t0 = 0;
  m.e.onStep = () => { const t = m.e.frame().t, i = -m.i('B1'); q += 0.5 * (i + last) * (t - t0); last = i; t0 = t; };
  m.e.advance(1, 60000);
  m.e.onStep = null;
  const soc = m.e.frame().extra.B1.soc;
  assert.ok(q > 0.3, `discharged ${q} As`);
  assert.ok(Math.abs(soc - (0.5 - q / 3.6)) < 1e-9, `soc ${soc} vs ${0.5 - q / 3.6}`);
});

test('regulator: the output follows a target step with the lag node tau (ics.rs Reg, every kind)', () => {
  // the input steps 0 -> 6 V in 1 ns at 1 ms; the LDO target (3.3 V) drives the lag node through 1 S with tau = 20 us
  const d = doc([['V1', 'vpwl', { points: [[0, 0], [1e-3, 0], [1e-3 + 1e-9, 6]] }, ['IN', '0']], ['U1', 'reg', { vset: 3.3, rout: 1e-3, uvlo: 1 }, ['IN', 'OUT', '0']], ['RL', 'res', { r: 100 }, ['OUT', '0']]], { dt: 1e-6 });
  const m = make(d);
  m.e.advance(1e-3 + 1e-9 + 2e-5, 60000);
  // the closed form at the time the engine reached (its last step may end past the target, as live.rs advance does: with
  // the truncation control the step there is not on the 1 us grid)
  const tau = (m.e.frame().t - (1e-3 + 1e-9)) / 2e-5;
  const want = 3.3 * (1 - Math.exp(-tau)) * 100 / (100 + 1e-3);
  assert.ok(Math.abs(m.v('OUT') - want) < 0.01 * 3.3, `V(OUT) one tau after the step ${m.v('OUT')} vs ${want}`);
});

test('vswitch: the conductance of the control voltage in the same Newton solve (passive.rs VSwitch)', () => {
  // control ramps 0 -> 1 V over 1 ms; von 1, voff 0, ron 1, roff 1e6: at 0.5 ms the smoothstep is 1/2, g = sqrt(gon goff) = 1 mS
  const d = doc([['VC', 'vpwl', { points: [[0, 0], [1e-3, 1]] }, ['C', '0']], ['V1', 'vdc', { v: 5 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']],
    ['S1', 'vswitch', { von: 1, voff: 0, ron: 1, roff: 1e6 }, ['B', '0', 'C', '0']]], { dt: 1e-4 });
  const m = make(d);
  m.e.advance(5e-4, 60000);
  // at the time reached (about 0.5 ms; the last step may end a little past it)
  const u = m.e.frame().t / 1e-3, sm = u * u * (3 - 2 * u), rs = Math.exp(Math.log(1e6) * (1 - sm)), want = 5 * rs / (1000 + rs);
  assert.ok(u > 0.4 && u < 0.7, `t ${m.e.frame().t}`);
  assert.ok(Math.abs(m.v('B') - want) < 1e-8, `V(B) ${m.v('B')} vs ${want} (gmin 1 pS on B)`);
});

test('gate inverter: output edge tpd (9 ns) after the input crossing, 6 ns long (digital.rs Chip, HC)', () => {
  const d = doc([['V1', 'vpulse', { v1: 0, v2: 5, delay: 1e-6, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }, ['A', '0']], ['U1', 'gate', {}, ['A', 'Y'], 'inv']], { dt: 1e-6 });
  const m = make(d);
  const c = crossings(trace(m, 'Y', 3e-6), 2.5);
  // input mid at 1 us + 0.5 ns, output edge from 9 ns later over 6 ns; the mid of 5 V is where s gh = (1 - s) gl (50 / 40 ohm)
  assert.equal(c.length, 1);
  assert.ok(c[0] > 1e-6 + 0.5e-9 + 9e-9 - EVENT_TOL && c[0] < 1e-6 + 0.5e-9 + 15e-9 + EVENT_TOL, `edge at ${c[0]}`);
});
