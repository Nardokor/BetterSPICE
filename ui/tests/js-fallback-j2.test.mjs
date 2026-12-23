// The part types J2 ported to the JS fallback live engine (beta J2): mcu with the MCU language and the oled_i2c display
// (j2/mcu.ts, mcu-lang.ts, mcu-syntax.ts from bs-engine mcu_run.rs, mcu_lang.rs, mcu_syntax.rs, models_b_display.rs),
// fsm, dac, lut, ws2812 and tline_diff. Each against the WASM engine (BSPICE_LIVE_PKG, else ui/src/engine/wasm/pkg;
// skipped without one): the MCU programs cover every peripheral (GPIO in / out, edge blocks, ADC, DAC, PWM with a
// complement and dead time, timers, UART, I2C with the SSD1306 target and a NACK, SPI, CAN, the Arduino style, compile
// errors) and compare the Console lines, the warnings, the readouts and the pin voltages; the blocks have closed forms.
// Run: node --test ui/tests/js-fallback-j2.test.mjs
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
const { compile } = await vite.ssrLoadModule('/src/engine/js/j2/mcu-lang.ts');
const { lower } = await vite.ssrLoadModule('/src/engine/js/j2/mcu-syntax.ts');
const { resolvePair } = await vite.ssrLoadModule('/src/engine/js/j2/tlinediff.ts');

