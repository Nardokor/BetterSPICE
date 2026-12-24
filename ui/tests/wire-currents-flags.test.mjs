// The Energy view's power-path flow on a flag-driven rail: a power flag with a voltage is an ideal source the engine
// adds while netlisting (engine/powerSource.ts), so its current is in no part's pinI. wireCurrents' tree method alone
// left every wire between such a flag and the part it feeds at 0 (the white flow band vanished there — E-Fuse test.bsc:
// three of four regulator stages are fed by +5V/-5V/+10V flags, only the battery-fed stage showed a path).
// Run: node --test ui/tests/wire-currents-flags.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

/** R from (0,4) to (0,8), +5V flag on (0,0) over wire (0,4)-(0,0), ground on (0,12) over wire (0,12)-(0,8).
 *  Both flagged wires end on the flag/ground side as the tree's child leaf, exactly the case that read zero. */
const railDoc = (extra = {}) => ({
  bsc: 1, name: 't',
  parts: [
    { id: 'R1', type: 'res', pins: [[0, 4], [0, 8]], p: { r: 1000 } },
    { id: 'G1', type: 'gnd', pins: [[0, 12]], p: {} },
  ],
  wires: [[0, 4, 0, 0], [0, 12, 0, 8]],
  labels: [], probes: [],
  power: [{ net: '+5V', at: [0, 0], style: 'bar', v: 5, ...extra }],
});
const PINI = [[1.13e-4, -1.13e-4], null]; // into R1 top, out of R1 bottom

const run = doc => T.wireCurrents(doc, T.buildTopology(doc), PINI);

test('the wire from a voltage flag to its part carries the part current, source into the net', () => {
  const w = run(railDoc());
  // wire[0] is (0,4)->(0,0): negative = flowing (0,0) -> (0,4), i.e. from the +5V flag into R1
  assert.ok(w[0] < 0, 'current flows flag -> part: ' + w[0]);
  assert.ok(Math.abs(Math.abs(w[0]) - 1.13e-4) < 1e-15, 'the flag wire carries R1 current (got ' + w[0] + ')');
  // wire[1] is (0,12)->(0,8): negative = flowing (0,8) -> (0,12), i.e. R1 back into the ground terminal
  assert.ok(w[1] < 0 && Math.abs(Math.abs(w[1]) - 1.13e-4) < 1e-15, 'the ground wire carries the return: ' + w[1]);
});

test('a flag with no voltage (a plain net name) is not a source and repairs nothing', () => {
  const w = run(railDoc({ v: undefined, net: 'CTRL' }));
  // the plain flag's island has no source: no anchor group, and the tree leaves an unbalanced island at zero
  assert.equal(Math.abs(w[0]), 0);
});

test('two flags of one rail split the net current between their wires', () => {
  const d = railDoc();
  d.wires.push([0, 4, 2, 2]); // a second +5V flag on (2,2) wired to the same top node
  d.power.push({ net: '+5V', at: [2, 2], style: 'bar', v: 5 });
  const w = T.wireCurrents(d, T.buildTopology(d), PINI);
  assert.ok(Math.abs(Math.abs(w[0]) - 1.13e-4 / 2) < 1e-15, 'flag 1 carries half: ' + w[0]);
  assert.ok(Math.abs(Math.abs(w[2]) - 1.13e-4 / 2) < 1e-15, 'flag 2 carries half: ' + w[2]);
  assert.equal(Math.sign(w[0]), Math.sign(w[2]), 'both flow into the net');
});

test('a battery-fed circuit without flags is untouched', () => {
  const d = {
    bsc: 1, name: 't',
    parts: [{ id: 'R1', type: 'res', pins: [[0, 2], [0, 4]], p: { r: 1000 } }, { id: 'V1', type: 'vdc', pins: [[0, 4], [0, 0]], p: { v: 5 } }],
    wires: [[0, 2, 0, 0], [0, 4, 0, 4]], labels: [], probes: [], power: [],
  };
  const w = T.wireCurrents(d, T.buildTopology(d), [[1e-3, -1e-3], [-1e-3, 1e-3]]);
  assert.equal(w.length, 2);
});
