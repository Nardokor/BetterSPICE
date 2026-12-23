// Beta hunt HM2: the JS fallback engine's Rhai subset (rhai.ts) against Rhai 1.26.1 as ctrl.rs runs it (strict variables).
// Backtick strings fill in ${...} (tokenizer.rs parse_string_literal, parser.rs InterpolatedString, eval/expr.rs), "..."
// strings have Rhai's escapes, line continuation and doubled quotes, raw #"..."# strings, nested block comments, the ";"
// rule between statements, and an undefined variable or an assignment to a constant is an error when the code loads.
// Checked in closed form and against the ctrl block of the WASM engine (real Rhai) through its Console lines and errors
// (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg; those tests skip without one).
// Run: node --test ui/tests/js-fallback-hm2.test.mjs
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
const { Script } = await vite.ssrLoadModule('/src/engine/js/rhai.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';

/** a ctrl block running `body` (once, at the first sample, unless it has its own fn step) for 3 x 10 us in both engines */
function rhaiBoth(body) {
  const code = body.includes('fn step') ? body : `fn step(s, t, ain) { if s.done == () { s.done = true; ${body} } }`;
  const doc = { bsc: 1, name: 'rhai', sim: { dt: 1e-6 }, wires: [[8, 0, 8, 4]], labels: [], probes: [],
    parts: [{ id: 'U1', type: 'ctrl', pins: [[0, 0], [2, 0], [4, 0], [6, 0], [8, 0]], p: { code, inputs: 2, outputs: 2, fs: 1e5 } }, { id: 'G0', type: 'gnd', pins: [[8, 4]] }] };
  const W = { logs: [], errs: [] }, J = { logs: [], errs: [] };
  if (wasm) {
    let e = null;
    try { e = new wasm.Engine(JSON.stringify(doc)); } catch (x) { W.errs.push(`load: ${String(x?.message ?? x).split(' Fix the code')[0]}`); }
    if (e) {
      e.setDt(1e-6);
      for (let n = 0; n < 3; n++) { const r = e.advance(1e-5, 1e9); for (const d of r.diags ?? []) W.errs.push(d.message); for (const l of e.takeLogs()) W.logs.push(String(l.text)); if (r.stopped) break; }
      e.free();
    }
  }
  const j = new JsEngine();
  for (const d of j.load(structuredClone(doc))) if (d.severity !== 'warning') J.errs.push(`load: ${d.message}`);
  j.setDt(1e-6);
  for (let n = 0; n < 3 && !J.errs.length; n++) { const a = j.advance(1e-5, 1e9); for (const d of a.diags) J.errs.push(d.message); for (const l of j.takeLogs()) J.logs.push(l.text); if (a.halted) break; }
  return { W, J };
}

test('Rhai strings in closed form: ${...} in backtick strings, verbatim backtick text, escapes of "..." strings, raw strings', () => {
  const v = (src) => new Script(`fn f() { ${src} }`, { builtins: {}, budget: 1e5 }).call('f', []);
  assert.equal(v('let x = 5; `x=${x}`'), 'x=5');
  assert.equal(v('let x = 5; `a ${x + 1} b ${"s"} c ${[1, 2.0]} d ${()} e`'), 'a 6 b s c [1, 2.0] d  e');
  assert.equal(v('`nested ${`in ${1 + 1}`} out`'), 'nested in 2 out');
  assert.equal(v('`${let y = 3; y * 2}`'), '6');
  assert.equal(v('`${2.0}|${#{a: 1}.a}`'), '2.0|1');
  assert.equal(v('`\n  next line`'), '  next line');
  assert.equal(v('`back\\slash \\n`'), 'back\\slash \\n');
  assert.equal(v('`a``b`'), 'a`b');
  assert.equal(v('`\\${x}`'), '${x}');
  assert.equal(v('"a\\x41\\u0042\\U00000043\\t\\"\\\\"'), 'aABC\t"\\');
  assert.equal(v('"dq "" doubled"'), 'dq " doubled');
  assert.equal(v('"cont \\\n   inued"'), 'cont inued');
  assert.equal(v('#"raw \\n "#'), 'raw \\n ');
  assert.throws(() => v('"bad \\q"'), /Invalid escape sequence: '\\q'/);
  assert.throws(() => v('"bad \\0"'), /Invalid escape sequence: '\\0'/);
  assert.throws(() => v('`open ${1}'), /Open string is not terminated/);
});

test('Rhai strict variables and statements in closed form: undefined variables and constant assignments refused at load, ";" between statements, nested comments', () => {
  const load = (src) => new Script(src, { builtins: {}, budget: 1e5 });
  const err = (src, re) => assert.throws(() => load(src), re, src);
  err('fn step(s, t, ain) { if t > 1.0 { print(qq); } }', /Undefined variable: qq/);
  err('let g = 1; fn step(s, t, ain) { g }', /Undefined variable: g/);
  err('fn step(s, t, ain) { let a = a + 1; }', /Undefined variable: a/);
  err('fn step(s, t, ain) { { let inner = 1; } inner }', /Undefined variable: inner/);
  err('fn step(s, t, ain) { for i in 0..2 { } i }', /Undefined variable: i/);
  err('fn step(s, t, ain) { y = 3; }', /Undefined variable: y/);
  err('fn step(s, t, ain) { `${zz}` }', /Undefined variable: zz/);
  err('fn step(s, t, ain) { const K = 5; K = 6; }', /Cannot assign to constant K/);
  err('fn step(s, t, ain) { let a = 1 let b = 2; }', /Expecting ';' to terminate this statement/);
  err('fn step(s, t, ain) { print(1', /Expecting|Script is incomplete|expected/);
  err('fn step(s, t, ain) { print(.5); }', /Unexpected '\.'/);
  err('fn step(s, t, ain) { print(-0x10); }', /Invalid number: 'x10'/);
  const e = (() => { try { load('fn step(s, t, ain) { if t > 1.0 { print(qq); } }'); } catch (x) { return x; } })();
  assert.deepEqual([e.line, e.col], [1, 41]);
  // these load
  load('fn step(s, t, ain) { const K = 5; { let K = 1; K = 2; } if true { 1 } else { 2 } for i in 0..1 { i } while false { } { 3 } }');
  load('/* outer /* nested */ still comment */ fn step(s, t, ain) { }');
  load('fn helper() { 1 } fn step(s, t, ain) { let x = 1; x += 1 }');
});

test('Rhai strings, strict variables and statements against the WASM ctrl block (real Rhai 1.26.1): the same Console lines and error texts with their positions', { skip: noWasm }, () => {
  const cases = [
    'let x = 5; print(`x=${x}`);', 'let x = 5; print(`a ${x + 1} b ${"s"} c ${[1, 2.0]} d ${()} e`);', 'print(`multi\nline`);',
    'print(`\nstarts on next line`);', 'print(`back\\slash \\n no escape`);', 'print(`dbl `` tick`);', 'print(`esc \\${x} lit`);',
    'print(`nested ${`in ${1 + 1}`} out`);', 'print(`${}`);', 'print(`${let y = 3; y * 2}`);', 'print(`${2.0}`);',
    'print("a\\x41\\u0042\\U00000043");', 'print("bad \\q escape");', 'print("bad \\0 escape");', 'print("dq "" doubled");',
    'print("cont \\\n   inued");', 'print(`${zz}`);', 'print(`unterminated ${1}', 'print(`$ {1} $x \\$ ok`);',
    'let v = 1.5; print(`v=${v} ` + `${v * 2}`);', 'print(`${1/0}`);', 'print("ab\\x4g");', 'print("\\uD800");',
    'fn step(s, t, ain) { let q = 1; print(`\\${q}`); let r = zz; }', 'fn step(s, t, ain) { print(#"raw \\n "# + "x"); }',
    'fn step(s, t, ain) { if s.n == () { s.n = 0; } s.n += 1; if s.n < 3 { print(`${s.n}: ${[1, "a"]} ${#{a: 1.5}} t=${t}`); } }',
    // strict variables
    'let a = 1; if false { print(undefinedthing); }', 'fn step(s, t, ain) { if t > 1.0 { print(qq); } }', 'fn helper(x) { x + glob } fn step(s, t, ain) { }',
    'let g = 1;\nfn step(s, t, ain) { print(g); }', 'fn step(s, t, ain) { let a = a + 1; }', 'fn step(s, t, ain) { { let inner = 1; } print(inner); }',
    'fn step(s, t, ain) { for i in 0..2 { } print(i); }', 'fn step(s, t, ain) { y = 3; }', 'fn step(s, t, ain) { let f = helper; } fn helper() { 1 }',
    'const K = 5; K = 6; fn step(s, t, ain) { }', 'fn step(s, t, ain) { const K = 5; K = 6; print(K); }', 'fn step(s, t, ain) { const K = 5; { let K = 1; K = 2; } }',
    'fn step(s, t, ain) { const K = 5; K += 1; }',
    // statements, comments, numbers, properties
    'let a = 1 let b = 2; print(a + b);', 'let a = 1; print(a) print(2);', 'fn step(s, t, ain) { if true { print(1) } else { print(2) } print(3) }',
    'fn step(s, t, ain) { let x = 1; x += 1 }', 'fn step(s, t, ain) { for i in 0..1 { print(i) }; while false { }; loop { break } }',
    'fn step(s, t, ain) { { print(1) } print(2) }', 'fn step(s, t, ain) { return }', 'fn step(s, t, ain) { let a = 1;; ; print(a) }',
    'let k = 1;\nfn step(s, t, ain) { }\nlet z = 2', 'fn init(s) { s.a = 1 } fn step(s, t, ain) { }', '/* outer /* nested */ still comment */ print("nc");',
    'print(1_000.5); print(1e+3); print(.5);', 'print(-0x10);', 'print(-0b101);', 'print(); debug("d"); debug(1);',
    'fn step(s, t, ain) { let x = 1; x.y = 2; }', 'fn step(s, t, ain) { print(s.nope.x); }', 'fn step(s, t, ain) { let a = 1; a.nofn(); }',
    'fn step(s, t, ain) { let a = 5; print(a.foo); }', 'fn step(s, t, ain) { let a = [1]; print(a.is_empty); print("".is_empty); print(a.foo); }',
    'fn step(s, t, ain) { print(1 +); }', 'fn step(s, t, ain) { if s.k == () { s.k = 0 } s.k += 1; print(s.k) }',
  ];
  let lines = 0;
  for (const c of cases) {
    const { W, J } = rhaiBoth(c);
    assert.deepEqual(J, W, c);
    lines += W.logs.length + W.errs.length;
  }
  assert.ok(lines > 80, `lines compared: ${lines}`);
});

// ------------------------------------------------------------------ logic-analyzer channels of J6's ports (HM2-4)
const root = path.join(here, '..', '..');
const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));
/** both engines' channels and every edge to `stop` (edges past it, where the JS engine's last whole step ends, dropped) */
function edges(doc, stop) {
  const dt = doc.sim.dt, out = [];
  const w = new wasm.Engine(JSON.stringify(doc)); w.setDt(dt);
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
    const drain = () => { const r = e.take(); for (let k = 0; k < r.t.length; k++) if (r.t[k] <= stop) ev[r.ch[k]].push([r.t[k], r.value[k]]); };
    drain();
    for (let n = 0; e.t() < stop - 1e-15 && n < 1e6; n++) { const r = e.adv(Math.min(stop / 40, stop - e.t())); drain(); assert.ok(!r.stopped, JSON.stringify(r.diags)); }
    out.push({ ch, ev });
  }
  w.free();
  return out;
}
const J6_CHANNELS = [
  ['batteries-and-charging/tp4056-liion-charger.bsc', ['U1.charging']], ['electromechanical/rotary-encoder-direction.bsc', ['SW1.A', 'SW1.B']],
  ['electromechanical/ssr-zero-cross-lamp.bsc', ['K1.state']], ['hobby-circuits/burglar-alarm-scr-latch.bsc', ['Q1.on']],
  ['interface/digital-isolator-ground-shift.bsc', ['U1.in']], ['interface/i2c-level-shifter-txs0102.bsc', ['U1.io']],
  ['interface/level-shifter-74lvc1t45.bsc', ['U1.io']], ['interface/optocoupler-6n137-high-speed.bsc', ['U1.out_low']],
  ['interface/rs232-level-shifter-max3232.bsc', ['U1.in']], ['interface/rs485-link.bsc', ['U1.RO', 'U2.RO']],
  ['oscillators/diac-relaxation-oscillator.bsc', ['D1.on']], ['oscillators/neon-lamp-relaxation-oscillator.bsc', ['G1.on']],
  ['power-and-drives/scr-half-wave-phase-control.bsc', ['Q1.on']], ['power-and-drives/triac-lamp-dimmer.bsc', ['Q1.on', 'D1.on']],
  ['protection/scr-crowbar.bsc', ['SCR1.on']], ['protection/three-stage-surge-protection.bsc', ['G1.on']], ['sensors/hall-switch-and-linear.bsc', ['U1.out_low']],
  ['vendor-chip-regulators/boost-uc3843-12v-24v-current-limit.bsc', ['U1.out', 'U1.run']], ['vendor-chip-regulators/sepic-uc3843-12v-slope-compensation.bsc', ['U1.out', 'U1.run']],
];

