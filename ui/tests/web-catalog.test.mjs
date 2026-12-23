// The web build's catalog (ui/vite-web.ts): every source ships its catalog rows and our own generic model data
// (fitted parameters, equivalents, figures, fragments), and never vendor model text. The page's model lookup
// (panels/library/fits.ts, equivs.ts, aliases.ts, web/vendorModels.ts) resolves a part of a not-allowed source to
// generic data (or none), never to vendor text. Run: node --test ui/tests/web-catalog.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
import { buildWebCatalog, webExample, sourceKey, withoutCards, noticesPage } from '../vite-web.ts';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiDir = path.dirname(here);
const examplesDir = path.join(uiDir, '..', 'examples');
const catalogDir = path.join(uiDir, 'public', 'catalog');
const ledgerFile = path.join(uiDir, '..', 'library', 'licenses', 'sources.json');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-web-'));
const w = (rel, v) => { const p = path.join(tmp, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, JSON.stringify(v)); };
const m = (id, kind, source, file, extra = {}) => ({ id, mpn: id.toUpperCase(), kind, manufacturer: null, dialect: 'generic', encrypted: false, pins: [], file, line: 1, description: '', source, type: 'subckt', ...extra });

const ledger = { sources: [
  { source: 'open-a', origin: 'raw', status: 'allowed', models: 5, licence: 'MIT', evidence: 'x' },
  { source: 'open-part', origin: 'raw', status: 'allowed', models: 3, licence: 'GPL', evidence: 'x', allow_prefixes: ['lib/'], exclude_prefixes: ['lib/maker.lib'] },
  { source: 'maker', origin: 'raw', status: 'not-allowed', models: 5, licence: 'all rights reserved', evidence: 'x' },
  { source: 'kicad', origin: 'kicad', status: 'unknown', models: 2, licence: '', evidence: '' },
] };

