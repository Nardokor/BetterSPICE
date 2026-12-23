// Physical quantities as signals (1.0.0): a quantity probe ("kind": "q", `part`, `q`) reads a part's readout (a motor's
// speed, a relay's state, a thermistor's temperature) in the live view and is the engine series `@part[q]` in Simulate;
// its unit is the engine's (crates/bs-engine/src/readouts.rs `unit`); a file saved before 1.0.0 opens with its probes as
// they were.
//
// Item 3.7: the engine-vs-Inspector unit comparison used to parse `readouts.rs` with a regex. It is now a behaviour test
// in `crates/bs-engine/tests/it/ui_readout_units.rs`: it calls the engine's `readouts::unit` for every type/key the
// Inspector's table names and for every readout a real live part reports. What stays here is what only the UI can show:
// the probe reads the frame's readout, the engine series name, the probe op, and the Inspector's own unit lookup (the
// type-specific table), which no engine function can replace.
// Run: node --test ui/tests/physical-signals.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const P = await vite.ssrLoadModule('/src/engine/probe.ts');
const R = await vite.ssrLoadModule('/src/panels/inspector/ext-readouts.ts');
const T = await vite.ssrLoadModule('/src/panels/analysis/tranCore.ts');
const PS = await vite.ssrLoadModule('/src/panels/analysis/probeSignals.ts');

const motor = () => ({ bsc: 1, name: 'm', sim: {}, parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 12 } },
  { id: 'M1', type: 'dcmotor', pins: [[8, 0], [8, 4]], p: {} },
  { id: 'G1', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 0, 8, 0], [0, 4, 8, 4]], labels: [],
  probes: [{ label: 'rpm M1', kind: 'q', part: 'M1', q: 'rpm', value: true }, { label: 'I M1', kind: 'i', part: 'M1' }] });

test('a quantity probe reads the part readout of the frame, in its unit', () => {
  const d = D.normalizeDoc(motor());
  const q = d.probes[0];
  assert.equal(q.kind, 'q');
  const f = { t: 0, nodeV: [0, 12], pinI: [[-0.05, 0.05], [0.05, -0.05], [0]], netOfPoint: new Map(), extra: { M1: { rpm: 2987.5, angle: 720 } } };
  assert.equal(P.probeValue(q, f, d), 2987.5);
  assert.equal(P.probeUnit(q, d), 'rpm');
  assert.equal(P.probeUnit({ label: 'a', kind: 'q', part: 'M1', q: 'angle' }, d), '°');
  assert.equal(P.probeUnit(d.probes[1], d), 'A');
  // a readout the frame does not have, a bypassed part: no number
  assert.ok(Number.isNaN(P.probeValue({ label: 'x', kind: 'q', part: 'M1', q: 'nope' }, f, d)));
  const by = { ...d, parts: d.parts.map(p => (p.id === 'M1' ? { ...p, bypass: 'open' } : p)) };
  assert.ok(Number.isNaN(P.probeValue(q, f, by)));
  assert.equal(P.probeBypass(q, by), 'open');
});

test('Simulate reads a quantity probe from the engine series @part[q]', () => {
  const d = D.normalizeDoc(motor());
  assert.deepEqual(T.probeSeries(d.probes[0], d, null), { a: '@M1[rpm]', b: null });
  assert.deepEqual(T.requestNames(d.probes, d, null), ['@M1[rpm]', 'I(M1)']);
  const col = new Float64Array([0, 1500, 3000]);
  const v = T.probeFromSeries(d.probes[0], d, null, n => (n === '@M1[rpm]' ? col : null), 3);
  assert.deepEqual(Array.from(v), [0, 1500, 3000]);
  // a probe of a part that is gone resolves to nothing (the run lists it as missing)
  assert.deepEqual(T.probeSeries({ label: 'x', kind: 'q', part: 'M9', q: 'rpm' }, d, null), { a: null, b: null });
  // "All signals": the engine signal is that probe's trace
  const s = { name: 'rpm M1', unit: 'rpm', values: col };
  const m = PS.probeSignalMap([{ name: 'V(N@0,0)', unit: 'V', values: new Float64Array(3) }, { name: '@M1[rpm]', unit: 'rpm', values: col }], [{ s, kind: 'Q' }]);
  assert.equal(m.get('@M1[rpm]'), s);
});

test('the probe op makes a quantity probe, named after the key and the part, its value shown', () => {
  const d = D.normalizeDoc(motor());
  const r = D.applyOp(d, { op: 'probe', probe: { kind: 'q', part: 'M1', q: 'angle' } });
  const p = r.doc.probes.at(-1);
  assert.equal(p.label, 'angle M1');
  assert.equal(p.kind, 'q');
  assert.equal(p.q, 'angle');
  assert.equal(p.value, true);
  assert.equal(p.at, undefined);
  const r2 = D.applyOp(r.doc, { op: 'probe', probe: { kind: 'q', part: 'M1', q: 'angle', value: false } });
  assert.equal(r2.doc.probes.at(-1).label, 'angle M1 2');
  assert.equal(r2.doc.probes.at(-1).value, undefined);
  assert.throws(() => D.applyOp(d, { op: 'probe', probe: { kind: 'q', part: 'M9', q: 'rpm' } }), /needs "part"/);
  assert.throws(() => D.applyOp(d, { op: 'probe', probe: { kind: 'q', part: 'M1' } }), /needs "q"/);
  // renaming the part takes its quantity probes along, deleting it removes them
  const ren = D.applyOp(r.doc, { op: 'set', id: 'M1', key: 'id', value: 'M7' });
  assert.ok(ren.doc.probes.filter(x => x.kind === 'q').every(x => x.part === 'M7'));
  const del = D.applyOp(r.doc, { op: 'del', ids: ['M1'] });
  assert.equal(del.doc.probes.filter(x => x.kind === 'q').length, 0);
});

