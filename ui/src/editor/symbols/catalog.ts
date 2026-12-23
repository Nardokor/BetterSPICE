// Part catalog: names, id prefixes, default parameters and variants for every type in docs/DEVICES.md.
// Pin layouts come from pins.ts (single source of truth, also the source of docs/SYMBOLS.md).
import type { Pt } from '../../engine/types';
import type { IcSpec } from './iclayout';
import { PINS, EXT_BASE, pinOffsets, pinNames as pinNamesOf } from './pins';
import { TEMPLATES, templateParams } from '../xfmr';

export interface VariantInfo { id: string; name: string }
export interface TypeInfo {
  type: string;
  name: string;
  prefix: string;
  /** editor family for built-in types; extension types carry a taxonomy id from docs/CATEGORIES.md (electromech, interface, opto, ...) */
  family: 'passive' | 'source' | 'semi' | 'analog' | 'power' | 'digital' | (string & {});
  /** Default parameters for a newly placed part. */
  params: Record<string, any>;
  /** parameters a variant starts with on top of `params` (physics that the variant name promises, e.g. a Zener's breakdown) */
  variantParams?: Record<string, Record<string, any>>;
  variants?: VariantInfo[];
  /** two-pin stretchable part: pins are free, body is centred between them */
  twoPin?: boolean;
  /** default pins (local grid units, pin order per DEVICES.md) for the given variant */
  pins: (variant?: string, params?: Record<string, any>) => Pt[];
  pinNames: (variant?: string, params?: Record<string, any>) => string[];
  /** Hotkey to place (single letter) */
  key?: string;
  /** IC-style box: pin table, drawn by the generic IC symbol generator */
  ic?: (variant?: string, params?: Record<string, any>) => IcSpec;
}

type Base = Omit<TypeInfo, 'type' | 'pins' | 'pinNames' | 'twoPin' | 'ic'>;

const MOS_VARIANTS: VariantInfo[] = [
  { id: 'enh', name: 'Enhancement' }, { id: 'dep', name: 'Depletion' }, { id: '4pin', name: '4-pin (bulk)' },
  { id: 'power', name: 'Power + body diode' }, { id: 'gan', name: 'GaN' }, { id: 'sic', name: 'SiC' },
];
// Gate and output capacitance a generic MOSFET is placed with (docs/DEVICES.md "Generic MOSFET defaults"). Written into
// the part, so circuits saved before keep their results. Small-signal parts run level 1 with fixed caps: Crss is taken
// at its mean over the drain swing, which gives the datasheet gate charge. Power, GaN and SiC parts run the ngspice
// VDMOS model (non-linear Crss, Coss from the body diode's junction, RG), fitted to one datasheet each.
/** 2N7000: Ciss 20 pF, Crss 4 pF at 25 V (Crss about 15 pF at 0 V) */
const MOS_SMALL_N = { cgs: 2e-11, cgd: 6e-12 };
/** BSS84: Ciss 73 pF, Crss 5 pF at 25 V, Qgs 0.2 nC, Qgd 0.3 nC */
const MOS_SMALL_P = { cgs: 5e-11, cgd: 1e-11 };
/** IRLZ44N (55 V, 47 A, logic level): Ciss 1700, Coss 400, Crss 150 pF at 25 V; Qg 48, Qgs 8.6, Qgd 25 nC max; 25 mΩ at 5 V */
const MOS_POWER_N = {
  vdmos: 1, vto: 1.5, kp: 20, lambda: 0.01, rd: 0.007, rs: 0.003, rg: 1.5,
  cgs: 1.55e-9, cgdmin: 4e-11, cgdmax: 2.9e-9, a: 0.4, is: 1e-12, cjo: 1.4e-9, vj: 0.8, m: 0.5, tt: 8e-9,
};
/** IRF5305 (−55 V, −31 A): Ciss 1200, Coss 520, Crss 250 pF at 25 V; Qg 63, Qgs 13, Qgd 29 nC max; 60 mΩ at −10 V */
const MOS_POWER_P = {
  vdmos: 1, vto: -3, kp: 8, lambda: 0.01, rd: 0.025, rs: 0.005, rg: 1.5,
  cgs: 9.5e-10, cgdmin: 6e-11, cgdmax: 2e-9, a: 0.15, is: 1e-12, cjo: 1.5e-9, vj: 0.8, m: 0.5, tt: 1e-8,
};
/** EPC2045 (100 V, 16 A GaN): Ciss 767, Coss 295, Crss 3 pF at 50 V; Qg 6, Qgs 1.9, Qgd 0.8 nC; RG 0.6 Ω; 7 mΩ at 5 V.
 *  No body diode: it conducts backwards through the channel (VSD 1.7 V), so the VDMOS diode is made negligible. */