test('every source ships its catalog rows and our generic data; never vendor text; no source or encrypted filter', () => {
  w('models-nmos.json', [
    m('a1', 'nmos', 'raw', 'open-a/x.lib', { description: 'N-channel 60 V MOSFET' }),
    // a description that is a SPICE element line is dropped (see the assertions below): POLY, VALUE =, VALUE/Value {...}
    m('a2', 'nmos', 'raw', 'open-a/y.lib', { encrypted: true, description: 'E3 toutp toutn POLY(1) (105,0) 0 0' }),
    m('b1', 'nmos', 'raw', 'maker/z.lib', { description: 'Schottky Barrier Diode Vr=90V Io=1A' }),
    // a pin table (dual MOSFET) is metadata, not an element line: it stays
    m('e1', 'nmos', 'raw', 'maker/e.lib', { encrypted: true, st: 'e', description: 'D1 G1 S1 D2 G2 S2' }),
    m('g1', 'nmos', 'raw', 'ghost/x.lib', { description: 'G_TH 0 Tj VALUE = {heat*LIMIT(I(V_sense)*V(dd,s)+(V(s,s0)**2)/Rm,0,100k)}' }),
    m('k1', 'nmos', 'kicad', 'Diode/k.lib', { description: '.MODEL D_LIM1 D( IS=10F N=1.0 RS=10)' }),
    m('p1', 'nmos', 'raw', 'open-part/lib/a.lib', { description: 'E_Eds3 d edep3 VALUE {if(q84==0,0,V(d,s))}' }),
    m('p2', 'nmos', 'raw', 'open-part/lib/maker.lib', { description: 'e_p8 P8 0 Value {0.00317}' }),
    m('p3', 'nmos', 'raw', 'open-part/docs/a.lib', { description: 'Bicc 3 4 i=uramp(v(3,4)-2.5)*43u' }),
  ]);
  w('models-other-1.json', [
    m('a3', 'other', 'raw', 'open-a/o.lib', { st: 'p', description: 'D2 vss in2 DD' }),
    m('a4', 'other', 'raw', 'open-a/o2.lib', { replacedBy: { id: 'b1', mpn: 'B1' }, description: 'M1 d g s b NMOS' }),
    m('a5', 'other', 'raw', 'open-a/o3.lib', { replacedBy: { id: 'nope', mpn: 'NOPE' }, description: 'Q1 c b e QMOD' }),
    m('e2', 'other', 'raw', 'maker/e2.lib', { encrypted: true, st: 'e', description: 'X1 in out VDD VSS OPA' }),
    m('k2', 'other', 'kicad', 'k2.lib', { encrypted: true, st: 'e', description: 'J1 d g s JMOD' }),
  ]);
  w('models-other-2.json', []);
  w('models-jfet.json', [m('j1', 'jfet', 'raw', 'maker/j.lib', { description: 'R10 changed from 1k to 10' })]);
  w('models-reference.json', [m('r1', 'reference', 'raw', 'maker/r.lib', { encrypted: true, st: 'e', description: 'Parameter with default value: FC' })]);
  w('categories.json', { generated: 'x', total: 16, kinds: { nmos: 9, other: 5, jfet: 1, reference: 1 }, dialects: { generic: 16 }, sources: { raw: { count: 13, root: 'library/raw' }, kicad: { count: 2, root: 'kicad' } }, encrypted: 6, manufacturers: {}, by_kind_dialect: {}, files: { nmos: ['models-nmos.json'], other: ['models-other-1.json', 'models-other-2.json'], jfet: ['models-jfet.json'], reference: ['models-reference.json'] }, fragments: 7, retired: 2 });
  // model-params: a1 exact, b1 approx, e1 exact (encrypted, a live stand-in), p1/p2 approx (p1 is listed non-part),
  // r1 approx (encrypted, a live stand-in); a2 is accurate-only (not live); zz has no catalog row (a stale record)
  w('model-params/nmos-1.json', { kind: 'nmos', part: 1, parts: 2, classes: { exact: 2 }, models: {
    a1: { class: 'exact', type: 'nmos', params: { vto: 1 } }, a2: { class: 'accurate-only', type: '', params: {} },
    b1: { class: 'approx', type: 'nmos', params: { vto: 2 } }, e1: { class: 'exact', type: 'nmos', params: { vto: 3 } } } });
  w('model-params/nmos-2.json', { kind: 'nmos', part: 2, parts: 2, classes: { approx: 2 }, models: {
    p1: { class: 'approx', type: 'nmos', params: { vto: 4 } }, p2: { class: 'approx', type: 'nmos', params: { vto: 5 } }, zz: { class: 'approx', type: 'nmos', params: { vto: 9 } } } });
  w('model-params/reference.json', { kind: 'reference', models: { r1: { class: 'approx', type: 'vref', params: { v: 2.5 } } } });
  // model-equiv: a4 cap (open-a), e2 a built N-port (a live stand-in), k2 a plain N-port (not live); dead has no catalog row
  w('model-equiv/other.json', { kind: 'other', count: 4, models: {
    a4: { equiv: { type: 'cap', p: { c: 1e-7 } }, how: 'a capacitor' }, k2: { equiv: { type: 'nport', p: { g1: 1e-6 } } },
    e2: { equiv: { type: 'nport', p: { g1: 1e-6 } }, built_from_datasheet: true }, dead: { equiv: { type: 'cap', p: { c: 1 } } } } });
  w('model-equiv/nmos.json', { kind: 'nmos', count: 1, models: { k1: { equiv: { type: 'nport', p: { g1: 1e-6 } } } } });
  w('model-equiv/index.json', { count: 4, kinds: { other: 1, nmos: 1 } });
  w('model-equiv/_stats.json', { x: 1 });
  w('model-figures/nmos.json', { kind: 'nmos', total: 3, models: { a1: { f: 1 }, b1: { f: 2 }, zz: { f: 3 } } });
  w('picker/opamps.json', { count: 3, rows: [{ id: 'a1' }, { id: 'b1' }, { id: 'zz' }] });
  w('duplicates/nmos.json', { kind: 'nmos', count: 3, entries: [{ id: 'd1', keeper: 'a1' }, { id: 'd2', keeper: 'b1' }, { id: 'd3', keeper: 'zz' }] });
  w('aliases.json', { count: 5, aliases: { old1: 'a1', old2: 'b1', old3: 'zz', old4: 'f1', old5: 'r1' } });
  w('retired.json', { generated: 'x', count: 2, retired: { rt1: { mpn: 'X', reason: 'runs nowhere' }, rt2: { mpn: 'Y', reason: 'encrypted' } } });
  // fragments: one from each source, one encrypted, and two in the open-part prefixes that used to be excluded
  w('fragments.json', [
    { id: 'f1', source: 'raw', file: 'open-a/x.lib' }, { id: 'f2', source: 'raw', file: 'maker/x.lib' },
    { id: 'f3', source: 'raw', file: 'open-a/x.lib', encrypted: true }, { id: 'f4', source: 'raw', file: 'open-part/lib/a.lib' },
    { id: 'f5', source: 'raw', file: 'open-part/lib/maker.lib' }, { id: 'f6', source: 'raw', file: 'open-part/docs/a.lib' },
    { id: 'f7', source: 'kicad', file: 'kicad/x.lib' },
  ]);
  // fragment-params: every fragment's fit ships; a fit whose id is a part (a1) or has no row/fragment (zz) does not
  w('fragment-params/nmos.json', { kind: 'nmos', about: 'fits of non-parts', models: {
    f1: { type: 'nmos' }, f2: { type: 'nmos' }, f3: { type: 'nmos' }, f4: { type: 'nmos' }, f5: { type: 'nmos' }, f6: { type: 'nmos' },
    a1: { type: 'nmos' }, zz: { type: 'nmos' } } });
  w('fragment-params/other-1.json', { kind: 'other', about: 'fits of non-parts', models: { f2: { type: 'other' } } });
  w('fragment-params/other-2.json', { kind: 'other', about: 'fits of non-parts', models: { f4: { type: 'other' } } });
  w('fragment-params/reference.json', { kind: 'reference', about: 'fits of non-parts', models: { f7: { type: 'vref' }, zz: { type: 'vref' } } });
  w('datasheet-check.json', { count: 3, models: { a1: { o: 'PASS' }, b1: { o: 'PASS' }, zz: { o: 'PASS' } } });
  w('taxonomy.json', { families: [] });
  // a catalog non-part (helper / fragment / thermal-network entry) is never live, whatever generic record it carries
  w('non-parts.json', { non_parts: { p1: 'not a placeable part: helper/fragment name' } });
  fs.mkdirSync(path.join(tmp, 'model-status'), { recursive: true });
  w('model-status/index.json', { x: 1 });
  fs.writeFileSync(path.join(tmp, 'ledger.json'), JSON.stringify(ledger));
  const out = path.join(tmp, 'out');
  const s = buildWebCatalog(tmp, out, path.join(tmp, 'ledger.json'));
  const rd = f => JSON.parse(fs.readFileSync(path.join(out, f), 'utf8'));

  // every catalog row ships, from every source (allowed, not-allowed, unknown, and a source missing from the ledger)
  assert.equal(s.total, 16);
  assert.equal(s.kept, 16);
  assert.deepEqual(s.keptByKind, { nmos: 9, other: 5, jfet: 1, reference: 1 });
  assert.deepEqual(rd('models-nmos.json').map(e => e.id).sort(), ['a1', 'a2', 'b1', 'e1', 'g1', 'k1', 'p1', 'p2', 'p3']);
  assert.deepEqual(rd('models-other-1.json').map(e => e.id), ['a3', 'a4', 'a5', 'e2', 'k2']);
  assert.deepEqual(rd('models-jfet.json').map(e => e.id), ['j1']);
  assert.deepEqual(rd('models-reference.json').map(e => e.id), ['r1']);
  // a stand-in that ships stays referenced; one that is not a catalog row is dropped
  assert.deepEqual(rd('models-other-1.json')[1].replacedBy, { id: 'b1', mpn: 'B1' });
  assert.equal(rd('models-other-1.json')[2].replacedBy, undefined);
  // no vendor model text: a description that is a SPICE card, element line or continuation is dropped; prose and a
  // pin table stay. Dropped: a .MODEL card, VALUE/POLY as separate tokens, VALUE/Value with an expression, a keyed
  // line with a long device name, named-node D/M/Q/J/X lines. Kept: prose, a parameter sentence, a pin table.
  const desc = (arr, id) => arr.find(e => e.id === id).description;
  const nmos = rd('models-nmos.json');
  assert.equal(desc(nmos, 'a1'), 'N-channel 60 V MOSFET');
  assert.equal(desc(nmos, 'b1'), 'Schottky Barrier Diode Vr=90V Io=1A');
  assert.equal(desc(nmos, 'e1'), 'D1 G1 S1 D2 G2 S2'); // pin table, not an element line
  assert.equal(desc(nmos, 'a2'), ''); // E3 ... POLY(1) ...
  assert.equal(desc(nmos, 'g1'), ''); // G_TH 0 Tj VALUE = {...}
  assert.equal(desc(nmos, 'k1'), ''); // .MODEL card
  assert.equal(desc(nmos, 'p1'), ''); // E_Eds3 d edep3 VALUE {...}
  assert.equal(desc(nmos, 'p2'), ''); // e_p8 P8 0 Value {...}
  assert.equal(desc(nmos, 'p3'), ''); // Bicc 3 4 i=uramp(...)
  const other = rd('models-other-1.json');
  assert.equal(desc(other, 'a3'), ''); // D2 vss in2 DD
  assert.equal(desc(other, 'a4'), ''); // M1 d g s b NMOS
  assert.equal(desc(other, 'a5'), ''); // Q1 c b e QMOD
  assert.equal(desc(other, 'e2'), ''); // X1 in out VDD VSS OPA
  assert.equal(desc(other, 'k2'), ''); // J1 d g s JMOD
  assert.equal(desc(rd('models-jfet.json'), 'j1'), 'R10 changed from 1k to 10'); // prose stays
  assert.equal(desc(rd('models-reference.json'), 'r1'), 'Parameter with default value: FC'); // prose stays
  assert.equal(s.dropped.descriptions, 11);
  // categories: counts of what ships, including the encrypted, fragment and retired counts
  const c = rd('categories.json');
  // encrypted = the catalog's `encrypted` flag: a3 (st 'p' alone) is not an encrypted catalog entry
  assert.equal(c.total, 16); assert.equal(c.encrypted, 5);
  assert.deepEqual(c.kinds, { nmos: 9, other: 5, jfet: 1, reference: 1 });
  assert.deepEqual(c.files, { nmos: ['models-nmos.json'], other: ['models-other-1.json'], jfet: ['models-jfet.json'], reference: ['models-reference.json'] });
  assert.equal(c.fragments, 7); assert.equal(c.retired, 2);
  assert.deepEqual(c.status_counts, { none: 11, e: 4, p: 1 });
  // model-params: every shipped row's fit, for every source, merged from the shards; a stale record is left out
  const mp = rd('model-params/nmos.json');
  assert.deepEqual(Object.keys(mp.models).sort(), ['a1', 'a2', 'b1', 'e1', 'p1', 'p2']);
  assert.equal(mp.parts, undefined);
  assert.deepEqual(mp.classes, { exact: 2, approx: 3, 'accurate-only': 1 });
  assert.deepEqual(Object.keys(rd('model-params/reference.json').models), ['r1']);
  // model-equiv: a4 (cap), e2 and k2 (N-port) ship; a stale record does not; the index counts what is there
  assert.deepEqual(Object.keys(rd('model-equiv/other.json').models).sort(), ['a4', 'e2', 'k2']);
  assert.deepEqual(Object.keys(rd('model-equiv/nmos.json').models), ['k1']);
  assert.deepEqual(rd('model-equiv/index.json'), { count: 4, kinds: { nmos: 1, other: 1 } });
  assert.ok(!fs.existsSync(path.join(out, 'model-equiv', '_stats.json')));
  assert.deepEqual(Object.keys(rd('model-figures/nmos.json').models).sort(), ['a1', 'b1']);
  assert.equal(rd('model-figures/nmos.json').total, 2);
  assert.deepEqual(rd('picker/opamps.json').rows, [{ id: 'a1' }, { id: 'b1' }]);
  assert.deepEqual(rd('duplicates/nmos.json').entries, [{ id: 'd1', keeper: 'a1' }, { id: 'd2', keeper: 'b1' }]);
  assert.deepEqual(rd('aliases.json').aliases, { old1: 'a1', old2: 'b1', old4: 'f1', old5: 'r1' });
  assert.equal(rd('aliases.json').count, 4);
  // retired entries ship, so an old circuit says why the part is gone
  assert.deepEqual(Object.keys(rd('retired.json').retired).sort(), ['rt1', 'rt2']);
  assert.equal(rd('retired.json').count, 2);
  // fragments: the page never asks for the list, so it does not ship. Fragment fits follow its rows
  assert.ok(!fs.existsSync(path.join(out, 'fragments.json')));
  assert.deepEqual(Object.keys(rd('fragment-params/nmos.json').models).sort(), ['f1', 'f2', 'f3', 'f4', 'f5', 'f6']);
  assert.equal(rd('fragment-params/nmos.json').about, 'fits of non-parts');
  assert.deepEqual(Object.keys(rd('fragment-params/other.json').models).sort(), ['f2', 'f4']);
  assert.deepEqual(Object.keys(rd('fragment-params/reference.json').models), ['f7']);
  assert.deepEqual(rd('fragment-params/jfet.json'), { kind: 'jfet', models: {} });
  assert.ok(!fs.existsSync(path.join(out, 'fragment-params', 'other-1.json')) && !fs.existsSync(path.join(out, 'fragment-params', 'other-2.json')));
  // stale generic records: zz in model-params and model-figures, dead in model-equiv, a1 and zz in fragment-params
  assert.deepEqual(s.dropped.records, 6);
  // datasheet checks follow the shipped models; taxonomy is copied; model-status is never shipped
  assert.deepEqual(Object.keys(rd('datasheet-check.json').models).sort(), ['a1', 'b1']);
  assert.equal(rd('datasheet-check.json').count, 2);
  assert.ok(fs.existsSync(path.join(out, 'taxonomy.json')));
  assert.ok(!fs.existsSync(path.join(out, 'model-status')));
  // web-models: every shipped id; encrypted entries with no live generic stand-in (a2, k2: desktop only; a3 is st 'p'
  // only, not encrypted); every source whose models ship (the prefix rules of the ledger no longer drop anything)
  const wm = rd('web-models.json');
  assert.equal(wm.ids.length, 16);
  assert.deepEqual([...wm.encrypted].sort(), ['a2', 'k2']);
  assert.deepEqual(wm.rules.map(r => r.source), ['ghost', 'kicad', 'maker', 'open-a', 'open-part']);
  assert.deepEqual(wm.rules.map(r => r.origin), ['raw', 'kicad', 'raw', 'raw', 'raw']);
  // stats: counts by source and status, the live generic count, the encrypted split
  assert.deepEqual(s.unknownSources, ['ghost']);
  assert.deepEqual(s.allowedSources, [{ source: 'open-a', models: 5 }, { source: 'open-part', models: 3 }]);
  assert.equal(s.shippedSources.find(x => x.source === 'maker').models, 5);
  assert.equal(s.shippedSources.find(x => x.source === 'maker').status, 'not-allowed');
  assert.equal(s.shippedSources.find(x => x.source === 'ghost').status, 'unknown');
  assert.equal(s.generic, 7); // a1, b1, e1, p2, r1 (fits) and a4, e2 (equivalents); p1's fit ships but p1 is a non-part
  assert.deepEqual(s.encrypted, { total: 5, desktopOnly: 2 });
  // every kind of the source catalog gets the derived files, empty when nothing is left, so the page gets no 404
  assert.ok(fs.existsSync(path.join(out, 'model-params', 'other.json')) && fs.existsSync(path.join(out, 'model-figures', 'other.json')) && fs.existsSync(path.join(out, 'fragment-params', 'other.json')));
  assert.ok(fs.existsSync(path.join(out, 'model-params', 'jfet.json')) && fs.existsSync(path.join(out, 'model-figures', 'jfet.json')) && fs.existsSync(path.join(out, 'fragment-params', 'jfet.json')));
});

