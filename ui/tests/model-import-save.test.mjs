// What the "Model found" card saves and assigns (ui/src/panels/import/modelCard.ts, modelImport.ts) and how the saved
// part reaches a circuit (ui/src/editor/bspart.ts, the loader of My parts and Assign model). The parts are the real
// `bspice models import` output: fixtures/model-import-*.json for crates/bs-cli/tests/fixtures/model-import qdemo.lib +
// qdemo.asy, plain_nmos.lib, and a subcircuit with numbered nodes (fixtures/model-import-qnum.lib).
// Run: node --test ui/tests/model-import-save.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const server = await createServer({ root: path.join(here, '..'), logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, appType: 'custom', optimizeDeps: { noDiscovery: true } });
after(() => server.close());
const m = await server.ssrLoadModule('/src/panels/import/modelCard.ts');
const B = await server.ssrLoadModule('/src/editor/bspart.ts');
const fx = n => JSON.parse(fs.readFileSync(path.join(here, 'fixtures', n), 'utf8'));
const qdemo = fx('model-import-qdemo.json').part, nmos = fx('model-import-nmos.json').part, qnum = fx('model-import-qnum.json').part;

test('the fixtures are whole answers: each carries the part', () => {
  for (const p of [qdemo, nmos, qnum]) assert.equal(typeof p?.bspart, 'string');
});

test('pins set on the card change the pin map the live view and Simulate read', () => {
  // QDEMO nodes C B E, package pins 1 2 3; the user says node 1 is E and node 3 is C
  const e = m.withPinRoles(qdemo, ['E', 'B', 'C']);
  assert.deepEqual(e.model.live.pins, { e: '1', b: '2', c: '3' });
  assert.deepEqual(qdemo.model.live.pins, { c: '1', b: '2', e: '3' }, 'the backend answer is not changed');
  // the loader's subcircuit pin map: device pin c, b, e -> the node it connects to
  assert.deepEqual(B.bspartToDraft(qdemo).p.pinmap, [0, 1, 2]);
  assert.deepEqual(B.bspartToDraft(e).p.pinmap, [2, 1, 0]);
});

test('a subcircuit with numbered nodes can be given the device pins C, B, E', () => {
  assert.deepEqual(m.deviceRoles(qnum).sort(), ['B', 'C', 'E']);
  assert.deepEqual(m.nodeRoles(qnum), ['C', 'B', 'E']);
  const e = m.withPinRoles(qnum, ['B', 'C', 'E']);
  assert.deepEqual(e.model.live.pins, { b: '1', c: '2', e: '3' });
  assert.deepEqual(B.bspartToDraft(e).p.pinmap, [1, 0, 2]);
});

test('datasheet values go into the template section with the template unit', () => {
  const out = m.withDatasheet(qdemo, 'npn', { pd_max: '625m', tj_max: '150', vceo: '45' });
  assert.equal(out.thermal.pd_max.max, 0.625);
  assert.equal(out.thermal.pd_max.unit, 'W');
  assert.equal(out.thermal.tj_max.max, 150);
  assert.equal(out.thermal.tj_max.unit, 'C');
  assert.equal(out.electrical?.pd_max, undefined);
  assert.equal(out.electrical?.tj_max, undefined);
  assert.equal(out.electrical.vceo.max, 45);
  const n = m.withDatasheet(nmos, 'nmos', { rds_on: '50m' });
  assert.equal(n.electrical.rds_on.unit, 'Ohm');
  // every field the card offers, against parts/templates: section and unit
  for (const dev of Object.keys(m.DS_FIELDS)) {
    const tpl = JSON.parse(fs.readFileSync(path.join(root, 'parts', 'templates', `${dev}.json`), 'utf8'));
    const fields = [];
    (function walk(x) { if (Array.isArray(x)) x.forEach(walk); else if (x && typeof x === 'object') { if (typeof x.key === 'string' && 'group' in x) fields.push(x); Object.values(x).forEach(walk); } })(tpl);
    for (const [, key, slot] of m.DS_FIELDS[dev]) {
      const f = fields.find(x => x.key === key);
      assert.ok(f, `${dev}.${key} is in the template`);
      const w = m.withDatasheet({}, dev, { [key]: '1' });
      const sec = f.group.toLowerCase() === 'thermal' ? 'thermal' : 'electrical';
      assert.equal(w[sec]?.[key]?.[slot], 1, `${dev}.${key} in ${sec}`);
      assert.equal(w[sec][key].unit ?? '', f.unit ?? '', `${dev}.${key} unit`);
    }
  }
});

