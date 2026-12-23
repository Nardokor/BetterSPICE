// Real fuses on the schematic (ui/src/editor/fuseState.ts) and the JS live engine's fuse (ui/src/engine/js/devices.ts):
// a blown fuse / tripped breaker / tripped PPTC draws open with its word and a short flash, a Simulate run's blow is
// marked with its time, Replace fuse counts `replaced` up (one undo step) and the engine closes the fuse again, cold.
// Run: node --test ui/tests/fuse-pop.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const F = await vite.ssrLoadModule('/src/editor/fuseState.ts');
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const fuse = (variant, p = {}) => ({ id: 'F1', type: 'fuse', variant, pins: [[4, 0], [4, 4]], p: { irated: 1, ...p } });
const docWith = (f, r = 1) => ({
  bsc: 1, name: 't', wires: [[0, 4, 4, 4]], labels: [], probes: [],
  parts: [
    { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
    { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r } },
    f,
    { id: 'G', type: 'gnd', pins: [[0, 4]] },
  ],
});

test('words and actions per family', () => {
  assert.equal(F.openWord({ type: 'fuse', variant: 'fast' }), 'BLOWN');
  assert.equal(F.openWord({ type: 'fuse', variant: 'breaker' }), 'TRIPPED');
  assert.equal(F.openWord({ type: 'fuse', variant: 'thermostat' }), 'OPEN');
  assert.equal(F.openWord({ type: 'pptc' }), 'TRIPPED');
  assert.equal(F.resetAction({ type: 'fuse', variant: 'slow' }), 'Replace fuse');
  assert.equal(F.resetAction({ type: 'fuse', variant: 'veryfast' }), 'Replace fuse');
  assert.equal(F.resetAction({ type: 'fuse' }), 'Replace fuse');
  assert.equal(F.resetAction({ type: 'fuse', variant: 'breaker' }), 'Reset breaker');
  // thermostats and polyfuses reset themselves
  assert.equal(F.resetAction({ type: 'fuse', variant: 'thermostat' }), null);
  assert.equal(F.resetAction({ type: 'pptc' }), null);
});

test('the pop: open from the live readout, a flash that fades, nothing when intact', () => {
  const part = fuse('fast');
  assert.equal(F.fusePop(part, { blown: 0, w: 0.2 }, 1000), undefined);
  const a = F.fusePop(part, { blown: 1 }, 2000);
  assert.deepEqual({ open: a.open, flash: a.flash, word: a.word }, { open: true, flash: 1, word: 'BLOWN' });
  const b = F.fusePop(part, { blown: 1 }, 2350);
  assert.ok(b.flash > 0.4 && b.flash < 0.6, String(b.flash));
  assert.equal(F.fusePop(part, { blown: 1 }, 3000).flash, 0);
  // closed again (replaced): the next blow flashes anew
  assert.equal(F.fusePop(part, { blown: 0 }, 3100), undefined);
  assert.equal(F.fusePop(part, { blown: 1 }, 5000).flash, 1);
  // a PPTC reads its `tripped`
  assert.equal(F.fusePop({ id: 'P1', type: 'pptc', pins: [], p: {} }, { tripped: 1, T: 130 }, 0).word, 'TRIPPED');
  assert.equal(F.fusePop({ id: 'R1', type: 'res', pins: [], p: {} }, { blown: 1 }, 0), undefined);
});

