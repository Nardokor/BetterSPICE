// FV1 (HX4-21): the JS fallback engine's MOSFET levels 1, 2 and 3 use the conductances of mos.rs, which are the derivatives
// of the drain current since OR1-2 / OR1-3 / OR1-4 / FX4 (20 Nov). The JS models had kept ngspice's (mos1load.c,
// mos2load.c, mos3load.c), which are up to 50 % off; the Newton iteration then stopped at other points than WASM's, and
// js-fallback-j1 read a level-2 weak-inversion drain current of 1.3206534525906158e-14 A where WASM has
// 1.3206535799317643e-14 A. Here gm, gds and gmbs of the JS models against central differences of the JS drain current, on
// the cards and grids of the Rust tests (mos.rs tests: l2_cases, L3, the level-1 forward-bias card), as those assert.
// Run: node --test ui/tests/js-mos-derivs.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { DEVICES } = await vite.ssrLoadModule('/src/engine/js/devices.ts');

function model(p) {
  const d = new DEVICES.nmos({ id: 'M1', type: 'nmos', pins: [[0, 0], [0, 2], [0, 4], [0, 6]], p, variant: '4pin' }, [1, 2, 0, 3]);
  d.setup?.();
  return (g, dd, b) => d.ids(g, dd, b);
}
const grid = (a, b, n) => Array.from({ length: n }, (_, i) => a + (b - a) * (i + 0.37) / n);

/** the largest error of [gm, gds, gmbs] against central differences. perPoint (mos.rs level-2 test): relative to
 *  max(|g|, |FD|) + 1e-3 of the largest conductance at that point; else (mos.rs fd_errors, levels 1 and 3): + 1e-6 of the
 *  largest conductance on the grid */
function worst(p, vgs, vds, vbs, perPoint) {
  const f = model(p), w = [[0], [0], [0]], pts = [];
  let gmax = 0;
  for (const g of vgs) for (const d of vds) for (const b of vbs) {
    const o = f(g, d, b), h = x => 1e-6 * (1 + Math.abs(x)), I = (g, d, b) => f(g, d, b)[0];
    const fd = [(I(g + h(g), d, b) - I(g - h(g), d, b)) / (2 * h(g)), (I(g, d + h(d), b) - I(g, d - h(d), b)) / (2 * h(d)), (I(g, d, b + h(b)) - I(g, d, b - h(b))) / (2 * h(b))];
    const an = [o[1], o[2], o[3]];
    gmax = Math.max(gmax, ...an.map(Math.abs));
    pts.push([[g, d, b], an, fd, Math.max(...an.map(Math.abs), ...fd.map(Math.abs))]);
  }
  for (const [x, an, fd, sc] of pts) for (let k = 0; k < 3; k++) {
    const e = Math.abs(an[k] - fd[k]) / (Math.max(Math.abs(an[k]), Math.abs(fd[k])) + (perPoint ? 1e-3 * sc + 1e-12 : 1e-6 * gmax));
    if (e > w[k][0]) w[k] = [e, x, an[k], fd[k]];
  }
  return w;
}
const check = (name, w, tol) => ['gm', 'gds', 'gmbs'].forEach((n, k) => assert.ok(w[k][0] < tol, `${name}: ${n} off by ${w[k][0].toExponential(2)} at (vgs, vds, vbs) ${JSON.stringify(w[k][1])}: analytic ${w[k][2]}, FD ${w[k][3]}`));
const VBS = [-2, -1, -0.3, -0.01, 0.05, 0.2, 0.4];
const card = (base, ...subs) => { let t = base; for (const [a, b] of subs) { assert.ok(t.includes(a), a); t = t.replace(a, b); } return JSON.parse(t); };

