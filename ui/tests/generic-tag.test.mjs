// The Generic tag (V11, panels/library/generic.ts, GenericTag.tsx): which models and placed parts run on our own model,
// with which error, and what the tooltip says in the desktop app and in the browser. The figures come from the stored
// records: a pin-loading stand-in stores an error of 0 and must never show one, a deviation in verification tolerances is
// no percentage, and a part whose values were changed loses the figure of the fit.
// Run: node --test ui/tests/generic-tag.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());

const FILES = {
  'model-params/npn.json': { kind: 'npn', models: {
    fitted: { type: 'npn', class: 'approx', params: { bf: 100, is: 1e-14 }, fit_err: { hfe: 0.012, vbe: 0.003 } },
    card: { type: 'npn', class: 'exact', params: { bf: 200 }, dev: { pass: true, worst: 0.93 } },
    mapped: { type: 'npn', class: 'approx', params: { bf: 300 }, dev: { pass: false, worst: 421155 } },
  } },
  'model-params/other.json': { kind: 'other', models: { left: { type: '', class: 'accurate-only', params: {} } } },
  'model-equiv/other.json': { kind: 'other', models: {
    cap: { equiv: { type: 'cap', p: { c: 1e-7 } }, err: 0.0004, how: 'capacitor' },
    load: { equiv: { type: 'nport', p: { g0_n: 1e-7 } }, err: 0, how: 'generic loading model' },
    gate: { equiv: { type: 'gate', variant: 'lut3x1', p: {} }, err: 0, how: 'truth table' },
    left: { equiv: { type: 'ind', p: { l: 1e-6 } }, err: 0.31, how: 'inductor' },
  } },
};
const asked = [];
globalThis.fetch = async url => {
  const name = String(url).split('/catalog/')[1] ?? '';
  asked.push(name);
  const j = FILES[name];
  return { ok: !!j, status: j ? 200 : 404, headers: { get: () => (j ? 'application/json' : 'text/html') }, json: async () => j };
};
const G = await vite.ssrLoadModule('/src/panels/library/generic.ts');
const F = await vite.ssrLoadModule('/src/panels/library/fits.ts');
const E = await vite.ssrLoadModule('/src/panels/library/equivs.ts');

const row = (id, kind = 'npn', card = 'model') => ({ id, kind, card, dialect: 'SPICE' });
const label = g => (g ? G.genericLabel(g) : null);

test('nothing is said before the records are in, each kind is asked for once, and the tag redraws', async () => {
  const before = G.genericSeen.value;
  assert.equal(G.genericOfModel(row('fitted')), null);
  assert.equal(G.genericOfModel(row('fitted')), null);
  await F.ensureFits('npn');
  assert.equal(asked.filter(a => a === 'model-params/npn.json').length, 1);
  assert.ok(G.genericSeen.value > before);
  assert.equal(label(G.genericOfModel(row('fitted'))), 'Generic 1.2 %');
});

test('a vendor card mapped one to one has no tag, a mapped one with known gaps has no made-up figure', () => {
  assert.equal(G.genericOfModel(row('card')), null);
  assert.equal(label(G.genericOfModel(row('mapped'))), 'Generic');
  assert.equal(G.genericOfModel(row('unknown')), null);
  assert.equal(G.genericOfModel({ ...row('fitted'), dialect: 'BSPART' }), null);
});

test('stand-ins: a figure for a fit, none for logic, and pin loading is named as such, never as an error of 0', async () => {
  await F.ensureFits('other'); await E.ensureEquivs('other');
  const of = id => label(G.genericOfModel(row(id, 'other', 'subckt')));
  assert.equal(of('cap'), 'Generic < 0.1 %');
  assert.equal(of('load'), 'Loads pins only');
  assert.equal(of('gate'), 'Generic');
  assert.equal(of('left'), 'Generic 31 %', 'an accurate-only fit does not hide the stand-in');
  assert.equal(G.genericOfModel(row('cap', 'other', 'model')), null, 'only a subcircuit has a stand-in');
});

test('a placed part: the fit it carries, its stand-in, changed values and an edited copy', () => {
  const part = (p, type = 'npn') => label(G.genericOfPart({ type, p }, ['npn']));
  assert.equal(part({ modelId: 'fitted', bf: 100, is: 1e-14 }), 'Generic 1.2 %');
  assert.equal(part({ modelId: 'fitted', bf: 150, is: 1e-14 }), 'Generic');
  assert.equal(part({ modelId: 'fitted', bf: 100, is: 1e-14, modelText: '.model x npn' }), 'Generic');
  assert.equal(part({ modelId: 'card', bf: 200 }), null);
  assert.equal(part({ bf: 100 }), null, 'a plain part names no vendor model');
  assert.equal(part({ modelId: 'x', equiv: { type: 'cap', p: {}, err: 0.05, approx: true } }, 'subckt'), 'Generic 5.0 %');
  assert.equal(part({ modelId: 'x', equiv: { type: 'nport', p: {}, err: 0, approx: true } }, 'subckt'), 'Loads pins only');
  assert.equal(part({ modelId: 'x' }, 'subckt'), null);
});

