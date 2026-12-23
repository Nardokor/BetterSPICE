// Isolating parts have two grounds (0.7.1): the isolated DC/DC (reg kind iso: IN, OUT, GND1, GND2) and the isolated gate
// driver (gatedrv isolated: IN, VDD1, GND1, OUT, GND2, VDD2). New parts get the two-ground symbol; a file's older form (a
// 3-pin iso, a 4-pin isolated driver) keeps its drawn symbol and its one ground; the JS engine references the output to
// GND2 and joins the grounds only through r_iso in parallel with c_iso (crates/bs-engine/tests/iso_parts.rs has the same
// numbers). Run: node --test ui/tests/iso-two-grounds.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp, emptyDoc, partOrient } = await vite.ssrLoadModule('/src/editor/docops.ts');
const { partGeom } = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { CATALOG } = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const add = (d, part) => applyOp(d, { op: 'add', part }).doc;
const start = () => (typeof emptyDoc === 'function' ? emptyDoc() : { bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });

test('a new isolated DC/DC has IN, GND1 on the left and OUT, GND2 on the right', () => {
  const d = add(start(), { type: 'reg', id: 'U1', variant: 'iso', at: [10, 10] });
  const u = d.parts.find(p => p.id === 'U1');
  assert.equal(u.p.kind, 'iso');
  assert.deepEqual(CATALOG.reg.pinNames('iso', u.p), ['IN', 'OUT', 'GND1', 'GND2']);
  assert.deepEqual(u.pins, [[6, 9], [14, 9], [6, 11], [14, 11]]);
  assert.equal(partGeom(u, 0).fallback, false);
});

test('a 3-pin iso from an older file keeps its symbol, and a kind change gives the 4-pin form', () => {
  const old = { id: 'U1', type: 'reg', pins: [[6, 2], [14, 2], [10, 5]], p: { kind: 'iso', vset: 5 } };
  const d = { bsc: 1, name: 't', parts: [old], wires: [], labels: [], probes: [] };
  assert.ok(partOrient(old), 'the 3-pin iso fits its old symbol');
  assert.equal(partGeom(old, 0).fallback, false);
  // a value edit keeps the pins (and the file's one-ground behaviour)
  const v = applyOp(d, { op: 'set', id: 'U1', key: 'vset', value: 12 }).doc.parts[0];
  assert.deepEqual(v.pins, old.pins);
  // the same file with variant iso stored (placed from the library in 0.7.0)
  const withV = { ...old, variant: 'iso' };
  assert.ok(partOrient(withV));
  assert.deepEqual(applyOp({ ...d, parts: [withV] }, { op: 'set', id: 'U1', key: 'vset', value: 12 }).doc.parts[0].pins, old.pins);
  // LDO -> iso in the Inspector: the part takes the two-ground form, centred where it was
  const ldo = { id: 'U2', type: 'reg', pins: [[6, 2], [14, 2], [10, 5]], p: { kind: 'ldo', vset: 5 } };
  const r = applyOp({ ...d, parts: [ldo] }, { op: 'set', id: 'U2', key: 'kind', value: 'iso' });
  assert.equal(r.doc.parts[0].pins.length, 4);
  assert.equal(partGeom(r.doc.parts[0], 0).fallback, false);
  // and back to the LDO: 3 pins again
  const back = applyOp(r.doc, { op: 'set', id: 'U2', key: 'kind', value: 'ldo' }).doc.parts[0];
  assert.equal(back.pins.length, 3);
});

test('the isolated gate driver has two supplies and two grounds, the older 4-pin one keeps the low layout', () => {
  const d = add(start(), { type: 'gatedrv', id: 'U1', variant: 'isolated', at: [0, 0] });
  const u = d.parts[0];
  assert.deepEqual(CATALOG.gatedrv.pinNames('isolated', u.p), ['IN', 'VDD1', 'GND1', 'OUT', 'GND2', 'VDD2']);
  assert.equal(u.pins.length, 6);
  assert.equal(partGeom(u, 0).fallback, false);
  const old = { id: 'U2', type: 'gatedrv', variant: 'isolated', pins: [[-4, 0], [0, -4], [0, 4], [4, 0]], p: {} };
  assert.ok(partOrient(old));
  assert.equal(partGeom(old, 0).fallback, false);
});

/** parts: [id, type, variant | null, params, [net names]]; net "0" gets a ground (as w2b-js-parity.test.mjs) */
function doc(parts) {
  const P = [], L = [];
  parts.forEach(([id, type, variant, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, ...(variant ? { variant } : {}), pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [] };
}
function run(d, t = 0.02, n = 4000) {
  const e = new JsEngine();
  const diags = e.load(d).filter(x => x.severity === 'error');
  assert.deepEqual(diags, []);
  e.advance(t, n);
  const f = e.frame();
  const v = Object.fromEntries(d.labels.map(l => [l.name, f.nodeV[f.netOfPoint.get(l.at.join(','))]]));
  return { f, v };
}

test('JS engine: the output is referenced to GND2 at 1 kV common mode, the barrier passes 1 uA', () => {
  const reg = { kind: 'iso', vset: 5, eff: 0.9, rout: 0.05, ilim: 100, iq: 1e-3, ripple: 0 };
  const d = doc([['VIN', 'vdc', null, { v: 12 }, ['IN', '0']], ['U1', 'reg', 'iso', reg, ['IN', 'OUT', '0', 'ISO']], ['RL', 'res', null, { r: 10 }, ['OUT', 'ISO']], ['VCM', 'vdc', null, { v: 1000 }, ['ISO', '0']]]);
  const { f, v } = run(d);
  assert.ok(Math.abs(v.OUT - v.ISO - 5 * 10 / 10.05) < 1e-6, `Vout - GND2 ${v.OUT - v.ISO}`);
  const k = d.parts.findIndex(p => p.id === 'U1');
  const [iin, iout, ig1, ig2] = f.pinI[k];
  assert.ok(Math.abs(ig1 + iin + 1e-6) < 1e-12, `GND1 ${ig1} input ${iin}`);
  assert.ok(Math.abs(ig2 + iout - 1e-6) < 1e-12, `GND2 ${ig2} output ${iout}`);
  // the input side draws Pout / (eff Vin) + Iq
  const vo = 5 * 10 / 10.05;
  assert.ok(Math.abs(iin - (vo * vo / 10 / (0.9 * 12) + 1e-3)) < 1e-4, `input ${iin}`);
});

test('JS engine: a 3-pin iso keeps one ground', () => {
  const d = doc([['VIN', 'vdc', null, { v: 12 }, ['IN', '0']], ['U1', 'reg', null, { kind: 'iso', vset: 5, ilim: 100, ripple: 0 }, ['IN', 'OUT', '0']], ['RL', 'res', null, { r: 10 }, ['OUT', '0']]]);
  const { f, v } = run(d);
  assert.ok(Math.abs(v.OUT - 5 * 10 / 10.05) < 1e-6, `${v.OUT}`);
  assert.equal(f.pinI[d.parts.findIndex(p => p.id === 'U1')].length, 3);
});
