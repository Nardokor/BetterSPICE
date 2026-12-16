// The linear regulator / reference inspector fields and the JS fallback engine's `vdo0`, `neg`, PSRR corner and
// reference PSRR (ui/src/panels/inspector/devparams.ts, ext-params.ts; ui/src/engine/js/devices.ts).
// Run: node --test ui/tests/ldo-ext.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
import { createServer } from 'vite';
register('./ts-hooks.mjs', import.meta.url);
const { paramDefs } = await import('../src/panels/inspector/params.ts');
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** parts: [id, type, variant | null, params, [net names]]; every pin gets its own grid point with a label, net "0" gets a ground */
function doc(parts, dt) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], ...(dt ? { sim: { dt } } : {}) };
}

function outAt(d, t) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.advance(t, 5000);
  const f = e.frame();
  const l = d.labels.find(l => l.name === 'out');
  return f.nodeV[f.netOfPoint.get(l.at.join(','))];
}

const dcOut = (parts, dt) => outAt(doc(parts, dt), 0.05);

test('inspector: the PSRR corner on the power block, the reference PSRR and the ext LDO extras', () => {
  const keys = (type, variant, p) => paramDefs({ type, ...(variant ? { variant } : {}), p }).map(d => d.key);
  for (const k of ['psrr_db', 'psrr_fc', 'vdo']) assert.ok(keys('reg', null, { kind: 'ldo' }).includes(k), `ldo ${k}`);
  for (const k of ['psrr_db', 'psrr_fc', 'vdo']) assert.ok(keys('reg', null, { kind: 'ref' }).includes(k), `ref ${k}`);
  for (const k of ['psrr_db', 'psrr_fc', 'vdo']) assert.ok(!keys('reg', null, { kind: 'buck' }).includes(k), `buck ${k}`);
  for (const k of ['psrr_fc', 'vdo0', 'neg', 'vdo', 'ilim']) assert.ok(keys('ldo', null, {}).includes(k), `ext ldo ${k}`);
  assert.equal(paramDefs({ type: 'reg', p: { kind: 'ldo' } }).find(d => d.key === 'psrr_fc').def, 159.154943);
  assert.equal(paramDefs({ type: 'ldo', p: {} }).find(d => d.key === 'vdo0').def, 0);
  assert.equal(paramDefs({ type: 'ldo', p: {} }).find(d => d.key === 'neg').def, 0);
});

test('JS ldo: vdo0 is the zero-current dropout', () => {
  const ckt = p => dcOut([['V1', 'vdc', null, { v: 3 }, ['in', '0']], ['U1', 'ldo', 'fixed3', p, ['in', '0', 'out']], ['RL', 'res', null, { r: 100 }, ['out', '0']]]);
  const with0 = ckt({ vset: 5, vdo0: 0.2, vdo: 0.3, ilim: 1 });
  assert.ok(Math.abs(with0 - (3 - 0.2 - 0.05 * 0.1)) < 0.02, `vdo0 0.2: ${with0}`);
  const without = ckt({ vset: 5, vdo: 0.3, ilim: 1 });
  assert.ok(Math.abs(without - (3 - 0.05 * 0.3)) < 0.02, `no vdo0: ${without}`);
});

test('JS ldo: negative enable and ground-referenced adjust (neg, lnr)', () => {
  const en = ven => dcOut([['V1', 'vdc', null, { v: -5.5 }, ['in', '0']], ['VE', 'vdc', null, { v: ven }, ['en', '0']], ['U1', 'ldo', 'en5', { vset: 3.3, neg: 1, vdo0: 0.2, vdo: 0.3, ilim: 0.5 }, ['in', '0', 'en', 'nc', 'out']], ['RL', 'res', null, { r: 100 }, ['out', '0']]]);
  assert.ok(Math.abs(en(3.3) + 3.3) < 0.03, `EN 3.3: ${en(3.3)}`);
  assert.ok(Math.abs(en(0)) < 0.03, `EN 0: ${en(0)}`);
  // adj5 negative (TPS72301-like): EN, IN, GND, OUT, ADJ; 240/720 divider -> -1.6 V; lnr 2 mV/V on the target moves it
  // by (1 + 240/720) x 2 mV/V x 10 V = 26.7 mV
  const adj = vin => dcOut([['V1', 'vdc', null, { v: vin }, ['in', '0']], ['VE', 'vdc', null, { v: 3.3 }, ['en', '0']], ['U1', 'ldo', 'adj5', { vref: 1.2, gm: 1e4, neg: 1, vdo0: 0.2, vdo: 0.25, ilim: 0.3, lnr: 2, vin_nom: 5 }, ['en', 'in', '0', 'out', 'adj']], ['RA1', 'res', null, { r: 240 }, ['out', 'adj']], ['RA2', 'res', null, { r: 720 }, ['adj', '0']], ['RL', 'res', null, { r: 100 }, ['out', '0']]]);
  assert.ok(Math.abs(adj(-5) + 1.6) < 0.03, `adj5 at -5 V: ${adj(-5)}`);
  const want = -(1.6 + (1 + 240 / 720) * 2e-3 * 10);
  assert.ok(Math.abs(adj(-15) - want) < 0.03, `adj5 at -15 V: ${adj(-15)}, want ${want}`);
});

test('JS engine: the PSRR corner moves with psrr_fc, and a reference has PSRR only when psrr_db is set', () => {
  // a 1 V input step at 100 us: the ripple term psrr x (vin - vin_average) spikes the output and decays with the
  // average's time constant tau = 1 / (2 pi psrr_fc); psrr_db 0 means a ratio of 1, so the spike is the full volt
  const step = [[0, 35], [1e-4, 35], [1.0001e-4, 36]];
  const ref = p => outAt(doc([['V1', 'vpwl', null, { points: step }, ['in', '0']], ['U1', 'reg', null, { kind: 'ref', vset: 10, vdo: 1.5, ...p }, ['in', 'out', '0']], ['RL', 'res', null, { r: 10000 }, ['out', '0']]], 5e-6), 0.0004);
  assert.ok(Math.abs(ref({}) - 10) < 0.02, `no psrr_db: ${ref({})}`);
  const slow = ref({ psrr_db: 0, psrr_fc: 100 }); // tau 1.59 ms; 0.3 ms after the step: 10 + exp(-0.3/1.59) = 10.828
  assert.ok(Math.abs(slow - (10 + Math.exp(-0.3 / 1.5901549))) < 0.05, `corner 100 Hz: ${slow}`);
  const fast = ref({ psrr_db: 0, psrr_fc: 1e5 }); // tau 1.59 us: the average has followed the step within a step
  assert.ok(Math.abs(fast - 10) < 0.02, `corner 100 kHz: ${fast}`);
  // the same corner on the ext ldo (fixed3): a 9 -> 10 V step, vset 5 V
  const ldo = p => outAt(doc([['V1', 'vpwl', null, { points: [[0, 9], [1e-4, 9], [1.0001e-4, 10]] }, ['in', '0']], ['U1', 'ldo', 'fixed3', { vset: 5, ...p }, ['in', '0', 'out']], ['RL', 'res', null, { r: 100 }, ['out', '0']]], 5e-6), 0.0004);
  const lslow = ldo({ psrr_db: 0, psrr_fc: 100 });
  assert.ok(Math.abs(lslow - (5 + Math.exp(-0.3 / 1.5901549))) < 0.06, `ldo corner 100 Hz: ${lslow}`);
  const lfast = ldo({ psrr_db: 0, psrr_fc: 1e5 });
  assert.ok(Math.abs(lfast - 5) < 0.03, `ldo corner 100 kHz: ${lfast}`);
});
