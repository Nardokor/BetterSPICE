// Inspector parameter definitions per part type (keys, defaults and units from docs/DEVICES.md).
import { DEV_PARAMS, engineDefault } from './devparams';
import { EXT_PARAMS } from './ext-params';
import { XFMR_PARAMS } from './xfmr-params';
import type { CurveSpec } from './curve';
import { RES_EXTRA, CAP_EXTRA, IND_EXTRA } from './passive-params';
import { LOSS_PARAMS, lossBasics } from './loss-params';
import { addP2Params } from './p2-params';
export interface ParamDef {
  key: string; label: string; unit?: string; def: number | string; main?: boolean; min?: number; max?: number; options?: string[]; note?: string; text?: boolean;
  /** optional presentation hints (inspector/paramHints.ts fills them for the common types when absent): the heading in
   *  All parameters, a linear Up / Down step, standard values to pick from, and the values that are refused */
  group?: string; step?: number; presets?: number[] | 'E6' | 'E12' | 'E24'; limit?: ParamLimit;
  /** the key may be left unset (the engine then derives the value): the text shown in its place ("from the operating
   *  point"); an empty entry removes the key. A def whose default is ∞ or "auto" can always be unset (paramHints.ts) */
  unset?: string;
  /** only for parts whose model reads it (a variant, a regulator kind, a MOSFET level); other names the engine accepts
   *  for the key (`cj0` for `cjo`); `canon`: the documented key when paramDefs shows the alias a part carries */
  when?: (part: { type: string; variant?: string; p?: Record<string, unknown> }) => boolean; aliases?: string[]; canon?: string;
  /** a curve parameter (an array of [x, y] pairs in SI units): the shared curve editor (CurveEditor.tsx) draws it in place of a number field */
  curve?: CurveSpec;
}
export interface ParamLimit { gt?: number; ge?: number; le?: number; int?: boolean }

const IC_UNSET: Partial<ParamDef> = { unset: 'from the operating point', note: 'Empty: start from the operating point. Set on any C or L: the whole circuit starts from initial values.' };
const P = (key: string, label: string, unit: string, def: number, extra: Partial<ParamDef> = {}): ParamDef => ({ key, label, unit, def, ...extra });

export const TYPE_NAME: Record<string, string> = {
  res: 'Resistor', cap: 'Capacitor', ind: 'Inductor', pot: 'Potentiometer', xfmr: 'Transformer', switch: 'Switch', vswitch: 'Voltage-controlled switch',
  xfmr_wdg: 'Transformer (windings & taps)', fuse: 'Fuse', vdc: 'DC voltage source', vsin: 'Sine source', vpulse: 'Pulse source', vpwl: 'PWL source', idc: 'DC current source', isin: 'Sine current source',
  vcvs: 'VCVS (E)', vccs: 'VCCS (G)', ccvs: 'CCVS (H)', cccs: 'CCCS (F)', gnd: 'Ground', battery: 'Battery', diode: 'Diode', led: 'LED', npn: 'NPN transistor', pnp: 'PNP transistor',
  nmos: 'N-channel MOSFET', pmos: 'P-channel MOSFET', njf: 'N-channel JFET', pjf: 'P-channel JFET', igbt: 'IGBT', opamp: 'Op-amp', comparator: 'Comparator',
  vref: 'Voltage reference', timer555: '555 timer', reg: 'Power block', not: 'Inverter', and: 'AND gate', or: 'OR gate', nand: 'NAND gate', nor: 'NOR gate',
  wireseg: 'Wire', vsquare: 'Square wave source', vfunc: 'Function generator', ifunc: 'Function generator (current)', xor: 'XOR gate', dff: 'D flip-flop', counter4: '4-bit counter', jkff: 'JK flip-flop', tff: 'T flip-flop', dlatch: 'D latch', srlatch: 'SR latch', ctrl: 'Programmable controller', pwmgen: 'PWM generator', probe: 'Probe', label: 'Net label', subckt: 'Subcircuit / IC',
};

