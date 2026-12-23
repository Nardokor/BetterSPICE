// Part IV: the device reference. Every placeable device with every parameter: unit, default, range, where the value comes from.
// Facts from the engine source (crates/bs-engine/src/devices, params.rs) and the editor catalogue (ui/src/editor/symbols).
import { fig, pair, tbl, k, note, steps, bullets, example, params, fields, ref, code, esc } from '../lib.mjs';
import { digitalExt } from './devices-ext.mjs';
export { other, tline, sensorsCh, power, boardCh, ifaceCh } from './devices-ext.mjs';
export { catalogue } from './catalogue.mjs';

/** One device: a heading, a facts table (type, key, pins, variants, class), a description, the parameter table and notes. */
const dev = ({ name, type, key, pins, variants, cls, prefix }, intro, rows, after = '') => `
<h3>${name}</h3>
${tbl(['Type', 'Key', 'Pins', 'Variants', 'Class'], [[`<code>${esc(type)}</code>${prefix ? ` <span class="dim">(${prefix})</span>` : ''}`, key ? k(key) : '<span class="dim">library</span>', pins, variants ?? '<span class="dim">none</span>', cls ?? 'exact']], 'facts')}
${intro}
${rows?.length ? params(rows) : ''}
${after}`;

const SRC = {
  insp: 'Default, inspector', imp: 'Default, inspector, board import', file: 'File or All parameters only', card: 'Vendor model card, All parameters tab',
  q: 'Default, inspector, Quick model', all: 'Default, inspector, Quick model, board import',
};

// ------------------------------------------------------------------ common introduction
const howToRead = () => `
<p>Each device below has a facts line and a parameter table.</p>
${tbl(['Column', 'Meaning'], [
  ['Type', 'The device type in the circuit file and the AI tools, and the designator prefix.'],
  ['Key', 'The key that places it. "library" means it’s placed from the library or the Place menu.'],
  ['Pins', 'The pins in order. The order matters for the pin map of a vendor model.'],
  ['Variants', 'Symbol styles and physics variants. Most variants only change the symbol. Where a variant changes the behaviour, its description states the change.'],
  ['Class', '<b>exact</b>: the same equations as ngspice, compared point by point. <b>approximate</b>: a behavioural model, measured against a reference (' + ref('concepts#Exact and approximate') + ').'],
  ['Package and rating', 'Resistors, potentiometers and shunts, capacitors, inductors, diodes, LEDs and zeners have a <b>Package</b> list and a rating field in the inspector (power in W, working voltage, rated current, or maximum forward current and reverse voltage). A package fills in its typical rating. The ratings are notes on the part: the engines and the SPICE export never see them. When the part’s reading goes over its rating (live, paused or while scrubbing) the part pulses red on the canvas, the inspector shows the warning, and its Measurements row is marked. A part with no rating is never warned about.'],
  ['Parameter, Key, Unit', 'The label in the inspector, the key used in the file, in a parameter step (<code>R1.r</code>) and by AI agents, and the unit.'],
  ['Default', 'The value the engine uses when the part doesn’t set one. A part placed from the library can carry its own starting value, given in the text.'],
  ['Range', 'Values outside the range are refused with <code>E_PARAM</code>, for example <i>"R1 parameter r = 0 is out of range, allowed > 0."</i>'],
  ['Value comes from', 'Where the value can be set: the default, the inspector (typed or with a slider), the Quick model fit, a vendor model card, a part file, or a board import. Every parameter can also be set in the All parameters tab and by an AI agent.'],
])}
<p>Numbers in a circuit file are plain SI values. Text with a suffix (<code>"4.7k"</code>) is accepted too. A key that is missing takes its default. A key the device doesn’t know is kept in the file and ignored.</p>
<h3>Typical values in the inspector</h3>
<p>For a part with no model, the inspector shows typical values for its variant where the part doesn’t set a key, for example a Schottky diode's saturation current. These values are shown, not stored: the part simulates with the engine default until you type a value, assign a model or apply a Quick model. The tables give the engine default.</p>
<p>The Zener, Schottky, TVS and varactor diode variants start with the values their name promises, for example a Zener with a 5.1 V breakdown (bv 5.075 V at 5 mA). Set your own with the inspector, a model or Quick model.</p>
`;

// ------------------------------------------------------------------ passives
export const passive = () => howToRead() + `
${dev({ name: 'Resistor', type: 'res', key: 'R', pins: '1, 2', prefix: 'R' }, '<p>An ideal resistor: current = (V1 - V2) / r.</p>',
  [['Resistance', 'r', 'Ω', '1 kΩ', '> 0. Slider 0.1 Ω to 10 MΩ.', SRC.all, 'Values below 1 nΩ are raised to 1 nΩ.'],
   ['Temperature coefficients', 'tc1, tc2', '1/°C, 1/°C²', '0', 'any', SRC.insp, 'The value is multiplied by 1 + tc1·ΔT + tc2·ΔT², ΔT = temp - tnom. Used by the operating point, every analysis and the ngspice export.'],
   ['Temperature, reference', 'temp, tnom', '°C', '27, 27', 'any', SRC.insp, ''],
   ['Voltage coefficients', 'vc1, vc2', '1/V, 1/V²', '0', 'any', SRC.insp, 'R(v) = r (1 + vc1·v + vc2·v²), v across the resistor. The factor is held at 0.001 or more.'],
   ['Series inductance, parallel capacitance', 'esl, cp', 'H, F', '0', '≥ 0', SRC.insp, 'Parasitics of the whole part.']],
  note('No 0 Ω resistor.', 'r = 0 is refused. For a link use a wire, a net label or a very small resistance such as 1 µΩ.'))}
${dev({ name: 'Capacitor', type: 'cap', key: 'C', pins: '1, 2', prefix: 'C', variants: 'ideal, ceramic, polarized (electrolytic), tantalum, polymer, film, trimmer, safety X, safety Y. Supercap is a separate model (' + ref('dev-board#Batteries and supercapacitors') + ').' },
  '<p>An ideal capacitor, i = C dV/dt, with an optional series resistance. Open in a DC operating point. A part placed from the library starts at 10 µF.</p>',
  [['Capacitance', 'c', 'F', '1 µF', '> 0. Slider 1 pF to 1 F.', SRC.all, ''],
   ['ESR', 'esr', 'Ω', '0', '≥ 0', SRC.q, 'Equivalent series resistance. Above 0 it adds an internal node.'],
   ['Series inductance', 'esl', 'H', '0', '≥ 0', SRC.insp, 'Equivalent series inductance. It makes the capacitor self-resonate.'],
   ['Leakage resistance', 'rleak', 'Ω', 'none', '> 0', SRC.insp, 'Insulation resistance across the capacitor itself, after the ESR.'],
   ['Capacitance against DC bias', 'cbias', 'curve', 'none', 'points', SRC.insp, 'Curve editor. Small-signal capacitance = c × ratio at the bias. The charge follows the curve, so a large signal sees the same capacitance. Flat beyond the ends.'],
   ['DC-bias loss, rated voltage', 'dc_bias, vrated', '-, V', '0, 50', 'dc_bias 0 to 0.95', SRC.insp, 'A ceramic capacitor without a curve: C(V) = c (1 - dc_bias (V / vrated)²) up to vrated, held at c (1 - dc_bias) beyond it. A <b>cbias</b> curve wins.'],
   ['Trimmer range and position', 'cmin, cmax, pos', 'F, F, -', '0, none, 0.5', 'pos 0 to 1', SRC.insp, 'Trimmer: C = cmin + pos (cmax - cmin) when cmax is set, else c.'],
   ['Temperature coefficients', 'tc1, tc2', '1/°C, 1/°C²', '0', 'any', SRC.insp, 'The value is multiplied by 1 + tc1·ΔT + tc2·ΔT², ΔT = temp - tnom. Used by the operating point, every analysis and the ngspice export.'],
   ['Temperature, reference', 'temp, tnom', '°C', '27, 27', 'any', SRC.insp, ''],
   ['Initial voltage', 'ic', 'V', 'none', 'any', SRC.file, 'Voltage at t = 0. When any capacitor or inductor sets ic, a transient skips the operating point and starts from these values, like ngspice <code>uic</code>. The live simulation does the same. Shown as Initial voltage under All N parameters. It reads 0 while unset.']],
  '<p>Quick model also takes ESL, which the engine now simulates. The DC-bias curve and the temperature coefficients are in the inspector, with the curve editor for the bias curve.</p>')}
${dev({ name: 'Inductor', type: 'ind', key: 'L', pins: '1, 2', prefix: 'L', variants: 'ideal, power, rf, adjustable' },
  '<p>An inductor with winding resistance: V = dcr · i + L di/dt. A short in DC. A part placed from the library starts at 10 mH.</p>',
  [['Inductance', 'l', 'H', '1 mH', '> 0. Slider 1 nH to 10 H.', SRC.all, ''],
   ['Winding resistance', 'dcr', 'Ω', '0', '≥ 0', SRC.q, 'Series resistance in the same branch.'],
   ['Winding capacitance, parallel resistance', 'cp, rp', 'F, Ω', '0, none', '≥ 0', SRC.insp, ''],
   ['Self-resonant frequency', 'srf', 'Hz', 'none', '> 0', SRC.insp, 'Sets cp = 1 / (L (2π·srf)²) when cp is not given.'],
   ['Inductance against current', 'lisat', 'curve', 'none', 'points', SRC.insp, 'Curve editor. Small-signal inductance = l × ratio at the current. The flux follows the curve.'],
   ['Saturation current', 'isat', 'A', 'none', '> 0', SRC.insp, 'L(i) = l / (1 + (i / isat)²), the flux its integral. A <b>lisat</b> curve wins.'],
   ['Temperature coefficients', 'tc1, tc2', '1/°C, 1/°C²', '0', 'any', SRC.insp, 'The value is multiplied by 1 + tc1·ΔT + tc2·ΔT², ΔT = temp - tnom. Used by the operating point, every analysis and the ngspice export.'],
   ['Temperature, reference', 'temp, tnom', '°C', '27, 27', 'any', SRC.insp, ''],
   ['Initial current', 'ic', 'A', 'none', 'any', SRC.file, 'Current at t = 0, used as for the capacitor.']],
  '<p>The saturation current <b>isat</b> (from Quick model or typed) makes the inductance fall as L / (1 + (i / isat)²), and a saturation curve (<b>lisat</b>) wins over it. Without either the inductor stays linear. An inductor with dcr = 0 in parallel with a voltage source is a loop (<code>E_VSRC_LOOP</code>): give it a small dcr.</p>')}
${dev({ name: 'Potentiometer', type: 'pot', pins: '1 (A), 2 (B), wiper', prefix: 'RV', variants: 'lin, log (audio A), rlog (reverse log C), trimmer, slide, rheostat' },
  '<p>Two resistors, A to wiper and wiper to B, set by the wiper position. The <b>log</b> and <b>rlog</b> variants change the taper: log gives f = (10<sup>2·pos</sup> - 1) / 99. The other variants are linear. The inspector shows <b>A to wiper</b> and <b>Wiper to B</b> live.</p>',
  [['Total resistance', 'r', 'Ω', '10 kΩ', '> 0. Slider 10 Ω to 10 MΩ.', SRC.insp, 'Track resistance.'],
   ['Wiper position', 'pos', '', '0.5', '0 to 1', SRC.insp, '0 is the wiper at A, 1 at B. Drag the slider while the circuit runs.'],
   ['End resistance', 'r_end', 'Ω', '0.5 % of r', '≥ 0', SRC.file, 'Added to both sides, so neither segment reaches zero.']],
  fig('insp-pot', 'A potentiometer in the inspector: the two segment resistances update as the wiper moves.', 'narrow'))}
${dev({ name: 'Transformer', type: 'xfmr', key: 'Alt+T', pins: 'p1, p2, s1, s2', prefix: 'T', variants: 'standard, centre tap, coupled L (symbols)' },
  '<p>Two coupled inductors: L1 = lp, L2 = lp · ratio², mutual inductance M = k · lp · ratio. Dots at p1 and s1. Each winding has a fixed 1 µΩ resistance so DC is well defined. There’s no core loss or winding resistance parameter. Multi-winding transformers are a separate model (' + ref('dev-board#Analog building blocks') + ').</p>',
  [['Primary inductance', 'lp', 'H', '1 mH', '> 0', SRC.insp, 'L1. The magnetising inductance seen from the primary.'],
   ['Turns ratio', 'ratio', '', '1', '> 0. Slider 0.01 to 100.', SRC.insp, 'Ns / Np. Open-circuit voltage ratio ≈ k · ratio.'],
   ['Coupling', 'k', '', '0.999', '0 to 1 (used up to 0.999999)', SRC.insp, 'Coupling coefficient. 1 - k sets the leakage inductance.']])}
<p>For switching supplies there is a second transformer, <b>Transformer with windings and taps</b> (type <code>xfmr_wdg</code>, from the library). Its pins and symbol come from a list of windings (primary, secondary, auxiliary, reset), each with any number of taps, a turns count per section and a dot. The inspector has a winding editor; the magnetising side is given as Lp, as AL, or from the core and its air gap, with optional leakage, winding resistance, capacitance, core loss and a saturating core. Changing the windings keeps every pin that keeps its name, with its wires. A new tap starts unconnected and a removed one leaves its wire with a free end. It runs live and in Simulate, and the two agree. The formulas are in <code>docs/TRANSFORMER.md</code>.</p>
${dev({ name: 'Wire (length, gauge)', type: 'wireseg', pins: '1, 2', prefix: 'W', cls: 'approximate' },
  '<p>A real wire: its DC resistance and self-inductance from its length, size, material and temperature. R = ρ(T) · length / area, with copper 1.724 x 10<sup>-8</sup> Ω·m and aluminium 2.82 x 10<sup>-8</sup> Ω·m at 20 °C. L = 2 x 10<sup>-7</sup> · length · (ln(2 · length / r) - 0.75). No skin effect and no return path: for a cable with a return conductor use a transmission line.</p>',
  [['Length', 'len', 'm', '1', '> 0', SRC.insp, ''],
   ['Cross-section', 'mm2', 'mm²', '0.5', '> 0', SRC.insp, 'Wins over AWG and diameter. The metric picker offers 0.14 to 120 mm².'],
   ['AWG', 'awg', 'gauge', '', '-3 (0000) to 60', 'Inspector picker (converted to mm²)', 'Diameter = 0.127 mm · 92<sup>(36 - n)/39</sup>.'],
   ['Diameter', 'd', 'm', '0.8 mm', '> 0', SRC.file, 'Used when neither mm2 nor awg is set.'],
   ['Material', 'material', '', 'cu', 'cu, al', SRC.insp, 'Copper or aluminium.'],
   ['Temperature', 'temp', '°C', '20', 'any', SRC.insp, 'Resistance rises 0.393 % per °C for copper.']],
  fig('insp-wire', 'A 2 m, 1.5 mm² copper wire carrying 3 A: diameter, AWG, resistance and the drop computed live.', 'narrow'))}
`;

