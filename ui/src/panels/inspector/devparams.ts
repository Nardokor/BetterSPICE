// Parameter fields of the core devices (semiconductors, analog ICs, power blocks, logic, mixed-signal blocks, fuses):
// every key the engine reads (crates/bs-engine/src/devices/**), with the default the engine uses when the key is
// missing. A field's `when` limits it to the variants / kinds whose model reads it; `aliases` are the other names the
// engine accepts for it, after the key in the engine's order of precedence (the diode's `cjo` before the documented
// `cj0`), and `paramDefs(part)` edits the first of them the part has.
import { lossDefault } from '@/engine/lossModel';
import type { ParamDef } from './params';
import { regKind as regKindOf } from '@/engine/types';
import type { CurveSpec } from './curve';
import { DIODE_X, BJT_X, MOS_X, VDMOS_X, JFET_X, LED_X, IGBT_X, TVS_X, RDSON_X, DIODE_DS, VDMOS_DS } from './devparams-x';

type Part = { type: string; variant?: string; p?: Record<string, unknown> };
const P = (key: string, label: string, unit: string, def: number, extra: Partial<ParamDef> = {}): ParamDef => ({ key, label, unit, def, ...extra });
const YES_NO = ['0', '1'];
const num = (part: Part, k: string, d: number) => { const v = part.p?.[k]; const x = typeof v === 'number' ? v : typeof v === 'string' ? Number(v) : NaN; return isFinite(x) ? x : d; };
const variantIs = (...v: string[]) => (part: Part) => v.includes(part.variant ?? '');
const variantNot = (...v: string[]) => (part: Part) => !v.includes(part.variant ?? '');

/* ------------------------------------------------------------ diode, LED (ngspice dio, devices/semi/diode.rs) */
const DIODE_TAIL: ParamDef[] = [
  P('ikf', 'High-injection knee current', 'A', Infinity), P('isr', 'Recombination current', 'A', 0), P('nr', 'Recombination emission coefficient', '', 2),
  P('nbv', 'Breakdown emission coefficient', '', 1, { aliases: ['nz'] }), P('vj', 'Junction potential', 'V', 1, { aliases: ['pb'] }), P('m', 'Grading coefficient', '', 0.5, { aliases: ['mj'] }),
  P('fc', 'Forward-bias capacitance coefficient', '', 0.5), P('eg', 'Band gap', 'eV', 1.11), P('xti', 'IS temperature exponent', '', 3),
  P('trs', 'RS temperature coefficient', '1/°C', 0, { aliases: ['trs1'] }), P('tcv', 'BV temperature coefficient', '1/°C', 0, { aliases: ['tbv1'] }),
  P('jsw', 'Sidewall saturation current', 'A', 0, { aliases: ['isw'] }), P('cjp', 'Sidewall capacitance', 'F', 0, { aliases: ['cjsw'] }),
  P('area', 'Area factor', '', 1), P('mult', 'Parallel devices', '', 1), P('tnom', 'Model temperature', '°C', 27, { aliases: ['tref'] }), P('temp', 'Device temperature', '°C', 27),
];
DIODE_TAIL.push(...DIODE_X);
const DIODE: ParamDef[] = [
  P('is', 'Saturation current', 'A', 1e-14, { aliases: ['js'] }), P('n', 'Emission coefficient', '', 1), P('rs', 'Series resistance', 'Ω', 0),
  P('bv', 'Breakdown voltage', 'V', Infinity, { aliases: ['vb', 'vrb'], note: 'Empty or ∞: no breakdown.' }), P('ibv', 'Current at breakdown', 'A', 1e-3, { aliases: ['ib'] }),
  P('cjo', 'Junction capacitance', 'F', 0, { aliases: ['cj0', 'cj'] }), P('tt', 'Transit time', 's', 0),
  ...DIODE_TAIL,
];
/** engine defaults of an LED by colour (devices/semi/diode.rs DiodeModel::from_part): is, n, rs */
function ledDefaults(color: unknown): [number, number, number] {
  switch (String(color ?? 'red').toLowerCase()) {
    case 'orange': case 'yellow': case 'amber': return [1e-19, 1.9, 2];
    case 'green': return [1e-20, 2.0, 2];
    case 'blue': case 'white': case 'uv': case 'violet': case 'pink': return [1e-22, 2.6, 2];
    case 'ir': case 'infrared': return [1e-16, 1.6, 1];
    default: return [1e-18, 1.9, 2];
  }
}
const LED: ParamDef[] = [
  { key: 'color', label: 'Colour', def: 'red', options: ['red', 'orange', 'yellow', 'green', 'blue', 'white', 'uv', 'ir'], note: 'Sets the glow and, when they are not set, the forward-voltage parameters (red ≈ 1.9 V, green ≈ 2.1 V, blue / white ≈ 3 V at 20 mA).' },
  P('is', 'Saturation current', 'A', 1e-18, { aliases: ['js'] }), P('n', 'Emission coefficient', '', 1.9), P('rs', 'Series resistance', 'Ω', 2),
  P('cjo', 'Junction capacitance', 'F', 0, { aliases: ['cj0', 'cj'] }), P('tt', 'Transit time', 's', 0),
  P('bv', 'Breakdown voltage', 'V', Infinity, { aliases: ['vb', 'vrb'] }), P('ibv', 'Current at breakdown', 'A', 1e-3, { aliases: ['ib'] }),
  ...DIODE_TAIL,
];

