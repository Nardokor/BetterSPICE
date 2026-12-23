// View > Theme (0.8.2): the Graphite, Slate and Gray themes in styles/tokens.css meet WCAG AA, and the New live look's light
// voltage colours follow the canvas of the light theme in use (Gray's #E6E6E6 as well as Light's #FAFAFA).
// Run: node --test ui/tests/themes.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const L = await vite.ssrLoadModule('/src/editor/looks.ts');

const css = readFileSync(path.join(here, '../src/styles/tokens.css'), 'utf8');
const block = sel => {
  const i = css.indexOf(sel); assert.ok(i >= 0, `no block ${sel}`);
  const body = css.slice(css.indexOf('{', i) + 1, css.indexOf('}', i));
  return Object.fromEntries([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map(m => [m[1], m[2].trim()]));
};
const base = block(':root {');
const light = { ...base, ...block(':root[data-ground="light"] {') };
const themes = {
  graphite: { ...base, ...block(':root[data-ground="dark"][data-theme="graphite"]') },
  slate: { ...base, ...block(':root[data-ground="dark"][data-theme="slate"]') },
  gray: { ...light, ...block(':root[data-ground="light"][data-theme="gray"]') },
};
const hex = h => { h = h.replace('#', ''); return [0, 2, 4].map(i => parseInt(h.slice(i, i + 2), 16)); };
const ratio = (a, b) => L.contrast(hex(a), hex(b));
const val = (t, k) => { let v = t[k]; for (let i = 0; i < 4 && /^var\(/.test(v); i++) v = t[v.match(/var\((--[\w-]+)\)/)[1]]; return v; };

for (const [name, t] of Object.entries(themes)) {
  test(`${name}: text, muted text and orange text pass AA on the ground and the panels`, () => {
    for (const bg of ['--ground', '--surface']) {
      assert.ok(ratio(val(t, '--text'), val(t, bg)) >= 4.5, `${name} text on ${bg}`);
      assert.ok(ratio(val(t, '--muted'), val(t, bg)) >= 4.5, `${name} muted on ${bg}: ${ratio(val(t, '--muted'), val(t, bg)).toFixed(2)}`);
      assert.ok(ratio(val(t, '--accent-text'), val(t, bg)) >= 4.5, `${name} accent text on ${bg}`);
      assert.ok(ratio(val(t, '--faint'), val(t, bg)) >= 4.5, `${name} hint text on ${bg}: ${ratio(val(t, '--faint'), val(t, bg)).toFixed(2)}`);
      for (const k of ['--ok', '--warn', '--danger', '--info-text']) assert.ok(ratio(val(t, k), val(t, '--surface')) >= 4.5, `${name} ${k} on the panels`);
    }
    assert.ok(ratio('#0D0D0D', val(t, '--accent')) >= 4.5, 'the button label on the orange fill');
    assert.ok(ratio(val(t, '--focus'), val(t, '--ground')) >= 3, `${name} focus outline against the ground: ${ratio(val(t, '--focus'), val(t, '--ground')).toFixed(2)}`);
  });
  test(`${name}: parts, labels and every trace stand out on the canvas and the plots`, () => {
    assert.ok(ratio(val(t, '--sch-body'), val(t, '--sch-bg')) >= 3, 'part body');
    assert.ok(ratio(val(t, '--label'), val(t, '--sch-bg')) >= 4.5, 'part label');
    for (let i = 1; i <= 6; i++) assert.ok(ratio(val(t, `--tr${i}`), val(t, '--scope-bg')) >= 3, `${name} trace ${i}: ${ratio(val(t, `--tr${i}`), val(t, '--scope-bg')).toFixed(2)}`);
  });
}

test('the light live-look colours follow the canvas: 3:1 on Gray, unchanged on Light', () => {
  const col = v => L.unpack(L.voltPacked(v, true, L.zeroFor(true)));
  const volts = [1e-3, 3e-3, 0.01, 0.1, 1, 5, 12, 48, 100, 400, 1000];
  const onLight = volts.flatMap(v => [col(v), col(-v)]);
  const gray = hex('#E6E6E6');
  L.setLightCanvas(gray);
  for (const v of volts) for (const s of [v, -v]) assert.ok(L.contrast(col(s), gray) >= 3.0, `${s} V on Gray: ${L.contrast(col(s), gray).toFixed(2)}`);
  const want = L.contrast(L.ZERO_LIGHT, L.LIGHT_CANVAS);
  assert.ok(L.contrast(L.zeroFor(true), gray) >= want - 1e-9, 'the 0 V grey keeps its contrast on Gray');
  L.setLightCanvas(L.LIGHT_CANVAS);
  assert.deepEqual(volts.flatMap(v => [col(v), col(-v)]), onLight, 'back on #FAFAFA the colours are the Light theme\'s again');
  assert.deepEqual(L.zeroFor(true), L.ZERO_LIGHT);
});
