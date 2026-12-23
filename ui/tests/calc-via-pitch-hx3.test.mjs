// Bug hunt HX3-3: the via calculator's thermal pad with a pitch of 0 or below the plated via diameter. Pitch 0 made the
// via count Infinity (the pad drawing then ran out of memory: "Invalid string length", the Advanced view broke after a
// 5 s freeze), 0.01 mm drew 236 x 236 overlapping vias (1.5 s per edit). Vias closer than one plated diameter would
// merge: the count is what fits at that diameter, and a valid pitch keeps its old numbers.
// HX3-7: a huge pad (1e9 mm typed) drew every via (Infinity of them in effect): the drawing now shows at most 24 a side.
// Run: node --test ui/tests/calc-via-pitch-hx3.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const VM = await vite.ssrLoadModule('/src/calc/adv/via/model.ts');
const VP = await vite.ssrLoadModule('/src/calc/adv/via/pic.ts');

test('a pitch of 0, or below the plated diameter, gives a finite via count and a small drawing', () => {
  for (const pitch of [0, 1e-9, 0.01e-3, 0.2e-3]) {
    const r = VM.viSolve({ ...VM.viDefaults(), pitch });
    assert.ok(Number.isFinite(r.A0.n) && r.A0.n >= 1 && r.A0.n <= 100, `pitch ${pitch}: ${r.A0.n} vias`);
    assert.ok(Number.isFinite(r.A0.th) && r.A0.th > 0, `pitch ${pitch}: theta ${r.A0.th}`);
    const svg = VP.viPad(r);
    assert.ok(svg.length < 50000, `pitch ${pitch}: drawing ${svg.length} characters`);
  }
});

test('a pitch at or above the plated diameter keeps its numbers (3 x 3 mm pad, 1 mm pitch: 3 x 3 vias)', () => {
  const r = VM.viSolve(VM.viDefaults());
  assert.equal(r.A0.nx, 3); assert.equal(r.A0.ny, 3); assert.equal(r.A0.n, 9);
  // at exactly the plated diameter (0.35 mm): floor((3 - 0.35 - 0.3) / 0.35) + 1 = 7 a side
  const d = VM.viSolve({ ...VM.viDefaults(), pitch: 0.35e-3 });
  assert.equal(d.A0.nx, 7);
});

test('a huge pad draws at most 24 vias a side and keeps the real count (HX3-7)', () => {
  const r = VM.viSolve({ ...VM.viDefaults(), padL: 0.2, padW: 0.2 });
  // floor((200 - 0.35 - 0.3) / 1) + 1 = 200 a side
  assert.equal(r.A0.nx, 200); assert.equal(r.A0.n, 200 * 200);
  const svg = VP.viPad(r);
  assert.ok(svg.length < 150000, `drawing ${svg.length} characters`);
  assert.equal((svg.match(/<circle/g) || []).length, 2 * 24 * 24);
  assert.ok(svg.includes('200 × 200 vias'));
  // up to 24 a side every via is drawn where it is
  const s = VM.viSolve({ ...VM.viDefaults(), padL: 0.015, padW: 0.015 });
  assert.equal((VP.viPad(s).match(/<circle/g) || []).length, 2 * s.A0.n);
});
