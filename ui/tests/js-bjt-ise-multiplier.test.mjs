// AT1: the JS fallback BJT took ISE / ISC as amperes always. bs-engine bjt.rs (leak_be / leak_bc), ngspice-47 and PSpice
// read a value above 1e-4 as a multiplier of IS (the SPICE2 C2 / C4 coefficients: the PSpice Reference Guide, "ISE (C2) and
// ISC (C4) can be set to be greater than one"; ngspice-47 gives the same base current for ISE=10.9 and ISE=10.9*IS). The
// catalog's SDT13305 card (`C2=10.9 C4=86.5`, live parameters ise 10.9, isc 86.5) ran 4.7 A of collector current at
// IB = 100 uA in JS, 1.238 mA in WASM, native and ngspice.
// Run: node --test ui/tests/js-bjt-ise-multiplier.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}

// the live parameters of the catalog's SDT13305 (funet genmodel, `.MODEL SDT13305 NPN( BF=27.56 C2=10.9 NE=1.346 IK=9.78A
// IS=1.43PA ...)`) as bs-models maps them
const SDT = { bf: 27.56, br: 7.15, cjc: 2.1e-9, cje: 8e-9, ikf: 9.78, ikr: 3.52, is: 1.43e-12, isc: 86.5, ise: 10.9, nc: 1.27, ne: 1.346, rb: 0.09, rc: 0.03, re: 0.03, vaf: 28, var: 127 };
/** 5 V through 1 ohm into the collector, 100 uA into the base: V(C) = 5 - IC. */
const doc = (p) => ({
  bsc: 1, name: 'ise', wires: [[0, 12, 8, 12], [2, 12, 0, 12]], labels: [{ name: 'C', at: [8, 0] }], probes: [],
  parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 12]], p: { v: 5 } },
    { id: 'R1', type: 'res', pins: [[0, 0], [8, 0]], p: { r: 1 } },
    { id: 'Q1', type: 'npn', pins: [[8, 0], [4, 6], [8, 12]], p },
    { id: 'I1', type: 'idc', pins: [[4, 6], [2, 12]], p: { i: 1e-4 } },
    { id: 'G1', type: 'gnd', pins: [[0, 12]] },
  ],
});
const jsV = (d) => { const e = new JsEngine(); e.load(d); const f = e.frame(); return f.nodeV[f.netOfPoint.get('8,0')]; };

test('ISE / ISC above 1e-4 multiply IS in the JS BJT', () => {
  const ic = 5 - jsV(doc(SDT));
  const icAbs = 5 - jsV(doc({ ...SDT, ise: 10.9 * 1.43e-12, isc: 86.5 * 1.43e-12 }));
  assert.ok(Math.abs(ic - icAbs) <= 1e-12 + 1e-9 * icAbs, `JS IC ${ic} A with ISE=10.9, ${icAbs} A with ISE=10.9*IS`);
  assert.ok(ic > 1.2e-3 && ic < 1.3e-3, `JS IC ${ic} A (ngspice 1.238 mA; 4.7 A before)`);
  // below the threshold ISE stays an absolute current
  const small = 5 - jsV(doc({ ...SDT, ise: 5e-5, isc: 0 }));
  const smaller = 5 - jsV(doc({ ...SDT, ise: 5e-5 * (1 + 1e-9), isc: 0 }));
  assert.ok(Math.abs(small - smaller) < 1e-9, 'an absolute ISE');
});

test('JS = WASM on the SDT13305 card', { skip: wasm ? false : 'no WASM package' }, () => {
  const d = doc(SDT);
  const w = new wasm.Engine(JSON.stringify(d));
  const wf = w.frame();
  const vw = wf.nodeV[wf.netOfPoint.get ? wf.netOfPoint.get('8,0') : wf.netOfPoint['8,0']];
  const vj = jsV(d);
  assert.ok(Math.abs(vj - vw) < 1e-9, `V(C) JS ${vj} V, WASM ${vw} V`);
});

// V4 (AT1's leftover): bjt.rs reads ISE / ISC under their SPICE2 names C2 / C4 too (r.or(&["ise", "c2"]), r.or(&["isc", "c4"])):
// a hand-written part with c2= / c4= (as the vendor card writes them) ran with ISE = ISC = 0 in JS: 1.3 mA of collector current
// at IB = 100 uA became the plain BF x IB of a card without base leakage.
test('C2 / C4 are ISE / ISC in the JS BJT, as in bjt.rs', () => {
  const { ise, isc, ...rest } = SDT;
  const named = 5 - jsV(doc(SDT));
  const spice2 = 5 - jsV(doc({ ...rest, c2: ise, c4: isc }));
  const text = 5 - jsV(doc({ ...rest, c2: '10.9', c4: '86.5' }));
  const none = 5 - jsV(doc(rest));
  assert.ok(Math.abs(spice2 - named) <= 1e-12 + 1e-9 * named, `C2/C4 ${spice2} A, ISE/ISC ${named} A`);
  assert.ok(Math.abs(text - named) <= 1e-12 + 1e-9 * named, `C2/C4 as text ${text} A`);
  assert.ok(Math.abs(none - named) > 1e-5, `without ISE the current differs: ${none} vs ${named}`);
  // ise wins when both are set (the first key bjt.rs finds)
  const both = 5 - jsV(doc({ ...SDT, c2: 0, c4: 0 }));
  assert.ok(Math.abs(both - named) <= 1e-12 + 1e-9 * named, `ISE set beside C2: ${both}`);
});