export const TYPE_SYM: Record<string, string> = {
  res: 'res', cap: 'cap', ind: 'ind', pot: 'pot', xfmr: 'xfmr', xfmr_wdg: 'xfmr', switch: 'sw', vswitch: 'vsw', fuse: 'fuse', vdc: 'vdc', vsin: 'vac', vpulse: 'vpulse', vpwl: 'vpwl',
  idc: 'idc', isin: 'idc', vfunc: 'vac', wireseg: 'fuse', vsquare: 'vsq', ifunc: 'ifn', vcvs: 'vcvs', vccs: 'vccs', ccvs: 'ccvs', cccs: 'cccs', gnd: 'gnd', battery: 'battery', diode: 'diode', led: 'led', npn: 'npn', pnp: 'pnp', nmos: 'nmos', pmos: 'pmos',
  njf: 'njf', pjf: 'pjf', igbt: 'igbt', opamp: 'op5', comparator: 'comp', vref: 'vref', timer555: 'timer', reg: 'blk_ldo', not: 'not', and: 'and', or: 'or', nand: 'nand',
  nor: 'nor', xor: 'xor', dff: 'dff', counter4: 'counter', jkff: 'jkff', tff: 'tff', dlatch: 'dlatch', srlatch: 'srlatch', ctrl: 'ctrl', pwmgen: 'pwmgen', probe: 'probeV', label: 'label',
};

/** Tolerance of a value, read by the Tolerance analysis only (a normal run keeps the exact value). A resistor counts as 1 %,
 *  a capacitor 10 % and an inductor 20 % when it sets none (the engine's default_tol_pct); 0 makes a part exact. */
const TOL = (def: number): ParamDef[] => [
  P('tol', 'Tolerance', '%', def, { min: 0, max: 100, group: 'Tolerance', note: def ? `Used by Tolerance. Empty: ${def} %. 0: exact.` : 'Used by the Tolerance analysis. 0 or empty means exact.' }),
  { key: 'tolDist', label: 'Tolerance distribution', def: 'gauss', options: ['gauss', 'uniform'], group: 'Tolerance', note: 'Gauss: the tolerance is the 3-sigma limit. Uniform: any value inside it is equally likely.' },
];

