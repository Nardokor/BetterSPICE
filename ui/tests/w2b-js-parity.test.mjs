// The JS fallback engine honours the datasheet keys of the generic voltage reference, op-amp, comparator, 555, power block and
// logic gates that it can run (ui/src/engine/js/devices.ts), with the same numbers the Rust engine gives in
// crates/bs-engine/tests/w2b_params.rs (hand calculations). Run: node --test ui/tests/w2b-js-parity.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** parts: [id, type, variant | null, params, [net names]]; every pin gets its own grid point with a label, net "0" gets a ground */
function doc(parts) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] };
}
function settle(d, t = 0.05, n = 5000) {
  const e = new JsEngine();
  const diags = e.load(d).filter(x => x.severity === 'error');
  assert.deepEqual(diags, []);
  e.advance(t, n);
  const f = e.frame();
  const lab = Object.fromEntries(d.labels.map(l => [l.name, f.nodeV[f.netOfPoint.get(l.at.join(','))]]));
  return { f, v: lab };
}

test('reference: tempco, curve, shunt ref current', () => {
  const go = p => settle(doc([['U1', 'vref', null, { v: 2.5, rout: 0.1, ...p }, ['OUT', '0']], ['RL', 'res', null, { r: 1000 }, ['OUT', '0']]])).v.OUT;
  const k = 1000 / 1000.1;
  assert.ok(Math.abs(go({}) - 2.5 * k) < 1e-9);
  assert.ok(Math.abs(go({ tc: 20, tc2: -0.5, temp: 125 }) - 2.5 * (1 + 1e-6 * (20 * 100 - 0.5 * 1e4)) * k) < 1e-9);
  assert.ok(Math.abs(go({ temp: 125, vt_curve: [[-40, 2.4985], [25, 2.5], [85, 2.499], [125, 2.497]] }) - 2.497 * k) < 1e-9);
  const sh = p => settle(doc([['V1', 'vdc', null, { v: 12 }, ['IN', '0']], ['R1', 'res', null, { r: 1000 }, ['IN', 'K']], ['RA', 'res', null, { r: 10000 }, ['K', 'R']], ['RB', 'res', null, { r: 10000 }, ['R', '0']], ['U1', 'vref', 'shunt', { v: 2.5, ...p }, ['K', '0', 'R']]])).v.K;
  const base = sh({});
  assert.ok(Math.abs(base - 5) < 0.02, String(base));
  // 2 uA into the ref pin moves the cathode by 10 k x 2 uA
  assert.ok(Math.abs(sh({ iref: 2e-6 }) - base - 0.02) < 5e-4, String(sh({ iref: 2e-6 }) - base));
  // a 5 mA cathode limit: the cathode rises to about the supply minus 5 mA x 1 k
  const lim = sh({ ilim: 0.005 });
  assert.ok(lim > 6.55 && lim < 6.8, String(lim)); // the 20 k divider takes 0.33 mA too: K = 12 - 1 k (5 mA + K / 20 k)
});

test('op-amp: offset drift, cmrr, bias current, swing to each rail', () => {
  const fol = (p, vs = 2, rs = 1, rf = 1, vcc = 5) => settle(doc([
    ['U1', 'opamp', '5pin', { gain: 1e5, gbw: 1e6, slew: 1e6, rail: 0.1, rout: 50, ...p }, ['IP', 'IN', 'OUT', 'VCC', '0']],
    ['V1', 'vdc', null, { v: vcc }, ['VCC', '0']], ['V2', 'vdc', null, { v: vs }, ['S', '0']], ['RS', 'res', null, { r: rs }, ['S', 'IP']], ['RF', 'res', null, { r: rf }, ['OUT', 'IN']],
  ])).v.OUT;
  const base = fol({});
  assert.ok(Math.abs(base - 2) < 1e-3, String(base));
  assert.ok(Math.abs(fol({ vos: 1e-3, vos_tc: 5, temp: 45 }) - base - (1e-3 + 1e-4)) < 5e-6);
  assert.ok(Math.abs(fol({ cmrr_db: 80 }) - base - (2 - 2.5) * 1e-4) < 5e-6);
  // equal bias currents with equal resistors cancel; 20 nA of offset current gives -ios R
  assert.ok(Math.abs(fol({ ib: 100e-9 }, 2, 1e5, 1e5) - 2) < 3e-5);
  assert.ok(Math.abs(fol({ ib: 100e-9, ios: 20e-9 }, 2, 1e5, 1e5) - (2 - 2e-3)) < 3e-5);
  // the output stops rail_hi below the + rail
  assert.ok(Math.abs(fol({ rail_hi: 0.3 }, 5) - 4.7) < 0.02, String(fol({ rail_hi: 0.3 }, 5)));
});

