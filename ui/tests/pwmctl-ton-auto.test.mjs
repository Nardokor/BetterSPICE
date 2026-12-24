// ton_auto, fsw_v and dt_lo of pwmctl in the JS engine: the circuits and numbers of crates/bs-engine/tests/it/ext_ctrl.rs.
// Run: node --test ui/tests/pwmctl-ton-auto.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
// ms of real time for one advance: never the limit, or a busy machine would stop the run early
const BUDGET = 1e6;

/** pulses per second of a 12 V to 5 V buck between 2 ms and 2.5 ms */
function frequency(p) {
  const parts = [['V1', 'vdc', null, { v: 12 }, ['in', '0']], ['U1', 'pwmctl', 'cot', p, ['in', '0', 'fb', 'comp', '0', 'gate', 'n1', 'n2', 'n3']],
    ['S1', 'vswitch', null, { ron: 0.05, roff: 1e7, von: 6, voff: 5 }, ['in', 'sw', 'gate', '0']], ['D1', 'diode', null, { is: 1e-8, n: 1.2 }, ['0', 'sw']],
    ['L1', 'ind', null, { l: 22e-6 }, ['sw', 'out']], ['C1', 'cap', null, { c: 22e-6 }, ['out', 'esr']], ['RE', 'res', null, { r: 0.05 }, ['esr', '0']],
    ['RL', 'res', null, { r: 5 }, ['out', '0']], ['R1', 'res', null, { r: 52500 }, ['out', 'fb']], ['R2', 'res', null, { r: 10000 }, ['fb', '0']]];
  const P = [], L = [];
  parts.forEach(([id, type, variant, q, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p: q });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] }).filter(x => x.severity === 'error'), []);
  const cycles = () => e.frame().extra.U1.cycles;
  e.advance(2e-3, BUDGET);
  const a = cycles();
  e.advance(0.5e-3, BUDGET);
  return (cycles() - a) / 0.5e-3;
}

test('ton_auto holds the frequency at fsw, a fixed on-time does not', () => {
  for (const f of [3e5, 5e5]) {
    const n = frequency({ vref: 0.8, ton: 1e-7, ton_auto: 1, fsw: f, ss_time: 5e-4 });
    assert.ok(Math.abs(n / f - 1) < 0.03, `${n} Hz for ${f} Hz`);
  }
  const n = frequency({ vref: 0.8, ton: 1e-6, fsw: 3e5, ss_time: 5e-4 });
  assert.ok(n > 4e5 && n < 5e5, `${n} Hz`);
});

/** nets of the parts to a document, and its engine */
function engine(parts, dt) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, q, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p: q });
    nets.forEach((n, j) => { if (n === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: n, at: pins[j] }); });
  });
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 't', sim: { dt }, parts: P, wires: [], labels: L, probes: [] }).filter(x => x.severity === 'error'), []);
  const at = Object.fromEntries(L.map(l => [l.name, l.at.join(',')]));
  return { e, v: n => { const f = e.frame(); return f.nodeV[f.netOfPoint.get(at[n])]; } };
}

test('fsw_v: the clock follows the voltage at RT', () => {
  for (const v of [0.5, 1.5]) {
    const { e } = engine([['V1', 'vdc', null, { v: 12 }, ['in', '0']], ['VR', 'vdc', null, { v }, ['rt', '0']], ['VC', 'vdc', null, { v: 2 }, ['comp', '0']],
      ['U1', 'pwmctl', 'cmode', { fsw_v: 2e5, dmax: 0.5, ss_time: 0 }, ['in', '0', 'z', 'comp', '0', 'gate', 'n1', 'n2', 'rt']], ['RG', 'res', null, { r: 1000 }, ['gate', '0']], ['RZ', 'res', null, { r: 1 }, ['z', '0']]], 5e-8);
    e.advance(5e-5, BUDGET);
    const a = e.frame().extra.U1.cycles;
    e.advance(1e-3, BUDGET);
    const f = (e.frame().extra.U1.cycles - a) / 1e-3;
    assert.ok(Math.abs(f / (2e5 * v) - 1) < 0.011, `${f} Hz at ${v} V`);
  }
});

test('dt_lo: the low side has its own dead time, the same as deadtime without it', () => {
  for (const [q, up, down] of [[{ deadtime: 5e-8, dt_lo: 3e-7 }, 5e-8, 3e-7], [{ deadtime: 2e-7 }, 2e-7, 2e-7]]) {
    const { e, v } = engine([['V1', 'vdc', null, { v: 12 }, ['in', '0']], ['VC', 'vdc', null, { v: 2 }, ['comp', '0']],
      ['U1', 'pwmctl', 'cmode', { fsw: 1e5, dmax: 0.5, ss_time: 0, ...q }, ['in', '0', 'z', 'comp', '0', 'gate', 'n1', 'n2', 'n3', '0', 'in', 'ho', 'lo']],
      ['RH', 'res', null, { r: 1000 }, ['ho', '0']], ['RL', 'res', null, { r: 1000 }, ['lo', '0']], ['RZ', 'res', null, { r: 1 }, ['z', '0']]], 2e-9);
    e.advance(2e-5, BUDGET);
    let h = v('ho') > 6, l = v('lo') > 6, hf = -1, lf = -1;
    const gu = [], gd = [];
    for (let k = 1; k <= 15000; k++) {
      e.advance(2e-9, BUDGET);
      const t = 2e-9 * k, a = v('ho') > 6, b = v('lo') > 6;
      if (h && !a) hf = t;
      if (l && !b) lf = t;
      if (!h && a && lf >= 0) gu.push(t - lf);
      if (!l && b && hf >= 0) gd.push(t - hf);
      h = a; l = b;
    }
    assert.ok(gu.length >= 2 && gd.length >= 2, `${gu.length} ${gd.length}`);
    for (const g of gu) assert.ok(Math.abs(g - up) < 1.5e-8, `HO after ${g}`);
    for (const g of gd) assert.ok(Math.abs(g - down) < 1.5e-8, `LO after ${g}`);
  }
});
