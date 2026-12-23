// The BSIM3v3 MOSFET of the JS fallback engine (ui/src/engine/js/bsim3.ts, j1/bsimfet.ts) against ngspice 47: the same table the Rust engine's test reads
// (crates/bs-engine/tests/data/bsim3_ngspice.json: eight vendor cards, 50 bias points each). Drain and bulk current of the DC point; the capacitances from the
// slopes of the charges. The charges in time: the current into the gate on a slow ramp is Cgg dV/dt.
// Run: node --test ui/tests/js-bsim3.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const { bsim3Size, bsim3Eval } = await vite.ssrLoadModule('/src/engine/js/bsim3.ts');
const cards = JSON.parse(fs.readFileSync(path.join(here, '../../crates/bs-engine/tests/data/bsim3_ngspice.json'), 'utf8'));

const near = (got, want, abs, what) => assert.ok(Math.abs(got - want) <= 2e-3 * Math.abs(want) + abs, `${what}: ${got}, ngspice ${want}`);
function bench(card, [vg, vd, vb]) {
  const parts = [{ id: 'M1', type: card.type, variant: '4pin', pins: [[20, 0], [20, 4], [20, 8], [20, 12]], p: card.p }, { id: 'GS', type: 'gnd', pins: [[20, 8]] }], labels = [];
  [['VG', vg, 4, 'G'], ['VD', vd, 0, 'D'], ['VB', vb, 12, 'B']].forEach(([id, v, y, l], k) => {
    parts.push({ id, type: 'vdc', pins: [[4 * k, 40], [4 * k, 44]], p: { v } }, { id: 'G' + id, type: 'gnd', pins: [[4 * k, 44]] });
    labels.push({ name: l, at: [4 * k, 40] }, { name: l, at: [20, y] });
  });
  return { bsc: 1, name: 'bsim3 bench', parts, wires: [], labels, probes: [] };
}

test('drain and bulk current are ngspice\'s on eight vendor cards', () => {
  for (const c of cards) for (const r of c.rows) {
    const e = new JsEngine(), bad = e.load(bench(c, r)).filter((d) => d.severity === 'error');
    assert.deepEqual(bad, [], `${c.name} at ${r.slice(0, 3)}`);
    const i = e.frame().pinI[0];
    near(i[0], r[3], 1e-11, `${c.name} Id at ${r.slice(0, 3)}`);
    near(i[3], r[4], 1e-11, `${c.name} Ib at ${r.slice(0, 3)}`);
  }
});

test('slopes are the derivatives of current and charge', () => {
  const c = cards[0], s = bsim3Size((k) => c.p[k], false, 300.15), h = 1e-6;
  for (const v of [[0.3, 0.5, -0.2], [0.9, 0.05, 0], [1.8, 1.8, -0.7]]) for (let k = 0; k < 3; k++) {
    const at = (d) => bsim3Eval(s, ...v.map((x, j) => x + (j === k ? d : 0))), o = at(0), p = at(h), m = at(-h);
    for (const [q, floor] of [['ids', 1e-7], ['qg', 1e-18], ['qb', 1e-18], ['qd', 1e-18]]) {
      const fd = (p[q][0] - m[q][0]) / (2 * h);
      assert.ok(Math.abs(o[q][k + 1] - fd) <= 1e-3 * Math.abs(fd) + floor, `${q} over ${k} at ${v}: ${o[q][k + 1]} for ${fd}`);
    }
  }
});

test('the gate current on a ramp is the charge slope of the table', () => {
  const c = cards[0], d = bench(c, [0, 0, 0]), rate = 1e4;
  d.sim = { dt: 1e-6 };
  d.parts.find((p) => p.id === 'VG').type = 'vpwl';
  d.parts.find((p) => p.id === 'VG').p = { points: [[0, 0], [1.8 / rate, 1.8]] };
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter((x) => x.severity === 'error'), []);
  const s = bsim3Size((k) => c.p[k], false, 300.15);
  for (const vg of [0.45, 0.9, 1.5]) {
    e.advance(vg / rate - e.frame().t, 5000);
    const f = e.frame(), at = f.t * rate, cgg = bsim3Eval(s, at, 0, 0).qg[1] + s.cgso + s.cgdo + s.cgbo;
    assert.ok(Math.abs(f.pinI[0][1] / rate - cgg) < 0.02 * cgg, `Cgg at ${at} V: ${f.pinI[0][1] / rate}, ${cgg} from the charges`);
  }
});
