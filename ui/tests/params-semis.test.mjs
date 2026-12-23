// The SPICE parameters the Inspector lists for diodes, BJTs, MOSFETs, VDMOS and JFETs (devparams-x.ts) are keys the
// engine really reads, each with a unit, a label and the default the engine uses.
//
// Item 3.7: the engine half of this test used to grep `crates/bs-engine/src/devices/**/*.rs` for each key's quoted name.
// That is now a behaviour test: `crates/bs-engine/tests/it/ui_param_keys.rs` builds each table's engine model from a part
// carrying the key and checks the value reaches it (the same test covers the passives' and the sources' keys). What is
// left here is the Inspector's own table (which keys it lists, with no duplicate, a label and the engine's default), read
// from the real module; that part was always a real test, not a source read.
// Run: node --test ui/tests/params-semis.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const X = await vite.ssrLoadModule('/src/panels/inspector/devparams-x.ts');
const PR = await vite.ssrLoadModule('/src/panels/inspector/params.ts');
const PP = await vite.ssrLoadModule('/src/panels/inspector/passive-params.ts');

test('the extras are listed in the Inspector with a unit label, a group or a note, and no key twice', () => {
  const cases = [['diode', undefined, { }], ['led', undefined, { }], ['npn', undefined, { }], ['pnp', undefined, { }], ['nmos', undefined, { }], ['nmos', 'vdmos', { vdmos: 1 }], ['njf', undefined, { }], ['pjf', undefined, { }]];
  for (const [type, variant, p] of cases) {
    const defs = PR.paramDefs({ type, variant, p });
    const keys = defs.map(d => d.key);
    assert.equal(new Set(keys).size, keys.length, `${type}${variant ? ':' + variant : ''} lists a key twice: ${keys.filter((k, i) => keys.indexOf(k) !== i)}`);
    for (const k of ['kf', 'af']) assert.ok(keys.includes(k) || variant === 'vdmos', `${type} lacks ${k}`);
    for (const d of defs) assert.ok(d.label && d.label.length > 2, `${type}.${d.key} has no label`);
  }
  const bjt = PR.paramDefs({ type: 'npn', p: {} }).map(d => d.key);
  for (const k of ['ptf', 'nkf', 'iss', 'rco', 'quasimod']) assert.ok(bjt.includes(k), `npn ${k}`);
  const mos = PR.paramDefs({ type: 'nmos', p: {} }).map(d => d.key);
  for (const k of ['mjsw', 'rsh', 'tpg', 'delvto', 'nrd']) assert.ok(mos.includes(k), `nmos ${k}`);
  const vd = PR.paramDefs({ type: 'nmos', variant: 'vdmos', p: { vdmos: 1 } }).map(d => d.key);
  for (const k of ['texp0', 'texp1', 'trd1', 'tcvth', 'mu']) assert.ok(vd.includes(k), `vdmos ${k}`);
  assert.ok(!vd.includes('tpg') && !vd.includes('rsh'), 'level 1-3 keys are not listed for a VDMOS');
});

test('the defaults are the engine defaults that keep results unchanged', () => {
  const d = (type, key, part = {}) => PR.paramDefs({ type, p: {}, ...part }).find(x => x.key === key)?.def;
  assert.equal(d('npn', 'nkf'), 0.5);
  assert.equal(d('npn', 'ns'), 1);
  assert.equal(d('npn', 'vo'), 10);
  assert.equal(d('diode', 'php'), 1);
  assert.equal(d('diode', 'ntun'), 30);
  assert.equal(d('nmos', 'nrd'), 1);
  assert.equal(d('nmos', 'tpg'), 1);
  assert.equal(d('nmos', 'mjsw'), 0.5);
  assert.equal(d('njf', 'xti'), 3);
  assert.equal(PR.paramDefs({ type: 'nmos', variant: 'vdmos', p: { vdmos: 1 } }).find(x => x.key === 'texp1').def, 0.3);
  assert.equal(PR.paramDefs({ type: 'nmos', variant: 'vdmos', p: { vdmos: 1 } }).find(x => x.key === 'mu').def, -1.5);
});

test('the datasheet helpers are listed with the curve they read', () => {
  const defs = (type, variant, p = {}) => PR.paramDefs({ type, variant, p }).map(d => d.key);
  for (const k of ['vf', 'if_test', 'iv']) assert.ok(defs('led').includes(k), k);
  for (const t of ['nmos', 'pmos']) for (const k of ['rdson', 'vgs_rds', 'rdson2', 'vgs_rds2']) assert.ok(defs(t).includes(k), `${t} ${k}`);
  for (const k of ['rce', 'ic_vce', 'tf', 'tail_frac', 'fwd']) assert.ok(defs('igbt').includes(k), k);
  for (const k of ['cies', 'coes', 'cres']) assert.ok(defs('igbt').includes(k), k);
  assert.ok(defs('diode', 'tvs_bi').includes('rdyn') && !defs('diode', 'signal').includes('rdyn'));
  assert.equal(PR.paramDefs({ type: 'diode', variant: 'tvs_bi', p: {} }).find(d => d.key === 'bv').def, 6.8);
  assert.equal(PR.paramDefs({ type: 'led', p: {} }).find(d => d.key === 'iv').curve.y.log, true);
  // the extra key lists the engine test consumes are exported data, not text
  for (const t of [X.DIODE_X, X.BJT_X, X.MOS_X, X.VDMOS_X, X.JFET_X, X.LED_X, X.RDSON_X, X.VDMOS_DS, X.DIODE_DS, X.IGBT_X, X.TVS_X, PP.RES_EXTRA, PP.CAP_EXTRA, PP.IND_EXTRA]) {
    assert.ok(Array.isArray(t) && t.length > 0 && t.every(d => typeof d.key === 'string' && d.key.length > 0), 'a key table is empty or has a bad entry');
  }
});

test('docs/DEVICES.md documents every new key', () => {
  const doc = fs.readFileSync(path.join(root, 'docs/DEVICES.md'), 'utf8');
  const keys = [...X.DIODE_X, ...X.BJT_X, ...X.MOS_X, ...X.VDMOS_X, ...X.JFET_X, ...PP.RES_EXTRA, ...PP.CAP_EXTRA, ...PP.IND_EXTRA, ...X.LED_X, ...X.RDSON_X, ...X.IGBT_X, ...X.TVS_X, ...X.DIODE_DS].map(d => d.key)
    .concat(['theta', 'rs', 'rp', 'td1', 'tau1', 'td2', 'tau2', 'mdi', 'fs', 'oc', 'fm', 'ac_mag', 'ac_phase', 'vmin', 'vmax', 'imin', 'imax', 'ocv']);
  const missing = [...new Set(keys)].filter(k => !doc.includes('`' + k + '`'));
  assert.deepEqual(missing, []);
});