export const PARAMS: Record<string, ParamDef[]> = {
  // the generic IC: how many pins and where, and the title; a vendor .subckt comes with Assign model
  subckt: [
    { key: 'pinout', label: 'Pins', def: '1:l 2:l 3:r 4:r', text: true, note: 'Pins as name:side, side l, r, t or b: VCC:t GND:b. Assign model sets the pins of a vendor .subckt.' },
    { key: 'title', label: 'Title on the symbol', def: 'X', text: true },
  ],
  res: [P('r', 'Resistance', 'Ω', 1000, { main: true, min: 0.1, max: 1e7 }), ...TOL(1), ...RES_EXTRA],
  // ic: the value at t = 0 (set on any capacitor or inductor, the circuit starts from these instead of the operating
  // point); unset is not 0: it means "from the operating point"
  cap: [P('c', 'Capacitance', 'F', 1e-6, { main: true, min: 1e-12, max: 1 }), P('esr', 'ESR', 'Ω', 0), P('ic', 'Initial voltage', 'V', 0, IC_UNSET), ...TOL(10), ...CAP_EXTRA],
  ind: [P('l', 'Inductance', 'H', 1e-3, { main: true, min: 1e-9, max: 10 }), P('dcr', 'Winding resistance', 'Ω', 0), P('ic', 'Initial current', 'A', 0, IC_UNSET), ...TOL(20), ...IND_EXTRA],
  pot: [P('r', 'Total resistance', 'Ω', 10000, { min: 10, max: 1e7 }), P('pos', 'Wiper position', '', 0.5, { main: true, min: 0, max: 1 }), P('r_end', 'End resistance', 'Ω', 50, { note: 'Left at each end of the track (default 0.5 % of the total).' })],
  xfmr: [P('lp', 'Primary inductance', 'H', 1e-3), P('ratio', 'Turns ratio', '', 1, { main: true, min: 0.01, max: 100 }), P('k', 'Coupling', '', 0.999)],
  switch: [P('closed', 'Closed', '', 1, { options: ['0', '1'], note: 'Click the switch on the canvas to toggle it.' }), P('ron', 'On resistance', 'Ω', 0.01), P('roff', 'Off resistance', 'Ω', 1e9)],
  vswitch: [P('von', 'On above', 'V', 1), P('voff', 'Off below', 'V', 0), P('ron', 'On resistance', 'Ω', 0.01), P('roff', 'Off resistance', 'Ω', 1e9)],
  vdc: [P('v', 'Voltage', 'V', 5, { main: true, min: -50, max: 50 }), ...TOL(0)],
  vsin: [P('amp', 'Amplitude', 'V', 5, { main: true, min: 0, max: 400 }), P('freq', 'Frequency', 'Hz', 50, { min: 0.1, max: 1e7 }), P('offset', 'Offset', 'V', 0), P('phase', 'Phase', '°', 0), P('delay', 'Start delay', 's', 0)],
  vpulse: [P('v1', 'Low', 'V', 0), P('v2', 'High', 'V', 5, { main: true, min: -50, max: 50 }), P('delay', 'Delay', 's', 0), P('rise', 'Rise', 's', 1e-9), P('fall', 'Fall', 's', 1e-9), P('width', 'Width', 's', 5e-6), P('period', 'Period', 's', 1e-5)],
  idc: [P('i', 'Current', 'A', 1e-3, { main: true, min: -10, max: 10 }), ...TOL(0)],
  isin: [P('amp', 'Amplitude', 'A', 1e-3, { main: true }), P('freq', 'Frequency', 'Hz', 50), P('offset', 'Offset', 'A', 0), P('phase', 'Phase', '°', 0), P('delay', 'Start delay', 's', 0)],
  vcvs: [P('gain', 'Gain', 'V/V', 1, { main: true, min: -1e3, max: 1e3 })],
  vccs: [P('gm', 'Transconductance', 'S', 1e-3, { main: true })],
  ccvs: [P('rt', 'Transresistance', 'Ω', 1000, { main: true, min: -1e6, max: 1e6, note: 'V(+, −) = transresistance × current into s+. Wire s+/s− in series with the sensed branch.' })],
  cccs: [P('gain', 'Current gain', 'A/A', 1, { main: true, min: -1e3, max: 1e3, note: 'Output current = gain × current into s+. Wire s+/s− in series with the sensed branch.' })],
  // with a chemistry (variant) the voltage follows soc x cells on the chemistry curve; `v` set pins it (ext/board.rs Battery)
  battery: [P('v', 'Fixed voltage', 'V', 3.7, { main: true, min: 0.5, max: 60, unset: 'from the chemistry curve', when: p => !!p.variant, note: 'Leave empty to follow the battery\'s state of charge.' }),
    P('v', 'Voltage', 'V', 3.7, { main: true, min: 0.5, max: 60, when: p => !p.variant }), P('soc', 'State of charge', '', 0.8, { min: 0, max: 1 }), P('cells', 'Cells in series', '', 1, { min: 1, max: 24 }),
    P('capacity_ah', 'Capacity', 'Ah', 2), P('r', 'Internal resistance', 'Ω', 0.05), P('r1', 'Polarisation resistance', 'Ω', 0.02), P('c1', 'Polarisation capacitance', 'F', 2000), ...TOL(0)],
  comparator: [P('hyst', 'Hysteresis', 'V', 0, { main: true, min: 0, max: 1 }), P('tpd', 'Propagation delay', 's', 1e-7), P('opendrain', 'Open drain', '', 0, { options: ['0', '1'] })],
  vref: [P('v', 'Voltage', 'V', 2.5, { main: true, min: 0.5, max: 10 }), P('rout', 'Output resistance', 'Ω', 0.1)],
  timer555: [],
  pwmgen: [P('freq', 'Frequency', 'Hz', 1e5, { main: true, min: 10, max: 1e7 }), P('vramp_lo', 'Ramp low', 'V', 0), P('vramp_hi', 'Ramp high', 'V', 1), P('vhi', 'Output high', 'V', 5), P('rout', 'Output resistance', 'Ω', 10), P('tr', 'Edge time', 's', 1e-8)],
  ctrl: [P('fs', 'Update rate', 'Hz', 1e5, { main: true, min: 10, max: 1e7 }), P('bits', 'ADC bits', '', 12, { min: 1, max: 24 }), P('vref', 'ADC reference', 'V', 3.3),
    P('inputs', 'Analog inputs', '', 2, { min: 0, max: 16 }), P('outputs', 'Outputs', '', 2, { min: 0, max: 16 }), P('vhi', 'Output high', 'V', 3.3), P('rout', 'Output resistance', 'Ω', 50), P('tr', 'Edge time', 's', 1e-8)],
};
PARAMS.xfmr_wdg = XFMR_PARAMS;
// a ground's name makes it the main ground (empty, GND, 0) or an isolated ground domain (rule 3a of SYMBOLS.md)
PARAMS.gnd = [
  { key: 'net', label: 'Ground name', def: '', text: true, note: 'Empty: main ground. Any other name, ISO1 or PGND2, is an isolated ground domain.' },
  P('r_iso', 'Isolation resistance', 'Ω', 1e9),
  P('c_iso', 'Isolation capacitance', 'F', 1e-11),
];
// semiconductors, analog ICs, power blocks, logic, mixed-signal blocks and fuses: devparams.ts (every key the engine reads)
Object.assign(PARAMS, DEV_PARAMS);
// the DEVICES_EXT types (relays, sensors, power ICs, ...): ext-params.ts
for (const [t, d] of Object.entries(EXT_PARAMS)) PARAMS[t] ??= d;
// self-heating, tolerance keys and POLY coefficients (0.7.0)
addP2Params(PARAMS);
// the loss model of MOSFET, IGBT and diode (1.3.0)
for (const [t, d] of Object.entries(LOSS_PARAMS)) PARAMS[t] = [...PARAMS[t], ...d];

