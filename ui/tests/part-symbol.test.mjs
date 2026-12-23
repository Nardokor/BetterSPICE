// A part's own symbol (Move pins): made from the built-in drawing of every part type, it audits clean, keeps every pin where
// it was when saved unchanged, moves only the dragged pin, and goes back to the built-in symbol. Run: node --test ui/tests/part-symbol.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp } = await vite.ssrLoadModule('/src/editor/docops.ts');
const { CATALOG, xform } = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');
const { partSymbolDraft } = await vite.ssrLoadModule('/src/editor/symbols/fromBuiltin.ts');
const { auditSymbol } = await vite.ssrLoadModule('/src/editor/symbols/index.ts');

const emptyDoc = () => ({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });

function placed(type, variant, o = { r: 0, m: false }) {
  const info = CATALOG[type];
  const p = { ...(info.params || {}) };
  const local = info.twoPin ? [[0, 0], [4, 0]] : info.pins(variant, p);
  const pins = local.map(q => { const t = xform(o, q); return [t[0] + 10, t[1] + 10]; });
  return { id: 'U1', type, ...(variant ? { variant } : {}), p, pins };
}

const SKIP = new Set(['gnd', 'wireseg', 'label']);

test('every part type: its own symbol audits clean and keeps the pins where they are', () => {
  const bad = [];
  let n = 0;
  for (const [type, info] of Object.entries(CATALOG)) {
    if (SKIP.has(type)) continue;
    for (const variant of [undefined, ...(info.variants || []).map(v => v.id)].slice(0, 3)) {
      let part;
      try { part = placed(type, variant); } catch { continue; }
      if (!part.pins.length) continue;
      const d = partSymbolDraft(part, 'u1-own');
      if (typeof d === 'string') { bad.push(`${type}/${variant}: ${d}`); continue; }
      const a = auditSymbol(d.sym);
      if (a.errors.length) { bad.push(`${type}/${variant}: ${a.errors[0]}`); continue; }
      const doc = { ...emptyDoc(), parts: [part] };
      try {
        const r = applyOp(doc, { op: 'part_symbol', id: 'U1', symbol: d.sym, symPins: d.symPins, base: d.base });
        const np = r.doc.parts[0];
        if (JSON.stringify(np.pins) !== JSON.stringify(part.pins)) bad.push(`${type}/${variant}: pins moved ${JSON.stringify(part.pins)} -> ${JSON.stringify(np.pins)}`);
        n++;
      } catch (e) { bad.push(`${type}/${variant}: ${e.message}`); }
    }
  }
  assert.ok(n > 150, `only ${n} types checked`);
  assert.deepEqual(bad, []);
});

test('a dragged pin moves, the others stay; rotated parts move it in their own frame', () => {
  for (const o of [{ r: 0, m: false }, { r: 1, m: false }, { r: 2, m: true }]) {
    const part = placed('opamp', undefined, o);
    const d = partSymbolDraft(part, 'u1-own');
    assert.equal(typeof d, 'object');
    const sym = structuredClone(d.sym);
    // move the output pin two units further right (still on the right of the body)
    const out = sym.pins.findIndex(p => p.name === 'out');
    sym.pins[out].at = [sym.pins[out].at[0] + 2, sym.pins[out].at[1]];
    const r = applyOp({ ...emptyDoc(), parts: [part] }, { op: 'part_symbol', id: 'U1', symbol: sym, symPins: d.symPins, base: d.base });
    const np = r.doc.parts[0];
    const t = xform(o, [2, 0]);
    np.pins.forEach((q, k) => {
      if (k === out) assert.deepEqual(q, [part.pins[k][0] + t[0], part.pins[k][1] + t[1]]);
      else assert.deepEqual(q, part.pins[k]);
    });
    assert.equal(np.symbol, 'u1-own');
    assert.ok(r.doc.symbols['u1-own']);
    // back to the built-in symbol: the pins return to their built-in places
    const back = applyOp(r.doc, { op: 'part_symbol', id: 'U1', symbol: null }).doc.parts[0];
    assert.equal(back.symbol, undefined);
    assert.deepEqual(back.pins, part.pins);
  }
});

test('a two-pin part (resistor) gets pins it can move off its axis', () => {
  const part = placed('res');
  const d = partSymbolDraft(part, 'r1-own');
  assert.equal(typeof d, 'object');
  const sym = structuredClone(d.sym);
  // pin 2 moved down to the bottom of the body
  const b = sym.body;
  sym.pins[1] = { ...sym.pins[1], at: [Math.round((b[0] + b[2]) / 2), Math.ceil(b[3]) + 1], side: 'b', length: undefined };
  delete sym.pins[1].length;
  assert.deepEqual(auditSymbol(sym).errors, []);
  const np = applyOp({ ...emptyDoc(), parts: [part] }, { op: 'part_symbol', id: 'U1', symbol: sym, symPins: d.symPins, base: d.base }).doc.parts[0];
  assert.deepEqual(np.pins[0], part.pins[0]);
  assert.notDeepEqual(np.pins[1], part.pins[1]);
});

test('an op-amp\'s + and − marks become its input labels, so they move with the pins', () => {
  const part = placed('opamp');
  const d = partSymbolDraft(part, 'u1-own');
  assert.equal(typeof d, 'object');
  const byNum = Object.fromEntries(d.sym.pins.map(p => [p.number, p]));
  // device order: in+, in-, out
  assert.equal(byNum['1'].name, '+');
  assert.equal(byNum['2'].name, '−');
  assert.equal(byNum['3'].hideName, true);
  assert.equal(d.sym.pinNames, 'inside');
  const tiny = (d.sym.graphics || []).filter(g => g.kind === 'line' && Math.hypot(g.to[0] - g.at[0], g.to[1] - g.at[1]) <= 0.6);
  assert.deepEqual(tiny, [], 'no loose mark strokes left in the drawing');
  assert.deepEqual(auditSymbol(d.sym).errors, []);
});