const MOS_GAN_N = {
  vdmos: 1, vto: 1.4, kp: 32, mtriode: 2, rd: 0.001, rs: 0.0003, rg: 0.6,
  cgs: 7.6e-10, cgdmin: 1e-12, cgdmax: 2e-10, a: 0.63, is: 1e-28, n: 2, cjo: 8e-10, vj: 5, m: 0.38,
};
/** C3M0060065D (650 V, 37 A SiC): Ciss 1020, Coss 80, Crss 9 pF at 600 V; Qg 46, Qgs 14 nC; RG 3 Ω; 60 mΩ at 15 V;
 *  body diode 5 V */
const MOS_SIC_N = {
  vdmos: 1, vto: 2.3, kp: 0.5, mtriode: 4, rd: 0.012, rs: 0.005, rg: 3,
  cgs: 1.01e-9, cgdmin: 6e-12, cgdmax: 1.2e-9, a: 0.25, is: 1e-25, n: 3.2, cjo: 6e-10, vj: 3, m: 0.4, tt: 5e-9,
};
/** The level-1 preset of the power, GaN and SiC symbols before the VDMOS ones: what a level-1 model on those symbols (a
 *  vendor subcircuit's live-view fit, a .bspart, an agent's part with level-1 keys) still gets where it sets nothing. */
export const MOS_LEVEL1_POWER: Record<string, Record<string, number>> = { nmos: { vto: 1.5, kp: 11.4, cgs: 1.5e-9, cgd: 1.5e-10 }, pmos: { vto: -2, kp: 6, cgs: 1e-9, cgd: 1e-10 } };
/** Keys only the level-1 MOSFET reads (a part that sets one is a level-1 part, whatever its symbol). */
const LEVEL1_ONLY = ['cgd', 'bodyDiode', 'rds_on', 'level'];
/** Whether a MOSFET's own values (`p` given with it) describe a level-1 part rather than a VDMOS. */
export function isLevel1Mos(p: Record<string, unknown> | undefined): boolean {
  if (!p) return false;
  const v = p.vdmos;
  if (v !== undefined && v !== null && Number(v) !== 0) return false;
  return LEVEL1_ONLY.some(k => p[k] !== undefined && p[k] !== null);
}
/** IKW20N60T (600 V, 20 A): Cies 1100 pF, Cres 32 pF at 25 V, QG 120 nC at 480 V. Fixed caps, so cgd is the mean Crss
 *  over the collector swing that gives that gate charge. */
