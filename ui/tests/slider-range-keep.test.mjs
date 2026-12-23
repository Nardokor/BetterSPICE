// An Inspector slider's Min / Max and Log are the part's own until the part is deleted (owner report, 0.8.0 F23): set in the
// Inspector (panels/inspector/ParamSlider.tsx, sliderRange.ts) they add no undo step, and Undo / Redo of the value edits around them keep
// them (state/circuit.ts view, editor/sliderKeep.ts). At HEAD before the fix, a slider moved, then given a range, then the
// move undone, lost the range with the next Undo, since the range was an undo step between the value edits.
// They are kept on save and reopen, copied with copy / paste and duplicate, dropped with the part; a new part has none.
// Run: node --test ui/tests/slider-range-keep.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const K = await vite.ssrLoadModule('/src/editor/sliderKeep.ts');
const { saveRange } = await vite.ssrLoadModule('/src/panels/inspector/sliderRange.ts');

const DOC = () => ({ bsc: 1, name: 't', wires: [[0, 4, 8, 4]], labels: [], probes: [],
  parts: [{ id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } }, { id: 'R1', type: 'res', pins: [[0, 0], [8, 0]], p: { r: 1000 } },
    { id: 'R2', type: 'res', pins: [[8, 0], [8, 4]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] }] });
const part = id => C.doc.value.parts.find(p => p.id === id);
/** what the Inspector slider's Min / Max fields and Log box store (ParamSlider: set({ ...r, [which]: x }) -> saveRange) */
const DEF = { v: { min: -50, max: 50, log: false }, r: { min: 0.1, max: 1e7, log: true } };
const cur = (id, k) => part(id).sliders?.[k] ?? DEF[k];
const typeEnd = (id, k, which, x) => saveRange(id, k, { ...cur(id, k), [which]: x }, k === 'v' ? 'V' : 'Ω');
const setLog = (id, k, on) => saveRange(id, k, { ...cur(id, k), log: on }, 'Ω');
/** a slider drag: one undo step of value edits (ParamSlider flush) */
let seq = 0;
const drag = (id, k, ...vals) => { const key = `slider:${id}.${k}:${++seq}`; for (const v of vals) C.applyOps({ op: 'set', id, key: k, value: v }, 'user', { merge: key, mergeAny: true }); };
const RANGE = { v: { min: -10, max: 30, log: false } };
const setOwnerRange = () => { typeEnd('V1', 'v', 'min', -10); typeEnd('V1', 'v', 'max', 30); };

test('a range typed in the Inspector is stored on the part, marks the circuit edited and adds no undo step', () => {
  C.openDoc(DOC());
  assert.equal(C.canUndo.value, false);
  setOwnerRange();
  assert.deepEqual(part('V1').sliders, RANGE);
  assert.equal(C.dirty.value, true, 'saved with the next Save');
  assert.equal(C.canUndo.value, false, 'no undo step');
  setLog('R1', 'r', false);
  assert.deepEqual(part('R1').sliders, { r: { min: 0.1, max: 1e7, log: false } });
  assert.equal(C.canUndo.value, false);
});

test('moving the slider, Undo and Redo keep the range (also a range set between two moves)', () => {
  C.openDoc(DOC());
  drag('V1', 'v', 6, 7);                // moved before the range was set
  setOwnerRange();
  drag('V1', 'v', 12, 20.6);            // moved in the new range
  assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.undo()); assert.equal(part('V1').p.v, 7); assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.undo()); assert.equal(part('V1').p.v, 5); assert.deepEqual(part('V1').sliders, RANGE, 'the second Undo took the range at HEAD');
  assert.equal(C.canUndo.value, false);
  assert.ok(C.redo()); assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.redo()); assert.equal(part('V1').p.v, 20.6); assert.deepEqual(part('V1').sliders, RANGE);
});

test('setting a range keeps the redo list, and Redo keeps the range set after the Undo', () => {
  C.openDoc(DOC());
  drag('V1', 'v', 9);
  assert.ok(C.undo());
  setOwnerRange();
  assert.equal(C.canRedo.value, true, 'the redo list is kept');
  assert.ok(C.redo());
  assert.equal(part('V1').p.v, 9);
  assert.deepEqual(part('V1').sliders, RANGE);
});

