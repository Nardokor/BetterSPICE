// The web build's catalog filter (ui/vite-web.ts): only models of "allowed" sources, no encrypted model, same formats.
// Run: node --test ui/tests/web-catalog.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildWebCatalog, webExample, sourceKey } from '../vite-web.ts';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-web-'));
const w = (rel, v) => { const p = path.join(tmp, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, JSON.stringify(v)); };
const m = (id, kind, source, file, extra = {}) => ({ id, mpn: id.toUpperCase(), kind, manufacturer: null, dialect: 'generic', encrypted: false, pins: [], file, line: 1, description: '', source, type: 'subckt', ...extra });

const ledger = { sources: [
  { source: 'open-a', origin: 'raw', status: 'allowed', models: 3, licence: 'MIT', evidence: 'x' },
  { source: 'open-part', origin: 'raw', status: 'allowed', models: 2, licence: 'GPL', evidence: 'x', allow_prefixes: ['lib/'], exclude_prefixes: ['lib/maker.lib'] },
  { source: 'maker', origin: 'raw', status: 'not-allowed', models: 1, licence: 'all rights reserved', evidence: 'x' },
  { source: 'kicad', origin: 'kicad', status: 'unknown', models: 1, licence: '', evidence: '' },
] };

test('the filter keeps allowed sources only, drops encrypted and unknown, rewrites the index and the derived files', () => {
  w('models-nmos.json', [m('a1', 'nmos', 'raw', 'open-a/x.lib'), m('a2', 'nmos', 'raw', 'open-a/y.lib', { encrypted: true }), m('b1', 'nmos', 'raw', 'maker/z.lib'),
    m('p1', 'nmos', 'raw', 'open-part/lib/a.lib'), m('p2', 'nmos', 'raw', 'open-part/lib/maker.lib'), m('p3', 'nmos', 'raw', 'open-part/docs/a.lib')]);
  w('models-other-1.json', [m('a3', 'other', 'raw', 'open-a/o.lib', { st: 'p' }), m('a4', 'other', 'raw', 'open-a/o2.lib', { replacedBy: { id: 'b1', mpn: 'B1' } }), m('k1', 'other', 'kicad', 'Diode/k.lib')]);
  w('models-other-2.json', []);
  // kinds with no kept model: jfet has no fragment-params at all, reference has only fits that must be dropped
  w('models-jfet.json', [m('j1', 'jfet', 'raw', 'maker/j.lib')]);
  w('models-reference.json', [m('r1', 'reference', 'raw', 'maker/r.lib')]);
  w('categories.json', { generated: 'x', total: 9, kinds: { nmos: 6, other: 3 }, dialects: { generic: 9 }, sources: { raw: { count: 8, root: 'library/raw' } }, encrypted: 2, manufacturers: {}, by_kind_dialect: {}, files: { nmos: ['models-nmos.json'], other: ['models-other-1.json', 'models-other-2.json'] }, fragments: 5, retired: 1 });
  w('model-params/nmos-1.json', { kind: 'nmos', part: 1, parts: 2, classes: { exact: 2 }, models: { a1: { class: 'exact' }, b1: { class: 'exact' } } });
  w('model-params/nmos-2.json', { kind: 'nmos', part: 2, parts: 2, classes: { approx: 1 }, models: { p1: { class: 'approx' }, zz: { class: 'approx' } } });
  w('model-equiv/other.json', { kind: 'other', count: 2, models: { a4: { x: 1 }, k1: { x: 2 } } });
  w('model-equiv/index.json', { count: 2, kinds: { other: 1 } });
  w('model-equiv/_stats.json', { x: 1 });
  w('model-figures/nmos.json', { kind: 'nmos', total: 5, models: { a1: { f: 1 }, b1: { f: 2 } } });
  w('picker/opamps.json', { count: 2, rows: [{ id: 'a1' }, { id: 'b1' }] });
  w('duplicates/nmos.json', { kind: 'nmos', count: 2, entries: [{ id: 'd1', keeper: 'a1' }, { id: 'd2', keeper: 'b1' }] });
  w('aliases.json', { count: 2, aliases: { old1: 'a1', old2: 'b1' } });
  w('retired.json', { count: 1, retired: { r1: { mpn: 'X' } } });
  w('fragments.json', [
    { id: 'f1', source: 'raw', file: 'open-a/x.lib' }, { id: 'f2', source: 'raw', file: 'maker/x.lib' },
    { id: 'f3', source: 'raw', file: 'open-a/x.lib', encrypted: true }, { id: 'f4', source: 'raw', file: 'open-part/lib/a.lib' },
    { id: 'f5', source: 'raw', file: 'open-part/lib/maker.lib' }, { id: 'f6', source: 'raw', file: 'open-part/docs/a.lib' },
  ]);
  // fragment-params: the fits of entries taken out of the library as non-parts, keyed by the id of their fragments.json row
  w('fragment-params/nmos.json', { kind: 'nmos', about: 'fits of non-parts', models: {
    f1: { type: 'nmos', params: { vto: 1 } }, f2: { type: 'nmos' }, f3: { type: 'nmos' }, f4: { type: 'nmos', params: { vto: 2 } },
    f5: { type: 'nmos' }, f6: { type: 'nmos' }, zz: { type: 'nmos' } } });
  w('fragment-params/other-1.json', { kind: 'other', about: 'fits of non-parts', models: { f2: { type: 'other' } } });
  w('fragment-params/other-2.json', { kind: 'other', about: 'fits of non-parts', models: { f4: { type: 'other' } } });
  w('fragment-params/reference.json', { kind: 'reference', about: 'fits of non-parts', models: { f2: { type: 'reference' } } });
  w('taxonomy.json', { families: [] });
  fs.mkdirSync(path.join(tmp, 'model-status'), { recursive: true });
  w('model-status/index.json', { x: 1 });
  fs.writeFileSync(path.join(tmp, 'ledger.json'), JSON.stringify(ledger));
  const out = path.join(tmp, 'out');
  const s = buildWebCatalog(tmp, out, path.join(tmp, 'ledger.json'));
  const rd = f => JSON.parse(fs.readFileSync(path.join(out, f), 'utf8'));
  // kept: a1, p1, a4 (a3 is encrypted by its status, a2 by its flag)
  assert.equal(s.kept, 3);
  assert.deepEqual(rd('models-nmos.json').map(e => e.id).sort(), ['a1', 'p1']);
  assert.deepEqual(rd('models-other-1.json').map(e => e.id), ['a4']);
  assert.equal(rd('models-other-1.json')[0].replacedBy, undefined, 'a stand-in that was dropped is not referenced');
  assert.equal(s.dropped.encrypted, 2);
  assert.deepEqual(s.unknownSources, []);
  const c = rd('categories.json');
  assert.equal(c.total, 3); assert.equal(c.encrypted, 0); assert.deepEqual(c.files, { nmos: ['models-nmos.json'], other: ['models-other-1.json'] }); assert.deepEqual(c.kinds, { nmos: 2, other: 1 });
  assert.deepEqual(Object.keys(rd('model-params/nmos.json').models).sort(), ['a1', 'p1']);
  assert.equal(rd('model-params/nmos.json').parts, undefined);
  assert.deepEqual(rd('model-params/nmos.json').classes, { exact: 1, approx: 1 });
  assert.deepEqual(Object.keys(rd('model-equiv/other.json').models), ['a4']);
  assert.equal(rd('model-equiv/index.json').count, 1);
  assert.ok(!fs.existsSync(path.join(out, 'model-equiv', '_stats.json')));
  assert.deepEqual(Object.keys(rd('model-figures/nmos.json').models), ['a1']);
  assert.deepEqual(rd('picker/opamps.json').rows, [{ id: 'a1' }]);
  assert.deepEqual(rd('duplicates/nmos.json').entries, [{ id: 'd1', keeper: 'a1' }]);
  assert.deepEqual(rd('aliases.json').aliases, { old1: 'a1' });
  assert.deepEqual(rd('retired.json').retired, {});
  assert.deepEqual(rd('fragments.json').map(e => e.id), ['f1', 'f4']);
  // fragment-params follow the same licence rule as every derived file: only fits whose fragments.json row is an allowed
  // source and not encrypted (f1, f4); shards merge into <kind>.json like model-params; a kind with nothing left, or no
  // fragment-params at all, gets an empty file, so the page reads "no fits" instead of a 404
  assert.deepEqual(Object.keys(rd('fragment-params/nmos.json').models).sort(), ['f1', 'f4']);
  assert.equal(rd('fragment-params/nmos.json').about, 'fits of non-parts');
  assert.deepEqual(Object.keys(rd('fragment-params/other.json').models), ['f4']);
  assert.deepEqual(rd('fragment-params/reference.json'), { kind: 'reference', models: {} });
  assert.deepEqual(rd('fragment-params/jfet.json'), { kind: 'jfet', models: {} });
  assert.ok(!fs.existsSync(path.join(out, 'fragment-params', 'other-1.json')) && !fs.existsSync(path.join(out, 'fragment-params', 'other-2.json')));
  assert.ok(fs.existsSync(path.join(out, 'taxonomy.json')));
  assert.ok(!fs.existsSync(path.join(out, 'model-status')));
  const wm = rd('web-models.json');
  assert.deepEqual(wm.ids.sort(), ['a1', 'a4', 'p1']);
  assert.ok(wm.encrypted.includes('a2') && wm.encrypted.includes('a3'));
  // every kind of the source catalog gets the derived files, empty when nothing is left, so the page gets no 404
  assert.ok(fs.existsSync(path.join(out, 'model-params', 'other.json')) && fs.existsSync(path.join(out, 'model-figures', 'other.json')) && fs.existsSync(path.join(out, 'fragment-params', 'other.json')));
  assert.ok(fs.existsSync(path.join(out, 'model-params', 'jfet.json')) && fs.existsSync(path.join(out, 'model-figures', 'jfet.json')) && fs.existsSync(path.join(out, 'fragment-params', 'jfet.json')));
});