// ------------------------------------------------------------------ sources
export const sources = () => `
<p>Every voltage source has a <b>+</b> and a <b>-</b> pin and forces V(+) - V(-). Every current source drives its current out of the <b>+</b> pin into the circuit and back in at <b>-</b>. A source delivering power shows a negative current at its + pin, because pin currents are measured into the part.</p>
<h3>Changing the source type</h3>
<p>The inspector's <b>Source type</b> list turns a source into another kind in place, keeping its pins and wires: DC voltage, Sine (AC), Square, Function generator, Pulse, PWL, Battery, DC current, Sine current, Function generator current. Levels and frequency carry over as far as the new waveform allows. Every source shows a live preview of its waveform. A battery keeps its chemistry and never gets pinned to a made-up voltage.</p>
${pair('insp-sine', 'A sine source: amplitude, frequency, offset and phase, with the preview.', 'insp-funcgen', 'A function generator set to a 30 % square wave.')}
<h3>How sources behave in each analysis</h3>
${tbl(['Analysis', 'Behaviour'], [
  ['Operating point', 'The value at t = 0: sine = offset + amp · sin(phase), pulse = low level, PWL = first point.'],
  ['Transient', 'The full waveform. Pulse, square, function generator and PWL corners are exact breakpoints, so edges are never skipped. A sine limits the timestep to a twentieth of its period.'],
  ['AC sweep', 'The source chosen as input gets 1 V (or 1 A) at 0°, whatever its own parameters. Other sources are at their DC value.'],
  ['DC sweep', 'The swept source becomes a DC value. For a sine, the offset is swept. A battery cannot be swept.'],
])}
${dev({ name: 'DC voltage source', type: 'vdc', key: 'V', pins: '+, -', prefix: 'V' }, '',
  [['Voltage', 'v', 'V', '5', 'any. Slider -50 to 50 V.', SRC.imp, 'V(+) - V(-).'],
   ['Series resistance', 'rs', 'Ω', '0', '≥ 0', SRC.insp, 'A real source: a resistor in the + lead. A battery keeps its own r.'],
   ['AC magnitude, phase', 'ac_mag, ac_phase', 'V, °', '1, 0', 'any', SRC.insp, 'The drive when this is the source an AC analysis sweeps. Noise, loop gain and pole-zero ignore them, as ngspice does.']],
  '<p>Two voltage sources in parallel, or one shorted, are refused before the run (<code>E_VSRC_LOOP</code>, <code>E_VSRC_SHORT</code>).</p>')}
${dev({ name: 'Sine source', type: 'vsin', key: 'A', pins: '+, -', prefix: 'V' }, '<p>v(t) = offset + amp · sin(2π · freq · t + phase).</p>',
  [['Amplitude (peak)', 'amp', 'V', '5', 'any. Slider 0 to 400 V.', SRC.insp, 'Peak, not peak to peak or RMS. 230 V RMS mains is 325 V peak.'],
   ['Frequency', 'freq', 'Hz', '50', '0 to 10<sup>15</sup>. Slider 0.1 Hz to 10 MHz.', SRC.insp, ''],
   ['Damping', 'theta', '1/s', '0', 'any', SRC.insp, 'Amplitude × exp(-theta (t - delay)), as the SPICE SIN source.'],
   ['DC offset', 'offset', 'V', '0', 'any', SRC.insp, ''],
   ['Phase', 'phase', '°', '0', 'any', SRC.insp, ''],
   ['Start delay', 'delay', 's', '0', '≥ 0', SRC.insp, 'The source holds its starting value (offset + amp · sin(phase)) until then, with no jump. Like SIN TD in SPICE.']])}
${dev({ name: 'Pulse source', type: 'vpulse', key: 'Alt+A', pins: '+, -', prefix: 'V' }, '<p>The SPICE pulse: low, a linear rise, high for the width, a linear fall, low until the end of the period.</p>',
  [['Low (initial)', 'v1', 'V', '0', 'any', SRC.insp, 'Level before the delay and between pulses.'],
   ['High (pulsed)', 'v2', 'V', '5', 'any', SRC.insp, ''],
   ['Start delay', 'delay', 's', '0', '≥ 0', SRC.insp, 'Time before the first rising edge.'],
   ['Rise time', 'rise', 's', '1 ns', '≥ 0 (used ≥ 1 ps)', SRC.insp, ''],
   ['Fall time', 'fall', 's', '1 ns', '≥ 0 (used ≥ 1 ps)', SRC.insp, ''],
   ['Pulse width', 'width', 's', '5 µs', '≥ 0', SRC.insp, 'Time at the high level between the end of the rise and the start of the fall.'],
   ['Period', 'period', 's', '10 µs', '≥ 1 fs', SRC.insp, 'If rise + width + fall is longer, the pulse is cut at the period and the run warns <code>W_PARAM</code>.'],
   ['Duty cycle', '(from width)', '%', '50 %', '0 to what the edges leave', SRC.insp, 'Not stored: the high time at the 50 % level over the period, (width + (rise + fall) / 2) / period. A typed duty sets the width, and the period and edges stay.']],
  '<p>The Inspector shows <b>Duty cycle</b> with its slider under <b>Pulse width</b> (from 1.0.0), so a PWM signal of duty D needs no arithmetic: type D, and the width becomes D · period - (rise + fall) / 2. A duty the edges leave no room for is refused with the limit. The label reads like <code>0 V–5 V · 1 kHz · 27 %</code>.</p>' + fig('insp-pulse-duty', 'A 1 kHz pulse with a 260 µs width: Duty cycle reads 26.1 % with its slider under Pulse width.', 'narrow') +
  '<p>A pulse that doesn’t fit in its period is cut off when the next period starts, so it never settles back to the low level. The run gives a <code>W_PARAM</code> warning that names the numbers and the fix: <i>"V2: rise 1 µs + width 9 µs + fall 1 µs = 11 µs is longer than the period 10 µs; each pulse is cut off when the next period starts …"</i>, then <i>"Make V2 width at most 8 µs (period − rise − fall), or the period at least 11 µs."</i> When the two edges alone are longer than the period, the fix says to shorten them. A negative delay, rise, fall or width is still an <code>E_PARAM</code> error that names the key and <code>&gt;= 0</code>.</p>')}
${dev({ name: 'Square wave source', type: 'vsquare', pins: '+, -', prefix: 'V', cls: 'approximate' }, '<p>A square wave with fixed edges of 1 ns or a thousandth of the period, whichever is shorter, and an optional start delay. For phase or slow edges use the function generator.</p>',
  [['Low level', 'vlo', 'V', '0', 'any', SRC.insp, ''], ['High level', 'vhi', 'V', '5', 'any', SRC.insp, ''],
   ['Frequency', 'freq', 'Hz', '1 kHz', '> 0', SRC.insp, ''], ['Duty cycle', 'duty', '% (stored 0 to 1)', '50 %', '0 to 1', SRC.insp, 'High time at the 50 % level.'],
   ['Start delay', 'delay', 's', '0', '≥ 0', SRC.insp, 'The output stays low until then.']])}
${dev({ name: 'Function generator', type: 'vfunc', pins: '+, -', prefix: 'V', cls: 'approximate', variants: 'square, sine, triangle, sawtooth (the waveform)' },
  '<p>A bench function generator. The variant is the waveform, chosen with the Square, Sine, Triangle and Sawtooth buttons. The current version, <code>ifunc</code>, is the same with <b>ipp</b> in amps (default 2 mA, centred).</p>',
  [['Frequency', 'freq', 'Hz', '1 kHz', '> 0', SRC.insp, ''],
   ['Amplitude (peak to peak)', 'vpp', 'V', '5', 'any (magnitude used)', SRC.insp, ''],
   ['Levels', 'levels', '', 'From 0', 'From 0, Centred on 0, Custom offset', SRC.insp, 'Presets for the offset. From 0: 0 to vpp. Centred: ± vpp/2. Custom: around the DC offset you typed.'],
   ['DC offset (mid level)', 'offset', 'V', '0', 'any', SRC.insp, 'Always shown, with the mid level the waveform has now (2.5 V for 5 Vpp from 0). Typing a value sets Levels to Custom offset: 1 V offsets the wave by 1 V.'],
   ['Duty cycle / Symmetry', 'duty', '% (stored 0 to 1)', '50 %', '0 to 1', SRC.insp, 'Square: high time. Triangle: the rising fraction. Not used by sine and sawtooth.'],
   ['Rise time', 'rise', 's', '1 ns', '≥ 0 (up to 45 % of the period)', SRC.insp, 'Square edges.'],
   ['Fall time', 'fall', 's', '1 ns (sawtooth: period / 1000)', '≥ 0', SRC.insp, 'Square falling edge, or the sawtooth flyback.'],
   ['Phase', 'phase', '°', '0', 'any', SRC.insp, 'A positive phase advances the waveform.'],
   ['Start delay', 'delay', 's', '0', '≥ 0', SRC.insp, 'Every waveform, the sine too, holds its starting level until then and then starts its first period.']])}
${dev({ name: 'Piecewise-linear source', type: 'vpwl', pins: '+, -', prefix: 'V' },
  '<p>Straight lines between time and value points. Before the first point the first value holds, after the last the last value holds. Two points at the same time make a step. The points are sorted by time. The inspector shows them as a table, under a preview of the waveform.</p>' +
  tbl(['In the table', 'What it does'], [
    ['A cell', 'Type a time or a value, with units such as <code>1ms</code> or <code>5V</code>. Enter or Tab applies, Esc puts the stored value back.'],
    ['<b>+</b>', 'Adds a point after the last one.'],
    ['<b>×</b> on a row', 'Deletes the point. At least one point stays.'],
    ['<b>Edit as text</b>', 'The same points as text, one per line (<code>1ms 5V</code>) or separated by commas (<code>0 0, 1m 5, 2m 5, 3m 0</code>). Press Ctrl+Enter or click away to apply.'],
    ['Right-click the source, <b>Edit points…</b>', 'Opens the inspector with the first cell of the table selected.'],
  ], 'fields') +
  '<p>Undo, and an AI agent\u2019s edits, show in the table at once.</p>' +
  '<p>Under the table, <b>Time offset</b> starts the whole list later (the first value holds until then), and <b>Repeat the points</b> plays the list again and again, like <code>td=</code> and <code>r=</code> in a SPICE PWL source. Ticking the box sets <b>Repeat from</b> to the first time, so the whole list repeats. Raise it to repeat only the later part: with <b>Repeat from</b> at 1 ms, a list that ends at 3 ms plays once from the start, and from then on the section from 1 ms to 3 ms repeats every 2 ms. The note under the field says what repeats and how often, for example <i>"After the last point the points from 0 s on repeat, every 2 ms."</i> Each pass jumps back to the value at the repeat time, and the corners of every pass are exact breakpoints. A repeat time that isn’t before the last point is a mistake: the points play once and the run warns <code>W_PARAM</code>.</p>',
  [['Points', 'points', 's, V', '[[0, 0]] (placed: 0 V, then 5 V at 1 ms)', 'times rising from 0', SRC.insp, 'A list of [time, value] pairs in the file.'],
   ['Time offset', 'td', 's', '0', 'any', SRC.insp, 'Shifts the whole list later. The first value holds until then. Its slider spans the length of the list.'],
   ['Repeat from', 'r', 's', 'none (plays once)', '≥ 0, before the last point', SRC.insp, 'A time in the list. After the last point, the section from r to the last point repeats forever. 0 repeats the whole list. Unticking <b>Repeat the points</b> removes it. Exported as <code>r=</code> and <code>td=</code>.']],
  fig('insp-pwl', 'A PWL source set to repeat: the preview shows the passes, and under the points table are the Time offset, Repeat the points and Repeat from.', 'narrow'))}
${dev({ name: 'DC current source', type: 'idc', key: 'I', pins: '+, -', prefix: 'I' }, '',
  [['Current', 'i', 'A', '1 mA', 'any. Slider -10 to 10 A.', SRC.insp, 'Leaves the + pin into the circuit.'],
   ['Parallel resistance', 'rp', 'Ω', 'none', '> 0', SRC.insp, 'A real source: a resistor across its output.']],
  '<p>A current source with nowhere to send its current is refused (<code>E_ISRC_OPEN</code>).</p>')}
${dev({ name: 'Sine current source', type: 'isin', pins: '+, -', prefix: 'I' }, '',
  [['Amplitude', 'amp', 'A', '1 mA', 'any', SRC.insp, 'Peak.'], ['Frequency', 'freq', 'Hz', '50', '0 to 10<sup>15</sup>', SRC.insp, ''], ['Offset', 'offset', 'A', '0', 'any', SRC.insp, ''], ['Phase', 'phase', '°', '0', 'any', SRC.insp, ''], ['Start delay', 'delay', 's', '0', '≥ 0', SRC.insp, 'As for the sine voltage source.']])}
${dev({ name: 'Voltage-controlled voltage source (E)', type: 'vcvs', pins: '+, -, c+, c-', prefix: 'E' }, '<p>V(+) - V(-) = gain · (V(c+) - V(c-)). The control pins draw no current.</p>',
  [['Gain', 'gain', 'V/V', '1', 'any. Slider -1000 to 1000.', SRC.insp, '',
   ['POLY coefficients', 'poly', 'list', 'none', 'p0 p1 p2 ...', SRC.insp, 'A SPICE POLY source: the output is a polynomial of the control quantities. One control uses these four pins. Two to four controls use the variants poly2 to poly4, with the terms in ngspice order.']]])}
${dev({ name: 'Voltage-controlled current source (G)', type: 'vccs', pins: '+, -, c+, c-', prefix: 'G' }, '<p>A current gm · (V(c+) - V(c-)) flows from + through the part to -. The control pins draw no current.</p>',
  [['Transconductance', 'gm', 'S', '1 mS', 'any', SRC.insp, '',
   ['POLY coefficients', 'poly', 'list', 'none', 'p0 p1 p2 ...', SRC.insp, 'A SPICE POLY source: the output is a polynomial of the control quantities. One control uses these four pins. Two to four controls use the variants poly2 to poly4, with the terms in ngspice order.']]],
  '<p>For a source controlled by a current, use the CCVS or CCCS below.</p>')}
${dev({ name: 'Current-controlled voltage source (H)', type: 'ccvs', pins: '+, -, s+, s-', prefix: 'H' }, '<p>V(+) - V(-) = rt · I(sense), where I(sense) is the current that flows into <b>s+</b> and out of <b>s-</b>. The sense port is a 0 V branch, an ideal ammeter: wire it <b>in series with the branch whose current you want to sense</b>, the way you put a meter in a line. A positive current goes into s+. Swap the two pins to reverse the sign. The port needs no extra 0 V source in the schematic.</p>',
  [['Transresistance', 'rt', 'Ω', '1 kΩ', 'any. Slider -1 MΩ to 1 MΩ.', SRC.insp, 'Volts out per amp sensed. A sensed 5 mA with rt = 200 Ω gives 1.000 V.',
   ['POLY coefficients', 'poly', 'list', 'none', 'p0 p1 p2 ...', SRC.insp, 'A SPICE POLY source: the output is a polynomial of the control quantities. One control uses these four pins. Two to four controls use the variants poly2 to poly4, with the terms in ngspice order.']]],
  '<p>Live value: <b>Sensed current</b> (<code>i_sense</code>), and every pin shows its current. The exported SPICE netlist has an H element with a 0 V source for the sense port.</p>')}
${dev({ name: 'Current-controlled current source (F)', type: 'cccs', pins: '+, -, s+, s-', prefix: 'F' }, '<p>A current gain · I(sense) flows into + and out of - through the source, as for the VCCS. I(sense) is the current into s+ and out of s-, through the same 0 V sense port as the CCVS. A source may sense the branch it feeds: a gain of 0.5 on its own load current is allowed, and settles at the current the equations give.</p>',
  [['Current gain', 'gain', 'A/A', '1', 'any. Slider -1000 to 1000.', SRC.insp, 'Amps out per amp sensed. A sensed 5 mA with a gain of 3 gives 15 mA.',
   ['POLY coefficients', 'poly', 'list', 'none', 'p0 p1 p2 ...', SRC.insp, 'A SPICE POLY source: the output is a polynomial of the control quantities. One control uses these four pins. Two to four controls use the variants poly2 to poly4, with the terms in ngspice order.']]],
  '<p>Live value: <b>Sensed current</b> (<code>i_sense</code>). Both are linear and exact, like the VCVS and VCCS, and a change of the field applies while the circuit runs.</p>')}
<p>Start delay sliders (the <b>delay</b> of the sine, square, pulse and function generator sources, and the PWL <b>Time offset</b>) span one period of the source (0 to 1 / frequency), so a slider on a 100 kHz source ends at 10 µs instead of 1 s. A source with a delay that is already longer than one period gets a slider that spans two or more periods. A range you typed yourself wins.</p>
<h3>Battery</h3>
<p>The inspector of a battery shows its <b>Chemistry</b> (Li-ion, LiFePO4, NiMH, alkaline, coin, lead-acid, LiPo pack), a graph of the open-circuit voltage, and the fields below. The open-circuit voltage is the one the chemistry’s curve gives at the charge you set, so the inspector, the preview, the canvas label and the simulation agree: a NiMH cell reads 1.30 V, not 3.7 V. The full model is in ${ref('dev-board#Batteries and supercapacitors')}.</p>
${fig('insp-battery', 'A Li-ion battery: chemistry, the curve, charge at the start, cells in series and capacity.', 'narrow')}
${params([['Chemistry', 'variant', '', 'liion', 'liion, lifepo4, nimh, alkaline, coin, leadacid, lipo_pack', SRC.insp, 'Picks the voltage curve, resistance and polarisation.'], ['Charge at start', 'soc', '0 to 1', '0.8', '', SRC.insp, 'Shown as a percentage. Falls as the battery delivers charge.'], ['Cells in series', 'cells', '', '1 (LiPo pack 3)', 'whole number, 1 or more', SRC.insp, ''], ['Capacity', 'capacity_ah', 'Ah', '2 (coin cell 0.22)', '> 0', SRC.insp, ''], ['Internal resistance', 'r', 'Ω', 'from the chemistry (coin 15)', '≥ 0', SRC.insp, ''], ['Fixed voltage', 'v', 'V', 'none', 'any', SRC.insp, 'If set, the battery is an ideal source with a series resistance and does not discharge. The inspector shows <b>Fixed voltage</b> and a <b>Use the … curve instead</b> button.']])}
<p>A battery with no chemistry (from a file or a source type change) shows <b>Voltage</b> (3.7 V) and <b>Internal resistance</b> (0.05 Ω) only. The browser’s fallback engine uses the curve at the starting charge and doesn’t discharge it.</p>
<h3>Ground and power flags</h3>
<p>Ground (${k('G')}, type <code>gnd</code>) joins net 0, the main ground. A ground with a name other than GND or 0, such as ISO1, is an isolated ground: every ground of that name is one ground domain, tied to net 0 only through its isolation barrier (${ref('howto-draw#Keep sides isolated with their own grounds')}).</p>
${params([['Ground name', 'net', '', 'empty', 'a name without spaces', SRC.insp, 'Empty, GND or 0: the main ground. Any other name: an isolated ground of that domain. Press Tab while placing a ground to step through the domains.'], ['Isolation resistance', 'r_iso', 'Ω', '1 GΩ', '> 0', SRC.insp, 'Isolated ground only. Belongs to the domain: setting it on any symbol sets every symbol of the domain. When symbols of an old file disagree, the first symbol that sets it wins.'], ['Isolation capacitance', 'c_iso', 'F', '10 pF', '≥ 0', SRC.insp, 'Isolated ground only, same rule. 0 leaves only the resistance.']])}
<p>Power flags (${k('Shift+G')}) are names, not parts: every flag and label with the same name is one net. A power flag with a voltage is a DC source to the main ground. One without a voltage only names its net.</p>
`;

