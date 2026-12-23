// The JS fallback live engine's work of beta J5: the logic-analyzer channels of the pptc (thermal.rs ThermR "tripped") and
// of J4's ports (sw, pfd, divider, hbridge, gatedrv, ultrasonic, xo) against WASM, and the integer type of the JS Rhai
// subset (rhai.ts): Rhai's i64 and f64 with their own arithmetic, division, overflow, conversions and printing, checked
// against the ctrl block of the WASM engine (real Rhai 1.26) through the Console lines it logs (BSPICE_LIVE_PKG, else
// ui/src/engine/wasm/pkg; skipped without one).
// Run: node --test ui/tests/js-fallback-j5.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';
const root = path.join(here, '..', '..');
const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));

// ------------------------------------------------------------------ logic-analyzer channels
/** Both engines' channels and every edge to `stop` at the circuit's step (the JS engine in whole live steps). */
function edges(doc, stop) {
  const dt = doc.sim.dt, out = [];
  const w = new wasm.Engine(JSON.stringify(doc));
  w.setDt(dt);
  const j = new JsEngine();
  const ld = j.load(structuredClone(doc));
  assert.equal(ld.filter(d => d.severity === 'error' || d.code === 'E_MODEL').length, 0, JSON.stringify(ld));
  j.setDt(dt);
  const eng = [
    { t: () => w.frame().t, adv: s => w.advance(s, 1e9), ch: () => [...w.digitalChannels()].map(c => ({ name: c.name, width: c.width, part: c.part })), take: () => w.takeDigital() },
    { t: () => j.frame().t, adv: s => j.advance(Math.max(s, dt), 1e9), ch: () => j.digitalChannels(), take: () => j.takeDigital() },
  ];
  for (const e of eng) {
    const ch = e.ch(), ev = ch.map(() => []);
    const drain = () => { const r = e.take(); for (let k = 0; k < r.t.length; k++) ev[r.ch[k]].push([r.t[k], r.value[k]]); };
    drain();
    for (let n = 0; e.t() < stop - 1e-12 && n < 1e6; n++) { const r = e.adv(Math.min(stop / 40, stop - e.t())); drain(); assert.ok(!r.stopped, JSON.stringify(r.diags)); }
    out.push({ ch, ev });
  }
  w.free();
  return out;
}

test('pptc: the logic-analyzer channel F1.tripped (thermal.rs ThermR digital: R at t_last above 100 r_ref) and its edges as WASM, through the trip on the short and the reset after the supply is off', { skip: noWasm }, () => {
  const [W, J] = edges(example('electromechanical/pptc-short-circuit.bsc'), 7);
  assert.deepEqual(J.ch, W.ch);
  assert.deepEqual(W.ch.map(c => c.name), ['F1.tripped']);
  assert.deepEqual(J.ev[0].map(e => e[1]), [0, 1, 0]);
  assert.deepEqual(J.ev[0].map(e => e[1]), W.ev[0].map(e => e[1]));
  // the trip a few ms after the short at 2 s, the reset after the supply goes off at 5 s
  assert.ok(W.ev[0][1][0] > 2 && W.ev[0][1][0] < 2.02 && W.ev[0][2][0] > 5 && W.ev[0][2][0] < 6.5, JSON.stringify(W.ev[0]));
  W.ev[0].forEach((e, i) => assert.ok(Math.abs(J.ev[0][i][0] - e[0]) <= 1e-9, `edge ${i}: JS ${J.ev[0][i][0]}, WASM ${e[0]}`));
});

