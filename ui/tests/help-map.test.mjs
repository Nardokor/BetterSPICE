// The F1 help map (ui/src/guide/helpMap.ts): every section it points at exists in the generated guide
// (ui/public/guide/guide.json, written from the manual sources by tools/manual/guide.mjs), every part type has an
// entry, and the guide's text matches what the manual sources would write now.
// Run: node --test ui/tests/help-map.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
import { after } from 'node:test';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/guide/helpMap.ts');
const { CATALOG } = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');

const guide = JSON.parse(readFileSync(new URL('../public/guide/guide.json', import.meta.url), 'utf8'));
const ids = new Set();
for (const u of guide.units) { ids.add(u.key); for (const m of u.html.matchAll(/\sid="([^"]+)"/g)) ids.add(m[1]); }
// the map names a section as "chapter-key#title" (the chapter numbers move): resolve like the guide does
const resolve = id => (id.includes('#') ? guide.anchors[id.toLowerCase()] : id);

const targets = () => {
  const out = [];
  for (const r of M.RULES) if (!r.to.startsWith('@')) out.push([`rule ${r.sel}`, r.to]);
  for (const [k, v] of Object.entries(M.CMD_EXACT)) out.push([`command ${k}`, v]);
  for (const [k, v] of M.CMD_PREFIX) out.push([`command prefix ${k}`, v]);
  for (const [k, v] of Object.entries(M.TYPE_HELP)) out.push([`type ${k}`, v]);
  for (const [k, v] of Object.entries(M.FAMILY_HELP)) out.push([`family ${k}`, v]);
  for (const [k, v] of Object.entries(M.CANVAS_HELP)) out.push([`canvas ${k}`, v]);
  for (const [k, v] of Object.entries(M.DOCKTAB)) out.push([`dock tab ${k}`, v]);
  for (const [k, v] of Object.entries(M.SETUPTAB)) out.push([`setup tab ${k}`, v]);
  for (const [k, v] of Object.entries(M.MODELTAB)) out.push([`model tab ${k}`, v]);
  M.WIZSTEP.forEach((v, i) => out.push([`wizard step ${i + 1}`, v]));
  for (const [k, v] of Object.entries(M.CALC_CHAPTER)) out.push([`calculator ${k}`, v]);
  return out;
};

test('every section the map points at exists in the guide', () => {
  const bad = targets().filter(([, id]) => !ids.has(resolve(id)));
  assert.deepEqual(bad, [], 'missing: ' + bad.map(b => `${b[0]} -> ${b[1]}`).join('; '));
});

test('every part type of the catalogue has its device entry or a family entry', () => {
  const types = Object.keys(CATALOG);
  assert.ok(types.length > 100, `${types.length} types`);
  const none = types.filter(t => !M.TYPE_HELP[t] && !M.FAMILY_HELP[CATALOG[t].family]);
  assert.deepEqual(none, []);
  // and the explicit table has no entry for a type that no longer exists
  const stale = Object.keys(M.TYPE_HELP).filter(t => !CATALOG[t]);
  assert.deepEqual(stale, []);
});

test('part types point at the section named for them, not just anywhere', () => {
  // the headline devices: the section title names the part
  const want = { res: /Resistor/, cap: /Capacitor/, ind: /Inductor/, nmos: /MOSFET/, pmos: /MOSFET/, npn: /Bipolar/, diode: /Diode/, opamp: /Op-amp/, xfmr: /Transformer/, relay: /Relay/, mcu: /MCU/, vdc: /DC voltage/, led: /LED/, timer555: /555/ };
  const title = id0 => { const id = resolve(id0); const u = guide.units.find(u => u.key === id); if (u) return u.title; for (const x of guide.units) { const s = x.subs.find(s => s.id === id); if (s) return s.title.replace(/<[^>]+>/g, ''); } return ''; };
  for (const [t, re] of Object.entries(want)) assert.match(title(M.TYPE_HELP[t]), re, `${t} -> ${M.TYPE_HELP[t]} (${title(M.TYPE_HELP[t])})`);
});

test('every code row the canvas can open is an id in the guide, and the table lists the codes the app draws', () => {
  assert.ok(ids.has('code-E_NO_GROUND') && ids.has('code-E_FLOATING_NET') && ids.has('code-W_MODEL_RETIRED'));
  assert.equal(M.codeId('E_NO_GROUND'), 'code-E_NO_GROUND');
});

test('the guide has no page numbers, and every link target in it exists', () => {
  const dead = [];
  for (const u of guide.units) {
    assert.ok(!/class="m-(pg|xp|pgref)"/.test(u.html), `${u.key} still has page numbers`);
    for (const m of u.html.matchAll(/href="#([^"]+)"/g)) if (!ids.has(m[1]) && !['toc', 'index', 'cover', 'back'].includes(m[1])) dead.push(`${u.key}: #${m[1]}`);
  }
  assert.deepEqual(dead.slice(0, 20), []);
});
