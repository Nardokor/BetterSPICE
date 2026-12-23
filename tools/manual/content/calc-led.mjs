// LED resistor / driver and Heatsink and junction calculators (ui/src/calc/defs/led.ts, thermal.ts, adv/led/, adv/thermal/). Numbers from the model code (0.8.1).
import { k, bullets, ref, fig, example } from '../lib.mjs';
import { fieldT, choiceT, resT, msgT, btnT, tabT, checkT, verT, linkT, back } from './calc-kit.mjs';

export const calcLed = () => `
<p>The current an LED string draws and the part that sets it. The Simple view sizes the series resistor from the supply, the LED’s datasheet forward voltage and the current you want. The Advanced view designs the driver over the supply range, the Vf bin and the ambient: a resistor, a current sink (op-amp, MOSFET and sense resistor) or a constant-current regulator, with parallel strings, self-heating, PWM and the light it gives. Group Parts. Search words include led, resistor, series, forward voltage, current limit and indicator.</p>
${back()}
<h3>Simple: the series resistor</h3>
${choiceT([
  ['LED colour', '<b>red</b>, orange, yellow, green, blue, white, uv, ir', 'Sets the LED model’s emission coefficient N and series resistance Rs, as the LED part does: red, orange and yellow N 1.9 and 2 Ω, green 2.0 and 2 Ω, blue, white and UV 2.6 and 2 Ω, infrared 1.6 and 1 Ω.'],
  ['Resistor series', 'E12, <b>E24</b>, E96', ''],
])}
${fieldT([
  ['Supply voltage', 'V', '5', 'Across the resistor and the LEDs together.'],
  ['LED forward voltage', 'V', '2.0', 'At the test current below (red about 2, green 2.1, blue and white 3.2). Reads a selected LED’s vf.'],
  ['LED test current', 'mA, A', '20 mA', 'The current the datasheet gives the forward voltage at. Reads a selected LED’s if_test.'],
  ['LEDs in series', '', '1', '1 to 20 (at most 50 are worked out).'],
  ['LED current', 'mA, A', '10 mA', 'SOLVE. The current you want, or the current a given resistor gives.'],
  ['Resistor', 'Ω, kΩ', '330 Ω (solved)', 'SOLVE, solved when the calculator opens: the nearest standard value, or the resistor you have when the current is solved.'],
])}
<p>The LED is the simulator’s own: IS is fitted so the Shockley law gives the datasheet Vf at the test current, and Vf(I) = n Vt ln(I/IS + 1) + I Rs. So Vf is taken at the working current, not at the test current. R = (Vs − N·Vf) / I. Solving the current finds the current where N·Vf(I) + I·R = Vs.</p>
${resT([
  ['Standard value', 'The nearest value of the series, nearest in ratio (orange).'],
  ['Exact value, Neighbours in E24', 'The exact resistor and the two standard values around it.'],
  ['Current with it', 'The current the standard value really gives.'],
  ['LED current', 'When the current is solved (replaces the four above).'],
  ['Vf per LED', 'At the working current.'],
  ['Resistor power, Resistor rating', 'I²R, and the first of 0.1, 0.125, 0.25, 0.5, 1, 2, 3 and 5 W that is at least twice it.'],
  ['LED power, Supply power', 'N·Vf·I and Vs·I.'],
])}
<p>The plot <b>LED current against voltage</b> draws the LED curve and the resistor’s load line, with the working point marked.</p>
${msgT([
  ['Supply 1.5 V is below the string voltage 1.95 V at 10 mA. Raise the supply or use fewer LEDs in series.', 'The string needs more than the supply. The tiles read 0.'],
  ['Resistor 301 mW is above the 0.25 W of a quarter-watt part. Use a 1 W resistor or lower the supply.', 'Over 0.25 W.'],
  ['Resistor … A 1/8 W part runs hot, use 1/4 W or larger.', 'Over 0.125 W.'],
  ['Current 30.2 mA is above the 20 to 30 mA of an indicator LED. Check the LED’s absolute maximum current.', 'Over 30 mA.'],
  ['Nearest E24 value gives …, … % off target. Use E96 or two resistors in series.', 'The standard value is more than 10 % off.'],
  ['The LEDs drop over 90 % of the supply, so the current follows the supply and Vf closely. A current source holds it steadier.', 'Little headroom.'],
  ['At most 50 LEDs in one string.', 'More than 50.'],
])}
${btnT([
  ['Place as circuit', 'V_LED, R_LED and the LEDs (with the colour, vf and if_test), a probe <i>I LED</i>, in the live view.'],
  ['Apply to the selected resistor', 'The resistor used, into the selected resistors.'],
])}
${example('A red LED on 5 V', ['Open the LED resistor (type <code>led</code>): 5 V, red, 2.0 V at 20 mA, one LED, 10 mA, E24.', 'Press <b>SOLVE</b> on LED current and type Resistor <code>330</code>.'], 'Standard value 300 Ω (exact 305 Ω, neighbours 300 Ω and 330 Ω), 10.2 mA with it, Vf 1.95 V at that current, 31.1 mW in the resistor (rating at least 100 mW). With 330 Ω the current is 9.27 mA.')}
<h3>Advanced: the LED driver</h3>
${fig('calc-adv-led', 'The LED driver’s Advanced view in full screen: a red LED on a 4.5 V to 5.5 V supply and 0 °C to 60 °C ambient, with the three corners, the operating points, the parts, the checks, the current against supply, the Monte Carlo, the strings, the derating and the light.')}
${choiceT([['Driver', '<b>Resistor</b>, Current sink, CC regulator', 'Current sink: an op-amp holds a MOSFET’s source at Vref across a sense resistor, I = Vref / Rs. CC regulator: a constant-current regulator with its accuracy and headroom.']])}
${tabT([
  ['Design', 'The worst check.', 'Result, Operating points, Parts, Checks.'],
  ['Corners and spread', 'Red when the current spread is over 50 %, amber over 30 %.', 'Corners, Checks, I(LED) vs supply, Monte Carlo spread.'],
  ['Strings', 'With two strings or more: red over 20 % imbalance, amber over 10 %.', 'Parallel strings.'],
  ['Driver and parts', 'Resistor: red over its usable rating. Sink or regulator: red when it drops out at Vs min.', 'Parts, Resistor derating (or Driver loss vs supply), Checks.'],
  ['PWM and light', 'Amber with PWM under 1250 Hz.', 'PWM and light.'],
  ['Verify in simulation', 'None.', 'Calculator vs simulation.'],
])}
${fieldT([
  ['Supply Min / Nominal / Max', 'V', '4.5 / 5 / 5.5', 'Group <i>Supply and target</i>. Min and max follow at ±10 % of the nominal until you type them.'],
  ['Ambient Min / Nominal / Max', '°C', '0 / 25 / 60', ''],
  ['Target current', 'mA', '10', ''],
  ['Resistor, or Sense resistor', 'Ω', 'SOLVED', 'The resistor driver’s resistor, or the sink’s sense resistor (nearest E96 to Vref / I).'],
  ['Resistor sizing', '', '<b>Typ = target</b>, Max ≤ target', 'Max ≤ target takes the next value up so the highest corner stays at or under the target.'],
  ['Colour', '', 'Red … IR', 'Group <i>LED (datasheet)</i>. A colour loads typical datasheet figures: red, orange, yellow Vf 1.8 / 2.0 / 2.4 V and −2 mV/°C, green 2.8 / 3.1 / 3.5 V and −3 mV/°C, blue 2.8 / 3.0 / 3.4 V, white 2.8 / 3.0 / 3.3 V and −2.5 mV/°C.'],
  ['Vf min / typ / max', 'V', '1.8 / 2.0 / 2.4', 'The Vf bin of the datasheet.'],
  ['At test current', 'mA', '20', ''],
  ['Vf tempco', 'mV/°C', '−2', ''],
  ['If abs. max, Tj max', 'mA, °C', '30, 115', ''],
  ['Rth j-a (board)', '°C/W', '250', 'For self-heating: Tj = Ta + Rth × I × Vf.'],
  ['LEDs per string, Strings in parallel', '', '1, 1', 'Group <i>Strings</i> (badge 2 × 3). Up to 8 strings.'],
  ['Ballast', '', '<b>Resistor per string</b>, Shared resistor (Driver per string, Shared driver)', ''],
  ['Series, Tolerance, Tempco', ', ±%, ppm', 'E24, 1, 100', 'Group <i>Resistor</i>.'],
  ['Use at most', '%', '50', 'Of the derated package rating.'],
  ['Package (thick film, rating at 70 °C)', '', '0402 … 2512, <b>0805</b>', '0402 62.5 mW, 0603 0.1 W, 0805 0.125 W, 1206 0.25 W, 1210 0.5 W, 2010 0.75 W, 2512 1 W. The rating falls to 0 at 155 °C.'],
  ['Reference, Reference tol., Sense R tol., Min Vds, FET θJA', 'V, ±%, ±%, V, °C/W', '0.5, 1, 1, 0.2, 250', 'Current sink.'],
  ['Accuracy, Headroom, θJA', '±%, V, °C/W', '10, 1.8, 200', 'CC regulator.'],
  ['DC or PWM, Duty, Frequency', ', %, Hz', 'DC, 50, 1000', 'Group <i>PWM and light</i>.'],
  ['Flux at test I, Flux exponent, Flux tempco', 'lm, , %/°C', '7, 1.0, −0.6', 'Light = flux × (I / I<sub>test</sub>)<sup>exponent</sup> × (1 + tempco (Tj − 25)).'],
])}
<p><b>The corners.</b> Each corner puts every limit the same way: <b>Lowest current</b> is Vs min, the Vf max bin, cold and the resistor at +tolerance. <b>Typical</b> is nominal. <b>Highest current</b> is Vs max, the Vf min bin, hot and the resistor at −tolerance. The LED is the simulator’s own with the datasheet tempco added, and its junction temperature is found together with the current. A sink regulates while its headroom is at least Min Vds, else the string is limited by what is left. A regulator scales down in proportion when it lacks headroom. The Monte Carlo draws 700 builds: supply and ambient uniform over their ranges, Vf normal inside the bin (the bin is ±3σ), the tolerances ±3σ.</p>
${resT([
  ['Resistor, Sense resistor or CC regulator', 'The part that sets the current.'],
  ['Current', 'Typical, and the target.'],
  ['Range', 'Lowest to highest corner, and the spread as % of typical. Amber over 30 %, red over 50 %.'],
  ['R power or Driver loss', 'At the worst corner (with the duty in PWM).'],
  ['R package or Headroom', 'The smallest package whose rating covers the power and voltage, or the sink’s headroom at the lowest corner.'],
  ['LED Tj', 'At the hot corner.'],
  ['Efficiency', 'LED power over supply power, typical.'],
  ['Light', 'From the lowest-current corner to the highest, as % of typical, with Tj. The first number belongs to the lowest-current corner, so a hot corner can read like 96–72 %.'],
])}
<p>The <b>Corners</b> table gives supply, Vf bin, ambient, resistor, Vf at the current and Tj, current, Tj, power and brightness for each corner. <b>I(LED) vs supply</b> draws the three corners over the supply range with the other driver dashed. <b>Parallel strings</b> compares a resistor per string with a shared one for each Vf bin, and the hottest string. <b>Parts</b> gives what to order (resistor, its rating at 70 °C, working voltage, how many, the LED’s If max and Tj, and the Vf bin for at least 70 % light), the table <b>Driver options</b> comparing the three drivers, and <b>Copy</b>, <b>Copy BOM line</b> and <b>Find resistors</b> (which closes the calculator and searches the library for the resistor’s value).</p>
${checkT([
  ['Highest current vs LED rating', 'I · If max', 'If max ≥ 1.1 × I', 'Up to If max', 'Over'],
  ['Lowest current vs target', 'I · target', '80 % of target or more', '60 % or more', 'Less'],
  ['Current spread', '% min to max', '30 % or less', '50 % or less', 'More'],
  ['Headroom across the resistor', '% of Vs min', '20 % or more', '10 % or more', 'Less'],
  ['Resistor power vs derated rating', 'W · usable rating', 'Within it', 'Up to 1.25 × it', 'More'],
  ['Resistor voltage', 'V · package maximum', '1.5 × margin', 'Within it', 'Over'],
  ['Nearest E24 value', 'R · % off target', 'Within 5 %', 'Within 10 %', 'More'],
  ['Regulates at Vs min (sink, regulator)', 'V · Vsat or headroom', '1.5 × what it needs', 'What it needs', 'Drops out'],
  ['Driver junction', '°C · P × θ', 'Under 125 °C', 'Under 150 °C', 'More'],
  ['LED junction', '°C · Tj max', '10 °C under it or more', 'Under it', 'Over'],
  ['String current sharing', '% · ballast', '10 % or less', '20 % or less', 'More'],
  ['PWM flicker (IEEE 1789)', 'frequency', '1.25 kHz or more', '90 Hz or more', 'Less'],
])}
${msgT([
  ['Current spread −31 % / +25 %: the resistor drops 3.06 V of 5 V. Use fewer LEDs per string, a higher supply or a current sink (4 % spread).', 'A resistor driver with a spread over 50 %.'],
  ['Highest-corner current … is above the 30 mA rating. Use R ≥ … (10 % margin) or a current sink.', 'Over the LED’s rating.'],
  ['LED Tj … (Rth … °C/W × …) is above the 115 °C limit. Add copper under the LED or lower the current.', 'LED too hot.'],
  ['3 LEDs need …, the supply is …. Use fewer LEDs per string or a boost driver.', 'The string needs more than the supply.'],
  ['Resistor 72.3 mW at 60 °C. A 0805 allows 62.5 mW at 50 % of its derated rating. Use a 1206 or two resistors in series.', 'Resistor over its usable rating.'],
  ['Regulator drops out at 10.8 V with the Vf max bin: current 8.96 mA. Use one LED fewer per string or a lower reference.', 'Sink or regulator drops out.'],
  ['Shared resistor: string currents differ by … % and the hot string runs away. Use one resistor per string.', 'Shared ballast over 20 % imbalance.'],
  ['PWM 1 kHz at 100 % modulation is above the IEEE 1789 low-risk line. Use ≥ 1.25 kHz (low risk) or ≥ 3 kHz (no observable effect).', 'PWM under 1250 Hz.'],
  ['Nominal supply … is outside the … to … range. Set min and max around it.', 'Typed range does not hold the nominal.'],
])}
<p><b>Verify in simulation</b> places the driver at a chosen <b>Corner</b> (Lowest current, Typical, Highest current) and compares: <i>LED current (op)</i> within 3 %, <i>Vf each</i> within 30 mV, <i>LED junction (rth_ja)</i> within 3 °C, <i>Resistor power</i> or <i>Driver power</i> within 6 %, and <i>Current from Vs min to max</i> (a DC sweep) within 4 %. <i>Light output</i> is not simulated: the engine has no photometric model. The placed LED carries the band gap eg for the datasheet tempco. From 0.8.1 the engine sets it by itself (${ref('dev-semis#LED')}), and the written value keeps older engines right.</p>
${btnT([
  ['Place and run', 'The chosen driver at the chosen corner: V_LED, R_LED and the LEDs with colour, vf, if_test, vf_tol, rth_ja, tamb and eg, or the sink (Q_LED, R_SENSE, U_LED, V_REF), or an ideal current source for the regulator, in the split live view with a probe on the LED current.'],
  ['Run corners', 'Three circuits side by side (_MIN, _TYP, _MAX), an operating point, and <i>LED current, lowest current corner</i> and the others within ±3 % of the calculator.'],
  ['Sweep supply', 'A DC sweep of V_LED from 0.9 × Vs min to 1.15 × Vs max, typical corner.'],
  ['Monte Carlo (200 runs)', 'tol on the supply, the driver parts and the LED bin, a Monte Carlo of the operating point (seed 1). <i>LED current</i> within the 99.73 % limits.'],
  ['Apply to R', 'Resistor driver with a resistor selected: its value.'],
])}
${linkT([['Supply voltage', 'Supply Nominal'], ['LED forward voltage, LED test current', 'Vf typ, At test current'], ['LEDs in series', 'LEDs per string'], ['LED current', 'Target current'], ['LED colour, Resistor series', 'Colour, Series']])}
${example('Why a resistor spreads, and a sink does not', ['Open the LED resistor and press <b>Advanced</b>: 5 V ±10 %, red, 10 mA, 0 to 60 °C.', 'Open <b>Driver and parts</b> and read the table <b>Driver options</b>.'], 'The resistor is 300 Ω. The current runs from 7.07 mA (4.5 V, Vf max bin, 0 °C) to 12.8 mA (5.5 V, Vf min, 60 °C, Tj 65 °C): a 56 % spread, so <i>Current spread</i> fails and the warning suggests a current sink. The table shows the sink at 9.8 to 10 mA (4 %) and the CC regulator at 9 to 11 mA (20 %). <b>Run corners</b> passes at all three corners.')}
`;

