// The coupled inductors with a full inductance matrix (`ind_matrix`, crates/bs-engine/src/devices/ind_matrix.rs) in the JS
// fallback engine (ui/src/engine/js/devices.ts): the Rust parser's checks and its error words, the Cholesky
// positive-definite check, the L matrix / K coupling equations, winding currents and voltages, DC, transient, a ramp
// (M di/dt on an open winding and the sign of M) and live edits. The reference numbers are the Rust engine's own on the
// same circuits, made with `bspice op` and `bspice tran`: threew.bsc, twow-short.bsc, twow-open.bsc and twow-ramp.bsc,
// with the comparison script, are the evidence of the change report. Every node voltage and pin current is compared
// within 0.1 % of the Rust value, or within 1 uV / 1 uA where that value is 0 or below 0.1 mV / 0.1 mA. The JS engine
// has DC and transient, no AC analysis (for any part): the AC response is the same linear L matrix, checked here
// through the transient.
// Run: node --test ui/tests/js-ind-matrix.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { indMatrixModel, cholesky, matrixIsPositiveDefinite, dcGroups, IND_MATRIX_R_MIN, IND_MATRIX_MAX_WINDINGS } = await vite.ssrLoadModule('/src/engine/js/devices.ts');

// ---- the circuits: the same layout, coordinates and values as the .bsc files run through the Rust bspice
const L3 = [[10e-3, 6e-3, 3e-3], [6e-3, 12e-3, 4e-3], [3e-3, 4e-3, 8e-3]]; // k12, k13, k23 unequal
const L2 = [[10e-3, 16e-3], [16e-3, 40e-3]]; // k = 0.8
/** V1 (0.5 V + 0.5 V sine, 1 kHz) drives winding 0 through R1 = 5 ohm; V2 (1 V) drives winding 1 through R2 = 5 ohm;
 *  winding 2 is loaded by R3 = 5 ohm; r = 0.2 ohm per winding. */
function threeWinding() {
  const parts = [], labels = [];
  const L = (n, at) => labels.push({ name: n, at });
  parts.push({ id: 'V1', type: 'vsin', pins: [[0, 10], [0, 0]], p: { offset: 0.5, amp: 0.5, freq: 1000, phase: 0 } });
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, 0]] });
  L('VIN', [0, 10]);
  parts.push({ id: 'R1', type: 'res', pins: [[4, 10], [8, 10]], p: { r: 5 } });
  L('VIN', [4, 10]); L('A', [8, 10]);
  parts.push({ id: 'U1', type: 'ind_matrix', pins: [[12, 10], [12, 4], [16, 10], [16, 4], [20, 10], [20, 4]], p: { l: L3, n: 3, r: 0.2 } });
  L('A', [12, 10]); L('B', [16, 10]); L('C', [20, 10]);
  parts.push({ id: 'G1', type: 'gnd', pins: [[12, 4]] });
  parts.push({ id: 'G2', type: 'gnd', pins: [[16, 4]] });
  parts.push({ id: 'G3', type: 'gnd', pins: [[20, 4]] });
  parts.push({ id: 'V2', type: 'vdc', pins: [[0, 20], [0, 14]], p: { v: 1 } });
  parts.push({ id: 'G4', type: 'gnd', pins: [[0, 14]] });
  L('VIN2', [0, 20]);
  parts.push({ id: 'R2', type: 'res', pins: [[4, 20], [8, 20]], p: { r: 5 } });
  L('VIN2', [4, 20]); L('B', [8, 20]);
  parts.push({ id: 'R3', type: 'res', pins: [[20, 20], [20, 14]], p: { r: 5 } });
  L('C', [20, 20]); L('C', [24, 20]);
  parts.push({ id: 'G5', type: 'gnd', pins: [[20, 14]] });
  return { bsc: 1, name: 'ind_matrix three-winding bench', sim: { dt: 5e-6 }, parts, wires: [], labels, probes: [] };
}
/** V1 (1 V sine, 442.1 Hz) drives winding 0 through R1 = 10 ohm; winding 1 shorted (`shorted`) or open. */
function twoWinding(shorted) {
  const parts = [], labels = [];
  const L = (n, at) => labels.push({ name: n, at });
  parts.push({ id: 'V1', type: 'vsin', pins: [[0, 10], [0, 0]], p: { offset: 0, amp: 1, freq: 442.1 } });
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, 0]] });
  L('VIN', [0, 10]);
  parts.push({ id: 'R1', type: 'res', pins: [[4, 10], [8, 10]], p: { r: 10 } });
  L('VIN', [4, 10]); L('A', [8, 10]);
  parts.push({ id: 'U1', type: 'ind_matrix', pins: [[12, 10], [12, 4], [16, 10], [16, 4]], p: { l: L2 } });
  L('A', [12, 10]); L('B', [16, 10]);
  parts.push({ id: 'G1', type: 'gnd', pins: [[12, 4]] });
  parts.push({ id: 'G2', type: 'gnd', pins: [[16, 4]] });
  if (shorted) parts.push({ id: 'GS', type: 'gnd', pins: [[16, 10]] });
  return { bsc: 1, name: 'ind_matrix two-winding bench', sim: { dt: 5e-6 }, parts, wires: [], labels, probes: [] };
}
/** V1 is a 0 -> 1 V ramp over 0..100 us, then held; winding 1 is open, so v(B) = M di0/dt. */
function rampDoc(l = L2) {
  const parts = [], labels = [];
  const L = (n, at) => labels.push({ name: n, at });
  parts.push({ id: 'V1', type: 'vpwl', pins: [[0, 10], [0, 0]], p: { points: [[0, 0], [100e-6, 1], [500e-6, 1]] } });
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, 0]] });
  L('VIN', [0, 10]);
  parts.push({ id: 'R1', type: 'res', pins: [[4, 10], [8, 10]], p: { r: 10 } });
  L('VIN', [4, 10]); L('A', [8, 10]);
  parts.push({ id: 'U1', type: 'ind_matrix', pins: [[12, 10], [12, 4], [16, 10], [16, 4]], p: { l } });
  L('A', [12, 10]); L('B', [16, 10]);
  parts.push({ id: 'G1', type: 'gnd', pins: [[12, 4]] });
  parts.push({ id: 'G2', type: 'gnd', pins: [[16, 4]] });
  return { bsc: 1, name: 'ind_matrix ramp bench', sim: { dt: 2e-6 }, parts, wires: [], labels, probes: [] };
}
/** the DC bench of ind_matrix.rs: V1 = 1 V DC through 10 ohm drives winding 0; winding 1 is open. */
function dcFloorDoc(r) {
  const parts = [], labels = [];
  const L = (n, at) => labels.push({ name: n, at });
  parts.push({ id: 'V1', type: 'vdc', pins: [[0, 8], [0, 0]], p: { v: 1 } });
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, 0]] });
  L('VIN', [0, 8]);
  parts.push({ id: 'R1', type: 'res', pins: [[4, 8], [8, 8]], p: { r: 10 } });
  L('VIN', [4, 8]); L('A', [8, 8]);
  parts.push({ id: 'U1', type: 'ind_matrix', pins: [[12, 8], [12, 4], [16, 8], [16, 4]], p: { l: L2, ...(r === undefined ? {} : { r }) } });
  L('A', [12, 8]); L('B', [16, 8]);
  parts.push({ id: 'G1', type: 'gnd', pins: [[12, 4]] });
  parts.push({ id: 'G2', type: 'gnd', pins: [[16, 4]] });
  return { bsc: 1, name: 'ind_matrix DC bench', sim: { dt: 5e-6 }, parts, wires: [], labels, probes: [] };
}
/** 3 windings; winding 0 driven and winding 2 loaded, winding 1's two pins joined only to each other (net D, no DC
 *  path to ground). With `fixed` a 1 kohm resistor takes D to ground. */