test('records over the file limit are split, and the first file names the number of parts', () => {
  const cut = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-web-cut-'));
  try {
    const at = f => JSON.parse(fs.readFileSync(path.join(cut, f), 'utf8'));
    buildWebCatalog(tmp, cut, path.join(tmp, 'ledger.json'));
    const whole = at('model-equiv/other.json').models;
    assert.ok(!fs.existsSync(path.join(cut, 'model-equiv', 'other-2.json')));
    buildWebCatalog(tmp, cut, path.join(tmp, 'ledger.json'), 60);
    const first = at('model-equiv/other.json');
    assert.ok(first.parts > 1 && first.part === 1, `parts ${first.parts}`);
    const all = { ...first.models };
    for (let i = 2; i <= first.parts; i++) Object.assign(all, at(`model-equiv/other-${i}.json`).models);
    assert.deepEqual(all, whole);
    assert.equal(at('model-equiv/index.json').kinds.other, first.parts);
  } finally { fs.rmSync(cut, { recursive: true, force: true }); }
});

test('a vendor card quoted inside a sentence is cut down to its name', () => {
  // the card behind a prefix, as an indexer took it for a description
  assert.equal(withoutCards('PSPICE: .MODEL QX_A PNP(IS=1.1E-14 NF=0.99 BR...'), 'PSPICE: .MODEL QX_A');
  assert.equal(withoutCards('original .SUBCKT AMP5 OUT GND S+ S- VCC'), 'original .SUBCKT AMP5');
  // a simulator message
  assert.equal(withoutCards('Check line .subckt cd1 rtc ctc rs vss; converted deck'), 'Check line .subckt cd1; converted deck');
  assert.equal(withoutCards('Model issue on line 2 : | .model m1 pmos level=14 tox=4e-9 ... | unrecognized parameter'), 'Model issue on line 2 : | .model m1| unrecognized parameter');
  assert.equal(withoutCards('missing `.MODEL DR` added (.MODEL DR D ( IS=2.2f RS=2.1 ), the next one)'), 'missing `.MODEL DR` added (.MODEL DR, the next one)');
  // our own sentences stay as they are
  for (const t of ['malformed .subckt header: catalog [C B E], header [3 1 2]', 'Mismatch of .subckt ... .ends statements!', '.model IXG1 NIGBT: PSpice IGBT models have no ngspice device.', 'Si 625mW 30V 1000mA pkg:TO-92']) assert.equal(withoutCards(t), t);
});

