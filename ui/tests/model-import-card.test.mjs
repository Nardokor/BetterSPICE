// The "Model found" card's figures (ui/src/panels/import/modelCard.ts) from the backend's real answer: the fixtures are
// `bspice models import` output for crates/bs-cli/tests/fixtures/model-import (qdemo.lib + qdemo.asy, plain_nmos.lib +
// picture.svg), the same JSON the desktop command import_model returns.
// Run: node --test ui/tests/model-import-card.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const server = await createServer({ root: path.join(here, '..'), logLevel: 'silent', server: { middlewareMode: true, hmr: false }, appType: 'custom' });
after(() => server.close());
const m = await server.ssrLoadModule('/src/panels/import/modelCard.ts');
const fx = n => JSON.parse(fs.readFileSync(path.join(here, 'fixtures', n), 'utf8'));

test('model with its .asy: name, type, maker, pins by name, symbol from the file, live values with units', () => {
  const c = m.toCard(fx('model-import-qdemo.json'), [{ name: 'qdemo.lib', size: 490 }, { name: 'qdemo.asy', size: 700 }]);
  assert.equal(c.name, 'QDEMO');
  assert.equal(c.type, 'NPN transistor');
  assert.equal(c.maker, 'Acme Semiconductors');
  assert.equal(c.shelf, 'Transistors');
  // the sizes are the files' own, as the backend read them
  assert.deepEqual(c.files.map(f => [f.role, f.name, f.size]), [['model', 'qdemo.lib', '0.5 kB'], ['symbol', 'qdemo.asy', '0.4 kB']]);
  assert.deepEqual(c.rows[0], ['Pins', 'C  B  E', 'matched by name']);
  assert.deepEqual(c.rows[1], ['Model', 'Subcircuit QDEMO', 'LTspice syntax']);
  assert.deepEqual(c.rows[2], ['Symbol', 'qdemo.asy', 'the maker’s drawing']);
  assert.ok(c.symbolFromFile);
  // the transit time shows as the transition frequency the datasheet gives (fT = 1 / 2πtf), as on the approved card
  assert.deepEqual(c.live, [['hFE', '630'], ['Is', '1 nA'], ['fT', '100 MHz'], ['Cjc', '7 pF'], ['Cje', '18 pF'], ['Vje', '1.2 V']]);
  // the symbol-edge note needs no action: the card lists nothing (owner note: no useless info)
  assert.deepEqual(c.notes, []);
});

test('a numbered subcircuit: the pins show the roles in SPICE order, never matched by name', () => {
  const c = m.toCard(fx('model-import-qnum.json'), [{ name: 'model-import-qnum.lib', size: 400 }]);
  assert.deepEqual(c.rows[0], ['Pins', 'C  B  E', 'SPICE order']);
});

test('a zip picked alone is where the files came from, not a file left out', () => {
  const c = m.toCard(fx('model-import-qdemo.json'), [{ name: 'qdemo.zip', size: 1100 }]);
  assert.equal(c.from, 'qdemo.zip');
  assert.deepEqual(c.files.map(f => [f.role, f.name]), [['model', 'qdemo.lib'], ['symbol', 'qdemo.asy']]);
});

test('a pile with an encrypted model and a picture: every file listed with its role, the encrypted one named in red', () => {
  const c = m.toCard(fx('model-import-npwr.json'), [{ name: 'npwr.zip', size: 2000 }]);
  assert.deepEqual(c.files.map(f => [f.role, f.name, f.note]), [
    ['model', 'subckt_nmos_rd.lib', undefined],
    ['ignored', 'encrypted.lib', 'encrypted, no tool can read it'],
    ['picture', 'picture.svg', 'a picture, no pins'],
  ]);
  assert.ok(c.files.every(f => /B$/.test(f.size)), 'every file has its size');
  assert.deepEqual(c.rows[2], ['Symbol', 'Built-in MOSFET', 'the .svg is only a picture']);
  assert.ok(c.notes.some(n => n.lvl === 'bad' && n.text === 'encrypted.lib is encrypted and was left out.'), JSON.stringify(c.notes));
  assert.ok(!c.notes.some(n => /model files/.test(n.text)), 'an encrypted file is not a second model to choose');
  assert.deepEqual(c.notes.map(n => n.lvl), [...c.notes.filter(n => n.lvl === 'warn').map(() => 'warn'), 'bad'], 'the file left out comes last');
  assert.ok(c.notes.some(n => n.lvl === 'warn' && n.text === 'The live view uses a simpler MOSFET. Simulate runs the full model.'));
});

