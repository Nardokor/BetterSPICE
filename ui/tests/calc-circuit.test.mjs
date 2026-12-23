// The Circuit calculators (filter, LC resonance, reactance, time constant, attenuator pads, voltage divider) against
// outside references: published filter tables (Matthaei, Young and Jones 1964 / Pozar, Microwave Engineering, table
// 8.3 and 8.4), the Chebyshev response formula, attenuator tables (Reference Data for Radio Engineers), textbook
// formulas and E-series answers worked out by hand and by brute force.
// Run: node --test ui/tests/calc-circuit.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const N = await vite.ssrLoadModule('/src/calc/lib/num.ts');
const filter = (await vite.ssrLoadModule('/src/calc/defs/filter.ts')).default;
const F = await vite.ssrLoadModule('/src/calc/defs/filter.ts');
const lc = (await vite.ssrLoadModule('/src/calc/defs/lc.ts')).default;
const react = (await vite.ssrLoadModule('/src/calc/defs/reactance.ts')).default;
const tau = (await vite.ssrLoadModule('/src/calc/defs/tau.ts')).default;
const atten = (await vite.ssrLoadModule('/src/calc/defs/atten.ts')).default;
const A = await vite.ssrLoadModule('/src/calc/defs/atten.ts');
const divider = (await vite.ssrLoadModule('/src/calc/defs/divider.ts')).default;
const D = await vite.ssrLoadModule('/src/calc/defs/divider.ts');
const { applyOp, emptyDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const P = await vite.ssrLoadModule('/src/calc/prep.ts');

const near = (a, b, rel, what) => assert.ok(Math.abs(a / b - 1) <= rel, `${what}: ${a} vs ${b} (${((a / b - 1) * 100).toFixed(4)} %)`);
/** the state a calculator opens with, changed by `c` (choices), `v` (values) and `solve` */
function st(def, c = {}, v = {}, solve) {
  const s = { v: Object.fromEntries(def.fields.map(f => [f.key, f.value])), c: Object.fromEntries((def.choices ?? []).map(x => [x.key, x.value])), solve: def.solveDefault };
  return { v: { ...s.v, ...v }, c: { ...s.c, ...c }, solve: solve ?? s.solve };
}
const out = (r, label) => r.outputs.find(o => o.label.startsWith(label)).value;

// ---------------------------------------------------------------- prototype tables
const BUTTER = { 2: [1.4142, 1.4142, 1], 3: [1, 2, 1, 1], 4: [0.7654, 1.8478, 1.8478, 0.7654, 1], 5: [0.618, 1.618, 2, 1.618, 0.618, 1], 6: [0.5176, 1.4142, 1.9318, 1.9318, 1.4142, 0.5176, 1], 7: [0.445, 1.247, 1.8019, 2, 1.8019, 1.247, 0.445, 1] };
const CHEB05 = {
  2: [1.4029, 0.7071, 1.9841], 3: [1.5963, 1.0967, 1.5963, 1], 4: [1.6703, 1.1926, 2.3661, 0.8419, 1.9841], 5: [1.7058, 1.2296, 2.5408, 1.2296, 1.7058, 1],
  6: [1.7254, 1.2479, 2.6064, 1.3137, 2.4758, 0.8696, 1.9841], 7: [1.7372, 1.2583, 2.6381, 1.3444, 2.6381, 1.2583, 1.7372, 1],
};
test('Butterworth g values match the published table (Pozar 8.3) to 4 digits', () => {
  for (const [n, want] of Object.entries(BUTTER)) {
    const g = N.gValues(+n, 'butter').slice(1);
    want.forEach((w, i) => assert.ok(Math.abs(g[i] - w) < 6e-5, `n=${n} g${i + 1} ${g[i]} vs ${w}`));
  }
});
test('Chebyshev 0.5 dB g values match the published table (Matthaei 4.05-2(a), Pozar 8.4) to 4 digits', () => {
  for (const [n, want] of Object.entries(CHEB05)) {
    const g = N.gValues(+n, 'cheb').slice(1);
    // every printed digit up to n = 6; the n = 7 row of the table is within 2e-4 (its last digit)
    want.forEach((w, i) => assert.ok(Math.abs(g[i] - w) < (+n < 7 ? 6e-5 : 2e-4), `n=${n} g${i + 1} ${g[i].toFixed(5)} vs ${w}`));
  }
});

// ---------------------------------------------------------------- filter
test('RC low pass: fc = 1 / (2 pi R C), the mockup values give 723 kHz, and the -3 dB point is fc', () => {
  let r = filter.solve(st(filter, {}, { r: 1000, c: 159.155e-9 }));
  near(out(r, 'Cutoff'), 1000.0, 1e-4, 'fc of 1 kΩ, 159.155 nF');
  r = filter.solve(st(filter));
  near(out(r, 'Cutoff'), 723.43e3, 1e-4, 'fc of 22 Ω, 10 nF');
  near(out(r, '−3 dB'), out(r, 'Cutoff'), 1e-3, '-3 dB of the RC (reference 1/100 of fc)');
  // solve R and C from the others
  r = filter.solve(st(filter, {}, { c: 10e-9, f: 1e3 }, 'r'));
  near(r.v.r, 15915.5, 1e-4, 'R for 1 kHz with 10 nF');
  r = filter.solve(st(filter, { cfg: 'RL', tab: 'high' }, { r: 100, l: 1e-3 }, 'f'));
  near(out(r, 'Cutoff'), 15915.5, 1e-4, 'RL fc = R / (2 pi L)');
  near(out(r, '−3 dB'), 15915.5, 1e-3, 'RL high pass -3 dB');
});
test('Butterworth ladders: values from the g table, -3 dB exactly at fc, low and high pass, Pi and T', () => {
  const r = filter.solve(st(filter, { cfg: 'PI', n: '3' }, { fl: 10e6, z: 50 }));
  const els = r.extra.els;
  near(els[0].v, 318.31e-12, 1e-4, 'C1 = g1 / (w Z)'); near(els[1].v, 1.59155e-6, 1e-4, 'L1 = g2 Z / w'); near(els[2].v, 318.31e-12, 1e-4, 'C2');
  assert.deepEqual(els.map(e => e.at), ['shunt', 'series', 'shunt']);
  for (const tab of ['low', 'high']) for (const cfg of ['PI', 'T']) for (const n of ['2', '3', '4', '5', '6', '7']) {
    const x = filter.solve(st(filter, { tab, cfg, n }, { fl: 1e6, z: 50 }));
    near(out(x, '−3 dB'), 1e6, 2e-4, `${tab} ${cfg} n=${n} -3 dB`);
  }
});
test('Chebyshev 0.5 dB ladders: gain at fc is -0.5 dB, the -3 dB point follows the Chebyshev formula', () => {
  const eps = Math.sqrt(10 ** 0.05 - 1);
  for (const n of [3, 5, 7]) for (const tab of ['low', 'high']) {
    const s = st(filter, { tab, cfg: 'PI', apx: 'cheb', n: String(n) }, { fl: 1e6, z: 50 });
    const r = filter.solve(s), d = r.extra;
    const ref = N.cdb(N.ladderH(d.els, d.rs, d.rl, d.fRef)), atFc = N.cdb(N.ladderH(d.els, d.rs, d.rl, 1e6)) - ref;
    assert.ok(Math.abs(atFc + 0.5) < 0.01, `n=${n} ${tab}: gain at fc ${atFc.toFixed(4)} dB`);
    const x3 = Math.cosh(Math.acosh(1 / eps) / n);
    near(out(r, '−3 dB'), tab === 'low' ? 1e6 * x3 : 1e6 / x3, 1e-3, `n=${n} ${tab} -3 dB vs cosh(acosh(1/eps)/n)`);
  }
  // an even order is 0.5 dB down at DC: the -3 dB point below the DC gain, T_n(x) = sqrt(1 + 2 eps^2) / eps
  const r = filter.solve(st(filter, { cfg: 'T', apx: 'cheb', n: '4' }, { fl: 1e6, z: 50 }));
  near(r.extra.rl, 50 * 1.9841, 1e-4, 'n=4 T (shunt last) load = Z g5');
  near(filter.solve(st(filter, { cfg: 'PI', apx: 'cheb', n: '4' }, { fl: 1e6, z: 50 })).extra.rl, 50 / 1.9841, 1e-4, 'n=4 Pi (series last) load = Z / g5');
  near(out(r, '−3 dB'), 1e6 * Math.cosh(Math.acosh(Math.sqrt(1 + 2 * eps * eps) / eps) / 4), 1e-3, 'n=4 -3 dB below DC');
});
test('nearest E12 / E24 parts are standard values and move the -3 dB point a little', () => {
  for (const e of ['E12', 'E24']) {
    const r = filter.solve(st(filter, { cfg: 'PI', n: '5', e }, { fl: 10e6, z: 50 }));
    for (const el of r.extra.els) { const m = el.v / 10 ** Math.floor(Math.log10(el.v) + 1e-9); assert.ok(N.SERIES[e].some(x => Math.abs(x - m) < 1e-6), `${el.id} ${el.v} in ${e}`); }
    near(out(r, '−3 dB'), 10e6, 0.12, `${e} -3 dB near 10 MHz`);
  }
});
test('the AC action checks the -3 dB point within 1 % and the passband gain', () => {
  const s = st(filter, { cfg: 'PI', n: '3' }, { fl: 10e6, z: 50 }), r = filter.solve(s);
  const ac = filter.actions.find(a => a.id === 'ac');
  const o = ac.open(s, r, { selection: [], placeAt: [0, 0] });
  assert.equal(o.analysis.kind, 'ac'); assert.equal(o.view, 'split');
  const bw = o.measurements.find(m => m.kind === 'bw3db');
  near(bw.min, 10e6 * 0.99, 1e-5, 'bw3db min'); near(bw.max, 10e6 * 1.01, 1e-5, 'bw3db max');
  const g = o.measurements.find(m => m.kind === 'gain');
  assert.ok(Math.abs(g.min + 6.0206 + 0.1) < 0.01, `matched passband gain -6.02 dB: ${g.min}`);
  const hp = filter.solve(st(filter, { tab: 'high' })), oh = ac.open(st(filter, { tab: 'high' }), hp, { selection: [], placeAt: [0, 0] });
  assert.ok(oh.measurements.some(m => m.kind === 'gain' && m.at === undefined && m.args.at > 0), 'high pass: gain at the -3 dB point');
});
test('a selected R and C suggest the RC filter with their values', () => {
  const sug = filter.suggest([{ id: 'R3', type: 'res', p: { r: 22 } }, { id: 'C7', type: 'cap', p: { c: 10e-9 } }]);
  assert.match(sug.why, /R3.*C7.*723/);
  assert.deepEqual(sug.v, { r: 22, c: 10e-9 });
  const apply = filter.actions.find(a => a.id === 'apply'), ctx = { selection: [{ id: 'R3', type: 'res', p: { r: 1 } }, { id: 'C7', type: 'cap', p: { c: 1 } }], placeAt: [0, 0] };
  const s = st(filter);
  assert.ok(apply.when(s, ctx));
  assert.equal(apply.label(s, ctx), 'Apply to selected parts (R3, C7)');
  assert.deepEqual(apply.ops(s, filter.solve(s), ctx).map(o => [o.id, o.key]), [['R3', 'r'], ['C7', 'c']]);
});

// ---------------------------------------------------------------- LC resonance
test('LC resonance: f0, Z0, Q and bandwidth (10 µH, 100 pF, 10 Ω)', () => {
  const s = st(lc, {}, { l: 10e-6, c: 100e-12, r: 10 }), r = lc.solve(s);
  near(out(r, 'Resonance'), 5.03292e6, 1e-5, 'f0 = 1 / (2 pi sqrt(LC))');
  near(out(r, 'Characteristic'), 316.228, 1e-5, 'Z0 = sqrt(L / C)');
  near(out(r, 'Q'), 31.6228, 1e-5, 'series Q = Z0 / R');
  near(out(r, 'Bandwidth'), 5.03292e6 / 31.6228, 1e-4, 'BW = f0 / Q');
  // the response of the placed circuit: 0 dB and 0 degrees at f0, -3 dB points f0 / Q apart
  const h = f => N.ladderH(r.extra.els, 0, Infinity, f), f0 = out(r, 'Resonance');
  assert.ok(Math.abs(N.cdb(h(f0))) < 1e-9 && Math.abs(N.cdeg(h(f0))) < 1e-6, 'peak at f0');
  const lo = N.find3db(h, f0, f0 / 10, f0, false), hi = N.find3db(h, f0, f0, f0 * 10, true);
  near(hi - lo, f0 / 31.6228, 1e-4, 'series RLC -3 dB bandwidth');
  const p = lc.solve(st(lc, { tab: 'parallel' }, { l: 10e-6, c: 100e-12, r: 3162.28 }));
  near(out(p, 'Q'), 10, 1e-4, 'tank Q = R / Z0');
  const hp = f => N.ladderH(p.extra.els, 0, Infinity, f);
  near(N.find3db(hp, f0, f0, f0 * 10, true) - N.find3db(hp, f0, f0 / 10, f0, false), f0 / 10, 1e-4, 'tank -3 dB bandwidth');
  const c = lc.solve(st(lc, {}, { l: 1e-3, f: 1e3 }, 'c'));
  near(c.v.c, 25.3303e-6, 1e-5, 'C for 1 kHz with 1 mH');
});

// ---------------------------------------------------------------- reactance
test('reactance: XL = 2 pi f L, XC = 1 / (2 pi f C), and the frequency for a reactance', () => {
  near(react.solve(st(react, { tab: 'L' }, { f: 1e6, l: 10e-6 })).v.x, 62.8319, 1e-5, 'XL of 10 µH at 1 MHz');
  near(react.solve(st(react, { tab: 'C' }, { f: 1e6, c: 100e-9 })).v.x, 1.59155, 1e-5, 'XC of 100 nF at 1 MHz');
  near(react.solve(st(react, { tab: 'C' }, { x: 1000, c: 1e-6 }, 'f')).v.f, 159.155, 1e-5, 'XC 1 kΩ with 1 µF');
  near(react.solve(st(react, { tab: 'L' }, { x: 50, f: 13.56e6 }, 'l')).v.l, 586.85e-9, 1e-4, 'L for 50 Ω at 13.56 MHz');
  // the check circuit: R = X in front of the part is 3.01 dB down and 45 degrees at f
  const r = react.solve(st(react, { tab: 'C' }, { f: 1e3, c: 1e-6 })), o = react.actions[0].open(st(react, { tab: 'C' }), r, { selection: [], placeAt: [0, 0] });
  const g = o.measurements.find(m => m.kind === 'gain'); assert.ok(g.min < -3.0103 && g.max > -3.0103);
});

// ---------------------------------------------------------------- time constant
test('time constant: tau = RC, L/R, time to a percentage, 10-90 % rise and 2 % settling', () => {
  let r = tau.solve(st(tau, {}, { r: 10e3, c: 100e-9, pct: 63.2120559 }));
  near(out(r, 'Time constant'), 1e-3, 1e-9, 'tau of 10 kΩ, 100 nF');
  near(out(r, 'Time to'), 1e-3, 1e-6, 'time to 1 - 1/e is tau');
  near(out(r, 'Rise'), 2.19722e-3, 1e-5, '10-90 % = tau ln 9');
  near(out(r, 'Settling'), 3.91202e-3, 1e-5, '2 % = tau ln 50');
  r = tau.solve(st(tau, { tab: 'RL' }, { r: 100, l: 10e-3, pct: 99 }));
  near(out(r, 'Time constant'), 100e-6, 1e-9, 'tau = L / R');
  near(out(r, 'Time to'), 100e-6 * Math.log(100), 1e-6, 'time to 99 %');
  r = tau.solve(st(tau, {}, { c: 1e-6, t: 1e-3 }, 'r'));
  near(r.v.r, 1000, 1e-9, 'R for 1 ms with 1 µF');
  const o = tau.actions[0].open(st(tau), tau.solve(st(tau)), { selection: [], placeAt: [0, 0] });
  assert.equal(o.analysis.kind, 'tran');
  assert.ok(o.measurements.some(m => m.kind === 'rise') && o.measurements.some(m => m.kind === 'settling'));
});

// ---------------------------------------------------------------- attenuators
// Reference Data for Radio Engineers (ITT), 50 Ω pads: [dB, Pi shunt, Pi series, T series, T shunt]
const PADS = [[3, 292.4, 17.61, 8.55, 141.9], [6, 150.5, 37.35, 16.61, 66.93], [10, 96.25, 71.15, 25.97, 35.14], [20, 61.11, 247.5, 40.91, 10.1]];
test('attenuator pads match the published 50 Ω tables, and the exact pad is matched with the asked attenuation', () => {
  for (const [db, p1, p2, t1, t2] of PADS) {
    const [a, b] = A.padValues(false, db, 50), [c, d] = A.padValues(true, db, 50);
    near(a, p1, 2e-3, `Pi ${db} dB shunt`); near(b, p2, 2e-3, `Pi ${db} dB series`); near(c, t1, 3e-3, `T ${db} dB series`); near(d, t2, 3e-3, `T ${db} dB shunt`);
    for (const t of [false, true]) { const [x, y] = A.padValues(t, db, 50), act = A.padActual(t, x, y, 50); assert.ok(Math.abs(act.db - db) < 1e-9, `${t ? 'T' : 'Pi'} ${db} dB`); near(act.zin, 50, 1e-9, 'input Z'); }
  }
  const r = atten.solve(st(atten, { tab: 'PI', e: 'E24' }, { db: 10, z: 50 }));
  assert.equal(r.extra.r1, 100); assert.equal(r.extra.r2, 68);
  // by hand: 100 || 50 = 33.33, + 68 = 101.33, || 100 = 50.33 (input Z); OUT = 50.33 / 100.33 * 33.33 / 101.33 of the source
  const zin = 1 / (1 / 100 + 1 / (68 + 100 / 3)), vo = zin / (50 + zin) * (100 / 3) / (68 + 100 / 3);
  near(r.extra.act.zin, zin, 1e-12, 'E24 pad input Z');
  near(r.extra.act.db, -20 * Math.log10(vo / 0.5), 1e-12, 'E24 pad attenuation');
});

// ---------------------------------------------------------------- divider
test('voltage divider: best E24 pair for 3.3 V from 5 V is 4.7k over 9.1k (-0.09 %), as worked out by hand', () => {
  const r = divider.solve(st(divider, { mode: 'pick', e: 'E24' }, { vin: 5, vout: 3.3, rtot: 10e3 }));
  const b = r.extra.best;
  assert.deepEqual([b.r1, b.r2], [4700, 9100]);
  near(b.vout, 5 * 9.1 / 13.8, 1e-12, 'Vout'); assert.ok(Math.abs(b.err * 100 + 0.0878) < 0.001, `error ${b.err * 100} %`);
});
test('voltage divider ranking agrees with a brute-force search over every pair in range', () => {
  for (const [vin, vo, series, rl] of [[5, 3.3, 'E12', Infinity], [12, 5, 'E24', Infinity], [3.3, 1.2, 'E96', Infinity], [24, 3.3, 'E24', 47e3]]) {
    const got = D.bestPairs(vin, vo, 10e3, series, rl, 10)[0];
    let best = null;
    const vals = N.seriesValues(series, 10, 1e6);
    for (const r1 of vals) for (const r2 of vals) {
      if (r1 + r2 < 10e3 / 3.17 || r1 + r2 > 10e3 * 3.17) continue;
      const e = Math.abs(D.vout(vin, r1, r2, rl) / vo - 1);
      if (!best || e < best.e - 1e-15) best = { r1, r2, e };
    }
    assert.ok(Math.abs(Math.abs(got.err) - best.e) < 1e-12, `${vin} -> ${vo} ${series}: ${got.r1}/${got.r2} ${got.err} vs brute ${best.r1}/${best.r2} ${best.e}`);
  }
  // exact ratios have exact pairs
  assert.equal(D.bestPairs(10, 5, 10e3, 'E12')[0].err, 0);
  assert.ok(Math.abs(D.bestPairs(3, 1, 30e3, 'E96')[0].err) < 1e-12, 'E96 1/3: 20k over 10k');
});

// ---------------------------------------------------------------- the placed documents
test('placing a circuit twice renames ids, labels and probes, and the analysis and measurements go in the same edit', () => {
  const s = st(filter), r = filter.solve(s), ac = filter.actions.find(a => a.id === 'ac'), ctx = { selection: [], placeAt: [0, 0] };
  let d = emptyDoc('t');
  const one = P.prepare(d, filter, ac, s, r, ctx, [-10, -10, 60, 40]);
  for (const o of one.ops) d = applyOp(d, o).doc;
  const two = P.prepare(d, filter, ac, s, r, ctx, [-10, -10, 60, 40]);
  for (const o of two.ops) d = applyOp(d, o).doc;
  assert.deepEqual(one.added.sort(), ['C1', 'GND1', 'R1', 'V1']);
  assert.deepEqual(two.added.sort(), ['C2', 'GND2', 'R2', 'V2']);
  assert.deepEqual(d.labels.map(l => l.name).sort(), ['IN', 'IN2', 'OUT', 'OUT2']);
  assert.equal(new Set(d.probes.map(p => p.label)).size, 4);
  assert.equal(two.open.analysis.args.source, 'V2');
  assert.ok(two.open.measurements.every(m => m.signal === 'V(OUT2)'));
  assert.equal(d.sim.ac.source, 'V2');
  assert.equal(d.measurements.length, 2, 'measurements of the same name are replaced');
  // the second circuit does not overlap the first
  const xs = id => d.parts.find(p => p.id === id).pins.flat();
  const b1 = d.parts.filter(p => one.added.includes(p.id)).flatMap(p => p.pins), b2 = d.parts.filter(p => two.added.includes(p.id)).flatMap(p => p.pins);
  const box = pts => [Math.min(...pts.map(p => p[0])), Math.min(...pts.map(p => p[1])), Math.max(...pts.map(p => p[0])), Math.max(...pts.map(p => p[1]))];
  const [a, b] = [box(b1), box(b2)];
  assert.ok(a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1], `boxes ${a} and ${b} overlap`);
  void xs;
});

