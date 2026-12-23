// The Energy view's power-path flow on a flag-driven rail: a power flag with a voltage is an ideal source the engine
// adds while netlisting (engine/powerSource.ts), so its current is in no part's pinI. wireCurrents' tree method alone
// left every wire between such a flag and the part it feeds at 0 (the white flow band vanished there — E-Fuse test.bsc:
// three of four regulator stages are fed by +5V/-5V/+10V flags, only the battery-fed stage showed a path).
// A net label, a flag without a voltage and a sheet port feed a wire the same way: the net's current comes in at the name.
// Run: node --test ui/tests/wire-currents-flags.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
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

test('a flag with no voltage is not a source: it brings the current of the source its net has elsewhere', () => {
  const d = railDoc({ v: undefined, net: 'CTRL' });
  // a battery on the same net name, on wires of its own: R1's current leaves its + pin and enters at its - pin
  d.parts.push({ id: 'B1', type: 'vdc', pins: [[20, 4], [20, 8]], p: { v: 5 } }, { id: 'G2', type: 'gnd', pins: [[20, 12]], p: {} });
  d.wires.push([20, 0, 20, 4], [20, 8, 20, 12]);
  d.power.push({ net: 'CTRL', at: [20, 0], style: 'bar' });
  const i = 1.13e-4, w = T.wireCurrents(d, T.buildTopology(d), [[i, -i], null, [-i, i], null]);
  // each wire from its end a to its end b
  assert.deepEqual([...w], [-i, -i, -i, -i]);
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

/** The document with every wire turned end for end: its currents change sign and nothing else. */
const turned = d => ({ ...d, wires: d.wires.map(([a, b, c, e]) => [c, e, a, b]) });
/** Wire currents of `d` in both drawing directions against `want` (A, from end a to end b). */
function both(d, pinI, want, extra) {
  for (const [doc, sign] of [[d, 1], [turned(d), -1]]) {
    const w = T.wireCurrents(doc, T.buildTopology(doc), pinI, undefined, extra);
    want.forEach((x, k) => assert.ok(Math.abs(sign * w[k] - x) < 1e-15, `wire ${k}: ${sign * w[k]}, expected ${x}`));
  }
}

test('a battery-fed circuit without flags: the loop current in both wires', () => {
  const d = {
    bsc: 1, name: 't',
    parts: [{ id: 'R1', type: 'res', pins: [[0, 2], [0, 4]], p: { r: 1000 } }, { id: 'V1', type: 'vdc', pins: [[4, 2], [4, 4]], p: { v: 1 } }],
    wires: [[0, 2, 4, 2], [0, 4, 4, 4]], labels: [], probes: [], power: [],
  };
  both(d, [[1e-3, -1e-3], [-1e-3, 1e-3]], [-1e-3, 1e-3]);
});

/** Battery B1 with a net label VDD on its + wire, and R1 fed by a second VDD label. Both returns are ground symbols. */
const labelDoc = () => ({
  bsc: 1, name: 't',
  parts: [
    { id: 'B1', type: 'vdc', pins: [[0, 4], [0, 8]], p: { v: 5 } }, { id: 'G1', type: 'gnd', pins: [[0, 10]], p: {} },
    { id: 'R1', type: 'res', pins: [[20, 4], [20, 8]], p: { r: 1000 } }, { id: 'G2', type: 'gnd', pins: [[20, 10]], p: {} },
  ],
  wires: [[0, 4, 4, 4], [0, 8, 0, 10], [16, 4, 20, 4], [20, 8, 20, 10]],
  labels: [{ name: 'VDD', at: [4, 4] }, { name: 'VDD', at: [16, 4] }], probes: [], power: [],
});

test('the wire between a net label and a part carries its current, whichever way it is drawn', () => {
  both(labelDoc(), [[-5e-3, 5e-3], null, [5e-3, -5e-3], null], [5e-3, -5e-3, 5e-3, 5e-3]);
});

test('a flag under one name feeds a part that a label joins to its net', () => {
  const d = labelDoc();
  // the battery becomes a +5V flag on the wire of the first VDD label
  d.parts.splice(0, 2);
  d.wires.splice(1, 1);
  d.power.push({ net: '+5V', at: [0, 4], style: 'bar', v: 5 });
  both(d, [[5e-3, -5e-3], null], [5e-3, 5e-3, 5e-3]);
});

test('a label named GND is the main ground', () => {
  const d = labelDoc();
  d.parts.pop();
  d.labels.push({ name: 'GND', at: [20, 10] });
  both(d, [[-5e-3, 5e-3], null, [5e-3, -5e-3]], [5e-3, -5e-3, 5e-3, 5e-3]);
});

test('inside a sheet the port brings the current, and a sheet pin takes it on the sheet above', () => {
  const child = {
    bsc: 1, name: 'c', parts: [{ id: 'R1', type: 'res', pins: [[4, 0], [4, 4]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[4, 6]], p: {} }],
    wires: [[0, 0, 4, 0], [4, 4, 4, 6]], labels: [], probes: [], power: [], ports: [{ name: 'IN', at: [0, 0], dir: 'in' }],
  };
  both(child, [[2e-3, -2e-3], null], [2e-3, 2e-3]);
  const d = labelDoc();
  // the box takes 2 mA at (24,4), on a wire from R1's pin
  d.wires.push([20, 4, 24, 4]);
  both(d, [[-7e-3, 7e-3], null, [5e-3, -5e-3], null], [7e-3, -7e-3, 7e-3, 5e-3, 2e-3], new Map([['24,4', 2e-3]]));
});