test('source keys', () => {
  assert.equal(sourceKey('raw', 'murata/x/y.lib'), 'murata');
  assert.equal(sourceKey('rawfix', 'cat/y.lib'), 'rawfix/cat');
  assert.equal(sourceKey('kicad', 'Diode/y.lib'), 'kicad');
});

test('an example with a vendor model that is not shipped loses the embedded fit and is flagged', () => {
  const rules = new Map(ledger.sources.map(s => [s.source, s]));
  const doc = { parts: [{ id: 'U1', type: 'subckt', p: { model: 'uc3843', lib: 'maker/UC3843.sub', libSource: 'raw', equiv: { type: 'uc384x' } } }, { id: 'R1', type: 'res', p: { r: 1 } }] };
  const r = webExample(JSON.stringify(doc), rules);
  assert.equal(r.needsVendor, true);
  assert.equal(JSON.parse(r.text).parts[0].p.equiv, undefined);
  const ok = { parts: [{ id: 'U1', type: 'subckt', p: { lib: 'open-a/x.lib', libSource: 'raw', equiv: { type: 'q' } } }] };
  const r2 = webExample(JSON.stringify(ok), rules);
  assert.equal(r2.needsVendor, false);
  assert.equal(JSON.parse(r2.text).parts[0].p.equiv.type, 'q');
});