/* ------------------------------------------------------------ BJT (Gummel-Poon, devices/semi/bjt.rs) */
const BJT: ParamDef[] = [
  P('r1', 'Base resistor R1', 'Ω', 10e3, { when: variantIs('prebias') }), P('r2', 'Base-emitter resistor R2', 'Ω', 10e3, { when: variantIs('prebias'), note: '0: none.' }),
  P('bf', 'Forward beta', '', 100, { main: true, min: 10, max: 1000 }), P('is', 'Saturation current', 'A', 1e-14),
  P('vaf', 'Early voltage', 'V', Infinity, { aliases: ['va'], note: 'Empty, 0 or ∞: no Early effect.' }), P('br', 'Reverse beta', '', 1), P('nf', 'Forward emission coefficient', '', 1), P('nr', 'Reverse emission coefficient', '', 1),
  P('ikf', 'Forward knee current', 'A', Infinity, { aliases: ['ik'] }), P('ikr', 'Reverse knee current', 'A', Infinity), P('var', 'Reverse Early voltage', 'V', Infinity, { aliases: ['vb'] }),
  P('ise', 'B-E leakage current', 'A', 0, { aliases: ['c2'] }), P('ne', 'B-E leakage emission coefficient', '', 1.5), P('isc', 'B-C leakage current', 'A', 0, { aliases: ['c4'] }), P('nc', 'B-C leakage emission coefficient', '', 2),
  P('rb', 'Base resistance', 'Ω', 0), P('rbm', 'Minimum base resistance', 'Ω', 0, { note: 'Empty: equal to RB.' }), P('irb', 'Current where RB falls halfway', 'A', 0), P('re', 'Emitter resistance', 'Ω', 0), P('rc', 'Collector resistance', 'Ω', 0),
  P('cje', 'B-E capacitance', 'F', 0), P('vje', 'B-E junction potential', 'V', 0.75, { aliases: ['pe'] }), P('mje', 'B-E grading coefficient', '', 0.33, { aliases: ['me'] }),
  P('cjc', 'B-C capacitance', 'F', 0), P('vjc', 'B-C junction potential', 'V', 0.75, { aliases: ['pc'] }), P('mjc', 'B-C grading coefficient', '', 0.33, { aliases: ['mc'] }), P('xcjc', 'B-C capacitance to internal base', '', 1),
  P('cjs', 'Substrate capacitance', 'F', 0, { aliases: ['csub', 'ccs'] }), P('vjs', 'Substrate junction potential', 'V', 0.75, { aliases: ['ps'] }), P('mjs', 'Substrate grading coefficient', '', 0, { aliases: ['ms'] }),
  P('tf', 'Forward transit time', 's', 0), P('xtf', 'TF bias coefficient', '', 0), P('vtf', 'TF VBC dependence voltage', 'V', Infinity), P('itf', 'TF high-current parameter', 'A', 0), P('tr', 'Reverse transit time', 's', 0),
  P('fc', 'Forward-bias capacitance coefficient', '', 0.5), P('xtb', 'Beta temperature exponent', '', 0), P('eg', 'Band gap', 'eV', 1.11), P('xti', 'IS temperature exponent', '', 3),
  P('area', 'Area factor', '', 1), P('mult', 'Parallel devices', '', 1), P('tnom', 'Model temperature', '°C', 27, { aliases: ['tref'] }), P('temp', 'Device temperature', '°C', 27),
];
BJT.push(...BJT_X);
LED.push(...LED_X);
DIODE.push(...TVS_X, ...DIODE_DS);

/* ------------------------------------------------------------ MOSFET levels 1-3 and VDMOS (devices/semi/mos.rs, vdmos.rs) */
const isVdmos = (part: Part) => part.variant === 'vdmos' || num(part, 'vdmos', 0) !== 0;
const level = (part: Part) => Math.round(num(part, 'level', 1));
const L1 = (part: Part) => !isVdmos(part);
/** levels 1 to 3 with the VDMOS gate-drain curve in place of a fixed cgd */
const CURVE = (part: Part) => isVdmos(part) || num(part, 'cgdmax', 0) > 0;
const L23 = (part: Part) => !isVdmos(part) && level(part) >= 2;
const L2 = (part: Part) => !isVdmos(part) && level(part) === 2;
const L3 = (part: Part) => !isVdmos(part) && level(part) === 3;
const MOS: ParamDef[] = [
  { key: 'vdmos', label: 'VDMOS power model', def: 0, options: YES_NO, when: isVdmos, note: 'The ngspice VDMOS model of a vendor power-MOSFET card.' },
  P('vto', 'Threshold', 'V', 2, { main: true, min: -10, max: 10, aliases: ['vt0', 'vth0'] }), P('kp', 'Transconductance', 'A/V²', 0.1), P('lambda', 'Channel-length modulation', '1/V', 0.01),
  { key: 'level', label: 'Model level', def: 1, options: ['1', '2', '3'], when: L1 },
  P('cgs', 'Gate-source capacitance', 'F', 0), P('cgd', 'Gate-drain capacitance', 'F', 0, { when: (p: Part) => !CURVE(p) }),
  { key: 'bodyDiode', label: 'Body diode', def: 0, options: YES_NO, when: L1 },
  P('rd', 'Drain resistance', 'Ω', 0), P('rs', 'Source resistance', 'Ω', 0),
  P('l', 'Channel length', 'm', 1e-4, { when: L1 }), P('w', 'Channel width', 'm', 1e-4, { when: L1 }),
  P('gamma', 'Body effect', '√V', 0, { when: L1 }), P('phi', 'Surface potential', 'V', 0.6), P('tox', 'Oxide thickness', 'm', 0, { when: L1, note: 'Empty or 0: not given (KP and VTO are used as set).' }),
  P('uo', 'Surface mobility', 'cm²/Vs', 600, { aliases: ['u0'], when: L1 }), P('nsub', 'Substrate doping', '1/cm³', 0, { when: L1 }), P('ld', 'Lateral diffusion', 'm', 0, { when: L1 }),
  P('cgso', 'G-S overlap capacitance', 'F/m', 0, { when: L1 }), P('cgdo', 'G-D overlap capacitance', 'F/m', 0, { when: L1 }), P('cgbo', 'G-B overlap capacitance', 'F/m', 0, { when: L1 }),
  P('cbd', 'B-D junction capacitance', 'F', 0, { when: L1 }), P('cbs', 'B-S junction capacitance', 'F', 0, { when: L1 }), P('pb', 'Junction potential', 'V', 0.8, { when: L1 }),
  P('cj', 'Bottom junction capacitance', 'F/m²', 0, { when: L1 }), P('mj', 'Bottom grading coefficient', '', 0.5, { when: L1 }), P('cjsw', 'Sidewall junction capacitance', 'F/m', 0, { when: L1 }),
  P('delta', 'Width effect on threshold', '', 0, { when: L23 }), P('vmax', 'Carrier saturation velocity', 'm/s', 0, { when: L23 }), P('xj', 'Junction depth', 'm', 0, { when: L23 }), P('nfs', 'Fast surface states', '1/cm²', 0, { when: L23 }),
  P('ucrit', 'Critical field for mobility', 'V/cm', 1e4, { when: L2 }), P('uexp', 'Mobility exponent', '', 0, { when: L2 }), P('neff', 'Channel charge coefficient', '', 1, { when: L2 }),
  P('theta', 'Mobility modulation', '1/V', 0, { when: (p: Part) => isVdmos(p) || L3(p) }), P('eta', 'Static feedback', '', 0, { when: L3 }), P('kappa', 'Saturation field factor', '', 0.2, { when: L3 }),
  // VDMOS (ngspice vdmos): gate charge, body diode, subthreshold
  P('rg', 'Gate resistance', 'Ω', 0), P('rds', 'Drain-source shunt resistance', 'Ω', Infinity, { when: isVdmos }),
  P('rq', 'Quasi-saturation resistance', 'Ω', 0, { when: isVdmos }), P('vq', 'Quasi-saturation voltage', 'V', 0, { when: isVdmos }),
  P('mtriode', 'Triode-region factor', '', 1, { when: isVdmos }), P('ksubthres', 'Subthreshold slope', 'V', 0.1, { when: isVdmos }), P('subshift', 'Subthreshold shift', 'V', 0, { when: isVdmos }),
  P('cgdmin', 'Minimum gate-drain capacitance', 'F', 2e-11, { when: isVdmos }), P('cgdmin', 'Minimum gate-drain capacitance', 'F', 0, { when: (p: Part) => L1(p) && CURVE(p) }), P('cgdmax', 'Maximum gate-drain capacitance', 'F', 2e-9, { when: isVdmos }),
  P('cgdmax', 'Maximum gate-drain capacitance', 'F', 0, { when: L1 }), P('a', 'Gate-drain capacitance curve', '', 1, { when: CURVE }),
  P('is', 'Junction saturation current', 'A', 1e-14, { when: L1 }), P('is', 'Body diode saturation current', 'A', 1e-14, { when: isVdmos }), P('n', 'Body diode emission coefficient', '', 1, { when: isVdmos }), P('rb', 'Body diode resistance', 'Ω', 0, { when: isVdmos }),
  P('cjo', 'Body diode capacitance', 'F', 5e-10, { aliases: ['cj0'], when: isVdmos }), P('vj', 'Body diode junction potential', 'V', 0.8, { when: isVdmos }), P('m', 'Body diode grading coefficient', '', 0.5, { aliases: ['mj'], when: isVdmos }),
  P('tt', 'Body diode transit time', 's', 0, { when: isVdmos }), P('bv', 'Breakdown voltage', 'V', Infinity, { when: isVdmos }), P('ibv', 'Current at breakdown', 'A', 1e-10, { when: isVdmos }),
  P('fc', 'Forward-bias capacitance coefficient', '', 0.5), P('mult', 'Parallel devices', '', 1, { aliases: ['m'], when: L1 }), P('mult', 'Parallel devices', '', 1, { when: isVdmos }),
  P('tnom', 'Model temperature', '°C', 27, { aliases: ['tref'] }), P('temp', 'Device temperature', '°C', 27),
];
MOS.push(...MOS_X, ...VDMOS_X, ...RDSON_X, ...VDMOS_DS);

