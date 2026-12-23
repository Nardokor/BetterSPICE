// The JS fallback engine's step control (ui/src/engine/js/JsEngine.ts advance): a request shorter than the live step,
// the remainder of the last interval of a run, is stepped to the requested time, as live.rs advance steps while its time
// is short of the target. Flooring every request to whole live steps answered a remainder below one step with no step for
// ever: a run stopped 3.4e-9 s short of its 4 ms end and every later advance returned nothing.
// Run: node --test ui/tests/js-step-control.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

/** parts: [id, type, params, [net names], variant?]; every pin has its own grid point and a label, net "0" gets a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets, variant], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p, ...(variant ? { variant } : {}) });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-6, ...sim } };
}

test('a remaining interval shorter than the live step reaches the requested time in a few calls', () => {
  const live = 5e-8;
  // the pulse edge is off the live step grid: the integration restarts there, so the accepted steps do not land on it
  const d = doc([['V1', 'vpulse', { v1: 0, v2: 5, delay: 1.234e-5, rise: 1e-9, fall: 1e-9, width: 1, period: 2 }, ['A', '0']],
    ['R1', 'res', { r: 1000 }, ['A', 'B']], ['C1', 'cap', { c: 1e-9 }, ['B', '0']]], { dt: live });
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.setDt(live);
  e.advance(1e-5, 60000);
  e.advance(1e-5, 60000);
  let t = e.frame().t;
  // the last interval of a run is the remainder below one live step (3.4e-9 s of 5e-8 s in the case this guards)
  const rem = 3.4e-9, target = t + rem;
  assert.ok(rem < live, `the last interval ${rem} s is below the live step ${live} s`);
  let calls = 0;
  for (; t < target - 1e-15 && calls < 64; calls++) {
    const r = e.advance(target - t, 60000);
    const nt = e.frame().t;
    assert.ok(nt > t, `advance of the last ${target - t} s at t = ${t} returned no step (asked to reach ${target})`);
    assert.ok(r.steps > 0 && r.simTime > 0, `advance of the last ${target - t} s at t = ${t} reports no step`);
    t = nt;
  }
  assert.ok(t >= target - 1e-15, `reached ${t}, asked for ${target}`);
  assert.ok(calls <= 8, `the last ${rem} s took ${calls} calls`);
  // and it keeps stepping after the requested time: it is not left answering no step in a stopped state
  const t2 = e.frame().t;
  e.advance(rem, 60000);
  assert.ok(e.frame().t > t2, `time moves past the requested time ${t2}`);
});