test('a saved part carries its model into the circuit: name, text and pin map', () => {
  const d = B.bspartToDraft(qdemo);
  assert.equal(d.p.model, 'QDEMO');
  assert.match(d.p.modelText, /\.subckt QDEMO/i);
  // a part named by its MPN keeps the subcircuit's own name as the model
  const named = { ...qdemo, identity: { ...qdemo.identity, mpn: 'BC337-40' } };
  assert.equal(B.bspartToDraft(named).p.model, 'QDEMO');
  // a plain .model card: the text, no pin map
  const n = B.bspartToDraft(nmos);
  assert.match(n.p.modelText, /\.model/i);
  assert.equal(n.p.pinmap, undefined);
});

test('assigning the saved model clears the earlier model file, text and pin map', () => {
  const np = B.bspartToDraft(qdemo).p;
  const old = { model: 'OLD', lib: 'sub/old.lib', libSource: 'vendor', modelId: 'old', modelLine: 12, modelText: '.model OLD NPN(BF=100)', pinmap: [0, 1, 2], bf: 100 };
  const p = m.assignParams(old, np);
  for (const k of ['lib', 'libSource', 'modelId', 'modelLine']) assert.equal(p[k], null, k);
  assert.match(p.modelText, /\.subckt QDEMO/i);
  assert.deepEqual(p.pinmap, np.pinmap);
  assert.equal(m.assignParams({ bf: 1 }, { model: 'X' }).lib, undefined, 'nothing cleared that was not set');
});

test('datasheet text is read whole or not at all', () => {
  const ok = [['800m', 0.8], ['0.8', 0.8], ['0,8', 0.8], ['45 V', 45], ['2.5 nC', 2.5e-9], ['2.5 n', 2.5e-9], ['150 °C', 150], ['50 mOhm', 0.05], ['10 F', 10], ['1e-3', 1e-3], ['5meg', 5e6]];
  for (const [t, v] of ok) assert.ok(Math.abs(m.parseValue(t) - v) < 1e-15 * Math.max(1, Math.abs(v)), `${t} -> ${m.parseValue(t)}`);
  for (const t of ['abc', '1 000', '45 V 3 A', '1,000', '', '3..5']) assert.equal(m.parseValue(t), null, t);
});

test('the card picker offers every model file the importer reads', () => {
  const rs = fs.readFileSync(path.join(root, 'crates', 'bs-import', 'src', 'pile.rs'), 'utf8');
  const exts = /MODEL_EXTS: \[&str; \d+\] = \[([^\]]+)\]/.exec(rs)[1].match(/"([a-z]+)"/g).map(x => x.slice(1, -1));
  const accept = m.MODEL_ACCEPT.split(',');
  for (const e of [...exts, 'asy', 'zip']) assert.ok(accept.includes('.' + e), `.${e}`);
});

test('two picks in a row: the card shows the last pick with its own answer', async () => {
  const I = await server.ssrLoadModule('/src/panels/import/modelImport.ts');
  const ans = mpn => ({ ok: true, summary: { mpn }, part: null, diags: [] });
  const file = n => ({ name: n, size: 10 });
  const slow = I.openModelImport([file('a.lib')], null, () => new Promise(r => setTimeout(() => r(ans('A')), 120)));
  const fast = I.openModelImport([file('b.lib')], null, () => new Promise(r => setTimeout(() => r(ans('B')), 10)));
  await Promise.all([slow, fast]);
  assert.equal(I.pending.peek().pile[0].name, 'b.lib');
  assert.equal(I.pending.peek().outcome.summary.mpn, 'B');
});