// ------------------------------------------------------------------ semiconductors
export const semis = () => `
<p>The diode, BJT, MOSFET (levels 1, 2 and 3, and VDMOS) and JFET use the same equations as ngspice, ported from its source: defaults, temperature scaling, junction limiting and convergence tests. A vendor <code>.model</code> card therefore gives the same result as in ngspice. Its parameters go on the part under their ngspice names in lower case.</p>
<h3>Where semiconductor values come from</h3>
${tbl(['Source', 'What it sets'], [
  ['The inspector', 'The main parameters: is, n, rs, bv and cj0 for a diode, bf, is, vaf, cje and cjc for a BJT, vto, kp, lambda, cgs and cgd for a MOSFET.'],
  ['A vendor model card', 'Assigning a model from the library merges every parameter of its card into the part. Simulate uses the vendor card itself.'],
  ['Quick model', 'Datasheet values fitted exactly at the stated test point (' + ref('models#Quick model tab') + ').'],
  ['A part file', 'Values from a .bspart.'],
  ['The All parameters tab or the file', 'Any other ngspice parameter by its ngspice name.'],
])}
<p>Shared instance parameters: <code>temp</code> (°C, default 27, the ngspice default), <code>dtemp</code> (offset from the circuit temperature), <code>tnom</code> (the temperature the model was measured at, default 27), <code>mult</code> (parallel devices), and <code>area</code> for diodes, BJTs and JFETs. Variants such as rectifier or darlington only change the symbol, except where the text says otherwise.</p>
${dev({ name: 'Diode', type: 'diode', key: 'D', pins: 'anode, cathode', prefix: 'D', variants: 'rectifier, signal, schottky, zener, tvs, varactor, switching, fast (symbols). The bidirectional TVS is a separate model.' },
  '<p>The ngspice junction diode: forward current IS (e<sup>V/(N·Vt)</sup> - 1), reverse breakdown at BV matched to IBV, series resistance, depletion and diffusion charge. A part placed from the library starts with is = 1 nA and n = 1.8.</p><p>' + `From 1.3.0 a rectifier, fast, signal or Schottky diode can also run as an ideal switch with the losses of its datasheet (${ref('live#Loss model')}).` + '</p>',
  [['Saturation current', 'is', 'A', '10 fA', '> 0', SRC.all + ', card', 'Alias js.'],
   ['Emission coefficient', 'n', '', '1', '> 0', SRC.q + ', card', ''],
   ['Series resistance', 'rs', 'Ω', '0', '≥ 0', SRC.q + ', card', ''],
   ['Breakdown voltage', 'bv', 'V', 'none (no breakdown)', '> 0', SRC.q + ', card', 'A positive number. Aliases vb, vrb.'],
   ['Breakdown current', 'ibv', 'A', '1 mA', '> 0', 'Inspector (Zener: <b>Current at breakdown</b>), Quick model (Zener), card', 'Current at bv.'],
   ['Breakdown emission', 'nbv', '', '= n', '> 0', SRC.card, ''],
   ['Junction capacitance', 'cj0', 'F', '0', '≥ 0', SRC.q + ', card', 'Zero-bias capacitance. Aliases cjo, cj.'],
   ['Junction potential', 'vj', 'V', '1', '> 0', SRC.card, 'Alias pb.'],
   ['Grading coefficient', 'm', '', '0.5', '0 to 0.999', SRC.card, 'Alias mj.'],
   ['Forward-bias coefficient', 'fc', '', '0.5', '0 to 0.999', SRC.card, ''],
   ['Transit time', 'tt', 's', '0', '≥ 0', 'Quick model (t_rr / 1.5), card', 'Diffusion charge, sets reverse recovery.'],
   ['Knee currents', 'ikf, ikr', 'A', 'none', '> 0', SRC.card, 'High-injection roll-off.'],
   ['Recombination', 'isr, nr', 'A, -', 'none, 2', '≥ 0, > 0', SRC.card, ''],
   ['Sidewall', 'jsw, ns, cjp, php, mjsw, fcs, ikp', '', 'none, = n, 0, 1, 0.33, 0.5, none', '', SRC.card, 'Sidewall current and capacitance.'],
   ['Tunnelling', 'jtun, jtunsw, ntun, xtitun, keg', '', 'none, none, 30, 3, 1', '', SRC.card, ''],
   ['Area, perimeter', 'area, pj', '-, m', '1, 0', '> 0, ≥ 0', SRC.card, ''],
   ['Temperature model', 'eg, xti, tlev, tlevc, cta, ctp, tpb, tphp, trs, trs2, tm1, tm2, ttt1, ttt2, tcv, gap1, gap2', '', 'eg 1.11 eV, xti 3, others 0', '', SRC.card, 'Temperature dependence of IS, BV, capacitances and resistances.']],
  `<p>Not implemented, so models that use them run approximately: LEVEL 3 geometry, RSW, soft recovery (VP) and self-heating. Typical values the inspector shows per variant: rectifier is 7 nA, n 1.98, rs 42 mΩ, bv 1000 V, cj0 26 pF. Signal: is 2.52 nA, n 1.752, bv 100 V, cj0 4 pF, tt 20 ns. Schottky: is 30 µA, n 1.05, bv 40 V, cj0 110 pF. Zener: bv 5.075 V, ibv 5 mA, rs 5 Ω. TVS: bv 6.7 V, cj0 1 nF. Varactor: bv 30 V, cj0 30 pF.</p>
