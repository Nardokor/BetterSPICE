// Tolerance analysis, the pure part: statistics, yield, sensitivity, histogram, CSV and the reference helpers. The runs
// themselves come from the engine (crates/bs-engine/src/tolerance.rs, tested there against the analytic divider).
import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const T = await import('../src/panels/analysis/tolerance.ts');
const R = await import('../src/panels/analysis/reference.ts');

// a divider Vout = 10 R2 / (R1 + R2) with two 1k parts, 1 % gaussian (3-sigma): sigma of Vout = 2.5 * s * sqrt 2 with s = tol / 3
function lcg(seed) { let s = seed >>> 0; return () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) + 0.5) / 4294967296; }
function normal(u) { return Math.sqrt(-2 * Math.log(u())) * Math.cos(2 * Math.PI * u()); }
const parts = [{ id: 'R1', key: 'r', nominal: 1000, tol: 0.01, dist: 'gauss', explicit: false }, { id: 'R2', key: 'r', nominal: 1000, tol: 0.01, dist: 'gauss', explicit: false }];
function runs(n, lim) {
  const u = lcg(7);
  return Array.from({ length: n }, () => {
    const values = parts.map(p => p.nominal * (1 + p.tol / 3 * normal(u)));
    const v = 10 * values[1] / (values[0] + values[1]);
    const pass = lim ? v >= lim[0] && v <= lim[1] : null;
    return { values, measures: [{ name: 'Vout', kind: 'final', value: v, unit: 'V', pass }] };
  });
}
const defs = [{ name: 'Vout', kind: 'final', signal: 'V(OUT)' }];
const nominal = [{ name: 'Vout', kind: 'final', value: 5, unit: 'V', pass: null }];

test('mean, sigma, extremes and sensitivity of a Monte Carlo divider', () => {
  const rs = runs(2000);
  const s = T.summarize(parts, 'mc', defs, nominal, rs);
  const sig = 2.5 * (0.01 / 3) * Math.SQRT2;
  assert.ok(Math.abs(s.stats[0].sigma / sig - 1) < 0.06, `sigma ${s.stats[0].sigma} vs ${sig}`);
  assert.ok(Math.abs(s.stats[0].mean - 5) < 4 * sig / Math.sqrt(2000));
  assert.equal(s.stats[0].count, 2000);
  assert.equal(s.stats[0].nominal, 5);
  assert.ok(s.stats[0].min < 5 && s.stats[0].max > 5);
  assert.equal(rs[s.stats[0].maxRun].measures[0].value, s.stats[0].max);
  const [a, b] = s.sens[0];
  assert.ok(Math.abs(a.share - 50) < 8 && Math.abs(b.share - 50) < 8, JSON.stringify(s.sens));
  assert.ok(a.corr < 0 && b.corr > 0, 'R1 lowers Vout and R2 raises it');
  assert.equal(s.yieldPct, null);
  assert.equal(s.failed, 0);
});

test('yield counts the runs inside the limits and failed runs as failures', () => {
  const sig = 2.5 * (0.01 / 3) * Math.SQRT2;
  const rs = runs(1000, [5 - sig, 5 + sig]);
  const d2 = [{ ...defs[0], min: 5 - sig, max: 5 + sig }];
  const s = T.summarize(parts, 'mc', d2, nominal, rs);
  assert.ok(s.yieldPct > 60 && s.yieldPct < 76, String(s.yieldPct));
  assert.equal(s.stats[0].yieldPct, s.yieldPct);
  rs.push({ values: [1000, 1000], measures: [{ name: 'Vout', kind: 'final', value: null, unit: 'V', pass: false }], error: 'did not converge' });
  const s2 = T.summarize(parts, 'mc', d2, nominal, rs);
  assert.equal(s2.failed, 1);
  assert.ok(s2.yieldPct < s.yieldPct);
  // limits typed after the run
  const res = { runs: rs, stats: s2.stats };
  assert.equal(T.yieldOf(res, 0, undefined, undefined), null);
  assert.equal(T.yieldOf(res, 0, 4, 6), 100 * 1000 / 1001);
});

