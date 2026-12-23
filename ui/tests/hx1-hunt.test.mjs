// Hunt HX1 (1.0.0, schematic editor, labels, panels): regression tests for the bugs it fixed.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
// a minimal browser for modules that touch window / document / storage when they load (the library's catalog.ts)
const noop = () => {};
const stub = () => new Proxy(function () {}, { get: (t, k) => (k === Symbol.toPrimitive ? () => '' : k === 'style' ? {} : stub()), apply: () => stub(), set: () => true });
if (!globalThis.window) {
  globalThis.window = globalThis;
  Object.assign(globalThis, { addEventListener: noop, removeEventListener: noop, document: stub(), localStorage: { getItem: () => null, setItem: noop, removeItem: noop }, sessionStorage: { getItem: () => null, setItem: noop }, matchMedia: () => ({ matches: false, addEventListener: noop }), requestAnimationFrame: noop, location: { search: '', href: 'http://localhost/', hash: '', pathname: '/', origin: 'http://localhost' } });
}
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
// the app modules loaded here leave timers running (the catalog loader): end the process once the tests are done
after(async () => { await vite.close(); setTimeout(() => process.exit(), 500).unref(); });
const load = f => vite.ssrLoadModule(f);
const plain = s => s.replace(/[\u2060\s]+/g, ' ').trim();

// HX1-1: a capacitor or inductor saved without its value runs the engine's default (1 µF, 1 mH: passive_x.rs, passive.rs),
// which the canvas label and the Inspector show; the Measurements row showed the palette's placing default (10 µF, 10 mH).
test('HX1-1 Measurements shows the value that runs for a part without one', async () => {
  const { valueOf } = await load('/src/panels/measurements/valueOf.ts');
  const { valueText } = await load('/src/editor/geometry.ts');
  for (const [type, want] of [['cap', '1 µF'], ['ind', '1 mH'], ['res', '1 kΩ'], ['vdc', '5 V']]) {
    const part = { id: 'X1', type, pins: [[0, 0], [4, 0]], p: {} };
    assert.equal(plain(valueOf(part)), want, type);
    assert.equal(plain(valueOf(part)), plain(valueText(part)), type + ' against the canvas label');
  }
  assert.equal(plain(valueOf({ id: 'C1', type: 'cap', p: { c: 4.7e-6 } })), '4.7 µF');
});

// HX1-2: the library search found 284 models for "10uF" and none for "10µF" (the app writes values with µ); "µA741"
// found the UA741 models only through the typo pass. The micro sign (µ, μ) now searches as the u it is typed as.
test('HX1-2 library search: µ, μ and u find the same models', async () => {
  const cat = await load('/src/panels/library/catalog.ts');
  const saved = cat.models.peek();
  try {
    cat.models.value = [
      { mpn: 'GRM21BR61E106KA73', desc: 'Ceramic capacitor 10uF 25V X5R 0805', mfr: 'Murata', dialect: 'SPICE', type: 'cap' },
      { mpn: 'C0805X106', desc: 'MLCC 10 µF 16 V', mfr: 'Kemet', dialect: 'SPICE', type: 'cap' },
      { mpn: 'UA741', desc: 'Op-amp', mfr: 'TI', dialect: 'PSpice', type: 'opamp' },
      { mpn: 'µA709', desc: 'Op-amp', mfr: 'Fairchild', dialect: 'SPICE', type: 'opamp' },
    ].map(cat.normalise);
    const hits = q => cat.filterModels(q, null, ['All']).map(m => m.mpn);
    assert.deepEqual(hits('10µF'), hits('10uF'));
    assert.deepEqual(hits('10μF'), hits('10uF'));
    assert.deepEqual(hits('10uF'), ['GRM21BR61E106KA73']);
    assert.deepEqual(hits('10 µF'), hits('10 uF'));
    assert.ok(hits('10 µF').includes('C0805X106'));
    assert.equal(hits('µA741')[0], 'UA741');
    assert.equal(hits('ua709')[0], 'µA709');
  } finally { cat.models.value = saved; }
});