export const calcThermal = () => `
<p>How hot a power part’s junction gets, and the heatsink, interface or copper it needs. The Simple view is the series ladder of thermal resistances. The Advanced view adds the part’s transient thermal impedance (four Foster stages), pulses, interface materials, PCB copper with vias, natural or forced air, an enclosure, derating and other parts on the same heatsink. Group Parts. Search words include thermal, heatsink, junction, theta, rth, derating and tj.</p>
${back()}
<h3>Simple: the thermal ladder</h3>
${fieldT([
  ['Power dissipated', 'W', '5', 'Reads the selected part, or its mean power while the live view runs.'],
  ['Junction to case θJC', '°C/W', '1.5', 'From the part’s datasheet.'],
  ['Case to heatsink θCS', '°C/W', '0.5', 'Paste or pad. Typical 0.2 to 1.'],
  ['Heatsink to ambient θSA', '°C/W', '8 (solved)', 'SOLVE. The heatsink needed for the junction limit.'],
  ['Ambient temperature', '°C', '25', ''],
  ['Junction limit', '°C', '125', 'The datasheet maximum, or a lower design limit.'],
])}
<p>Tj = Ta + P (θJC + θCS + θSA), Tc = Ta + P (θCS + θSA), Ts = Ta + P θSA, and the heatsink needed is θSA = (Tj<sub>max</sub> − Ta) / P − θJC − θCS. θSA is the only field with SOLVE and it opens solved, so this view shows the heatsink needed for the limit.</p>
${resT([
  ['Heatsink needed', 'The θSA for the junction limit (orange).'],
  ['Junction Tj, Case Tc, Heatsink Ts', ''],
  ['Total θ', 'θJC + θCS + θSA.'],
  ['Power limit', '(Tj<sub>max</sub> − Ta) / total θ.'],
])}
${msgT([
  ['θJC and θCS alone give Tj 175 °C at 50 W. No heatsink holds 125 °C. Lower the power, the ambient or the resistances.', 'The solved θSA is zero or negative.'],
  ['Tj is within 15 °C of the limit. Keep margin for hot days and for θ rising with age.', 'Little margin.'],
  ['Heatsink above 90 °C, hot enough to burn skin and to heat nearby parts.', 'Ts over 90 °C.'],
  ['θCS above 2 °C/W points to a poor interface. Check the pad or paste and the mounting torque.', 'θCS over 2.'],
])}
<p>The drawing <b>Thermal ladder</b> shows Tj, Tc, Ts and Ta with each resistance and its drop (<i>Heat flows left to right: each resistance drops P × θ degrees</i>). <b>Add the result as a note</b> puts a text on the sheet: <i>Thermal: 5 W at 25 °C ambient / Tj 125 °C, Tc 117.5 °C, Ts 115 °C / θJC 1.5 + θCS 0.5 + θSA 18 °C/W</i>.</p>
${example('The heatsink a 5 W part needs', ['Open Heatsink and junction (type <code>heatsink</code>): 5 W, θJC 1.5, θCS 0.5 °C/W, 25 °C, limit 125 °C.'], 'Heatsink needed 18 °C/W. Tj 125 °C, Tc 117.5 °C, Ts 115 °C, total θ 20 °C/W, power limit 5 W, and the warning that the heatsink is above 90 °C.')}
<h3>Advanced: heatsink, board and pulses</h3>
${fig('calc-adv-thermal', 'Heatsink and junction, Advanced, in full screen: 12 W in a TO-220 on a natural-air heatsink shared with a 4 W rectifier, with the warm-up, the parts, the checks, the transient thermal impedance, the heatsink against its rise, the shared heatsink, the derating and the interface materials.')}
${choiceT([
  ['Mount', '<b>Heatsink</b>, PCB copper, Free air', 'PCB copper changes a TO-220 or TO-247 to D2PAK and lowers a power over 5 W to 2.5 W. Heatsink from a small package picks TO-220.'],
  ['Air', '<b>Natural</b>, Forced', ''],
  ['Load', '<b>Continuous</b>, Pulsed', ''],
])}
${tabT([
  ['Design', 'The worst check.', 'Result, Parts, Checks.'],
  ['Pulses', 'Pulsed: red when the peak Tj is over Tj max, amber over the design limit or with a swing over 40 °C.', 'Transient thermal impedance, Warm-up or Tj pulse train, Pulse train.'],
  ['Heatsink and board', 'Red over Tj max, amber over the design limit.', 'The mount plot, Interface materials or Board changes and Thermal vias, Parts.'],
  ['Derating', 'Green within the power limit, else red.', 'Power derating, Checks.'],
  ['Shared heatsink', 'Heatsink with other parts on: red when one is over its limit, amber within 25 °C of it.', 'Shared heatsink.'],
  ['Verify in simulation', 'None.', 'Calculator vs simulation.'],
])}
${fieldT([
  ['Power (or Pulse power, Pulse width, Period)', 'W (W, ms, ms)', '12 (60, 5, 50)', 'Group <i>Power and limits</i>. Pulsed shows the average and the duty.'],
  ['Ambient outside, Enclosure rise', '°C', '40, 10', 'The air at the part is outside plus the rise.'],
  ['Tj design limit, Tj absolute max', '°C', '125, 150', ''],
  ['Package', '', '<b>TO-220</b>, TO-247, D2PAK, DPAK, SON 5×6', 'Group <i>Part</i>. Sets the contact area, θJC and θJA: TO-220 1.1 cm², 0.9, 62 °C/W, TO-247 2.4 cm², 0.45, 40, D2PAK 0.9 cm², 0.9, 62, DPAK 0.36 cm², 1.5, 100, SON 5×6 0.2 cm², 1.2, 125.'],
  ['Stage 1 to 4 R and τ', '°C/W, s', '0.06/30 µs, 0.2/0.6 ms, 0.39/6 ms, 0.25/40 ms', 'Zth j-c as four Foster stages (the die-attach stack).'],
  ['θJC', '°C/W', '0.9', 'Editing it scales the four stages to sum to it.'],
  ['Interface', '', 'Grease, Phase change, Gap pad, Mica + grease, Dry metal, <b>Typed</b>', 'Group <i>Interface (TIM)</i>, heatsink only. A material gives θCS = t/(kA) + Rc/A from its thickness, k and contact resistance (grease 25 µm, 0.8 W/mK).'],
  ['θCS', '°C/W', '0.5', 'Typed interface.'],
  ['θSA natural, ΔT 75', '°C/W', '3.0', 'Group <i>Heatsink</i>: the catalog rating at a 75 °C rise.'],
  ['Mass (aluminium)', 'g', '80', 'For the warm-up time.'],
  ['θSA forced, datasheet, at air speed, Your air speed', '°C/W, m/s, m/s', '1.2, 2, 2', 'Forced air.'],
  ['Base width, length, thickness, spreading', 'mm', '50, 60, 4, <b>In θSA</b>', 'Add spreading adds the base spreading resistance.'],
  ['Copper area top, Lower layers, Thermal vias, Via drill, Plating, Board thickness, Board area', 'cm², cm², , mm, µm, mm, cm²', '6.45, 6.45, 9, 0.3, 25, 1.6, 50', 'PCB copper. Also 1 oz or <b>2 oz</b>, 1, 2 or 4 layers, vertical or horizontal, bare board ignored or included.'],
  ['θJA (datasheet)', '°C/W', '62', 'Free air.'],
  ['Other parts, same heatsink', '', 'D2 rectifier 4 W on', 'Up to three rows: name, power, Tj max, θJC, θCS, each with a tick.'],
])}
<p><b>How it is worked out.</b> A natural-convection θSA scales as (75/ΔT)<sup>0.25</sup>, solved together with the rise the total power gives. Forced air scales as 1/√v. The heatsink carries this part and the other ticked parts, and each junction sits P (θJC + θCS) above it. The PCB mount is an annular copper fin (Incropera) with convection and radiation from both faces, lower layers through plated vias and the FR-4, solved together with its temperature. Pulses use the Foster stages plus the interface and mount stages (the heatsink’s τ from its θ and mass): the periodic steady state by superposition, the single pulse as Zth(tp) = Σ R (1 − e<sup>−tp/τ</sup>), and the datasheet form D·Rth + (1 − D)·Zth(tp).</p>
${resT([
  ['Tj (Tj peak when pulsed)', 'Against the design limit and the maximum. Amber over the design limit, red over the maximum.'],
  ['Case Tc', ''],
  ['Heatsink, Board under part, or Inside ambient', 'Its temperature, with what flows into it.'],
  ['P limit', 'The continuous power for the design limit.'],
  ['θSA needed, Copper needed, or θJA used', 'With the catalog equivalent at ΔT 75 °C, or the air speed, or the 2 oz and 1 oz copper per layer.'],
  ['Total θ', 'Rise over average power.'],
  ['Warm-up or Swing', 'The mount’s time constant, or the Tj swing per pulse.'],
  ['θCS or Vias', 'The interface, or the vias and their θ.'],
])}
<p>A stacked bar shows the rise above the outside air: enclosure, other parts, heatsink, interface and junction to case. <b>Parts</b> gives the heatsink to buy (θSA at the working rise and at ΔT 75, a volume range, the air speed needed), the interface, its insulation and the fixing, or the copper, vias and layers for a PCB.</p>
${checkT([
  ['Junction vs design limit', 'Tj · limit', 'Within it', 'Up to Tj max', 'Over'],
  ['Junction vs absolute max', 'Tj · max', '20 °C margin', 'Within it', 'Over'],
  ['Temperature swing per pulse', '°C', '40 °C or less', '80 °C or less', 'More'],
  ['Tj, single pulse', 'Tj · Zth(tp)', 'Within Tj max', '', 'Over'],
  ['D2 rectifier on the sink', 'Tj · its max', '25 °C under it', 'Within it', 'Over'],
  ['Heatsink surface', 'Ts', '60 °C or less', 'Hotter: guard it', ''],
  ['Interface vs package', 'θCS · θJC', 'θCS ≤ θJC', 'Up to 2 × θJC', 'More'],
  ['Sink ΔT vs catalog 75 °C', 'ΔT', '40 °C or more', 'Less: θSA is worse than the catalog', ''],
  ['Board next to the part', 'Ts · FR-4 105 °C', '105 °C or less', '130 °C or less', 'More'],
])}
${msgT([
  ['Tj 188 °C is above the 150 °C maximum. Use θSA ≤ 0.97 °C/W, a better interface or forced air.', 'Over the maximum on a heatsink. On a PCB: <i>Board limit … Add copper and vias or use a heatsink.</i> In free air: <i>Add a heatsink.</i>'],
  ['Tj 24 °C above the 125 °C design limit.', 'Over the design limit.'],
  ['θCS … °C/W is above θJC … °C/W. Use grease or phase change on a flat heatsink, or a thinner pad.', 'The interface dominates.'],
  ['Heatsink rise 52 °C. Catalog natural-convection θSA is for ΔT 75 °C, so θSA is 9 % higher here (included).', 'A rise under 40 °C... or any rise below 75 °C that changes θSA.'],
  ['ΔTj … °C per pulse. Repeated swings fatigue the die attach and bond wires. Lower the pulse power or add thermal mass near the die.', 'A swing over 40 °C.'],
  ['D2 rectifier: Tj … °C, above its 175 °C limit.', 'A shared part over its limit.'],
])}
<p><b>Verify in simulation</b> places the thermal network as a circuit (1 A = 1 W, 1 V = 1 °C, 1 Ω = 1 °C/W, 1 F = 1 J/K): a current source of the average power into TJ, each stage as R in parallel with C = τ/R, a source for the ambient. It checks <i>Steady Tj</i> and <i>Heatsink Ts</i> (operating point), <i>Warm-up, Tj at τ</i> (transient) and <i>Zth single pulse at tp</i>. The heatsink θ from the air flow or copper and the peak Tj of a pulse train are calculator only.</p>
${btnT([
  ['Place thermal network', 'The network (P_TJ, RTHn, CTHn, P_OTHERS, V_AMB), TJ and TS labelled, an operating point. Measurements <i>Junction temperature</i> V(TJ) and <i>Heatsink temperature</i> (or <i>Board temperature</i>) V(TS), ±0.1 °C.'],
  ['Apply θ', 'With a diode, LED, transistor, regulator or op-amp selected: rth_jc, rth_ca, tamb and cth on it, so its self-heating gives the same Tj.'],
])}
${linkT([['Power dissipated, Ambient temperature, Junction limit', 'Power, Ambient outside, Tj design limit'], ['θJC, θCS, θSA', 'θJC, typed θCS, θSA natural ΔT 75']])}
${example('A TO-220 sharing a heatsink', ['Open Heatsink and junction, press <b>Advanced</b>: 12 W, TO-220, natural air, 3 °C/W at ΔT 75, 40 °C plus 10 °C in the box, a 4 W rectifier on the same heatsink.', 'Press <b>Place thermal network</b>.'], 'Tj 119.3 °C, Tc 108.5 °C, the heatsink at 102.5 °C with 16 W in 3.28 °C/W (its θ at a 52 °C rise), power limit 13.4 W, θSA needed 3.64 °C/W (3.41 in the catalog), warm-up 236 s. The rectifier runs at 110.6 °C. <i>Heatsink surface</i> is amber (guard it). V(TJ) reads 119.3 °C and passes.')}
${example('A D2PAK on copper', ['Set <b>Mount</b> to <b>PCB copper</b>: 2.5 W, 6.45 cm² of 2 oz on two layers, nine vias.'], 'Tj 148.8 °C with θ board 38.6 °C/W and a power limit of 1.76 W. It needs 13.5 cm² of 2 oz per layer (15.8 cm² of 1 oz). <i>Board next to the part</i> fails at 147 °C against the 105 °C FR-4 limit.')}
<p><b>Sources.</b> JEDEC JESD51-1 and TI SPRA953 for the thermal ladder, Incropera for the annular fin, Lee, Song, Au and Moran (1995) for spreading, Abramowitz and Stegun 9.8 for the Bessel functions. Interface and thick-film figures are typical and marked to be replaced by yours. The tests check the ladder, the (ΔT/75)<sup>−0.25</sup> scaling, θCS for grease (0.42 °C/W on 1.1 cm²), the Foster stack, and the placed network against bspice.</p>
`;
