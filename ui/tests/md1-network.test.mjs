// MD1: the JS fallback runs a `multi` equivalent with internal nodes of its own (equiv.nodes: a vendor diode network,
// bspice models equiv network family) exactly as the same parts drawn flat, and its `diode` is diode.rs's ngspice level-1
// model (TNOM, area, multiplier, ISR, IKF: the cards of vendor diode arrays).
// Run: node --test ui/tests/md1-network.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const D = { is: 2.5e-9, n: 1.06, rs: 1.6, bv: 30, ibv: 1e-5, cjo: 1e-11, m: 0.33, tt: 5e-9, isr: 1e-12, nr: 2, ikf: 0.05, tnom: 25 };
const pkg = { type: 'multi', p: {}, nodes: 3, units: [
  { type: 'res', p: { r: 0.5 }, pins: [0, 3] }, { type: 'diode', p: D, pins: [3, 2] },
  { type: 'res', p: { r: 0.5 }, pins: [1, 4] }, { type: 'diode', p: D, pins: [4, 2] },
  { type: 'ind', p: { l: 1e-9 }, pins: [2, 5] }, { type: 'cap', p: { c: 2e-12 }, pins: [5, 0] }] };

/** parts: [id, type, params, [net names]]; every pin its own grid point and a label, net "0" a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 5e-9, ...sim } };
}
function bench(asPkg, src) {
  const parts = [['V1', src[0], src[1], ['IN', '0']], ['R1', 'res', { r: 100 }, ['IN', 'A1']], ['R2', 'res', { r: 1000 }, ['A2', '0']], ['RK', 'res', { r: 10 }, ['K', '0']]];
  if (asPkg) parts.push(['X1', 'subckt', { pinout: 'A1:l A2:l K:r', model: 'TEST', equiv: pkg }, ['A1', 'A2', 'K']]);
  else parts.push(['RS1', 'res', { r: 0.5 }, ['A1', 'X3']], ['D1', 'diode', D, ['X3', 'K']], ['RS2', 'res', { r: 0.5 }, ['A2', 'X4']], ['D2', 'diode', D, ['X4', 'K']],
    ['L1', 'ind', { l: 1e-9 }, ['K', 'X5']], ['C1', 'cap', { c: 2e-12 }, ['X5', 'A1']]);
  return doc(parts);
}
function make(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  return { e, v };
}

test('MD1: a network package with internal nodes is its parts drawn flat (operating points from -40 V to 5 V, a 1 MHz sine)', () => {
  for (let x = -40; x <= 5; x += 2.5) {
    const a = make(bench(true, ['vdc', { v: x }])), b = make(bench(false, ['vdc', { v: x }]));
    for (const n of ['A1', 'K', 'A2']) assert.ok(Math.abs(a.v(n) - b.v(n)) <= 1e-9 + 1e-9 * Math.abs(b.v(n)), `${n} at ${x} V: package ${a.v(n)} flat ${b.v(n)}`);
  }
  const a = make(bench(true, ['vsin', { amp: 10, freq: 1e6 }])), b = make(bench(false, ['vsin', { amp: 10, freq: 1e6 }]));
  for (const t of [0.4e-6, 1.1e-6, 2.3e-6]) {
    a.e.advance(t - a.e.frame().t, 1e6); b.e.advance(t - b.e.frame().t, 1e6);
    for (const n of ['A1', 'K']) assert.ok(Math.abs(a.v(n) - b.v(n)) <= 1e-6 + 1e-6 * Math.abs(b.v(n)), `${n} at ${t}: package ${a.v(n)} flat ${b.v(n)}`);
  }
});

test('MD1: the JS diode is diode.rs level 1 (TNOM, AREA, mult, ISR, IKF)', () => {
  // current at 0.6 V of a diode with series resistance 0: each term against the ngspice equations at 27 C
  const id = p => { const d = doc([['V1', 'vdc', { v: 0.6 }, ['A', '0']], ['D1', 'diode', p, ['A', '0']]]); const m = make(d); return m.e.frame().pinI[d.parts.findIndex(q => q.id === 'D1')][0]; };
  const vt = 1.38064852e-23 / 1.6021766208e-19 * 300.15;
  const base = 1e-14 * (Math.exp(0.6 / vt) - 1) + 1e-12 * 0.6;
  assert.ok(Math.abs(id({ is: 1e-14 }) / base - 1) < 1e-9, `plain ${id({ is: 1e-14 })} vs ${base}`);
  // area 3, mult 2: IS x 6
  const a6 = 6e-14 * (Math.exp(0.6 / vt) - 1) + 1e-12 * 0.6;
  assert.ok(Math.abs(id({ is: 1e-14, area: 3, mult: 2 }) / a6 - 1) < 1e-9, `area x mult ${id({ is: 1e-14, area: 3, mult: 2 })} vs ${a6}`);
  // TNOM 25: IS at 27 C = IS (T/Tnom)^(XTI/N) exp((T/Tnom - 1) EG / (N Vt))
  const T = 300.15, Tn = 298.15, ist = 1e-14 * Math.pow(T / Tn, 3) * Math.exp((T / Tn - 1) * 1.11 / vt);
  const it = ist * (Math.exp(0.6 / vt) - 1) + 1e-12 * 0.6;
  assert.ok(Math.abs(id({ is: 1e-14, tnom: 25 }) / it - 1) < 1e-9, `tnom ${id({ is: 1e-14, tnom: 25 })} vs ${it}`);
  // IKF halves the current where I = IKF (high injection): i / (1 + sqrt(i / ikf))
  const i0 = 1e-14 * (Math.exp(0.6 / vt) - 1), ik = i0 / (1 + Math.sqrt(i0 / i0)) + 1e-12 * 0.6;
  assert.ok(Math.abs(id({ is: 1e-14, ikf: i0 }) / ik - 1) < 1e-9, `ikf ${id({ is: 1e-14, ikf: i0 })} vs ${ik}`);
  // ISR adds the recombination current with its generation factor ((1 - v/vj)^2 + 0.005)^(m/2)
  const gen = Math.pow((1 - 0.6 / 1) ** 2 + 0.005, 0.25), ir = base + 1e-10 * (Math.exp(0.6 / (2 * vt)) - 1) * gen;
  assert.ok(Math.abs(id({ is: 1e-14, isr: 1e-10 }) / ir - 1) < 1e-9, `isr ${id({ is: 1e-14, isr: 1e-10 })} vs ${ir}`);
});

test('MD1: a package of a diode and a POLY source of its voltage (Nexperia BAT54CTB leakage G) is its parts drawn flat', () => {
  const poly = [1.3e-8, 1.9e-9, 5.2e-11];
  const tb = { type: 'multi', p: {}, units: [{ type: 'diode', p: D, pins: [0, 1] }, { type: 'vccs', p: { poly }, pins: [1, 0, 1, 0] }] };
  const b = (asPkg, x) => doc([['V1', 'vdc', { v: x }, ['IN', '0']], ['R1', 'res', { r: 1000 }, ['IN', 'A']],
    ...(asPkg ? [['X1', 'subckt', { pinout: 'A:l K:r', model: 'TEST', equiv: tb }, ['A', '0']]] : [['D1', 'diode', D, ['A', '0']], ['G1', 'vccs', { poly }, ['0', 'A', '0', 'A']]])]);
  for (let x = -40; x <= 5; x += 2.5) {
    const p = make(b(true, x)), f = make(b(false, x));
    assert.ok(Math.abs(p.v('A') - f.v('A')) <= 1e-9 + 1e-9 * Math.abs(f.v('A')), `A at ${x} V: package ${p.v('A')} flat ${f.v('A')}`);
  }
});

test('MD1: VP soft reverse recovery (ngspice 47) in the JS diode: the recovery of a Diotec bridge diode as ngspice gives it', () => {
  // .model DB D(Is=0.25u Bv=52.5 Ibv=5u N=1.3 Rs=0.025 Cjo=100p M=.33 Tt=1500n Vp=.5), 1 V -> -5 V at 2 us through 10 ohm;
  // ngspice 47 .tran 2n 10u (max step 2n): V(A) 0.417041 V at 0, -4.845772 V at 2.999 us, -4.959344 V at 3.999 us
  // (without VP the stored charge holds the diode on and the current is 0.5 A until it snaps off)
  const d = doc([['V1', 'vpulse', { v1: 1, v2: -5, delay: 2e-6, rise: 1e-8, fall: 1e-8, width: 20e-6, period: 40e-6 }, ['S', '0']], ['R1', 'res', { r: 10 }, ['S', 'A']],
    ['D1', 'diode', { is: 0.25e-6, bv: 52.5, ibv: 5e-6, n: 1.3, rs: 0.025, cjo: 100e-12, m: 0.33, tt: 1.5e-6, vp: 0.5 }, ['A', '0']]], { dt: 2e-9 });
  const m = make(d);
  assert.ok(Math.abs(m.v('A') - 0.41704126) < 1e-6, `op ${m.v('A')}`);
  for (const [t, ref] of [[2.999e-6, -4.845772176892415], [3.999e-6, -4.959344371658568]]) {
    m.e.advance(t - m.e.frame().t, 1e6);
    assert.ok(Math.abs(m.v('A') - ref) < 2e-4, `V(A) at ${t}: ${m.v('A')} (ngspice ${ref})`);
  }
});

test('MD1: a bridge of VP diodes finds its operating point, the same as without VP (VP does nothing at DC)', () => {
  // Diotec GBI25M diode card, 10 V and 180 V reverse on one AC pin through 10 ohm, the other pins on 1 GOhm: the stamped
  // reverse-recovery current (1 - VP) / (TT VP^2) x the QP residual kept Newton from converging (W_OP, every node at 0 V)
  const P = { bv: 1050, cjo: 1.7e-10, eg: 1.11, ibv: 5e-6, is: 2.5e-7, m: 0.33, n: 1.9856, rs: 0.002, tt: 1.5e-6, xti: 3 };
  for (const v of [-10, -180]) {
    const res = vp => { const p = vp === null ? P : { ...P, vp };
      const d = doc([['V1', 'vdc', { v }, ['IN', '0']], ['R1', 'res', { r: 10 }, ['IN', 'PA']], ['D1', 'diode', p, ['PA', '0']], ['D2', 'diode', p, ['P1', '0']], ['D3', 'diode', p, ['P3', 'PA']], ['D4', 'diode', p, ['P3', 'P1']], ['RL1', 'res', { r: 1e9 }, ['P1', '0']], ['RL3', 'res', { r: 1e9 }, ['P3', '0']]]);
      const e = new JsEngine(); const dg = e.load(d); assert.ok(!dg.some(x => x.code === 'W_OP'), `VP ${vp} at ${v} V: no operating point`);
      const f = e.frame(); return ['P1', 'P3'].map(n => f.nodeV[f.netOfPoint.get(d.labels.find(l => l.name === n).at.join(','))]); };
    const [a, b, c] = [res(null), res(0.5), res(0.1)];
    // the operating point is a settled pseudo-transient: within 1 uV on the nodes held only by 1 GOhm
    for (const k of [0, 1]) assert.ok(Math.abs(a[k] - b[k]) < 1e-6 && Math.abs(a[k] - c[k]) < 1e-6, `${v} V: ${a} / ${b} / ${c}`);
  }
});
