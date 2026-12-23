// A power flag with a voltage is an ideal DC source from its net to the main ground (engine/powerSource.ts; the Rust engine
// does the same while netlisting, crates/bs-engine/tests/power_flag_source.rs): parsing and showing the voltage, the name
// that fills it, conflicts, the JS engine, the Place tiles and the label's place at every turn.
// Run: node --test ui/tests/power-source-flag.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const P = await vite.ssrLoadModule('/src/engine/powerSource.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const X = await vite.ssrLoadModule('/src/editor/extras.ts');

const doc = (power, parts = []) => ({
  bsc: 1, name: 't', wires: [], labels: [], probes: [], power,
  parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[4, 0]] }, ...parts],
});

test('voltage text: 5V, +3.3V, -12V, 3V3, a bare number only when asked', () => {
  assert.equal(P.parseVoltageText('5V'), 5);
  assert.equal(P.parseVoltageText('+3.3V'), 3.3);
  assert.equal(P.parseVoltageText('-12 V'), -12);
  assert.equal(P.parseVoltageText('3V3'), 3.3);
  assert.equal(P.parseVoltageText('12'), 12);
  assert.equal(P.parseVoltageText('12', false), null);
  assert.equal(P.parseVoltageText('VCC'), null);
  assert.equal(P.parseVoltageText('VCC5V'), null);
  // the same table as the engine's (crates/bs-engine/tests/power_flag_source.rs voltage_text_follows_the_editor_rule)
  assert.equal(P.parseVoltageText('1.8v'), 1.8);
  assert.equal(P.parseVoltageText('-0V5'), -0.5);
  for (const t of ['5m', '500mV', '1e3', '3V3V']) assert.equal(P.parseVoltageText(t), null, t);
});

test('the value shows with its sign', () => {
  assert.equal(P.formatFlagVoltage(3.3), '+3.3V');
  assert.equal(P.formatFlagVoltage(-3.3), '-3.3V');
  assert.equal(P.formatFlagVoltage(12), '+12V');
  assert.equal(P.formatFlagVoltage(-12), '-12V');
});

test('only a flag with a finite voltage is a source; ground and plain flags are not', () => {
  assert.equal(P.powerFlagVoltage({ net: 'VCC', at: [0, 0], v: 5 }), 5);
  assert.equal(P.powerFlagVoltage({ net: 'VCC', at: [0, 0], v: '-3.3V' }), -3.3);
  assert.equal(P.powerFlagVoltage({ net: 'VCC', at: [0, 0] }), null);
  assert.equal(P.powerFlagVoltage({ net: 'GND', at: [0, 0], v: 5 }), null);
  assert.equal(P.powerFlagVoltage({ net: 'X', at: [0, 0], style: 'gnd', v: 5 }), null);
  assert.equal(P.powerFlagVoltage({ net: 'X', at: [0, 0], v: Infinity }), null);
});

test('a document without voltages on its flags is returned as it is (old files unchanged)', () => {
  const d = doc([{ net: 'VCC', at: [0, 0] }]);
  assert.equal(P.withPowerSources(d), d);
});

test('one source per net, however many flags; conflicts name both flags', () => {
  const d = doc([{ net: 'VCC', at: [0, 0], v: 5 }, { net: 'VCC', at: [10, 0], v: 5 }, { net: 'V-', at: [0, 8], v: -3.3 }]);
  const w = P.withPowerSources(d);
  assert.equal(w.parts.filter(p => p.type === 'vdc').length, 2);
  assert.equal(P.powerConflicts(d).length, 0);
  const c = P.powerConflicts(doc([{ net: 'VCC', at: [0, 0], v: 5 }, { net: 'VCC', at: [10, 0], v: 3.3 }]));
  assert.equal(c.length, 1);
  assert.deepEqual([c[0].a.v, c[0].b.v, c[0].a.at, c[0].b.at], [5, 3.3, [0, 0], [10, 0]]);
});