test('a Simulate run marks the fuse it blew, with the time, until the circuit changes or it is replaced', () => {
  C.doc.value = docWith(fuse('slow'));
  F.noteRunFuses([{ code: 'W_FUSE_BLOWN', parts: ['F1'], time: 0.0123, message: 'F1 blew' }, { code: 'W_RATING', parts: ['R1'] }]);
  const part = C.doc.peek().parts[2];
  const pop = F.fusePop(part, undefined, 0);
  assert.equal(pop.open, false);
  assert.equal(pop.runAt, 0.0123);
  // Replace fuse: one op, `replaced` counted up, the run mark gone
  assert.equal(F.replaceFuse('F1'), true);
  const after1 = C.doc.peek().parts.find(p => p.id === 'F1');
  assert.equal(after1.p.replaced, 1);
  assert.equal(F.fusePop(after1, undefined, 0), undefined);
  assert.equal(F.replaceFuse('F1'), true);
  assert.equal(C.doc.peek().parts.find(p => p.id === 'F1').p.replaced, 2);
  // a part saved as Starts blown starts closed after Replace
  C.doc.value = docWith(fuse('fast', { blown: 1 }));
  F.replaceFuse('F1');
  const p2 = C.doc.peek().parts.find(p => p.id === 'F1').p;
  assert.deepEqual([p2.blown, p2.replaced], [0, 1]);
  // a thermostat has no hand reset
  C.doc.value = docWith(fuse('thermostat'));
  assert.equal(F.replaceFuse('F1'), false);
  // a run without blows clears the marks; an edit of the circuit hides them
  C.doc.value = docWith(fuse('slow'));
  F.noteRunFuses([{ code: 'W_FUSE_BLOWN', parts: ['F1'], time: 1 }]);
  assert.ok(F.fusePop(C.doc.peek().parts[2], undefined, 0));
  assert.equal(F.runBlownAt('F1'), 1);
  // a run's settings saved into the document are no edit; a change of the parts is
  C.doc.value = { ...C.doc.peek(), sim: { simulate: { stop: 2 } } };
  assert.ok(F.fusePop(C.doc.peek().parts[2], undefined, 0));
  C.doc.value = { ...C.doc.peek(), parts: [...C.doc.peek().parts] };
  assert.equal(F.runBlownAt('F1'), undefined);
  assert.equal(F.fusePop(C.doc.peek().parts[2], undefined, 0), undefined);
  F.noteRunFuses([]);
  assert.equal(F.runBlown.peek().size, 0);
});

test('JS engine: a fast 1 A fuse on 5 A blows at its I2t and Replace closes it again', () => {
  const e = new JsEngine();
  const d = docWith(fuse('fast'));
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.advance(0.2, 5000);
  let f = e.frame();
  assert.equal(f.extra?.F1?.blown, 1, JSON.stringify(f.extra?.F1));
  // replaced: the new fuse conducts (5 V over 1 ohm + 0.1 ohm)
  assert.equal(e.setParam('F1', 'replaced', 1), null);
  e.advance(1e-4, 1000);
  f = e.frame();
  assert.equal(f.extra?.F1?.blown, 0);
  const i = Math.abs(f.pinI[2][0]);
  assert.ok(i > 4 && i < 5, String(i));
  // and blows again on the same fault
  e.advance(0.2, 5000);
  assert.equal(e.frame().extra?.F1?.blown, 1);
});

test('JS engine: the family defaults follow thermal.rs fuse_family (fast 1 A holds 1.85 A)', () => {
  const e = new JsEngine();
  // 5 V over 2.6 ohm + 0.1 ohm cold: 1.85 A, under the minimum fusing current 1.9 A
  e.load(docWith(fuse('fast'), 2.6));
  e.advance(2, 5000);
  assert.equal(e.frame().extra?.F1?.blown, 0);
  // the pre-0.6.1 trip current (1.5 A) blows on it
  const e2 = new JsEngine();
  e2.load(docWith(fuse('fast', { itrip: 1.5 }), 2.6));
  e2.advance(2, 5000);
  assert.equal(e2.frame().extra?.F1?.blown, 1);
});

test('JS engine: a blown fuse stays open through an edit of its other values (HB), closes on Replace or when Starts blown is taken off', () => {
  const e = new JsEngine();
  e.load(docWith(fuse('fast')));
  e.advance(0.2, 5000);
  assert.equal(e.frame().extra?.F1?.blown, 1);
  // the same as the Rust engine (thermal.rs Fuse::update): raising the rating of a blown fuse does not close it
  assert.equal(e.setParam('F1', 'irated', 1.1), null);
  e.advance(1e-4, 100);
  assert.equal(e.frame().extra?.F1?.blown, 1);
  // Starts blown ticked then taken off closes it
  const e2 = new JsEngine();
  e2.load(docWith(fuse('fast', { blown: 1 })));
  e2.advance(1e-3, 100);
  assert.equal(e2.frame().extra?.F1?.blown, 1);
  assert.equal(e2.setParam('F1', 'blown', 0), null);
  e2.advance(1e-4, 100);
  assert.equal(e2.frame().extra?.F1?.blown, 0);
});