function floatingDoc(fixed = false) {
  const parts = [], labels = [];
  const L = (n, at) => labels.push({ name: n, at });
  parts.push({ id: 'V1', type: 'vdc', pins: [[0, 10], [0, 0]], p: { v: 1 } });
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, 0]] });
  L('VIN', [0, 10]);
  parts.push({ id: 'R1', type: 'res', pins: [[4, 10], [8, 10]], p: { r: 10 } });
  L('VIN', [4, 10]); L('A', [8, 10]);
  parts.push({ id: 'U1', type: 'ind_matrix', pins: [[12, 10], [12, 4], [16, 10], [16, 4], [20, 10], [20, 4]], p: { l: L3 } });
  L('A', [12, 10]); L('D', [16, 10]); L('D', [16, 4]); L('C', [20, 10]);
  parts.push({ id: 'G1', type: 'gnd', pins: [[12, 4]] });
  parts.push({ id: 'G3', type: 'gnd', pins: [[20, 4]] });
  parts.push({ id: 'R3', type: 'res', pins: [[20, 20], [20, 14]], p: { r: 5 } });
  L('C', [20, 20]); L('C', [24, 20]);
  parts.push({ id: 'G5', type: 'gnd', pins: [[20, 14]] });
  if (fixed) {
    parts.push({ id: 'R4', type: 'res', pins: [[16, 20], [16, 14]], p: { r: 1e3 } });
    L('D', [16, 20]); L('D', [24, 20]);
    parts.push({ id: 'G6', type: 'gnd', pins: [[16, 14]] });
  }
  return { bsc: 1, name: 'ind_matrix floating-winding bench', sim: { dt: 5e-6 }, parts, wires: [], labels, probes: [] };
}