test("channels of J6's ports (uc384x in a subckt, the thyristors, ssr, opto, charger, encoder, level shifters, rs485, rs232, isolator, hall): the same lists as WASM", { skip: noWasm }, () => {
  for (const [f, want] of J6_CHANNELS) {
    const doc = example(f);
    const w = new wasm.Engine(JSON.stringify(doc)), W = [...w.digitalChannels()].map(c => ({ name: c.name, width: c.width, part: c.part })); w.free();
    const j = new JsEngine(); j.load(structuredClone(doc));
    assert.deepEqual(j.digitalChannels(), W, f);
    for (const n of want) assert.ok(W.some(c => c.name === n), `${f}: ${n}`);
  }
});

test("edges of J6's ports' channels against WASM: every value equal, every time within 1e-9 s", { skip: noWasm }, () => {
  let n = 0;
  for (const [f, stop] of [['interface/rs485-link.bsc', 2e-5], ['interface/level-shifter-74lvc1t45.bsc', 3e-5], ['interface/digital-isolator-ground-shift.bsc', 4e-5],
    ['interface/optocoupler-6n137-high-speed.bsc', 6e-5], ['oscillators/diac-relaxation-oscillator.bsc', 0.02], ['electromechanical/rotary-encoder-direction.bsc', 0.1],
    ['interface/i2c-level-shifter-txs0102.bsc', 5e-5]]) {
    const [W, J] = edges(example(f), stop);
    assert.deepEqual(J.ch, W.ch, f);
    W.ch.forEach((c, k) => {
      assert.deepEqual(J.ev[k].map(e => e[1]), W.ev[k].map(e => e[1]), `${f}: ${c.name} values`);
      W.ev[k].forEach((e, i) => { assert.ok(Math.abs(J.ev[k][i][0] - e[0]) <= 1e-9, `${f}: ${c.name} edge ${i}: JS ${J.ev[k][i][0]}, WASM ${e[0]}`); n++; });
    });
  }
  assert.ok(n > 60, `edges compared: ${n}`);
});