/* ------------------------------------------------------------ JFET (devices/semi/jfet.rs), IGBT */
const JFET: ParamDef[] = [
  P('vto', 'Pinch-off', 'V', -2, { main: true, min: -10, max: 10, aliases: ['vt0'] }), P('beta', 'Transconductance (beta)', 'A/V²', 1e-3), P('lambda', 'Channel-length modulation', '1/V', 0),
  P('b', 'Doping tail', '', 1), P('rd', 'Drain resistance', 'Ω', 0), P('rs', 'Source resistance', 'Ω', 0), P('cgs', 'Gate-source capacitance', 'F', 0), P('cgd', 'Gate-drain capacitance', 'F', 0),
  P('pb', 'Gate junction potential', 'V', 1), P('is', 'Gate saturation current', 'A', 1e-14), P('n', 'Gate emission coefficient', '', 1), P('fc', 'Forward-bias capacitance coefficient', '', 0.5),
  P('tcv', 'VTO temperature coefficient', 'V/°C', 0), P('bex', 'Beta temperature exponent', '', 0), P('eg', 'Band gap', 'eV', 1.11),
  P('area', 'Area factor', '', 1), P('mult', 'Parallel devices', '', 1), P('tnom', 'Model temperature', '°C', 27, { aliases: ['tref'] }), P('temp', 'Device temperature', '°C', 27),
];
JFET.push(...JFET_X);
const IGBT: ParamDef[] = [
  P('vth', 'Threshold', 'V', 5, { main: true, min: 1, max: 10 }), P('kp', 'Transconductance', 'A/V²', 1), P('vce_sat', 'V_CE(sat)', 'V', 1.5),
  P('cgs', 'Gate-emitter capacitance', 'F', 0), P('cgd', 'Gate-collector capacitance', 'F', 0),
];

/* ------------------------------------------------------------ analog ICs and power blocks (devices/ics.rs) */
/* ------------------------------------------------------------ curves of the analog ICs */
const VT_CURVE: CurveSpec = {
  title: 'Output voltage against temperature', x: { label: 'Temperature', unit: '°C' }, y: { label: 'Voltage', unit: 'V' },
  hint: 'Datasheet curve of output voltage over temperature.',
  example: '-40 2.4985\n25 2.5000\n85 2.4990\n125 2.4970',
};
const TPD_OD_CURVE: CurveSpec = {
  title: 'Propagation delay against overdrive', x: { label: 'Overdrive', unit: 'V', log: true }, y: { label: 'Delay', unit: 's', log: true },
  hint: 'Datasheet output delay for each input overdrive. Empty: no delay.',
  example: '1m 800n\n5m 300n\n20m 150n\n100m 100n',
};