// ---- helper: run the JS engine, snapshot the Rust-named signals (V(net) and I(part) / I(part.pin))
function loadJs(doc) {
  const e = new JsEngine();
  const load = e.load(structuredClone(doc));
  assert.deepEqual(load.filter(x => x.severity === 'error' || x.code === 'E_MODEL'), [], `JS load of ${doc.name}: ${JSON.stringify(load.map(x => [x.code, x.message]))}`);
  e.setDt(doc.sim.dt);
  return e;
}
function snap(e, doc) {
  const f = e.frame();
  const out = {};
  for (const name of new Set(doc.labels.map(l => l.name))) {
    const at = doc.labels.find(l => l.name === name).at;
    out[`V(${name})`] = f.nodeV[e.topo.netOf.get(at.join(','))] ?? 0;
  }
  doc.parts.forEach((p, i) => {
    if (p.type === 'gnd') return;
    if (p.type === 'ind_matrix') {
      for (let k = 0; k < p.pins.length / 2; k++) { out[`I(${p.id}.w${k}a)`] = f.pinI[i][2 * k]; out[`I(${p.id}.w${k}b)`] = f.pinI[i][2 * k + 1]; }
    } else out[`I(${p.id})`] = f.pinI[i][0];
  });
  return out;
}
function run(doc, stop) {
  const e = loadJs(doc);
  const rows = [[e.frame().t, snap(e, doc)]];
  e.onStep = () => rows.push([e.frame().t, snap(e, doc)]);
  const rep = e.advance(stop, 60000);
  assert.ok(!rep.halted, `JS halted: ${JSON.stringify(rep.diags)}`);
  e.onStep = null;
  return { e, rows, rep };
}
function interp(rows, t, label) {
  let lo = 0, hi = rows.length - 1;
  if (t <= rows[0][0]) return rows[0][1][label];
  if (t >= rows[hi][0]) return rows[hi][1][label];
  while (hi - lo > 1) { const m = (lo + hi) >> 1; if (rows[m][0] <= t) lo = m; else hi = m; }
  const [t0, a] = rows[lo], [t1, b] = rows[hi];
  return t1 === t0 ? b[label] : a[label] + (b[label] - a[label]) * (t - t0) / (t1 - t0);
}
/** compare at the embedded Rust rows: within 0.1 % of every value at least 0.1 mV / 0.1 mA, else within 1 uV / 1 uA.
 *  Returns the worst relative error among the values that had one. */
function assertRef(rows, refRows, names, where = '') {
  let worst = 0, at = '';
  for (const [t, vals] of refRows) {
    names.forEach((nm, k) => {
      const ref = vals[k], js = interp(rows, t, nm), d = Math.abs(js - ref);
      if (Math.abs(ref) >= 1e-4) {
        const r = d / Math.abs(ref);
        if (r > worst) { worst = r; at = `${nm} at t=${t} (ref ${ref}, js ${js})`; }
        assert.ok(r <= 1e-3, `${where} ${nm} at t=${t}: js ${js} vs Rust ${ref}, ${(r * 100).toExponential(3)} %`);
      } else assert.ok(d <= 1e-6, `${where} ${nm} at t=${t}: js ${js} vs Rust ${ref}, difference ${d.toExponential(3)}`);
    });
  }
  return { worst, at };
}