test('saved and opened again: the quantity probe stays as it was', () => {
  const d = D.normalizeDoc(motor());
  const again = D.normalizeDoc(JSON.parse(JSON.stringify(d)));
  assert.deepEqual(again.probes, d.probes);
  // a "q" probe without its key cannot read anything: it opens as the part's current probe, as before 1.0.0
  const half = D.normalizeDoc({ ...motor(), probes: [{ label: 'x', kind: 'q', part: 'M1' }] });
  assert.equal(half.probes[0].kind, 'i');
});

test('files saved before 1.0.0 open with their probes unchanged (tests/compat)', () => {
  const dir = path.join(here, '..', '..', 'tests', 'compat', 'files');
  const files = fs.readdirSync(dir).filter(f => f.endsWith('.bsc'));
  assert.ok(files.length >= 40);
  let probes = 0;
  for (const f of files) {
    const raw = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    const doc = D.normalizeDoc(JSON.parse(JSON.stringify(raw)));
    for (const [k, p] of (raw.probes ?? []).entries()) {
      probes++;
      assert.notEqual(doc.probes[k].kind, 'q', `${f} ${p.label}`);
      // the kind is what the pre-1.0.0 rule gives: kept when v / vd / i, else from its fields
      const want = p.kind === 'v' || p.kind === 'vd' || p.kind === 'i' ? p.kind : p.part && !p.at ? 'i' : p.at && p.ref ? 'vd' : 'v';
      assert.equal(doc.probes[k].kind, want, `${f} ${p.label}`);
      assert.equal(doc.probes[k].label, p.label);
    }
  }
  assert.ok(probes > 50, `${probes} probes`);
});

// The engine side of the unit table is in crates/bs-engine/tests/it/ui_readout_units.rs; here is what only this module
// can show: the Inspector's own lookup, its type-specific entries and the automatic probe name.
test('the Inspector\'s unit for a readout is the type\'s own entry, else the generic one', () => {
  // the type-specific keys (BY_TYPE): the same key has a different unit for another type
  assert.equal(R.readoutUnit('lamp', 'T'), 'K');
  assert.equal(R.readoutUnit('ntc', 'T'), '°C');
  assert.equal(R.readoutUnit('hall', 'b'), 'mT');
  assert.equal(R.readoutUnit('solar', 'g'), 'W/m²');
  assert.equal(R.readoutUnit('solenoid', 'x'), 'mm');
  assert.equal(R.readoutUnit('xfmr_wdg', 'Flux'), 'Wb');
  assert.equal(R.readoutUnit('xfmr_wdg', 'B'), 'T');
  assert.equal(R.readoutUnit('xfmr_wdg', 'Lm'), 'H');
  assert.equal(R.readoutUnit('display', 'r'), '', 'a display channel is a number 0-255');
  assert.equal(R.readoutUnit('charger', 'state'), '');
  // the generic table
  assert.equal(R.readoutUnit('dcmotor', 'rpm'), 'rpm');
  assert.equal(R.readoutUnit('dcmotor', 'torque'), 'N·m');
  assert.equal(R.readoutUnit('stepper', 'angle'), '°');
  assert.equal(R.readoutUnit('fuse', 'i2t_arc'), 'A²s');
  // the shapes: a PWM output's period is seconds, its duty a percentage; a register address is a label without a unit
  assert.equal(R.readoutUnit('pwmgen', 'out_period'), 's');
  assert.equal(R.readoutUnit('pwmgen', 'out_duty'), '');
  assert.equal(R.readoutUnit('chip', 'reg_1f'), '');
  assert.equal(R.readoutLabel('chip', 'reg_1f').label, 'Register 0x1F');
  // a key the table does not name keeps its raw name and no unit
  assert.equal(R.readoutUnit('dcmotor', 'nope'), '');
  assert.equal(R.readoutLabel('dcmotor', 'nope'), undefined);
  assert.equal(R.qtyProbeLabel('M1', 'rpm'), 'rpm M1');
  assert.equal(R.qtyProbeLabel('TH1', 'T'), 'T TH1');
  // the physical quantities the type menu offers are all keys of the table
  for (const [type, keys] of Object.entries(R.PHYSICAL)) {
    for (const k of keys) assert.ok(R.readoutLabel(type, k), `${type}/${k} is not in the Inspector's table`);
  }
});