${example('A 3.3 V Zener regulator', ['Place a 12 V DC source, a 470 Ω resistor and a diode with its cathode towards the resistor and anode to ground.', 'Select the diode, press ' + k('Ctrl+Shift+M') + ' and type V_Z <code>3.3</code>, I_Z <code>20m</code>, Z_Z <code>10</code>. Press Apply.', 'Hover the cathode wire.'], 'The cathode sits near 3.3 V. Change the source with its slider: the Zener voltage barely moves while the current through it changes.')}`)}
${dev({ name: 'LED', type: 'led', key: 'Shift+D', pins: 'anode, cathode', prefix: 'LED', variants: 'standard, laser (symbols)' },
  '<p>The diode model with colour-dependent defaults. It glows on the canvas in proportion to its current, full at 20 mA.</p>' +
  '<p>An LED’s forward voltage falls as it warms, by 1.3 to 3 mV/K depending on the colour. From 0.8.1 the model follows the datasheet figure by itself: unless you give the band gap <b>eg</b>, it is set from the LED’s own is, n and rs so that the forward voltage at the test current <b>if_test</b> changes by <b>vf_tc</b> per kelvin. Before 0.8.1 the silicon band gap (1.11 eV) made the forward voltage rise with temperature, the wrong way. A typed <b>eg</b> wins over vf_tc. The JavaScript fallback engine has no diode temperature law.</p>',
  [['Colour', 'color', '', 'red', 'red, orange, yellow, green, blue, white, uv, ir', SRC.insp, 'Sets is, n and rs unless they are given (is / n / rs): red 10<sup>-18</sup> A / 1.9 / 2 Ω, orange and yellow 10<sup>-19</sup> / 1.9 / 2, green 10<sup>-20</sup> / 2.0 / 2, blue, white and uv 10<sup>-22</sup> / 2.6 / 2, infrared 10<sup>-16</sup> / 1.6 / 1. The inspector and All parameters show the values of the chosen colour, and the note under the colour gives the forward voltages.'],
   ['Saturation current', 'is', 'A', 'by colour', '> 0', SRC.q, ''], ['Emission coefficient', 'n', '', 'by colour', '> 0', SRC.q, ''], ['Series resistance', 'rs', 'Ω', '2', '≥ 0', SRC.q, ''],
   ['Forward-voltage tempco', 'vf_tc', 'V/K', 'by colour: red, orange, yellow and amber −2.5 mV/K, green, blue, white and UV −3.0 mV/K, infrared −1.3 mV/K', 'any', SRC.file, 'Datasheet values: OSRAM LO M67F and LY T676 (red, yellow), Kingbright InGaN green (−2.9 mV/K), InGaN white, OSRAM SFH 4248 (infrared). Set it from your LED’s datasheet (ΔVF / ΔT). Used only when eg is not given.'],
   ['Test current', 'if_test', 'A', '20 mA', '> 0', SRC.file, 'The current at which vf_tc holds.'],
   ['Band gap', 'eg', 'eV', 'worked out from vf_tc (red 2.52, orange and yellow 2.63, green 3.00, blue, white and UV 3.97, infrared 1.68 with the colour defaults)', '> 0', SRC.file, 'EG = Vj − XTI·Vt − T·vf_tc, with Vj the junction voltage at if_test from the part’s own is, n and rs, at 27 °C. Typing eg turns this off. The All parameters tab lists eg with the diode default of 1.11 eV, not the worked-out value.']],
  example('A white LED at 85 °C', ['Place a DC current source of 20 mA into a white LED, anode on the source’s output and cathode to ground.', 'Open All parameters for the LED and set <b>temp</b> (Device temperature) to 85.', 'In the Analysis view open the <b>Operating point</b> tab and run it.'], 'The LED sits at 3.008 V, 175 mV below its 3.184 V at 27 °C: −3.0 mV/K, the InGaN datasheet figure (measured with bspice 0.8.1).'))}
${dev({ name: 'Bipolar transistor (NPN, PNP)', type: 'npn, pnp', key: 'Q / Shift+Q', pins: 'c, b, e', prefix: 'Q', variants: 'default, darlington (symbol), prebias (digital transistor with base resistors)' },
  '<p>The ngspice Gummel-Poon model, with quasi-saturation (Kull) when rco is set. The <b>prebias</b> variant adds R1 in series with the base and R2 from base to emitter. The substrate capacitance goes to ground. A part placed from the library starts with bf = 100.</p>',
  [['Forward beta', 'bf', '', '100', '> 0. Slider 10 to 1000.', SRC.all + ', card', 'Ideal maximum forward current gain.'],
   ['Saturation current', 'is', 'A', '10 fA', '> 0', SRC.q + ', card', ''],
   ['Early voltage', 'vaf', 'V', 'none (no Early effect)', '≥ 0', SRC.q + ', card', 'Alias va. 0 also means none.'],
   ['B-E capacitance', 'cje', 'F', '0', '≥ 0', SRC.q + ', card', 'With vje (0.75 V) and mje (0.33).'],
   ['B-C capacitance', 'cjc', 'F', '0', '≥ 0', SRC.q + ', card', 'With vjc (0.75 V), mjc (0.33) and xcjc (1).'],
   ['Forward emission', 'nf', '', '1', '> 0', SRC.card, ''],
   ['Knee current', 'ikf, nkf', 'A, -', 'none', '≥ 0', SRC.card, 'Beta roll-off at high current.'],
   ['B-E leakage', 'ise, ne', 'A, -', '0, 1.5', '≥ 0, > 0', SRC.card, 'Low-current beta.'],
   ['Reverse', 'br, nr, var, ikr, isc, nc', '', '1, 1, none, none, 0, 2', '', SRC.card, 'Reverse-active operation.'],
   ['Resistances', 'rb, irb, rbm, re, rc', 'Ω, A', '0, 0, = rb, 0, 0', '≥ 0', SRC.card, 'Base resistance falls from rb to rbm with current.'],
   ['Transit times', 'tf, xtf, vtf, itf, tr', 's, -, V, A, s', '0, 0, none, 0, 0', '≥ 0', SRC.card, 'Diffusion charge, sets f_T and storage time.'],
   ['Substrate', 'cjs, vjs, mjs, iss, ns, subs', '', '0, 0.75, 0, none, 1, ±1', '', SRC.card, ''],
   ['Quasi-saturation', 'rco, vo, gamma, qco, quasimod, vg, cn, d', '', 'off unless rco is set', '', SRC.card, 'Kull model with an extra collector node.'],
   ['Prebias resistors', 'r1, r2', 'Ω', '10 kΩ, 10 kΩ', '> 0, ≥ 0', SRC.insp, 'Prebias variant only. r2 = 0 removes R2.'],
   ['Temperature model', 'eg, xti, xtb, tlev, tlevc and the t… coefficients', '', 'eg 1.11 eV, xti 3, others 0', '', SRC.card, '']],
  '<p>Not implemented: excess phase (ptf) and self-heating. Typical values shown for a new NPN: is 6.7 fA, bf 200, vaf 74 V, cje 4.5 pF, cjc 3.6 pF. PNP: is 1.4 fA, bf 180, vaf 18.7 V.</p>')}
${dev({ name: 'MOSFET (N, P)', type: 'nmos, pmos', key: 'M / Shift+M', pins: 'd, g, s, and optionally b', prefix: 'M', variants: 'enh, dep, 4pin, power, gan, sic' },
  `<p>The ngspice MOSFET levels 1, 2 and 3, the BSIM3 model for chip processes, and the VDMOS model for power devices. With three pins the bulk is tied to the source. From 1.3.0 a MOSFET can also run as an ideal switch with the losses of its datasheet (${ref('live#Loss model')}). Variants that change the behaviour:</p>