// ---- Rust references: bspice op / bspice tran on the same circuits (threew.bsc, twow-short.bsc, twow-open.bsc, twow-ramp.bsc)
const OP3 = { net_names: ["0","VIN","VIN2","A","B","C"], node_v: [0,0.5,1,0.0192307692307693,0.0384615384615386,0], part_ids: ["V1","G0","R1","U1","G1","G2","G3","V2","G4","R2","R3","G5"], pin_i: [[-0.09615384615384615,0.09615384615384615],[0],[0.09615384615384615,-0.09615384615384615],[0.09615384615384615,-0.09615384615384615,0.1923076923076923,-0.1923076923076923,0,0],[0],[0],[0],[-0.1923076923076923,0.1923076923076923],[0],[0.1923076923076923,-0.1923076923076923],[0,0],[0]] };
const T3 = [[0.0002514,[0.9999806557001092,1,0.4652920289830695,0.06177378537528533,0.008072006472973955,0.10693772534340795,-0.10693772534340795,0.18764524292494295,-0.18764524292494295,-0.0016144012945947912,0.0016144012945947912,0.10693772534340792,0.18764524292494295,0.001614401294594791,-0.10693772534340795,-0.18764524292494295]],[0.0005014,[0.49560182700556765,1,-0.07780947306323636,0.07553944821715397,0.013722819102514255,0.1146822600137608,-0.1146822600137608,0.18489211035656922,-0.18489211035656922,-0.002744563820502851,0.002744563820502851,0.1146822600137608,0.18489211035656922,0.0027445638205028508,-0.1146822600137608,-0.18489211035656922]],[0.0010014,[0.5043981729944359,1,0.05697549486012546,0.01810436836665527,-0.0057892337459509845,0.0894845356268621,-0.0894845356268621,0.19637912632666896,-0.19637912632666896,0.001157846749190197,-0.001157846749190197,0.0894845356268621,0.19637912632666893,-0.001157846749190197,-0.0894845356268621,-0.19637912632666896]],[0.0020014,[0.5043981729944376,1,0.06965341070788021,0.012152861808983062,-0.008402144390371964,0.08694895245731148,-0.08694895245731148,0.1975694276382034,-0.1975694276382034,0.0016804288780743928,-0.0016804288780743928,0.08694895245731146,0.1975694276382034,-0.0016804288780743928,-0.08694895245731148,-0.1975694276382034]],[0.0030014,[0.5043981729943086,1,0.07476131205413739,0.010829628663518026,-0.009385995990136288,0.08592737218803424,-0.08592737218803424,0.1978340742672964,-0.1978340742672964,0.0018771991980272578,-0.0018771991980272578,0.08592737218803423,0.1978340742672964,-0.0018771991980272578,-0.08592737218803424,-0.1978340742672964]],[0.0040014,[0.5043981729941823,1,0.07701503754653172,0.010896677531841148,-0.009629427863568555,0.08547662708953013,-0.08547662708953013,0.19782066449363178,-0.19782066449363178,0.001925885572713711,-0.001925885572713711,0.08547662708953012,0.19782066449363178,-0.0019258855727137109,-0.08547662708953013,-0.19782066449363178]],[0.005,[0.4999999999999994,1,0.0738151578709996,0.011256618394823309,-0.009586660819547656,0.08523696842579996,-0.08523696842579996,0.19774867632103535,-0.19774867632103535,0.0019173321639095312,-0.0019173321639095312,0.08523696842579995,0.19774867632103535,-0.0019173321639095312,-0.08523696842579996,-0.19774867632103535]]];
const T2S = [[0.004998648,[0.968430421839722,0.6088677495609227,0.03595626722787993,-0.03595626722787993,-0.01438250689101114,0.01438250689101114,0.03595626722787994,-0.03595626722787993]],[0.009998648,[0.4795367024000132,-0.19898711384934328,0.06785238162493566,-0.06785238162493566,-0.027140952649542947,0.027140952649542947,0.06785238162493565,-0.06785238162493566]],[0.01499865,[-0.7328380956869489,-0.7066289019073648,-0.0026209193779584,0.0026209193779584,0.0010483677517973684,-0.0010483677517973684,-0.0026209193779584083,0.002620919377958395]],[0.02,[-0.8375280400421402,-0.14557633405789283,-0.06919517059842474,0.06919517059842474,0.027678068239781976,-0.027678068239781976,-0.06919517059842474,0.06919517059842474]]];
const T2O = [[0.004998648,[0.968430069047197,0.9346205803157804,1.4953929285000775,0.0033809488731416457,-0.0033809488731416457,0,0,0.0033809488731416535,-0.003380948873141651]],[0.009998648,[0.47953794428539925,0.14484950044335615,0.23175920065639843,0.03346884438420431,-0.03346884438420431,0,0,0.03346884438420431,-0.03346884438420431]],[0.01499865,[-0.7328371327666362,-0.8656004344696394,-1.384960695172424,0.013276330170300311,-0.013276330170300311,0,0,0.013276330170300322,-0.013276330170300318]],[0.02,[-0.8375280400421402,-0.5673104153184002,-0.9076966644668119,-0.027021762472374002,0.027021762472374002,0,0,-0.027021762472374,0.027021762472374006]]];
const TR = [[0.00004945901,[0.49459005852800014,0.48255841580367487,0.7720934652839482,0.0012031642724325271,-0.0012031642724325271,0,0,0.0012031642724325275,-0.0012031642724325275]],[0.0001,[1,0.9516261087632685,1.5226017740134523,0.0048373891236731525,-0.0048373891236731525,0,0,0.0048373891236731525,-0.0048373891236731525]],[0.000201,[1,0.8602062634355095,1.3763300214743026,0.013979373656449046,-0.013979373656449046,0,0,0.013979373656449046,-0.013979373656449051]],[0.0005,[1,0.6378939854145756,1.0206303766044584,0.03621060145854244,-0.03621060145854244,0,0,0.036210601458542435,-0.036210601458542435]]];
const S3 = ["V(VIN)","V(VIN2)","V(A)","V(B)","V(C)","I(U1.w0a)","I(U1.w0b)","I(U1.w1a)","I(U1.w1b)","I(U1.w2a)","I(U1.w2b)","I(R1)","I(R2)","I(R3)","I(V1)","I(V2)"];
const S2S = ["V(VIN)","V(A)","I(U1.w0a)","I(U1.w0b)","I(U1.w1a)","I(U1.w1b)","I(R1)","I(V1)"];
const S2 = ["V(VIN)","V(A)","V(B)","I(U1.w0a)","I(U1.w0b)","I(U1.w1a)","I(U1.w1b)","I(R1)","I(V1)"];