const IGBT_CAPS = { cgs: 9e-10, cgd: 2e-10 };
const DIODE_VARIANTS: VariantInfo[] = [
  { id: 'rectifier', name: 'Rectifier' }, { id: 'signal', name: 'Signal' }, { id: 'schottky', name: 'Schottky' },
  { id: 'zener', name: 'Zener' }, { id: 'tvs', name: 'TVS' }, { id: 'varactor', name: 'Varactor' },
  { id: 'tvs_bi', name: 'TVS, bidirectional' }, { id: 'switching', name: 'Switching' }, { id: 'fast', name: 'Fast recovery' },
];
export const REG_KINDS: VariantInfo[] = [
  { id: 'ldo', name: 'LDO' }, { id: 'buck', name: 'Buck module' }, { id: 'boost', name: 'Boost module' }, { id: 'buckboost', name: 'Buck-boost' },
  { id: 'chargepump', name: 'Charge pump' }, { id: 'iso', name: 'Isolated DC/DC' }, { id: 'ref', name: 'Reference' },
];
/** a Darlington pair as one transistor: beta of the product, about 1.2 V base-emitter (emission coefficient 2) */
const DARLINGTON = { bf: 1000, is: 1e-12, nf: 2, vaf: 100 };
const BJT_VARIANTS: VariantInfo[] = [{ id: 'default', name: 'Standard' }, { id: 'darlington', name: 'Darlington' }, { id: 'prebias', name: 'Pre-biased (digital)' }];
/** variant list with display names */
const vn = (ids: string, names: Record<string, string>): VariantInfo[] => ids.split(' ').map(id => ({ id, name: names[id] || id }));
const vars = (ids: string) => ids.split(' ').map(id => ({ id, name: id.replace(/_/g, ' ') }));

export const CTRL_SAMPLE = `// PI controller: regulate ain0 (output / 6) to 5 V with PWM on out0
fn init(s) { s.integ = 0.0; }
fn step(s, t, ain) {
    let err = 5.0 - ain[0] * 6.0;
    s.integ = clamp(s.integ + 0.002 * err, 0.0, 0.95);
    let duty = clamp(s.integ + 0.05 * err, 0.0, 0.95);
    pwm(0, 200e3, duty);
    dout(1, err > 0.5);
}
`;

