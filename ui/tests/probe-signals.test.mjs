// "All signals" plots the circuit's probes by default: each probe's trace is matched to its engine signal (V(OUT) for
// probe "V OUT", I(R1) for "I R1"), the list plots exactly those, in probe order, nothing else; the user's own choice
// stays as picked, in its order (panels/analysis/probeSignals.ts: probeSignalMap, probeSignalNames, pickedNames, pickList).
// Run: node --test ui/tests/probe-signals.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const PS = await vite.ssrLoadModule('/src/panels/analysis/probeSignals.ts');
const SL = PS;

const N = 200;
const wave = f => Float64Array.from({ length: N }, (_, i) => f(i));
// a run as the engine returns it: every node voltage and part current, in the engine's order
const vPwm = wave(i => (i % 40 < 20 ? 5 : 0)), vOut = wave(i => Math.sin(i / 7)), iV1 = wave(i => -Math.cos(i / 9) * 1e-3);
const iR1 = wave(i => Math.cos(i / 9) * 1e-3), iC1 = wave(i => Math.sin(i / 5) * 1e-4), vR3 = wave(i => Math.sin(i / 7) * 0.68);
const all = [
  { name: 'V(PWM)', unit: 'V', values: vPwm }, { name: 'V(OUT)', unit: 'V', values: vOut }, { name: 'V(N@22,10)', unit: 'V', values: vR3 },
  { name: 'I(V1)', unit: 'A', values: iV1 }, { name: 'I(R1)', unit: 'A', values: iR1 }, { name: 'I(C1)', unit: 'A', values: iC1 },
  { name: 'I(R2)', unit: 'A', values: wave(i => i * 1e-6) }, { name: 'I(R3)', unit: 'A', values: wave(i => i * 1e-6 + 1e-9) }];
// the probes' traces in probe order (not the engine's): copies of the engine's samples, keyed by the probe's label
const series = [
  { name: 'V R3', unit: 'V', values: Float64Array.from(vR3), color: '#e040fb' },
  { name: 'I R1', unit: 'A', values: Float64Array.from(iR1), color: '#ffab00' },
  { name: 'V OUT', unit: 'V', values: vOut, color: 'var(--tr3)' },
  { name: 'V PWM', unit: 'V', values: Float64Array.from(vPwm), color: 'var(--tr4)' }];
const probed = series.map(s => ({ s, kind: s.name.startsWith('I') ? 'I' : 'V' }));

test('each probe trace is matched to its engine signal, voltages to voltages, currents to currents', () => {
  const m = PS.probeSignalMap(all, probed);
  assert.deepEqual(Object.fromEntries([...m].map(([k, s]) => [k, s.name])), { 'V(PWM)': 'V PWM', 'V(OUT)': 'V OUT', 'V(N@22,10)': 'V R3', 'I(R1)': 'I R1' });
  // I(V1) = -I(R1) and the two near-equal resistor currents are not probes
  assert.equal(m.has('I(V1)'), false);
  assert.equal(m.has('I(R2)'), false);
});

test('the default pick is exactly the probes, in probe order, nothing else (the bug: the first six signals)', () => {
  const m = PS.probeSignalMap(all, probed);
  const sigs = PS.probeSignalNames(series, all, m);
  assert.deepEqual(sigs, ['V(N@22,10)', 'I(R1)', 'V(OUT)', 'V(PWM)']);
  assert.deepEqual(SL.pickedNames(all, sigs, null), ['V(N@22,10)', 'I(R1)', 'V(OUT)', 'V(PWM)']);
  // before the fix the probes' own names were looked up in the engine's list: none matched, the first six were plotted
  assert.deepEqual(SL.pickedNames(all, series.map(s => s.name), null), all.slice(0, 6).map(s => s.name));
});

test('a cross-probed trace already named as the engine signal counts as itself; a probe with no engine signal is left out', () => {
  const extra = { name: 'I(C1)', unit: 'A', values: iC1 };
  const vd = { name: 'V OUT-PWM', unit: 'V', values: wave(i => Math.sin(i / 7) - (i % 40 < 20 ? 5 : 0)) };
  const s2 = [...series, vd, extra], m = PS.probeSignalMap(all, [...probed, { s: vd, kind: 'V' }]);
  assert.deepEqual(PS.probeSignalNames(s2, all, m), ['V(N@22,10)', 'I(R1)', 'V(OUT)', 'V(PWM)', 'I(C1)']);
});

test('a circuit with no probes keeps the first signals', () => {
  assert.deepEqual(SL.pickedNames(all, PS.probeSignalNames([], all, new Map()), null), all.slice(0, 6).map(s => s.name));
});

test('the user\'s choice wins over the probes and keeps its order; adding a signal leaves the probes where they were', () => {
  const sigs = ['V(N@22,10)', 'I(R1)', 'V(OUT)', 'V(PWM)'];
  const on = SL.pickedNames(all, sigs, null);
  const pick = SL.pickList(all, [...on, 'I(C1)', 'V(OUT)', 'gone']);
  assert.deepEqual(pick, ['V(N@22,10)', 'I(R1)', 'V(OUT)', 'V(PWM)', 'I(C1)']);
  assert.deepEqual(SL.pickedNames(all, sigs, pick), pick);
  // a re-run whose list lacks a picked signal plots the rest of the choice, not the probes again
  assert.deepEqual(SL.pickedNames(all.filter(s => s.name !== 'I(C1)'), sigs, pick), sigs);
  assert.deepEqual(SL.pickedNames(all, sigs, []), []);
});
