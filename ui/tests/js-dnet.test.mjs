// The digital network (`dnet`, crates/bs-engine/src/devices/dnet.rs) in the JS fallback engine (ui/src/engine/js/j6/dnet.ts):
// flip-flops and latches against the event times of ngspice 47's XSPICE cells on the same circuit (the numbers of the Rust
// test v3_dnet.rs), three-valued gates, shared nodes, a ring, a live edit and the refused lines.
// Run: node --test ui/tests/js-dnet.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { parseNet } = await vite.ssrLoadModule('/src/engine/js/j6/dnet.ts');

/** parts as [id, type, nets, p]; net '0' is ground */
function doc(list, dt) {
  const parts = [], labels = [], at = {};
  let x = 0;
  for (const [id, type, nets, p] of list) {
    const pins = nets.map(n => {
      x += 2;
      if (n === '0') parts.push({ id: `G${x}`, type: 'gnd', pins: [[x, 0]] });
      else { labels.push({ name: n, at: [x, 0] }); at[n] ??= `${x},0`; }
      return [x, 0];
    });
    parts.push({ id, type, pins, p });
  }
  return { d: { bsc: 1, name: 'dnet', sim: { dt }, parts, wires: [], labels, probes: [] }, at };
}
function start({ d }) {
  const e = new JsEngine();
  const diags = e.load(structuredClone(d)).filter(x => x.severity === 'error');
  assert.deepEqual(diags, []);
  return e;
}
const v = (e, at, n) => e.frame().nodeV[e.topo.netOf.get(at[n])] ?? 0;
function events(e, at, names, stop) {
  const out = Object.fromEntries(names.map(n => [n, []]));
  const look = () => { for (const n of names) { const y = v(e, at, n), k = Math.round(y); if (Math.abs(y - k) < 1e-3 && out[n].at(-1)?.[1] !== k) out[n].push([e.frame().t * 1e6, k]); } };
  look(); e.onStep = look;
  const r = e.advance(stop, 60000);
  assert.ok(!r.halted, JSON.stringify(r.diags ?? r));
  return out;
}

test('flip-flops and latches move when ngspice\'s do', () => {
  const net = 'adc 0 0 1 2 1e-12 1e-12;adc 1 1 1 2 1e-12 1e-12;adc 2 2 1 2 1e-12 1e-12;adc 3 3 1 2 1e-12 1e-12;'
    + 'dff 0 1 2 3 > 4 5 100e-9 200e-9 300e-9 0 10e-9 20e-9;dlat 0 1 2 3 > 6 7 100e-9 150e-9 200e-9 300e-9 0 10e-9 20e-9;'
    + 'jkff 0 0 1 2 3 > 8 9 100e-9 200e-9 300e-9 0 10e-9 20e-9;srlat 2 3 1 - - > 10 11 100e-9 150e-9 200e-9 300e-9 0 10e-9 20e-9;'
    + Array.from({ length: 8 }, (_, k) => `dac ${k + 4} ${k + 4} 0 2 1 1e-12 1e-12`).join(';');
  const pwl = pts => ({ points: pts.map(([t, y]) => [t * 1e-6, y]) });
  const outs = ['o1', 'on1', 'o2', 'on2', 'o3', 'on3', 'o4', 'on4'];
  const c = doc([
    ['VD', 'vpwl', ['d', '0'], pwl([[0, 0], [1, 0], [1.1, 3], [5, 3], [5.1, 0]])],
    ['VC', 'vpwl', ['c', '0'], pwl([[0, 0], [2, 0], [3, 3], [5, 3], [6, 0], [8, 0], [9, 3], [11, 3], [12, 0], [14, 0], [15, 3], [17, 3], [18, 0], [20, 0], [21, 3]])],
    ['VS', 'vpwl', ['s', '0'], pwl([[0, 0], [13, 0], [14, 3], [15, 3], [16, 0]])],
    ['VR', 'vpwl', ['r', '0'], pwl([[0, 0], [17, 0], [18, 3], [19, 3], [20, 0]])],
    ['U1', 'dnet', ['d', 'c', 's', 'r', ...outs], { net }],
    ...outs.map((o, k) => [`RL${k}`, 'res', [o, '0'], { r: 1e6 }]),
  ], 5e-9);
  const got = events(start(c), c.at, outs, 22e-6);
  const want = {
    o1: [[0, 0], [2.778, 2], [8.788, 0], [13.878, 2], [17.988, 0]], on1: [[0, 2], [2.788, 0], [8.778, 2], [13.888, 0], [17.978, 2]],
    o2: [[0, 0], [2.828, 2], [5.158, 1], [5.188, 0], [13.878, 2], [15.558, 0]], on2: [[0, 2], [2.838, 0], [5.148, 1], [5.178, 2], [13.888, 0], [15.548, 2]],
    o3: [[0, 0], [2.778, 2], [17.988, 0]], on3: [[0, 2], [2.788, 0], [17.978, 2]],
    o4: [[0, 0], [14.828, 2], [15.458, 1]], on4: [[0, 2], [14.838, 0], [15.448, 1]],
  };
  for (const o of outs) {
    assert.deepEqual(got[o].map(e => e[1]), want[o].map(e => e[1]), `${o}: ${JSON.stringify(got[o])}`);
    got[o].forEach((g, k) => assert.ok(Math.abs(g[0] - want[o][k][0]) < 0.012, `${o}: ${JSON.stringify(got[o])}`));
  }
});

