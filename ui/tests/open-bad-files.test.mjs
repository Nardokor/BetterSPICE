// BRK-08, UX-12 and the parser half of BRK-09: a file that is not a circuit is refused in plain words (no raw parser
// text, line and column when known), a circuit with the wrong shape is refused, a part of an unknown type opens with a
// diagnostic, a junk import says it found nothing, and a failed open leaves no tab behind.
// Run: node --test ui/tests/open-bad-files.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const I = await vite.ssrLoadModule('/src/panels/import/importer.ts');

const good = { bsc: 1, name: 'g', parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1 } }], wires: [], labels: [], probes: [] };
const diag = () => C.docDiags.peek().map(d => d.message).join(' | ');

test('invalid JSON: plain words with the line and column, never the parser text', () => {
  C.openDoc(good);
  assert.equal(C.openDoc('{"bsc": 1,\n "name": "x" "parts": []}', 'a.bsc'), false);
  assert.match(diag(), /not a valid BetterSPICE circuit/);
  assert.match(diag(), /line 2/);
  assert.doesNotMatch(diag(), /Expected|Unexpected|position/);
});
test('a web page, an empty file and plain text each get their own sentence', () => {
  for (const [text, re] of [['<!DOCTYPE html><html></html>', /web page/], ['  \n', /empty/], ['hello', /not a valid BetterSPICE circuit/]]) {
    C.clearDocDiags();
    assert.equal(C.openDoc(text, 'b.bsc'), false);
    assert.match(diag(), re); assert.doesNotMatch(diag(), /Unexpected/);
  }
});
test('wrong shape: parts / wires / labels / probes must be arrays', () => {
  for (const k of ['parts', 'wires', 'labels', 'probes']) {
    C.clearDocDiags();
    assert.equal(C.openDoc({ ...good, [k]: 'nope' }), false, k);
    assert.match(diag(), new RegExp(`"${k}" must be an array`));
  }
  // missing or null stay fine
  assert.equal(C.openDoc({ bsc: 1, name: 'e' }), true);
  assert.equal(C.openDoc({ ...good, probes: null }), true);
});
test('a failed open leaves no extra tab and keeps the open circuit', () => {
  C.openDoc(good);
  const n = C.docs.peek().length, id = C.activeDoc.peek();
  assert.equal(C.openTab('{"bsc":1,"parts":"nope"}', 'c.bsc'), null);
  assert.equal(C.docs.peek().length, n); assert.equal(C.activeDoc.peek(), id);
  assert.equal(C.openTab('<html>', 'd.bsc'), null);
  assert.equal(C.docs.peek().length, n);
});
test('an unknown part type opens, with a warning that names the part', () => {
  C.clearDocDiags();
  assert.equal(C.openDoc({ ...good, parts: [{ id: 'Z1', type: 'flux_capacitor', pins: [[1, 1], [2, 2]], p: {} }] }), true);
  const d = C.docDiags.peek().find(x => x.code === 'W_UNKNOWN_TYPE');
  assert.ok(d, 'diagnostic'); assert.match(d.message, /Z1.*flux_capacitor/); assert.equal(d.severity, 'warning');
});
test('a known type opens without that warning', () => {
  C.clearDocDiags(); C.openDoc(good);
  assert.ok(!C.docDiags.peek().some(x => x.code === 'W_UNKNOWN_TYPE'));
});
test('the reason of an empty import is the warning text of the importer, never [object Object] (HU3)', () => {
  const n = C.docs.peek().length;
  const empty = { bsc: 1, name: 'w', parts: [], wires: [], labels: [], probes: [] };
  const w = [{ severity: 'warning', code: 'W_NO_ELEMENTS', message: 'No elements found in the netlist.', fix: 'Check the file.' }];
  assert.throws(() => I.finishImport('words.cir', { doc: empty, report: { warnings: w } }), e => /has no parts or wires/.test(e.message) && /No elements found/.test(e.message) && !/object Object/.test(e.message));
  assert.throws(() => I.finishImport('old.cir', { doc: empty, report: { warnings: ['plain text'] } }), /plain text/);
  assert.equal(C.docs.peek().length, n);
});
test('an import that found nothing says so and opens no tab', () => {
  const n = C.docs.peek().length;
  assert.throws(() => I.finishImport('junk.asc', { doc: { bsc: 1, name: 'junk', parts: [], wires: [], labels: [], probes: [] }, report: {} }), /junk\.asc has no parts or wires/i);
  assert.equal(C.docs.peek().length, n);
});