test('W1-01: +5V and -5V are two sources with the sign in the id, the same ids as the Rust engine', () => {
  assert.equal(P.powerSourceId('+5V'), 'PWR_P5V');
  assert.equal(P.powerSourceId('-5V'), 'PWR_N5V');
  assert.equal(P.powerSourceId(' V+ '), 'PWR_VP');
  assert.equal(P.powerSourceId('+3.3V'), 'PWR_P3_3V');
  assert.equal(P.powerSourceId('VCC'), 'PWR_VCC');
  const d = doc([{ net: '+5V', at: [0, 0], v: 5 }, { net: '-5V', at: [0, 8], v: -5 }],
    [{ id: 'R2', type: 'res', pins: [[0, 8], [4, 8]], p: { r: 1000 } }, { id: 'G2', type: 'gnd', pins: [[4, 8]] }]);
  const ids = P.withPowerSources(d).parts.map(p => p.id);
  assert.equal(new Set(ids).size, ids.length, ids.join(' '));
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  e.advance(1e-3, 2000);
  const f = e.frame();
  assert.ok(Math.abs(f.nodeV[f.netOfPoint.get('0,0')] - 5) < 1e-6);
  assert.ok(Math.abs(f.nodeV[f.netOfPoint.get('0,8')] + 5) < 1e-6);
});

test('JS engine: a 5V flag and a 1k resistor give 5 V and 5 mA', () => {
  const e = new JsEngine();
  assert.deepEqual(e.load(doc([{ net: 'VCC', at: [0, 0], v: 5 }])).filter(x => x.severity === 'error'), []);
  e.advance(1e-3, 2000);
  const f = e.frame();
  const v = f.nodeV[f.netOfPoint.get('0,0')];
  assert.ok(Math.abs(v - 5) < 1e-6, String(v));
  assert.ok(Math.abs(Math.abs(f.pinI[0][0]) - 5e-3) < 1e-6, String(f.pinI[0][0]));
  // the live edit of the flag's voltage reaches the source
  e.edit(doc([{ net: 'VCC', at: [0, 0], v: 3.3 }]));
  e.advance(1e-3, 2000);
  const g = e.frame();
  assert.ok(Math.abs(g.nodeV[g.netOfPoint.get('0,0')] - 3.3) < 1e-6);
});

test('placing a flag named +5V or -3.3V fills its voltage; a plain name does not; ground never', () => {
  const place = (net, extra = {}) => D.applyOp({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] }, { op: 'power', net, at: [2, 2], ...extra }).doc.power[0];
  assert.equal(place('+5V').v, 5);
  assert.equal(place('-3.3V').v, -3.3);
  assert.equal(place('12V').v, 12);
  assert.equal(place('VCC').v, undefined);
  assert.equal(place('VCC', { v: 3.3 }).v, 3.3);
  assert.equal(place('GND', { style: 'gnd' }).v, undefined);
});

test('the label sits clear of its line at all four turns, mirrored, with and without a value', () => {
  for (const st of ['bar', 'arrow']) for (const mir of [false, true]) for (let r = 0; r < 4; r++) for (const withV of [false, true]) {
    const s = X.flagNameSpot(st, r, mir, withV);
    const far = st === 'arrow' ? 19 : 12;
    if (s.align !== 'center') {
      assert.ok(Math.abs(s.dx) >= far + 4, `${st} r${r}: ${JSON.stringify(s)}`);
      // name and value stacked: their centres 13 px apart, both beside the line, never on it
      assert.ok(Math.abs(s.vdy) >= 12);
    } else assert.ok(Math.abs(s.dy) >= far + 6 && Math.abs(s.dy + s.vdy) >= far + 12 || !withV, `${st} r${r}: ${JSON.stringify(s)}`);
  }
});


test('HA: the power op takes voltage text, and a voltage that is none is refused instead of dropped', () => {
  const e = () => D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
  const put = (v) => D.applyOp(e(), { op: 'power', net: 'RAIL', at: [2, 2], v }).doc.power[0];
  assert.equal(put('3.3V').v, 3.3);
  assert.equal(put('-12V').v, -12);
  assert.equal(put('5').v, 5);
  assert.equal(put(5).v, 5);
  assert.equal(put(null).v, undefined);
  for (const bad of ['abc', '', NaN, Infinity, {}, true]) assert.throws(() => put(bad), /power\.v must be a voltage/, String(bad));
  // set on an existing flag: the same rule, undefined clears
  const d = D.applyOp(e(), { op: 'power', net: 'RAIL', at: [2, 2], v: 5 }).doc;
  assert.throws(() => D.applyOp(d, { op: 'set', id: 'pw:RAIL@2,2', key: 'v', value: 'lots' }), /v must be a voltage/);
  assert.equal(D.applyOp(d, { op: 'set', id: 'pw:RAIL@2,2', key: 'v', value: '3V3' }).doc.power[0].v, '3V3');
  assert.equal(D.applyOp(d, { op: 'set', id: 'pw:RAIL@2,2', key: 'v', value: undefined }).doc.power[0].v, undefined);
});