${bullets(['<b>dep</b>: depletion mode, the threshold sign is flipped.', '<b>power</b>, <b>gan</b>, <b>sic</b>: a body diode from source to drain. A new part of these variants runs the VDMOS model with the values of a real part of its class (below), a part saved before with level 1 and bodyDiode on.', '<b>4pin</b>: the symbol with the bulk pin.', '<b>vdmos</b> (from a vendor card or the file): the VDMOS model.'])}
<p><b>Where the engine deliberately differs from ngspice.</b> A level 2 card with <code>vmax</code> (velocity saturation) and no <code>nfs</code>: between the flat-band voltage <code>vbin</code> and the threshold voltage ngspice solves a quartic for the saturation voltage whose root goes negative, and the channel then conducts a falling current although there is no inversion charge. A card with vto 0.72 V and gamma 0.94 V<sup>½</sup> (vbin is then slightly below 0) conducts 47 µA at Vgs = 0 in ngspice. BetterSPICE holds the saturation voltage at zero there, so the device is off below its threshold, as the equations and the physics require (a CMOS output with its n-channel off reaches the supply rail: 5.000 V where ngspice shows 4.964 V). Above the threshold both give the same current to five digits. A level 2 part run in ngspice itself (a vendor-model Simulate, <code>bspice ngspice</code>) still shows ngspice's own sub-threshold current. The check is the known-difference entry of <code>verification/circuits/semi/mos_cmos_l2_tran</code> (<code>PASS!</code> in the verify list, ${ref('verify')}).</p>
<p>A plain MOSFET with no card uses level 1 with vto = ±2 V, kp = 0.1 A/V² and lambda = 0.01 /V. If <code>rds_on</code> is set and kp isn’t, kp = 1 / (rds_on · (10 - |vto|)), so rds_on is the on-resistance at 10 V of gate drive.</p>
<p><b>Default capacitances.</b> Without gate capacitance a gate switches at once: no Miller plateau, no gate charge to drive. So a new generic MOSFET is placed with the capacitances of a real part of its class, taken from its datasheet and checked with a gate-charge test (constant gate current, clamped drain current, as the datasheets measure it). They are written into the part, so circuits saved before keep their results.</p>
${bullets([
  '<b>enh</b>, <b>dep</b>, <b>4pin</b> N-channel (2N7000 class, 60 V 0.2 A): cgs 20 pF, cgd 6 pF. P-channel (BSS84 class, 50 V 0.13 A): cgs 50 pF, cgd 10 pF (Qgs 0.2 nC, Qgd 0.3 nC as the datasheet). The fixed cgd is the mean C_rss over the drain swing, so the gate charge is right although C_rss itself is larger at low voltage.',
  '<b>power</b> N-channel (IRLZ44N class, 55 V 47 A, logic level): VDMOS with vto 1.5 V, kp 20, rd 7 mΩ, rs 3 mΩ, rg 1.5 Ω, cgs 1.55 nF, cgdmin 40 pF, cgdmax 2.9 nF, a 0.4, cjo 1.4 nF, tt 8 ns. C_iss 1.70 nF, C_rss 151 pF, C_oss 397 pF at 25 V. Gate charge at 44 V, 25 A, 5 V: Qg 31.5, Qgs 4.8, Qgd 18 nC (datasheet maxima 48, 8.6, 25).',
  '<b>power</b> P-channel (IRF5305 class, -55 V -31 A): VDMOS with vto -3 V, kp 8, cgs 0.95 nF, cgdmax 2 nF, cjo 1.5 nF. Qg 42.7, Qgd 23.8 nC at -10 V (maxima 63, 29). The gan and sic symbols of a P-channel part get the same values (no such parts are made).',
  '<b>gan</b> (EPC2045 class, 100 V 16 A): VDMOS with vto 1.4 V, rg 0.6 Ω, cgs 0.76 nF, cgdmax 0.2 nF, cjo 0.8 nF, no body diode (it conducts backwards through the channel at about 1.6 V, as the datasheet’s 1.7 V). Qg 5.3, Qgs 1.8, Qgd 0.8 nC at 5 V (datasheet 6, 1.9, 0.8).',
  '<b>sic</b> (C3M0060065D class, 650 V 37 A): VDMOS with vto 2.3 V, rg 3 Ω, cgs 1.01 nF, cgdmin 6 pF, cgdmax 1.2 nF, cjo 0.6 nF, body diode about 5 V. C_rss 9 pF and C_oss 81 pF at 600 V. Qg 43.8 nC from 0 to 15 V at 400 V (datasheet 46 nC from -4 to 15 V).'])}
<p>The inspector shows one quiet line under the model of a generic MOSFET or IGBT: the class its capacitances are typical of. A larger part has more gate and output capacitance, and the package inductance (LG, LS, LD, a few nH each) is not in the part: draw it as inductors, or assign a vendor model, which has all of it. A part without any gate capacitance (one saved before) shows <i>No gate capacitance set, so the gate switches at once</i> instead. The line is not shown for a part with a vendor model. No breakdown voltage is set, so a generic part used above its class does not clamp: set bv for avalanche. A part added with its own level-1 values (cgd, bodyDiode, rds_on or level) on a power symbol stays level 1, as does a vendor model’s fit.</p>
${fig('mosfet-hint', 'The inspector of a generic MOSFET: the quiet line under the model, ending in Set from rating.', 'narrow', { crop: false })}
<p>On an N-channel MOSFET the line ends in <b>Set from rating</b>, a menu of five classes, each with the values of one real part fitted to its datasheet: 30 V 5 A (AO3400A), 60 V 30 A (FQP30N06L), 100 V 50 A (IRF3710), 650 V SiC 30 A (C3M0060065D) and 100 V GaN 30 A (EPC2204). A choice fills the whole model as one undo step, switches the symbol to power, SiC or GaN as the part needs, and the line then names the part. The gate charge of each is within the datasheet’s typical or maximum values (docs/DEVICES.md lists them).</p>`,
  [['Threshold', 'vto', 'V', '2 (pmos -2)', 'any. Slider -10 to 10 V.', SRC.all + ', card', 'Alias vt0.'],
   ['Transconductance', 'kp', 'A/V²', '0.1', '> 0', SRC.q + ', card', ''],
   ['Channel-length modulation', 'lambda', '1/V', '0.01', '≥ 0', SRC.q + ', card', 'Output conductance in saturation.'],
   ['Gate-source capacitance', 'cgs', 'F', '0 (placed with 20 pF, P 50 pF)', '≥ 0', SRC.q, 'A fixed capacitor (BetterSPICE, not ngspice). Quick model: C_iss - C_rss.'],
   ['Gate-drain capacitance', 'cgd', 'F', '0 (placed with 6 pF, P 10 pF)', '≥ 0', SRC.q, 'A fixed capacitor. Quick model: C_rss.'],
   ['Gate resistance', 'rg', 'Ω', '0', '≥ 0', SRC.insp + ', card', ''],
   ['Gate-drain capacitance curve', 'cgdmax, cgdmin, a', 'F, F, -', '0, 0, 1', '≥ 0', SRC.insp, 'Level 1. A gate-drain capacitance that falls with the drain voltage, used instead of cgd.'],
   ['On-resistance', 'rds_on', 'Ω', '', '> 0', SRC.insp, 'Sets kp as above.'],
   ['Body diode', 'bodyDiode', '0 / 1', '1 for power, gan, sic', '', SRC.insp, 'IS 1 pA, N 1.'],
   ['Level', 'level', '', '1', '1 to 3, and 7, 8 or 49 for BSIM3', SRC.card, 'BSIM3v3.1 and 3.2 cards run live with their own parameters.'],
   ['Bulk effect', 'gamma, phi', '√V, V', '0, 0.6', '≥ 0, > 0', SRC.card, ''],
   ['Resistances', 'rd, rs, rsh, nrd, nrs', 'Ω', '0', '≥ 0', SRC.card, ''],
   ['Junctions', 'is, js, pb, cbd, cbs, cj, mj, cjsw, mjsw, fc', '', 'is 10 fA, pb 0.8 V, others 0 or 0.5', '', SRC.card, ''],
   ['Overlap capacitances', 'cgso, cgdo, cgbo', 'F/m', '0', '≥ 0', SRC.card, ''],
   ['Process', 'tox, uo, nsub, tpg, nss, ld, xj', '', 'tox none, uo 600 cm²/Vs', '', SRC.card, 'Derive vto, gamma, phi and kp when given.'],
   ['Level 2 and 3', 'delta, uexp, ucrit, vmax, neff, nfs, theta, eta, kappa, xl, wd, xw, delvto', '', 'ngspice defaults', '', SRC.card, ''],
   ['Geometry', 'l, w, ad, as, pd, ps', 'm, m²', 'l = w = 100 µm', '> 0', SRC.card, '']],
  '<p>VDMOS cards add vto (default ±3 V), kp (20 or 10 A/V²), rd, rs, rg and rds. They also add quasi-saturation (rq, vq), the non-linear gate-drain capacitance (cgdmin, cgdmax, a), cgs, and a built-in body diode (is, n, rb, cjo, vj, m, tt, bv). Not implemented: self-heating and soft recovery. Typical values shown in empty fields of a new N-channel: vto 1.3 V, kp 0.2 A/V², cgs 20 pF, cgd 6 pF.</p>')}
${dev({ name: 'JFET (N, P)', type: 'njf, pjf', key: 'J', pins: 'd, g, s', prefix: 'J' },
  '<p>The ngspice JFET with the Sydney University doping-tail parameter b. For a P-channel JFET, vto is entered as the P-channel value, positive for depletion.</p>',
  [['Pinch-off voltage', 'vto', 'V', '-2 (pjf +2)', 'any', SRC.all + ', card', 'Quick model: -|V_GS(off)|.'],
   ['Transconductance', 'beta', 'A/V²', '1 mA/V²', '> 0', SRC.q + ', card', 'Quick model: I_DSS / vto².'],
   ['Channel-length modulation', 'lambda', '1/V', '0', '≥ 0', SRC.insp + ', card', ''],
   ['Doping tail', 'b', '', '1', '', SRC.card, ''],
   ['Resistances', 'rd, rs', 'Ω', '0', '≥ 0', SRC.card, ''],
   ['Capacitances', 'cgs, cgd, pb, fc', 'F, V', '0, 0, 1, 0.5', '', SRC.card, ''],
   ['Gate junction', 'is, n', 'A, -', '10 fA, 1', '', SRC.card, ''],
   ['Temperature', 'tcv, vtotc, bex, betatce, xti, eg', '', '0, eg 1.11', '', SRC.card, '']])}
${dev({ name: 'IGBT', type: 'igbt', pins: 'c, g, e', prefix: 'Q', cls: 'approximate' },
  '<p>A behavioural IGBT: an N-channel MOSFET behind a collector diode that gives the saturation knee. It has no reverse conduction by itself: set <b>Anti-parallel diode</b> to Yes for a co-pack. ' + `From 1.3.0 an IGBT can also run as an ideal switch with the losses of its datasheet (${ref('live#Loss model')}).` + '</p>',
  [['Threshold', 'vth', 'V', '5', 'any. Slider 1 to 10 V.', SRC.insp, ''], ['Transconductance', 'kp', 'A/V²', '1', '> 0', SRC.insp, ''], ['V_CE(sat)', 'vce_sat', 'V', '1.5', '≥ 0', SRC.insp, 'On-state voltage scale at about 1 A.'], ['Gate capacitances', 'cgs, cgd', 'F', '0 (placed with 0.9 nF, 0.2 nF)', '≥ 0', SRC.file, 'A new IGBT gets the values of a 600 V, 20 A part (IKW20N60T: C_ies 1.1 nF, Q_G 120 nC at 480 V). cgd is the mean C_res over the collector swing, so the gate charge is right (112 nC). Package inductance is drawn as inductors.']])}
`;