const railed = (p: Part) => p.variant !== '3pin';
const OPAMP: ParamDef[] = [
  P('gain', 'Open-loop gain', 'V/V', 1e5, { group: 'Dynamics', note: 'DC gain. 100 dB is 1e5.' }), P('gbw', 'Gain-bandwidth', 'Hz', 1e6, { main: true, min: 1e3, max: 1e9, group: 'Dynamics' }),
  P('slew', 'Slew rate', 'V/s', 1e6, { group: 'Dynamics', note: '1 V/µs is 1e6 V/s.' }),
  P('pm', 'Phase margin', '°', 90, { group: 'Dynamics', unset: 'single pole (90°)', min: 1, max: 90, note: 'Datasheet phase margin at unity gain, no load. Below 90° the amp can ring with a capacitive load. Empty: 90°.' }),
  P('fp2', 'Second pole', 'Hz', 1e7, { group: 'Dynamics', unset: 'from the phase margin', note: 'Used instead of the phase margin.' }),
  P('fz2', 'Zero beside the second pole', 'Hz', 1e7, { group: 'Dynamics', unset: 'none', note: 'Negative: takes phase, not gain.' }),
  P('vos', 'Offset', 'V', 0, { group: 'Offset and bias' }),
  P('vos_tc', 'Offset drift', 'µV/°C', 0, { group: 'Offset and bias', note: 'How the offset moves with temperature, from the model temperature to the device temperature.' }),
  P('temp', 'Device temperature', '°C', 25, { group: 'Offset and bias' }), P('tnom', 'Model temperature', '°C', 25, { group: 'Offset and bias', note: 'The temperature the offset is given at.' }),
  P('ib', 'Input bias current', 'A', 0, { group: 'Offset and bias', note: 'Current into each input (out of it for a negative value). 0: none.' }), P('ios', 'Input offset current', 'A', 0, { group: 'Offset and bias', note: 'Difference between the two input bias currents.' }),
  P('cmrr_db', 'Common-mode rejection', 'dB', 100, { group: 'Rejection', unset: 'ideal', min: 0, max: 200, note: 'An input common-mode change from mid-supply shifts the offset by this ratio. Empty: ideal.' }),
  P('psrr_db', 'Supply rejection', 'dB', 100, { group: 'Rejection', unset: 'ideal', min: 0, max: 200, when: railed, note: 'A change of the supply voltage from the value below shifts the offset by this ratio. Empty: ideal.' }),
  P('vs_nom', 'Supply the offset is given at', 'V', 5, { group: 'Rejection', when: railed, note: 'Used with the supply rejection.' }),
  P('rail', 'Rail headroom', 'V', 0, { group: 'Output', note: 'Headroom to each supply rail, 0 for rail-to-rail. 3-pin op-amps run on ±15 V.' }),
  P('rail_hi', 'Headroom to the + rail', 'V', 0, { group: 'Output', unset: 'same as Rail headroom', note: 'The datasheet output swing to the positive rail at the load it is given for. Empty: Rail headroom.' }),
  P('rail_lo', 'Headroom to the − rail', 'V', 0, { group: 'Output', unset: 'same as Rail headroom', note: 'The datasheet output swing to the negative rail. Empty: Rail headroom.' }),
  P('rout', 'Output resistance', 'Ω', 50, { group: 'Output' }),
  P('isc', 'Output short-circuit current', 'A', Infinity, { group: 'Output', unset: 'no limit', note: 'The most current the output sources or sinks. Empty: no limit.' }),
  P('icmr_hi', 'Input range below the + rail', 'V', 1.5, { group: 'Input', unset: 'rail to rail', note: 'How far below V+ the inputs can go. Empty: rail-to-rail.' }),
  P('icmr_lo', 'Input range above the − rail', 'V', 0, { group: 'Input', unset: 'rail to rail', note: 'How far above V− the inputs can go. Negative: below it. Empty: rail-to-rail.' }),
  P('cin', 'Input capacitance', 'F', 0, { group: 'Input', note: 'Capacitance of each input to the negative supply.' }),
  P('iq', 'Supply current', 'A', 1e-3, { when: variantNot('3pin'), group: 'Supply' }),
  P('en', 'Voltage noise', 'nV/√Hz', 0, { group: 'Noise', note: 'White input voltage noise density, used by the Noise analysis. 0: noiseless.' }),
  P('en_fc', 'Voltage noise corner', 'Hz', 0, { group: 'Noise', note: 'The frequency where the 1/f noise equals the white noise. 0: no 1/f noise.' }),
  P('inoise', 'Current noise', 'pA/√Hz', 0, { group: 'Noise', note: 'White input current noise density, at each input.' }),
];
const COMPARATOR: ParamDef[] = [
  P('hyst', 'Hysteresis', 'V', 0, { main: true, min: 0, max: 1, group: 'Input' }), P('vos', 'Input offset', 'V', 0, { group: 'Input' }),
  P('vos_tc', 'Offset drift', 'µV/°C', 0, { group: 'Input' }), P('temp', 'Device temperature', '°C', 25, { group: 'Input' }), P('tnom', 'Model temperature', '°C', 25, { group: 'Input' }),
  P('ib', 'Input bias current', 'A', 0, { group: 'Input' }),
  P('tpd', 'Rising output transition time', 's', 1e-7, { group: 'Output', note: 'Datasheet propagation delay.' }),
  P('tpd_f', 'Falling output transition time', 's', 1e-7, { group: 'Output', note: 'The same for the falling output. Default: the rising time.' }),
  { key: 'opendrain', label: 'Open drain', def: 0, options: ['0', '1'], group: 'Output' }, P('rout', 'Output resistance', 'Ω', 10, { group: 'Output' }),
  P('voh_drop', 'High level below the supply', 'V', 0, { group: 'Output', note: 'Push-pull output only.' }), P('vol', 'Low level', 'V', 0, { group: 'Output', note: 'Push-pull output only.' }),
  { key: 'tpd_od', label: TPD_OD_CURVE.title, def: '', curve: TPD_OD_CURVE, group: 'Output', note: 'Empty: no delay.' },
  P('iq', 'Supply current', 'A', 1e-4, { group: 'Supply' }),
];
// as the engines read it (devices/ics.rs reg_kind): the `kind` key, else the variant, else ldo
const regKind = (part: Part) => regKindOf(part as { variant?: string; p?: Record<string, any> });
const kindIn = (...k: string[]) => (part: Part) => k.includes(regKind(part));
const SWITCHER = ['buck', 'boost', 'buckboost', 'iso'];
/** the 4-pin isolated DC/DC (a 3-pin iso in an older file has one ground and no barrier) */
const isoReg = (part: Part) => regKind(part) === 'iso' && (part as { pins?: unknown[] }).pins?.length !== 3;
const REG: ParamDef[] = [
  { key: 'kind', label: 'Kind', def: 'ldo', options: ['ldo', 'buck', 'boost', 'buckboost', 'chargepump', 'iso', 'ref'] },
  P('vset', 'Output voltage', 'V', 5, { main: true, min: 0.5, max: 48, when: (p: Part) => !kindIn('chargepump', 'inverter', 'doubler')(p) }),
  P('mult', 'Output / input', '', -1, { when: kindIn('chargepump', 'inverter', 'doubler'), note: '−1: inverter (out = −in), 2: doubler.' }),
  P('vdo', 'Dropout', 'V', 0.3, { when: kindIn('ldo', 'ref'), unset: 'none', note: 'A reference with a dropout set needs this much input above the output. Empty on a reference: none.' }), P('psrr_db', 'PSRR', 'dB', 60, { when: kindIn('ldo', 'ref'), unset: 'off on a reference', note: 'Input ripple rejection at and above the PSRR corner: 60 dB is 1 mV per volt. On a reference: empty is off.' }),
  P('psrr_fc', 'PSRR corner', 'Hz', 159.154943, { when: kindIn('ldo', 'ref'), group: 'Rejection', unset: '159 Hz (1 ms)', note: 'Below the corner the rejection improves 20 dB per decade.' }),
  P('eff', 'Efficiency', '', 0.9, { when: (p: Part) => !kindIn('ldo', 'ref')(p) }), P('fsw', 'Switching frequency', 'Hz', 5e5, { when: kindIn(...SWITCHER) }),
  P('ripple', 'Output ripple (peak, averaged)', 'V', 0.02, { when: kindIn(...SWITCHER), note: 'Averaged block: the ripple is this set triangle, not simulated.' }),
  P('rout', 'Output resistance', 'Ω', 0.05), P('ilim', 'Current limit', 'A', 1), P('iq', 'Quiescent current', 'A', 1e-3),
  P('tau', 'Response time', 's', 2e-5), P('uvlo', 'Turn-on input voltage', 'V', 1),
  P('lnr', 'Line regulation', 'mV/V', 0, { when: (p: Part) => !kindIn('chargepump', 'inverter', 'doubler')(p), group: 'Accuracy', note: 'Line regulation: output change per volt of input. 0: none.' }),
  P('vin_nom', 'Input the output is given at', 'V', 5, { when: (p: Part) => !kindIn('chargepump', 'inverter', 'doubler')(p), group: 'Accuracy', note: 'Used with the line regulation. Default: the output voltage plus the dropout plus 1 V.' }),
  P('tc', 'Temperature coefficient', 'ppm/°C', 0, { when: (p: Part) => !kindIn('chargepump', 'inverter', 'doubler')(p), group: 'Temperature', note: 'Drift of the output voltage with temperature, around the model temperature. 0: none.' }),
  P('tc2', 'Temperature curvature', 'ppm/°C²', 0, { when: (p: Part) => !kindIn('chargepump', 'inverter', 'doubler')(p), group: 'Temperature' }),
  P('temp', 'Device temperature', '°C', 25, { group: 'Temperature' }), P('tnom', 'Model temperature', '°C', 25, { group: 'Temperature' }),
  P('en', 'Output noise', 'nV/√Hz', 0, { group: 'Noise', note: 'White output voltage noise density, used by the Noise analysis. 0: noiseless.' }),
  P('en_fc', 'Noise corner frequency', 'Hz', 0, { group: 'Noise' }),
  P('tss', 'Soft-start time', 's', 0, { group: 'Start-up', note: 'After the input comes up, the output target ramps from 0 over this time. 0: no soft start.' }),
  P('ifold', 'Foldback current', 'A', 0, { group: 'Protection', unset: 'no foldback', note: 'Foldback: the current limit at 0 V output. Empty: constant limit.' }),
  P('fu', 'Loop unity-gain frequency', 'Hz', Infinity, { when: kindIn('ldo', 'ref'), group: 'Stability', unset: 'ideal output', note: 'Turns on the regulator loop, so the output capacitor and ESR decide stability. Empty: a plain source.' }),
  P('rol', 'Open-loop output resistance', 'Ω', 100, { when: kindIn('ldo', 'ref'), group: 'Stability', note: 'The pass device resistance before the loop reduces it to the output resistance.' }),
  P('fp2', 'Second pole', 'Hz', 1e7, { when: (p: Part) => kindIn('ldo', 'ref')(p) && p.p?.fu !== undefined, group: 'Stability', note: 'The second pole of the loop. Default 10 times the unity-gain frequency.' }),
  // the isolated DC/DC: GND1 (input return) and GND2 (output return) are joined only by this barrier (devices/ics.rs Reg)
  P('r_iso', 'Isolation resistance', 'Ω', 1e9, { when: isoReg, group: 'Isolation', note: 'Between GND1 and GND2, the leakage of the isolation barrier.' }),
  P('c_iso', 'Isolation capacitance', 'F', 1e-11, { when: isoReg, group: 'Isolation', note: 'Between GND1 and GND2, the barrier capacitance that couples common-mode steps across. 0: none.' }),
];

