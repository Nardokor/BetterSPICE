// Text inside a turned symbol stays upright (pen.text) and a turned flag's name clears its own line (flagNameSpot).
// Run: node --test ui/tests/rotate-text.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
import { after } from 'node:test';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { CanvasPen, staysUpright } = await vite.ssrLoadModule('/src/editor/symbols/pen.ts');
const { flagNameSpot } = await vite.ssrLoadModule('/src/editor/extras.ts');

/** a recording 2D context: the transform is what the pen sets before fillText */
function fakeCtx(m) {
  const rec = { calls: [] };
  const ctx = {
    getTransform: () => m, save() {}, restore() {}, translate() {},
    setTransform(a, b, c, d, e, f) { this.t = { a, b, c, d, e, f }; },
    fillText(s) { rec.calls.push({ s, t: this.t, align: this.textAlign }); },
  };
  return { ctx, rec };
}
const turn = (r, mir) => { // the matrix of a symbol turned r quarter turns, mirrored or not, at scale 2, at (100, 50)
  let m = [mir ? -1 : 1, 0, 0, 1];
  for (let k = 0; k < r; k++) { const [x, y, z, w] = m; m = [-y, x, -w, z]; }
  return { a: m[0] * 2, b: m[1] * 2, c: m[2] * 2, d: m[3] * 2, e: 100, f: 50 };
};

test('glyphs and short words are upright, longer text and pin text run along', () => {
  assert.equal(staysUpright('J', {}), true);
  assert.equal(staysUpright('TEC', {}), true);
  assert.equal(staysUpright('LM358', {}), false);
  assert.equal(staysUpright('1', { along: true }), false);
  assert.equal(staysUpright('LONGER', { along: false }), true);
});

test('an upright glyph has no tilt at any of the four turns, mirrored or not', () => {
  for (const mir of [false, true]) for (let r = 0; r < 4; r++) {
    const { ctx, rec } = fakeCtx(turn(r, mir));
    const pen = new CanvasPen(ctx, { font: 'Barlow', resolve: () => '#fff' });
    pen.text('J', 0, 0, {});
    const t = rec.calls[0].t;
    assert.ok(Math.abs(t.b) < 1e-9 && Math.abs(t.c) < 1e-9 && t.a > 0 && t.d > 0, `r${r} m${mir}: ${JSON.stringify(t)}`);
  }
});

test('a turned flag name stays clear of its own line', () => {
  for (const st of ['bar', 'arrow', 'gnd', 'chassis']) for (const mir of [false, true]) for (let r = 0; r < 4; r++) {
    const s = flagNameSpot(st, r, mir);
    const far = st === 'gnd' || st === 'chassis' ? 22 : st === 'arrow' ? 19 : 12;
    if (Math.abs(s.dx) > 0.5 * Math.abs(s.dy) && s.align !== 'center') {
      // to the side: the name starts beyond the end of the symbol and runs away from it
      assert.ok(Math.abs(s.dx) >= far + 4, `${st} r${r} m${mir}: ${JSON.stringify(s)}`);
      assert.equal(s.align, s.dx > 0 ? 'left' : 'right');
    } else assert.equal(s.align, 'center');
  }
  // 90 degrees turned: the name is on the far side, off the stem
  const s = flagNameSpot('bar', 1, false);
  assert.notEqual(s.align, 'center');
});