test('a MOSFET subcircuit shows its on-resistance and body diode', () => {
  const c = m.toCard(fx('model-import-npwr.json'), [{ name: 'subckt_nmos_rd.lib', size: 300 }]);
  assert.deepEqual(c.live.slice(-2), [['Rds(on)', 'about 42 mΩ'], ['Body diode', 'yes']]);
  assert.ok(!m.toCard(fx('model-import-nmos.json'), [{ name: 'plain_nmos.lib', size: 200 }]).live.some(([k]) => k === 'Rds(on)'));
});

test('the model text edited on the card: still the model, its hash follows the text', async () => {
  const part = fx('model-import-qdemo.json').part;
  assert.equal(m.modelTextProblem(part.model.spice.text, 'QDEMO'), null);
  assert.equal(m.modelTextProblem(part.model.spice.text.replace(/\.subckt QDEMO/i, '.subckt OTHER'), 'QDEMO'), 'The text no longer defines QDEMO');
  assert.equal(m.modelTextProblem('  ', 'QDEMO'), 'The model text is empty');
  const text = part.model.spice.text.replace('hfe=630', 'hfe=500');
  const e = await m.withModelText(part, text);
  assert.equal(e.model.spice.text, text);
  const { createHash } = await import('node:crypto');
  assert.equal(e.model.spice.sha256, createHash('sha256').update(text).digest('hex'));
  assert.notEqual(part.model.spice.text, text, 'the answer itself is not changed');
});

test('model without names and a picture file: pins from the SPICE order, built-in symbol, the picture named as a picture', () => {
  const c = m.toCard(fx('model-import-nmos.json'), [{ name: 'plain_nmos.lib', size: 200 }, { name: 'picture.svg', size: 2900 }]);
  assert.equal(c.type, 'N-channel MOSFET');
  assert.equal(c.shelf, 'MOSFETs');
  assert.deepEqual(c.rows[0], ['Pins', 'D  G  S', 'SPICE order']);
  assert.deepEqual(c.rows[2], ['Symbol', 'Built-in MOSFET', 'the .svg is only a picture']);
  assert.equal(c.symbolFromFile, false);
  assert.deepEqual(c.files.map(f => [f.role, f.name]), [['model', 'plain_nmos.lib'], ['picture', 'picture.svg']]);
  assert.deepEqual(c.live, [['Vth', '2 V'], ['Kp', '1 mA/V²']]);
});

test('numbers with units', () => {
  assert.equal(m.eng(1.8e-11, 'F'), '18 pF');
  assert.equal(m.eng(1e-9, 'A'), '1 nA');
  assert.equal(m.eng(100e6, 'Hz'), '100 MHz');
  assert.equal(m.eng(630, ''), '630');
  assert.equal(m.kB(1536), '1.5 kB');
});

test('pins set by hand on the card change the saved part, not the backend answer', () => {
  const part = { package: { pins: [{ number: '1', name: 'd', function: 'd' }, { number: '2', name: 'g', function: 'g' }, { number: '3', name: 's', function: 's' }] } };
  const out = m.withPinRoles(part, ['G', 'D', 'S']);
  assert.deepEqual(out.package.pins.map(p => [p.number, p.function, p.name]), [['1', 'g', 'G'], ['2', 'd', 'D'], ['3', 's', 'S']]);
  assert.equal(part.package.pins[0].function, 'd');
});

test('datasheet values typed on the card go into the part; the file values stay', () => {
  assert.equal(m.parseValue('800m'), 0.8);
  assert.equal(m.parseValue('2.5 n'), 2.5e-9);
  assert.equal(m.parseValue('abc'), null);
  const part = { electrical: { vceo: { max: 45, unit: 'V' } } };
  const out = m.withDatasheet(part, 'npn', { pd_max: '625m', hfe: '250', vce_sat: '' });
  assert.equal(out.electrical.vceo.max, 45);
  assert.equal(out.thermal.pd_max.max, 0.625);
  assert.equal(out.thermal.pd_max.unit, 'W');
  assert.equal(out.electrical.hfe.min, 250);
  assert.equal(out.electrical.vce_sat, undefined);
  assert.equal(part.thermal, undefined);
});

test('the card: Edit on the model text and on every symbol, the built-in one too, with Draw my own', () => {
  const src = fs.readFileSync(path.join(here, '..', 'src', 'panels', 'import', 'ImportModel.tsx'), 'utf8');
  assert.match(src, /k === 'Symbol' && <button class="mi-ed"/, 'Symbol has Edit whatever the symbol is');
  assert.match(src, /<option value="draw">Draw my own…<\/option>/);
  assert.match(src, /<textarea class="mi-text" aria-label="Model text"/, 'the model text is edited in place');
  assert.match(src, /saveModelImport\(roles, typed, builtin, text !== null && text !== modelText \? text : null\)/, 'the edit is saved with the part');
});