// Review RV2-4 (0.8.0): range(from, to, step) as packages/iter_basic.rs StepRange (it was "Function not found" in the JS
// engine): i64 and f64, a negative step, a step away from the end or from == to (empty), a zero step (an error at the
// call), and an i64 step that overflows ends the range before that value. Expected values are those Rhai 1.26.1 prints
// in the WASM engine (checked against it too when a package is there).
test('Rhai range(from, to, step): steps, empty ranges, the zero-step error and overflow (RV2-4)', () => {
  const cases = [
    ['for k in range(0, 10, 4) { print(k); }', ['0', '4', '8']],
    ['let a = []; for k in range(3, -3, -2) { a.push(k); } print(a);', ['[3, 1, -1]']],
    ['for k in range(10, 0, -3) { print(k); }', ['10', '7', '4', '1']],
    ['for k in range(0, 10, -1) { print(k); } print("e");', ['e']],
    ['for k in range(10, 0, 2) { print(k); } print("e");', ['e']],
    ['for k in range(5, 5, 1) { print(k); } print("e");', ['e']],
    ['for k in range(0.0, 1.0, 0.25) { print(k); }', ['0.0', '0.25', '0.5', '0.75']],
    ['for k in range(1.0, 0.0, -0.5) { print(k); }', ['1.0', '0.5']],
    ['for k in range(9223372036854775800, 9223372036854775807, 3) { print(k); }', ['9223372036854775800', '9223372036854775803']],
    ['let r = range(0, 10, 4); print(r); for k in r { print(k); }', ['range', '0', '4', '8']],
  ];
  for (const [code, want] of cases) {
    const { W, J } = rhaiBoth(code);
    assert.deepEqual(J.errs, [], code);
    assert.deepEqual(J.logs, want, code);
    if (wasm) assert.deepEqual(W.logs, want, `WASM: ${code}`);
  }
  for (const code of ['for k in range(0, 3, 0) { print(k); }', 'for k in range(0.0, 1.0, 0.0) { print(k); }']) {
    const { W, J } = rhaiBoth(code);
    assert.equal(J.logs.length, 0, code);
    assert.match(J.errs.join(' '), /step value cannot be zero\nin call to function 'range'/, code);
    if (wasm) assert.deepEqual(J.errs, W.errs, `WASM: ${code}`);
  }
});
