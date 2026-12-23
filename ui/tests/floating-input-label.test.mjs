// A floating input (engine W_FLOATING_INPUT) shows as an amber line in its part's label: the text comes from the
// diagnostic (ui/src/editor/floatLabel.ts) and the label layout reserves the line, so the placer keeps it off wires and
// pins (ui/src/editor/geometry.ts buildGeometry / patchGeometry).
// Run: node --test ui/tests/floating-input-label.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { buildGeometry, patchGeometry, LABEL_LINE, G } = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { floatText, floatLabels } = await vite.ssrLoadModule('/src/editor/floatLabel.ts');
const { normalizeDoc } = await vite.ssrLoadModule('/src/editor/docops.ts');
const measure = (t, _w, size) => t.length * size * 0.55;
const diag = (id, message) => ({ code: 'W_FLOATING_INPUT', severity: 'warning', message, fix: '', parts: [id], at: [] });

test('the label line says which inputs float', () => {
  assert.equal(floatText(diag('U1', 'U1 in2 floating.')), '⚠ in2 floating');
  assert.equal(floatText(diag('U2', 'U2 CLK floating.')), '⚠ CLK floating');
  assert.equal(floatText(diag('U3', 'U3 J, K floating.')), '⚠ J, K floating');
  assert.equal(floatText(diag('M1', 'M1 gate is floating.')), '⚠ Gate floating');
  assert.equal(floatText(diag('U5', 'U5 inputs floating.')), '⚠ Inputs floating');
  // a module's part: the message names the full id
  assert.equal(floatText(diag('U1', 'A1/U1 in1 floating.')), '⚠ in1 floating');
  assert.equal(floatText({ code: 'E_FLOATING_NET', message: 'U1 in2 floating.' }), null);
});

test('the map stays the same object while nothing changes', () => {
  const a = floatLabels([diag('U1', 'U1 in2 floating.')]);
  const b = floatLabels([diag('U1', 'U1 in2 floating.'), { code: 'E_PARAM', message: 'x', parts: ['R1'], at: [] }]);
  assert.equal(a, b);
  assert.notEqual(floatLabels([]), a);
});

// an AND gate with wires on both sides, the mockup's circuit (ui-mockups float-input)
const doc = normalizeDoc({ bsc: 1, name: 'f', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, probes: [], labels: [],
  parts: [
    { id: 'U1', type: 'gate', variant: 'and2', pins: [[17, 6], [17, 8], [23, 7]], p: { vcc: 5 } },
    { id: 'R1', type: 'res', pins: [[25, 7], [29, 7]], p: { r: 1000 } },
    { id: 'R3', type: 'res', pins: [[16, 6], [16, 16]], p: { r: 10000 } },
  ],
  wires: [[14, 8, 17, 8], [14, 6, 16, 6], [16, 6, 17, 6], [23, 7, 25, 7]] });

test('a floating input reserves a label line that stays off wires and pins', () => {
  const plain = buildGeometry(doc, measure);
  const warn = new Map([['U1', '⚠ in2 floating']]);
  const g = buildGeometry(doc, measure, plain, warn);
  const lb = g.labels.get('U1');
  assert.equal(lb.warn, '⚠ in2 floating');
  assert.equal(lb.h, plain.labels.get('U1').h + LABEL_LINE);
  assert.ok(lb.w >= measure('⚠ in2 floating', 600, 11));
  const r = [lb.x, lb.y, lb.x + lb.w, lb.y + lb.h];
  for (const w of doc.wires) {
    const x0 = Math.min(w[0], w[2]) * G, x1 = Math.max(w[0], w[2]) * G, y0 = Math.min(w[1], w[3]) * G, y1 = Math.max(w[1], w[3]) * G;
    assert.ok(x1 < r[0] || x0 > r[2] || y1 < r[1] || y0 > r[3], `label ${r} on wire ${w}`);
  }
  for (const p of doc.parts) for (const q of p.pins) assert.ok(q[0] * G < r[0] || q[0] * G > r[2] || q[1] * G < r[1] || q[1] * G > r[3], `label on pin ${q}`);
  // R1 keeps its plain label
  assert.equal(g.labels.get('R1').warn, undefined);
  // the line going away gives the plain label back
  assert.equal(buildGeometry(doc, measure, g, new Map()).labels.get('U1').h, plain.labels.get('U1').h);
});

test('a parameter edit keeps patching while the warning lines stay, and rebuilds when they change', () => {
  const warn = new Map([['U1', '⚠ in2 floating']]);
  const g = buildGeometry(doc, measure, null, warn);
  const edited = { ...doc, parts: doc.parts.map(p => (p.id === 'R1' ? { ...p, p: { r: 2200 } } : p)) };
  assert.ok(patchGeometry(g, doc, edited, measure, warn));
  assert.equal(patchGeometry(g, doc, edited, measure, new Map()), null);
});