test('worst case: sensitivity from the corners, extremes exact', () => {
  const corners = [[990, 990], [1010, 990], [990, 1010], [1010, 1010]];
  const rs = corners.map(values => ({ values, measures: [{ name: 'Vout', kind: 'final', value: 10 * values[1] / (values[0] + values[1]), unit: 'V', pass: null }] }));
  const s = T.summarize(parts, 'worst', defs, nominal, rs);
  assert.ok(Math.abs(s.stats[0].max - 10 * 1010 / 2000) < 1e-12);
  assert.ok(Math.abs(s.stats[0].min - 10 * 990 / 2000) < 1e-12);
  assert.ok(s.sens[0][0].effect < 0 && s.sens[0][1].effect > 0);
  assert.ok(Math.abs(s.sens[0][0].share - 50) < 1e-9);
  // ordered corners: the first 2n runs are one at a time
  const oat = [[990, 1000], [1010, 1000], [1000, 990], [1000, 1010]].map(values => ({ values, measures: [{ name: 'Vout', kind: 'final', value: 10 * values[1] / (values[0] + values[1]), unit: 'V', pass: null }] }));
  const so = T.summarize(parts, 'worst', defs, nominal, oat, true);
  assert.ok(so.sens[0][0].effect < 0 && so.sens[0][1].effect > 0);
});

test('histogram keeps every value, handles one value and none', () => {
  const h = T.histogram([1, 2, 2, 3, 3, 3, 4], 3);
  assert.equal(h.counts.reduce((a, b) => a + b, 0), 7);
  assert.equal(h.lo, 1); assert.equal(h.hi, 4);
  const one = T.histogram([5, 5, 5], 10);
  assert.equal(one.counts.reduce((a, b) => a + b, 0), 3); assert.ok(one.hi > one.lo);
  assert.equal(T.histogram([], 4).counts.length, 4);
  assert.ok(T.binsFor(2000) <= 40 && T.binsFor(3) >= 8);
});

test('the CSV lists nominal first, then every run with PASS or FAIL', () => {
  const rs = runs(3, [4.99, 5.01]);
  const res = { parts, defs: [{ ...defs[0], min: 4.99, max: 5.01 }], nominal, runs: rs, stats: [{ name: 'Vout', unit: 'V' }] };
  const lines = T.toleranceCsv(res).split('\n');
  assert.equal(lines.length, 5);
  assert.equal(lines[0], 'run,R1.r,R2.r,Vout (V),status');
  assert.ok(lines[1].startsWith('nominal,1000,1000,5'));
  assert.ok(lines.slice(2).every(l => /,(PASS|FAIL)$/.test(l)));
});

test('resampling and the cloud grid', () => {
  const y = T.resampleF32([0, 1, 2], [0, 10, 20], [0, 0.5, 1.5, 2, 3]);
  assert.deepEqual(Array.from(y), [0, 5, 15, 20, 20]);
  const g = T.gridOf(Array.from({ length: 10000 }, (_, i) => i), 100);
  assert.equal(g.length, 100); assert.equal(g[0], 0); assert.equal(g[99], 9999);
  const lg = T.gridOf(Array.from({ length: 1000 }, (_, i) => Math.pow(10, i / 100)), 61, true);
  assert.ok(Math.abs(lg[30] / lg[0] - Math.pow(10, 9.99 / 2)) < 1e-6 * lg[30]);
});

test('default tolerances by part type and the measurements that fit a run', () => {
  assert.equal(T.defaultTolPct('res'), 1); assert.equal(T.defaultTolPct('cap'), 10); assert.equal(T.defaultTolPct('ind'), 20); assert.equal(T.defaultTolPct('vdc'), null);
  assert.equal(T.tolKey('res'), 'r'); assert.equal(T.tolKey('battery'), 'v'); assert.equal(T.tolKey('opamp'), null);
  const defs2 = [{ name: 'a', kind: 'rise' }, { name: 'b', kind: 'bw3db' }, { name: 'c', kind: 'final' }];
  assert.deepEqual(T.applicable(defs2, 'tran').map(d => d.name), ['a', 'c']);
  assert.deepEqual(T.applicable(defs2, 'ac').map(d => d.name), ['b']);
  assert.equal(T.autoMeasures('tran', ['V out', 'V in']).length, 2);
  assert.equal(T.autoMeasures('ac', ['V out'], 1000)[0].kind, 'bw3db');
});

test('the agent report has the keys the headless tool returns', () => {
  const s = T.summarize(parts, 'mc', defs, nominal, runs(50));
  const rep = T.reportJson({ mode: 'mc', seed: 3, runs: runs(50), failed: 0, yieldPct: null, parts, stats: s.stats, sens: s.sens, nominal });
  for (const k of ['tolMode', 'seed', 'runs', 'failedRuns', 'yieldPct', 'parts', 'measurements', 'sensitivity', 'nominal']) assert.ok(k in rep, k);
  assert.equal(rep.runs, 50); assert.equal(rep.parts[0].tolPct, 1); assert.ok(Array.isArray(rep.sensitivity.Vout));
});

