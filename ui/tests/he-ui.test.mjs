// Hunt HE (0.7.0 UI shell and panels): the curve editor reads its own examples, the Place menu has all five rails,
// the Keyboard shortcuts page words each canvas key's condition, and the toolbar hints follow rebound keys.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { PARAMS } = await vite.ssrLoadModule('/src/panels/inspector/params.ts');
const { parseCurveText } = await vite.ssrLoadModule('/src/panels/inspector/curve.ts');
const src = f => fs.readFileSync(new URL('../src/' + f, import.meta.url), 'utf8');

test('every curve example shown under an editor parses', () => {
  let n = 0;
  for (const [t, defs] of Object.entries(PARAMS)) for (const d of defs) if (d.curve?.example) {
    const r = parseCurveText(d.curve.example, d.curve);
    assert.equal(r.bad, null, `${t}.${d.key}: ${r.bad}`);
    assert.ok(r.pts.length >= 3, `${t}.${d.key}`);
    n++;
  }
  assert.ok(n >= 8, String(n));
});
test('x y, x y on one line is several points, x, y is one, a bad chunk is refused', () => {
  const spec = { title: 't', x: { label: 'X', unit: '' }, y: { label: 'Y', unit: '' } };
  assert.deepEqual(parseCurveText('1 2, 3 4, 5 6', spec).pts, [[1, 2], [3, 4], [5, 6]]);
  assert.deepEqual(parseCurveText('1, 2\n3, 4', spec).pts, [[1, 2], [3, 4]]);
  assert.deepEqual(parseCurveText('1 2,', spec).pts, [[1, 2]]);
  assert.ok(parseCurveText('1 2, 3 x', spec).bad);
  assert.deepEqual(parseCurveText('1 2, 3 4 5', spec).pts, []);
});
test('the Place menu has one power entry, Power flag, and the rails stay in the library', () => {
  const core = src('shell/coreCommands.ts');
  assert.ok(core.includes("menuPath: 'Place/Power flag'"));
  assert.ok(!core.includes("menuPath: 'Place/Power: "));
});
test('Keyboard shortcuts says when a canvas key applies', () => {
  const k = src('shell/KeyBindings.tsx');
  assert.ok(!k.includes("'something is selected'})`"));
  assert.match(k, /'Split view': 'in the Split view'/);
  assert.match(k, /hotkeyOf\('palette'\)/);
});
test('toolbar and analysis hints read the bound key', () => {
  const t = src('shell/Toolbar.tsx');
  assert.ok(!/\(F7 runs it\)|\(Shift\+F7 runs it\)|<kbd>F5<\/kbd>|\(F5\)"/.test(t));
  assert.ok(!src('panels/analysis/AnalysisView.tsx').includes('<kbd>F6</kbd>'));
  assert.ok(!src('panels/scope/Dock.tsx').includes('AC sweep (F7)'));
});
test('a field shows a tiny stored value, not 0 (an LED saturation current is 1e-18 A)', async () => {
  const { engNum, eng } = await vite.ssrLoadModule('/src/shell/format.ts');
  const { parseEng } = await vite.ssrLoadModule('/src/engine/format.ts');
  assert.match(engNum(2e-18, 'A', 4), /^2e-18\W*A$/);
  assert.equal(parseEng(engNum(2e-18, 'A', 4).replace(/[\u2060 ]/g, '')), 2e-18);
  assert.match(engNum(1e-20, '', 4), /^1e-20$/);
  assert.match(engNum(0, 'A', 4), /^0\W*A$/);
  assert.match(engNum(1e-15, 'A', 4), /fA$/);
  assert.match(eng(2e-18, 'A'), /^0\W*A$/, 'readouts still floor');
});

// UI text style (owner rule): no em dashes, semicolons or exclamation marks in text the user reads. A scan of the string
// literals of the UI sources; the editor, agent and engine folders (error texts for files and agents) and the
// datasheet-note data are left out of the semicolon rule, none of the folders may hold an em dash.
function strings(dirs, ext = /\.(tsx?|json)$/) {
  const out = [], root = path.join(here, '..', 'src');
  const re = /'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g;
  (function walk(d, top) {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) { if (!/wasm|node_modules/.test(e.name)) walk(p, top ?? e.name); continue; }
      if (!ext.test(e.name) || (dirs && !dirs.includes(top ?? ''))) continue;
      fs.readFileSync(p, 'utf8').split('\n').forEach((ln, i) => {
        if (/^\s*(\/\/|\*|\/\*)/.test(ln)) return;
        let m; re.lastIndex = 0;
        while ((m = re.exec(ln.replace(/\s\/\/ .*$/, '')))) out.push({ at: `${path.relative(root, p)}:${i + 1}`, s: m[1] ?? m[2] ?? m[3] });
      });
    }
  })(root, null);
  return out;
}
test('no em dash in any UI string', () => {
  const bad = strings(null).filter(x => x.s.includes('—') && /[A-Za-z]{3}/.test(x.s) && !/fixText|replace\(/.test(x.s));
  assert.deepEqual(bad.map(b => b.at), []);
});
test('no semicolon or exclamation mark in the prose of the panels, shell, tutorial and state', () => {
  const skip = /mculang|mcuExport|datasheet-mismatch/, css = /[a-z-]+:[^;]*;[a-z-]+:/;
  const bad = strings(['panels', 'shell', 'tutorial', 'state', 'guide', 'symbol-editor', 'calc']).filter(x => !skip.test(x.at) && !css.test(x.s) && /[A-Za-z]{3}.*\s.*[A-Za-z]{3}/.test(x.s)
    && ((/[a-z0-9)\]]\s*;\s*[A-Za-z]/.test(x.s) && !/[{}=]|&\w+;|&#/.test(x.s.replace(/\$\{[^}]*\}/g, '')) && !/\);\s*\w+\.\w+\(|;\s*(const|let|if|for|return)\b/.test(x.s))
      || (/[a-z)\]]!(\s|$)/.test(x.s) && !/!=/.test(x.s) && !/[{}=]/.test(x.s))));
  assert.deepEqual(bad.map(b => b.at + ' ' + b.s.slice(0, 60)), []);
});
