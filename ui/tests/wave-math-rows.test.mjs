// Waveform math (ui/src/panels/analysis/mathExpr.ts, mathState.ts): the All signals of a long run sit on a coarser axis of
// their own and are not read on the run's axis; the sliding RMS is the trapezoid of v², as the engine's rms; a row keeps
// its name (M2) through save and open; the FFT pane's range never turns upside down; a row edit is one undo step and
// opening a file with rows leaves it saved; the Math button counts the traces drawn. The Math panel's lists open in the
// window the panel is in, and a math trace in the live scope has no probe items (FFT, move, rename, colour).
// Run: node --test ui/tests/wave-math-rows.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/panels/analysis/mathExpr.ts');
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const S = await vite.ssrLoadModule('/src/panels/analysis/mathState.ts');
const row = (expr, n = 1) => ({ id: n, n, expr, colour: '', on: true });

test('a long run: All signals on their own axis are not read on the run axis', () => {
  // the shape tranCore gives a thinned run: probes on t, every signal as a peak-detect copy on allT
  const w = { t: [0, 1, 2, 3], allT: [0, 3], series: [{ name: 'V(OUT)', unit: 'V', values: [0, 1, 2, 3] }], all: [{ name: 'V(N)', unit: 'V', values: [0, 3] }] };
  const env = { t: w.t, sigs: M.mathSigsOf(w) };
  const [a] = M.evalRows([row('V(N)*2')], env);
  assert.ok(a.error || !Array.from(a.values).some(Number.isNaN), `no error and NaN samples: ${a.values}`);
  const [d] = M.evalRows([row('d/dt(V(N))')], env);
  assert.ok(d.error && d.error !== 'This expression cannot be worked out', d.error);
  assert.deepEqual(Array.from(M.evalRows([row('V(OUT)*2')], env)[0].values), [0, 2, 4, 6]);
  // a short run keeps its All signals on the run axis: they stay usable
  const w2 = { t: [0, 1], series: [], all: [{ name: 'V(N)', unit: 'V', values: [0, 1] }] };
  assert.deepEqual(Array.from(M.evaluate('V(N)*2', { t: w2.t, sigs: M.mathSigsOf(w2) }).values), [0, 2]);
  // a signal handed over on another axis is named, not read as NaN
  assert.throws(() => M.evaluate('V(N)*2', { t: w.t, sigs: w.all }), /V\(N\) is not on this run's time axis/);
});

test('sliding RMS over a window longer than the run equals the running RMS', () => {
  const env = { t: [0, 1], sigs: [{ name: 'V(A)', unit: 'V', values: [0, 1] }] };
  const a = M.evaluate('rms(V(A), 2)', env).values, b = M.evaluate('rms(V(A))', env).values;
  a.forEach((x, i) => assert.ok(Math.abs(x - b[i]) < 1e-12, `sample ${i}: ${x} vs ${b[i]}`));
  // uneven steps, a sine
  const t = [0, 0.1, 0.25, 0.3, 0.6, 0.75, 1.1, 1.4, 2];
  const e2 = { t, sigs: [{ name: 'V(S)', unit: 'V', values: t.map(x => Math.sin(3 * x) + 0.2) }] };
  const c = M.evaluate('rms(V(S), 10)', e2).values, r = M.evaluate('rms(V(S))', e2).values;
  c.forEach((x, i) => assert.ok(Math.abs(x - r[i]) < 1e-12, `sample ${i}: ${x} vs ${r[i]}`));
});

test('a row keeps its name through save and open: M2*2 still reads M2', () => {
  // M1 deleted: M2, M3, M4 left
  const rows = [{ ...row('V(IN)', 2), colour: 'var(--tr3)' }, { ...row('V(IN2)', 3), colour: 'var(--tr4)' }, { ...row('M2*2', 4), colour: 'var(--tr5)' }];
  const back = M.rowsFromDoc(M.rowsToDoc(rows), 1);
  assert.deepEqual(back.map(M.rowName), ['M2', 'M3', 'M4']);
  const env = { t: [0, 1, 2, 3], sigs: [{ name: 'V(IN)', unit: 'V', values: [0, 1, 2, 3] }, { name: 'V(IN2)', unit: 'V', values: [0, 10, 20, 30] }] };
  const res = M.evalRows(back, env);
  assert.deepEqual(Array.from(res.find(r => r.row.expr === 'M2*2').values), [0, 2, 4, 6]);
  // rows in their places keep the file as it was (no n)
  assert.deepEqual(M.rowsToDoc([row('V(A)', 1), row('V(B)', 2)]).map(x => 'n' in x), [false, false]);
});

test('the FFT pane range is never upside down, a linear unit starts at 0', () => {
  for (const hi of [-300, -200, -155, -60, 0, 20]) { const [a, b] = M.fftPaneRange(hi, 'dBV'); assert.ok(a < b, `${hi}: [${a}, ${b}]`); assert.ok(b >= hi); }
  assert.deepEqual(M.fftPaneRange(-20, 'dBV'), [-130, -14]);
  assert.deepEqual(M.fftPaneRange(-100, 'dBA'), [-160, -94]);
  const [a, b] = M.fftPaneRange(0.7, 'V rms');
  assert.ok(a === 0 && b >= 0.7, `[${a}, ${b}]`);
  const [z0, z1] = M.fftPaneRange(0, 'A rms');
  assert.ok(z0 < z1);
});

const base = (extra = {}) => ({ bsc: 1, name: 't', sim: {}, parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [], ...extra });
const r1 = () => C.root.peek().parts.find(p => p.id === 'R1').p.r;

test('a math row is one undo step: undo takes the row, not the edit before it', () => {
  C.openDoc(base(), 'C:/x/t.bsc');
  C.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 2000 }], 'user');
  S.addMathRow(S.anMathStore, 'V(OUT)*2');
  assert.equal(C.root.peek().math?.length, 1);
  C.undo();
  assert.equal(S.anMathStore.rows.peek().length, 0, 'the row is undone');
  assert.equal(r1(), 2000, 'the edit before it stays');
  C.undo();
  assert.equal(r1(), 1000);
  assert.equal(C.dirty.peek(), false, 'undone back to the file: saved');
});