// mos.rs tests: l2_cases (OR1-3, OR1-4, FX4)
const L2 = '{"level":2,"vto":0.7,"kp":5e-5,"gamma":0.5,"phi":0.7,"lambda":0.02,"tox":2e-8,"nsub":1e16,"uo":600,"ucrit":1e4,"uexp":0.1,"vmax":5e4,"neff":1,"xj":0.3e-6,"nfs":1e11,"w":10e-6,"l":2e-6}';
const L2_CASES = {
  full: card(L2),
  'vmax 0': card(L2, ['"vmax":5e4', '"vmax":0']),
  'no lambda': card(L2, ['"lambda":0.02,', '']),
  'no lambda, vmax 0': card(L2, ['"lambda":0.02,', ''], ['"vmax":5e4', '"vmax":0']),
  delta: card(L2, ['"nfs":1e11', '"nfs":1e11,"delta":0.5']),
  'nfs 0': card(L2, ['"nfs":1e11', '"nfs":0']),
  'xj 0': card(L2, ['"xj":0.3e-6', '"xj":0']),
  'vmax 0, xj 0, nfs 0': card(L2, ['"vmax":5e4', '"vmax":0'], ['"xj":0.3e-6', '"xj":0'], ['"nfs":1e11', '"nfs":0']),
  HC_N: { level: 2, kp: 4.53e-5, vto: 0.72, tox: 5.15e-8, nsub: 2.8e15, gamma: 0.94, phi: 0.65, vmax: 150000, xj: 1.1e-7, ld: 5.2e-7, delta: 0.315, l: 5e-6, w: 5e-5 },
  HC_P: { level: 2, kp: 2.21e-5, vto: 0.71, tox: 5.15e-8, nsub: 3.3e16, gamma: 0.92, phi: 0.65, vmax: 970000, xj: 6.3e-7, ld: 2.3e-7, delta: 2.24, l: 5e-6, w: 1e-4 },
};
for (const [name, p] of Object.entries(L2_CASES)) {
  test(`level 2 ${name}: gm, gds and gmbs are the derivatives of the drain current, as mos.rs ids2`, () => {
    check(`level 2 ${name}`, worst(p, grid(0.3, 5, 14), grid(0.05, 8, 16), VBS, true), 3e-6);
  });
}
// mos.rs tests: mos3_conductances_are_the_derivatives_of_the_current (OR1-2)
const L3 = '{"level":3,"theta":0.1,"eta":0.05,"kappa":0.2,"delta":0.5,"vto":0.7,"kp":5e-5,"gamma":0.5,"phi":0.7,"tox":2e-8,"w":10e-6,"l":1e-6,"nsub":1e16,"uo":600,"vmax":5e4,"xj":0.3e-6,"nfs":1e11}';
const plain = ['"theta":0.1,"eta":0.05', '"theta":0,"eta":0'], nonfs = ['"nfs":1e11', '"nfs":0'], nodelta = ['"delta":0.5', '"delta":0'];
const L3_CASES = {
  full: card(L3),
  'vmax 0': card(L3, ['"vmax":5e4', '"vmax":0']),
  'vmax 1e5': card(L3, ['"vmax":5e4', '"vmax":1e5']),
  'kappa + vmax': card(L3, plain, nonfs, nodelta),
  kappa: card(L3, plain, nonfs, nodelta, ['"vmax":5e4', '"vmax":0']),
};
for (const [name, p] of Object.entries(L3_CASES)) {
  test(`level 3 ${name}: gm, gds and gmbs are the derivatives of the drain current, as mos.rs ids3`, () => {
    check(`level 3 ${name}`, worst(p, grid(0.3, 5, 14), grid(0.05, 8, 16), VBS, false), 3e-6);
  });
}
// mos.rs tests: mos1_gmbs_is_the_derivative_with_a_forward_biased_bulk (OR1-4)
test('level 1 with the bulk forward-biased: gm, gds and gmbs are the derivatives of the drain current, as mos.rs ids1', () => {
  check('level 1', worst({ level: 1, vto: 0.7, kp: 5e-5, gamma: 0.5, phi: 0.7, lambda: 0.02, w: 10e-6, l: 2e-6 }, grid(0.8, 5, 12), grid(0.05, 8, 16), [-2, -0.3, 0.05, 0.2, 0.4], false), 3e-6);
});