/** The fields of a part: those of its type that its model reads (variant, kind, level), each with the default the
 *  engine uses for this part when the key is missing, under the key the part carries (a vendor card's `cjo`). The
 *  inspector and All parameters show exactly what the simulation uses. Undefined for types without definitions. */
export function paramDefs(part: { type: string; variant?: string; p?: Record<string, unknown> }): ParamDef[] | undefined {
  const base = PARAMS[part.type];
  if (!base) return undefined;
  const p = part.p ?? {};
  return base.filter(d => !d.when || d.when(part)).map(d => {
    const def = engineDefault(part, d);
    // the engine reads the first of key, ...aliases that the part has
    const alias = !(d.key in p) ? d.aliases?.find(a => a in p) : undefined;
    return def === d.def && !alias ? d : { ...d, def, ...(alias ? { key: alias, canon: d.key } : {}) };
  });
}

/** Every key a type's fields cover, with their aliases: the rest of a part's keys are shown as raw extras in All
 *  parameters, and a key whose field does not apply to this part (a buck's dropout) is one the engine ignores. */
export function typeKeys(type: string): Set<string> {
  return new Set((PARAMS[type] ?? []).flatMap(d => [d.key, ...(d.aliases ?? [])]));
}

/** Basic tier: the 2-4 most important fields per type (and variant), shown in the inspector. */
const BASIC: Record<string, string[]> = {
  res: ['r', 'tol'], cap: ['c', 'esr', 'tol', 'cbias'], ind: ['l', 'dcr', 'tol', 'lisat'], pot: ['r', 'pos'], xfmr: ['ratio', 'lp'], xfmr_wdg: XFMR_PARAMS.map(d => d.key), switch: ['closed', 'ron'], vswitch: ['von', 'voff', 'ron'],
  fuse: ['irated', 'itrip', 'r'], 'fuse:thermal': ['t_open', 't_amb', 'r'], 'fuse:thermostat': ['t_open', 't_close', 't_amb', 'rth'], vdc: ['v'], vsin: ['amp', 'freq', 'offset'], vpulse: ['v1', 'v2', 'period', 'width'], idc: ['i'], battery: ['v', 'r', 'capacity_ah'],
  diode: ['n', 'bv', 'rs', 'cj0'], 'diode:zener': ['bv', 'rs', 'ibv'], 'diode:schottky': ['is', 'n', 'bv'], led: ['color', 'rs'],
  npn: ['bf', 'vaf'], pnp: ['bf', 'vaf'], nmos: ['vto', 'kp', 'lambda'], pmos: ['vto', 'kp', 'lambda'], njf: ['vto', 'beta'], pjf: ['vto', 'beta'],
  igbt: ['vth', 'vce_sat'], opamp: ['gbw', 'slew', 'rail', 'vos'], comparator: ['hyst', 'tpd'], vref: ['v'], reg: ['kind', 'vset', 'vdo', 'ilim'],
  gnd: ['net', 'r_iso', 'c_iso'], pwmgen: ['freq', 'vramp_lo', 'vramp_hi', 'vhi'], ctrl: ['fs', 'bits', 'vref'], not: ['vdd'], and: ['vdd'], or: ['vdd'], nand: ['vdd'], nor: ['vdd'], xor: ['vdd'], dff: ['vdd'],
  counter4: ['vdd'], jkff: ['vdd'], tff: ['vdd'], dlatch: ['vdd'], srlatch: ['vdd'], 'npn:prebias': ['r1', 'r2', 'bf'], 'pnp:prebias': ['r1', 'r2', 'bf'], 'nmos:power': ['vto', 'kp', 'bodyDiode'], 'pmos:power': ['vto', 'kp', 'bodyDiode'],
  'reg:buck': ['kind', 'vset', 'eff', 'ilim'], 'reg:boost': ['kind', 'vset', 'eff', 'ilim'], 'reg:buckboost': ['kind', 'vset', 'eff', 'ilim'], 'reg:iso': ['kind', 'vset', 'eff', 'ilim'],
  'reg:chargepump': ['kind', 'mult', 'rout', 'ilim'], 'reg:ref': ['kind', 'vset', 'rout'],
  adc: ['bits', 'fs', 'vref'], dac: ['bits', 'vref'], sh: ['tacq', 'droop'], vco: ['f0', 'kvco'], pid: ['kp', 'ki', 'kd'], filter: ['kind', 'fs'], lut: ['interp'],
  pfd: ['vhi'], divider: ['n'], deadtime: ['td'], softstart: ['vset', 'tss'], uvlo: ['von', 'voff'], ocp: ['vth', 'tdelay', 'latch'],
};
export function basicDefs(type: string, variant: string | undefined, all: ParamDef[]): ParamDef[] {
  const loss = lossBasics(type, all);
  if (loss) return loss;
  let keys = BASIC[`${type}:${variant}`] ?? BASIC[type];
  if (!keys) return all.slice(0, 4);
  if (all.some(d => d.key === 'loss_model')) keys = [...keys, 'loss_model'];
  return keys.map(k => all.find(d => d.key === k || d.canon === k || d.aliases?.includes(k))).filter((d): d is ParamDef => !!d);
}
