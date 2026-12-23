// The shared curve editor's pure side (ui/src/panels/inspector/curve.ts) and the curve parameters of the passives
// (passive-params.ts): reading a pasted datasheet table, units, percent columns, log axes, interpolation, plot geometry.
// Run: node --test ui/tests/curve-editor.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/panels/inspector/curve.ts');
const PP = await vite.ssrLoadModule('/src/panels/inspector/passive-params.ts');
const PR = await vite.ssrLoadModule('/src/panels/inspector/params.ts');

const BIAS = PP.CBIAS_CURVE;
const LOG = { title: 'Z', x: { label: 'Frequency', unit: 'Hz', log: true }, y: { label: 'Impedance', unit: 'Ω', log: true } };
const LIN = { title: 'T', x: { label: 'Temperature', unit: '°C' }, y: { label: 'Rds', unit: 'Ω' } };

test('a pasted table: tabs, commas, spaces, a header, percent and units', () => {
  const r = C.parseCurveText('DC bias\tCapacitance\n0\t100\n5 V\t80 %\n10,55\n', BIAS);
  assert.equal(r.bad, null);
  assert.deepEqual(r.pts.map(q => q.map(v => Number(v.toPrecision(9)))), [[0, 1], [5, 0.8], [10, 0.55]]);
});
test('a percent column: a plain number is read as a percent, a trailing % always is', () => {
  assert.equal(C.readCell('70', BIAS.y), 0.7);
  assert.equal(C.readCell('70%', BIAS.y), 0.7);
  assert.equal(C.readCell('2.5k', LIN.y), 2500);
  assert.equal(C.readCell('10mV', { label: 'v', unit: 'V' }), 0.01);
  assert.ok(Number.isNaN(C.readCell('7x', LIN.x)));
});
test('a line that is not two numbers refuses the whole paste', () => {
  const r = C.parseCurveText('0 100\n5\n10 55', BIAS);
  assert.match(r.bad, /Line 2/);
  assert.equal(r.pts.length, 0);
  assert.match(C.parseCurveText('0 100\n5 80 7', BIAS).bad, /Line 2/);
});
test('log axes refuse values at or below 0', () => {
  assert.match(C.parseCurveText('0 5', LOG).bad, /above 0/);
  assert.match(C.parseCurveText('10 -5', LOG).bad, /above 0/);
  assert.equal(C.parseCurveText('10 5\n1k 50', LOG).bad, null);
});
test('points sort by x and a repeated x keeps the later one', () => {
  assert.deepEqual(C.sortPts([[2, 1], [1, 5], [2, 7]]), [[1, 5], [2, 7]]);
  assert.deepEqual(C.parseCurveText('5 80\n0 100\n5 70', BIAS).pts, [[0, 1], [5, 0.7]]);
});
test('text round trip in the shown unit', () => {
  const pts = [[0, 1], [5, 0.8], [10, 0.55]];
  const t = C.curveText(pts, BIAS);
  assert.equal(t, '0V  100\n5V  80\n10V  55');
  assert.deepEqual(C.parseCurveText(t, BIAS).pts, pts);
});
test('evalCurve is the engine interpolation: linear, log, flat ends', () => {
  const pts = [[0, 1], [10, 0.5], [20, 0.1]];
  assert.equal(C.evalCurve(pts, -3, LIN), 1);
  assert.equal(C.evalCurve(pts, 5, LIN), 0.75);
  assert.equal(C.evalCurve(pts, 99, LIN), 0.1);
  assert.ok(Math.abs(C.evalCurve([[1, 10], [100, 1000]], 10, LOG) - 100) < 1e-9);
});
test('stored cell text keeps every digit', () => {
  assert.equal(C.plainValue(1.2345678e-6, 'F'), '1.2345678uF');
  assert.equal(C.shownText(0.7, BIAS.y), '70');
});
test('plot box: whole decades on a log axis, round steps on a linear one', () => {
  const lb = C.plotBox([[15, 3], [3000, 400]], LOG);
  assert.deepEqual([lb.x0, lb.x1, lb.y0, lb.y1], [10, 10000, 1, 1000]);
  const b = C.plotBox([[0, 1], [10, 0.55]], BIAS);
  assert.ok(b.x0 <= 0 && b.x1 >= 10 && b.y0 <= 0.55 && b.y1 >= 1);
  assert.ok(b.xt.length >= 3 && b.xt.length <= 8);
  assert.ok(Math.abs(C.toPx(100, 10, 10000, 300, true) - 100) < 1e-9);
});
test('the curve path starts at the first sample and has one move', () => {
  const pts = [[0, 1], [10, 0.5]];
  const box = C.plotBox(pts, BIAS);
  const d = C.curvePath(pts, BIAS, box, 100, 50);
  assert.ok(d.startsWith('M'));
  assert.equal((d.match(/M/g) ?? []).length, 1);
});
test('the passives carry the curve parameters and the datasheet keys', () => {
  const cap = PR.paramDefs({ type: 'cap', p: {} });
  assert.equal(cap.find(d => d.key === 'cbias').curve, PP.CBIAS_CURVE);
  for (const k of ['esl', 'rleak', 'tc1', 'tc2', 'temp', 'tnom']) assert.ok(cap.some(d => d.key === k), `cap ${k}`);
  const ind = PR.paramDefs({ type: 'ind', p: {} });
  assert.equal(ind.find(d => d.key === 'lisat').curve, PP.LISAT_CURVE);
  for (const k of ['rp', 'cp', 'srf', 'tc1', 'tc2']) assert.ok(ind.some(d => d.key === k), `ind ${k}`);
  const res = PR.paramDefs({ type: 'res', p: {} });
  for (const k of ['tc1', 'tc2', 'vc1', 'vc2', 'esl', 'cp', 'temp', 'tnom']) assert.ok(res.some(d => d.key === k), `res ${k}`);
});
test('the curve fields show in the Inspector of a capacitor and an inductor', () => {
  const cap = PR.paramDefs({ type: 'cap', p: {} });
  assert.ok(PR.basicDefs('cap', undefined, cap).some(d => d.key === 'cbias'));
  const ind = PR.paramDefs({ type: 'ind', p: {} });
  assert.ok(PR.basicDefs('ind', undefined, ind).some(d => d.key === 'lisat'));
});
