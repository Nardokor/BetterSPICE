// Hunt HA: a relay's normally-closed contact is a device pin called "nc"; the wizard treated every pin function "nc" as "not
// connected": the NC contact never reached model.live.pins, and the pin-function list offered two options both called nc.
// Run: node --test ui/tests/ha-wizard-nc.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const S = await vite.ssrLoadModule('/src/panels/wizard/state.ts');
const Bd = await vite.ssrLoadModule('/src/panels/wizard/build.ts');
const relay = JSON.parse(fs.readFileSync(path.join(here, '../../parts/templates/relay.json'), 'utf8'));

test('symbol sync: the relay NC contact is a pin the symbol needs, a no-connect pin of another part is not', () => {
  const sym = { bssym: 1, id: 'x', body: [-3, -2, 3, 2], pins: [{ number: '1', name: 'A', at: [-4, 0], side: 'l', role: 'passive' }], graphics: [] };
  const pins = [{ number: '1', name: 'A', function: 'a' }, { number: '2', name: 'NC', function: 'nc' }];
  assert.deepEqual(Bd.symbolSync(sym, pins, ['coil+', 'com', 'no', 'nc']).missingOnSymbol, ['2']);
  assert.deepEqual(Bd.symbolSync(sym, pins, ['a', 'b']).missingOnSymbol, []);
  assert.deepEqual(Bd.symbolSync(sym, pins).missingOnSymbol, []);
  assert.equal(Bd.syncSymbol(sym, pins, 't', ['a', 'nc']).pins.length, 2);
  assert.equal(Bd.syncSymbol(sym, pins, 't', ['a', 'b']).pins.length, 1);
});

test('the pin function list of a part with a device pin nc offers nc once (source check of StepPins)', () => {
  const src = fs.readFileSync(path.join(here, '../src/panels/wizard/PartWizard.tsx'), 'utf8');
  assert.match(src, /const funcs = \[\.\.\.dev, \.\.\.\(dev\.includes\('nc'\) \? \[\] : \['nc'\]\), 'other'\]/);
});
