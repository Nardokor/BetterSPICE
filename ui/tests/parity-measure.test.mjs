// W3G (audit item 1.6): the measurements of the UI (panels/measure/measure.ts) against the shared vector file
// tests/fixtures/parity-measure.json, which crates/bs-engine/tests/parity_measure.rs reads for the Rust copy
// (measure.rs). The waveforms have values known in closed form; the file says how each was worked out.
// Run: node --test ui/tests/parity-measure.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const M = await vite.ssrLoadModule('/src/panels/measure/measure.ts');
const { traceStats } = await vite.ssrLoadModule('/src/panels/scope/trace-stats.ts');
const vec = JSON.parse(readFileSync(new URL('../../tests/fixtures/parity-measure.json', import.meta.url), 'utf8'));

/** the verdict the limits give on the expected value (docs/USER_GUIDE.md: a limit on a value that does not exist fails) */
function verdictOf(v, def) {
  const hasMin = typeof def.min === 'number', hasMax = typeof def.max === 'number';
  if (!hasMin && !hasMax) return null;
  if (v === null) return false;
  return (!hasMin || v >= def.min) && (!hasMax || v <= def.max);
}

test('measure.ts gives every vector value, unit and verdict', () => {
  assert.ok(vec.cases.length >= 8, `the vector file lost cases: ${vec.cases.length}`);
  const bad = [];
  let checked = 0;
  for (const c of vec.cases) {
    const d = c.data.kind === 'time' ? { kind: 'time', x: c.data.x, series: c.data.series } : { kind: 'ac', f: c.data.f, series: c.data.series };
    for (const e of c.defs) {
      const r = M.evalMeasure(e.def, d), want = e.value;
      checked++;
      const ok = want === null ? r.value === null : r.value !== null && Math.abs(r.value - want) <= (want === 0 ? e.tol : e.tol * Math.abs(want));
      if (!ok) bad.push(`${c.name} / ${e.def.name}: want ${want}, measure.ts ${r.value}${r.note ? ` (${r.note})` : ''}`);
      if (e.unit !== undefined && r.unit !== e.unit) bad.push(`${c.name} / ${e.def.name}: unit ${JSON.stringify(r.unit)}, want ${JSON.stringify(e.unit)}`);
      if (r.pass !== verdictOf(want, e.def)) bad.push(`${c.name} / ${e.def.name}: verdict ${r.pass}, want ${verdictOf(want, e.def)}`);
      if (r.value === null && !r.note) bad.push(`${c.name} / ${e.def.name}: no value and no note`);
    }
  }
  assert.ok(checked >= 60, `only ${checked} definitions`);
  assert.deepEqual(bad, [], `${bad.length} of ${checked} definitions differ`);
});

test('the scope readouts (traceStats) give the vector frequency and duty of a whole trace', () => {
  const bad = [];
  let checked = 0;
  for (const c of vec.cases) {
    if (c.data.kind !== 'time') continue;
    for (const e of c.defs) {
      if ((e.def.kind !== 'freq' && e.def.kind !== 'duty') || e.def.from !== undefined || e.def.to !== undefined || e.value === null) continue;
      const s = c.data.series.find(q => q.name === e.def.signal), st = traceStats(c.data.x, s.values);
      const got = e.def.kind === 'freq' ? st.freq : st.duty * 100;
      checked++;
      if (!(Math.abs(got - e.value) <= e.tol * Math.abs(e.value))) bad.push(`${c.name} / ${e.def.name}: want ${e.value}, traceStats ${got}`);
    }
  }
  assert.ok(checked >= 4, `only ${checked} definitions`);
  assert.deepEqual(bad, []);
});