test('gates follow three-valued logic and a shared node takes the strongest driver', () => {
  const level = (cells, a, b) => {
    const c = doc([['VA', 'vdc', ['a', '0'], { v: a }], ['VB', 'vdc', ['b', '0'], { v: b }], ['U1', 'dnet', ['a', 'b', 'o'], { net: `adc 0 0 1 2;adc 1 1 1 2;${cells};dac 2 2 0 2 1` }], ['RL', 'res', ['o', '0'], { r: 1e3 }]], 1e-6);
    return Math.round(v(start(c), c.at, 'o'));
  };
  const at = [[0, 0], [0, 3], [3, 0], [3, 3], [0, 1.5], [3, 1.5]];
  const dc = { and: [0, 0, 0, 2, 0, 1], nand: [2, 2, 2, 0, 2, 1], or: [0, 2, 2, 2, 1, 2], nor: [2, 0, 0, 0, 1, 0], xor: [0, 2, 2, 0, 1, 1], xnor: [2, 0, 0, 2, 1, 1] };
  for (const [g, want] of Object.entries(dc)) assert.deepEqual(at.map(([a, b]) => level(`${g} 0 1 > 2`, a, b)), want, g);
  assert.deepEqual(at.slice(0, 4).map(([a, b]) => level('oc 0 > 2;oc 1 > 2;pu > 2', a, b)), [0, 0, 0, 2]);
  assert.deepEqual(at.slice(0, 4).map(([a, b]) => level('tri 0 1 > 2;tri ~0 ~1 > 2', a, b)), [2, 0, 0, 2]);
});

test('a ring of inverters runs at its delays', () => {
  const c = doc([['U1', 'dnet', ['o'], { net: 'inv 0 > 1 20e-9 30e-9;inv 1 > 2 20e-9 30e-9;inv 2 > 0 20e-9 30e-9;dac 0 0 0 2 1 1e-9 1e-9' }], ['RL', 'res', ['o', '0'], { r: 1e3 }]], 5e-9);
  const up = events(start(c), c.at, ['o'], 2e-6).o.filter(e => e[1] === 2 && e[0] > 0.2).map(e => e[0]);
  assert.ok(up.length > 8, JSON.stringify(up));
  up.slice(1).forEach((t, k) => assert.ok(Math.abs(t - up[k] - 0.15) < 1e-3, JSON.stringify(up)));
});

test('a Schmitt input holds between its levels as ngspice\'s does', () => {
  const c = doc([['VA', 'vpwl', ['a', '0'], { points: [[0, 1.3], [50e-6, 1.3], [100e-6, 3], [200e-6, 1.3], [250e-6, 1.3], [300e-6, 0]] }],
    ['U1', 'dnet', ['a', 'o'], { net: 'adc 0 0 1.7 0.9;dac 0 1 0 3 1' }], ['RL', 'res', ['o', '0'], { r: 1e3 }]], 100e-9);
  const got = events(start(c), c.at, ['o'], 300e-6).o.filter(e => e[1] === 0 || e[1] === 3);
  assert.deepEqual(got.map(e => e[1]), [0, 3, 0], JSON.stringify(got));
  assert.ok(Math.abs(got[1][0] - 61.76) < 0.2 && Math.abs(got[2][0] - 265.38) < 0.2, JSON.stringify(got));
});

test('a line that does not read is refused with its text', () => {
  for (const [s, m] of [['and 0 1 2 1e-9 1e-9', 'it has no >'], ['adc 9 0 1 2', '9 is not a pin'], ['foo 0 > 1', 'foo is not an element'], ['tri 0 > 1', 'tri has 1 inputs'], ['inv 0 > 1 -1e-9', 'below 0'], ['inv 0 > 1', 'no adc or dac']]) {
    assert.throws(() => parseNet(s, 3), e => e.message.includes(m), s);
  }
});

test('a switch with hysteresis switches where ngspice\'s does', () => {
  const p = { von: 2.5, voff: 1.5, ron: 1, roff: 1e6, hold: 1 };
  const c = doc([['VC', 'vpwl', ['c', '0'], { points: [[0, 0], [1e-4, 5], [2e-4, 0]] }], ['VD', 'vdc', ['d', '0'], { v: 1 }], ['VM', 'vdc', ['m', '0'], { v: 2.2 }],
    ['R1', 'res', ['d', 'a'], { r: 1e3 }], ['S1', 'vswitch', ['a', '0', 'c', '0'], p], ['R2', 'res', ['d', 'e'], { r: 1e3 }], ['S2', 'vswitch', ['e', '0', 'm', '0'], p],
    ['R3', 'res', ['d', 'f'], { r: 1e3 }], ['S3', 'vswitch', ['f', '0', 'm', '0'], { ...p, ic: 1 }]], 1e-6);
  const e = start(c), at = [];
  assert.ok(Math.abs(v(e, c.at, 'e') - 0.999) < 1e-4 && Math.abs(v(e, c.at, 'f') - 0.001) < 1e-4);
  let was = v(e, c.at, 'a') > 0.5;
  e.onStep = () => { const now = v(e, c.at, 'a') > 0.5; if (now !== was) { at.push(v(e, c.at, 'c')); was = now; } };
  e.advance(2e-4, 60000);
  assert.equal(at.length, 2, JSON.stringify(at));
  assert.ok(Math.abs(at[0] - 2.5) < 0.01 && Math.abs(at[1] - 1.5) < 0.01, JSON.stringify(at));
});