test('the shipped rows and the retired list quote no vendor card', () => {
  const { out } = catalogView(); const bad = [];
  const visit = (v, f) => { if (typeof v === 'string') { if (withoutCards(v) !== v) bad.push(`${f}: ${v.slice(0, 90)}`); } else if (v && typeof v === 'object') for (const x of Object.values(v)) visit(x, f); };
  for (const f of fs.readdirSync(out)) if (f.endsWith('.json')) visit(JSON.parse(fs.readFileSync(path.join(out, f), 'utf8')), f);
  assert.deepEqual(bad, []);
});

test('the notices page says what the web app runs', () => {
  const { stats } = catalogView(); const page = noticesPage(uiDir, stats, ledgerFile, '0.0.0-test');
  assert.ok(page.includes(`lists ${stats.kept.toLocaleString('en-US')} models. ${stats.generic.toLocaleString('en-US')} of them run on our own generic models.`));
  assert.ok(!page.includes('all from open sources') && !page.includes('are not included, and no'));
});

test('source keys', () => {
  assert.equal(sourceKey('raw', 'murata/x/y.lib'), 'murata');
  assert.equal(sourceKey('rawfix', 'cat/y.lib'), 'rawfix/cat');
  assert.equal(sourceKey('kicad', 'Diode/y.lib'), 'kicad');
});

test('the page says of a part what the web build says of its example', async () => {
  const { hasGeneric } = await import('../src/web/ownGeneric.ts');
  const q = { model: 'TPS54160_AVG', lib: 'ti-regulators/TPS54160/a.LIB', libSource: 'raw', title: 'TPS54160_AVG', pinout: 'COMP:l GND:b' };
  assert.equal(hasGeneric(q), false);
  assert.equal(hasGeneric({ ...q, equiv: { type: 'uc384x' } }), true);
  assert.equal(webExample(JSON.stringify({ parts: [{ id: 'U1', type: 'subckt', p: q }] })).needsVendor, true);
});

test('a web example never carries vendor model text; our generic data stays and is what the web app runs', () => {
  const rules = new Map(ledger.sources.map(s => [s.source, s])); // the ledger rules a caller may still pass; they decide nothing now
  // a vendor part with our equivalent keeps it and needs no warning (whatever source the vendor model came from)
  const withEquiv = { parts: [
    { id: 'U1', type: 'subckt', p: { model: 'uc3843', lib: 'bordodynov/UC3843.sub', libSource: 'raw', modelId: 'abc', equiv: { type: 'uc384x', approx: true, p: { iq_on: 0.01 } } } },
    { id: 'R1', type: 'res', p: { r: 1 } },
  ] };
  const a = webExample(JSON.stringify(withEquiv), rules);
  assert.equal(a.needsVendor, false);
  assert.equal(a.text, JSON.stringify(withEquiv)); // unchanged: the generic data stays, there is no vendor text to strip
  assert.equal(JSON.parse(a.text).parts[0].p.equiv.type, 'uc384x');
  // a vendor model with no generic data is flagged: the desktop app runs the vendor model, the web app has none
  const libOnly = { parts: [{ id: 'U1', type: 'subckt', p: { model: 'TPS40210Avg', lib: 'ti-regulators/TPS40210/SLUC088_tps40210avg.lib', libSource: 'raw', pinout: 'VOUT:r FB:l' } }] };
  const b = webExample(JSON.stringify(libOnly), rules);
  assert.equal(b.needsVendor, true);
  assert.equal(b.text, JSON.stringify(libOnly));
  // a part placed with fitted values (numeric parameters next to the model reference) has our generic model
  const fitted = { parts: [{ id: 'U1', type: 'opamp', p: { model: 'LM358', lib: 'ti-pspice/LM358.LIB', libSource: 'raw', modelId: 'm1', gbw: 1.2e6, avol: 1e5, pinmap: [0, 1, 2, 3, 4] } }] };
  assert.equal(webExample(JSON.stringify(fitted), rules).needsVendor, false);
  // an edited copy of a vendor model (p.modelText) is vendor model text: it is dropped at any sheet depth, and the
  // circuit is flagged because the desktop runs the copy while the web app does not have it
  const edited = { parts: [{ id: 'U1', type: 'diode', p: { model: 'D1', modelText: '.model D1 D(IS=1e-12)', r: 1 } }],
    sheets: [{ name: 'S1', doc: { parts: [{ id: 'U2', type: 'diode', p: { model: 'D2', modelText: '.model D2 D(IS=2e-12)' } }] } }] };
  const c = webExample(JSON.stringify(edited), rules);
  assert.equal(c.needsVendor, true);
  assert.ok(!c.text.includes('modelText') && !c.text.includes('.model D1') && !c.text.includes('.model D2'));
  const cd = JSON.parse(c.text);
  assert.equal(cd.parts[0].p.r, 1); // the rest of the part stays
  assert.equal(cd.sheets[0].doc.parts[0].p.model, 'D2');
  // a circuit with no vendor model is untouched; a file that is not JSON is returned as it is
  const plain = { parts: [{ id: 'R1', type: 'res', p: { r: 1000 } }] };
  assert.deepEqual(webExample(JSON.stringify(plain)), { text: JSON.stringify(plain), needsVendor: false });
  assert.deepEqual(webExample('not json'), { text: 'not json', needsVendor: false });
});