test("channels of J4's ports (switch.rs Sw, blocks.rs Pfd and Divider, ctrl.rs Hbridge and GateDrv, modules.rs Module, osc.rs Xo): the same lists as WASM and the same edge values", { skip: noWasm }, () => {
  const runs = [
    ['digital-control/mcu-button-led.bsc', 0.1, ['SW1.state']],
    ['electromechanical/dip-switch-decoder-138.bsc', 1e-3, ['SW1.state']],
    ['pll-and-clocking/phase-detector-xor-vs-pfd.bsc', 3e-3, ['U1.up', 'U1.dn']],
    ['pll-and-clocking/pll-frequency-multiplier-x4.bsc', 4e-3, ['U2.out']],
    ['motors/h-bridge-speed-direction-ramp.bsc', 0.02, ['U2.in1', 'U2.in2']],
    ['power-management/tps40200-buck-bootstrap-driver.bsc', 1e-3, ['U2.ho']],
    ['sensors/ultrasonic-distance-echo-timer.bsc', 6e-3, ['S1.out']],
    // the 74HC74's clock sits at VDD / 2 (its threshold) while X1 starts, so U1 is left out: its start is round-off in both
    ['timing/xo-clock-divider-74hc74.bsc', 1.4e-5, ['X1.out']],
  ];
  let n = 0;
  for (const [f, stop, want] of runs) {
    const [W, J] = edges(example(f), stop);
    assert.deepEqual(J.ch, W.ch, f);
    for (const name of want) assert.ok(W.ch.some(c => c.name === name), `${f}: ${name}`);
    W.ch.forEach((c, k) => {
      if (!want.includes(c.name)) return;
      // the edges inside the window: both engines end a call with a step that may go past its end (live.rs advance), and
      // where that last step lands depends on the whole step sequence. In the XO divider the 74HC74's clock starts at
      // exactly its threshold, 2.5 V in WASM and 2.5000000000000004 V (one ulp, the linear solve's round-off) in JS, so
      // U1 switches differently, the steps differ, and JS's last step lands on X1's edge at 14.00001 us, 10 ps past the
      // window (WASM's stops at 14 us). The 225 edges inside are the same to the bit (HX4, FV1).
      const inside = ev => ev.filter(e => e[0] <= stop * (1 + 1e-12));
      const je = inside(J.ev[k]), we = inside(W.ev[k]);
      assert.deepEqual(je.map(e => e[1]), we.map(e => e[1]), `${f}: ${c.name} values`);
      we.forEach((e, i) => { assert.ok(Math.abs(je[i][0] - e[0]) <= 1e-9, `${f}: ${c.name} edge ${i}: JS ${je[i][0]}, WASM ${e[0]}`); n++; });
    });
  }
  assert.ok(n > 1000, `edges compared: ${n}`);
});

// ------------------------------------------------------------------ the JS Rhai subset's i64 and f64 (rhai.ts)
const { Script } = await vite.ssrLoadModule('/src/engine/js/rhai.ts');

/** A ctrl block (2 inputs, 2 outputs) running `code` in both engines for 3 x 10 us at fs = 100 kHz: the Console lines and
 *  the error messages each engine gives. A `body` without "fn step" runs once, at the first sample. */
function rhaiBoth(body) {
  const code = body.includes('fn step') ? body : `fn step(s, t, ain) { if s.done == () { s.done = true; ${body} } }`;
  const doc = { bsc: 1, name: 'rhai', sim: { dt: 1e-6 }, wires: [[8, 0, 8, 4]], labels: [], probes: [],
    parts: [{ id: 'U1', type: 'ctrl', pins: [[0, 0], [2, 0], [4, 0], [6, 0], [8, 0]], p: { code, inputs: 2, outputs: 2, fs: 1e5 } }, { id: 'G0', type: 'gnd', pins: [[8, 4]] }] };
  const W = { logs: [], errs: [] }, J = { logs: [], errs: [] };
  let e = null;
  try { e = new wasm.Engine(JSON.stringify(doc)); } catch (x) { W.errs.push(`load: ${String(x?.message ?? x).split(' Fix the code')[0]}`); }
  if (e) {
    e.setDt(1e-6);
    for (let n = 0; n < 3; n++) { const r = e.advance(1e-5, 1e9); for (const d of r.diags ?? []) W.errs.push(d.message); for (const l of e.takeLogs()) W.logs.push(String(l.text)); if (r.stopped) break; }
    e.free();
  }
  const j = new JsEngine();
  for (const d of j.load(structuredClone(doc))) if (d.severity !== 'warning') J.errs.push(`load: ${d.message}`);
  j.setDt(1e-6);
  for (let n = 0; n < 3 && !J.errs.length; n++) { const a = j.advance(1e-5, 1e9); for (const d of a.diags) J.errs.push(d.message); for (const l of j.takeLogs()) J.logs.push(l.text); if (a.halted) break; }
  return { W, J };
}
function sameRhai(list, what) {
  let lines = 0;
  for (const body of list) {
    const { W, J } = rhaiBoth(body);
    assert.deepEqual(J, W, `${what}: ${body}`);
    lines += W.logs.length + W.errs.length;
  }
  return lines;
}

