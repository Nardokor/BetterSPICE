// V1 (owner, 28 Nov): the duty cycle in % next to the period on everything PWM / square. engine/duty.ts (the vpulse duty
// from its width and edges, and back), the schematic labels (geometry valueText), the Measurements value column
// (valueOf), the Inspector's live readouts of the engines' duty extras (ext-readouts), all against the waveform the
// engines run (sourcewave.ts / funcgen.ts shapes, the high time at the 50 % level measured by hand here).
// Run: node --test ui/tests/duty.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/engine/duty.ts');
const W = await vite.ssrLoadModule('/src/engine/sourcewave.ts');
const F = await vite.ssrLoadModule('/src/engine/funcgen.ts');
const { valueText } = await vite.ssrLoadModule('/src/editor/geometry.ts');
const { valueOf } = await vite.ssrLoadModule('/src/panels/measurements/valueOf.ts');
const { readoutLabel } = await vite.ssrLoadModule('/src/panels/inspector/ext-readouts.ts');

/** High time at the 50 % level over one period of the waveform the engines run, sampled finely (outside reference). */
function measuredDuty(type, p, variant) {
  const w = W.sourceWave(type, variant, p);
  const sh = w.sh, T = sh.period, mid = (sh.v1 + sh.v2) / 2, n = 200000, t0 = (sh.delay ?? 0) + 3 * T;
  let hi = 0;
  for (let k = 0; k < n; k++) if (F.shapeValue(sh, t0 + (k + 0.5) * T / n) > mid) hi++;
  return hi / n;
}

test('a pulse source: the duty is the high time at the 50 % level over the period, as its waveform has it', () => {
  for (const p of [{ period: 1e-5, width: 5e-6 }, { period: 1e-3, width: 2.5e-4, rise: 1e-5, fall: 3e-5 }, { period: 2e-6, width: 0, rise: 1e-7, fall: 1e-7 }, { period: 1e-4, width: 9.9e-5, rise: 5e-7, fall: 5e-7 }]) {
    const d = D.pulseDuty(p).duty, m = measuredDuty('vpulse', p);
    assert.ok(Math.abs(d - m) < 1e-4, `${JSON.stringify(p)}: ${d} vs measured ${m}`);
  }
  // the default vpulse (10 µs, 5 µs wide, 1 ns edges) is 50.01 %
  assert.equal(D.dutyText(D.pulseDuty({}).duty), '50 %');
});

test('a typed duty sets the width that gives it, inside the range the edges leave, and back', () => {
  const p = { period: 1e-3, width: 2.5e-4, rise: 1e-5, fall: 3e-5 };
  const r = D.pulseDuty(p);
  assert.ok(Math.abs(r.min - 0.02) < 1e-12 && Math.abs(r.max - 0.98) < 1e-12, JSON.stringify(r));
  for (const want of [0.02, 0.1, 0.5, 0.75, 0.98]) {
    const width = D.pulseWidthFor(p, want);
    assert.ok(Math.abs(D.pulseDuty({ ...p, width }).duty - want) < 1e-12, `${want}`);
    assert.ok(Math.abs(measuredDuty('vpulse', { ...p, width }) - want) < 1e-4, `${want} measured`);
  }
  // outside the range: the width stays a real pulse (0 at least, the period less the edges at most)
  assert.equal(D.pulseWidthFor(p, 0), 0);
  assert.ok(Math.abs(D.pulseWidthFor(p, 1) - (1e-3 - 4e-5)) < 1e-15);
  // values written as text in a file read as the engines read them
  assert.ok(Math.abs(D.pulseDuty({ period: '1m', width: '250u', rise: '10u', fall: '30u' }).duty - 0.27) < 1e-12);
});

test('the square sources keep their duty as written, the same as the waveform', () => {
  for (const duty of [0.1, 0.5, 0.8]) {
    assert.ok(Math.abs(D.sourceDuty('vsquare', undefined, { freq: 1e3, duty }) - measuredDuty('vsquare', { freq: 1e3, duty })) < 1e-4);
    assert.ok(Math.abs(D.sourceDuty('vfunc', 'square', { freq: 1e3, duty }) - measuredDuty('vfunc', { freq: 1e3, duty }, 'square')) < 1e-4);
  }
  assert.ok(isNaN(D.sourceDuty('vfunc', 'sine', { duty: 0.3 })), 'a sine has no duty');
  assert.ok(isNaN(D.sourceDuty('vdc', undefined, {})));
});

test('the schematic labels and the Measurements value column give the duty next to the frequency', () => {
  const vp = { id: 'V1', type: 'vpulse', pins: [[0, 0], [0, 4]], p: { v1: 0, v2: 5, period: 1e-3, width: 2.5e-4, rise: 1e-5, fall: 3e-5 } };
  assert.match(valueText(vp), /1[\s⁠]*kHz · 27 %$/);
  assert.match(valueOf(vp), /1[\s⁠]*kHz · 27 %$/);
  const vs = { id: 'V2', type: 'vsquare', pins: [[0, 0], [0, 4]], p: { freq: 2e3, duty: 0.125 } };
  assert.match(valueText(vs), /2[\s⁠]*kHz · 12\.5 %$/);
  assert.match(valueOf(vs), /2[\s⁠]*kHz · 12\.5 %$/);
  const vf = { id: 'V3', type: 'vfunc', variant: 'square', pins: [[0, 0], [0, 4]], p: { freq: 1e3, vpp: 5, duty: 0.3 } };
  assert.match(valueText(vf), /1[\s⁠]*kHz · 30 %$/);
  assert.match(valueOf(vf), /1[\s⁠]*kHz · 30 %$/);
  const sine = { ...vf, variant: 'sine', p: { ...vf.p, wave: 'sine' } };
  assert.ok(!/%/.test(valueText(sine)) && !/%/.test(valueOf(sine)), 'a sine generator shows no duty');
  assert.match(valueOf({ type: 'ifunc', variant: 'square', p: { duty: 0.4 } }), /· 40 %$/);
});

test('the engines\' duty readouts show in %, named by their pin', () => {
  assert.deepEqual(readoutLabel('pwmgen', 'duty'), { label: 'Duty cycle', pct: true });
  assert.deepEqual(readoutLabel('pwmgen', 'out_duty'), { label: 'Duty cycle out', pct: true });
  assert.deepEqual(readoutLabel('ctrl', 'out0_duty'), { label: 'Duty cycle out0', pct: true });
  assert.deepEqual(readoutLabel('mcu', 'PB1_duty'), { label: 'Duty cycle PB1', pct: true });
  assert.deepEqual(readoutLabel('gatedrv', 'out_period'), { label: 'Period out', unit: 's' });
  assert.equal(D.dutyText(0.4251), '42.5 %');
});
