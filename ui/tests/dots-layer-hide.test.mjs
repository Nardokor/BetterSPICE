// The GPU current dot layer (ui/src/editor/dotsgl.ts) takes its dots off the screen by hiding its canvas, not only by
// clearing it. Zoomed out below the dot zoom (Editor.draw: scale 0.3) the layer gets one clear and then nothing until a
// zoom back in, and a WebGL canvas whose last frame was a lone gl.clear is not reliably repainted: the last dots stayed
// on screen, frozen. Run: node --test ui/tests/dots-layer-hide.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { DotLayer, buildDotSegs, fillDyn } = await import('../src/editor/dotsgl.ts');

/** A WebGL2 context that accepts every call and records the clears and draws. */
function fakeGl(calls) {
  const obj = () => ({});
  return new Proxy({}, {
    get(_t, k) {
      if (typeof k !== 'string') return undefined;
      if (/^[A-Z_0-9]+$/.test(k)) return 1;                       // enum constants
      if (k === 'clear') return () => calls.push('clear');
      if (k === 'drawArraysInstanced') return () => calls.push('draw');
      if (k === 'getShaderParameter' || k === 'getProgramParameter') return () => true;
      if (/^create|^get/.test(k)) return obj;
      return () => {};
    },
  });
}

function layer() {
  const calls = [];
  const canvas = { width: 800, height: 600, style: { visibility: '' }, className: '', setAttribute() {}, addEventListener() {}, remove() {}, getContext: () => fakeGl(calls) };
  const host = { insertBefore() {} };
  globalThis.document = { createElement: () => canvas };
  const L = DotLayer.create(host, { nextSibling: null }, () => {});
  assert.ok(L, 'layer created on the fake context');
  return { L, canvas, calls };
}

const doc = { wires: [[0, 0, 5, 0]] }, geo = { parts: [] };
const frame = { wireI: [1e-3], pinI: [] };

function drawDots(L) {
  const s = L.setSegs(doc, geo, 20);
  const dyn = new Float32Array(s.n * 2), bins = new Float32Array(s.n);
  const any = fillDyn(s, frame, new Float64Array([3]), dyn, bins, true);
  L.draw({ scale: 0.5, ox: 0, oy: 0, dpr: 1 }, dyn, any, '#ffffff', '#000000');
}

test('zooming out below the dot zoom hides the layer: the dots drawn last cannot stay on screen', () => {
  const { L, canvas, calls } = layer();
  drawDots(L);
  assert.deepEqual(calls, ['clear', 'draw']);
  assert.equal(canvas.style.visibility, '', 'dots drawn: shown');
  assert.equal(L.visible, true);
  // Editor.draw at scale <= 0.3: gpuDots is false, the layer is cleared and then left alone
  L.clear();
  assert.equal(canvas.style.visibility, 'hidden', 'cleared: hidden, whether or not the compositor repaints the clear');
  assert.equal(L.visible, false);
  assert.deepEqual(calls, ['clear', 'draw', 'clear'], 'the drawing buffer is emptied too');
  // the next full draws while zoomed out: nothing more to do, still hidden
  L.clear(); L.clear();
  assert.equal(calls.length, 3);
  assert.equal(canvas.style.visibility, 'hidden');
  // zoomed back in: the dots are drawn again and shown
  drawDots(L);
  assert.equal(canvas.style.visibility, '');
  assert.equal(L.visible, true);
});

test('an empty dot frame (no current above I_MIN) hides the layer as well', () => {
  const { L, canvas } = layer();
  drawDots(L);
  const s = L.setSegs(doc, geo, 20);
  const dyn = new Float32Array(s.n * 2), bins = new Float32Array(s.n);
  const any = fillDyn(s, { wireI: [0], pinI: [] }, new Float64Array(1), dyn, bins, true);
  assert.equal(any, false);
  L.draw({ scale: 1, ox: 0, oy: 0, dpr: 1 }, dyn, any, '#ffffff', '#000000');
  assert.equal(canvas.style.visibility, 'hidden');
});

test('a layer already empty (resized, never drawn) is still hidden by a clear', () => {
  const { L, canvas, calls } = layer();
  L.resize(1024, 768);
  L.clear();
  assert.equal(canvas.style.visibility, 'hidden');
  assert.equal(calls.length, 0, 'no GL work for an empty canvas');
  assert.equal(buildDotSegs(doc, geo, 20).n, 1);
});
