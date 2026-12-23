// A generic MOSFET / IGBT is placed with the capacitances of a real part of its class (editor/symbols/catalog.ts), parts
// saved before keep theirs, a vendor or .bspart fit never runs on the power symbol's VDMOS preset, and the inspector's
// quiet hint says which class the values come from.
// Run: node --test ui/tests/mosfet-caps.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp, normalizeDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const { mosFitDefaults, MOS_LEVEL1_POWER } = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const { bspartToDraft } = await vite.ssrLoadModule('/src/editor/bspart.ts');
const { gateCapsHint } = await vite.ssrLoadModule('/src/panels/inspector/gateCaps.ts');

const empty = () => normalizeDoc({ bsc: 1, name: 't', sim: {}, parts: [], wires: [], labels: [], probes: [] });
const add = (part, d = empty()) => applyOp(d, { op: 'add', part: { at: [10, 10], ...part } }).doc;
const placed = part => add(part).parts[0];

test('a new small-signal MOSFET has 2N7000 / BSS84 class capacitances', () => {
  const n = placed({ type: 'nmos' });
  assert.equal(n.variant, 'enh');
  assert.deepEqual([n.p.vto, n.p.kp, n.p.cgs, n.p.cgd], [2, 0.1, 2e-11, 6e-12]);
  const p = placed({ type: 'pmos' });
  assert.deepEqual([p.p.vto, p.p.cgs, p.p.cgd], [-2, 5e-11, 1e-11]);
  const dep = placed({ type: 'nmos', variant: 'dep' });
  assert.deepEqual([dep.p.vto, dep.p.kp, dep.p.cgs], [-2, 0.05, 2e-11]);
  assert.equal(placed({ type: 'nmos', variant: '4pin' }).p.cgd, 6e-12);
});

test('a new power, GaN or SiC MOSFET runs the VDMOS model with its class values', () => {
  const pw = placed({ type: 'nmos', variant: 'power' }).p;
  assert.equal(pw.vdmos, 1);
  assert.deepEqual([pw.cgs, pw.cgdmin, pw.cgdmax, pw.a, pw.cjo, pw.rg], [1.55e-9, 4e-11, 2.9e-9, 0.4, 1.4e-9, 1.5]);
  assert.equal(pw.cgd, undefined, 'a VDMOS part has no fixed cgd (the engine does not read it)');
  assert.equal(pw.bodyDiode, undefined);
  const pp = placed({ type: 'pmos', variant: 'power' }).p;
  assert.deepEqual([pp.vdmos, pp.vto, pp.cgs, pp.cgdmax], [1, -3, 9.5e-10, 2e-9]);
  const gan = placed({ type: 'nmos', variant: 'gan' }).p;
  assert.deepEqual([gan.vdmos, gan.vto, gan.cgs, gan.cgdmax, gan.rg], [1, 1.4, 7.6e-10, 2e-10, 0.6]);
  const sic = placed({ type: 'nmos', variant: 'sic' }).p;
  assert.deepEqual([sic.vdmos, sic.vto, sic.cgs, sic.cgdmin, sic.rg], [1, 2.3, 1.01e-9, 6e-12, 3]);
  // no avalanche on a generic part: used above its class it must not clamp
  for (const p of [pw, pp, gan, sic]) assert.equal(p.bv, undefined);
});

test('a level-1 fit with its own gate-drain curve gets no fixed cgd beside it', () => {
  const fit = { bodyDiode: 1, vto: 3, kp: 5, cgs: 1e-9, cgdmin: 2e-11, cgdmax: 1e-9, a: 0.7, rg: 2 };
  assert.deepEqual(placed({ type: 'nmos', variant: 'power', p: fit }).p, fit);
  assert.equal(mosFitDefaults('nmos', 'power', { bodyDiode: 1, vto: 3 }).cgd, MOS_LEVEL1_POWER.nmos.cgd);
});

test('a new IGBT has IKW20N60T class gate capacitances', () => {
  const q = placed({ type: 'igbt' }).p;
  assert.deepEqual([q.vth, q.cgs, q.cgd], [5, 9e-10, 2e-10]);
});