// ------------------------------------------------------------------ analog ICs and blocks
export const ics = () => `
<p>These parts are behavioural models: fast enough for the live simulation and good for design, measured against vendor models and reference circuits (${ref('concepts#Exact and approximate')}). When a vendor model is assigned, Simulate runs the vendor model instead. In a Simulate run that goes to ngspice because of another part's vendor model, behavioural parts without their own vendor model are left out with a warning, so give every IC a vendor model when you need ngspice results.</p>
${dev({ name: 'Op-amp', type: 'opamp', key: 'U', pins: 'in+, in-, out (3-pin), v+, v- (5-pin), null1, null2 (8-pin), en (shutdown)', prefix: 'U', cls: 'approximate', variants: '3pin (ideal, internal ±15 V rails), 5pin (supplies), 8pin (offset null pins, not loaded), sd (with shutdown)' },
  `<p>A macromodel with gain, bandwidth, slew rate, offset, output swing and supply current. A slew-limited transconductance drives a dominant pole set so that the DC gain is <b>gain</b> and the unity-gain frequency <b>gbw</b>. The output follows, limited to the supplies minus <b>rail</b>, behind <b>rout</b>. The 3-pin variant has internal ±15 V rails. The shutdown variant turns its output off when <b>en</b> is below v- + 0.8 V.</p>`,
  [['Gain-bandwidth', 'gbw', 'Hz', '1 MHz', '> 0. Slider 1 kHz to 1 GHz.', SRC.q + ', vendor fit', 'Unity-gain frequency.'],
   ['Slew rate', 'slew', 'V/s', '1 V/µs', '> 0', SRC.q + ', vendor fit', 'Type 0.5 V/µs as <code>500k</code>.'],
   ['Rail headroom', 'rail', 'V', '0 (rail to rail)', '≥ 0', SRC.q + ', vendor fit', 'The output reaches each supply minus this.'],
   ['Phase margin', 'pm', '°', '90', '1 to 90', SRC.insp + ', vendor fit', 'At unity gain, no load.'],
   ['Second pole', 'fp2', 'Hz', 'from the phase margin', '> 0', SRC.insp + ', vendor fit', 'Used instead of the phase margin.'],
   ['Zero beside the second pole', 'fz2', 'Hz', 'none', '', SRC.insp + ', vendor fit', 'Negative: takes phase, not gain.'],
   ['Offset', 'vos', 'V', '0', 'any', SRC.q + ', vendor fit', 'Input offset voltage.'],
   ['Open-loop gain', 'gain', 'V/V', '10<sup>5</sup>', '> 0', SRC.q + ' (avol_db)', 'Not in dB.'],
   ['Supply current', 'iq', 'A', '1 mA', '≥ 0', SRC.q, '5-pin and shutdown variants.'],
   ['Output resistance', 'rout', 'Ω', '50', '> 0', SRC.q, '']],
  '<p>Typical values shown for an ideal op-amp: gain 10<sup>6</sup>, gbw 10 MHz, slew 10 V/µs, rout 1 Ω. General purpose: gbw 1 MHz, slew 0.5 V/µs, vos 2 mV, rail 1.5 V. Rail to rail: gbw 5 MHz, slew 3 V/µs, rail 20 mV. A vendor op-amp placed from the library uses parameters fitted by running its model, while Simulate runs the model itself.</p>')}
${dev({ name: 'Comparator', type: 'comparator', pins: 'in+, in-, out, v+, v-', prefix: 'U', cls: 'approximate' },
  '<p>The output switches when V(in+) - V(in-) crosses +hyst/2 going up or -hyst/2 going down, and moves between the supplies in <b>tpd</b> behind 10 Ω. With <b>opendrain</b> it only pulls low.</p>',
  [['Hysteresis', 'hyst', 'V', '0', '≥ 0. Slider 0 to 1 V.', SRC.q, 'Total band.'], ['Propagation delay', 'tpd', 's', '100 ns', '≥ 0', SRC.q, 'Output transition time.'], ['Open drain', 'opendrain', 'No / Yes', 'No', '', SRC.q, ''], ['High level below the supply', 'voh_drop', 'V', '0', '≥ 0', SRC.insp + ', vendor fit', 'Push-pull output only.'], ['Low level', 'vol', 'V', '0', '≥ 0', SRC.insp + ', vendor fit', 'Push-pull output only.']])}
${dev({ name: 'Voltage reference', type: 'vref', pins: 'out, gnd (series), cathode, anode, ref (shunt)', prefix: 'U', cls: 'approximate', variants: 'default (series reference), shunt (TL431 style)' },
  '<p>The series reference is an ideal voltage behind rout. The shunt variant regulates V(ref) - V(anode) to v by sinking current from cathode to anode, like a TL431, and needs about 1 V of headroom.</p>',
  [['Voltage', 'v', 'V', '2.5', 'any. Slider 0.5 to 10 V.', SRC.insp + ', vendor fit', 'TL431: 2.495 V.'], ['Output resistance', 'rout', 'Ω', '0.1', '> 0', SRC.insp, 'Series reference only.']])}
${dev({ name: '555 timer', type: 'timer555', pins: 'gnd, trig, out, reset, ctrl, thr, dis, vcc', prefix: 'U', cls: 'approximate' },
  '<p>The classic bipolar 555 by default. Three 5 kΩ resistors from vcc to gnd set ctrl at 2/3 of the supply. The trigger comparator works at ctrl/2 and the threshold comparator at ctrl. An SR latch, a reset below 0.7 V and a discharge transistor complete it: reset beats trigger, and trigger beats threshold. The output sits about 1.7 V below vcc when high, and the supply current is 3 mA. Driving the ctrl pin moves both thresholds. The 556 (<code>timer556</code>) is two of these sharing the supply, with the same parameters.</p>' +
  '<p>The inspector has no fields for it: right-click it and choose <b>Properties</b>, or press <b>All N parameters</b>, to open the <b>All parameters</b> tab, which lists the keys below in the groups Thresholds, Inputs, Output and Supply. <b>family</b> and <b>tdelay</b> (0.8.1) are not listed there yet: set them in the circuit file, through an AI agent, or by placing the circuit from the 555 calculator, which sets them for the chip you pick. Once set, they show in the tab under <b>Other</b>.</p>',
  [['Family', 'family', '', 'bipolar', 'bipolar (NE555), cmos (TLC555, LMC555, ICM7555)', SRC.file, '<b>cmos</b> changes the defaults to a CMOS 555: rdiv 100 kΩ, voh_drop 0 V and vol 0 V (rail to rail), rout 200 Ω (from the TLC555’s 4.8 V high level at −1 mA on 5 V), iq 180 µA, ithr and itrig 10 pA. A key you set yourself wins over the family.'],
   ['Divider resistor (each of 3)', 'rdiv', 'Ω', '5 kΩ (cmos 100 kΩ)', '≥ 1 Ω', SRC.file, 'The three equal resistors that set the 2/3 and 1/3 supply levels. They also load the control pin.'],
   ['Threshold level', 'kthr', '', '1', '', SRC.file, 'Of the control voltage (2/3 of the supply with the control pin open). The output goes low above it.'],
   ['Trigger level', 'ktrig', '', '0.5', '', SRC.file, 'Of the control voltage (1/3 of the supply). The output goes high below it.'],
   ['Reset threshold', 'vreset', 'V', '0.7', '', SRC.file, 'Below it the output is held low and the discharge is on.'],
   ['Threshold pin current', 'ithr', 'A', '0 (cmos 10 pA)', '', SRC.file, 'Current into the threshold pin (0.1 µA typical for the NE555). It matters with timing resistors of megohms.'],
   ['Trigger pin current', 'itrig', 'A', '0 (cmos 10 pA)', '', SRC.file, 'Current into the trigger pin (0.5 µA typical for the NE555).'],
   ['High-level drop below the supply', 'voh_drop', 'V', '1.7 (cmos 0)', '', SRC.file, ''],
   ['Low level', 'vol', 'V', '0.1 (cmos 0)', '', SRC.file, ''],
   ['Output resistance', 'rout', 'Ω', '10 (cmos 200)', '> 0', SRC.file, ''],
   ['Discharge on resistance', 'rdis', 'Ω', '10', '> 0', SRC.file, 'The discharge transistor when on.'],
   ['Output edge time', 'tpd', 's', '100 ns', '> 0', SRC.file, 'How long the output and discharge edge takes.'],
   ['Propagation delay', 'tdelay', 's', '0', '≥ 0', SRC.file, 'From the comparator trip to the start of the output and discharge edge. The capacitor keeps charging or discharging for that time, so each half period grows: it matters at high frequency. Used by BetterSPICE’s own engines, not exported to ngspice.'],
   ['Supply current', 'iq', 'A', '3 mA (cmos 180 µA)', '', SRC.file, ''],
   ['Threshold and trigger level tolerance', 'kthr_tol, ktrig_tol', '%', '0', '≥ 0', SRC.file, 'The part-to-part spread a tolerance or Monte Carlo run draws for the two levels. Both halves of a 556 move together.']],
  example('An astable at 1 kHz', ['Open <b>Timing</b> and the 555 astable example, or build it with RA = 1 kΩ, RB = 6.8 kΩ, C = 100 nF.', 'Probe the output and the capacitor.'], 'The capacitor swings between 1/3 and 2/3 of the supply and the output toggles at f = 1.44 / ((RA + 2 RB) C) ≈ 990 Hz.'))}
${dev({ name: 'Power block', type: 'reg', key: 'B', pins: 'in, out, gnd (iso: in, out, gnd1, gnd2, the two sides joined only by r_iso and c_iso)', prefix: 'U', cls: 'approximate', variants: 'ldo, buck, boost, buckboost, chargepump, iso, ref (the kind)' },
  `<p>A fast averaged regulator for system-level design: the output follows a target with a first-order lag, with a current limit, efficiency, quiescent current and ripple. Targets: LDO = min(vset, vin - vdo). Buck = min(vset, 0.95 vin). Boost = max(vset, vin - 0.4 V). Buck-boost and isolated = vset. Charge pump = mult · vin (-1 inverting, 2 doubler). Reference = vset. The block is off below its UVLO. A switcher adds a triangle ripple at fsw only when the timestep is short enough to show it. An LDO passes input ripple attenuated by its PSRR.</p>