test('Undo back to the saved state with the same ranges reads as saved', () => {
  C.openDoc({ ...DOC(), parts: DOC().parts.map(p => (p.id === 'V1' ? { ...p, sliders: RANGE } : p)) });
  assert.equal(C.dirty.value, false);
  drag('V1', 'v', 9);
  assert.equal(C.dirty.value, true);
  assert.ok(C.undo());
  assert.equal(C.dirty.value, false, 'nothing differs from the file');
  // a range changed after the save: Undo of the value keeps it, and the circuit stays edited
  drag('V1', 'v', 9);
  typeEnd('V1', 'v', 'max', 40);
  assert.ok(C.undo());
  assert.equal(part('V1').sliders.v.max, 40);
  assert.equal(C.dirty.value, true);
});

test('save and reopen keep the ranges; the engine document carries them only as the optional part key', () => {
  C.openDoc(DOC());
  setOwnerRange(); setLog('R1', 'r', false);
  const text = C.serialize(C.root.value);
  const saved = JSON.parse(text);
  assert.deepEqual(saved.parts.find(p => p.id === 'V1').sliders, RANGE);
  assert.equal(saved.parts.find(p => p.id === 'V1').p.sliders, undefined, 'not a parameter');
  C.openDoc(JSON.parse(text));
  assert.deepEqual(part('V1').sliders, RANGE);
  assert.equal(part('R1').sliders.r.log, false);
});

test('copy and paste, and duplicate, copy the ranges to the new part', () => {
  C.openDoc(DOC());
  setOwnerRange();
  C.selection.value = ['V1'];
  assert.ok(C.copySelection());
  const ids = C.paste([30, 30]);
  const nv = ids.find(i => i.startsWith('V'));
  assert.ok(nv && nv !== 'V1');
  assert.deepEqual(part(nv).sliders, RANGE);
  part(nv).sliders.v.max = 99; // the copy is its own (no shared object)
  assert.equal(part('V1').sliders.v.max, 30);
});

test('deleting the part drops its range; Undo of the delete brings the part back with it; a new part has the defaults', () => {
  C.openDoc(DOC());
  setOwnerRange();
  C.applyOps({ op: 'del', ids: ['V1'] });
  assert.equal(part('V1'), undefined);
  assert.ok(C.undo());
  assert.deepEqual(part('V1').sliders, RANGE, 'Undo puts the part back as it was');
  assert.ok(C.redo());
  C.applyOps({ op: 'add', part: { type: 'vdc', id: 'V5', at: [-12, 2] } });
  assert.equal(part('V5').sliders, undefined);
});

test('carryViewSettings: by part id, into sheets held in the circuit, the same object when nothing differs', () => {
  const sub = r => ({ bsc: 1, name: 's', wires: [], labels: [], probes: [], parts: [{ id: 'R9', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 1 }, ...(r ? { sliders: r } : {}) }] });
  const mk = (r1, r9) => ({ ...DOC(), parts: DOC().parts.map(p => (p.id === 'V1' && r1 ? { ...p, sliders: r1 } : p)), sheets: [{ id: 'S1', name: 'S1', at: [20, 0], doc: sub(r9) }] });
  const now = mk(RANGE, { r: { min: 1, max: 10, log: true } }), then = mk(null, null);
  const out = K.carryViewSettings(now, then);
  assert.deepEqual(out.parts.find(p => p.id === 'V1').sliders, RANGE);
  assert.deepEqual(out.sheets[0].doc.parts[0].sliders, { r: { min: 1, max: 10, log: true } });
  assert.equal(out.parts.find(p => p.id === 'R1'), then.parts.find(p => p.id === 'R1'), 'untouched parts are shared');
  assert.equal(K.carryViewSettings(now, out), out, 'nothing differs: the same object');
  // a range removed now is removed in the state Undo goes back to
  const cleared = K.carryViewSettings(mk(null, null), mk(RANGE, null));
  assert.equal(cleared.parts.find(p => p.id === 'V1').sliders, undefined);
  // a part only the earlier state has (a delete being undone) keeps its own
  const gone = { ...now, parts: now.parts.filter(p => p.id !== 'V1') };
  assert.deepEqual(K.carryViewSettings(gone, mk(RANGE, null)).parts.find(p => p.id === 'V1').sliders, RANGE);
});

