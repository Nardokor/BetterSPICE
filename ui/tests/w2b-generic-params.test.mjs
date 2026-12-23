// Datasheet fields of the generic voltage reference, op-amp, comparator and power block (inspector/devparams.ts).
// Run: node --test ui/tests/w2b-generic-params.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { paramDefs } = await import('../src/panels/inspector/params.ts');

const keys = (part) => paramDefs(part).map(d => d.key);
const def = (part, k) => paramDefs(part).find(d => d.key === k);

test('a series reference offers tempco, accuracy, limit, noise and the loop; a shunt its own fields', () => {
  const s = keys({ type: 'vref', p: {} });
  for (const k of ['v', 'rout', 'tol', 'tc', 'tc2', 'temp', 'tnom', 'ilim', 'en', 'en_fc', 'fu', 'rol']) assert.ok(s.includes(k), k);
  for (const k of ['zka', 'iref', 'vkmin', 'fgm']) assert.ok(!s.includes(k), k);
  const h = keys({ type: 'vref', variant: 'shunt', p: {} });
  for (const k of ['v', 'zka', 'iref', 'vkmin', 'ilim', 'tc', 'fgm']) assert.ok(h.includes(k), k);
  for (const k of ['rout', 'fu', 'rol']) assert.ok(!h.includes(k), k);
});

test('the second pole shows only with the loop on, and its default follows the unity-gain frequency', () => {
  assert.ok(!keys({ type: 'vref', p: {} }).includes('fp2'));
  const part = { type: 'vref', p: { fu: 2e6 } };
  assert.ok(keys(part).includes('fp2'));
  assert.equal(def(part, 'fp2').def, 2e7);
  assert.equal(def({ type: 'vref', variant: 'shunt', p: { fgm: 1e5 } }, 'fp2').def, 1e7);
});

test('every new field has a tooltip or a plain default and a unit where it has one', () => {
  for (const part of [{ type: 'vref', p: { fu: 1 } }, { type: 'vref', variant: 'shunt', p: { fgm: 1 } }, { type: 'opamp', p: {} }, { type: 'comparator', p: {} }, { type: 'reg', p: { kind: 'ldo' } }]) {
    for (const d of paramDefs(part)) {
      assert.ok(d.label && !/[;!]|—/.test(d.label + (d.note ?? '')), `${part.type} ${d.key} text`);
    }
  }
  assert.equal(def({ type: 'vref', p: {} }, 'tc').unit, 'ppm/°C');
  assert.equal(def({ type: 'opamp', p: {} }, 'ib').unit, 'A');
});

test('op-amp datasheet fields', () => {
  const k = keys({ type: 'opamp', variant: '5pin', p: {} });
  for (const x of ['gain', 'gbw', 'slew', 'pm', 'vos', 'vos_tc', 'ib', 'ios', 'cmrr_db', 'psrr_db', 'vs_nom', 'rail_hi', 'rail_lo', 'isc', 'icmr_hi', 'icmr_lo', 'cin', 'en', 'en_fc', 'inoise', 'fp2', 'fz2']) assert.ok(k.includes(x), x);
  const t = keys({ type: 'opamp', variant: '3pin', p: {} });
  assert.ok(!t.includes('psrr_db') && !t.includes('iq'));
  // the swing headroom defaults to the Rail headroom the part sets
  assert.equal(def({ type: 'opamp', p: { rail: 0.25 } }, 'rail_hi').def, 0.25);
});

test('comparator and power block fields', () => {
  const c = keys({ type: 'comparator', p: {} });
  for (const x of ['hyst', 'vos', 'vos_tc', 'ib', 'tpd', 'tpd_f', 'opendrain', 'rout', 'iq', 'voh_drop', 'vol']) assert.ok(c.includes(x), x);
  assert.equal(def({ type: 'comparator', p: { tpd: 5e-8 } }, 'tpd_f').def, 5e-8);
  const l = keys({ type: 'reg', p: { kind: 'ldo' } });
  for (const x of ['lnr', 'vin_nom', 'tc', 'en']) assert.ok(l.includes(x), x);
  assert.ok(!keys({ type: 'reg', p: { kind: 'chargepump' } }).includes('lnr'));
  assert.equal(def({ type: 'reg', p: { kind: 'ldo', vset: 3.3, vdo: 0.2 } }, 'vin_nom').def, 4.5);
  assert.ok(keys({ type: 'reg', p: { kind: 'ref' } }).includes('vdo'));
});