<p>For real IC pinouts with enable, feedback and switching nodes, use the LDO, buck and boost ICs (${ref('dev-power#Power ICs')}).</p>`,
  [['Kind', 'kind', '', 'ldo', 'ldo, buck, boost, buckboost, chargepump, iso, ref', SRC.insp, 'Set by the variant when placed.'],
   ['Output voltage', 'vset', 'V', '5', 'any. Slider 0.5 to 48 V.', SRC.insp, ''],
   ['Dropout', 'vdo', 'V', '0.3', '≥ 0', SRC.insp, 'LDO.'],
   ['Current limit', 'ilim', 'A', '1', '> 0', SRC.insp, ''],
   ['Output resistance', 'rout', 'Ω', '0.05', '> 0', SRC.insp, 'Load regulation.'],
   ['Quiescent current', 'iq', 'A', '1 mA', '≥ 0', SRC.insp, ''],
   ['PSRR', 'psrr_db', 'dB', '60 (reference: off)', '≥ 0', SRC.insp, 'LDO and reference: ripple rejection above the PSRR corner.'],
   ['PSRR corner', 'psrr_fc', 'Hz', '159', '> 0', SRC.insp, 'LDO and reference. Below the corner the rejection improves 20 dB per decade. A flat datasheet curve is a corner below 100 Hz.'],
   ['Efficiency', 'eff', '', '0.9', '0.01 to 1', SRC.insp, 'Switchers. Input power = output power / eff.'],
   ['Switching frequency', 'fsw', 'Hz', '500 kHz', '> 0', SRC.insp, 'Ripple frequency.'],
   ['Ripple', 'ripple', '', '0.02', '≥ 0', SRC.insp, 'Peak to peak, as a fraction of the output.'],
   ['Response time', 'tau', 's', '20 µs', '> 0', SRC.insp, 'Output lag.'],
   ['Charge pump gain', 'mult', '', '-1 (2 for doubler)', '', SRC.file, ''],
   ['UVLO', 'uvlo', 'V', '1', '', SRC.file, 'Input voltage for full operation.']],
  '<p>Typical values shown per kind: LDO vset 3.3 V, vdo 250 mV, iq 55 µA, ilim 750 mA, PSRR 65 dB. Buck and buck-boost 5 V, boost 12 V, eff 0.9, fsw 500 kHz, ilim 2 A.</p>' + example('Ripple rejection against frequency', ['Place a power block of kind <b>ldo</b> with a 9 V sine source on its input and a 50 Ω load. Set PSRR to 60 dB.', 'Run an AC sweep from 1 Hz to 100 kHz with that source and read OUT.', 'Set PSRR corner to 16 kHz and run again.'], 'With the default corner OUT is 60 dB below the input from 1.6 kHz up, 63 dB at 159 Hz and 80 dB at 16 Hz. With the corner at 16 kHz it is 80 dB below at 1.6 kHz and 63 dB at 16 kHz.'))}
<h3>Mixed-signal building blocks</h3>
<p>The blocks below measure every voltage relative to their own <b>gnd</b> pin. Their digital inputs switch at <b>vth</b> (default half of vhi) with hysteresis <b>hyst</b> (default 2 % of vhi) and load their net with 1 GΩ. Their outputs are <b>vhi</b> (default 5 V) behind <b>rout</b> with smooth edges of <b>tr</b> (default 10 ns). Sample instants and edges are exact breakpoints. They all show in the logic analyzer.</p>
${params([['Output high', 'vhi', 'V', '5', 'any', SRC.insp, ''], ['Input threshold', 'vth', 'V', 'vhi / 2', 'any', SRC.insp, ''], ['Input hysteresis', 'hyst', 'V', '2 % of vhi', '≥ 0', SRC.insp, ''], ['Output resistance', 'rout', 'Ω', '50 (1 for DAC, S/H, PID, filter, LUT)', '> 0', SRC.insp, ''], ['Edge time', 'tr', 's', '10 ns', '> 0', SRC.insp, '']])}
${tbl(['Block', 'Type', 'Pins', 'What it does', 'Its own parameters (default)'], [
  ['PWM generator', '<code>pwmgen</code>', 'ctrl, out, gnd', 'A sawtooth at freq compared with the control voltage. Duty = (V(ctrl) - vramp_lo) / (vramp_hi - vramp_lo).', 'freq (100 kHz), vramp_lo (0 V), vramp_hi (1 V), vhi (5 V), rout (10 Ω), tr (10 ns)'],
  ['ADC', '<code>adc</code>', 'ain, clk, d0 … d(bits-1), gnd', 'Samples at fs, or on each rising clk edge when fs = 0. Code = round(V / LSB), LSB = vref / 2<sup>bits</sup>, ready after tconv. arch = sigma_delta makes a first-order modulator with sinc decimation.', 'bits (8), fs (100 kHz, placed 1 MHz), vref (= vhi, placed 3.3 V), tconv (half a sample), osr (64), arch (sar)'],
  ['DAC', '<code>dac</code>', 'd0 … d(bits-1), out, gnd', 'Output = code · vref / 2<sup>bits</sup>, settling in tsettle.', 'bits (8), vref (= vhi, placed 3.3 V), tsettle (1 µs), rout (1 Ω)'],
  ['Sample and hold', '<code>sh</code>', 'in, ctrl, out, gnd', 'Tracks while ctrl is high, holds on an internal 1 nF while low.', 'tacq (1 µs), droop (0 V/s)'],
  ['VCO', '<code>vco</code>', 'ctrl, out, gnd', 'f = f0 + kvco · V(ctrl), clamped to fmin and fmax, square output.', 'f0 (1 kHz, placed 100 kHz), kvco (1 kHz/V, placed 10 kHz/V), fmin, fmax, duty (0.5)'],
  ['Phase-frequency detector', '<code>pfd</code>', 'ref, fb, up, dn, gnd', 'A ref edge sets up, an fb edge sets dn, both reset when both are set.', 'none'],
  ['Frequency divider', '<code>divider</code>', 'in, out, gnd', 'Divides the input edge count by n.', 'n (2)'],
  ['PID controller', '<code>pid</code>', 'in, sp, out, gnd', 'Discrete PID at fs on e = V(sp) - V(in), clamped with anti-windup.', 'kp (1), ki (0), kd (0), fs (10 kHz, placed 100 kHz), out_min (0), out_max (5 V, placed 1 V)'],
  ['Digital filter', '<code>filter</code>', 'in, out, gnd', 'Samples at fs and runs an FIR, IIR or biquad cascade. coeffs: a list of taps, <code>{"b": […], "a": [1, …]}</code>, or <code>[b0, b1, b2, a1, a2]</code> per section.', 'kind (fir, placed iir), coeffs (none = pass through), fs (10 kHz, placed 100 kHz)'],
  ['Lookup table', '<code>lut</code>', 'in, out, gnd', 'out = table(V(in)), continuous. x must rise. Ends hold.', 'table ([[0, 0], [1, 1]]), interp (linear, cubic, step)'],
  ['Dead-time generator', '<code>deadtime</code>', 'in, outA, outB, gnd', 'outA follows the input, outB is its complement, every rising edge delayed by td.', 'td (100 ns)'],
  ['Soft-start', '<code>softstart</code>', 'en, out, gnd', 'Ramps to vset in tss when en goes high, down in tdis when low.', 'vset (1 V), tss (1 ms), tdis (10 µs)'],
  ['UVLO', '<code>uvlo</code>', 'in, out, gnd', 'Output high above von, low below voff, after tpd.', 'von (4.5 V), voff (von - 0.5 V), tpd (100 ns)'],
  ['Over-current protection', '<code>ocp</code>', 'cs, out, gnd', 'Faults when V(cs) ≥ vth for tdelay. Latches, or retries after tretry.', 'vth (0.1 V), tdelay (1 µs), latch (1), tretry (1 ms), invert (0)'],
  ['State machine', '<code>fsm</code>', 'in0 …, out0 …, gnd', 'States with output bits and transitions with a condition over the inputs and an optional dwell time.', 'inputs (2), outputs (2), states, transitions, initial, clk (0 = event driven)'],
], 'blocks')}

<h3>Editing the filter, lookup table and state machine</h3>
<p>The filter coefficients, the lookup table and the state machine are edited as tables in the inspector, under the block's own fields, in the same look as the PWL points table. You don’t write the JSON. An old circuit that stores them as JSON text opens in the tables too.</p>
${tbl(['Block', 'What the inspector shows'], [
  ['Digital filter', 'The table follows the <b>Kind</b>. <b>FIR</b>: one row per tap <b>h</b>, with the sum of the taps under it (the DC gain). <b>IIR</b>: a table of the numerator <b>b</b> and one of the denominator <b>a</b>, with the difference equation under them. <b>a[0]</b> may not be 0. <b>Biquad</b>: a table of sections with columns <b>b0 b1 b2 a1 a2</b> (a0 = 1), run in series.'],
  ['Lookup table', 'Two columns, <b>In (V)</b> and <b>Out (V)</b>, at least two rows. The rows sort themselves by input, and outside the table the end values hold.'],
  ['State machine', '<b>States</b>: a name and the output bits for each state (out0 first, as many bits as <b>Outputs</b>), and a <b>Starts in</b> list for the initial state. <b>Transitions</b>: two lines each. The first has <b>From</b> (a state, or <b>*</b> for any) and <b>To</b>. The second has <b>After</b> (the dwell time, such as <code>5m</code>) and <b>When</b> (the condition over in0, in1 …, empty means always).'],
], 'fields')}
${bullets([
  'Each cell takes a number with SI prefixes (<code>1k</code>, <code>5m</code>). Enter or Tab applies it, Esc puts the stored value back. <b>+</b> on a row inserts a copy of it after the row, <b>×</b> deletes it, <b>+ Add row</b> (<b>+ Add state</b>, <b>+ Add transition</b>) appends one. One change is one undo step.',
  'Renaming a state renames it in the transitions and in <b>Starts in</b>. Deleting a state drops the transitions that use it.',
  'A bad entry isn’t saved. A line in red says why: a state name must be letters, digits and underscores, and unique. The output bits must be as many 0 and 1 as Outputs says. A time must be 0 or more. A condition may use only in0 …, <code>!</code>, <code>&amp;&amp;</code>, <code>||</code>, parentheses, <code>true</code> and <code>false</code>.',
])}
${pair('insp-filter', 'An IIR digital filter: the numerator b and denominator a as tables.', 'insp-fsm', 'A state machine: the states with their output bits, the starting state, and the transitions on two lines each.')}
<h4>State machine example</h4>
${code(`"states": [ { "name": "idle", "out": "00" }, { "name": "run", "out": "10" }, { "name": "done", "out": "01" } ],
"transitions": [
  { "from": "idle", "to": "run",  "when": "in0 && !in1" },
  { "from": "run",  "to": "done", "after": 0.002 },
  { "from": "*",    "to": "idle", "when": "in1" } ]`)}
<p>The same machine in the file. A condition uses <code>in0</code>, <code>in1</code> …, <code>true</code>, <code>false</code>, <code>!</code>, <code>&&</code>, <code>||</code> and parentheses. <code>after</code> is the time in the state before the transition may fire. The first matching transition wins. <code>"*"</code> matches every state.</p>
<h3>Generic IC box (subcircuit)</h3>
${tbl(['Type', 'Key', 'Pins', 'Variants', 'Class'], [['<code>subckt</code> (X)', k('X'), 'From its pinout, for example <code>1:l 2:l 3:r 4:r</code>', 'none', 'approximate']], 'facts')}
<p>A box with any number of pins for a vendor subcircuit. It is the one <b>Generic IC</b> tile of the library. <code>pinout</code> lists the pins as name:side (l, r, t, b) and <code>title</code> is drawn in the box. In the inspector they are the <b>Pins</b> field (one entry for each pin, with the count, names and sides shown) and <b>Title on the symbol</b>. A space can be typed in them, and the text is tidied when you leave the field. <b>Assign model</b> takes a vendor subcircuit, and <b>Move pins</b> opens the symbol editor to drag the pins to new places. With no model its pins are open and it warns <code>W_NO_MODEL</code>. Double-click it, or right-click it and choose <b>Edit subcircuit</b>, to build its inside yourself: it becomes a sheet with one port per pin (${ref('sheets#Editing a subcircuit')}). With a vendor model and no behavioural equivalent it runs only in Simulate, and the live simulation leaves its pins open with a message. With <code>equiv</code> (a behavioural part and a pin list) the live simulation runs that equivalent. Placing a vendor model from the library normally places it as the fitted device type instead, so the IC box is mainly for models with their own pins.</p>
`;