test('a calculator run shows its own traces: the other probes are hidden in the view, its probes get their own scope pane', () => {
  assert.deepEqual(P.hiddenFor(['V in', 'V rect', 'V IN', 'V OUT'], ['V IN', 'V OUT'], ['V OUT', 'I R9']).sort(), ['I R9', 'V in', 'V rect']);
  const s = st(filter), r = filter.solve(s), ac = filter.actions.find(a => a.id === 'ac'), ctx = { selection: [], placeAt: [0, 0] };
  const busy = { ...emptyDoc('b'), probes: [{ label: 'V in', kind: 'v', at: [100, 100] }] };
  const p = P.prepare(busy, filter, ac, s, r, ctx, null);
  const own = P.ownScopePane(busy, p.ops, 2);
  assert.deepEqual(own.filter(o => o.op === 'probe').map(o => o.probe.scope), [2, 2]);
  assert.deepEqual(P.probeLabels(own), ['V IN', 'V OUT']);
  assert.equal(P.ownScopePane(emptyDoc('e'), p.ops, 2), p.ops, 'an empty circuit keeps the first pane');
});
test('the AC sweep of a filter check keeps a readable floor (about 110 dB down) and the passband point', () => {
  for (const [c, v] of [[{}, {}], [{ cfg: 'PI', n: '7', apx: 'cheb' }, { fl: 1e6, z: 50 }], [{ cfg: 'T', n: '5', tab: 'high' }, { fl: 1e6, z: 50 }]]) {
    const d = filter.solve(st(filter, c, v)).extra, a = F.acSweep(d), n = d.ladder ? d.els.length : 1;
    const g = f => N.cdb(N.ladderH(d.els, d.rs, d.rl, f)) - d.gRef;
    const far = d.low ? a.fStop : a.fStart;
    assert.ok(g(far) > -101 && (g(far) < -99 || Math.abs(Math.log10(far / d.fc)) > 1.99), `${JSON.stringify(c)}: ${g(far).toFixed(1)} dB at the far end`);
    assert.ok(d.low ? a.fStart < d.fRef : a.fStop > d.fRef, 'the passband point is inside the sweep');
    assert.ok(d.low ? a.fStop > d.f3 * 1.5 : a.fStart < d.f3 / 1.5, `n=${n}: the -3 dB point is well inside the sweep`);
  }
});