const BASE: Record<string, Base> = {
  res: { name: 'Resistor', prefix: 'R', family: 'passive', params: { r: 1000 }, key: 'R' },
  cap: {
    name: 'Capacitor', prefix: 'C', family: 'passive', params: { c: 10e-6 }, key: 'C',
    variants: [{ id: 'ideal', name: 'Ideal' }, ...vn('ceramic polarized tantalum polymer film supercap trimmer safety_x safety_y', { ceramic: 'Ceramic (MLCC)', polarized: 'Electrolytic (polarized)', tantalum: 'Tantalum', polymer: 'Polymer', film: 'Film', supercap: 'Supercapacitor', trimmer: 'Trimmer', safety_x: 'Safety X', safety_y: 'Safety Y' })],
  },
  wireseg: { name: 'Wire (length, gauge)', prefix: 'W', family: 'passive', params: { len: 1, mm2: 0.5, material: 'cu', temp: 20 } },
  ind: { name: 'Inductor', prefix: 'L', family: 'passive', params: { l: 10e-3 }, key: 'L', variants: [{ id: 'ideal', name: 'Ideal' }, ...vn('power rf adjustable', { power: 'Power (DCR, saturation)', rf: 'RF', adjustable: 'Adjustable' })] },
  pot: { name: 'Potentiometer', prefix: 'RV', family: 'passive', params: { r: 10000, pos: 0.5 }, variants: vn('lin log rlog trimmer slide rheostat', { lin: 'Linear', log: 'Log (audio, A)', rlog: 'Reverse log (C)', trimmer: 'Trimmer', slide: 'Slide', rheostat: 'Rheostat' }) },
  xfmr: { name: 'Transformer', prefix: 'T', family: 'passive', params: { lp: 1e-3, ratio: 1, k: 0.999 } },
  // windings, taps, core, saturation: the definition in p.windings makes the pins and the symbol (editor/xfmr.ts)
  // the variants are starting templates: a part placed as one gets its windings and core values (variantParams), and any of them can
  // be edited afterwards; the variant only records where it started
  xfmr_wdg: { name: 'Transformer (windings & taps)', prefix: 'T', family: 'passive', params: templateParams(TEMPLATES[0]),
    variants: TEMPLATES.map(t => ({ id: t.id, name: t.name })), variantParams: Object.fromEntries(TEMPLATES.map(t => [t.id, templateParams(t)])) },
  switch: { name: 'Switch', prefix: 'SW', family: 'passive', params: { closed: 1 }, key: 'S' },
  vswitch: { name: 'Voltage-controlled switch', prefix: 'SW', family: 'passive', params: { von: 1, voff: 0 } },
  // the rating sets the cold resistance (0.1 Ω / irated^1.3), the trip current (1.5 × irated) and I²t (ext/thermal.rs)
  fuse: { name: 'Fuse', prefix: 'F', family: 'passive', params: { irated: 1 }, variants: vn('fast slow veryfast breaker thermal thermostat', { fast: 'Fast', slow: 'Slow (time-lag)', veryfast: 'Very fast', breaker: 'Circuit breaker', thermal: 'Thermal fuse', thermostat: 'Thermostat (self-resetting)' }) },
  vdc: { name: 'DC voltage source', prefix: 'V', family: 'source', params: { v: 5 }, key: 'V' },
  vsin: { name: 'Sine voltage source', prefix: 'V', family: 'source', params: { amp: 5, freq: 50 }, key: 'A' },
  vpulse: { name: 'Pulse voltage source', prefix: 'V', family: 'source', params: { v1: 0, v2: 5, width: 5e-6, period: 1e-5 } },
  vsquare: { name: 'Square wave source', prefix: 'V', family: 'source', params: { vlo: 0, vhi: 5, freq: 1000, duty: 0.5 } },
  vfunc: { name: 'Function generator', prefix: 'V', family: 'source', params: { freq: 1000, vpp: 5, levels: 'from0', duty: 0.5, rise: 1e-9, fall: 1e-9, phase: 0, delay: 0 },
    variants: vn('square sine triangle sawtooth', { square: 'Square wave', sine: 'Sine wave', triangle: 'Triangle wave', sawtooth: 'Sawtooth wave' }) },
  ifunc: { name: 'Function generator (current)', prefix: 'I', family: 'source', params: { freq: 1000, ipp: 2e-3, levels: 'centred', duty: 0.5, rise: 1e-9, fall: 1e-9, phase: 0, delay: 0 },
    variants: vn('square sine triangle sawtooth', { square: 'Square current', sine: 'Sine current', triangle: 'Triangle current', sawtooth: 'Sawtooth current' }) },
  vpwl: { name: 'PWL voltage source', prefix: 'V', family: 'source', params: { points: [[0, 0], [1e-3, 5]] } },
  idc: { name: 'DC current source', prefix: 'I', family: 'source', params: { i: 1e-3 } },
  isin: { name: 'Sine current source', prefix: 'I', family: 'source', params: { amp: 1e-3, freq: 50, offset: 0 } },
  vcvs: { name: 'VCVS (E)', prefix: 'E', family: 'source', params: { gain: 1 }, variants: [{ id: 'poly2', name: 'POLY, 2 controls' }, { id: 'poly3', name: 'POLY, 3 controls' }, { id: 'poly4', name: 'POLY, 4 controls' }], variantParams: { poly2: { poly: '0 0 0 0 1' }, poly3: { poly: '0 1 1 1' }, poly4: { poly: '0 1 1 1 1' } } },
  vccs: { name: 'VCCS (G)', prefix: 'G', family: 'source', params: { gm: 1e-3 }, variants: [{ id: 'poly2', name: 'POLY, 2 controls' }, { id: 'poly3', name: 'POLY, 3 controls' }, { id: 'poly4', name: 'POLY, 4 controls' }], variantParams: { poly2: { poly: '0 0 0 0 1' }, poly3: { poly: '0 1 1 1' }, poly4: { poly: '0 1 1 1 1' } } },
  ccvs: { name: 'CCVS (H)', prefix: 'H', family: 'source', params: { rt: 1000 }, variants: [{ id: 'poly2', name: 'POLY, 2 senses' }, { id: 'poly3', name: 'POLY, 3 senses' }, { id: 'poly4', name: 'POLY, 4 senses' }], variantParams: { poly2: { poly: '0 0 0 0 1' }, poly3: { poly: '0 1 1 1' }, poly4: { poly: '0 1 1 1 1' } } },
  cccs: { name: 'CCCS (F)', prefix: 'F', family: 'source', params: { gain: 1 }, variants: [{ id: 'poly2', name: 'POLY, 2 senses' }, { id: 'poly3', name: 'POLY, 3 senses' }, { id: 'poly4', name: 'POLY, 4 senses' }], variantParams: { poly2: { poly: '0 0 0 0 1' }, poly3: { poly: '0 1 1 1' }, poly4: { poly: '0 1 1 1 1' } } },
  // the iso variant only picks the symbol in the library; the ground's domain is its `net` (gndDomain), set to ISO1 on placing
  gnd: { name: 'Ground', prefix: 'GND', family: 'source', params: {}, key: 'G', variants: [{ id: 'iso', name: 'Isolated ground' }], variantParams: { iso: { net: 'ISO1' } } },
  battery: { name: 'Battery', prefix: 'BT', family: 'source', params: { capacity_ah: 2, cells: 1, soc: 0.8 }, variants: vn('liion lifepo4 nimh alkaline coin leadacid lipo_pack', { liion: 'Li-ion 3.7 V', lifepo4: 'LiFePO4 3.2 V', nimh: 'NiMH 1.2 V', alkaline: 'Alkaline 1.5 V', coin: 'Coin CR2032 3 V', leadacid: 'Lead-acid 2 V/cell', lipo_pack: 'LiPo pack' }),
    // a pack is 3 cells (3S, 11.1 V nominal) and a CR2032 holds 0.22 Ah (the engine's own defaults for these variants)
    variantParams: { lipo_pack: { cells: 3 }, coin: { capacity_ah: 0.22 } } },
  diode: { name: 'Diode', prefix: 'D', family: 'semi', params: { is: 1e-9, n: 1.8 }, variants: DIODE_VARIANTS, key: 'D',
    // the typical values of bs-parts basic_defaults for these variants, so a placed Zener breaks down and a Schottky drops ~0.4 V
    variantParams: {
      rectifier: { rs: 0.042, bv: 1000, cj0: 2.6e-11 },
      signal: { is: 2.52e-9, n: 1.752, rs: 0.568, bv: 100, cj0: 4e-12, tt: 2e-8 },
      switching: { is: 2.52e-9, n: 1.752, rs: 0.568, bv: 100, cj0: 4e-12, tt: 2e-8 },
      fast: { rs: 0.042, bv: 600, cj0: 2.6e-11, tt: 1e-7 },
      zener: { is: 1e-14, n: 1.5, rs: 5, bv: 5.075, ibv: 5e-3 },
      schottky: { is: 3e-5, n: 1.05, rs: 0.03, bv: 40, cj0: 1.1e-10 },
      tvs: { is: 1e-12, n: 1.5, rs: 0.04, bv: 6.7, ibv: 1e-3, cj0: 1e-9 },
      varactor: { is: 1e-14, n: 1, bv: 30, cj0: 30e-12 },
    } },
  led: { name: 'LED', prefix: 'LED', family: 'semi', params: { color: 'red' }, variants: [{ id: 'standard', name: 'LED' }, { id: 'laser', name: 'Laser diode' }] },
  npn: { name: 'NPN transistor', prefix: 'Q', family: 'semi', params: { bf: 100 }, variants: BJT_VARIANTS, variantParams: { darlington: DARLINGTON } },
  pnp: { name: 'PNP transistor', prefix: 'Q', family: 'semi', params: { bf: 100 }, variants: BJT_VARIANTS, variantParams: { darlington: DARLINGTON } },
  // a power MOSFET conducts like one (IRLZ44N: about 25 mΩ at 5 V); a depletion part's threshold has its sign; every
  // variant gets the capacitances of its class (MOS_SMALL_N ...)
  nmos: { name: 'N-channel MOSFET', prefix: 'M', family: 'semi', params: { vto: 2, kp: 0.1 }, variants: MOS_VARIANTS,
    variantParams: { enh: MOS_SMALL_N, '4pin': MOS_SMALL_N, dep: { vto: -2, kp: 0.05, ...MOS_SMALL_N }, power: MOS_POWER_N, gan: MOS_GAN_N, sic: MOS_SIC_N } },
  // (no P-channel GaN or SiC parts are made: those symbols get the silicon power part)
  pmos: { name: 'P-channel MOSFET', prefix: 'M', family: 'semi', params: { vto: -2, kp: 0.1 }, variants: MOS_VARIANTS,
    variantParams: { enh: MOS_SMALL_P, '4pin': MOS_SMALL_P, dep: { vto: 2, kp: 0.05, ...MOS_SMALL_P }, power: MOS_POWER_P, gan: MOS_POWER_P, sic: MOS_POWER_P } },
  njf: { name: 'N-channel JFET', prefix: 'J', family: 'semi', params: { vto: -2, beta: 1e-3 } },
  pjf: { name: 'P-channel JFET', prefix: 'J', family: 'semi', params: { vto: 2, beta: 1e-3 } },
  igbt: { name: 'IGBT', prefix: 'Q', family: 'semi', params: { vth: 5, kp: 1, ...IGBT_CAPS } },
  opamp: {
    name: 'Op-amp', prefix: 'U', family: 'analog', params: { gain: 1e5, gbw: 1e6 }, key: 'O',
    variants: [{ id: '3pin', name: 'Ideal, 3 pin' }, { id: '5pin', name: 'Supplies, 5 pin' }, { id: '8pin', name: 'Offset null, 8 pin' }, { id: 'sd', name: 'With shutdown' }],
  },
  comparator: { name: 'Comparator', prefix: 'U', family: 'analog', params: {} },
  vref: { name: 'Voltage reference', prefix: 'U', family: 'analog', params: { v: 2.5 }, variants: [{ id: 'default', name: 'Series reference' }, { id: 'shunt', name: 'Shunt (TL431)' }] },
  timer555: { name: '555 timer', prefix: 'U', family: 'analog', params: {} },
  reg: { name: 'Power block', prefix: 'U', family: 'power', params: { kind: 'ldo', vset: 5, vdo: 0.3, rout: 0.05, iq: 1e-3 }, variants: REG_KINDS, key: 'B' },
  pwmgen: { name: 'PWM generator', prefix: 'U', family: 'power', params: { freq: 1e5, vramp_lo: 0, vramp_hi: 1, vhi: 5, rout: 10 } },
  ctrl: { name: 'Controller (code)', prefix: 'U', family: 'power', params: { inputs: 2, outputs: 2, fs: 1e5, bits: 12, vref: 3.3, vhi: 3.3, rout: 50, code: CTRL_SAMPLE } },
  pwmctl: { name: 'PWM controller', prefix: 'U', family: 'power', params: { vref: 0.8, fsw: 2e5, dmax: 0.9 }, variants: vars('vmode cmode hyst cot pfc_tm llc qr') },
  gatedrv: { name: 'Gate driver', prefix: 'U', family: 'power', params: { tpd: 5e-8 }, variants: vars('low high_boot half_bridge isolated') },
  ledctl: { name: 'LED driver controller', prefix: 'U', family: 'power', params: { vcs: 0.2, fsw: 2e5 }, variants: vars('buck_cc boost_cc') },
  chgctl: { name: 'Charger controller', prefix: 'U', family: 'power', params: { ichg: 1, vfloat: 4.2 }, variants: vars('cccv float') },
  hbridge: { name: 'H-bridge driver', prefix: 'U', family: 'power', params: { rds_on: 0.1 }, variants: vars('pwm_dir in1_in2') },
  supervisor: { name: 'Supervisor', prefix: 'U', family: 'power', params: {}, variants: vars('uvlo reset window') },
  adc: { name: 'ADC', prefix: 'U', family: 'digital', params: { bits: 8, fs: 1e6, vref: 3.3 } },
  dac: { name: 'DAC', prefix: 'U', family: 'digital', params: { bits: 8, vref: 3.3 } },
  sh: { name: 'Sample and hold', prefix: 'U', family: 'digital', params: { tacq: 1e-6 } },
  vco: { name: 'VCO', prefix: 'U', family: 'digital', params: { f0: 1e5, kvco: 1e4, vhi: 5 } },
  pfd: { name: 'Phase-frequency detector', prefix: 'U', family: 'digital', params: {} },
  divider: { name: 'Frequency divider', prefix: 'U', family: 'digital', params: { n: 2 } },
  pid: { name: 'PID controller', prefix: 'U', family: 'digital', params: { kp: 1, ki: 0, kd: 0, fs: 1e5, out_min: 0, out_max: 1 } },
  filter: { name: 'Digital filter', prefix: 'U', family: 'digital', params: { kind: 'iir', fs: 1e5 } },
  fsm: { name: 'State machine', prefix: 'U', family: 'digital', params: { inputs: 2, outputs: 2 } },
  lut: { name: 'Lookup table', prefix: 'U', family: 'digital', params: { table: [[0, 0], [1, 1]] } },
  deadtime: { name: 'Dead-time generator', prefix: 'U', family: 'digital', params: { td: 1e-7 } },
  softstart: { name: 'Soft-start', prefix: 'U', family: 'power', params: { vset: 1, tss: 1e-3 } },
  uvlo: { name: 'UVLO', prefix: 'U', family: 'power', params: { von: 4.5, voff: 4 } },
  ocp: { name: 'Over-current protection', prefix: 'U', family: 'power', params: { vth: 0.1 } },
  not: { name: 'NOT gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  and: { name: 'AND gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  or: { name: 'OR gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  nand: { name: 'NAND gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  nor: { name: 'NOR gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  xor: { name: 'XOR gate', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  dff: { name: 'D flip-flop', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  counter4: { name: '4-bit counter', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  jkff: { name: 'JK flip-flop', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  tff: { name: 'T flip-flop', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  dlatch: { name: 'D latch', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  srlatch: { name: 'SR latch', prefix: 'U', family: 'digital', params: { vdd: 5 } },
  subckt: { name: 'Subcircuit / IC', prefix: 'X', family: 'analog', params: { pinout: '1:l 2:l 3:r 4:r', title: 'X' } },
};
// extension types (AG7 ext-pins.ts): base info from EXT_BASE when given, else a plain default
for (const type of Object.keys(PINS)) {
  if (BASE[type]) continue;
  const e = EXT_BASE[type] || {};
  BASE[type] = { name: e.name || type, prefix: e.prefix || 'U', family: e.family || 'analog', params: e.params || {}, variants: e.variants, key: e.key, variantParams: e.variantParams };
}

export const CATALOG: Record<string, TypeInfo> = {};
for (const [type, b] of Object.entries(BASE)) {
  const d = PINS[type];
  CATALOG[type] = {
    type, ...b,
    twoPin: d?.kind === 'two' || undefined,
    ic: d?.kind === 'ic' ? d.spec : undefined,
    pins: (v, p) => pinOffsets(type, v, { ...b.params, ...(p || {}) }),
    pinNames: (v, p) => pinNamesOf(type, v, { ...b.params, ...(p || {}) }),
  };
}

export function typeInfo(type: string): TypeInfo | undefined { return CATALOG[type]; }

/* ------------------------------------------------------------ orientation */
/** Orientation: r = quarter turns clockwise (screen, y down), m = mirror x before rotating. */
export interface Orient { r: number; m: boolean }

export function xform(o: Orient, p: Pt): Pt {
  let x = o.m ? -p[0] : p[0], y = p[1];
  for (let k = 0; k < (o.r & 3); k++) { const t = x; x = -y; y = t; }
  return [x + 0, y + 0];
}

/** Find orientation + offset so that the local pins map exactly onto the given pins. */
export function fitOrient(local: Pt[], pins: Pt[]): { o: Orient; off: Pt } | null {
  if (local.length !== pins.length || !local.length) return null;
  for (const m of [false, true]) for (let r = 0; r < 4; r++) {
    const o = { r, m };
    const t0 = xform(o, local[0]);
    const off: Pt = [pins[0][0] - t0[0], pins[0][1] - t0[1]];
    let ok = true;
    for (let k = 1; k < local.length && ok; k++) {
      const t = xform(o, local[k]);
      if (t[0] + off[0] !== pins[k][0] || t[1] + off[1] !== pins[k][1]) ok = false;
    }
    if (ok) return { o, off };
  }
  return null;
}

/** Default pins for a new part at grid point `at` with orientation. */
export function placePins(type: string, variant: string | undefined, at: Pt, o: Orient = { r: 0, m: false }, params?: Record<string, any>): Pt[] {
  const info = CATALOG[type];
  const local = info ? info.pins(variant, params) : pinOffsets(type, variant, params);
  return local.map(p => { const t = xform(o, p); return [t[0] + at[0], t[1] + at[1]] as Pt; });
}

/** The values that go with a MOSFET fit (a vendor model's live-view fit, a .bspart's datasheet values, an agent's level-1
 *  part) placed or assigned as `variant`: the fit is the whole device, so every key of the type's variant presets it does
 *  not set is cleared (null: the add op and a variant change drop it), as for a vendor .model card. A level-1 fit on a
 *  power, GaN or SiC symbol keeps what that symbol always gave it (MOS_LEVEL1_POWER) where the fit has nothing, never the
 *  VDMOS preset, and no fixed `cgd` beside the fit's own gate-drain curve (`cgdmax`). */
export function mosFitDefaults(type: string, variant: string | undefined, fit: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (type !== 'nmos' && type !== 'pmos') return out;
  const vp = CATALOG[type]?.variantParams ?? {};
  for (const k of new Set(Object.values(vp).flatMap(o => Object.keys(o)))) if (!(k in fit)) out[k] = null;
  const vdmos = fit.vdmos !== undefined && fit.vdmos !== null && Number(fit.vdmos) !== 0;
  if (!vdmos && ['power', 'gan', 'sic'].includes(variant ?? '')) for (const [k, v] of Object.entries(MOS_LEVEL1_POWER[type])) if (!(k in fit) && !(k === 'cgd' && fit.cgdmax != null)) out[k] = v;
  return out;
}

/** A MOSFET's presets for a variant switch (the "set variant" op): a part that runs level 1 (no `vdmos`) on a power, GaN or
 *  SiC symbol was placed with MOS_LEVEL1_POWER, and one whose model is its own (a vendor model, or a level-1-only key set
 *  away from that preset) stays level 1 on those symbols. Otherwise each variant's own preset. Null for other types. */
export function mosVariantPresets(type: string, p: Record<string, unknown> | undefined, from: string | undefined, to: string): { was: Record<string, unknown>; now: Record<string, unknown> } | null {
  if (type !== 'nmos' && type !== 'pmos') return null;
  const vp = CATALOG[type]?.variantParams ?? {};
  const power = (v?: string) => ['power', 'gan', 'sic'].includes(v ?? '');
  const level1 = !(p?.vdmos !== undefined && p.vdmos !== null && Number(p.vdmos) !== 0);
  const was: Record<string, unknown> = level1 && power(from) ? MOS_LEVEL1_POWER[type] : from ? vp[from] ?? {} : {};
  const own = !!p?.model || LEVEL1_ONLY.some(k => p?.[k] !== undefined && p[k] !== null && p[k] !== was[k]);
  return { was, now: level1 && own && power(to) ? MOS_LEVEL1_POWER[type] : vp[to] ?? {} };
}

/** Controlled sources: with no variant they are the plain one-control source; poly2-poly4 are their POLY variants. */
const POLY_KINDS = new Set(['vcvs', 'vccs', 'ccvs', 'cccs']);
export function defaultVariant(type: string): string | undefined {
  const v = CATALOG[type]?.variants;
  if (!v) return undefined;
  if (type === 'opamp') return '3pin';
  if (type === 'gnd') return undefined; // the main ground; isolated grounds are placed from the library
  if (POLY_KINDS.has(type)) return undefined; // the plain one-control source; the POLY variants are chosen on purpose
  return v[0].id;
}