test('values given with the part win (an agent that sets its own caps, or none)', () => {
  const n = placed({ type: 'nmos', p: { cgs: 0, cgd: 1e-12 } });
  assert.deepEqual(n.p, { vto: 2, kp: 0.1, cgs: 0, cgd: 1e-12 });
  // a depletion part keeps its preset threshold and kp under the agent's values
  assert.deepEqual(placed({ type: 'nmos', variant: 'dep', p: { cgd: 1e-12 } }).p, { vto: -2, kp: 0.05, cgs: 2e-11, cgd: 1e-12 });
});

test('a part saved before the defaults keeps its values (no capacitances added on load)', () => {
  const d = normalizeDoc({ bsc: 1, name: 'old', sim: {}, wires: [], labels: [], probes: [], parts: [
    { id: 'M1', type: 'nmos', variant: 'power', pins: [[1, -2], [-2, 0], [1, 2]], p: { vto: 1.5, kp: 11.4 } },
    { id: 'M2', type: 'nmos', pins: [[11, -2], [8, 0], [11, 2]], p: { vto: 2, kp: 0.1 } },
    { id: 'Q1', type: 'igbt', pins: [[21, -2], [18, 0], [21, 2]], p: { vth: 5, kp: 1 } }] });
  assert.deepEqual(d.parts.map(p => p.p), [{ vto: 1.5, kp: 11.4 }, { vto: 2, kp: 0.1 }, { vth: 5, kp: 1 }]);
});

test('switching the variant swaps the presets and back', () => {
  let d = add({ type: 'nmos' });
  const id = d.parts[0].id;
  d = applyOp(d, { op: 'set', id, key: 'variant', value: 'power' }).doc;
  assert.equal(d.parts[0].p.vdmos, 1);
  assert.equal(d.parts[0].p.cgs, 1.55e-9);
  assert.equal(d.parts[0].p.cgd, undefined);
  d = applyOp(d, { op: 'set', id, key: 'variant', value: 'enh' }).doc;
  assert.deepEqual(d.parts[0].p, { vto: 2, kp: 0.1, cgs: 2e-11, cgd: 6e-12 });
  // a value the user set stays through the switch
  d = applyOp(d, { op: 'set', id, key: 'cgs', value: 3e-11 }).doc;
  d = applyOp(d, { op: 'set', id, key: 'variant', value: 'power' }).doc;
  assert.equal(d.parts[0].p.cgs, 3e-11);
});

test('a level-1 fit on the power symbol never runs on the VDMOS preset', () => {
  const fit = { vto: 4.8, kp: 0.13, lambda: 0.01, bodyDiode: 1 };
  const m = mosFitDefaults('nmos', 'power', fit);
  assert.equal(m.vdmos, null);
  for (const k of ['rd', 'rs', 'rg', 'cgdmin', 'cgdmax', 'a', 'cjo', 'm', 'is', 'tt']) assert.equal(m[k], null, k);
  // the fixed caps the power symbol always gave a level-1 fit (unchanged vendor live view)
  assert.deepEqual([m.cgs, m.cgd], [MOS_LEVEL1_POWER.nmos.cgs, MOS_LEVEL1_POWER.nmos.cgd]);
  for (const k of Object.keys(fit)) assert.equal(k in m, false, k);
  // placed through the add op (the vendor-placement path): the result is the fit plus the old caps
  const p = placed({ type: 'nmos', variant: 'power', p: { ...fit, ...m, model: 'X' } }).p;
  assert.deepEqual(p, { ...fit, cgs: 1.5e-9, cgd: 1.5e-10, model: 'X' });
  // a VDMOS fit is complete: nothing added, the preset keys it lacks are cleared
  const v = mosFitDefaults('nmos', 'power', { vdmos: 1, vto: 3, kp: 5, cgs: 1e-9 });
  assert.equal(v.cgs, undefined);
  assert.equal(v.cgd, null);
  assert.equal(v.tt, null);
  // other types are untouched
  assert.deepEqual(mosFitDefaults('npn', undefined, {}), {});
});

test('a .bspart power MOSFET keeps its datasheet level-1 model', () => {
  const d = bspartToDraft({ bspart: '1.0', kind: 'transistor.nmos', identity: { mpn: 'TESTFET' },
    electrical: { vgs_th: { typ: 2 }, rds_on: { typ: 0.02, conditions: { vgs: 10 } }, id_max: { max: 30 }, ciss: { typ: 2e-9 }, crss: { typ: 1e-10 } } });
  assert.equal(d.variant, 'power');
  const p = placed({ type: d.type, variant: d.variant, p: d.p }).p;
  assert.equal(p.vdmos, undefined);
  assert.equal(p.rd, undefined);
  assert.equal(p.model, 'TESTFET');
});