// Every catalog URL the page asks for at start. fits.ts ensureFits(kind) reads catalog/model-params/<kind>.json and then
// catalog/fragment-params/<kind>.json; the page may ask for any kind of the source catalog (the open families' kinds at
// startup, where Passives takes the "other" kind; the rest when a model is placed, a dialog opens or the user's own models
// name the kind). This builds the repo catalog into a temp folder and checks every one of those URLs is there: the old
// filter wrote no fragment-params folder, so the page asked for catalog/fragment-params/other.json and got a 404.
test('the repo catalog ships every catalog URL the page asks for at start', () => {
  const uiDir = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
  const srcDir = path.join(uiDir, 'public', 'catalog');
  const ledgerFile = path.join(path.dirname(uiDir), 'library', 'licenses', 'sources.json');
  assert.ok(fs.existsSync(srcDir), `repo catalog missing: ${srcDir}`);
  assert.ok(fs.existsSync(ledgerFile), `licence ledger missing: ${ledgerFile}`);
  const kinds = new Set();
  for (const f of fs.readdirSync(srcDir).filter(f => /^models(-.*)?\.json$/.test(f))) {
    for (const e of JSON.parse(fs.readFileSync(path.join(srcDir, f), 'utf8'))) if (e.kind) kinds.add(e.kind);
  }
  assert.ok(kinds.size > 0, 'no catalog kinds found');
  const out = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-web-repo-'));
  try {
    buildWebCatalog(srcDir, out, ledgerFile);
    const urls = [];
    for (const k of [...kinds].sort()) for (const dir of ['model-params', 'fragment-params']) urls.push(`catalog/${dir}/${k}.json`);
    const missing = urls.filter(u => !fs.existsSync(path.join(out, u.slice('catalog/'.length))));
    assert.deepEqual(missing, [], `catalog URLs the page asks for at start are missing: ${missing.join(', ')}`);
    for (const u of urls) {
      const j = JSON.parse(fs.readFileSync(path.join(out, u.slice('catalog/'.length)), 'utf8'));
      assert.ok(j.models && typeof j.models === 'object' && !Array.isArray(j.models), `${u} has no models object`);
    }
    // a fragment fit ships only when its entry is a shipped fragment (an allowed source, not encrypted): no fit from a
    // source the web app does not ship or an encrypted entry leaks into the shipped fragment-params
    const fragIds = new Set(JSON.parse(fs.readFileSync(path.join(out, 'fragments.json'), 'utf8')).map(e => e.id));
    for (const k of [...kinds].sort()) {
      const j = JSON.parse(fs.readFileSync(path.join(out, 'fragment-params', `${k}.json`), 'utf8'));
      for (const id of Object.keys(j.models)) assert.ok(fragIds.has(id), `${k}: fit ${id} ships without a shipped fragments.json row`);
    }
  } finally {
    fs.rmSync(out, { recursive: true, force: true });
  }
});