test('keep as reference: traces of the same kind come back resampled, dashed, named Ref 1', () => {
  const run1 = { kind: 'tran', elapsedMs: 1, waves: { t: [0, 1, 2], series: [{ name: 'V out', unit: 'V', values: [0, 1, 2], color: '#fff' }] } };
  const ref = R.referenceOf(run1, 'Transient');
  assert.equal(ref.kind, 'tran');
  const run2 = { kind: 'tran', elapsedMs: 1, waves: { t: [0, 0.5, 1, 1.5, 2], series: [{ name: 'V out', unit: 'V', values: [0, 1, 2, 3, 4], color: '#f00' }, { name: 'V new', unit: 'V', values: [0, 0, 0, 0, 0] }] } };
  const tr = R.refTraces(ref, run2);
  assert.equal(tr.length, 1);
  assert.equal(tr[0].name, 'Ref 1 · V out'); assert.equal(tr[0].ref, true); assert.equal(tr[0].color, ref.color); // each reference has its own colour (Ref 1 grey)
  assert.deepEqual(Array.from(tr[0].values), [0, 0.5, 1, 1.5, 2]);
  // another kind draws nothing, an operating point cannot be kept
  assert.deepEqual(R.refTraces(ref, { kind: 'dc', waves: run2.waves }), []);
  assert.equal(R.referenceOf({ kind: 'op', op: { rows: [] }, elapsedMs: 0 }, 'x'), null);
  const ac = { kind: 'ac', elapsedMs: 1, bode: { f: Float64Array.from([1, 10]), series: [{ name: 'V out', magDb: Float64Array.from([0, -20]), phaseDeg: Float64Array.from([0, -90]) }] } };
  const rb = R.refBode(R.referenceOf(ac, 'AC'), ac);
  assert.equal(rb[0].name, 'Ref 1 · V out'); assert.equal(rb[0].ref, true);
});

test('keep as reference: runs of equal length that start and end together but step differently are resampled', () => {
  // the reference is y = x on the grid 0 1 3 4, the new run steps at 0 2 3 4: the reference must read 0 2 3 4 there
  const ref = R.referenceOf({ kind: 'tran', elapsedMs: 1, waves: { t: [0, 1, 3, 4], series: [{ name: 'V out', unit: 'V', values: [0, 1, 3, 4] }] } }, 'T');
  const run = { kind: 'tran', elapsedMs: 1, waves: { t: [0, 2, 3, 4], series: [{ name: 'V out', unit: 'V', values: [0, 0, 0, 0] }] } };
  assert.deepEqual(Array.from(R.refTraces(ref, run)[0].values), [0, 2, 3, 4]);
});

const { messageAndFix } = await import('../src/panels/analysis/engineError.ts');
const { readPack, compile, lookup } = await import('../src/i18n/translate.ts');

// The engine throws "message fix" as one text and the packs hold the two apart: joined, the refusal stayed English in every language.
test('a refusal of the engine is two texts, and both are in every language pack', async () => {
  const fs = await import('node:fs');
  const fix = 'Assign a model that runs live, or take the part out.';
  for (const message of ['Tolerance cannot run X1 (MY): no live model.', 'The failure estimate cannot run X1 (MY): no live model.']) {
    const diags = [{ severity: 'error', code: 'E_MODEL', message, fix }], joined = `${message} ${fix}`;
    assert.deepEqual(messageAndFix(joined, diags), [message, fix]);
    // net names are put into words before the text is shown
    const show = s => s.replace('X1', 'the box');
    assert.deepEqual(messageAndFix(show(joined), diags, show), [show(message), fix]);
    // no Diag says where they part: the text stays whole
    assert.deepEqual(messageAndFix(joined, []), [joined, '']);
    assert.deepEqual(messageAndFix(message, diags), [message, '']);
    for (const id of ['de', 'ja', 'pl', 'tr', 'zh-CN']) {
      const c = compile(readPack(id, fs.readFileSync(new URL(`../public/lang/${id}.json`, import.meta.url), 'utf8')).texts);
      const [a, b] = [lookup(c, message), lookup(c, fix)];
      assert.ok(a && a !== message && a.includes('X1 (MY)'), `${id}: ${a}`);
      assert.ok(b && b !== fix, `${id}: ${b}`);
    }
  }
});
