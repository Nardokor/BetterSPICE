// Device table from docs/DEVICES.md: parameters with types and defaults (source for docs/schema/bsc.schema.json,
// tools/validate-examples/gen-schema.mjs).
//
// Geometry comes from the editor's pin table (ui/src/editor/symbols/pins.ts, documented in docs/SYMBOLS.md) via
// editor-pins.mjs: two-pin parts may have any orthogonal length >= 2; every other part must match the table's offsets
// in one of the 8 orientations.

import { PINS, pinOffsets, editorPinNames, icBox, bodyExtents } from './editor-pins.mjs';

const BODIES = bodyExtents();

const N = 'number', S = 'string', B = 'bool', A = 'array';

export const DEVICES = {
  // ---------------------------------------------------------------- passive and sources
  res: { pins: ['a', 'b'], two: true, p: { r: [N, 1000] } },
  cap: { pins: ['a', 'b'], two: true, p: { c: [N, 1e-6], ic: [N, null], esr: [N, 0] } },
  ind: { pins: ['a', 'b'], two: true, p: { l: [N, 1e-3], ic: [N, null], dcr: [N, 0] } },
  pot: { pins: ['a', 'b', 'wiper'], p: { r: [N, 10000], pos: [N, 0.5] } },
  xfmr: { pins: ['p1', 'p2', 's1', 's2'], p: { lp: [N, 1e-3], ratio: [N, 1], k: [N, 0.999] } },
  // windings and taps make the pins (ui/src/editor/xfmr.ts, docs/TRANSFORMER.md)
  xfmr_wdg: { pins: null, ext: true, variants: [], anyVariant: true, p: { windings: [A, null], core: [S, null], lp: [N, null], k: [N, null], al: [N, null], ae: [N, null], le: [N, null], mur: [N, null], lg: [N, null], fringe: [N, null], sat: [N, null], bsat: [N, null], lsat: [N, null], knee: [N, null], rc: [N, null], pv: [N, null], pv_f: [N, null], pv_b: [N, null], temp: [N, null], calc_mode: [S, null], calc_v: [N, null], calc_f: [N, null], calc_d: [N, null], calc_i: [N, null] } },
  switch: { pins: ['a', 'b'], two: true, p: { closed: [B, 1], ron: [N, 0.01], roff: [N, 1e9] } },
  vswitch: { pins: ['a', 'b', 'c+', 'c-'], p: { von: [N, 1], voff: [N, 0], ron: [N, 0.01], roff: [N, 1e9] } },
  fuse: { pins: ['a', 'b'], two: true, p: { r: [N, 0.01], itrip: [N, 1] } },
  vdc: { pins: ['+', '-'], two: true, p: { v: [N, 5] } },
  vsin: { pins: ['+', '-'], two: true, p: { amp: [N, 5], freq: [N, 50], offset: [N, 0], phase: [N, 0] } },
  vpulse: { pins: ['+', '-'], two: true, p: { v1: [N, 0], v2: [N, 5], delay: [N, 0], rise: [N, 1e-9], fall: [N, 1e-9], width: [N, 5e-6], period: [N, 1e-5] } },
  vpwl: { pins: ['+', '-'], two: true, p: { points: [A, [[0, 0]]], td: [N, 0], r: [N, null] } },
  idc: { pins: ['+', '-'], two: true, p: { i: [N, 1e-3] } },
  isin: { pins: ['+', '-'], two: true, p: { amp: [N, 1e-3], freq: [N, 50], offset: [N, 0] } },
  vcvs: { pins: ['+', '-', 'c+', 'c-'], p: { gain: [N, 1] } },
  vccs: { pins: ['+', '-', 'c+', 'c-'], p: { gm: [N, 1e-3] } },
  ccvs: { pins: ['+', '-', 's+', 's-'], p: { rt: [N, 1000] } },
  cccs: { pins: ['+', '-', 's+', 's-'], p: { gain: [N, 1] } },
  gnd: { pins: ['a'], variants: ['iso'], p: { net: [S, ''], r_iso: [N, 1e9], c_iso: [N, 1e-11] } },
  battery: { pins: ['+', '-'], two: true, p: { v: [N, 3.7], r: [N, 0.05], capacity_ah: [N, 2] } },

  // ---------------------------------------------------------------- semiconductors
  diode: { pins: ['anode', 'cathode'], two: true, variants: ['rectifier', 'signal', 'schottky', 'zener', 'tvs', 'varactor'],
    p: { is: [N, 1e-14], n: [N, 1], rs: [N, 0], bv: [N, Infinity], ibv: [N, 1e-3], cj0: [N, 0], tt: [N, 0], kf: [N, 0], af: [N, 1] } },
  led: { pins: ['anode', 'cathode'], two: true, p: { is: [N, 1e-18], n: [N, 1.9], rs: [N, 2], color: [S, 'red'] } },
  npn: { pins: ['c', 'b', 'e'], variants: ['darlington'], p: { is: [N, 1e-14], bf: [N, 100], br: [N, 1], vaf: [N, Infinity], rb: [N, 0], rc: [N, 0], re: [N, 0], cje: [N, 0], cjc: [N, 0], kf: [N, 0], af: [N, 1] } },
  pnp: { pins: ['c', 'b', 'e'], variants: ['darlington'], p: { is: [N, 1e-14], bf: [N, 100], br: [N, 1], vaf: [N, Infinity], rb: [N, 0], rc: [N, 0], re: [N, 0], cje: [N, 0], cjc: [N, 0], kf: [N, 0], af: [N, 1] } },
  nmos: { pins: ['d', 'g', 's'], pins4: ['d', 'g', 's', 'b'], variants: ['enh', 'dep', '4pin', 'power', 'gan', 'sic'],
    p: { vto: [N, 2], kp: [N, 0.1], lambda: [N, 0.01], bodyDiode: [B, 0], cgs: [N, 0], cgd: [N, 0], cgdmin: [N, 0], cgdmax: [N, 0], a: [N, 1], rg: [N, 0], rds_on: [N, null], kf: [N, 0], af: [N, 1], nlev: [N, 2], gdsnoi: [N, 1] } },
  pmos: { pins: ['d', 'g', 's'], pins4: ['d', 'g', 's', 'b'], variants: ['enh', 'dep', '4pin', 'power', 'gan', 'sic'],
    p: { vto: [N, -2], kp: [N, 0.1], lambda: [N, 0.01], bodyDiode: [B, 0], cgs: [N, 0], cgd: [N, 0], cgdmin: [N, 0], cgdmax: [N, 0], a: [N, 1], rg: [N, 0], rds_on: [N, null], kf: [N, 0], af: [N, 1], nlev: [N, 2], gdsnoi: [N, 1] } },
  njf: { pins: ['d', 'g', 's'], p: { vto: [N, -2], beta: [N, 1e-3], lambda: [N, 0] } },
  pjf: { pins: ['d', 'g', 's'], p: { vto: [N, 2], beta: [N, 1e-3], lambda: [N, 0] } },
  igbt: { pins: ['c', 'g', 'e'], p: { vth: [N, 5], kp: [N, 1], vce_sat: [N, 1.5] } },

  // ---------------------------------------------------------------- analog ICs
  opamp: { pins: ['in+', 'in-', 'out', 'v+', 'v-'], variants: ['3pin', '5pin', '8pin', 'sd'],
    p: { gain: [N, 1e5], gbw: [N, 1e6], slew: [N, 1e6], vos: [N, 0], rail: [N, 0], iq: [N, 1e-3], rout: [N, 50] } },
  comparator: { pins: ['in+', 'in-', 'out', 'v+', 'v-'],
    p: { hyst: [N, 0], tpd: [N, 1e-7], opendrain: [B, 0] } },
  vref: { pins: ['out', 'gnd'], variants: ['shunt'], p: { v: [N, 2.5], rout: [N, 0.1] } },
  timer555: { pins: ['gnd', 'trig', 'out', 'reset', 'ctrl', 'thr', 'dis', 'vcc'], p: {} },

  // ---------------------------------------------------------------- power blocks
  reg: { pins: ['in', 'out', 'gnd'],
    p: { kind: [S, 'ldo'], vset: [N, 5], vdo: [N, 0.3], rout: [N, 0.05], iq: [N, 1e-3], ilim: [N, 1], psrr_db: [N, 60], noise_vrms: [N, 0],
      eff: [N, 0.9], fsw: [N, 5e5], ripple: [N, 0.02], tau: [N, 2e-5], mode: [N, -1] },
    kinds: ['ldo', 'buck', 'boost', 'buckboost', 'chargepump', 'iso', 'ref'] },

  // ---------------------------------------------------------------- digital
  not: { pins: ['in', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  and: { pins: ['in1', 'in2', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  or: { pins: ['in1', 'in2', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  nand: { pins: ['in1', 'in2', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  nor: { pins: ['in1', 'in2', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  xor: { pins: ['in1', 'in2', 'out'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  dff: { pins: ['d', 'clk', 'q', 'qn'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  jkff: { pins: ['j', 'clk', 'k', 'set', 'rst', 'q', 'qn'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  tff: { pins: ['t', 'clk', 'set', 'rst', 'q', 'qn'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  dlatch: { pins: ['d', 'en', 'q', 'qn'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  srlatch: { pins: ['s', 'r', 'q', 'qn'], p: { vdd: [N, 5], tpd: [N, 1e-8] } },
  counter4: { pins: ['clk', 'q0', 'q1', 'q2', 'q3'], p: { vdd: [N, 5] } },

  // ---------------------------------------------------------------- mixed-signal control
  pwmgen: { pins: ['ctrl', 'out', 'gnd'],
    p: { freq: [N, 1e5], vramp_lo: [N, 0], vramp_hi: [N, 1], vhi: [N, 5], rout: [N, 10], tr: [N, 1e-8] } },
  ctrl: { pins: null,
    p: { inputs: [N, 2], outputs: [N, 2], fs: [N, 1e5], bits: [N, 12], vref: [N, 3.3], vhi: [N, 3.3], rout: [N, 50], tr: [N, 1e-8], code: [S, ''] } },
};


/** Pin names for a part (depends on variant / params), from the editor pin table, ASCII-normalised and lower case. */
export function pinNames(part) {
  if (!DEVICES[part.type] || !PINS[part.type]) return null;
  return editorPinNames(part.type, part.variant, part.p || {}).map(n => n.replace(/−/g, '-').toLowerCase());
}

export function ctrlCounts(part) {
  const p = part.p || {};
  return { inputs: p.inputs ?? 2, outputs: p.outputs ?? 2 };
}

/** Canonical geometry {pins, body} (editor pin table, body extents from docs/SYMBOLS.md) or {two: true}. */
export function geometry(part) {
  const d = PINS[part.type];
  if (!d || !DEVICES[part.type]) return null;
  if (d.kind === 'two') return { two: true };
  const pins = pinOffsets(part.type, part.variant, part.p || {});
  const ys = d.kind === 'gen' ? pins.map(q => q[1]) : [];
  const body = d.kind === 'gen' ? [-2, Math.min(...ys) - 0.6, 2, Math.max(...ys) + 0.6]
    : d.kind === 'ic' ? icBox(part.type, part.variant, part.p || {})
    : (BODIES[part.type + ':' + part.variant] || BODIES[part.type] || [-1, -1, 1, 1]);
  return { pins, body };
}

/** The 8 orientation transforms: [a, b, c, d] maps (x, y) -> (a x + b y, c x + d y). */
export const ORIENT = [
  [1, 0, 0, 1], [0, -1, 1, 0], [-1, 0, 0, -1], [0, 1, -1, 0],
  [-1, 0, 0, 1], [0, 1, 1, 0], [1, 0, 0, -1], [0, -1, -1, 0],
];
export const tf = (m, [x, y]) => [m[0] * x + m[1] * y, m[2] * x + m[3] * y];

// ---------------------------------------------------------------- extended types (docs/DEVICES_EXT.md)
// Every type the editor pin table knows (ui/src/editor/symbols/ext-pins.ts) but DEVICES above does not gets a
// generated entry: variants from the pin table and EXT_BASE, parameters parsed from DEVICES_EXT.md (A-section
// param tables and the B-section "params (default, tier)" column) plus EXT_BASE defaults. Unknown params stay
// warnings, as for the base types; `bspice validate` is the authority for ranges.
import { readFileSync as __rf } from 'node:fs';
import { join as __join, dirname as __dirname } from 'node:path';
import { fileURLToPath as __f2p } from 'node:url';
import { EXT_BASE } from './editor-pins.mjs';

function extParams() {
  const md = __rf(__join(__dirname(__f2p(import.meta.url)), '..', '..', '..', 'docs', 'DEVICES_EXT.md'), 'utf8');
  const out = {};
  const put = (type, k, def) => {
    out[type] ??= {};
    const d = String(def ?? '').trim();
    const ty = /^[-+]?[\d.]+(e[-+]?\d+)?\b/i.test(d) || /^(inf|–|-)$/.test(d) ? N : /^`|^"/.test(d) ? S : N;
    out[type][k] ??= [ty, null];
  };
  let cur = null;
  for (const line of md.split(/\r?\n/)) {
    const h = /^##+ .*?`([a-z0-9_]+)`/.exec(line);
    if (h) { cur = h[1]; continue; }
    if (/^##? /.test(line)) { cur = null; continue; }
    if (!line.startsWith('|')) continue;
    const cells = line.replace(/\\\|/g, '\u0001').split('|').slice(1, -1).map(s => s.trim()); // escaped pipes stay inside a cell
    // B-section row: | `type` (...) | variants | pins | params | ...
    const t = /^`([a-z0-9_]+)`/.exec(cells[0] || '');
    if (t && cells.length >= 5 && (cells[3] || '').includes('`') && /\(/.test(cells[3] || '')) {
      const re = /`([a-z_][a-z0-9_]*)` \(([^,)]*)/gi;
      let m;
      while ((m = re.exec(cells[3]))) put(t[1], m[1], m[2]);
      continue;
    }
    // A-section param table row: | `name`[, `name2`] | default | unit | tier | meaning |
    if (cur && t && cells.length >= 4) {
      for (const m of cells[0].matchAll(/`([a-z_][a-z0-9_]*)`/gi)) put(cur, m[1], cells[1]);
    }
  }
  return out;
}

{
  const parsed = extParams();
  for (const [type, d] of Object.entries(PINS)) {
    if (DEVICES[type]) continue;
    const base = EXT_BASE[type] || {};
    const variants = new Set();
    if (d.kind === 'fixed') for (const v of Object.keys(d.variants)) if (v !== '*') variants.add(v);
    for (const v of base.variants || []) variants.add(v.id);
    const p = { ...(parsed[type] || {}) };
    for (const [k, v] of Object.entries(base.params || {})) p[k] = [typeof v === 'string' ? S : Array.isArray(v) ? A : N, v];
    DEVICES[type] = { pins: null, two: d.kind === 'two', ext: true, variants: [...variants], p, anyVariant: d.kind === 'ic' && !variants.size };
  }
}

// Vendor subcircuit parts (DEVICES.md `subckt` row): the model, its library file and pin map.
if (DEVICES.subckt) for (const k of ['title', 'model', 'lib', 'libSource', 'modelId', 'pinout']) DEVICES.subckt.p[k] ??= [S, null];
if (DEVICES.subckt) DEVICES.subckt.p.pinmap ??= [A, null];
// xfmr_multi winding resistances and the bias-winding ratio (crates/bs-engine/src/devices/ext/analog.rs knows them)
if (DEVICES.xfmr_multi) for (const k of ['ratio_aux', 'rp', 'rs', 'n']) DEVICES.xfmr_multi.p[k] ??= [N, null];

// The loss model (crates/bs-engine/src/devices/loss.rs), the IGBT's freewheel diode and the thermal resistance it heats by.
for (const [t, keys] of Object.entries({ nmos: 'lm_ron lm_eon lm_eoff lm_vf lm_err', pmos: 'lm_ron lm_eon lm_eoff lm_vf lm_err', igbt: 'lm_vce lm_eon lm_eoff lm_vf lm_err fwd', diode: 'lm_vf lm_err' })) {
  for (const k of ['loss_model', ...keys.split(' '), 'lm_rd', 'lm_itest', 'lm_vtest', 'rth_ja', 'tamb']) DEVICES[t].p[k] ??= [N, null];
}

// Mixed-signal building blocks (DEVICES.md "Mixed-signal building blocks"): parameter names read by the engine
// (crates/bs-engine/src/devices/blocks.rs, msig.rs, fsm.rs); coeffs / table / states / transitions take JSON values.
{
  const names = 'arch bits clk droop duty f0 fmax fmin fs hyst initial inputs interp invert kd ki kind kp kvco latch n osr out_max out_min outputs rout tacq tconv td tdelay tdis tpd tr tretry tsettle tss vhi voff von vref vset vth';
  for (const t of ['adc', 'dac', 'sh', 'vco', 'pfd', 'divider', 'pid', 'filter', 'fsm', 'lut', 'deadtime', 'softstart', 'uvlo', 'ocp']) {
    if (!DEVICES[t]) continue;
    for (const k of names.split(' ')) DEVICES[t].p[k] ??= [k === 'arch' || k === 'kind' || k === 'interp' || k === 'initial' ? S : N, null];
    for (const k of ['coeffs', 'table', 'states', 'transitions']) DEVICES[t].p[k] ??= ['any', null];
  }
}

// wireseg (DEVICES.md): length, size (mm2, awg or d), material and temperature. irrx `link` names the IR LED part it
// listens to (a part id, as the engine reads it), not a number.
if (DEVICES.wireseg) for (const [k, ty] of Object.entries({ len: N, mm2: N, awg: N, d: N, material: S, temp: N })) DEVICES.wireseg.p[k] ??= [ty, null];
for (const t of ['irrx', 'photodiode', 'phototr']) if (DEVICES[t]) DEVICES[t].p.link = [S, null]; // sensors::with_link (ldr has no link)
// Keys the engine reads that the DEVICES.md table rows do not list: vsin's waveform and modulation (sources.rs), the
// diode junction grading and capacitance, the BJT transit time, the LDO's soft start, foldback, enable and loop keys (ics.rs Reg).
{
  const more = { vsin: { wave: S, oc: N, fm: N, mdi: N, fs: N, delay: N, theta: N }, diode: { vj: N, m: N, cjo: N, tt: N },
    npn: { tf: N, tr: N }, pnp: { tf: N, tr: N },
    ldo: { tss: N, ifold: N, en: N, en_fc: N, fp2: N, fu: N, lnr: N, mult: N, rol: N, uvlo: N, vin_nom: N } };
  for (const [t, ks] of Object.entries(more)) if (DEVICES[t]) for (const [k, ty] of Object.entries(ks)) DEVICES[t].p[k] ??= [ty, null];
}
// Controllers and drivers: every key devices/ext/ctrl.rs and ctrl_pwm.rs read (DEVICES_EXT.md "Controllers and drivers").
{
  const CTRL = {
    supervisor: 'vth hys vth_hi delay rout open_drain active_high',
    gatedrv: 'src_a snk_a tpd tpd_off vth vhys vdd_uvlo vdd_hys vb_uvlo deadtime dt_min interlock boot_diode iq',
    hbridge: 'rds_on ilim deadtime vth vm_uvlo',
    pwmctl: 'vref fsw dmax dmin ea_gm ea_gain cs_gain cs_limit slope blanking ss_time uvlo_on uvlo_off deadtime gate_drive vclamp vramp ton toff_min vhys fmin fmax zcd_th t_restart ton_auto dt_lo fsw_v iq',
    ledctl: 'vcs fsw dmax dmin blanking ss_time uvlo_on uvlo_off deadtime gate_drive vclamp iq',
    chgctl: 'ichg vfloat iterm precharge vpre rsense',
  };
  for (const [t, keys] of Object.entries(CTRL)) if (DEVICES[t]) for (const k of keys.split(' ')) DEVICES[t].p[k] ??= [N, null];
}

// Base types refined by docs/DEVICES_EXT.md (extra variants and parameters).
{
  const add = (t, variants, params) => {
    const d = DEVICES[t];
    d.variants = [...new Set([...(d.variants || []), ...variants])];
    for (const [k, ty] of Object.entries(params)) d.p[k] ??= [ty, null];
  };
  add('fuse', ['veryfast', 'fast', 'slow', 'breaker', 'thermal', 'thermostat'], { irated: N, i2t: N, vrated: N, r_hot: N, roff: N, imag: N, t_open: N, t_close: N, link: S, blown: N });
  add('diode', ['tvs_bi'], {});
  add('gate', [], { vcc: N });
  add('battery', ['liion', 'lifepo4', 'nimh', 'alkaline', 'coin', 'leadacid'], { cells: N, soc: N, r_int: N });
  add('pot', ['lin', 'log', 'rlog', 'trimmer', 'slide', 'rheostat'], { r_end: N, pmax: N });
}

// Function-generator sources (DEVICES.md "vfunc" / "ifunc" / "vsquare" rows).
{
  const gen = { wave: S, freq: N, vpp: N, ipp: N, levels: S, duty: N, rise: N, fall: N, phase: N, delay: N, offset: N, vlo: N, vhi: N };
  for (const t of ['vfunc', 'ifunc', 'vsquare']) if (DEVICES[t]) for (const [k, ty] of Object.entries(gen)) DEVICES[t].p[k] ??= [ty, null];
}

// Parameters read by the engine that the documentation tables do not list per type.
{
  const more = { pwmctl: 'vref fsw ton ss_time uvlo_on uvlo_off sync slope fmin fmax dmax deadtime blanking', xfmr_multi: 'ratio2', loadsw: 't_flt', ledctl: 'vcs fsw', gatedrv: 'vdd_uvlo deadtime', buckic: 'ripple' };
  for (const [t, ks] of Object.entries(more)) if (DEVICES[t]) for (const k of ks.split(' ')) DEVICES[t].p[k] ??= [N, null];
  // curve tables of the common-mode choke (docs/COMMON_MODE_CHOKE.md)
  if (DEVICES.cmc) for (const k of ['zcm', 'zdm', 'lidc']) DEVICES.cmc.p[k] ??= [A, null];
}
