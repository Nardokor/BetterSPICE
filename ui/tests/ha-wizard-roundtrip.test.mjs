// Hunt HA: Part Wizard round trip for every template (parts/templates and ext): fill every field and every curve, build the
// .bspart, read it back with bspartToWiz and build again: the same part (the file is what the wizard saved, so reopening it
// must not change a value, a unit or a curve).
// Run: node --test ui/tests/ha-wizard-roundtrip.test.mjs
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
const dirs = [path.join(here, '../../parts/templates'), path.join(here, '../../parts/templates/ext')];
const tpls = dirs.flatMap(d => fs.existsSync(d) ? fs.readdirSync(d).filter(f => f.endsWith('.json') && !f.startsWith('_')).map(f => { try { return JSON.parse(fs.readFileSync(path.join(d, f), 'utf8')); } catch { return null; } }) : []).filter(t => t && t.name && Array.isArray(t.fields));
// one template per kind, the top level first, as the wizard loads them (panels/wizard/templates.ts)
const seenKind = new Set();
const uniq = tpls.filter(t => !seenKind.has(t.kind) && !!seenKind.add(t.kind));

const strip = o => JSON.parse(JSON.stringify(o, (k, v) => (k === 'created' ? undefined : v)));
test('templates loaded', () => assert.ok(tpls.length > 20, 'templates ' + tpls.length));
for (const t of uniq) {
  test(`${t.name}: build -> read back -> build is the same part`, () => {
    let st = S.empty();
    st.template = t.name; st.identity.mpn = 'TEST-1'; st.identity.manufacturer = 'Acme';
    if (t.device === '' ) st.device = (t.devices || [])[0] || '';
    for (const f of t.fields) {
      const cols = f.columns && f.columns.length ? f.columns : ['typ'];
      const lo = f.range ? f.range[0] : 1, hi = f.range ? f.range[1] : 10;
      const val = Number((Math.abs(hi) > 0 && Number.isFinite(hi) ? (lo + hi) / 2 || 1 : 1).toPrecision(6));
      const v = {};
      for (const c of cols) v[c] = String(c === 'min' ? Number((lo || 0.5).toPrecision(6)) : c === 'max' ? Number((hi || 2).toPrecision(6)) : val);
      st.values[f.key] = v;
    }
    for (const c of t.curves || []) { const d = S.normalizeCurve({}); d.rows = [{ x: '1', y: '2' }, { x: '10', y: '1.5' }, { x: '100', y: '1.1' }, { x: '1k', y: '1' }]; if (c.x_unit === 'Hz') d.xScale = 'log'; st.curves[c.key] = d; }
    st.pkg.pins = Bd.defaultPins(st, t);
    const a = strip(Bd.buildBspart(st, t));
    const back = Bd.bspartToWiz(JSON.parse(JSON.stringify(a)), uniq, null);
    const b = strip(Bd.buildBspart(back, t));
    assert.deepEqual(b, a);
  });
}