// One build of the repository catalog for the two tests below.
let repo = null;
function buildRepoCatalog() {
  if (repo) return repo;
  assert.ok(fs.existsSync(path.join(catalogDir, 'categories.json')), `repo catalog missing: ${catalogDir}`);
  assert.ok(fs.existsSync(ledgerFile), `licence ledger missing: ${ledgerFile}`);
  const out = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-web-repo-'));
  repo = { out, stats: buildWebCatalog(catalogDir, out, ledgerFile) };
  return repo;
}
after(() => { if (repo) fs.rmSync(repo.out, { recursive: true, force: true }); });
const norm = s => String(s).trim().replace(/\s+/g, ' ');

/** The catalog rows and generic records of a built web catalog, plus the ledger status of every row's source. */
function catalogView() {
  const { out, stats } = buildRepoCatalog();
  const rows = [], rowById = new Map();
  for (const f of fs.readdirSync(out).filter(f => /^models(-.*)?\.json$/.test(f))) {
    for (const e of JSON.parse(fs.readFileSync(path.join(out, f), 'utf8'))) { rows.push(e); rowById.set(e.id, e); }
  }
  const ledgerStatus = new Map(JSON.parse(fs.readFileSync(ledgerFile, 'utf8')).sources.map(s => [s.source, s.status]));
  const statusOf = r => ledgerStatus.get(sourceKey(r.source, r.file)) ?? 'unknown';
  const byKind = (dir) => { const m = new Map(); for (const f of fs.readdirSync(path.join(out, dir)).filter(f => f.endsWith('.json') && f !== 'index.json')) { const j = JSON.parse(fs.readFileSync(path.join(out, dir, f), 'utf8')); const k = j.kind ?? f.replace(/(-\d+)?\.json$/, ''); m.set(k, { ...m.get(k), ...j.models }); } return m; };
  return { out, stats, rows, rowById, statusOf, fits: byKind('model-params'), equivs: byKind('model-equiv') };
}

test('the repo catalog ships every catalog URL the page asks for at start, with source evidence for every record', () => {
  const { out, stats, rowById } = catalogView();
  const kinds = new Set();
  for (const f of fs.readdirSync(catalogDir).filter(f => /^models(-.*)?\.json$/.test(f))) {
    for (const e of JSON.parse(fs.readFileSync(path.join(catalogDir, f), 'utf8'))) if (e.kind) kinds.add(e.kind);
  }
  assert.ok(kinds.size > 0, 'no catalog kinds found');
  try {
    // every source's models and generic data ship, and no catalog row is dropped
    assert.equal(stats.kept, stats.total);
    // the description filter drops the vendor model lines the indexer copied into descriptions (cards, element lines,
    // continuations: 642 on this catalog); a regression that keeps element lines shows up here
    assert.equal(stats.dropped.descriptions, 642, 'the vendor-text description filter did not drop the expected 642 lines');
    // the licence ledger knows every source, and our corrected copies carry the strictest status of their originals
    assert.deepEqual(stats.unknownSources, [], 'sources missing from library/licenses/sources.json (run refresh-counts.mjs)');
    const ledgerRows = JSON.parse(fs.readFileSync(ledgerFile, 'utf8')).sources, statusBy = new Map(ledgerRows.map(s => [s.source, s.status]));
    const copies = ledgerRows.find(s => s.source === 'rawfix/dsfix'), madeFrom = {};
    for (const e of rowById.values()) if (sourceKey(e.source, e.file) === copies.source) { const k = sourceKey(e.original.source, e.original.file); madeFrom[k] = (madeFrom[k] || 0) + 1; }
    assert.deepEqual(copies.made_from, madeFrom, 'made_from is not the catalog\'s (run refresh-counts.mjs)');
    const origins = Object.keys(madeFrom).map(k => statusBy.get(k) ?? 'unknown');
    assert.equal(copies.status, origins.includes('not-allowed') ? 'not-allowed' : origins.includes('unknown') ? 'unknown' : 'allowed');
    assert.ok(stats.shippedSources.some(s => s.status === 'not-allowed' && s.models > 0), 'no not-allowed source ships');
    assert.ok(stats.shippedSources.some(s => s.status === 'unknown' && s.models > 0), 'no unknown source ships');
    assert.ok(stats.generic > 0 && stats.encrypted.desktopOnly > 0, 'no generic data / encrypted split');
    const urls = [];
    for (const k of [...kinds].sort()) for (const dir of ['model-params', 'fragment-params', 'model-equiv', 'model-figures']) urls.push(`catalog/${dir}/${k}.json`);
    const missing = urls.filter(u => !fs.existsSync(path.join(out, u.slice('catalog/'.length))));
    assert.deepEqual(missing, [], `catalog URLs the page asks for at start are missing: ${missing.join(', ')}`);
    for (const u of urls) {
      const j = JSON.parse(fs.readFileSync(path.join(out, u.slice('catalog/'.length)), 'utf8'));
      assert.ok(j.models && typeof j.models === 'object' && !Array.isArray(j.models), `${u} has no models object`);
    }
    // the rows and fragments are the source evidence of every generic record: a fit or equivalent ships only for a
    // shipped catalog row or a shipped fragment row
    const rows = new Set(), fragIds = new Set(JSON.parse(fs.readFileSync(path.join(catalogDir, 'fragments.json'), 'utf8')).map(e => e.id));
    for (const f of fs.readdirSync(out).filter(f => /^models(-.*)?\.json$/.test(f))) for (const e of JSON.parse(fs.readFileSync(path.join(out, f), 'utf8'))) rows.add(e.id);
    for (const k of [...kinds].sort()) {
      for (const id of Object.keys(JSON.parse(fs.readFileSync(path.join(out, 'model-params', `${k}.json`), 'utf8')).models)) {
        assert.ok(rows.has(id), `model-params ${k}: fit ${id} ships without a catalog row`);
      }
      for (const id of Object.keys(JSON.parse(fs.readFileSync(path.join(out, 'model-equiv', `${k}.json`), 'utf8')).models)) {
        assert.ok(rows.has(id) || fragIds.has(id), `model-equiv ${k}: equivalent ${id} ships without a catalog row or fragment row`);
      }
      for (const id of Object.keys(JSON.parse(fs.readFileSync(path.join(out, 'fragment-params', `${k}.json`), 'utf8')).models)) {
        assert.ok(fragIds.has(id), `${k}: fragment fit ${id} ships without a shipped fragments.json row`);
      }
    }
    // web-models: every catalog id ships; encrypted entries with no live generic stand-in are desktop only; every
    // shipped source has a rule (the library and the model lookup read it)
    const wm = JSON.parse(fs.readFileSync(path.join(out, 'web-models.json'), 'utf8'));
    assert.equal(wm.ids.length, stats.kept);
    assert.ok(wm.ids.every(id => rows.has(id)));
    const shippedSources = new Set(stats.shippedSources.map(s => s.source));
    assert.deepEqual(wm.rules.map(r => r.source).sort(), [...shippedSources].sort());
    assert.ok(wm.encrypted.length > 0, 'no encrypted desktop-only id in the repo catalog');
    assert.ok(wm.encrypted.every(id => rows.has(id)), 'web-models.json names an encrypted id that is not a shipped row');
    // the encrypted split follows live_cover.rs `class_of`: an encrypted catalog entry is a row with the catalog's
    // `encrypted` flag (a row whose st is 'p' alone is PSpice-passed, not encrypted); a row with a live generic
    // stand-in is not desktop only
    assert.ok(wm.encrypted.every(id => rowById.get(id)?.encrypted === true), 'web-models.json lists an id whose catalog row is not encrypted');
    const encRows = [...rowById.values()].filter(r => r.encrypted === true).length;
    assert.equal(stats.encrypted.total, encRows, 'encrypted total is not the count of encrypted catalog rows');
    assert.equal(stats.encrypted.desktopOnly, wm.encrypted.length);
    assert.ok(stats.encrypted.desktopOnly < stats.encrypted.total, 'no encrypted catalog row has a live generic stand-in');
  } finally { /* the shared build is removed in after() */ }
});