const INL_CURVE: CurveSpec = {
  title: 'INL against code', x: { label: 'Code', unit: '', scale: 100 }, y: { label: 'Error', unit: 'LSB' },
  hint: 'Datasheet INL plot: error in LSB per code. DNL follows from it.',
  example: '0 0\n25 0.6\n50 1\n75 0.5\n100 0',
};
/** static errors shared by the ADC and the DAC */
const CONVERTER_ERRORS: ParamDef[] = [
  P('ofs_lsb', 'Offset error', 'LSB', 0, { group: 'Static errors', note: 'Added to the code. 0: none.' }),
  P('gain_err', 'Gain error', '%', 0, { group: 'Static errors', note: 'The full-scale error: the transfer slope is 1 plus this. 0: none.' }),
  P('inl', 'INL (peak bow)', 'LSB', 0, { group: 'Static errors', note: 'The integral nonlinearity as a bow with this peak at mid-scale. 0: none.' }),
  { key: 'inl_curve', label: INL_CURVE.title, def: '', curve: INL_CURVE, group: 'Static errors', note: 'Empty: only the bow above.' },
  P('dnl', 'DNL (peak)', 'LSB', 0, { group: 'Static errors', note: 'Fixed random error per code, at most half this. Same every run.' }),
];

/* ------------------------------------------------------------ voltage reference (devices/ics.rs Vref): series (out, gnd) and shunt (cathode, anode, ref) */
const shunt = (p: Part) => p.variant === 'shunt';
const series = (p: Part) => !shunt(p);
const VREF: ParamDef[] = [
  P('v', 'Voltage', 'V', 2.5, { main: true, min: 0.5, max: 10, note: 'Series: the output with no load at the reference temperature. Shunt: the voltage between the ref and anode pins that it regulates to.' }),
  P('tol', 'Initial accuracy', '%', 0, { min: 0, max: 100, group: 'Accuracy', note: 'Datasheet initial accuracy, used by Tolerance. 0: exact.' }),
  { key: 'tolDist', label: 'Accuracy distribution', def: 'gauss', options: ['gauss', 'uniform'], group: 'Accuracy', note: 'Gauss: the accuracy is the 3-sigma limit. Uniform: any value inside it is equally likely.' },
  P('rout', 'Output resistance', 'Ω', 0.1, { when: series, group: 'Load', note: 'The load regulation: the output falls by this much per amp drawn (a datasheet load regulation of 100 µV/mA is 0.1 Ω).' }),
  P('zka', 'Dynamic impedance', 'Ω', 0.02, { when: shunt, group: 'Load', unset: '0.02 Ω', note: 'Datasheet |Zka|: cathode voltage change per amp. 0.2 Ω for a TL431.' }),
  P('ilim', 'Current limit', 'A', Infinity, { group: 'Load', unset: 'no limit', note: 'Series: the most current the output sources or sinks. Shunt: the most cathode current. Empty: no limit.' }),
  P('vkmin', 'Minimum cathode-anode voltage', 'V', 1, { when: shunt, group: 'Load', note: 'Lowest cathode-anode voltage that still regulates. Default 1 V.' }),
  P('ikmin', 'Minimum cathode current', 'A', 1e-5, { when: shunt, group: 'Load', note: 'Lowest cathode current that still regulates: 1 mA for a TL431, 60 µA for a TLV431.' }),
  P('iref', 'Ref pin current', 'A', 0, { when: shunt, group: 'Load', note: 'Current into the ref pin (2 µA for a TL431). It is drawn by the divider that sets the output.' }),
  P('tc', 'Temperature coefficient', 'ppm/°C', 0, { group: 'Temperature', note: 'Datasheet temperature drift of the voltage, around the model temperature. 0: none.' }),
  P('tc2', 'Temperature curvature', 'ppm/°C²', 0, { group: 'Temperature', note: 'Second-order drift (the bow of the voltage against temperature). 0: none.' }),
  P('temp', 'Device temperature', '°C', 25, { group: 'Temperature' }), P('tnom', 'Model temperature', '°C', 25, { group: 'Temperature', aliases: ['tref'], note: 'The temperature the voltage is given at.' }),
  P('en', 'Output noise', 'nV/√Hz', 0, { group: 'Noise', note: 'White voltage noise density of the reference, used by the Noise analysis. 0: noiseless.' }),
  P('en_fc', 'Noise corner frequency', 'Hz', 0, { group: 'Noise', note: 'Where the 1/f noise equals the white noise above. 0: no 1/f noise.' }),
  P('fu', 'Loop unity-gain frequency', 'Hz', Infinity, { when: series, group: 'Stability', unset: 'ideal output', note: 'Turns on the reference loop, so an output capacitor can ring. Empty: an ideal source.' }),
  P('rol', 'Open-loop output resistance', 'Ω', 100, { when: series, group: 'Stability', note: 'Output stage resistance before the loop. Larger: more gain, less stable.' }),
  P('fgm', 'Gain-stage pole', 'Hz', Infinity, { when: shunt, group: 'Stability', unset: 'ideal gain stage', note: 'Turns on the shunt loop, so a cathode capacitor can ring. Empty: ideal.' }),
  { key: 'vt_curve', label: VT_CURVE.title, def: '', curve: VT_CURVE, group: 'Temperature', note: 'Empty: only the coefficients above.' },
  P('fp2', 'Second pole', 'Hz', 1e7, { when: (p: Part) => (series(p) && p.p?.fu !== undefined) || (shunt(p) && p.p?.fgm !== undefined), group: 'Stability', note: 'Second loop pole. Default: 10 × the unity-gain frequency, 10 MHz for shunt parts.' }),
];