test('the matrix parser takes numbers and spiced text and refuses bad matrices with the Rust words', () => {
  const r = indMatrixModel({ l: L2 });
  assert.equal(r.err, undefined);
  assert.equal(r.m.n, 2);
  assert.deepEqual(r.m.l, L2.flat());
  assert.equal(r.m.r, IND_MATRIX_R_MIN);
  assert.equal(IND_MATRIX_R_MIN, 1e-9);
  assert.equal(IND_MATRIX_MAX_WINDINGS, 256);
  // SPICE text: the number, one scale letter, the rest ignored; n and r read the same way; n defaults to the rows of l
  const s = indMatrixModel({ l: [['10m', '16mH'], ['16m', '40m']], n: '2', r: '0.5' });
  assert.equal(s.err, undefined);
  assert.deepEqual(s.m.l, [0.01, 0.016, 0.016, 0.04]);
  assert.equal(s.m.n, 2);
  assert.equal(s.m.r, 0.5);
  assert.equal(indMatrixModel({ l: L2, r: 0 }).m.r, IND_MATRIX_R_MIN, 'r = 0 takes the nano-ohm floor');
  assert.equal(indMatrixModel({ l: L2, r: -1 }).err, 'r must be a number of 0 or more');
  assert.equal(indMatrixModel({ l: L2, r: 'x' }).err, 'r must be a number of 0 or more');
  assert.equal(indMatrixModel({ l: L2, r: 'inf' }).err, 'r must be a number of 0 or more');
  assert.equal(indMatrixModel({}).err, 'the inductance matrix l is missing');
  assert.equal(indMatrixModel({ l: 5 }).err, 'l must be a list of rows of numbers');
  assert.equal(indMatrixModel({ l: [[1e-3, 2e-3], 3] }).err, 'l must be a list of rows of numbers');
  assert.equal(indMatrixModel({ l: [] }).err, 'l is empty');
  assert.equal(indMatrixModel({ l: [[1e-3, 0.5e-3], [0.5e-3]] }).err, 'row 2 of l has 1 values for 2 windings');
  assert.equal(indMatrixModel({ l: [[1e-3, 'x'], [0.5e-3, 1e-3]] }).err, 'l[1,2] is not a number');
  assert.equal(indMatrixModel({ l: [[1e-3, 'inf'], [0.5e-3, 1e-3]] }).err, 'l[1,2] is not finite');
  assert.equal(indMatrixModel({ l: [[1e-3, 0.5e-3], [0.4e-3, 1e-3]] }).err, 'l is not symmetric: l[1,2] = 0.0005 but l[2,1] = 0.0004');
  assert.equal(indMatrixModel({ l: [[10e-3, 6e-3, 0], [6e-3, 12e-3, 0], [0, 0, 0]] }).err, 'l[3,3] = 0 must be above 0');
  assert.equal(indMatrixModel({ l: [[1e-3, 2e-3], [2e-3, 1e-3]] }).err, 'l[1,2] = 0.002 is larger than sqrt(l[1,1] l[2,2])');
  assert.equal(indMatrixModel({ l: L2, n: 3 }).err, 'n = 3 but l has 2 rows');
  assert.equal(indMatrixModel({ l: L2, n: 'x' }).err, 'n is not a number');
  const big = Array.from({ length: 257 }, (_, i) => Array.from({ length: 257 }, (_, j) => (i === j ? 1e-3 : 0)));
  assert.equal(indMatrixModel({ l: big }).err, 'l has 257 windings, the limit is 256');
  // an off-diagonal at exactly the geometric mean is parsed; the Cholesky check is what calls it non-physical
  assert.equal(indMatrixModel({ l: [[1e-3, 1e-3], [1e-3, 1e-3]] }).err, undefined);
});

test('the positive-definite check agrees with the Rust Cholesky pivots', () => {
  // the two matrices of ind_matrix.rs's own test
  const bad = [1, 0.9, 0.9, 0.9, 1, -0.9, 0.9, -0.9, 1];
  assert.equal(matrixIsPositiveDefinite(bad, 3), false);
  const [pivot, ok] = cholesky(bad, 3);
  assert.equal(ok, false);
  assert.ok(pivot < 0, `the first pivot not above zero, got ${pivot}`);
  const pd = [1, 0.5, 0.2, 0.5, 1, 0.3, 0.2, 0.3, 1];
  const [minPivot, pdOk] = cholesky(pd, 3);
  assert.equal(pdOk, true);
  assert.ok(Math.abs(minPivot - 0.75) < 1e-12, `smallest pivot ${minPivot}`);
  // the 3-winding bench matrix from unequal K values is positive definite: L_ij = k_ij sqrt(L_i L_j)
  assert.equal(matrixIsPositiveDefinite(L3.flat(), 3), true);
  // k = 1 exactly: singular, the catalogue calls it non-PD
  assert.equal(matrixIsPositiveDefinite([1e-3, 1e-3, 1e-3, 1e-3], 2), false);
  // a negative mutual term is still physical when |M| < sqrt(L1 L2)
  assert.equal(matrixIsPositiveDefinite([10e-3, -16e-3, -16e-3, 40e-3], 2), true);
});

test('a bad matrix is E_PARAM and the wrong pin count is E_MODEL, in the Rust words', () => {
  const bad = threeWinding();
  bad.parts.find(p => p.id === 'U1').p.l = [[10e-3, 6e-3, 0], [6e-3, 12e-3, 0], [0, 0, 0]];
  let e = new JsEngine();
  let diags = e.load(bad);
  let err = diags.find(d => d.severity === 'error');
  assert.equal(err.code, 'E_PARAM');
  assert.equal(err.message, 'U1 (ind_matrix): l[3,3] = 0 must be above 0.');
  assert.equal(err.fix, 'Fix the inductance matrix of U1: l is a list of n rows of n numbers (H), symmetric, positive diagonal.');
  assert.ok(err.parts.includes('U1'));
  assert.equal(e.ok, false);
  // the pin count comes after the matrix and r checks
  const pins = threeWinding();
  const u = pins.parts.find(p => p.id === 'U1');
  u.pins = u.pins.slice(0, 4);
  e = new JsEngine();
  diags = e.load(pins);
  err = diags.find(d => d.severity === 'error');
  assert.equal(err.code, 'E_MODEL');
  assert.equal(err.message, 'U1 has 4 pins, but its inductance matrix needs 6.');
  assert.equal(err.fix, 'Change the windings of U1 back, or re-place it from the library.');
  assert.ok(err.parts.includes('U1'));
  assert.equal(e.ok, false);
});