// HX1-4: the example "Dead-time generator driving a half-bridge" had its HIN probe on no net (at [12,21], beside the HIN
// label at [11,21] after the examples were redrawn): its trace was empty and every readout "–". Every voltage probe of
// every example must sit on a net point (a pin, a wire end, a label, a flag, a port, a module pin).
test('HX1-4 every example voltage probe sits on a net point', async () => {
  const fs = await import('node:fs');
  const root = path.join(here, '..', '..', 'examples');
  const files = [];
  const walk = d => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) { if (e.name !== '_src') walk(p); } else if (e.name.endsWith('.bsc')) files.push(p); } };
  walk(root);
  const bad = [];
  const check = (d, f, where) => {
    const pts = new Set(), k = (x, y) => x + ',' + y;
    for (const p of d.parts || []) for (const q of p.pins || []) pts.add(k(q[0], q[1]));
    for (const w of d.wires || []) { pts.add(k(w[0], w[1])); pts.add(k(w[2], w[3])); }
    for (const l of [...(d.labels || []), ...(d.power || []), ...(d.globals || []), ...(d.ports || [])]) if (l.at) pts.add(k(l.at[0], l.at[1]));
    for (const s of d.sheets || []) {
      for (const pin of s.pins || []) pts.add(k(pin.side === 'l' ? s.at[0] : pin.side === 'r' ? s.at[0] + s.size[0] : s.at[0] + pin.offset, pin.side === 't' ? s.at[1] : pin.side === 'b' ? s.at[1] + s.size[1] : s.at[1] + pin.offset));
      if (s.doc) check(s.doc, f, where + '/' + s.id);
    }
    for (const p of d.probes || []) if (p.at && (!p.kind || p.kind === 'v' || p.kind === 'vd') && !pts.has(k(p.at[0], p.at[1]))) bad.push(`${path.relative(root, f)}${where}: probe ${p.label} at ${p.at}`);
  };
  for (const f of files) check(JSON.parse(fs.readFileSync(f, 'utf8')), f, '');
  assert.ok(files.length >= 900, String(files.length));
  assert.deepEqual(bad, []);
});

// HX1-5: "Checked against datasheet" showed the part-check program's spec ids ("vth outside the sheet's limits", rows "vth",
// "rds", "lvih") for 15 of the 22 kinds of spec in ui/public/catalog/datasheet-check.json, and ohms as "6.4 mohm".
test('HX1-5 every datasheet-check spec has a name, ohms are written Ω', async () => {
  const fs = await import('node:fs');
  const ds = await load('/src/panels/library/dsCheckStore.ts');
  const recs = JSON.parse(fs.readFileSync(path.join(here, '..', 'public', 'catalog', 'datasheet-check.json'), 'utf8')).models;
  const ids = new Set(Object.values(recs).flatMap(r => r.s.map(s => s.i)));
  assert.ok(ids.size >= 7, String(ids.size));
  assert.deepEqual([...ids].filter(i => !ds.SPEC_LABEL[i]), []);
  // every spec id the part-check program writes (its stage tables, 21 Nov), also the ones no record carries yet: a new
  // kind of check must bring its name, or the Inspector shows the raw id ('svfb' did)
  const PROGRAM = ['vos', 'iq', 'gbw', 'sr', 'hfe', 'vcesat', 'vbesat', 'vf', 'ir', 'vz', 'vth', 'rds', 'cvos', 'ciq', 'ctpd',
    'lvih', 'lvil', 'lvoh', 'lvol', 'ltpd', 'ivce', 'ivth', 'lvf', 'octr', 'jidss', 'jvgsoff', 'tigt', 'tvgt', 'vref', 'ttrig',
    'tthr', 'tiq', 'svfb', 'sfsw', 'riq', 'rdrop', 'rvout'];
  assert.deepEqual(PROGRAM.filter(i => !ds.SPEC_LABEL[i]), []);
  // a name is words, not the id again
  assert.deepEqual(Object.entries(ds.SPEC_LABEL).filter(([i, l]) => !l || l === i || !/[A-Z ]/.test(l)).map(([i]) => i), []);
  assert.equal(ds.fmtSI(0.0064, 'ohm'), '6.4 mΩ');
  assert.equal(ds.fmtSI(0.000097, 'V'), '97 µV');
  const c = { c: 1, d: '', o: 'FLAG', v: '', k: '', t: '', u: '', h: '', n: 0, s: [{ i: 'vth', r: 'FLAG', u: 'V', m: 0.59, lo: 1, hi: 2.5, p: 2 }] };
  assert.equal(ds.checkSentence(c), "Gate threshold voltage outside the sheet's limits.");
});