test('error text', () => {
  assert.deepEqual([0, 0.0009, 0.001, 0.0123, 0.0994, 0.0996, 0.4, 9.99, 903].map(G.errText), ['< 0.1 %', '< 0.1 %', '0.1 %', '1.2 %', '9.9 %', '10 %', '40 %', '999 %', '> 999 %']);
});

test('the tooltip is true in each app, and short', () => {
  const g = { kind: 'fit', err: 0.012 };
  assert.equal(G.genericTip(g, true), 'Live view runs our generic model, fit error 1.2 %. Simulate runs the vendor model.');
  assert.equal(G.genericTip(g, false), 'Live view and Simulate run our generic model, fit error 1.2 %. The desktop app simulates the vendor model.');
  assert.equal(G.genericTip(g, true, true), 'Live view runs our generic model, fit error 1.2 %. The vendor model needs PSpice.');
  for (const k of [g, { kind: 'fit' }, { kind: 'logic' }, { kind: 'pins' }]) for (const d of [true, false]) assert.ok(G.genericTip(k, d).length <= 120, G.genericTip(k, d));
});

test('the pinned live card carries the tag', async () => {
  const P = await vite.ssrLoadModule('/src/editor/pinCards.ts');
  const m = p => P.cardModel({ id: 'Q1', type: 'npn', pins: [[0, 0], [1, 1], [2, 2]], p }, null, false).generic;
  assert.equal(m({ modelId: 'fitted', bf: 100, is: 1e-14 }), 'Generic 1.2 %');
  assert.equal(m({ bf: 100 }), '');
});

test('the web app never says that its Simulate runs the vendor model', async () => {
  const { webGenericNotice } = await import('../src/panels/library/noticeText.ts');
  const d = (message, fix) => ({ severity: 'warning', code: 'W_LIVE_GENERIC', message, fix, parts: ['C1'], at: [], time: null, source: 'wasm' });
  // the sentences come from the live engine (j6 holds them equal to the WASM engine's), so a reworded notice fails here
  const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
  const box = (n, p) => ({ id: 'C1', type: 'subckt', pins: Array.from({ length: n }, (_, i) => [0, 2 * i]), p });
  const saidOf = part => new JsEngine().load({ bsc: 1, name: 'n', parts: [part, { id: 'G', type: 'gnd', pins: [[0, 0]] }], wires: [], labels: [], probes: [] })
    .filter(x => x.code === 'W_LIVE_GENERIC').map(x => x.message);
  const said = [
    ...saidOf(box(2, { model: 'CAPX', equiv: { type: 'cap', p: { c: 1e-7 }, approx: true, how: 'capacitor 0.1 uF' } })),
    ...saidOf(box(8, { model: 'UCC27211', pinout: 'HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b' })),
  ];
  assert.equal(said.length, 2);
  for (const t of said) {
    const w = webGenericNotice(d(t, "Press Simulate for the vendor model. The live view's cap is only a fit to it."));
    assert.ok(!/Simulate runs|live view|runs live/.test(w.message) && w.message.endsWith('The desktop app simulates the vendor model.'), w.message);
    assert.equal(w.fix, 'Use the desktop app for the vendor model.');
  }
  assert.equal(webGenericNotice(d(said[0], 'Press Simulate for the vendor model itself. The live view only loads the pins (supply current).')).fix, 'This app only loads its pins. Use the desktop app for the vendor model.');
  // a box with no generic model: the web app has no ngspice
  const [bare] = new JsEngine().load({ bsc: 1, name: 'n', parts: [box(3, { model: 'ODDCHIP', lib: 'a/x.lib', pinout: 'A:l B:r C:b' }), { id: 'G', type: 'gnd', pins: [[0, 0]] }], wires: [], labels: [], probes: [] }).filter(x => x.code === 'E_MODEL');
  // the sentence of the script engine, then the one of the Rust engine (devices/subckt.rs), which words it differently
  for (const m of [bare.message, 'C1 (vendor model ODDCHIP from a/x.lib) is accurate-only. The live view leaves its pins open. Simulate runs it in ngspice.']) {
    const b = webGenericNotice({ ...d(m, bare.fix), code: 'E_MODEL' });
    assert.deepEqual([b.message, b.fix], ['C1 (vendor model ODDCHIP from a/x.lib) has no generic model. Its pins are open. The desktop app simulates it.', 'Use the desktop app for the vendor model.']);
  }
  const other = { ...d('x Simulate runs the vendor model.', 'y'), code: 'W_NO_MODEL' }; assert.equal(webGenericNotice(other), other);
});