test('555 levels, power block line regulation and tempco, logic levels and hysteresis', () => {
  const q = p => settle(doc([['VCC', 'vdc', null, { v: 9 }, ['VCC', '0']], ['RL', 'res', null, { r: 1e6 }, ['OUT', '0']], ['RT', 'res', null, { r: 1e3 }, ['THR', '0']], ['CC', 'cap', null, { c: 1e-8 }, ['CTRL', '0']],
    ['U1', 'timer555', null, p, ['0', '0', 'OUT', 'VCC', 'CTRL', 'THR', 'DIS', 'VCC']]]), 1e-3, 200).v.OUT;
  assert.ok(Math.abs(q({}) - 7.3) < 0.01, String(q({})));
  assert.ok(Math.abs(q({ voh_drop: 1.0 }) - 8.0) < 0.01);
  const reg = (p, vin) => settle(doc([['V2', 'vdc', null, { v: vin }, ['IN', '0']], ['U1', 'reg', null, { kind: 'ldo', vset: 3.3, vdo: 0.3, rout: 5, ...p }, ['IN', 'OUT', '0']], ['RL', 'res', null, { r: 1e4 }, ['OUT', '0']]])).v.OUT;
  assert.ok(Math.abs(reg({ lnr: 2, vin_nom: 5 }, 9) - reg({}, 9) - 0.008) < 1e-4, [reg({}, 9), reg({ lnr: 2, vin_nom: 5 }, 9)].join(' '));
  assert.ok(Math.abs(reg({ tc: 50, temp: 85 }, 9) - reg({}, 9) - 3.3 * 50e-6 * 60) < 2e-4);
  const gate = (p, vin) => settle(doc([['V1', 'vdc', null, { v: vin }, ['IN', '0']], ['U1', 'not', null, { vdd: 5, ...p }, ['IN', 'OUT']], ['RL', 'res', null, { r: 1e6 }, ['OUT', '0']]]), 1e-4, 50).v.OUT;
  const k = 1e6 / (1e6 + 50);
  assert.ok(Math.abs(gate({ voh: 4.2, vol: 0.3 }, 0) - 4.2 * k) < 1e-6);
  assert.ok(Math.abs(gate({ voh: 4.2, vol: 0.3 }, 5) - 0.3 * k) < 1e-6);
  assert.ok(gate({}, 2) > 4.9);
  assert.ok(gate({ vil: 1, vih: 1.5 }, 2) < 0.1);
});

test('shunt reference minimum cathode current (ikmin) moves the regulation knee', () => {
  const go = p => settle(doc([['V1', 'vdc', null, { v: 3 }, ['IN', '0']], ['R1', 'res', null, { r: 10000 }, ['IN', 'K']], ['RW', 'res', null, { r: 0.001 }, ['K', 'R']], ['U1', 'vref', 'shunt', { v: 2.5, zka: 2, ...p }, ['K', '0', 'R']]])).v.K;
  // the closed form of the knee: 3 - K = 10 k pos(0.5 (K - 2.5), w) with pos(x, w) = x^2 / 2w below w
  const solve = w => { const pos = x => x <= 0 ? 0 : x < w ? x * x / (2 * w) : x - 0.5 * w; let a = 2.5, b = 3; for (let i = 0; i < 200; i++) { const m = (a + b) / 2; if ((3 - m) / 1e4 > pos(0.5 * (m - 2.5)) + 1e-9 * m) a = m; else b = m; } return (a + b) / 2; };
  assert.ok(Math.abs(go({}) - solve(1e-5)) < 5e-5, `${go({})} ${solve(1e-5)}`);
  assert.ok(Math.abs(go({ ikmin: 1e-3 }) - solve(1e-3)) < 5e-5, `${go({ ikmin: 1e-3 })} ${solve(1e-3)}`);
});