test('Rhai i64 and f64 in the JS subset (closed form): integer literals, division and modulo, shifts, float literals, mixed arithmetic, checked errors, to_string of each type', () => {
  const v = expr => new Script(`fn f() { ${expr} }`, { builtins: {}, budget: 1e5 }).call('f', []);
  const str = expr => v(`(${expr}).to_string()`);
  assert.equal(v('7 / 2'), 3n);
  assert.equal(v('-7 / 2'), -3n);
  assert.equal(v('-7 % 3'), -1n);
  assert.equal(v('7 / 2.0'), 3.5);
  assert.equal(v('7.0 / 2'), 3.5);
  assert.equal(v('0x10 + 0b11 + 0o7 + 1_000'), 1026n);
  assert.equal(v('0xFFFFFFFFFFFFFFFF'), -1n);
  assert.equal(v('9223372036854775808'), 9223372036854775808);
  assert.equal(v('-9223372036854775808'), -(2n ** 63n));
  assert.equal(v('5.'), 5);
  assert.equal(v('1e3'), 1000);
  assert.equal(v('2 ** 10'), 1024n);
  assert.equal(v('2 ** 0.5'), Math.SQRT2);
  assert.equal(v('2 ** 3 ** 2'), 512n);
  assert.equal(v('-2 ** 2'), 4n);
  assert.equal(v('1 << -1'), 0n);
  assert.equal(v('8 >> -2'), 32n);
  assert.equal(v('-8 >> 100'), -1n);
  assert.equal(v('1 << 63'), -(2n ** 63n));
  assert.equal(v('0.1 + 0.2 == 0.3'), true);
  assert.equal(v('1 == 1.0'), true);
  assert.equal(v('0.0 < 1e-20'), false);
  assert.equal(v('let x = 7; x /= 2; x'), 3n);
  assert.equal(v('let x = 7; x += 0.5; x'), 7.5);
  assert.equal(v('to_int(-2.7)'), -2n);
  assert.equal(v('round(-2.5)'), -3);
  assert.throws(() => v('9223372036854775807 + 1'), /Addition overflow: 9223372036854775807 \+ 1/);
  assert.throws(() => v('1 / 0'), /Division by zero: 1 \/ 0/);
  assert.throws(() => v('-9223372036854775808 / -1'), /Division overflow/);
  assert.throws(() => v('2 ** -1'), /Integer raised to a negative power: 2 \*\* -1/);
  assert.throws(() => v('1.5 & 1'), /Function not found: & \(f64, i64\)/);
  assert.throws(() => v('tan(1)'), /Function not found: tan \(i64\)/);
  const want = { '3': '3', '3.0': '3.0', '1e13': '1e13', '1e-14': '1e-14', '0.00001': '0.00001', '-0.0': '0.0', '1.0 / 0.0': 'inf', '0.1 + 0.2': '0.30000000000000004',
    '[1, 2.0, 1e-5, -0.0, "a", ()]': '[1, 2.0, 1e-5, -0.0, "a", ()]', '#{ b: 1, a: 2.5 }': '#{"a": 2.5, "b": 1}', '1..3': '1..3' };
  for (const [e, s] of Object.entries(want)) assert.equal(str(e), s, e);
});

