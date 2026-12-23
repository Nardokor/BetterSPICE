// The JS fallback engine (ui/src/engine/js) against the Rust engine's rules, beta fixes D12, D13, D14, D49.
// Run: node --test ui/tests/js-fallback-f5.test.mjs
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
const { Script } = await vite.ssrLoadModule('/src/engine/js/rhai.ts');
const example = rel => JSON.parse(fs.readFileSync(path.join(here, '../../examples', rel), 'utf8'));

/** parts: [id, type, params, [net names]]; every pin has its own grid point and a label, net "0" gets a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-6, ...sim } };
}
function make(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  const v = name => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
  return { e, v };
}

test('D13: the JS engine starts at the operating point (capacitor charged, inductor carrying its current)', () => {
  const d = doc([['V1', 'vdc', { v: 10 }, ['A', '0']], ['R1', 'res', { r: 1000 }, ['A', 'B']], ['R2', 'res', { r: 3000 }, ['B', '0']], ['C1', 'cap', { c: 1e-3 }, ['B', '0']],
    ['R3', 'res', { r: 100 }, ['A', 'C']], ['L1', 'ind', { l: 1 }, ['C', '0']]]);
  const { e, v } = make(d);
  assert.ok(Math.abs(v('B') - 7.5) < 1e-6, `B = ${v('B')}`);
  const k = d.parts.findIndex(p => p.id === 'L1');
  assert.ok(Math.abs(e.frame().pinI[k][0] - 0.1) < 1e-6, `I(L1) = ${e.frame().pinI[k][0]}`);
  // and stays there
  e.advance(1e-3, 1000);
  assert.ok(Math.abs(v('B') - 7.5) < 1e-6, `B after 1 ms = ${v('B')}`);
  // sim.start rest and an ic keep the old start at 0 V
  assert.equal(make({ ...d, sim: { ...d.sim, start: 'rest' } }).v('B'), 0);
});

test('D12: the comparator output is rout 10 ohm to v+ when high and to v- when low', () => {
  const cmp = (inp, opendrain) => doc([['VP', 'vdc', { v: 5 }, ['VP', '0']], ['VN', 'vdc', { v: -5 }, ['VN', '0']], ['VI', 'vdc', { v: inp }, ['IN', '0']],
    ['U1', 'comparator', { opendrain }, ['IN', '0', 'OUT', 'VP', 'VN']], ['RL', 'res', { r: 990 }, ['OUT', '0']]]);
  const run = (inp, od) => { const m = make(cmp(inp, od)); m.e.advance(1e-5, 1000); return m.v('OUT'); };
  assert.ok(Math.abs(run(1, 0) - 5 * 990 / 1000) < 1e-6, 'high');
  assert.ok(Math.abs(run(-1, 0) + 5 * 990 / 1000) < 1e-6, `low ${run(-1, 0)}`);
  assert.ok(Math.abs(run(-1, 1) + 5 * 990 / 1000) < 1e-6, 'open drain low pulls to v-');
  // open drain high: only the 1 nS leak to v- of ics.rs Comparator::currents ((1 - s) / rout + 1e-9) against the 990 ohm load
  assert.ok(Math.abs(run(1, 1) - (-5 * 1e-9 * 990 / (1 + 1e-9 * 990))) < 1e-9, 'open drain high is open (1 nS leak)');
});

test('D14: the BJT astable and the BJT Schmitt trigger run without E_NEWTON', () => {
  for (const [f, stop] of [['oscillators/bjt-astable-multivibrator.bsc', 0.1], ['transistor-amplifiers/bjt-schmitt-trigger.bsc', 4e-3]]) {
    const d = example(f); const { e } = make(d); e.setDt(d.sim.dt);
    let t = 0;
    while (t < stop) { const r = e.advance(stop / 20, 1e6); assert.ok(!r.halted, `${f}: ${JSON.stringify(r.diags)}`); t = e.frame().t; }
  }
});

test('D49: a bridge rectifier keeps its AC nodes where the junction capacitances hold them', () => {
  // the source floats: V(AC1) + V(AC2) is set only by the reverse-biased junctions, symmetric about the output's half
  const d = example('diode-circuits/bridge-rectifier-filtered.bsc'); const { e } = make(d); e.setDt(d.sim.dt);
  e.advance(0.06, 1e6);
  const f = e.frame(), at = n => f.nodeV[f.netOfPoint.get(d.labels.find(l => l.name === n).at.join(','))];
  const mid = (at('AC1') + at('AC2')) / 2;
  assert.ok(mid > 0.3 * at('OUT') && mid < 0.7 * at('OUT'), `AC mid ${mid}, OUT ${at('OUT')}`);
});

test('D49: the script subset has the bit operators and the array methods', () => {
  const s = new Script('fn f(s) { let a = []; for i in 0..8 { a.push((0x41 >> i) & 1); } s.n = a.len(); s.x = 5; s.x <<= 2; s.y = 6 ^ 3; s.z = a.pop(); s.w = true & false; }', { builtins: {}, budget: 1e5 });
  const st = {}; s.call('f', [st]);
  // the integers are Rhai's i64 (bigints in the subset since beta J5)
  assert.deepEqual(st, { n: 8n, x: 20n, y: 5n, z: 0n, w: false });
});
