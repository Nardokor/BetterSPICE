// The transformer with windings and taps (ui/src/editor/xfmr.ts): pins and symbol from the definition, wires that stay on
// their pin when the definition changes, templates, and every calculated readout against a hand calculation.
// Run: node --test ui/tests/xfmr-wdg.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const X = await vite.ssrLoadModule('/src/editor/xfmr.ts');
const { applyOp, normalizeDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const { CATALOG, placePins, symbolSvg, canonicalState } = await vite.ssrLoadModule('/src/editor/symbols/index.ts');
const { buildGeometry } = await vite.ssrLoadModule('/src/editor/geometry.ts');

const near = (a, b, tol, msg) => assert.ok(Math.abs(a - b) <= tol * Math.max(1e-300, Math.abs(b)), `${msg ?? ''} ${a} vs ${b}`);
const tmpl = id => X.TEMPLATES.find(t => t.id === id);
const params = id => X.templateParams(tmpl(id));

test('the default part is a primary and a secondary, with pins on both edges', () => {
  const info = CATALOG.xfmr_wdg;
  assert.deepEqual(info.pinNames(), ['P1', 'P2', 'S1', 'S2']);
  assert.deepEqual(info.pins(), [[-3, 0], [-3, 2], [3, 0], [3, 2]]);
  // every pin on a whole grid point, every pin name once
  for (const t of X.TEMPLATES) {
    const ps = info.pins(undefined, { windings: t.windings });
    assert.ok(ps.every(([x, y]) => Number.isInteger(x) && Number.isInteger(y)), t.id);
    const names = info.pinNames(undefined, { windings: t.windings });
    assert.equal(new Set(names.map(n => n.toLowerCase())).size, names.length, `${t.id}: pin names are unique`);
    assert.equal(names.length, ps.length);
  }
});

test('every template is a consistent definition with a positive magnetising inductance', () => {
  for (const t of X.TEMPLATES) {
    const m = X.modelOf(X.templateParams(t));
    assert.deepEqual(m.errors, [], t.id);
    assert.ok(m.lm > 0 && m.lm <= (t.params.lp ?? 1e9) * 1.0001, `${t.id}: Lm ${m.lm}`);
  }
  for (const id of ['flyback', 'forward', 'pushpull', 'halfbridge', 'fullbridge', 'ctout']) assert.ok(tmpl(id), id);
});

test('turns ratios at every tap against hand values', () => {
  const m = X.modelOf(params('pushpull'));
  // 10 + 10 turns primary, 20 + 20 turns secondary
  near(m.windings[1].nRatio, 2, 1e-12);
  assert.deepEqual(m.windings[1].taps.map(t => t.pin), ['SA', 'SC', 'SB']);
  assert.deepEqual(m.windings[1].taps.map(t => t.volts), [0, 1, 2]);
  const f = X.modelOf(params('flyback'));
  near(f.windings[1].nRatio, 6 / 24, 1e-12);
  near(f.windings[2].nRatio, 5 / 24, 1e-12);
  // inductance of each winding goes with the square of its turns: Lm_j = Lm (Nj/N1)^2
  near(f.windings[1].lm, f.lm * (6 / 24) ** 2, 1e-12);
  near(f.windings[2].lm, f.lm * (5 / 24) ** 2, 1e-12);
});

test('L = AL N^2 and L = N^2 / (R_fe + R_gap)', () => {
  const al = X.modelOf({ windings: [{ name: 'P', pins: ['A', 'B'], turns: [50] }], core: 'al', al: 2e-6, k: 1 });
  near(al.lm, 5e-3, 1e-12, 'AL 2000 nH, 50 turns');
  const g = X.modelOf({ windings: [{ name: 'P', pins: ['A', 'B'], turns: [30] }], core: 'geom', ae: 1e-4, le: 0.05, mur: 2000, lg: 1e-3, k: 1 });
  const rel = 0.05 / (X.MU0 * 2000 * 1e-4) + 1e-3 / (X.MU0 * 1e-4);
  near(g.lm, 900 / rel, 1e-12);
  assert.ok(Math.abs(g.lm - 110.3e-6) < 0.2e-6, g.lm);
  // the gap carries 97.5 % of the reluctance
  assert.ok(g.relGap / (g.relFe + g.relGap) > 0.97);
});

test('saturation current Bsat Ae N / L and the flux of the applied volt-seconds', () => {
  const p = { ...params('flyback'), calc_v: 12, calc_f: 100e3, calc_d: 0.4, calc_mode: 'unipolar', calc_i: 2 };
  const m = X.modelOf(p);
  // lam_c = N Bsat Ae = 24 * 0.32 * 25e-6
  near(m.lamC, 24 * 0.32 * 25e-6, 1e-12);
  const rows = Object.fromEntries(X.designCheck(p).map(r => [r.key, r]));
  // 12 V for 4 us = 48 uV s
  near(rows.volt_s.value, 48e-6, 1e-12);
  // B = V t / (N Ae) = 48e-6 / (24 * 25e-6) = 0.08 T
  near(rows.bpk.value, 0.08, 1e-12);
  near(rows.dphi.value, 48e-6 / 24, 1e-12);
  near(rows.isat.value, (24 * 0.32 * 25e-6) / (m.lm - m.lSat), 1e-12);
  // linear region: Im = volt-seconds / Lm (the knee adds a little)
  near(rows.im_pk.value, 48e-6 / m.lm, 0.1);
  // energy in the gap: 1/2 R_gap Phi^2
  const phi = 48e-6 / 24;
  near(rows.e_gap.value, 0.5 * (0.3e-3 / (X.MU0 * 25e-6)) * phi * phi, 1e-9);
  // leakage energy: 1/2 Llk I^2 = 1/2 1 uH 4 A^2 = 2 uJ
  near(rows.e_leak.value, 2e-6, 1e-12);
  // bipolar and sine drive
  const bi = Object.fromEntries(X.designCheck({ ...p, calc_mode: 'bipolar' }).map(r => [r.key, r]));
  near(bi.volt_s.value, 12 * 0.4 / 200e3, 1e-12);
  near(bi.dB.value, 2 * 12 * 0.4 / 200e3 / (24 * 25e-6), 1e-12);
  const si = Object.fromEntries(X.designCheck({ ...p, calc_mode: 'sine', calc_v: 10, calc_f: 10e3 }).map(r => [r.key, r]));
  near(si.volt_s.value, 10 / (2 * Math.PI * 10e3), 1e-12);
});

test('winding resistance from wire, core loss resistance from a datasheet figure', () => {
  const m = X.modelOf({ windings: [{ name: 'P', pins: ['A', 'B'], turns: [40], awg: 24, mlt: 0.05 }] });
  near(m.windings[0].r, 0.1681, 2e-3);
  const rc = X.coreLossResistance(20, 40e-6, 0.03, 100e3, 100e3, 0.1);
  assert.ok(Math.abs(rc - 10526) < 5, rc);
});

test('the saturation curve is the engine curve: monotone, bounded slope, exact inverse', () => {
  const m = X.modelOf(params('flyback'));
  let last = -1;
  for (let k = 0; k < 400; k++) {
    const im = k * m.i0 / 40, { lam, ld } = X.lambdaOf(m, im);
    assert.ok(lam > last && ld >= m.lSat * 0.999 && ld <= m.lm * 1.0001);
    last = lam;
    near(X.currentAtFlux(m, lam), im, 1e-6);
  }
  // at I0 the core flux is 2^(-1/4) of lam_c and the slope has fallen to 2^(-5/4)
  const at = X.lambdaOf(m, m.i0);
  near(at.lam - m.lSat * m.i0, m.lamC * 2 ** -0.25, 1e-9);
  near(at.ld - m.lSat, (m.lm - m.lSat) * 2 ** -1.25, 1e-9);
});

const bsc = (windings, wires) => normalizeDoc({
  bsc: 1, name: 't', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [], labels: [], wires: wires ?? [],
  parts: [{ id: 'T1', type: 'xfmr_wdg', pins: placePins('xfmr_wdg', undefined, [20, 20], { r: 0, m: false }, { windings }), p: { windings, lp: 1e-3, k: 0.99 } }],
});

test('a new tap keeps the wires of the old pins, a removed pin leaves its wire where it was', () => {
  const ws = X.templateParams(tmpl('ctout')).windings;
  let d = bsc(ws);
  const pins = d.parts[0].pins, names = X.pinNamesOf(ws);
  // one wire on every pin, 2 units outward
  d = normalizeDoc({ ...d, wires: pins.map((q, k) => (k < 2 ? [q[0], q[1], q[0] - 2, q[1]] : [q[0], q[1], q[0] + 2, q[1]])) });
  // split the secondary's first section: a new pin in the middle, the others unchanged
  const { ws: ws2, pin } = X.addTap(ws, 1, 0);
  const r = applyOp(d, { op: 'set', id: 'T1', key: 'windings', value: ws2 });
  const t = r.doc.parts[0];
  const now = X.pinNamesOf(ws2);
  assert.equal(t.pins.length, now.length);
  const ends = r.doc.wires.flatMap(w => [[w[0], w[1]], [w[2], w[3]]]);
  const has = q => ends.some(e => e[0] === q[0] && e[1] === q[1]);
  for (const n of names) {
    const is = t.pins[now.indexOf(n)], was = pins[names.indexOf(n)];
    // a wire still ends on the pin, and the far end of the wire that was on it has not moved
    assert.ok(has(is), `${n}: a wire on the pin at ${is}`);
    assert.ok(has([was[0] + (names.indexOf(n) < 2 ? -2 : 2), was[1]]), `${n}: the far end stays`);
  }
  const np = t.pins[now.indexOf(pin)];
  assert.ok(!has(np), `the new pin starts unconnected: ${np} in ${JSON.stringify(r.doc.wires)} pins ${JSON.stringify(t.pins)} old ${JSON.stringify(pins)} ${r.summary}`);
  assert.match(r.summary, /new .*unconnected/);
  // taking a pin away: its wire stays where it was and the summary says so
  const back = X.removeTap(ws2, 1, 1);
  assert.equal(back.removed, pin);
  const r2 = applyOp(r.doc, { op: 'set', id: 'T1', key: 'windings', value: back.ws });
  assert.match(r2.summary, new RegExp(`removed ${pin}.*unconnected`));
});

test('a pin renamed in place keeps its wire; a removed winding loses its pins and says so', () => {
  const ws = X.templateParams(tmpl('flyback')).windings;
  const d0 = bsc(ws);
  const q = d0.parts[0].pins;
  const d = normalizeDoc({ ...d0, wires: [[q[0][0], q[0][1], q[0][0] - 2, q[0][1]], [q[4][0], q[4][1], q[4][0] + 2, q[4][1]]] });
  const renamed = JSON.parse(JSON.stringify(ws));
  renamed[0].pins[0] = 'DRAIN';
  const r = applyOp(d, { op: 'set', id: 'T1', key: 'windings', value: renamed });
  const p0 = r.doc.parts[0].pins[0];
  assert.ok(r.doc.wires.some(w => w[0] === p0[0] && w[1] === p0[1]), 'the wire stays on the renamed pin');
  assert.doesNotMatch(r.summary, /removed/);
  const { ws: fewer, removed } = X.removeWinding(ws, 2);
  assert.deepEqual(removed, ['A1', 'A2']);
  const r2 = applyOp(d, { op: 'set', id: 'T1', key: 'windings', value: fewer });
  assert.match(r2.summary, /removed A1, A2/);
  assert.equal(r2.doc.parts[0].pins.length, 4);
});

test('the symbol draws for every template, with the pins where the table says', () => {
  for (const t of X.TEMPLATES) {
    const svg = symbolSvg('xfmr_wdg', undefined, { params: X.templateParams(t) });
    assert.ok(svg.includes('<path') && !/NaN|undefined/.test(svg), t.id);
    const s = canonicalState('xfmr_wdg', undefined, X.templateParams(t));
    assert.equal(s.pins.length, X.pinNamesOf(t.windings).length);
  }
  const d = bsc(X.templateParams(tmpl('flyback')).windings);
  const g = buildGeometry(d, (s, _w, size) => s.length * size * 0.55);
  assert.ok(g.parts.length === 1);
});

test('the definition survives a save and reopen unchanged', () => {
  const d = bsc(X.templateParams(tmpl('pushpull')).windings);
  const again = normalizeDoc(JSON.parse(JSON.stringify(d)));
  assert.deepEqual(again.parts[0].p.windings, d.parts[0].p.windings);
  assert.deepEqual(again.parts[0].pins, d.parts[0].pins);
});

test('pin names that cannot be used are reported', () => {
  assert.ok(X.pinProblems([{ name: 'A', pins: ['X', 'x'], turns: [1] }]).some(s => /twice/.test(s)));
  assert.ok(X.pinProblems([{ name: 'A', pins: ['X Y', 'Z'], turns: [1] }]).some(s => /usable/.test(s)));
  assert.ok(X.pinProblems([{ name: 'A', pins: ['X', 'Z'], turns: [0] }]).some(s => /turns/.test(s)));
});

test('a new tap whose pin would land on another net slides the part clear instead of joining the nets', () => {
  const ws = X.templateParams(tmpl('ctout')).windings;
  const d0 = bsc(ws);
  const q = d0.parts[0].pins; // P1 P2 | SA SC SB
  // SA has a wire out to the right; a foreign wire runs along the row where the pin of a section added at the end will land
  const foreign = [q[2][0] - 2, q[4][1] + 2, q[2][0] + 8, q[4][1] + 2];
  const d = normalizeDoc({ ...d0, wires: [[q[2][0], q[2][1], q[2][0] + 2, q[2][1]], foreign] });
  const { ws: ws2 } = X.addSection(ws, 1, 5); // SA, SC, SB, new
  const r = applyOp(d, { op: 'set', id: 'T1', key: 'windings', value: ws2 });
  const t = r.doc.parts[0];
  assert.equal(t.pins.length, 6);
  assert.match(r.summary, /moved by/);
  assert.ok(r.doc.wires.some(x => x.join() === foreign.join()), `the foreign wire is untouched: ${JSON.stringify(r.doc.wires)}`);
  for (const p of t.pins) assert.ok(!(p[1] === foreign[1] && p[0] >= foreign[0] && p[0] <= foreign[2]), `pin ${p} lies on the foreign wire`);
  // and the part's own wire still ends on SA
  const sa = t.pins[2];
  assert.ok(r.doc.wires.some(w => (w[0] === sa[0] && w[1] === sa[1]) || (w[2] === sa[0] && w[3] === sa[1])));
});