/* ------------------------------------------------------------ logic (devices/logic.rs) */
const LOGIC: ParamDef[] = [
  P('vdd', 'Supply', 'V', 5, { main: true, min: 1, max: 15 }), P('tpd', 'Propagation delay', 's', 1e-8, { note: 'Used for both directions unless the two below are set.' }), P('rout', 'Output resistance', 'Ω', 50),
  P('tplh', 'Low-to-high delay', 's', 1e-8, { group: 'Timing', note: 'Datasheet tPLH. Default: the propagation delay.' }), P('tphl', 'High-to-low delay', 's', 1e-8, { group: 'Timing', note: 'Datasheet tPHL. Default: the propagation delay.' }),
  P('vil', 'Input low threshold', 'V', 2.5, { group: 'Levels', unset: 'half the supply', note: 'Low input threshold. Set both thresholds for hysteresis. Empty: half the supply.' }),
  P('vih', 'Input high threshold', 'V', 2.5, { group: 'Levels', unset: 'half the supply', note: 'An input above this reads high.' }),
  P('vol', 'Output low level', 'V', 0, { group: 'Levels', unset: '0 V', note: 'The output low voltage (VOL) at the load the datasheet gives it for. Empty: 0 V.' }),
  P('voh', 'Output high level', 'V', 5, { group: 'Levels', unset: 'the supply', note: 'The output high voltage (VOH). Empty: the supply.' }),
  P('cin', 'Input capacitance', 'F', 0, { group: 'Inputs', note: 'From each input to ground.' }),
];

/* ------------------------------------------------------------ mixed-signal blocks (devices/blocks.rs) */
// the shared digital I/O: output high level, input threshold and hysteresis, output resistance and edge time
const io = (rout = 50, tr = true): ParamDef[] => [
  P('vhi', 'Output high', 'V', 5), P('vth', 'Input threshold', 'V', 2.5, { note: 'Empty: half of Output high.' }), P('hyst', 'Input hysteresis', 'V', 0.1),
  P('rout', 'Output resistance', 'Ω', rout), ...(tr ? [P('tr', 'Edge time', 's', 1e-8)] : []),
];
const ADC: ParamDef[] = [
  P('bits', 'Bits', '', 8, { main: true, min: 1, max: 24, step: 1 }), P('fs', 'Sample rate', 'Hz', 1e5, { note: '0: convert on the rising edges of the clk pin.' }), P('vref', 'Reference (full scale)', 'V', 5),
  { key: 'arch', label: 'Architecture', def: 'sar', options: ['sar', 'sigma_delta'] }, P('tconv', 'Conversion time', 's', 5e-6), P('osr', 'Oversampling ratio', '', 64, { when: (p: Part) => p.p?.arch === 'sigma_delta' || p.p?.arch === 'sd' }),
  ...io(),
];
const DAC: ParamDef[] = [P('bits', 'Bits', '', 8, { main: true, min: 1, max: 24, step: 1 }), P('vref', 'Reference (full scale)', 'V', 5), P('tsettle', 'Settling time', 's', 1e-6), P('rout', 'Output resistance', 'Ω', 1),
  P('vhi', 'Logic high (inputs)', 'V', 5), P('vth', 'Input threshold', 'V', 2.5, { note: 'Empty: half of Logic high.' }), P('hyst', 'Input hysteresis', 'V', 0.1)];
const SH: ParamDef[] = [P('tacq', 'Acquisition time', 's', 1e-6, { main: true }), P('droop', 'Droop rate', 'V/s', 0), P('rout', 'Output resistance', 'Ω', 1),
  P('vhi', 'Logic high (ctrl)', 'V', 5), P('vth', 'Ctrl threshold', 'V', 2.5, { note: 'Empty: half of Logic high.' }), P('hyst', 'Ctrl hysteresis', 'V', 0.1)];
const VCO: ParamDef[] = [P('f0', 'Frequency at 0 V', 'Hz', 1e3, { main: true }), P('kvco', 'Gain', 'Hz/V', 1e3), P('fmin', 'Minimum frequency', 'Hz', 1), P('fmax', 'Maximum frequency', 'Hz', Infinity),
  P('duty', 'Duty cycle', '', 0.5, { min: 0.01, max: 0.99 }), P('vhi', 'Output high', 'V', 5), P('rout', 'Output resistance', 'Ω', 50), P('tr', 'Edge time', 's', 1e-8)];