test('DC current flows through the nano-ohm winding floor and an open winding carries none', () => {
  // the bench of ind_matrix.rs: 1 V through 10 ohm into winding 0, winding 1 open
  let e = loadJs(dcFloorDoc());
  let f = e.frame();
  let u = dcFloorDoc().parts.findIndex(p => p.id === 'U1');
  assert.ok(Math.abs(f.pinI[u][0] - 0.1) < 1e-9, `pin 0 current ${f.pinI[u][0]}`);
  assert.ok(Math.abs(f.pinI[u][1] + 0.1) < 1e-9, `pin 1 current ${f.pinI[u][1]}`);
  assert.ok(Math.abs(f.pinI[u][2]) < 1e-12 && Math.abs(f.pinI[u][3]) < 1e-12, `open winding current ${f.pinI[u].slice(2)}`);
  assert.ok(Array.from(f.nodeV).every(Number.isFinite), 'every node voltage finite');
  // r = 0.5 ohm: the DC current follows 1 V / (10 + 0.5) ohm (the winding floor is far below the resolution of 0.1 %)
  e = loadJs(dcFloorDoc(0.5));
  f = e.frame();
  u = dcFloorDoc(0.5).parts.findIndex(p => p.id === 'U1');
  assert.ok(Math.abs(f.pinI[u][0] - 1 / 10.5) < 1e-9, `with r = 0.5: ${f.pinI[u][0]}`);
  assert.ok(Math.abs(f.pinI[u][2]) < 1e-12, `open winding current with r = 0.5: ${f.pinI[u][2]}`);
});

test('the three-winding operating point matches the Rust engine on every node voltage and pin current', () => {
  const doc = threeWinding();
  const e0 = loadJs(doc);
  const f = e0.frame();
  for (const [k, name] of OP3.net_names.entries()) {
    const js = name === '0' ? 0 : f.nodeV[e0.topo.netOf.get(doc.labels.find(l => l.name === name).at.join(','))];
    const ref = OP3.node_v[k];
    if (Math.abs(ref) >= 1e-4) assert.ok(Math.abs(js - ref) <= 1e-3 * Math.abs(ref), `V(${name}): js ${js} vs Rust ${ref}`);
    else assert.ok(Math.abs(js - ref) <= 1e-6, `V(${name}): js ${js} vs Rust ${ref}`);
  }
  for (const [k, id] of OP3.part_ids.entries()) {
    const pi = doc.parts.findIndex(p => p.id === id);
    OP3.pin_i[k].forEach((ref, j) => {
      const js = f.pinI[pi][j];
      if (Math.abs(ref) >= 1e-4) assert.ok(Math.abs(js - ref) <= 1e-3 * Math.abs(ref), `I(${id}[${j}]): js ${js} vs Rust ${ref}`);
      else assert.ok(Math.abs(js - ref) <= 1e-6, `I(${id}[${j}]): js ${js} vs Rust ${ref}`);
    });
  }
  // closed form at DC: the two driven windings see R + r; the third loop has no source
  const u = doc.parts.findIndex(p => p.id === 'U1');
  assert.ok(Math.abs(f.pinI[u][0] - 0.5 / 5.2) < 1e-9, `winding 0: 0.5 V / (5 + 0.2) ohm, got ${f.pinI[u][0]}`);
  assert.ok(Math.abs(f.pinI[u][2] - 1 / 5.2) < 1e-9, `winding 1: 1 V / (5 + 0.2) ohm, got ${f.pinI[u][2]}`);
  assert.ok(Math.abs(f.pinI[u][4]) < 1e-9 && Math.abs(f.pinI[u][5]) < 1e-9, `winding 2 DC current ${f.pinI[u].slice(4)}`);
});

test('the three-winding transient follows the Rust engine within 0.1 % at every node and winding pin', () => {
  const doc = threeWinding();
  const { rows } = run(doc, 5e-3);
  assert.ok(rows.length > 100, `JS took ${rows.length - 1} steps`);
  const w = assertRef(rows, T3, S3, 'three-winding transient');
  assert.ok(w.worst <= 1e-3, `worst relative error ${w.worst * 100} % at ${w.at}`);
  // the mutual terms drive winding 2: with the off-diagonals zero the same wiring leaves winding 2 at rest
  const diag = { ...doc, parts: doc.parts.map(p => (p.id === 'U1' ? { ...p, p: { ...p.p, l: [[10e-3, 0, 0], [0, 12e-3, 0], [0, 0, 8e-3]] } } : p)) };
  const { rows: rowsDiag } = run(diag, 5e-3);
  const t = T3[1][0]; // 0.5014 ms: the coupled winding 2 carries -2.74 mA
  const coupled = interp(rows, t, 'I(U1.w2a)'), uncoupled = interp(rowsDiag, t, 'I(U1.w2a)');
  assert.ok(Math.abs(coupled) > 1e-3, `winding 2 current with coupling ${coupled} A`);
  assert.ok(Math.abs(coupled) > 100 * Math.abs(uncoupled), `winding 2 current with coupling ${coupled} A, without ${uncoupled} A`);
});

