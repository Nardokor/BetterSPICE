// W3G (audit item 1.6): the source time functions of the UI against the shared vector file
// tests/fixtures/parity-sources.json, which crates/bs-engine/tests/parity_sources.rs reads for the Rust copy
// (devices/sources.rs Wave). Two UI readers are checked: the JS engine's source devices (engine/js/devices.ts, what the
// fallback engine simulates) and engine/sourcewave.ts (what the inspector preview draws). The expected values are
// written from the ngspice manual formulas and the defaults of docs/DEVICES.md, not by either copy.
// Run: node --test ui/tests/parity-sources.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { DEVICES } = await vite.ssrLoadModule('/src/engine/js/devices.ts');
const SW = await vite.ssrLoadModule('/src/engine/sourcewave.ts');
const { shapeValue } = await vite.ssrLoadModule('/src/engine/funcgen.ts');
const vec = JSON.parse(readFileSync(new URL('../../tests/fixtures/parity-sources.json', import.meta.url), 'utf8'));

const near = (got, want, scale) => Math.abs(got - want) <= 1e-9 * scale + 1e-15;
const scaleOf = c => Math.max(...c.samples.map(([, v]) => Math.abs(v)));

/** value of a SourceWave as the preview defines it: dc, a shape, or a PWL list (td, repeat) read linearly */
function previewAt(w, t) {
  if (w.kind === 'dc') return w.v;
  if (w.kind === 'shape') return shapeValue(w.sh, t);
  const u = SW.pwlLocal(t, w.pts, w.td, w.r), p = w.pts;
  if (u <= p[0][0]) return p[0][1];
  for (let i = 1; i < p.length; i++) if (u <= p[i][0]) return p[i][0] > p[i - 1][0] ? p[i - 1][1] + (p[i][1] - p[i - 1][1]) * (u - p[i - 1][0]) / (p[i][0] - p[i - 1][0]) : p[i][1];
  return p[p.length - 1][1];
}

test('the vector file holds every source type', () => {
  assert.ok(vec.cases.length >= 30, `the vector file lost cases: ${vec.cases.length}`);
  const types = new Set(vec.cases.map(c => c.type));
  for (const t of ['vdc', 'idc', 'vsin', 'isin', 'vpulse', 'vsquare', 'vfunc', 'ifunc', 'vpwl']) assert.ok(types.has(t), t);
});

test('the JS engine sources give every vector value', () => {
  const bad = [];
  let checked = 0;
  for (const c of vec.cases) {
    const Ctor = DEVICES[c.type];
    assert.ok(Ctor, `no JS device ${c.type}`);
    const d = new Ctor({ id: 'V1', type: c.type, ...(c.variant ? { variant: c.variant } : {}), pins: [[0, 0], [0, 4]], p: structuredClone(c.p) }, [1, 0]);
    const errs = d.init();
    assert.deepEqual(errs, [], c.name);
    const s = scaleOf(c);
    for (const [t, want] of c.samples) {
      const got = d.value(t);
      checked++;
      if (!near(got, want, s)) bad.push(`${c.name}: t = ${t}: want ${want}, JS engine ${got}`);
    }
  }
  assert.ok(checked >= 400, `only ${checked} samples`);
  assert.deepEqual(bad, [], `${bad.length} of ${checked} samples differ`);
});

test('sourcewave.ts (the inspector preview) gives every vector value', () => {
  const bad = [];
  let checked = 0;
  for (const c of vec.cases) {
    const s = scaleOf(c), other = (c.type === 'vsin' || c.type === 'isin') ? c.p.wave : undefined;
    // EXP / SFFM / AM previews are sampled lists: their exact value is otherWaveAt
    const w = other ? null : SW.sourceWave(c.type, c.variant, structuredClone(c.p));
    assert.ok(other || w, `no preview for ${c.type}`);
    for (const [t, want] of c.samples) {
      const got = other ? SW.otherWaveAt(other, c.p, t, c.type === 'isin') : previewAt(w, t);
      checked++;
      if (!near(got, want, s)) bad.push(`${c.name}: t = ${t}: want ${want}, sourcewave.ts ${got}`);
    }
  }
  assert.deepEqual(bad, [], `${bad.length} of ${checked} samples differ`);
});
