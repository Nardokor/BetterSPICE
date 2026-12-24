// Panning: the cached symbol layer and the GPU wires land on the same device pixels (ui/src/editor/blit.ts).
// Run: node --test ui/tests/pan-blit.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { blitPlacement, canvas2dWhileMoving, VIEW_REST_MS } = await import('../src/editor/blit.ts');

const M = 256;
// device px of world point x on the blitted layer: the layer was rendered with origin (layer.ox + M) css px, the
// visible window is copied from source offset sx (editor.ts draw / drawBase)
const onLayer = (x, layer, s, d, sx) => d * (layer.ox + M + x * s) - sx;
// device px of world point x where the GPU wires draw it (gl.ts: view.ox * dpr + x * scale * dpr)
const onGpu = (x, ox, s, d) => ox * d + x * s * d;

test('during a pan the wires are drawn where the blitted pins are, to the device pixel', () => {
  for (const d of [1, 1.25, 1.5, 2, 2.25]) {
    for (const s of [0.37, 1, 1.8]) {
      const layer = { ox: 113.37, oy: -41.9, scale: s };
      let worst = 0;
      // a pan in small fractional steps (trackpad, fractional scaling, CSS zoom), inside the overscan margin
      for (let i = 0; i < 400; i++) {
        const ox = layer.ox + (i * 0.613) % (M - 2) - 120, oy = layer.oy - (i * 0.291) % (M - 2) + 60;
        const at = blitPlacement(ox, oy, s, layer, M, d);
        assert.equal(at.scaled, false);
        assert.ok(Number.isInteger(at.sx) && Number.isInteger(at.sy), 'the layer is copied at a whole-pixel offset');
        for (const x of [-300, 0, 17.5, 960]) {
          assert.ok(Math.abs(onGpu(x, at.ox, s, d) - onLayer(x, layer, s, d, at.sx)) < 1e-6, `x d=${d} s=${s} i=${i}`);
          assert.ok(Math.abs(onGpu(x, at.oy, s, d) - onLayer(x, { ox: layer.oy }, s, d, at.sy)) < 1e-6, `y d=${d} s=${s} i=${i}`);
        }
        // the shown origin is the view rounded to the device pixel, never further
        assert.ok(Math.abs(at.ox - ox) * d <= 0.5 + 1e-9 && Math.abs(at.oy - oy) * d <= 0.5 + 1e-9);
        worst = Math.max(worst, Math.abs(onGpu(0, ox, s, d) - onLayer(0, layer, s, d, at.sx)));
      }
      // the exact view (how the wires were drawn before) is off the pins by up to half a device px
      assert.ok(worst > 0.3, `the old placement drifted (d=${d} s=${s}: ${worst})`);
    }
  }
});

test('a whole-pixel pan shows the exact view', () => {
  const layer = { ox: 10.5, oy: 20.25, scale: 1 };
  const at = blitPlacement(layer.ox + 37, layer.oy - 12, 1, layer, M, 1);
  assert.equal(at.ox, layer.ox + 37);
  assert.equal(at.oy, layer.oy - 12);
  assert.equal(at.sx, M - 37);
  assert.equal(at.sy, M + 12);
});

test('a zoom gesture (layer drawn scaled) keeps the exact view', () => {
  const at = blitPlacement(3.3, 4.4, 1.1, { ox: 0, oy: 0, scale: 1 }, M, 1.25);
  assert.equal(at.scaled, true);
  assert.equal(at.ox, 3.3);
  assert.equal(at.oy, 4.4);
});

test('while the view moves, the wires are drawn with the symbols on one Canvas2D layer, and on the GPU again once it rests', () => {
  const t0 = 10_000;
  assert.equal(canvas2dWhileMoving(true, t0, t0 + 16), true, 'panning: one layer');
  assert.equal(canvas2dWhileMoving(true, t0, t0 + VIEW_REST_MS - 1), true, 'just stopped: still one layer');
  assert.equal(canvas2dWhileMoving(true, t0, t0 + VIEW_REST_MS + 1), false, 'resting: GPU layers again');
  assert.equal(canvas2dWhileMoving(true, 0, t0), false, 'never panned');
  assert.equal(canvas2dWhileMoving(false, t0, t0 + 16), false, 'no GPU: always Canvas2D anyway');
});
