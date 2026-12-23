// The JS fallback engine takes the integration method from the circuit's Setup (`sim.simulate.method`), as the Rust
// engine and Simulate read it (live.rs Live::new / SimOptions::for_circuit). It used to read `sim.method` (a field the
// .bsc format does not have) and to tell only backward Euler from everything else, so a Gear-2 or backward-Euler Setup
// ran the trapezoidal rule. On the joule-thief example the trapezoidal rule rings: its guard switches to Gear four steps
// at a time and reports W_TRAP_GEAR, where Simulate runs Gear-2 throughout (crates/bs-engine/tests/it/df_ring.rs).
// Run: node --test ui/tests/js-gear.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const example = name => JSON.parse(fs.readFileSync(path.join(here, '..', '..', 'examples', name), 'utf8'));
const joule = example('oscillators/joule-thief.bsc');

/** Run `doc` to its Setup's stop with `method` in the Setup (the method the UI's F6 dialog saves into sim.simulate). */
function run(doc, method) {
  const d = structuredClone(doc);
  if (method === undefined) delete d.sim.simulate.method;
  else d.sim.simulate = { ...d.sim.simulate, method };
  const e = new JsEngine();
  const ld = e.load(d);
  assert.deepEqual(ld.filter(x => x.severity === 'error'), [], `${method ?? 'default'}: loads`);
  const stop = d.sim.simulate.stop, ms = d.sim.simulate.maxStep ?? stop / 1000;
  e.setDt(ms);
  const diags = [];
  for (let k = 0; k < 40 && e.frame().t < stop; k++) {
    const r = e.advance(stop / 40, 5000);
    diags.push(...(r.diags || []));
    assert.ok(!r.halted && !r.stopped, `${method ?? 'default'} stopped: ${(r.diags || []).map(x => x.code).join(',')}`);
  }
  const f = e.frame();
  assert.ok(f.t >= stop, `${method ?? 'default'} ran to ${f.t}, Setup stop ${stop}`);
  return { diags, t: f.t, v: Array.from(f.nodeV) };
}
const codes = r => [...new Set(r.diags.map(x => x.code))];

test("a Setup Gear-2 method runs Gear-2: no trapezoidal ringing guard, and the run differs from trap", () => {
  const trap = run(joule, 'trap');
  const gear = run(joule, 'gear');
  assert.ok(codes(trap).includes('W_TRAP_GEAR'), `the trap run rings and its guard reports it: ${codes(trap)}`);
  assert.ok(!codes(gear).includes('W_TRAP_GEAR'), `Gear-2 must not ring-switch: ${codes(gear)}`);
  assert.notDeepEqual(gear.v, trap.v, 'Gear-2 and the trapezoidal rule give the same run: the Setup method was not read');
});

test("a Setup backward-Euler method runs backward Euler: no ringing guard, and the tank is damped", () => {
  const trap = run(joule, 'trap');
  const be = run(joule, 'be');
  assert.ok(codes(trap).includes('W_TRAP_GEAR'), `the trap run rings and its guard reports it: ${codes(trap)}`);
  assert.ok(!codes(be).includes('W_TRAP_GEAR'), `backward Euler must not ring-switch: ${codes(be)}`);
  assert.notDeepEqual(be.v, trap.v, 'backward Euler and the trapezoidal rule give the same run: the Setup method was not read');
});

test('no Setup method, or trap, still runs the trapezoidal rule and its ringing guard', () => {
  for (const m of [undefined, 'trap']) {
    const r = run(joule, m);
    assert.ok(codes(r).includes('W_TRAP_GEAR'), `${m ?? 'no method'}: ${codes(r)}`);
  }
});