const PID: ParamDef[] = [P('kp', 'Proportional gain', '', 1, { main: true }), P('ki', 'Integral gain', '1/s', 0), P('kd', 'Derivative gain', 's', 0), P('fs', 'Sample rate', 'Hz', 1e4),
  P('out_min', 'Output minimum', 'V', 0), P('out_max', 'Output maximum', 'V', 5), P('rout', 'Output resistance', 'Ω', 1), P('tr', 'Output edge time', 's', 1e-7)];
const FILTER: ParamDef[] = [{ key: 'kind', label: 'Kind', def: 'fir', options: ['fir', 'iir', 'biquad'], note: 'Coefficients: `coeffs` (FIR taps, IIR {b, a}, biquad [b0, b1, b2, a1, a2]).' },
  P('fs', 'Sample rate', 'Hz', 1e4, { main: true }), P('rout', 'Output resistance', 'Ω', 1), P('tr', 'Output edge time', 's', 1e-7)];
const LUT: ParamDef[] = [{ key: 'interp', label: 'Interpolation', def: 'linear', options: ['linear', 'cubic', 'step'] }, P('rout', 'Output resistance', 'Ω', 1)];

/* ------------------------------------------------------------ fuse (devices/ext/thermal.rs Fuse) */
const fuseLegacy = (p: Part) => !p.variant;
const fuseBlows = variantIs('veryfast', 'fast', 'slow', 'breaker');
const fuseHot = variantIs('thermal', 'thermostat');
const FUSE: ParamDef[] = [
  P('irated', 'Rated current', 'A', 1, { main: true, min: 0.05, max: 100, when: (p: Part) => !fuseLegacy(p) && !fuseHot(p) }),
  P('itrip', 'Trip current', 'A', 1, { min: 0.01, max: 100, when: (p: Part) => !fuseHot(p), note: 'Minimum fusing current. Default: 1.6 × rating very fast, 1.9 × fast and slow, 1.3 × breaker.' }),
  P('i2t', 'Melting I²t', 'A²s', 0.7, { when: fuseBlows }), P('imag', 'Instant trip current', 'A', 10, { when: variantIs('breaker') }),
  P('r', 'Cold resistance', 'Ω', 0.1), P('r_hot', 'Hot / cold resistance', '', 4, { when: (p: Part) => !fuseLegacy(p) }), P('vrated', 'Rated voltage', 'V', 250, { when: (p: Part) => !fuseLegacy(p) }),
  P('t_open', 'Opening temperature', '°C', 98, { when: fuseHot }), P('t_close', 'Closing temperature', '°C', 83, { when: variantIs('thermostat') }), P('t_amb', 'Ambient temperature', '°C', 25, { when: fuseHot }),
  P('rth', 'Thermal resistance', '°C/W', 50, { when: variantIs('thermostat') }), P('tau_th', 'Thermal time constant', 's', 10, { when: variantIs('thermostat') }),
  P('k_body', 'Body share of the heat path', '', 0, { when: fuseBlows, min: 0, max: 0.95, note: 'Time-lag fuses: the slow body (end caps, glass) the element warms. 0 = one thermal node. Default 0.3 slow, 0 otherwise.' }),
  P('tau_body', 'Body time constant', 's', 200, { when: fuseBlows }), P('ibreak', 'Breaking capacity', 'A', Infinity, { when: fuseBlows, unset: 'no check', note: 'Datasheet interrupting rating. Warns when the fault current is higher. Empty: no check.' }),
  P('t_arc', 'Arcing time', 's', 0, { when: fuseBlows, note: 'Time the current takes to fall once the element melts (clearing I²t = melting + arcing). 0: 1 µs.' }),
  P('roff', 'Open resistance', 'Ω', 1e9), { key: 'blown', label: 'Starts blown', def: 0, options: YES_NO },
];

/* ------------------------------------------------------------ 555 timer (devices/ics.rs Timer555) */
const TIMER555: ParamDef[] = [
  P('rdiv', 'Divider resistor (each of 3)', 'Ω', 5000, { group: 'Thresholds', note: 'The three equal resistors that set the 2/3 and 1/3 supply levels. They also load the control pin.' }),
  P('kthr', 'Threshold level', '', 1, { group: 'Thresholds', note: 'Of the control voltage (2/3 of the supply with the control pin open). The output goes low above it.' }),
  P('ktrig', 'Trigger level', '', 0.5, { group: 'Thresholds', note: 'Of the control voltage (1/3 of the supply). The output goes high below it.' }),
  P('vreset', 'Reset threshold', 'V', 0.7, { group: 'Thresholds' }),
  P('ithr', 'Threshold pin current', 'A', 0, { group: 'Inputs', note: 'Current into the threshold pin (0.1 µA typical). It matters with timing resistors of megohms.' }),
  P('itrig', 'Trigger pin current', 'A', 0, { group: 'Inputs', note: 'Current into the trigger pin (0.5 µA typical).' }),
  P('voh_drop', 'High-level drop below the supply', 'V', 1.7, { group: 'Output' }), P('vol', 'Low level', 'V', 0.1, { group: 'Output' }), P('rout', 'Output resistance', 'Ω', 10, { group: 'Output' }),
  P('rdis', 'Discharge on resistance', 'Ω', 10, { group: 'Output' }), P('tpd', 'Output edge time', 's', 1e-7, { group: 'Output' }), P('iq', 'Supply current', 'A', 3e-3, { group: 'Supply' }),
];

IGBT.push(...IGBT_X);