// Review RV2 (0.8.0): Redo went back to history states taken before a range was set, so a range on a part whose
// place was undone and redone was lost. The range now holds in every history state of the part's life.
test('review RV2: a part placed, given a range, then Undo of the place and Redo keeps the range', () => {
  C.openDoc(DOC());
  C.applyOps({ op: 'add', part: { type: 'vdc', id: 'V5', at: [-12, 2] } });
  typeEnd('V5', 'v', 'max', 30);
  assert.ok(C.undo()); assert.equal(part('V5'), undefined);
  assert.ok(C.redo());
  assert.deepEqual(part('V5').sliders?.v?.max, 30, 'range lost after undo/redo of the add');
});
test('review RV2: placed, given a range, moved, two Undo and two Redo keep the range', () => {
  C.openDoc(DOC());
  C.applyOps({ op: 'add', part: { type: 'vdc', id: 'V5', at: [-12, 2] } });
  typeEnd('V5', 'v', 'max', 30);
  drag('V5', 'v', 12);
  assert.ok(C.undo()); assert.ok(C.undo());
  assert.ok(C.redo()); assert.ok(C.redo());
  assert.equal(part('V5').p.v, 12);
  assert.deepEqual(part('V5').sliders?.v?.max, 30, 'range lost');
});
test('review RV2: a source type change keeps the range, also through Undo and Redo', () => {
  C.openDoc(DOC());
  setOwnerRange();
  C.applyOps({ op: 'set', id: 'V1', key: 'type', value: 'vsin' });
  assert.equal(part('V1').type, 'vsin');
  assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.undo()); assert.equal(part('V1').type, 'vdc'); assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.redo()); assert.deepEqual(part('V1').sliders, RANGE);
});
test('review RV2: a range set after a rename stays through Undo and Redo of the rename (RV2-2)', () => {
  C.openDoc(DOC());
  typeEnd('V1', 'v', 'max', 20);         // a range before the rename
  C.applyOps({ op: 'set', id: 'V1', key: 'id', value: 'V9' });
  drag('V9', 'v', 7);
  typeEnd('V9', 'v', 'max', 30);         // changed after it
  assert.ok(C.undo()); assert.ok(C.undo());
  assert.equal(part('V1').sliders?.v?.max, 30, 'Undo of the rename brought back the old range');
  typeEnd('V1', 'v', 'min', -5);         // set while the rename is undone
  assert.ok(C.redo()); assert.deepEqual([part('V9').sliders?.v?.min, part('V9').sliders?.v?.max], [-5, 30]);
  assert.ok(C.redo()); assert.equal(part('V9').p.v, 7); assert.deepEqual([part('V9').sliders?.v?.min, part('V9').sliders?.v?.max], [-5, 30]);
});

test('review RV2: a range changed and set back to the saved one: Undo to the saved state reads as saved (RV2-3)', () => {
  C.openDoc({ ...DOC(), parts: DOC().parts.map(p => (p.id === 'V1' ? { ...p, sliders: RANGE } : p)) });
  drag('V1', 'v', 9);
  typeEnd('V1', 'v', 'max', 40);
  typeEnd('V1', 'v', 'max', 30);
  assert.deepEqual(part('V1').sliders, RANGE);
  assert.ok(C.undo());
  assert.equal(C.dirty.value, false, 'nothing differs from the file');
  assert.ok(C.redo()); assert.equal(C.dirty.value, true);
  typeEnd('V1', 'v', 'max', 40);
  assert.ok(C.undo());
  assert.equal(part('V1').sliders.v.max, 40);
  assert.equal(C.dirty.value, true, 'the range differs from the file');
});

test('review RV2: a new part under a deleted part id: the deleted part keeps its own range', () => {
  C.openDoc(DOC());
  C.applyOps({ op: 'del', ids: ['V1'] });
  C.applyOps({ op: 'add', part: { type: 'vdc', id: 'V1', at: [-12, 2] } });
  typeEnd('V1', 'v', 'max', 30);
  assert.ok(C.undo()); assert.equal(part('V1'), undefined);
  assert.ok(C.undo()); assert.equal(part('V1').sliders, undefined, 'the old V1 had none');
  assert.ok(C.redo()); assert.ok(C.redo()); assert.equal(part('V1').sliders?.v?.max, 30);
});
test('review RV2: a part placed inside an open sheet keeps its range through Undo and Redo of the place', async () => {
  const sub = { bsc: 1, name: 's', sim: {}, wires: [], labels: [], probes: [], parts: [{ id: 'R9', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 1 } }] };
  C.openDoc({ ...DOC(), sheets: [{ id: 'S1', name: 'box', at: [20, 0], size: [4, 4], pins: [{ name: 'A', side: 'l', offset: 0 }], doc: sub }] });
  await C.openSheet('S1');
  assert.equal(C.sheetPath.value.length, 1);
  C.applyOps({ op: 'add', part: { type: 'res', id: 'R10', at: [-12, 2] } });
  saveRange('R10', 'r', { min: 1, max: 100, log: true }, 'Ω');
  assert.ok(C.undo()); assert.ok(C.redo());
  assert.equal(C.doc.value.parts.find(p => p.id === 'R10').sliders?.r?.max, 100);
});