test('a web catalog built into tmp places and runs a part of a not-allowed source through the page model lookup', async () => {
  const { out, stats, rows, rowById, statusOf, fits, equivs } = catalogView();
  const notAllowed = r => statusOf(r) !== 'allowed' && r.encrypted !== true;
  // a fitted .model part of a not-allowed source: a model-params exact/approx record of its own kind
  let fitRow, fitRec;
  const kindOf = (m) => [...m.keys()].sort();
  for (const kind of kindOf(fits)) {
    for (const [id, rec] of Object.entries(fits.get(kind))) {
      const r = rowById.get(id);
      if (!r || r.kind !== kind || !notAllowed(r) || r.type === 'subckt') continue;
      if (!((rec.class === 'exact' || rec.class === 'approx') && rec.type && rec.params && Object.keys(rec.params).length)) continue;
      fitRow = r; fitRec = rec; break;
    }
    if (fitRow) break;
  }
  if (!fitRow) for (const kind of kindOf(fits)) { // a fitted subcircuit would do too
    for (const [id, rec] of Object.entries(fits.get(kind))) {
      const r = rowById.get(id);
      if (!r || r.kind !== kind || !notAllowed(r) || !((rec.class === 'exact' || rec.class === 'approx') && rec.type && rec.params)) continue;
      fitRow = r; fitRec = rec; break;
    }
    if (fitRow) break;
  }
  assert.ok(fitRow, 'the built web catalog has no fitted part of a not-allowed source');
  // a subcircuit of a not-allowed source with a stored (non-placeholder) equivalent of its own kind
  let eqRow, eqRec;
  for (const kind of kindOf(equivs)) {
    for (const [id, rec] of Object.entries(equivs.get(kind))) {
      const r = rowById.get(id);
      if (!r || r.kind !== kind || !notAllowed(r) || r.type !== 'subckt') continue;
      if (!rec.equiv || !rec.equiv.type || rec.equiv.type === 'nport') continue;
      eqRow = r; eqRec = rec; break;
    }
    if (eqRow) break;
  }
  assert.ok(eqRow, 'the built web catalog has no subcircuit with an equivalent from a not-allowed source');
  // the web build's own env and a fetch that serves the built catalog, as the hosted page reads it
  globalThis.__BS_WEB_ENV__ = { BASE_URL: 'https://app.bspicesim.com/', VITE_BS_WEB: '1' };
  globalThis.fetch = async (url) => {
    const u = new URL(String(url), 'https://app.bspicesim.com/');
    if (!u.pathname.startsWith('/catalog/')) return new Response('<html>not found</html>', { status: 404, headers: { 'content-type': 'text/html' } });
    const p = path.join(out, ...u.pathname.slice('/catalog/'.length).split('/'));
    if (!fs.existsSync(p) || !fs.statSync(p).isFile()) return new Response('<html>not found</html>', { status: 404, headers: { 'content-type': 'text/html' } });
    return new Response(fs.readFileSync(p, 'utf8'), { status: 200, headers: { 'content-type': 'application/json' } });
  };
  register('./web-env-hooks.mjs', import.meta.url);
  const fitsMod = await import('../src/panels/library/fits.ts');
  const equivsMod = await import('../src/panels/library/equivs.ts');
  const aliasesMod = await import('../src/panels/library/aliases.ts');
  const vm = await import('../src/web/vendorModels.ts');
  const aliases = await aliasesMod.loadAliases();
  const web = await vm.loadWebModels();
  assert.ok(web, 'the page could not read catalog/web-models.json');
  const resolve = (id) => aliasesMod.resolveAlias(id, aliases);
  const rowOf = (id) => rowById.get(id);

  // --- places the fitted part as the library does and runs the lookup: the generic values the live view and Simulate use
  const fit = await fitsMod.loadFit({ kind: fitRow.kind, id: fitRow.id });
  assert.ok(fit, `the page's fit lookup found no generic data for ${fitRow.mpn} (${fitRow.id}, source ${sourceKey(fitRow.source, fitRow.file)})`);
  assert.equal(fit.type, fitRec.type);
  assert.equal(fit.class, fitRec.class);
  assert.ok(fit.params && Object.keys(fit.params).length > 0, 'the fit carries no parameters');
  assert.ok(Object.values(fit.params).every(v => typeof v === 'number'), 'the fit carries values that are not generic numbers');
  const placed = { id: 'U1', type: fit.type, pins: [], p: { model: fitRow.mpn, lib: fitRow.file, libSource: fitRow.source, modelId: fitRow.id, ...fit.params } };
  assert.equal(vm.vendorState(placed, web, aliases, resolve), 'ok', 'the page reports a shipped not-allowed model as missing');
  assert.deepEqual(await vm.webModelNotices([placed], async () => aliases, resolve), [], 'the page still warns about a not-allowed model that has generic data');

  // --- places the subcircuit as the library does (equivPlacement: own pins, title, p.equiv) and runs the lookup: the
  //     equivalent the engine runs in the live view and web Simulate in place of the vendor subcircuit
  const all = await equivsMod.ensureAllEquivs();
  const rec = equivsMod.lookupIn(all, eqRow.id, resolve);
  assert.ok(rec, `the page's equivalent lookup found no generic data for ${eqRow.mpn} (${eqRow.id}, source ${sourceKey(eqRow.source, eqRow.file)})`);
  const sub = { id: 'U2', type: 'subckt', pins: [], p: { model: eqRow.mpn, lib: eqRow.file, libSource: eqRow.source, modelId: eqRow.id } };
  const ops = equivsMod.equivOps([sub], id => equivsMod.lookupIn(all, id, resolve));
  assert.equal(ops.length, 1, 'the page would not attach the equivalent to the subcircuit');
  assert.equal(ops[0].key, 'equiv');
  assert.equal(ops[0].value.type, eqRec.equiv.type);
  assert.equal(ops[0].value.approx, true);
  assert.deepEqual(ops[0].value.p, eqRec.equiv.p);
  assert.ok(Object.values(ops[0].value.p).every(v => typeof v === 'number'));
  const placedSub = { ...sub, p: { ...sub.p, ...equivsMod.equivPlacement({ mpn: eqRow.mpn }, 'Anode:l Cathode:r', rec) } };
  assert.equal(equivsMod.equivState(placedSub.p.equiv, rec), 'same');
  assert.equal(vm.vendorState(placedSub, web, aliases, resolve), 'ok');
  assert.deepEqual(await vm.webModelNotices([placedSub], async () => aliases, resolve), []);
  // the per-kind loader the page uses on placement (ensureEquivs(kind)) has it too
  assert.ok(equivsMod.lookupIn(await equivsMod.ensureEquivs(eqRow.kind), eqRow.id, resolve), 'ensureEquivs(kind) lost the equivalent');

  // --- "or none": a shipped not-allowed model with no fit and no equivalent resolves to nothing (never to vendor text)
  let noneRow;
  for (const r of rows) {
    if (!notAllowed(r) || !r.kind) continue;
    if (fits.get(r.kind)?.[r.id] || equivs.get(r.kind)?.[r.id]) continue;
    noneRow = r; break;
  }
  assert.ok(noneRow, 'every not-allowed model has generic data (the "none" branch is untested)');
  assert.equal(await fitsMod.loadFit({ kind: noneRow.kind, id: noneRow.id }), undefined);
  assert.equal(equivsMod.lookupIn(await equivsMod.ensureEquivs(noneRow.kind), noneRow.id, resolve), undefined);
  assert.equal(vm.vendorState({ id: 'U3', type: 'subckt', pins: [], p: { modelId: noneRow.id } }, web, aliases, resolve), 'ok');

  // --- a vendor model file with no catalog id (four examples): no vendor text ships, so it is missing unless it carries its own data
  const fileOnly = { id: 'U6', type: 'subckt', pins: [[0, 0]], p: { model: 'X', lib: noneRow.file, libSource: noneRow.source } };
  assert.equal(vm.vendorState(fileOnly, web, aliases, resolve), 'missing');
  assert.deepEqual((await vm.webModelNotices([fileOnly], async () => aliases, resolve)).map(d => d.code), ['W_WEB_MODEL']);
  assert.equal(vm.vendorState({ ...fileOnly, p: { ...fileOnly.p, equiv: { type: 'uc384x' } } }, web, aliases, resolve), 'ok');

  // --- encrypted: a catalog entry with no live generic stand-in is desktop only, with its warning
  const desktopOnly = web.encrypted.values().next().value;
  assert.ok(desktopOnly, 'web-models.json has no encrypted desktop-only id');
  assert.ok(rowById.has(desktopOnly), 'web-models.json lists an encrypted id that is not a shipped catalog row');
  assert.equal(vm.vendorState({ id: 'U4', type: 'subckt', pins: [], p: { modelId: desktopOnly } }, web, aliases, resolve), 'encrypted');
  const notices = await vm.webModelNotices([{ id: 'U4', type: 'subckt', pins: [], p: { modelId: desktopOnly } }], async () => aliases, resolve);
  assert.equal(notices.length, 1);
  assert.equal(notices[0].code, 'W_WEB_ENCRYPTED');
  // and an encrypted entry that does have a live generic stand-in is not desktop only
  const withStandIn = [...web.encrypted].length < rows.length ? rows.find(r => (r.encrypted === true || r.st === 'e' || r.st === 'p') && !web.encrypted.has(r.id)) : undefined;
  if (withStandIn) {
    assert.equal(vm.vendorState({ id: 'U5', type: 'subckt', pins: [], p: { modelId: withStandIn.id } }, web, aliases, resolve), 'ok');
  }
  // the proof rows are from not-allowed sources, and their data ships for that source
  assert.notEqual(statusOf(fitRow), 'allowed');
  assert.notEqual(statusOf(eqRow), 'allowed');
  assert.ok(stats.shippedSources.some(s => s.source === sourceKey(fitRow.source, fitRow.file) && s.status === 'not-allowed'));
});