// ------------------------------------------------------------------ digital (core gates; families are in devices-ext)
export const digital = () => `
<p>BetterSPICE has two kinds of digital parts. The simple gates below have no supply pins and switch at half their supply parameter. The logic families (74HC, 74LS, CD4000 and others) have real supply pins, real thresholds and output drive (${ref('digital#Logic families')}). Both run in the same analogue simulation as the rest of the circuit, so edges have real rise times and real loading.</p>
${dev({ name: 'Simple gates, flip-flop and counter', type: 'not, and, or, nand, nor, xor, dff, counter4', pins: 'not: in, out. Gates: in1, in2, out. dff: d, clk, q, qn. counter4: clk, q0 … q3', prefix: 'U', cls: 'approximate' },
  '<p>The supply is the parameter <b>vdd</b>. Outputs are referenced to ground behind rout. An input is high above vdd/2, with no hysteresis and no input current. Each output edge starts half a propagation delay after the input crosses and lasts one tpd. The D flip-flop samples d on the rising clock edge. The counter counts rising clock edges and wraps from 15 to 0. q0 is the least significant bit.</p>',
  [['Supply', 'vdd', 'V', '5', '> 0. Slider 1 to 15 V.', SRC.insp, 'High level and threshold basis.'], ['Propagation delay', 'tpd', 's', '10 ns', '≥ 0', SRC.insp, ''], ['Output resistance', 'rout', 'Ω', '50', '> 0', SRC.file, '']],
  note('Inputs need a driver.', 'A gate input draws no current, so a net with only gate inputs on it has no DC path and is reported as floating. Drive every input, or tie it to a supply.'))}
${dev({ name: 'Flip-flops and latches (JK, T, D latch, SR latch)', type: 'jkff, tff, dlatch, srlatch', pins: 'jkff: j, clk, k, set, rst, q, qn. tff: t, clk, set, rst, q, qn. dlatch: d, en, q, qn. srlatch: s, r, q, qn', prefix: 'U', cls: 'approximate' },
  '<p>The same electrical model as the D flip-flop: the supply <b>vdd</b>, inputs high above vdd/2, outputs behind rout, each output edge half a propagation delay after the input and one tpd long. All four power up with q low.</p>' +
  '<p>The <b>JK flip-flop</b> acts on the rising clock edge: J and K both low hold, J high sets, K high resets, both high toggle. The <b>T flip-flop</b> toggles on the rising edge while t is high and holds while it is low. Both have an asynchronous <b>set</b> (S) and <b>reset</b> (R), active high. An open set or reset pin reads low, so it can stay unconnected. Set and reset together drive q and qn both high, as a 74xx part does, and the stored bit returns when they are released.</p>' +
  '<p>The <b>D latch</b> is transparent while en is high: q follows d. While en is low it holds. The <b>SR latch</b> is the pair of cross-coupled NOR gates: s sets, r resets, and with both low it holds. s and r both high is the forbidden input: q and qn are both low. The input released last wins. Released in the same instant, the latch settles reset. A real pair goes metastable there and can settle either way.</p>',
  [['Supply', 'vdd', 'V', '5', '> 0. Slider 1 to 15 V.', SRC.insp, 'High level and threshold basis.'], ['Propagation delay', 'tpd', 's', '10 ns', '≥ 0', SRC.insp, ''], ['Output resistance', 'rout', 'Ω', '50', '> 0', SRC.file, '']],
  note('Checked against ngspice.', 'The four parts are compared with the ngspice XSPICE flip-flops and a pair of XSPICE NOR gates on a random input sequence. Like the D flip-flop they are written to an ngspice export as comments.'))}
${digitalExt()}
`;

// ------------------------------------------------------------------ programmable control blocks
export const ctrl = () => `
<p>A <b>Controller (code)</b> block (<code>ctrl</code>) runs a short program at a fixed rate: it samples its analog inputs, runs your code, and drives its outputs with PWM, digital levels or analog levels. A digital power-supply loop, a motor controller or a battery charger can be simulated together with its power stage. The code is written in Rhai, a small scripting language that reads like Rust or JavaScript.</p>
<p>For a program that drives named pins, with GPIO, UART, I²C, SPI and CAN, use the microcontroller and its own small language instead (${ref('mcu')}). The control block stays the choice for fixed-rate control loops, complementary PWM with dead time, and ADC triggers.</p>
${fig('console-code', 'A digital PI buck converter: the Code tab in the inspector and log() output in the Console.')}
<h3>Pins and parameters</h3>
${tbl(['Type', 'Key', 'Pins', 'Variants', 'Class'], [['<code>ctrl</code> (U)', '<span class="dim">library</span>', 'ain0 … ain(inputs-1), out0 … out(outputs-1), gnd', 'none', 'approximate']], 'facts')}
${params([
  ['Analog inputs', 'inputs', '', '2', '0 to 64 (16 in the inspector)', SRC.insp, 'Number of ain pins.'],
  ['Outputs', 'outputs', '', '2', '0 to 64 (16 in the inspector)', SRC.insp, 'Number of out pins.'],
  ['Update rate', 'fs', 'Hz', '100 kHz', '> 0. Slider 10 Hz to 10 MHz.', SRC.insp, 'step() runs every 1/fs, the first time at t = 0.'],
  ['ADC bits', 'bits', '', '12', '1 to 32 (24 in the inspector)', SRC.insp, 'Input resolution.'],
  ['ADC reference', 'vref', 'V', '3.3', '> 0', SRC.insp, 'Input full scale.'],
  ['Output high', 'vhi', 'V', '3.3', '≥ 0', SRC.insp, 'High level of PWM and dout. dac() is clamped to 0 … vhi.'],
  ['Output resistance', 'rout', 'Ω', '50', '> 0', SRC.insp, ''],
  ['Edge time', 'tr', 's', '10 ns', '> 0', SRC.insp, ''],
  ['Code', 'code', 'text', 'a PI regulator', '', 'Code tab', 'The Rhai script.'],
])}
<p>Each input is high impedance (1 MΩ to the gnd pin) and is read relative to gnd. A sample is quantised: code = round(clamp(V, 0, vref) / vref · (2<sup>bits</sup> - 1)), and <code>ain[k]</code> is that code converted back to volts. Outputs are voltage sources referenced to the gnd pin.</p>
<h3>The Code tab</h3>
<p>The inspector shows <b>Parameters</b> and <b>Code</b> tabs. The code editor has line numbers and syntax colours, marks error lines in red, and inserts four spaces for Tab. Changes apply when you leave the editor or press ${k('Ctrl+S')}. The line under the editor says <b>No script errors</b>, <b>Edited · applies when you leave the editor or press Ctrl+S</b>, or the error. Editing the code keeps the script's state, so <code>init</code> doesn’t run again.</p>
<h3>The functions you write</h3>
${tbl(['Function', 'When it runs'], [
  ['<code>fn init(s)</code>', 'Optional. Once, before the first step. <code>s</code> is a map that keeps its contents between calls: create fields by assigning them, <code>s.integ = 0.0;</code>.'],
  ['<code>fn step(s, t, ain)</code>', 'Required. Every 1/fs. <code>t</code> is the time in seconds, <code>ain</code> the array of input voltages.'],
  ['<code>fn on_adc(s, ch, v)</code>', 'When an input set up with adc_config finishes a conversion.'],
  ['<code>fn on_comp(s, ch, high)</code>', 'When a comparator set up with comp_config crosses, at the exact instant.'],
  ['<code>fn on_edge(s, pin, rising)</code>', 'On every edge of any input. Its presence makes every input also a digital input (threshold vref/2).'],
  ['<code>fn <i>name</i>(s, t)</code>', 'A timer callback registered with timer_every.'],
])}
<p>Only the function parameters and <code>s</code> exist. An unknown variable is an error. There are no global constants: use <code>pi()</code>.</p>
<h3>The functions you call</h3>
${tbl(['Call', 'What it does'], [
  ['<code>pwm(ch, freq, duty)</code>', 'Edge-aligned PWM on output ch. duty 0 to 1. A running channel takes the new values at its next period.'],
  ['<code>timer_pwm(ch, freq, duty, opts)</code>', 'A full timer. opts: <code>complementary</code> (a second channel with the inverted signal), <code>deadtime</code> (s, delays each rising edge of both), <code>center_aligned</code> (true or false), <code>phase</code> (0 to 1 of a period).'],
  ['<code>pwm_off(ch)</code>', 'Cycle-by-cycle limit: the output goes low now and stays low until the next period.'],
  ['<code>dout(ch, b)</code>', 'A digital level: true is vhi, false is 0. Stops PWM on that channel.'],
  ['<code>dac(ch, volts)</code>', 'An analog level, clamped to 0 … vhi. Stops PWM on that channel.'],
  ['<code>timer_every(period, "name")</code>', 'Calls <code>fn name(s, t)</code> every period seconds, at exact instants. Up to 16 timers.'],
  ['<code>adc_config(ch, opts)</code>', 'Input ch converts on its own: opts <code>bits</code>, <code>fs</code>, or <code>trigger</code> = <code>"pwm0_start"</code>, <code>"pwm0_mid"</code> or <code>"pwm0_end"</code> to sample in step with a PWM channel. Calls on_adc.'],
  ['<code>comp_config(ch, opts)</code>', 'Comparator ch (0 to 15) on an input: opts <code>ain</code>, <code>threshold</code> (V, default 1), <code>hyst</code> (V, default 0). Calls on_comp.'],
  ['<code>log(msg)</code>, <code>print(msg)</code>', 'A line in the Console tab.'],
  ['<code>clamp(x, lo, hi)</code>, <code>sat(x, lo, hi)</code>, <code>min</code>, <code>max</code>', 'Limits.'],
  ['<code>pi()</code>, <code>sqrt</code>, <code>exp</code>, <code>ln</code>, <code>sin</code>, <code>cos</code>, and Rhai\'s float methods (<code>abs</code>, <code>floor</code>, <code>round</code>, <code>tan</code>, <code>atan</code>, <code>log10</code>, <code>to_int</code>, <code>to_float</code>)', 'Maths.'],
  ['<code>q15(x)</code>, <code>q15_to_f(q)</code>, <code>q15_mul</code>, <code>q15_add</code>, <code>q15_sub</code>', 'Q15 fixed point with saturation, as in DSP firmware.'],
])}
<h3>Limits and errors</h3>
<p>Each call runs at most 100 000 operations. A script error becomes an <code>E_SCRIPT</code> diagnostic with the line and column, for example <i>"U3 line 4 col 18: Variable not found: erro"</i>, and stops that block until the code is fixed. A missing step function, an output channel that doesn’t exist and an unknown trigger are reported the same way. The console keeps the last 5000 lines.</p>
<h3>The default program</h3>
${code(`fn init(s) {
    s.integ = 0.0;
}

fn step(s, t, ain) {
    let err = 5.0 - ain[0] * 6.0;            // output divided by 6 on ain0
    s.integ = clamp(s.integ + 0.002 * err, 0.0, 0.95);
    let duty = clamp(s.integ + 0.05 * err, 0.0, 0.95);
    pwm(0, 200e3, duty);                     // 200 kHz PWM on out0
    dout(1, err > 0.5);                      // out1 high while regulating up
}`)}
${example('Print the duty cycle once a millisecond', ['Open <b>Digital control</b>, the digital PI buck.', 'Select the controller, open the Code tab and add <code>timer_every(1e-3, "report");</code> to init, and the function <code>fn report(s, t) { log("integ=" + s.integ); }</code>.', 'Press ' + k('Ctrl+S') + ' and open the Console tab.'], 'A line per millisecond shows the integrator settling as the output reaches 5 V.')}
<p>The browser\'s fallback engine runs a subset of Rhai without adc_config, comp_config and timer_every. The WebAssembly engine, which is normally used, runs all of it.</p>
`;