test('the inspector hint names the class and stays away from vendor models', () => {
  const h = p => gateCapsHint(p);
  assert.match(h({ type: 'nmos', variant: 'power', p: { vdmos: 1 } }), /typical of a 55 V, 47 A part/);
  assert.match(h({ type: 'nmos', variant: 'gan', p: { vdmos: 1 } }), /100 V, 16 A GaN/);
  assert.match(h({ type: 'nmos', variant: 'sic', p: { vdmos: 1 } }), /650 V, 37 A SiC/);
  assert.match(h({ type: 'pmos', variant: 'enh', p: { cgs: 5e-11 } }), /small-signal/);
  assert.match(h({ type: 'igbt', p: { cgs: 9e-10 } }), /600 V, 20 A part\. For package inductance/);
  assert.match(h({ type: 'nmos', variant: 'enh', p: { vto: 2 } }), /^No gate capacitance set/);
  assert.equal(h({ type: 'nmos', variant: 'power', p: { model: 'IRF540N', vto: 3 } }), null);
  assert.equal(h({ type: 'npn', p: {} }), null);
  // brand writing rules: no semicolons, exclamation marks or em dashes
  for (const t of [h({ type: 'nmos', p: { cgs: 1 } }), h({ type: 'nmos', p: {} })]) assert.doesNotMatch(t, /[;!—]/);
});

test('an agent part with level-1 values on the power symbol stays level 1, as before', () => {
  const given = { vto: 3, kp: 8, lambda: 0.01, bodyDiode: 1, cgs: 1.5e-9, cgd: 1.5e-10 };
  assert.deepEqual(placed({ type: 'nmos', variant: 'power', p: given }).p, given);
  // only a level-1 key: the rest is the power symbol's old level-1 preset
  assert.deepEqual(placed({ type: 'nmos', variant: 'power', p: { bodyDiode: 0 } }).p, { vto: 1.5, kp: 11.4, cgs: 1.5e-9, cgd: 1.5e-10, bodyDiode: 0 });
  // an explicit VDMOS keeps the VDMOS preset under its values
  const v = placed({ type: 'nmos', variant: 'power', p: { vdmos: 1, vto: 3 } }).p;
  assert.deepEqual([v.vdmos, v.vto, v.cgdmax], [1, 3, 2.9e-9]);
});

test('a variant change of a part saved with the old level-1 power preset', () => {
  const old = (p, variant = 'power') => normalizeDoc({ bsc: 1, name: 'old', sim: {}, wires: [], labels: [], probes: [], parts: [
    { id: 'M1', type: 'nmos', variant, pins: [[1, -2], [-2, 0], [1, 2]], p }] });
  const sw = (d, v) => applyOp(d, { op: 'set', id: 'M1', key: 'variant', value: v }).doc.parts[0].p;
  // generic (all at the old preset) to GaN: the GaN part, nothing of the old level 1 left
  const g = sw(old({ vto: 1.5, kp: 11.4, cgs: 1.5e-9, cgd: 1.5e-10 }), 'gan');
  assert.deepEqual([g.vdmos, g.vto, g.kp, g.cgs, g.cgd], [1, 1.4, 32, 7.6e-10, undefined]);
  // to enhancement: the small-signal part (kp from 11.4 back to the type's 0.1)
  assert.deepEqual(sw(old({ vto: 1.5, kp: 11.4 }), 'enh'), { vto: 2, kp: 0.1, cgs: 2e-11, cgd: 6e-12 });
  // a vendor level-1 fit keeps its model on another power symbol: no VDMOS keys
  const fit = { vto: 4.8, kp: 0.13, lambda: 0.01, bodyDiode: 1, cgs: 1.5e-9, cgd: 1.5e-10, model: 'IRF540N', lib: 'x.lib' };
  assert.deepEqual(sw(old(fit), 'gan'), fit);
  assert.deepEqual(sw(old(fit), 'sic'), fit);
});
