// A part put in series on a wire at computed points (the "Add 330 Ω in series" quick fix of a diode across a source,
// the PCB calculators' "in series with the selected wire") put its pins where they fell. A pin that lands where another
// wire crosses without a junction splits that wire and joins its net to the wire's: the fix shorted two nets. The pins
// now go to the nearest spot no crossing wire runs through (the same class as f5db0aded, the bleeder quick fix).
// Run: node --test ui/tests/series-on-crossed-wire.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
globalThis.window = globalThis;
globalThis.addEventListener = () => {}; globalThis.removeEventListener = () => {};
globalThis.location = { href: 'http://localhost/', search: '', hash: '', origin: 'http://localhost', pathname: '/' };
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: k => { store.delete(k); }, get length() { return store.size; }, key: i => [...store.keys()][i] ?? null };
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); });
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const T = await vite.ssrLoadModule('/src/engine/types.ts');
const Tr = await vite.ssrLoadModule('/src/calc/defs/trace.ts');
const Dg = await vite.ssrLoadModule('/src/panels/diagnostics/Diagnostics.tsx');

const net = (x, y) => C.topology.peek().netOf.get(T.pkey(x, y));
const label = name => { const l = C.doc.peek().labels.find(q => q.name === name); return net(l.at[0], l.at[1]); };

/** a wire from A (0, 0) to B (20, 0), crossed at x = 8 by a wire of net X that has no junction there */
const crossed = () => ({ bsc: 1, name: 'x', parts: [], probes: [],
  wires: [[0, 0, 20, 0], [8, -5, 8, 5]], labels: [{ name: 'A', at: [0, 0] }, { name: 'B', at: [20, 0] }, { name: 'X', at: [8, -5] }] });

test('a calculator part in series with the selected wire keeps its pins off a wire that crosses it', () => {
  assert.equal(C.openDoc(crossed(), null), true);
  assert.notEqual(label('A'), label('X'));
  const ops = Tr.seriesOps([0, 0, 20, 0], [{ type: 'res', id: 'R_TRACE', p: { r: 1 } }], C.doc.peek().wires);
  assert.ok(ops, 'the wire is long enough');
  assert.ok(C.applyOps(ops, 'user'));
  const [a, b, x] = [label('A'), label('B'), label('X')];
  assert.ok(a !== x && b !== x, `the series part joined net X: ${JSON.stringify(C.doc.peek().wires)}`);
  assert.notEqual(a, b, 'R_TRACE is in series between A and B');
  // with nothing crossing, the part stays centred on the wire (as before)
  assert.deepEqual(Tr.seriesOps([0, 0, 20, 0], [{ type: 'res', id: 'R', p: {} }], [[0, 0, 20, 0]])[0].part.pins, [[8, 0], [12, 0]]);
});

test('the 330 Ω quick fix of a diode across a source keeps its pins off a wire that crosses the diode\'s wire', () => {
  // D1 at the right end of the wire, its first pin on (12, 0): the fix walks the wire from there towards A
  const d = crossed();
  d.wires = [[0, 0, 12, 0], [10, -5, 10, 5]];
  d.labels = [{ name: 'A', at: [0, 0] }, { name: 'X', at: [10, -5] }];
  d.parts = [{ id: 'D1', type: 'diode', pins: [[12, 0], [16, 0]], p: {} }];
  assert.equal(C.openDoc(d, null), true);
  const fix = Dg.quickFixes({ code: 'W_DIODE_ACROSS_SOURCE', severity: 'warning', parts: ['D1', 'V1'], at: [], message: '' });
  assert.equal(fix.length, 1);
  fix[0].run();
  const r = C.doc.peek().parts.find(p => p.type === 'res');
  assert.ok(r, 'the resistor was added');
  assert.ok(label('A') !== label('X') && net(12, 0) !== label('X'), `the resistor joined net X: R ${JSON.stringify(r.pins)}, wires ${JSON.stringify(C.doc.peek().wires)}`);
  assert.deepEqual(new Set(r.pins.map(q => net(q[0], q[1]))), new Set([net(12, 0), label('A')]), 'the resistor is in series between D1 and A');
  assert.notEqual(net(12, 0), label('A'));
});

// the modules start the live view's timers, which would keep node running after the tests
after(() => { setTimeout(() => process.exit(process.exitCode ?? 0), 300); });