test('op-amp: second pole and zero, comparator output levels', () => {
  // a 10 mV step into a follower: pole node x1' = w1 (a0 vd - x1), second pole x2' = w2 (x1 - x2), output
  // z x1 + (1 - z) x2 with z = fp2 / fz2, integrated here on a fine grid
  const a0 = 1e5, gbw = 1e6, fp2 = 1.5e6, fz2 = -1.8e6, z = fp2 / fz2, w1 = 2 * Math.PI * gbw / a0, w2 = 2 * Math.PI * fp2;
  const linear = t => {
    let x1 = 0, x2 = 0; const n = 200000, h = t / n;
    const f = (a, b) => { const o = z * a + (1 - z) * b; return [w1 * (a0 * (0.01 - o) - a), w2 * (a - b)]; };
    for (let k = 0; k < n; k++) { const [p, q] = f(x1, x2), [r, s] = f(x1 + h / 2 * p, x2 + h / 2 * q); x1 += h * r; x2 += h * s; }
    return z * x1 + (1 - z) * x2;
  };
  const follow = t => { const r = settle(doc([
    ['U1', 'opamp', '5pin', { gain: a0, gbw, slew: 1e8, rout: 0.001, fp2, fz2 }, ['IP', 'OUT', 'OUT', 'VCC', 'VEE']],
    ['V1', 'vdc', null, { v: 5 }, ['VCC', '0']], ['V2', 'vdc', null, { v: -5 }, ['VEE', '0']],
    ['V3', 'vpulse', null, { v1: 0, v2: 0.01, delay: 1e-6, rise: 1e-10, fall: 1e-10, width: 1, period: 2 }, ['IP', '0']],
    // a 100 MHz source on its own load keeps the engine's steps small
    ['V4', 'vsin', null, { amp: 1, freq: 1e8 }, ['F', '0']], ['R1', 'res', null, { r: 1000 }, ['F', '0']],
  ]), 1e-6 + t, 40000); return [r.v.OUT, linear(r.f.t - 1e-6)]; }; // the frame's own time: the engine picks its steps
  for (const t of [1e-7, 2e-7, 3e-7, 6e-7, 2e-6]) { const [got, want] = follow(t); assert.ok(Math.abs(got - want) < 1e-4, `${t} s: ${got} V, ${want} V`); }
  const cmp = (p, vin, vcc = 5) => settle(doc([
    ['U1', 'comparator', null, p, ['IP', 'IN', 'OUT', 'VCC', '0']], ['V1', 'vdc', null, { v: vin }, ['IP', '0']], ['V2', 'vdc', null, { v: 1 }, ['IN', '0']],
    ['V3', 'vdc', null, { v: vcc }, ['VCC', '0']], ['RL', 'res', null, { r: 1e6 }, ['OUT', '0']]]), 1e-5, 100).v.OUT;
  const p = { voh_drop: 1.6, vol: 0.35 };
  assert.ok(Math.abs(cmp(p, 2) - 3.4) < 1e-3, String(cmp(p, 2)));
  assert.ok(Math.abs(cmp(p, 0) - 0.35) < 1e-4, String(cmp(p, 0)));
  assert.ok(Math.abs(cmp(p, 0, 0)) < 1e-6, String(cmp(p, 0, 0)));
});

test('a slow op-amp with a fast slew does not stop on the rail', () => {
  // the input op-amps of an instrumentation amplifier; crates/bs-engine/tests/it/w2b_params.rs has the same circuit
  const q = { gain: 1e6, gbw: 17e3, iq: 0, rout: 1, slew: 1e8 };
  for (const vin of [-0.2, 0.1, 0.2]) for (const vs of [5, 15]) {
    const { v } = settle(doc([
      ['VP', 'vdc', null, { v: vs }, ['VP', '0']], ['VINP', 'vdc', null, { v: vin }, ['INP', '0']], ['VINN', 'vdc', null, { v: 0 }, ['INN', '0']], ['VN', 'vdc', null, { v: -vs }, ['VN', '0']],
      ['RL', 'res', null, { r: 1e4 }, ['OUT', '0']],
      ['U1', 'opamp', '5pin', q, ['INP', 'P1', 'O1', 'VP', 'VN']], ['R1', 'res', null, { r: 21e3 }, ['P1', 'O1']],
      ['U2', 'opamp', '5pin', q, ['INN', 'P2', 'O2', 'VP', 'VN']], ['R2', 'res', null, { r: 21e3 }, ['P2', 'O2']],
      ['E1', 'vcvs', null, { gain: 5 }, ['D', '0', 'O1', 'O2']],
      ['U3', 'opamp', '5pin', { gain: 1e6, gbw: 1e6, iq: 3e-5, rail: 0.1, rout: 10, slew: 1e6 }, ['D', 'OUT', 'OUT', 'VP', 'VN']],
    ]), 1e-3, 1000);
    assert.ok(Math.abs(v.OUT - 5 * vin) < 1e-3, `${vin} V on ${vs} V: ${v.OUT}`);
  }
});