const pkg = process.env.BSPICE_LIVE_PKG || path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
let wasm = null;
if (fs.existsSync(path.join(pkg, 'bs_wasm.js'))) {
  wasm = await import(pathToFileURL(path.join(pkg, 'bs_wasm.js')).href);
  wasm.initSync({ module: fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm')) });
}
const noWasm = wasm ? false : 'no WASM package (BSPICE_LIVE_PKG or ui/src/engine/wasm/pkg)';
const root = path.join(here, '..', '..');
const example = rel => JSON.parse(fs.readFileSync(path.join(root, 'examples', rel), 'utf8'));

/** A circuit from parts given as [id, type, [net names per pin], params, variant]: every pin at a point of its own with
 *  a label of its net; net '0' is ground (a gnd part on a label 0 point). */
function circuit(name, list, sim = {}) {
  const parts = [], labels = [];
  let y = 0;
  for (const [id, type, nets, p = {}, variant] of list) {
    const pins = nets.map((_, k) => [k * 2, y]);
    parts.push({ id, type, pins, p, ...(variant ? { variant } : {}) });
    nets.forEach((n, k) => { if (n) labels.push({ name: n, at: pins[k] }); });
    y += 4;
  }
  parts.push({ id: 'G0', type: 'gnd', pins: [[0, y]] });
  labels.push({ name: '0', at: [0, y] });
  return { bsc: 1, name, sim: { dt: 1e-6, ...sim }, parts, wires: [], labels, probes: [] };
}
const mcu = (id, nets, code, p = {}) => [id, 'mcu', ['VDD', '0', ...nets], { code, ...p }];
const supply = ['V1', 'vdc', ['VDD', '0'], { v: 3.3 }];

/** Both engines to `stop` at the circuit's step: Console lines, warnings, readouts and the node voltages of the labels at
 *  the end. The JS engine takes whole live steps as the live view does. */
function both(doc, stop) {
  const dt = doc.sim.dt;
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(dt);
  const wl = [], wd = [];
  for (let t = 0, n = 0; t < stop * (1 - 1e-9) && n < 100000; n++) {
    const r = e.advance(Math.min(stop / 50, stop - t), 1e9);
    t = r.t;
    for (const d of r.diags ?? []) wd.push(d);
    for (const l of e.takeLogs?.() ?? []) wl.push(String(l.text));
    if (r.stopped) break;
  }
  const fw = e.frame(), nn = e.netNames(), ids = [...e.partIds()];
  const W = { t: fw.t, logs: wl, diags: wd, v: {}, extra: {} };
  for (const l of doc.labels) { const k = nn.indexOf(l.name); if (k >= 0) W.v[l.name] = fw.nodeV[k]; }
  const ex = fw.extra;
  doc.parts.forEach(p => { const k = ids.indexOf(p.id); const x = Array.isArray(ex) ? ex[k] : ex?.[p.id]; if (x) W.extra[p.id] = { ...x }; });
  e.free();
  const j = new JsEngine();
  const ld = j.load(structuredClone(doc));
  const J = { t: 0, logs: [], diags: [], v: {}, extra: {}, load: ld };
  j.setDt(dt);
  let acc = 0;
  for (let n = 0; j.frame().t < stop * (1 - 1e-9) && n < 100000; n++) {
    acc += Math.min(stop / 50, stop - j.frame().t + dt);
    const a = j.advance(acc, 1e9);
    acc -= a.simTime;
    J.diags.push(...a.diags);
    for (const l of j.takeLogs()) J.logs.push(l.text);
    if (a.halted) break;
  }
  const f = j.frame();
  J.t = f.t;
  for (const l of doc.labels) { const k = f.netOfPoint.get(l.at.join(',')); if (k !== undefined) J.v[l.name] = f.nodeV[k]; }
  Object.assign(J.extra, f.extra ?? {});
  return { W, J };
}
/** Both engines sampled on every accepted step (the WASM sampler, the JS onStep), the label voltages interpolated at
 *  `times`: values at given instants, where the end times of two runs differ by a part of a step. */
function traces(doc, stop, names, times) {
  const dt = doc.sim.dt;
  const e = new wasm.Engine(JSON.stringify(doc));
  e.setDt(dt);
  const nn = e.netNames(), nets = names.map(n => nn.indexOf(n));
  e.setSampler(Int32Array.from(nets), new Uint32Array(0), 1e-300);
  const W = 1 + nets.length, buf = [];
  const f0 = e.frame();
  buf.push(f0.t, ...nets.map(k => f0.nodeV[k]));
  for (let t = 0, n = 0; t < stop && n < 100000; n++) { const r = e.advance(stop / 50, 1e9); t = r.t; const b = new Float64Array(e.sampledLen()); e.takeSamples(b); buf.push(...b); if (r.stopped) break; }
  e.free();
  const wt = [], wv = names.map(() => []);
  for (let k = 0; k + W <= buf.length; k += W) { wt.push(buf[k]); names.forEach((_, j) => wv[j].push(buf[k + 1 + j])); }
  const j = new JsEngine();
  j.load(structuredClone(doc));
  j.setDt(dt);
  const at = names.map(n => doc.labels.find(l => l.name === n).at.join(','));
  const jt = [], jv = names.map(() => []);
  const grab = () => { const f = j.frame(); jt.push(f.t); at.forEach((a, k) => jv[k].push(f.nodeV[f.netOfPoint.get(a)])); };
  grab();
  j.onStep = grab;
  let acc = 0;
  for (let n = 0; j.frame().t < stop && n < 100000; n++) { acc += stop / 50; const a = j.advance(acc, 1e9); acc -= a.simTime; if (a.halted) break; }
  const ip = (T, V, x) => { let lo = 0, hi = T.length - 1; while (hi - lo > 1) { const m = (lo + hi) >> 1; if (T[m] <= x) lo = m; else hi = m; } const u = (x - T[lo]) / ((T[hi] - T[lo]) || 1); return V[lo] + u * (V[hi] - V[lo]); };
  return times.map(x => names.map((_, k) => [ip(jt, jv[k], x), ip(wt, wv[k], x)]));
}
const near = (a, b, tol, what) => assert.ok(Math.abs(a - b) <= tol, `${what}: JS ${a}, WASM ${b} (${Math.abs(a - b)} > ${tol})`);
const codes = ds => ds.filter(d => /^W_MCU|^E_SCRIPT/.test(d.code)).map(d => `${d.code} ${d.message}`);

test('mcu GPIO out, loop, wait, print and time: the same Console lines and the LED node as WASM', { skip: noWasm }, () => {
  const doc = circuit('blink', [supply, mcu('U1', ['LED'], 'pin LED out\nn = 0\nloop\n  LED toggle\n  n = n + 1\n  print "n" n "t" time "x" (n / 7)\n  wait 1ms\nend\n'), ['R1', 'res', ['LED', '0'], { r: 1000 }]]);
  const { W, J } = both(doc, 5.5e-3);
  assert.ok(W.logs.length >= 5, W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
  near(J.v.LED, W.v.LED, 1e-9, 'V(LED)');
  assert.equal(J.extra.U1.run, 1);
  near(J.extra.U1.idd, W.extra.U1.idd, 1e-12, 'idd');
});

test('mcu digital input with a pull-up, when ... falls / rises and is low: the same counts as WASM', { skip: noWasm }, () => {
  const code = 'pin BTN in pullup\npin LED out\nnf = 0\nnr = 0\nwhen BTN falls\n  nf = nf + 1\n  print "fall" nf time\nend\nwhen BTN rises\n  nr = nr + 1\nend\nevery 0.5ms\n  if BTN is low\n    LED on\n  else\n    LED off\n  end\nend\nloop\n  wait 1ms\n  print "r" nr\nend\n';
  const doc = circuit('button', [supply, mcu('U1', ['BTN', 'LED'], code), ['VB', 'vpulse', ['BTN', '0'], { v1: 3.3, v2: 0, delay: 0.3e-3, rise: 1e-6, fall: 1e-6, width: 0.4e-3, period: 1e-3 }], ['R1', 'res', ['LED', '0'], { r: 1000 }]]);
  const { W, J } = both(doc, 4.2e-3);
  assert.ok(W.logs.some(l => l.startsWith('fall')), W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
  near(J.v.LED, W.v.LED, 1e-9, 'V(LED)');
});

test('mcu ADC (bits, .counts) and DAC: the codes and the DAC output as WASM', { skip: noWasm }, () => {
  const code = 'pin POT analog bits 10\npin OUT dac bits 8\nevery 1ms\n  OUT = POT * 0.5\n  print POT.counts POT OUT\nend\n';
  const doc = circuit('adc-dac', [supply, mcu('U1', ['POT', 'OUT'], code), ['VP', 'vpwl', ['POT', '0'], { points: [[0, 0], [5e-3, 3.3]] }], ['RL', 'res', ['OUT', '0'], { r: 10e3 }]]);
  const { W, J } = both(doc, 4.6e-3);
  assert.ok(W.logs.length >= 4, W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
  near(J.v.OUT, W.v.OUT, 1e-9, 'V(OUT)');
});

test('mcu PWM with a complement and dead time, a new duty at the next period: readouts and Console as WASM', { skip: noWasm }, () => {
  const code = 'pin HI pwm 20kHz\npin LO complement HI dead 200ns\nHI = 0.3\nwait 0.5ms\nHI = 60%\nprint "duty" HI\nwait 0.31ms\nprint "late" HI\n';
  const doc = circuit('pwm', [supply, mcu('U1', ['HI', 'LO'], code), ['R1', 'res', ['HI', '0'], { r: 1000 }], ['R2', 'res', ['LO', '0'], { r: 1000 }]]);
  const { W, J } = both(doc, 1.0212e-3);
  assert.deepEqual(J.logs, W.logs);
  assert.equal(J.extra.U1.HI_duty, W.extra.U1.HI_duty);
  assert.equal(J.extra.U1.HI_duty, 0.6);
  near(J.v.HI, W.v.HI, 1e-6, 'V(HI)');
  near(J.v.LO, W.v.LO, 1e-6, 'V(LO)');
});

test('mcu UART between two MCUs (TX to RX, 9600 baud), and a receiver at the wrong rate: as WASM', { skip: noWasm }, () => {
  const tx = 'bus U uart TX RX 9600\nwait 1ms\nsend U "Hi" 200 (0x41 + 1)\n';
  const rx = 'bus U uart TX RX 9600\nwhen U gets\n  print "got" U.byte\nend\n';
  const bad = 'bus U uart TX RX 4800\nwhen U gets\n  print "bad" U.byte\nend\n';
  const doc = circuit('uart', [supply, mcu('U1', ['A', 'NC1'], tx), mcu('U2', ['NC2', 'A'], rx), mcu('U3', ['NC3', 'A'], bad), ['RP', 'res', ['NC1', 'VDD'], { r: 10e3 }], ['RQ', 'res', ['NC2', 'VDD'], { r: 10e3 }], ['RS', 'res', ['NC3', 'VDD'], { r: 10e3 }]], { dt: 2e-6 });
  const { W, J } = both(doc, 6e-3);
  assert.deepEqual(W.logs.filter(l => l.startsWith('got')), ['got 72', 'got 105', 'got 200', 'got 66']);
  assert.deepEqual(J.logs, W.logs);
  assert.deepEqual(codes(J.diags), codes(W.diags));
  assert.ok(W.logs.some(l => l.startsWith('bad')), 'the receiver at 4800 baud reads other bytes');
});

test('mcu I2C master with the SSD1306 display (mcu-i2c-oled): ACK, the bytes written, the panel on, and a NACK at the wrong address', { skip: noWasm }, () => {
  const doc = example('digital-control/mcu-i2c-oled.bsc');
  const { W, J } = both(doc, 2e-3);
  assert.deepEqual(J.logs, W.logs);
  assert.deepEqual(J.logs, ['text written']);
  for (const k of ['on', 'lit', 'contrast', 'bytes']) assert.equal(J.extra.U2[k], W.extra.U2[k], k);
  assert.equal(J.extra.U2.bytes, 30);
  const nack = structuredClone(doc);
  nack.parts.find(p => p.id === 'U1').p.code = 'bus OLED i2c SDA SCL 400kHz\nsend OLED 0x3D 0x00 0xAF\nprint "ack" OLED.ack\n';
  const r = both(nack, 0.5e-3);
  assert.deepEqual(r.J.logs, ['ack 0']);
  assert.deepEqual(r.J.logs, r.W.logs);
  assert.deepEqual(codes(r.J.diags), codes(r.W.diags));
  assert.ok(codes(r.J.diags).some(m => /NACK/.test(m)));
});

test('mcu SPI master, MOSI looped to MISO: send ... into and read, as WASM', { skip: noWasm }, () => {
  const code = 'bus S spi SCK MOSI MISO CS 1MHz\nsend S 0xA5 0x3C into r\nprint "r" r S.byte(0) S.byte(1)\nread S 2 into q\nprint "q" q\n';
  const doc = circuit('spi', [supply, mcu('U1', ['SCK', 'M', 'M', 'CS'], code), ['RC', 'res', ['CS', 'VDD'], { r: 10e3 }], ['RL', 'res', ['SCK', '0'], { r: 100e3 }]]);
  const { W, J } = both(doc, 0.2e-3);
  assert.deepEqual(W.logs, ['r 42300 165 60', 'q 0']);
  assert.deepEqual(J.logs, W.logs);
});

test('mcu CAN between two nodes at logic level: stuffing, CRC, the ACK slot and the received frame, as WASM', { skip: noWasm }, () => {
  const a = 'bus C can TX RX 500k\nwait 0.1ms\nsend C 0x123 1 2 0xFF\nprint "ack" C.ack\n';
  const b = 'bus C can TX RX 500k\nwhen C gets\n  print "id" C.id "len" C.len C.byte(0) C.byte(2)\nend\n';
  const doc = circuit('can', [supply, mcu('U1', ['A2B', 'B2A'], a), mcu('U2', ['B2A', 'A2B'], b)], { dt: 1e-7 });
  const { W, J } = both(doc, 0.5e-3);
  assert.deepEqual(W.logs, ['id 291 len 3 1 255', 'ack 1']);
  assert.deepEqual(J.logs, W.logs);
  assert.deepEqual(codes(J.diags), codes(W.diags));
});

test('mcu in the Arduino style (setup, every with dt, fn inlining, int, millis, Serial.print): the same Console as WASM', { skip: noWasm }, () => {
  const code = [
    'const LED = PA5', 'pin POT = PA0 analog 12bit', 'int n = 0', 'float acc = 0',
    'fn half(x) { return x / 2 }',
    'void setup() { pinMode(LED, OUTPUT); Serial.begin(9600) }',
    'every(500us) {', '  acc = acc + half(volts(POT)) * dt', '  n++', '  if (n % 3 == 0) { digitalWrite(LED, !digitalRead(LED)) }', '}',
    'loop {', '  delay(1)', '  int q = 7 / 2', '  Serial.print("ms", millis(), "us", micros());', '  Serial.println(" acc", acc, "q", q, "n", n, "A", analogRead(POT))', '}',
  ].join('\n');
  const doc = circuit('arduino', [supply, ['U1', 'mcu', ['VDD', '0', 'PA5', 'PA0'], { code, pinout: 'VDD GND PA5 PA0' }], ['VP', 'vdc', ['PA0', '0'], { v: 1.2 }], ['R1', 'res', ['PA5', '0'], { r: 1000 }]], { dt: 5e-6 });
  const { W, J } = both(doc, 3.5e-3);
  assert.ok(W.logs.length >= 3, W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
  near(J.v.PA5, W.v.PA5, 1e-9, 'V(PA5)');
});

test('mcu preset chip (ATtiny85): its pin table, a board name (D1 = PB1) and a name of the code for a chip pin, as WASM', { skip: noWasm }, () => {
  const code = 'pin LED = D1 out\npin S = PB3 analog\nloop\n  LED toggle\n  print "s" S.counts\n  wait 1ms\nend\n';
  const doc = circuit('tiny', [supply, ['U1', 'mcu', ['N1', 'S', 'N3', '0', 'N5', 'LED', 'N7', 'VDD'], { code }, 'attiny85_dip8'], ['VS', 'vdc', ['S', '0'], { v: 1.1 }], ['R1', 'res', ['LED', '0'], { r: 1000 }]]);
  const { W, J } = both(doc, 3.5e-3);
  assert.equal(J.load.filter(d => d.severity === 'error').length, 0, JSON.stringify(J.load));
  assert.ok(W.logs.length >= 3, W.logs.join('|'));
  assert.deepEqual(J.logs, W.logs);
  near(J.v.LED, W.v.LED, 1e-9, 'V(LED)');
});

test('mcu compile errors name the line and column as the Rust compiler (WASM refuses the same program)', { skip: noWasm }, () => {
  const bad = [
    'pin LED out\nloop\n  LED on\n  wait 10\nend\n',
    'pin FAN pwm 25kHz\nFAN on\n',
    'pin LED out\nloop\n  LDE on\nend\n',
    'x = y + 1\n',
    'void setup() { pinMode(LED, OUTPUT) }\nloop { digitalWrite(LED, HIGH); delay(500) ; analogRead(LED) }\n',
    'bus OLED i2c SDA SCL 400kHz\nsend OLED\n',
    'every(1ms) { for (;;) { } }\n',
  ];
  for (const code of bad) {
    const doc = circuit('bad', [supply, mcu('U1', ['LED'], code)]);
    let wmsg = '';
    try { const e = new wasm.Engine(JSON.stringify(doc)); e.free(); } catch (err) { wmsg = JSON.stringify(err?.diags ?? []) + String(err?.message ?? err); }
    let jmsg = '';
    try { compile(code); } catch (err) { jmsg = `U1 line ${err.line} col ${err.col}: ${err.msg}`; }
    assert.ok(jmsg, `JS compiled ${JSON.stringify(code)}`);
    assert.ok(wmsg.includes(jmsg) || wmsg.includes(jmsg.replace(/"/g, '\\"')), `${jmsg}\n  WASM: ${wmsg.slice(0, 400)}`);
  }
});

test('mcu-syntax lower: the line-based text of the basic statements (mcu_syntax.rs lowering_text_of_the_basic_statements)', () => {
  const t = lower('pin LED out\nsetup { digitalWrite(LED, HIGH); delay(500) }\n').text();
  assert.equal(t, 'pin LED out\nLED on\nwait 500ms\n');
});

test('mppt-boost and digital-pi-buck (Arduino style, ADC, PWM at 100 kHz) follow WASM to the end of their Console', { skip: noWasm }, () => {
  for (const f of ['digital-control/mppt-boost.bsc', 'digital-control/digital-pi-buck.bsc']) {
    const { W, J } = both(example(f), 3.2e-3);
    assert.deepEqual(J.logs, W.logs, f);
  }
});

test('fsm (pedestrian crossing): the state at every transition time as WASM, outputs at vhi', { skip: noWasm }, () => {
  const doc = example('state-machines/pedestrian-crossing-controller.bsc');
  const names = [...new Set(doc.labels.map(l => l.name))];
  const times = Array.from({ length: 300 }, (_, k) => (k + 0.5) * 1e-4);
  const r = traces(doc, 0.03, names, times);
  let hi = 0;
  r.forEach((row, i) => row.forEach(([a, b], k) => { near(a, b, 5e-6, `${names[k]} at ${times[i]}`); if (b > 4) hi++; }));
  assert.ok(hi > 300, `outputs high ${hi}`);
  const { W, J } = both(doc, 0.0275);
  assert.equal(J.extra.U1.state, W.extra.U1.state);
});

test('dac and lut: code vref / 2^bits behind rout, the table by linear, step and cubic (Fritsch-Carlson) interpolation', { skip: noWasm }, () => {
  // a 4-bit dac with its inputs on fixed levels: code 0b1011 = 11, 11 x 5 / 16
  const dac = circuit('dac', [['V5', 'vdc', ['H', '0'], { v: 5 }], ['U1', 'dac', ['H', 'H', '0', 'H', 'OUT', '0'], { bits: 4, vref: 5 }], ['RL', 'res', ['OUT', '0'], { r: 1e6 }]]);
  const d = both(dac, 1e-4);
  assert.equal(d.J.extra.U1.code, 11);
  near(d.J.v.OUT, 11 * 5 / 16 * 1e6 / (1e6 + 1), 1e-9, 'V(OUT) closed form');
  near(d.J.v.OUT, d.W.v.OUT, 1e-12, 'V(OUT) WASM');
  const table = [[0, 0], [1, 2], [2, 3], [4, 3.5]];
  for (const interp of ['linear', 'step', 'cubic']) {
    for (const x of [0.5, 1.5, 2.999, 3]) {
      const lut = circuit('lut', [['VX', 'vdc', ['X', '0'], { v: x }], ['U2', 'lut', ['X', 'Y', '0'], { table, interp }], ['RL', 'res', ['Y', '0'], { r: 1e9 }]]);
      const r = both(lut, 1e-5);
      near(r.J.v.Y, r.W.v.Y, 1e-9, `${interp} at ${x}`);
      if (interp === 'linear') { const k = x < 1 ? 0 : x < 2 ? 1 : 2, [x0, y0] = table[k], [x1, y1] = table[k + 1]; near(r.J.v.Y, (y0 + (y1 - y0) * (x - x0) / (x1 - x0)) * 1e9 / (1e9 + 1), 1e-8, `linear closed form at ${x}`); }
    }
  }
});

test('ws2812 chain (ws2812-chain-ctrl): the latched colours and the supply as WASM', { skip: noWasm }, () => {
  const { W, J } = both(example('displays/ws2812-chain-ctrl.bsc'), 1.4e-4);
  for (const id of ['W1', 'W2', 'W3']) for (const k of ['r', 'g', 'b']) assert.equal(J.extra[id][k], W.extra[id][k], `${id}.${k}`);
  assert.ok(['W1', 'W2', 'W3'].some(id => J.extra[id].r + J.extra[id].g + J.extra[id].b > 0), JSON.stringify(J.extra));
});

test('tline_diff: microstrip modes (Kirschning-Jansen) and an ideal pair delay and split the waves as WASM', { skip: noWasm }, () => {
  const ln = resolvePair('ideal', { z0o: 50, z0e: 70, len: 0.3, vf: 0.5 });
  assert.equal(ln.odd.v, 0.5 * 299792458);
  const ms = resolvePair('microstrip', { len: 0.15 });
  assert.ok(ms.even.z0 > ms.odd.z0 && ms.odd.z0 > 20 && ms.even.z0 < 150, JSON.stringify(ms));
  const doc = example('transmission-lines/lvds-diff-pair.bsc');
  const names = [...new Set(doc.labels.map(l => l.name))];
  const times = Array.from({ length: 290 }, (_, k) => (k + 1) * 1e-10);
  const r = traces(doc, 3e-8, names, times);
  r.forEach((row, i) => row.forEach(([a, b], k) => near(a, b, 1e-6, `${names[k]} at ${times[i]}`)));
});