test('Rhai i64 and f64 against the WASM ctrl block (real Rhai): integer division and modulo, overflow, mixed int / float maths, conversions and printing give the same Console lines and error texts', { skip: noWasm }, () => {
  let n = 0;
  n += sameRhai([
    // integer division and modulo (toward zero, the sign of the dividend), float division, op-assignment
    'print(7 / 2); print(-7 / 2); print(7 % -3); print(-7 % 3); print(7.0 / 2); print(7 / 2.0); print(5 / 2 * 2); print(5.0 / 2 * 2); print(-5 % 2);',
    'let b = 7; b /= 2; print(b); let c = 7.0; c /= 2; print(c); let a = 5; a += 1.5; print(a); let m = 17; m %= 5; print(m); let k = 10; k -= 2.5; print(k);',
    // overflow and division errors, with and without a position (fast operators off when the code has **)
    'print(9223372036854775807 + 1);', 'print(-9223372036854775807 - 2);', 'print(3037000500 * 3037000500);', 'print(1 / 0);', 'print(1 % 0);',
    'print(-9223372036854775808 / -1);', 'print(-(-9223372036854775807 - 1));', 'print(abs(-9223372036854775807 - 1));', 'let x = 5; x /= 0;',
    'let x = 9223372036854775807; x += 1;', 'print(2 ** 63);', 'print(2 ** -1);', 'let p = 2 ** 0.5; let z = 1 % 0;',
    'print(7 ** 0); print(0 ** 0); print((-2) ** 3); print(-2 ** 2); print(2 ** 3 ** 2); print(10 ** 18); print(3 ** 40);',
    // shifts and bit operators (i64 only)
    'print(1 << 64); print(1 << 63); print(-8 >> 1); print(-8 >> 100); print(1 << -1); print(8 >> -2); print(5 & 3); print(5 | 3); print(5 ^ 3); print(7 & 3 | 8); print(1 << 2 + 1);',
    'print(1.5 & 1);',
    // literals
    'print(-9223372036854775808); print(9223372036854775808); print(0xFFFFFFFFFFFFFFFF); print(0o17); print(0b101); print(1_000_000); print(1e3); print(5.);',
    // mixed int / float maths and comparisons (Rhai compares floats within a relative f64::EPSILON)
    'print(1 + 0.5); print(2 * 0.25); print(1 - 1.5); print(7 % 2.5); print(-7.5 % 2); print(1.5 % 1);',
    'print(1 == 1.0); print(0.1 + 0.2 == 0.3); print(1.0 < 1.0000000000000002); print(0.0 < 1e-20); print(1.0/0.0 > 1.0); print(1 < 2.5); print(2 >= 2.0); print(0.0/0.0 != 0.0/0.0); print(1 != 1.0);',
    'print("a" == 1); print(true == 1); print([1,2] == [1,2]); print([1] == [1.0]); print(#{a:1} == #{a:1.0}); print(() == ()); print(1 == ());',
    // conversions
    'print(to_int(2.7)); print(to_int(-2.7)); print(to_float(3)); print(floor(2.5)); print(round(2.5)); print(round(-0.5)); print(abs(-3)); print(abs(-3.0)); print(sign(-2.5)); print(sign(0));',
    'print(to_int(0.0/0.0)); print(to_int(9.2e18)); print(to_int(-9.3e18));', 'print(to_int(1e19));', 'print(sign(0.0/0.0));',
    'print(min(2, 3)); print(max(2, 3.5)); print(min(2.0, 3.0)); print(max(0.0/0.0, 1.0)); print(7.is_odd); print(2.5.int); print(2.5.fraction); print((-2.5).ceiling); print(2.5.floor);',
    'print(sqrt(4)); print(sqrt(2.0)); print(sin(0)); print(exp(1)); print(pi()); print(PI()); print(E()); print(log(100.0)); print(log(8.0, 2.0)); print(atan(1.0, 1.0)); print(hypot(3.0, 4.0));',
    'print(tan(1));', 'print(hypot(3, 4));', 'pwm(0.0, 1000.0, 0.5);', 'pwm(0, 1000, 1); timer_pwm(1, 1000, 1, #{complementary: 0}); dac(0, 1); dout(1, 1); print("ok");',
    'print(q15(0.5)); print(q15(2.0)); print(q15(-2.0)); print(q15(0.0/0.0)); print(q15_to_f(16384)); print(q15_mul(16384, 16384)); print(q15_mul(-32768, -32768)); print(q15_add(32767, 5)); print(q15_sub(-32768, 1)); print(clamp(5, 0, 3)); print(sat(1, 0, 3));',
    // printing: whole floats, exponent forms, -0.0, inf, NaN, arrays and maps (items in Debug form), strings joined
    'print(2.0); print(1e15); print(1e13); print(9999999827968.0); print(9999999827969.0); print(1.5e-13); print(1e-13); print(0.1 + 0.2); print(-0.0); print(1.0 / 0.0); print(-1.0/0.0); print(0.0/0.0); print(100000.0); print(1e21);',
    'print(123456789012.5); print(0.00001); print(5e-324); print(1.7976931348623157e308); print(0.000123); print(9223372036854775807); print(to_hex(-1)); print(to_binary(5)); print(to_octal(8)); print(1e19.to_string());',
    'print([1, 2.0, 1e20, 1e-5, 0.0001, 1e16, 1e15, -0.0, "a\\"b", true, ()]); print(#{b: 1, a: 2.5}); print(#{"z": [1, #{y: 2.0}], a: ()}); print([0.0001, 0.00009999, 9999999999999998.0, -1e-5, 1.0/0.0, 0.0/0.0]);',
    'print("v=" + 3 + " f=" + 3.0 + " " + 1e20); print(3 + "x"); print("" + [1, 2.5]); print("" + ()); print("x" + true); log(2); log(2.0); log("s"); log([1, 2.0]);',
    // indexing, ranges, loops, arrays and maps of integers
    'for i in 0..3 { print(i); } for i in 0..=2 { print(i / 2); } print(range(0, 3)); print(1..=3); for i in range(1, 3) { print(i * 1.5); }',
    'let lst = []; for i in 0..5 { lst.push(i * i); } print(lst); print(lst.len() / 2); print(lst[lst.len() - 1]); print(lst[-1]); let m = #{ k: 1 }; m.k *= 3; m.f = m.k / 2.0; print(m); print(s.nokey);',
    'let a = [1, 2]; print(a[5]);', 'let a = [1, 2]; print(a[1.0]);', 'let a = 5; let b = "x"; print(a - b);', 'print(() + 1);',
    // state kept between samples, an i64 average and remainder, outputs from i64 values, errors inside called functions
    'fn init(s) { s.n = 0; s.code = 1000; }\nfn step(s, t, ain) { s.n += 1; let avg = s.code / s.n; if s.n <= 6 { print("n=" + s.n + " avg=" + avg + " r=" + (s.code % s.n) + " f=" + (s.code / s.n.to_float()) + " t=" + t); } dac(0, avg / 1000.0); dout(1, s.n % 2 == 0); }',
    'fn f(x) { x / 0 }\nfn step(s, t, ain) { f(3); }', 'fn f(x) { x ** -1 }\nfn step(s, t, ain) { f(3); }', 'fn h(x) { x[9] }\nfn g(x) { h(x) }\nfn step(s, t, ain) { g([1]); }',
    'fn g(x) { x * 2 }\nfn step(s, t, ain) { print(g(2, 3)); }', 'print(1); print(2); let z = 1 / 0;',
    // a function's and a block's value is their last statement's
    'fn g(x) { x * 2 }\nfn h() { 5; }\nfn h2() { let a = 1; }\nfn h4() { for i in 0..2 { } }\nfn k(x) { if x > 1 { x / 2 } else { 0.5 } }\nfn step(s, t, ain) { if s.done == () { s.done = true; print(g(3)); print(h()); print(h2()); print(h4()); print(k(7)); print(k(1)); let v = { let a = 3; a * 2 }; print(v); } }',
  ], 'Rhai');
  assert.ok(n > 180, `lines compared: ${n}`);
});