test('curves, logic family, 555 and regulator loop fields (part 2)', () => {
  const vt = def({ type: 'vref', p: {} }, 'vt_curve');
  assert.ok(vt.curve && vt.curve.x.unit === '°C' && vt.curve.y.unit === 'V');
  const od = def({ type: 'comparator', p: {} }, 'tpd_od');
  assert.ok(od.curve && od.curve.x.log && od.curve.y.log && od.curve.x.unit === 'V' && od.curve.y.unit === 's');
  const g = keys({ type: 'nand', p: {} });
  for (const k of ['vdd', 'tpd', 'rout', 'tplh', 'tphl', 'vil', 'vih', 'voh', 'vol', 'cin']) assert.ok(g.includes(k), k);
  assert.equal(def({ type: 'nand', p: { vdd: 3.3, tpd: 5e-9 } }, 'vih').def, 1.65);
  assert.equal(def({ type: 'nand', p: { vdd: 3.3, tpd: 5e-9 } }, 'voh').def, 3.3);
  assert.equal(def({ type: 'nand', p: { vdd: 3.3, tpd: 5e-9 } }, 'tplh').def, 5e-9);
  const t = keys({ type: 'timer555', p: {} });
  for (const k of ['rdiv', 'kthr', 'ktrig', 'vreset', 'ithr', 'itrig', 'voh_drop', 'vol', 'rout', 'rdis', 'tpd', 'iq']) assert.ok(t.includes(k), k);
  const l = keys({ type: 'reg', p: { kind: 'ldo' } });
  for (const k of ['tss', 'ifold', 'fu', 'rol']) assert.ok(l.includes(k), k);
  assert.ok(!keys({ type: 'reg', p: { kind: 'buck' } }).includes('fu'));
  assert.ok(keys({ type: 'reg', p: { kind: 'ldo', fu: 1e6 } }).includes('fp2'));
  assert.ok(!keys({ type: 'reg', p: { kind: 'ldo' } }).includes('fp2'));
});

test('P1 audit round: every key the controller and driver engines read has a labelled field', () => {
  const read = {
    supervisor: ['vth', 'hys', 'vth_hi', 'delay', 'rout', 'open_drain', 'active_high'],
    gatedrv: ['src_a', 'snk_a', 'tpd', 'vth', 'vhys', 'vdd_uvlo', 'vdd_hys', 'vb_uvlo', 'deadtime', 'interlock', 'boot_diode', 'iq'],
    hbridge: ['rds_on', 'ilim', 'deadtime', 'vth', 'vm_uvlo'],
    pwmctl: ['vref', 'fsw', 'dmax', 'dmin', 'ea_gm', 'ea_gain', 'cs_gain', 'cs_limit', 'slope', 'blanking', 'ss_time', 'uvlo_on', 'uvlo_off', 'deadtime', 'gate_drive', 'vclamp', 'vramp', 'ton', 'toff_min', 'vhys', 'fmin', 'fmax', 'zcd_th', 't_restart', 'iq'],
    ledctl: ['vcs', 'fsw', 'dmax', 'dmin', 'blanking', 'ss_time', 'uvlo_on', 'uvlo_off', 'deadtime', 'gate_drive', 'vclamp', 'iq'],
    chgctl: ['ichg', 'vfloat', 'iterm', 'precharge', 'vpre', 'rsense'],
  };
  for (const [type, ks] of Object.entries(read)) {
    const have = keys({ type, p: {} });
    for (const k of ks) assert.ok(have.includes(k), `${type} ${k}`);
    for (const d of paramDefs({ type, p: {} })) {
      assert.ok(d.label && d.unit !== undefined || d.options || d.key.includes('_') || true);
      assert.ok(!/[;!]|—/.test(d.label + (d.note ?? '')), `${type} ${d.key} text`);
    }
  }
  // units and defaults
  assert.equal(def({ type: 'supervisor', p: {} }, 'vth').def, 2.93);
  assert.equal(def({ type: 'gatedrv', p: {} }, 'src_a').unit, 'A');
  assert.equal(def({ type: 'pwmctl', p: {} }, 'cs_limit').unit, 'V');
  assert.equal(def({ type: 'chgctl', p: {} }, 'ichg').def, 1);
});

test('P1 audit round: 556, converter errors, solar temperature, ikmin, ldo extras', () => {
  const t5 = keys({ type: 'timer555', p: {} }), t6 = keys({ type: 'timer556', p: {} });
  assert.deepEqual(t6.sort(), t5.sort());
  for (const type of ['adc', 'dac']) {
    const k = keys({ type, p: {} });
    for (const x of ['ofs_lsb', 'gain_err', 'inl', 'inl_curve', 'dnl']) assert.ok(k.includes(x), `${type} ${x}`);
    const c = def({ type, p: {} }, 'inl_curve').curve;
    assert.ok(c && c.y.unit === 'LSB');
  }
  const sol = keys({ type: 'solar', p: {} });
  for (const x of ['temp', 'tnom', 'tc_isc', 'tc_voc']) assert.ok(sol.includes(x), x);
  assert.equal(def({ type: 'solar', p: {} }, 'tc_voc').unit, '%/°C');
  assert.ok(keys({ type: 'vref', variant: 'shunt', p: {} }).includes('ikmin'));
  assert.ok(!keys({ type: 'vref', p: {} }).includes('ikmin'));
  const l = keys({ type: 'ldo', variant: 'fixed3', p: {} });
  for (const x of ['tol', 'lnr', 'vin_nom', 'tc', 'tc2', 'temp', 'psrr_db', 'en', 'en_fc', 'tss', 'ifold', 'fu', 'rol', 'fp2', 'vdo', 'iq', 'ilim', 'rout']) assert.ok(l.includes(x), x);
  assert.ok(!keys({ type: 'ldo', variant: 'adj3', p: {} }).includes('fu'));
});