export const DEV_PARAMS: Record<string, ParamDef[]> = {
  diode: DIODE, led: LED, npn: BJT, pnp: BJT, nmos: MOS, pmos: MOS, njf: JFET, pjf: JFET, igbt: IGBT,
  timer555: TIMER555, timer556: TIMER555, opamp: OPAMP, comparator: COMPARATOR, reg: REG, fuse: FUSE, vref: VREF,
  not: LOGIC, and: LOGIC, or: LOGIC, nand: LOGIC, nor: LOGIC, xor: LOGIC, dff: LOGIC, counter4: LOGIC, jkff: LOGIC, tff: LOGIC, dlatch: LOGIC, srlatch: LOGIC,
  adc: [...ADC, ...CONVERTER_ERRORS], dac: [...DAC, ...CONVERTER_ERRORS], sh: SH, vco: VCO, pid: PID, filter: FILTER, lut: LUT,
  pfd: io(), divider: [P('n', 'Divide by', '', 2, { main: true, min: 1, max: 1024, step: 1 }), ...io()], deadtime: [P('td', 'Dead time', 's', 1e-7, { main: true }), ...io()],
  softstart: [P('vset', 'Final voltage', 'V', 1, { main: true }), P('tss', 'Ramp time', 's', 1e-3), P('tdis', 'Discharge time', 's', 1e-5), ...io()],
  uvlo: [P('von', 'Turn-on voltage', 'V', 4.5, { main: true }), P('voff', 'Turn-off voltage', 'V', 4), P('tpd', 'Delay', 's', 1e-7), ...io()],
  ocp: [P('vth', 'Trip voltage', 'V', 0.1, { main: true }), P('tdelay', 'Trip delay', 's', 1e-6), { key: 'latch', label: 'Latch off', def: 1, options: YES_NO }, P('tretry', 'Retry time', 's', 1e-3, { note: 'Used when Latch off is No.' }),
    { key: 'invert', label: 'Active-low output', def: 0, options: YES_NO }, P('vhi', 'Output high', 'V', 5), P('rout', 'Output resistance', 'Ω', 50), P('tr', 'Edge time', 's', 1e-8)],
};

/** The default the engine uses for `key` of this part when the part does not set it (it can depend on the variant and
 *  on other parameters: an LED's colour, a fuse's rating, an ADC's output level). */
export function engineDefault(part: Part, d: ParamDef): number | string {
  const t = part.type, k = d.key;
  if (k.startsWith('lm_')) return lossDefault(part, k) ?? d.def;
  if (t === 'diode' && part.variant === 'tvs_bi') { if (k === 'bv') return 6.8; if (k === 'cjo') return 100e-12; }
  if (t === 'led' && (k === 'is' || k === 'n' || k === 'rs')) { const [is, n, rs] = ledDefaults(part.p?.color); return k === 'is' ? is : k === 'n' ? n : rs; }
  if (t === 'nmos' || t === 'pmos') {
    const pm = t === 'pmos';
    if (isVdmos(part)) {
      if (k === 'vto') return pm ? -3 : 3;
      if (k === 'kp') return pm ? 10 : 20;
      if (k === 'lambda') return 0;
      if (k === 'cgs') return 1.4e-9;
      if (k === 'vdmos') return 1;
    }
    if (k === 'vto') return part.variant === 'dep' ? (pm ? 2 : -2) : pm ? -2 : 2;
    if (k === 'bodyDiode') return ['power', 'gan', 'sic'].includes(part.variant ?? '') ? 1 : 0;
    if (k === 'mjsw') return level(part) === 1 ? 0.5 : 0.33;
  }
  if ((t === 'njf' || t === 'pjf') && k === 'vto') return t === 'pjf' ? 2 : -2;
  if ((t === 'npn' || t === 'pnp') && k === 'cn') return t === 'pnp' ? 2.2 : 2.42;
  if ((t === 'npn' || t === 'pnp') && k === 'd') return t === 'pnp' ? 0.52 : 0.87;
  if (t === 'pot' && k === 'r_end') return Number((0.005 * num(part, 'r', 1e4)).toPrecision(4));
  if (['not', 'and', 'or', 'nand', 'nor', 'xor', 'dff', 'counter4', 'jkff', 'tff', 'dlatch', 'srlatch'].includes(t)) {
    if (k === 'tplh' || k === 'tphl') return num(part, 'tpd', 1e-8);
    if (k === 'vil' || k === 'vih') return num(part, 'vdd', 5) / 2;
    if (k === 'voh') return num(part, 'vdd', 5);
  }
  // a power block with no `kind` runs as its variant (D07), so its Kind field shows that
  if (t === 'reg' && k === 'kind') return regKind(part);
  if (t === 'opamp' && (k === 'rail_hi' || k === 'rail_lo')) return num(part, 'rail', 0);
  if (t === 'comparator' && k === 'tpd_f') return num(part, 'tpd', 1e-7);
  if (t === 'reg' && k === 'vin_nom') return num(part, 'vset', 5) + num(part, 'vdo', 0.3) + 1;
  if ((t === 'vref' || t === 'reg') && k === 'fp2') return t === 'vref' && part.variant === 'shunt' ? 1e7 : 10 * num(part, 'fu', 1e6);
  if (t === 'reg' && k === 'mult') return part.p?.kind === 'doubler' ? 2 : -1;
  if (t === 'fuse' && part.variant) {
    const ir = num(part, 'irated', 1);
    if (k === 'r') return Number((0.1 / Math.pow(ir, 1.3)).toPrecision(4));
    // per family, as thermal.rs fuse_family
    const fam = part.variant === 'veryfast' ? [1.6, 0.15, 0, 0] : part.variant === 'fast' ? [1.9, 0.7, 0, 0] : part.variant === 'slow' ? [1.9, 6.5, 0.3, 200] : part.variant === 'breaker' ? [1.3, 20, 0, 0] : [1.5, 20, 0, 0];
    if (k === 'itrip') return fam[0] * ir;
    if (k === 'i2t') return fam[1] * ir * ir;
    if (k === 'k_body') return fam[2];
    if (k === 'tau_body') return fam[3];
    if (k === 'imag') return 10 * ir;
    if (k === 't_open') return part.variant === 'thermostat' ? 70 : 98;
    if (k === 't_close') return num(part, 't_open', part.variant === 'thermostat' ? 70 : 98) - 15;
  } else if (t === 'fuse' && k === 'r') return 0.01;
  // blocks: digital I/O levels follow vhi; ADC conversion time follows the sample rate; VCO limits follow f0
  const vhi = num(part, 'vhi', 5);
  if (['adc', 'dac', 'sh', 'pfd', 'divider', 'deadtime', 'softstart', 'uvlo'].includes(t)) {
    if (k === 'vth') return vhi / 2;
    if (k === 'hyst') return Number((0.02 * Math.abs(vhi)).toPrecision(4));
    if (k === 'vref' && (t === 'adc' || t === 'dac')) return vhi;
  }
  if (t === 'adc' && k === 'tconv') { const fs = num(part, 'fs', 1e5); return fs > 0 ? 0.5 / fs : 0; }
  if (t === 'vco' && k === 'fmin') return Number((1e-3 * Math.max(Math.abs(num(part, 'f0', 1e3)), 1)).toPrecision(4));
  if (t === 'uvlo' && k === 'voff') return num(part, 'von', 4.5) - 0.5;
  if ((t === 'pid' || t === 'filter') && k === 'tr') return Math.min(0.01 / Math.max(num(part, 'fs', 1e4), 1e-9), 1e-7);
  return d.def;
}
