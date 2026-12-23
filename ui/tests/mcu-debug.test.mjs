// The MCU debugger's breakpoints in the document: part-level `breakpoints` (not in the code text, not a parameter the
// engine reads), sorted and cleared, and moved with their lines when the code changes above them.
// Run: node --test ui/tests/mcu-debug.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp } = await vite.ssrLoadModule('/src/editor/docops.ts');
const { shiftBreakpoints } = await vite.ssrLoadModule('/src/panels/inspector/mcuBreakpoints.ts');

const code = 'pin LED out\nloop\n  LED toggle\n  wait 500ms\nend\n';
const doc = () => ({ bsc: 1, name: 't', sim: {}, parts: [{ id: 'U1', type: 'mcu', pins: [[0, 0], [0, 4], [4, 2]], p: { code } }], wires: [], labels: [], probes: [] });

test('breakpoints sit on the part, next to the code, and change nothing the engine reads', () => {
  const r = applyOp(doc(), { op: 'set', id: 'U1', key: 'breakpoints', value: [4, 3, 3, 0, 2.5] });
  const u = r.doc.parts[0];
  assert.deepEqual(u.breakpoints, [3, 4], 'whole line numbers above 0, sorted, once each');
  assert.equal(u.p.code, code, 'the code text is untouched');
  assert.equal(u.p.breakpoints, undefined, 'not a parameter');
  assert.equal(r.kind, 'meta', 'no engine rebuild');
  const r2 = applyOp(r.doc, { op: 'set', id: 'U1', key: 'breakpoints', value: [] });
  assert.equal('breakpoints' in r2.doc.parts[0], false, 'no breakpoints: the key goes');
});

test('breakpoints move with their lines', () => {
  // a line added at the top: lines below move down one
  assert.deepEqual(shiftBreakpoints(code, '# blink\n' + code, [3, 4]), [4, 5]);
  // a line taken out above
  assert.deepEqual(shiftBreakpoints(code, code.replace('pin LED out\n', ''), [3]), [2]);
  // an edit below or on the line keeps the number
  assert.deepEqual(shiftBreakpoints(code, code.replace('wait 500ms', 'wait 100ms'), [3, 4]), [3, 4]);
  // no change, no breakpoints
  assert.deepEqual(shiftBreakpoints(code, code, [3]), [3]);
  assert.deepEqual(shiftBreakpoints(code, 'x', []), []);
  // the code got shorter than a breakpoint: it goes
  assert.deepEqual(shiftBreakpoints(code, 'pin LED out\n', [4]), []);
});