test('no line of vendor model text is in the emitted web catalog or the web examples', async (t) => {
  const { out, stats, rows } = catalogView();
  // the vendor model files: BSPICE_MODELS (with library/raw under it, the documented read-only copy) or the repository's
  // library/raw. Without them the scan cannot run and says so (it never passes silently).
  const roots = [process.env.BSPICE_MODELS && path.join(process.env.BSPICE_MODELS, 'library', 'raw'), path.join(uiDir, '..', 'library', 'raw')].filter(Boolean);
  const rawRoot = roots.find(d => { try { return fs.statSync(d).isDirectory() && fs.readdirSync(d).length > 0; } catch { return false; } });
  if (!rawRoot) return t.skip('vendor model files not found: set BSPICE_MODELS (whose library/raw holds them) or provide library/raw. The vendor-text scan did not run.');
  const ledgerStatus = new Map(JSON.parse(fs.readFileSync(ledgerFile, 'utf8')).sources.map(s => [s.source, s.status]));
  const sourceOf = r => sourceKey(r.source, r.file);
  const rawFile = (r) => path.join(rawRoot, ...String(r.file ?? '').split('/'));
  const isNotAllowed = r => (ledgerStatus.get(sourceOf(r)) ?? 'unknown') !== 'allowed';

  /** The SPICE definition block of a vendor model ("line" is the catalog's line of its .SUBCKT / .MODEL card). */
  function definition(row) {
    let lines;
    try { lines = fs.readFileSync(rawFile(row), 'utf8').split(/\r?\n/); } catch { return []; }
    const isSub = l => /^\s*\.subckt\b/i.test(l), isModel = l => /^\s*\.model\b/i.test(l);
    let i = typeof row.line === 'number' && row.line >= 1 ? row.line - 1 : -1;
    if (i < 0 || i >= lines.length || !(isSub(lines[i]) || isModel(lines[i]))) {
      // fall back to the card that names the part (a row without a line, or a line that moved in another vendor copy)
      const name = String(row.mpn ?? '');
      const at = lines.findIndex(l => (isSub(l) || isModel(l)) && new RegExp(`\\s${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(\\s|$)`, 'i').test(l));
      if (at >= 0) i = at;
    }
    if (i < 0 || i >= lines.length) return [];
    if (isSub(lines[i])) {
      const out = [lines[i]];
      for (let j = i + 1; j < lines.length && j < i + 800; j++) { if (/^\s*\.ends\b/i.test(lines[j])) break; out.push(lines[j]); }
      return out;
    }
    if (isModel(lines[i])) {
      const out = [lines[i]];
      for (let j = i + 1; j < lines.length && j < i + 80 && /^\s*[+*]/.test(lines[j]); j++) out.push(lines[j]);
      return out;
    }
    return [];
  }
  const vendorLines = new Set();
  const addModel = (row) => {
    const got = definition(row);
    for (const l of got) {
      const n = norm(l);
      // the definition's cards, elements and parameter lines; a comment header is metadata, not model text
      if (n.length >= 8 && !n.startsWith('*') && !/^\.ends?\b/i.test(n)) vendorLines.add(n);
    }
    return got.length;
  };
  // a spread of not-allowed models: one per kind whose file is here, plus the fitted and equivalent parts the proof
  // test looks up, plus the vendor models the examples name
  const seen = new Set(); const picked = [];
  const byKind = new Map();
  for (const r of rows) {
    if (!isNotAllowed(r) || r.encrypted === true || r.st === 'e' || r.st === 'p') continue;
    if (!byKind.has(r.kind)) byKind.set(r.kind, r);
  }
  for (const r of [...byKind.values()]) if (fs.existsSync(rawFile(r))) { picked.push(r); seen.add(r.id); }
  for (const kind of ['comparator', 'diode', 'other', 'regulator']) {
    const r = rows.find(x => x.kind === kind && isNotAllowed(x) && x.encrypted !== true && x.st !== 'e' && x.st !== 'p' && fs.existsSync(rawFile(x)));
    if (r && !seen.has(r.id)) { picked.push(r); seen.add(r.id); }
  }
  // the vendor models the examples name: resolved to their catalog rows by modelId or by (lib, model)
  const exampleFiles = [];
  (function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else if (e.name.endsWith('.bsc')) exampleFiles.push(p); } })(examplesDir);
  const exampleRows = new Map();
  for (const f of exampleFiles) {
    let d; try { d = JSON.parse(fs.readFileSync(f, 'utf8')); } catch { continue; }
    for (const p of d.parts ?? []) {
      const q = p.p ?? {};
      let row = q.modelId ? rows.find(r => r.id === q.modelId) : undefined;
      if (!row && q.lib) row = rows.find(r => r.file === q.lib && (r.mpn === q.model || r.mpn.toUpperCase() === String(q.model ?? '').toUpperCase()));
      if (row && !seen.has(row.id) && fs.existsSync(rawFile(row))) { seen.add(row.id); picked.push(row); exampleRows.set(row.id, row); }
    }
  }
  assert.ok(picked.length >= 8, `the scan picked only ${picked.length} vendor models`);
  for (const r of picked) addModel(r);
  assert.ok(vendorLines.size >= 50, `only ${vendorLines.size} vendor model lines to scan for; the scan would be vacuous`);

  // --- scan every emitted catalog file: each string value, split into lines, against the vendor definition lines
  const hits = [];
  const scanJson = (label, text) => {
    let doc; try { doc = JSON.parse(text); } catch { hits.push([label, '(not JSON, cannot scan)']); return; }
    const visit = (v) => {
      if (typeof v === 'string') {
        if (v.length < 8) return;
        if (vendorLines.has(norm(v))) { hits.push([label, norm(v).slice(0, 120)]); return; }
        if (v.includes('\n')) for (const l of v.split(/\r?\n/)) { if (l.trim().length >= 8 && vendorLines.has(norm(l))) hits.push([label, norm(l).slice(0, 120)]); }
      } else if (Array.isArray(v)) for (const x of v) visit(x);
      else if (v && typeof v === 'object') for (const x of Object.values(v)) visit(x);
    };
    visit(doc);
  };
  const catalogFiles = [];
  (function walk(d, base = '') { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p, base + e.name + '/'); else catalogFiles.push(base + e.name); } })(out);
  assert.equal(catalogFiles.length, Object.keys(stats.files).length, 'emitted catalog file count differs from stats.files');
  for (const rel of catalogFiles) scanJson(rel, fs.readFileSync(path.join(out, rel), 'utf8'));

  // --- scan the notices page and every example as the web build serves it
  const notices = noticesPage(uiDir, stats, ledgerFile, '0.0.0-test');
  for (const l of vendorLines) if (notices.includes(l)) hits.push(['notices.html', l.slice(0, 120)]);

  let vendorExamples = 0, genericExamples = 0, needsVendorExamples = 0;
  for (const f of exampleFiles) {
    const raw = fs.readFileSync(f, 'utf8');
    const r = webExample(raw);
    const rel = 'examples/' + path.relative(examplesDir, f).split(path.sep).join('/');
    assert.ok(!r.text.includes('modelText'), `${rel}: an example output still carries modelText`);
    scanJson(rel, r.text);
    const d = JSON.parse(raw); const dd = JSON.parse(r.text);
    for (const p of d.parts ?? []) {
      const q = p.p ?? {};
      if (q.lib === undefined && q.modelId === undefined && q.modelText === undefined) continue;
      vendorExamples++;
      const hasGeneric = q.equiv !== undefined || Object.keys(q).some(k => !['model', 'modelId', 'modelLine', 'modelText', 'lib', 'libSource', 'title', 'pinout', 'pinmap', 'equiv', 'color', 'temp', 'dtemp', 'mult', 'area', 'r1', 'r2', 'sliders', 'userModel', 'note'].includes(k) && q[k] !== null && typeof q[k] !== 'string');
      assert.equal(r.needsVendor, !hasGeneric, `${rel}: needsVendor is wrong for a vendor part with generic=${hasGeneric}`);
      // our generic data (the equivalent) stays on the served example, whatever the source of the vendor model
      const outPart = dd.parts.find(x => x.id === p.id);
      if (q.equiv !== undefined) { genericExamples++; assert.deepEqual(outPart.p.equiv, q.equiv, `${rel}: the example lost its stored equivalent`); }
      else if (!hasGeneric) needsVendorExamples++;
    }
  }
  assert.ok(vendorExamples >= 8, `only ${vendorExamples} vendor example parts found`);
  assert.ok(genericExamples >= 4, `only ${genericExamples} examples with our equivalent found`);
  assert.ok(needsVendorExamples >= 4, `only ${needsVendorExamples} examples flagged as needing the vendor model`);

  // --- no line of vendor model text anywhere: report what was found, with the file and the line
  assert.equal(hits.length, 0, `vendor model text found in the web bundle (${picked.length} not-allowed models, ${vendorLines.size} definition lines scanned):\n${hits.slice(0, 20).map(([f, l]) => `  ${f}: ${l}`).join('\n')}`);
});