// HX1-8: three examples carried the same net label twice at one point (V5 and V33 of the power-good sequencing buck, FB,
// VIN): two flags drawn on top of each other (the sequencing buck's V5 pointed up and right at once).
test('HX1-8 no example has the same net label twice at one point', async () => {
  const fs = await import('node:fs');
  const root = path.join(here, '..', '..', 'examples');
  const bad = [];
  const walkDir = d => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) { if (e.name !== '_src') walkDir(p); } else if (e.name.endsWith('.bsc')) walkDoc(JSON.parse(fs.readFileSync(p, 'utf8')), path.relative(root, p)); } };
  const walkDoc = (d, where) => {
    const seen = new Set();
    for (const l of d.labels || []) { const k = `${l.name}@${l.at}`; if (seen.has(k)) bad.push(`${where}: ${k}`); seen.add(k); }
    for (const s of d.sheets || []) if (s.doc) walkDoc(s.doc, `${where}/${s.id}`);
  };
  walkDir(root);
  assert.deepEqual(bad, []);
});

// HX1-9: the label tool clicked twice on one point (or a repeated label op) put a second identical label there: two flags
// drawn over each other with one id, as found in three examples (HX1-8). The second one changes nothing now.
test('HX1-9 a net label that is already at the point is not added again', async () => {
  const { applyOp } = await load('/src/editor/docops.ts');
  const d0 = { bsc: 1, name: 't', sim: {}, parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }], wires: [], labels: [], probes: [] };
  const d1 = applyOp(d0, { op: 'label', name: 'OUT', at: [4, 0] }).doc;
  const r2 = applyOp(d1, { op: 'label', name: 'OUT', at: [4, 0] });
  assert.equal(r2.doc.labels.length, 1);
  assert.equal(r2.doc, d1, 'no new document: no undo step');
  assert.equal(applyOp(d1, { op: 'label', name: 'IN', at: [4, 0] }).doc.labels.length, 2, 'another name at the point is still added');
  assert.equal(applyOp(d1, { op: 'label', name: 'OUT', at: [0, 0] }).doc.labels.length, 2, 'the same name elsewhere is still added');
});

// HX1-10: a build without app_info and without VITE_BS_VERSION (any browser build but the deployed web app, or the desktop
// app when app_info fails) named itself 0.2.1 in About and Report a problem, a literal left from 0.2. It now says the
// package.json version it was built from (vite.config.ts defines __BS_VERSION__).
test('HX1-10 the browser build names its own version', async () => {
  const fs = await import('node:fs');
  const pkg = JSON.parse(fs.readFileSync(path.join(here, '..', 'package.json'), 'utf8')).version;
  const { appInfo, builtVersion } = await load('/src/agent/desktop-shell.ts');
  assert.equal(builtVersion(), pkg);
  assert.equal(appInfo.peek().version, pkg);
  assert.doesNotMatch(fs.readFileSync(path.join(here, '..', 'src', 'agent', 'desktop-shell.ts'), 'utf8'), /'0\.2\.1'/);
});