test('the two-winding coupled inductor follows the shorted and open secondary at 442 Hz', () => {
  const short = run(twoWinding(true), 20e-3), open = run(twoWinding(false), 20e-3);
  assertRef(short.rows, T2S, S2S, 'shorted secondary');
  assertRef(open.rows, T2O, S2, 'open secondary');
  const peak = (rows, label, t0) => Math.max(...rows.filter(r => r[0] >= t0).map(r => Math.abs(r[1][label])));
  // steady state in the last cycle: shorted, L_eff = L1 (1 - k^2) = 3.6 mH and w L = 10 ohm -> |V(A)| = 0.70711;
  // open, L1 = 10 mH, w L = 27.78 ohm -> |V(A)| = 0.9409
  const vShort = peak(short.rows, 'V(A)', 18e-3), vOpen = peak(open.rows, 'V(A)', 18e-3);
  assert.ok(Math.abs(vShort - 0.70711) < 0.002, `|V(A)| shorted ${vShort}`);
  assert.ok(Math.abs(vOpen - 0.9409) < 0.002, `|V(A)| open ${vOpen}`);
  // the shorted secondary current is -(M / L2) i0 = -0.4 i0; the open one carries none
  const t = T2S[0][0];
  const ratio = interp(short.rows, t, 'I(U1.w1a)') / interp(short.rows, t, 'I(U1.w0a)');
  assert.ok(Math.abs(ratio + 0.4) < 4e-3, `shorted secondary current ratio ${ratio}`);
  assert.ok(peak(open.rows, 'I(U1.w1a)', 0) < 1e-9, `open secondary current ${peak(open.rows, 'I(U1.w1a)', 0)}`);
  // open secondary: v(B) = M di0/dt, peak 1.5054 V at 442.1 Hz (w M |i0|)
  assert.ok(Math.abs(peak(open.rows, 'V(B)', 18e-3) - 1.5054) < 0.004, `open |V(B)| ${peak(open.rows, 'V(B)', 18e-3)}`);
});

test('a ramp on the primary induces M di/dt on the open secondary and the sign follows the mutual term', () => {
  const doc = rampDoc();
  const { rows } = run(doc, 500e-6);
  assertRef(rows, TR, S2, 'ramp');
  // closed form during the ramp (a = 1 V / 100 us, tau = L1 / R1 = 1 ms): v(B) = M (a / R1) (1 - e^(-t/tau))
  const a = 1 / 100e-6, tau = 10e-3 / 10, vB = t => 16e-3 * (a / 10) * (1 - Math.exp(-t / tau));
  for (const t of [50e-6, 100e-6]) {
    const js = interp(rows, t, 'V(B)');
    assert.ok(Math.abs(js - vB(t)) < 5e-3 * vB(t), `V(B) at ${t * 1e6} us: ${js} vs closed form ${vB(t)}`);
  }
  assert.ok(interp(rows, 50e-6, 'V(B)') > 0, 'positive M and rising current: v(B) positive');
  // a negative mutual term (still positive definite: L1 L2 - M^2 = 400 - 256 > 0) gives the opposite induced voltage
  const { rows: rowsNeg } = run(rampDoc([[10e-3, -16e-3], [-16e-3, 40e-3]]), 500e-6);
  for (const t of [TR[0][0], 100e-6, 200e-6, 500e-6]) {
    const p = interp(rows, t, 'V(B)'), q = interp(rowsNeg, t, 'V(B)');
    assert.ok(Math.abs(p + q) <= 1e-3 * Math.abs(p) + 1e-9, `V(B) at ${t * 1e6} us: +M ${p}, -M ${q}`);
  }
  for (const [, v] of rows) assert.ok(Math.abs(v['I(U1.w1a)']) < 1e-9, `open winding current ${v['I(U1.w1a)']}`);
});