test('a row added and dropped on a saved circuit: undo back to the file reads saved', () => {
  C.openDoc(base(), 'C:/x/t.bsc');
  const r = S.addMathRow(S.anMathStore, 'V(OUT)');
  S.dropMathRow(S.anMathStore, r.id);
  while (C.undo()) { /* back to the file */ }
  assert.equal(C.dirty.peek(), false);
});

test('a file with math rows opens saved', () => {
  C.openDoc(base({ math: [{ expr: 'V(OUT)*2' }, { expr: 'M1+1', on: false }] }), 'C:/x/m.bsc');
  assert.equal(S.anMathStore.rows.peek().length, 2);
  assert.equal(C.dirty.peek(), false);
});

test('the Math button counts the traces drawn', () => {
  const s = { live: false, rows: { value: [row('V(A)', 1), { ...row('V(B)', 2), on: false }] }, open: { value: false } };
  assert.equal(S.mathBadge(s), 1);
  const live = { live: true, rows: { value: [row('FFT(V(A))', 1), row('V(A)*2', 2)] }, open: { value: false } };
  assert.equal(S.mathBadge(live), 1);
});

test('the Math panel lists open in the window the panel is in (pop-outs)', () => {
  const src = fs.readFileSync(path.join(here, '../src/panels/analysis/MathPanel.tsx'), 'utf8');
  assert.doesNotMatch(src, /document\.body/, 'a list portaled to the main window');
  assert.doesNotMatch(src, /document\.hasFocus|window\.inner/, 'the main window measured or asked');
});

test('a math trace in the live scope has no probe items: FFT, move, rename, colour', () => {
  const src = fs.readFileSync(path.join(here, '../src/panels/scope/ScopeMenu.tsx'), 'utf8');
  // every item that acts on a probe record is behind the math check
  const guarded = src.split(/\{!isMath && |\{!isLiveMath\(t\.name\) && /).slice(1).join('');
  for (const item of [/\bfftTrace\.value = t\.name/g, /\bmoveTrace\(t\.name/g, /\bsetRenaming\(t\.name\)/g, /\bsetColour\(t\.name/g]) {
    const all = (src.match(item) ?? []).length, inGuard = (guarded.match(item) ?? []).length;
    assert.ok(all > 0 && all === inGuard, `${item}: ${all} uses, ${inGuard} behind the math check`);
  }
});

test('a Math panel row fits a narrow plot (1150 px window): its delete button stays in the panel', () => {
  const css = fs.readFileSync(path.join(here, '../src/panels/analysis/math.css'), 'utf8');
  const cols = /\.mathp-row \{[^}]*grid-template-columns: ([^;]+);[^}]*column-gap: (\d+)px/.exec(css);
  assert.ok(cols, 'the row grid');
  const tracks = cols[1].match(/minmax\([^)]*\)|\S+/g);
  const min = tracks.reduce((s, x) => s + parseFloat(/^minmax\(([\d.]+)px/.exec(x)?.[1] ?? x), 0) + (tracks.length - 1) * Number(cols[2]);
  // the plot beside the library and the Inspector is about 530 px inside the panel's padding at 1150 px; at most 400 px leaves room
  assert.ok(min <= 400, `the row needs ${min} px`);
});

test('the Templates menu is the approved board screen (math-button): eight templates', () => {
  assert.deepEqual(M.TEMPLATES.map(t => t.label), ['A − B', 'A × B (power)', 'd/dt', 'Integral', 'FFT', 'Low-pass', 'Absolute value', 'RMS window']);
});
