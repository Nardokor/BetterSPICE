// What an output sources comes out of the supply pin in the JS fallback engine, all of it: it was 0.5 uA too little.
// The blocks and loads of crates/bs-models/tests/supply_current_ngspice.rs.
// Run: node --test ui/tests/js-supply-current.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false, watch: null }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { sourced } = await vite.ssrLoadModule('/src/engine/js/devices.ts');

const sw = (kind, vset) => ['reg', { kind, vset, iq: 1e-6, eff: 0.8, ripple: 0 }, ['SUP', 'OUT', '0'], 0.8];
const BLOCKS = {
  ldo: ['reg', { kind: 'ldo', vset: 3, iq: 4e-7 }, ['SUP', 'OUT', '0']], ref: ['reg', { kind: 'ref', vset: 2.5, iq: 1e-6 }, ['SUP', 'OUT', '0']],
  buck: sw('buck', 3), boost: sw('boost', 9), buckboost: sw('buckboost', 5), iso: sw('iso', 5), chargepump: ['reg', { kind: 'chargepump', mult: 2, iq: 1e-6, eff: 0.8, ripple: 0 }, ['SUP', 'OUT', '0'], 0.8],
  opamp: ['opamp', { iq: 1e-6 }, ['A', 'OUT', 'OUT', 'SUP', '0']], comparator: ['comparator', { iq: 1e-6 }, ['A', 'B', 'OUT', 'SUP', '0']],
  timer555: ['timer555', { iq: 1e-6 }, ['0', '0', 'OUT', 'SUP', 'CTRL', '0', 'DIS', 'SUP']],
};
/** The supply current through 1 ohm, the supply and the output voltage with `load` A drawn from the output (driven into it below 0). */
function run([type, p, nets], load) {
  const parts = [], labels = []; let x = 0;
  const place = (id, ty, par, ns) => parts.push({ id, type: ty, p: par, pins: ns.map(n => { x += 2; if (n === '0') parts.push({ id: `G${x}`, type: 'gnd', pins: [[x, 0]], p: {} }); else labels.push({ name: n, at: [x, 0] }); return [x, 0]; }) });
  place('VIN', 'vdc', { v: 6 }, ['VIN', '0']); place('RS', 'res', { r: 1 }, ['VIN', 'SUP']);
  place('VA', 'vdc', { v: 2 }, ['A', '0']); place('VB', 'vdc', { v: 1 }, ['B', '0']);
  place('IL', 'idc', { i: Math.abs(load) }, load < 0 ? ['OUT', '0'] : ['0', 'OUT']); place('U1', type, p, nets);
  const e = new JsEngine();
  assert.deepEqual(e.load({ bsc: 1, name: 'iq', sim: {}, probes: [], wires: [], labels, parts }).filter(d => d.severity === 'error'), [], 'JS load');
  e.setDt(1e-6); e.advance(2e-3, 60000);
  const f = e.frame(), v = n => { const at = labels.find(l => l.name === n).at; return f.nodeV[f.netOfPoint.get(at.join(','))]; };
  return { i: v('VIN') - v('SUP'), sup: v('SUP'), out: v('OUT') };
}

for (const [name, b] of Object.entries(BLOCKS)) test(`${name}: the supply has the whole output current`, () => {
  const i0 = run(b, 0).i;
  for (const load of [1e-6, 1e-3, -1e-6, -1e-3]) {
    const r = run(b, load), more = r.i - i0;
    if (load < 0) assert.ok(Math.abs(more) < 5e-9 + 1e-3 * -load, `${load} A: ${more} A more from the supply`);
    else if (b[3]) assert.ok(Math.abs(more * r.sup * b[3] / (r.out * load) - 1) < 1e-2, `${load} A: ${more} A more from ${r.sup} V`);
    else assert.ok(Math.abs(more - load) < 5e-9 + 2e-3 * load, `${load} A: ${more} A more from the supply`);
  }
});

test('the corner joins with value and slope, as in num.rs', () => {
  const w = 1e-6, h = 1e-12;
  for (const [x, want] of [[0, 0], [w, 1]]) for (const s of [h, -h]) assert.ok(Math.abs((sourced(x + s, w) - sourced(x, w)) / s - want) < 1e-5);
  assert.deepEqual([sourced(-w, w), sourced(w, w), sourced(1, w)], [0, w, 1]);
});