test('a live edit of r or l is applied in place, and a bad edit is refused with the running model kept', () => {
  const doc = rampDoc();
  const e = loadJs(doc);
  const u = doc.parts.findIndex(p => p.id === 'U1');
  const vb = () => e.frame().nodeV[e.topo.netOf.get('16,10')];
  e.advance(100e-6, 60000);
  assert.ok(Math.abs(vb() - 1.5226017740134523) < 2e-3, `v(B) at 100 us before the edit: ${vb()}`);
  const i100 = e.frame().pinI[u][0];
  // r: 0 -> 20 ohm (with R1 = 10 ohm, total 30 ohm; tau = L1 / 30): i(t) = 1/30 + (i(100 us) - 1/30) e^(-(t - 100 us)/tau)
  assert.equal(e.setParam('U1', 'r', 20), null);
  e.advance(400e-6, 60000);
  const f = e.frame(), t = f.t, tau = 10e-3 / 30;
  const iClosed = 1 / 30 + (i100 - 1 / 30) * Math.exp(-(t - 100e-6) / tau);
  assert.ok(Math.abs(f.pinI[u][0] - iClosed) < 1e-3 * iClosed, `i0 at ${t}: ${f.pinI[u][0]} vs closed form ${iClosed}`);
  const vbClosed = 16e-3 * (1 - 30 * f.pinI[u][0]) / 10e-3;
  assert.ok(Math.abs(vb() - vbClosed) < 2e-3 * Math.abs(vbClosed), `v(B) after the r edit: ${vb()} vs ${vbClosed}`);
  // l: drop the mutual term to zero in place: the open secondary's induced voltage becomes zero at once
  assert.equal(e.setParam('U1', 'l', [[10e-3, 0], [0, 40e-3]]), null);
  e.advance(40e-6, 60000);
  assert.ok(Math.abs(vb()) < 1e-6, `v(B) with l made diagonal: ${vb()}`);
  // bad edits: refused, and the running diagonal model keeps going (no open part, v(B) stays zero). A rejected edit
  // leaves its value in e.doc until a valid one is set, as for every part: put the diagonal matrix back each time.
  const diagL = [[10e-3, 0], [0, 40e-3]];
  let d = e.setParam('U1', 'l', [[10e-3, 30e-3], [30e-3, 40e-3]]);
  assert.equal(d.code, 'E_PARAM');
  assert.equal(d.message, 'U1 (ind_matrix): l[1,2] = 0.03 is larger than sqrt(l[1,1] l[2,2]).');
  assert.ok(!e.advance(40e-6, 60000).halted, 'the engine keeps running');
  assert.ok(Math.abs(vb()) < 1e-6, `v(B) after a refused matrix edit: ${vb()}`);
  assert.equal(e.setParam('U1', 'l', diagL), null);
  assert.ok(!e.advance(20e-6, 60000).halted, 'the engine keeps running');
  d = e.setParam('U1', 'l', L3);
  assert.equal(d.code, 'E_MODEL');
  assert.equal(d.message, 'U1 has 4 pins, but its inductance matrix needs 6.');
  assert.ok(!e.advance(40e-6, 60000).halted, 'the engine keeps running');
  assert.ok(Math.abs(vb()) < 1e-6, `v(B) after a refused winding-count edit: ${vb()}`);
  assert.equal(e.setParam('U1', 'l', diagL), null);
  assert.ok(!e.advance(20e-6, 60000).halted, 'the engine keeps running');
  d = e.setParam('U1', 'r', -1);
  assert.equal(d.code, 'E_PARAM');
  assert.equal(d.message, 'U1 (ind_matrix): r must be a number of 0 or more.');
  assert.equal(e.setParam('U1', 'r', 20), null);
  assert.ok(!e.advance(20e-6, 60000).halted, 'the engine keeps running');
  d = e.setParam('U1', 'n', 3);
  assert.equal(d.code, 'E_PARAM');
  assert.equal(d.message, 'U1 (ind_matrix): n = 3 but l has 2 rows.');
  assert.equal(e.setParam('U1', 'n', 2), null);
  assert.ok(!e.advance(20e-6, 60000).halted, 'the engine keeps running');
  assert.ok(Math.abs(vb()) < 1e-6, `v(B) after refused r / n edits: ${vb()}`);
  // putting a valid mutual term back couples the windings again
  assert.equal(e.setParam('U1', 'l', L2), null);
  e.advance(200e-6, 60000);
  assert.ok(Math.abs(vb()) > 0.05, `v(B) with the mutual term restored: ${vb()}`);
});

test('each winding is its own DC path and a winding with no path to ground is reported', () => {
  assert.deepEqual(dcGroups({ type: 'ind_matrix', pins: [[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]], p: { l: L3 } }), [[0, 1], [2, 3], [4, 5]]);
  // winding 1's two pins joined only to each other: no DC path to ground, and the Rust check reports it against U1
  let e = new JsEngine();
  let diags = e.load(floatingDoc());
  const fl = diags.find(x => x.code === 'E_FLOATING_NET');
  assert.ok(fl, `E_FLOATING_NET expected, got ${JSON.stringify(diags.map(x => x.code))}`);
  assert.ok(fl.message.includes('has no DC path to ground'), fl.message);
  assert.ok(fl.parts.includes('U1'), `parts ${fl.parts}`);
  assert.equal(e.ok, false);
  // a 1 kohm resistor from that winding to ground gives the DC path: the error goes away and the operating point solves
  e = new JsEngine();
  diags = e.load(floatingDoc(true));
  assert.deepEqual(diags.filter(x => x.code === 'E_FLOATING_NET'), []);
  assert.equal(e.ok, true);
  const f = e.frame();
  assert.ok(Array.from(f.nodeV).every(Number.isFinite), 'operating point finite with D grounded');
  assert.ok(Math.abs(f.nodeV[e.topo.netOf.get('16,20')]) < 1e-6, 'no DC current through the 1 kohm resistor on the shorted winding');
});
