// The JS fallback engine (ui/src/engine/js) against closed forms and the Rust engine's equations, beta D49 (F9):
// trapezoidal capacitors and inductors with ESR / DCR, the thermal voltage at 300.15 K, the Gummel-Poon BJT (Early
// effect), the MOSFET gate capacitances, the pot's end resistance and the regulator's Newton current limit.
// Run: node --test ui/tests/js-fallback-f9.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { VT } = await vite.ssrLoadModule('/src/engine/js/devices.ts');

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
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  const i = id => e.frame().pinI[d.parts.findIndex(p => p.id === id)][0];
  return { e, v, i };
}

test('the thermal voltage is the Rust engine\'s k / q x 300.15 K', () => {
  assert.equal(VT, 1.38064852e-23 / 1.6021766208e-19 * 300.15);
});

test('an LC tank with an inductor DCR rings at the closed-form decay (trapezoidal, not backward Euler)', () => {
  // C 200 pF charged to 1 V, L 1 uH with DCR 0.1 ohm: v(t) = cos(w t) exp(-R t / 2L); after 20 periods exp(-0.089) = 0.915
  const L = 1e-6, C = 2e-10, R = 0.1, T = 2 * Math.PI * Math.sqrt(L * C), dt = T / 200;
  const d = doc([['C1', 'cap', { c: C, ic: 1, esr: 1e-3 }, ['A', '0']], ['L1', 'ind', { l: L, dcr: R }, ['A', '0']]], { dt, start: 'rest' });
  const { e, v } = make(d);
  let peak = 0;
  for (let k = 0; k < 200 * 21; k++) { e.advance(dt, 1e9); if (k >= 200 * 20) peak = Math.max(peak, Math.abs(v('A'))); }
  const want = Math.exp(-(R + 1e-3) * 20.5 * T / (2 * L));
  assert.ok(Math.abs(peak - want) < 0.01, `peak ${peak} after 20 periods, closed form ${want}`);
});

test('the BJT has the Early effect of VAF (Gummel-Poon q1 = 1 / (1 - Vbc / VAF))', () => {
  const ic = vce => {
    const d = doc([['VB', 'vdc', { v: 0.65 }, ['B', '0']], ['VC', 'vdc', { v: vce }, ['C', '0']], ['Q1', 'npn', { is: 1e-14, bf: 100, vaf: 74 }, ['C', 'B', '0']]]);
    const { e, i } = make(d); e.advance(1e-5, 1e9); return i('Q1');
  };
  const want = (1 + (10 - 0.65) / 74) / (1 + (1 - 0.65) / 74);
  const got = ic(10) / ic(1);
  assert.ok(Math.abs(got - want) < 1e-4, `Ic(10 V) / Ic(1 V) = ${got}, closed form ${want}`);
});

test('a MOSFET gate behind a resistor charges with its cgs (tau = R cgs)', () => {
  // 1 k into cgs 1 nF with the source grounded and the drain open: 63.2 % of the step after 1 us
  const d = doc([['VG', 'vpulse', { v1: 0, v2: 10, delay: 0, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }, ['IN', '0']], ['RG', 'res', { r: 1000 }, ['IN', 'G']],
    ['M1', 'nmos', { vto: 2, kp: 0.1, cgs: 1e-9 }, ['D', 'G', '0']], ['RD', 'res', { r: 1e6 }, ['D', '0']]], { dt: 1e-8, start: 'rest' });
  const { e, v } = make(d);
  e.advance(1e-6, 1e9);
  assert.ok(Math.abs(v('G') - 10 * (1 - Math.exp(-1))) < 0.05, `gate ${v('G')} V after one R cgs`);
});

test('a pot has the Rust engine\'s end resistance (0.5 % of r on each side)', () => {
  const d = doc([['V1', 'vdc', { v: 10 }, ['A', '0']], ['P1', 'pot', { r: 10000, pos: 0.7 }, ['A', '0', 'W']]]);
  const { v } = make(d);
  assert.ok(Math.abs(v('W') - 10 * 3050 / 10100) < 1e-6, `wiper ${v('W')}`); // 7000 / 3000 without it: 3.000 V
});

test('a regulator in current limit converges (Newton stamp of the smooth limit), also fed through a resistor in dropout', () => {
  const run = (rin, rl) => {
    const d = doc([['V1', 'vdc', { v: 12 }, ['S', '0']], ['RI', 'res', { r: rin }, ['S', 'IN']], ['U1', 'reg', { kind: 'ldo', vset: 5, vdo: 0.3, rout: 0.05, ilim: 1, iq: 0.001 }, ['IN', 'OUT', '0']], ['RL', 'res', { r: rl }, ['OUT', '0']]], { dt: 2e-5 });
    const { e, v } = make(d); const r = e.advance(1e-4, 1e9);
    assert.ok(!r.halted, `halted: ${(r.diags || []).map(x => x.message).join(' | ')}`);
    return { vin: v('IN'), vout: v('OUT') };
  };
  // 1 ohm on 12 V: limited at 1 A (the smooth limit gives 1 A / 2^(1/4) only at x = ilim, far above it 1 A)
  assert.ok(Math.abs(run(1e-3, 1).vout - 1.0) < 2e-3);
  // through 22 ohm into 16.7 ohm: the input sags to 5.41 V, the output stays in regulation
  const a = run(22, 16.7);
  assert.ok(Math.abs(a.vout - 4.984) < 5e-3 && a.vin > 5.3 && a.vin < 5.5, JSON.stringify(a));
  // into 5 ohm: dropout, out = in - 0.3 V
  const b = run(22, 5);
  assert.ok(Math.abs(b.vout - (b.vin - 0.3)) < 0.03, JSON.stringify(b));
});
