// Device reference, extended library part B: light and field sensors, LED assemblies and lamps, power ICs,
// protection parts, and the transmission line chapter.
import { fig, pair, tbl, k, note, bullets, example, params, fields, esc, ref, code, m } from '../lib.mjs';
import { facts } from './devices-ext-a.mjs';

const D = 'Default, inspector, part file';
const F = 'File or All parameters';
const L = 'Live slider';

export const sensors = () => `
<h3>Light and field sensors</h3>
<p>These sensors have a live input: illuminance <b>lux</b>, irradiance <b>g</b> or magnetic field <b>b</b>. Drag it while the circuit runs. A photodiode or phototransistor can also be lit by an LED in the circuit: set <b>link</b> to the LED's designator and its current adds link_gain lux per amp (10 mA gives 1000 lx by default), which makes a complete optical link.</p>
${facts('photodiode', 'D', 'anode, cathode', 'pin, ir, uv (same physics)', 'approximate, verified ±0 %')}
${params([['Sensitivity', 's_lux', 'A/lx', '50 nA/lx', '> 0', D, 'Photocurrent = s_lux x lux, a reverse current.'], ['Illuminance', 'lux', 'lx', '100', '≥ 0', L, ''], ['Dark current', 'i_dark', 'A', '2 nA', '> 0', D, 'Also the diode saturation current.'], ['Junction capacitance', 'cj0', 'F', '70 pF', '≥ 0', D, 'Constant.'], ['Linked emitter', 'link', 'part id', 'none', '', F, 'An LED or diode in the circuit.'], ['Link gain', 'link_gain', 'lx/A', '10<sup>5</sup>', '≥ 0', F, '']])}
${facts('phototr', 'Q', '2pin: collector, emitter. 3pin: plus base.', '2pin, 3pin', 'approximate')}
${params([['Sensitivity', 's_lux', 'A/lx', '1 µA/lx', '> 0', D, 'Collector light current per lux.'], ['Illuminance', 'lux', 'lx', '100', '≥ 0', L, 'Followed with the rise time.'], ['Current gain', 'bf', '', '500', '> 0', D, ''], ['Dark current', 'i_dark', 'A', '100 nA', '> 0', D, ''], ['Rise / fall time', 'tr', 's', '15 µs', '> 0', D, ''], ['Linked emitter, gain', 'link, link_gain', '', 'none, 10<sup>5</sup>', '', F, '']])}
${facts('ldr', 'R', 'a, b', 'none', 'approximate')}
<p>R = min(r_dark, r10 · (lux / 10)<sup>-gamma</sup>): the dark resistance is the ceiling, following light changes with t_rise (brighter) or t_fall (darker).</p>
${params([['Resistance at 10 lx', 'r10', 'Ω', '15 kΩ', '> 0', D, ''], ['Gamma', 'gamma', '', '0.7', '> 0', D, 'Log-log slope.'], ['Dark resistance', 'r_dark', 'Ω', '1 MΩ', '> 0', D, ''], ['Illuminance', 'lux', 'lx', '100', '≥ 0', L, ''], ['Response time', 't_rise, t_fall', 's', '20 ms, 30 ms', '> 0', D, '']])}
${facts('solar', 'SC', '+, -', 'none', 'approximate, verified ±0.03 %')}
<p>The single-diode model: a photocurrent isc · g / 1000, a diode set by voc and the number of cells, series and shunt resistance. The open-circuit voltage scales with cells, isc is the whole module's current.</p>
${params([['Short-circuit current', 'isc', 'A', '0.1', '> 0', D, 'At 1000 W/m².'], ['Open-circuit voltage per cell', 'voc', 'V', '0.6', '> 0', D, ''], ['Cells in series', 'cells', '', '1', '1 to 1000', D, ''], ['Irradiance', 'g', 'W/m²', '1000', '≥ 0', L, ''], ['Series resistance', 'rs', 'Ω', '0.1', '≥ 0', D, ''], ['Shunt resistance', 'rsh', 'Ω', '1 kΩ', '> 0', D, ''], ['Ideality', 'n', '', '1.3', '> 0', D, '']])}
${example('Find the maximum power point', ['Place a solar cell (cells 36) and a resistor across it. Set up a parameter step of the resistor over <code>5, 10, 20, 40, 80</code> with a short transient.', 'Read the power readout of the cell, or probe the voltage and current.'], 'The power peaks at one load value: the maximum power point, near 80 % of the open-circuit voltage.')}
${facts('hall', 'U', 'VCC, GND, OUT', 'switch (unipolar), latch (bipolar), omni (omnipolar), linear', 'approximate')}
<p>A switch turns on (output low) above bop and off below brp. A latch turns on above bop and off below -bop. An omnipolar switch reacts to either pole. The linear sensor outputs VCC/2 plus sens x B, ratiometric to a 5 V reference.</p>
${params([['Magnetic field', 'b', 'mT', '0', 'any', L, ''], ['Operate point', 'bop', 'mT', '10', 'any', D, ''], ['Release point', 'brp', 'mT', '7 (latch -bop)', 'below bop', D, ''], ['Sensitivity', 'sens', 'mV/mT', '14', 'any', D, 'Linear.'], ['Supply current', 'icc', 'A', '4 mA', '≥ 0', D, ''], ['Open-drain output', 'od', '0 / 1', '1 (omni 0)', '', D, 'Open drain needs a pull-up.']])}
`;

export const leds = () => `
<h3>LED assemblies and displays</h3>
${facts('led_rgb, led_bar, seg7, seg7x4, ledmatrix', 'LED, DS', 'led_rgb: r, g, b, com. led_bar: a1, k1, a2, k2 … seg7: a … g, dp, com. seg7x4: a … g, dp, d1 … d4. ledmatrix: r1 … r8, c1 … c8.', 'led_rgb, seg7, seg7x4: cc (common cathode), ca (common anode). led_bar: 10, 8, 4. ledmatrix: row_anode, row_cathode', 'approximate, LEDs exact')}
<p>Arrays of LEDs, each fitted to its forward voltage at the test current, with no series resistance: add the resistors as on a real board. Each LED glows on the canvas in proportion to its current. A multiplexed display works as on hardware: drive the digit commons in turn. The four-digit display (<code>seg7x4</code>) shares its segment pins between the digits, and the digit whose common is driven lights, so a scanned display shows all four digits at once.</p>
${fig('seg7x4', 'The four-digit multiplexed display in its example, with the shared segment lines and one select line per digit.', '', { crop: false })}
${params([['Forward voltage', 'vf', 'V', '2.0', '> 0', D, 'Every LED of a bar, display or matrix.'], ['Forward voltage, red / green / blue', 'vf_r, vf_g, vf_b', 'V', '2.0, 3.1, 3.1', '> 0', D, 'RGB LED.'], ['Test current', 'if_test', 'A', '10 mA (RGB 20 mA)', '> 0', D, 'Where vf is measured, and full brightness.']])}
<h3>Lamps</h3>
${facts('lamp', 'LA', 'a, b', 'lamp (incandescent), neon', 'approximate, verified ±0 %')}
<p>An incandescent lamp is a tungsten filament: its resistance rises with temperature (about 14 times from cold to hot), and its temperature comes from the power it radiates. It shows the real inrush current. A neon lamp strikes at v_strike and holds at v_maint.</p>
${params([['Rated voltage', 'v_rated', 'V', '12', '> 0', D, ''], ['Rated power', 'p_rated', 'W', '5', '> 0', D, ''], ['Filament time constant', 'tau', 's', '50 ms', '> 0', D, ''], ['Strike voltage', 'v_strike', 'V', '90', '> 0', D, 'Neon.'], ['Maintaining voltage', 'v_maint', 'V', '60', '> 0', D, 'Neon.'], ['Rated current', 'i_rated', 'A', '1 mA', '> 0', D, 'Neon.']])}
<h3>Addressable LEDs</h3>
${facts('ws2812', 'LED', 'VDD, DOUT, GND, DIN', 'ws2812b (24 bits, GRB), sk6812_rgbw (32 bits)', 'approximate')}
<p>Decodes the first 24 (or 32) pulses on DIN into its colour, then repeats further pulses on DOUT, so LEDs can be chained. A low longer than t_reset latches. The readouts show the latched red, green and blue.</p>
${params([['LED current per colour', 'i_led', 'A', '12 mA', '≥ 0', D, 'At full brightness.'], ['One-bit threshold', 't_th', 's', '0.6 µs', '> 0', D, 'A high pulse longer than this is a 1.'], ['Reset time', 't_reset', 's', '50 µs', '> 0', D, ''], ['Quiescent current', 'idd', 'A', '1 mA', '≥ 0', D, '']])}
`;

export const powerIcs = () => `
<h3>Power ICs</h3>
<p>These are regulators and drivers with their real pins: enable, feedback, switch node, power good. Unlike the power block (${ref('dev-ics#Power block')}) they are wired like the real chip, with the external divider, inductor and capacitors.</p>
<h4>LDO regulator ICs</h4>
${facts('ldo', 'U', 'fixed3: IN, GND, OUT. adj3 (LM317): ADJ, OUT, IN. en5 (SOT-23-5): IN, GND, EN, NC, OUT. en_pg: IN, OUT, EN, PG, GND. neg3 (79xx): GND, IN, OUT. ams1117: GND, OUT, IN. adj5 (MIC29752): EN, IN, GND, OUT, ADJ.', 'fixed3, adj3, en5, en_pg, neg3, ams1117, adj5', 'approximate, LM317 verified ±0.76 %')}
<p>A pass element that regulates the output to vset (or vref above ADJ for the adjustable types), limited by the dropout and the current limit, with a small sink, an overvoltage clamp and a resistance from the output to ground. Enable pins turn it on above ven_on. The power-good output is open drain and releases above 92 % of the target.</p>
${params([['Output voltage', 'vset', 'V', '3.3 (neg3 5)', 'any (magnitude used)', D, 'Fixed types.'], ['Reference / ADJ voltage', 'vref', 'V', '1.25 (adj5 1.24)', '> 0', D, 'Adjustable types: Vout = vref x (1 + R2/R1).'], ['Dropout', 'vdo', 'V', '0.3 (ams1117 and adj3 1.2)', '≥ 0', D, 'At ilim.'], ['Dropout at zero current', 'vdo0', 'V', '0', '≥ 0', D, 'Headroom at no load. The dropout rises from here to vdo at ilim. 0: proportional to the current.'], ['Ripple rejection (PSRR)', 'psrr_db', 'dB', 'none', '≥ 0', D, 'Above the PSRR corner. Empty: none.'], ['PSRR corner', 'psrr_fc', 'Hz', '159', '> 0', D, 'Below the corner the rejection improves 20 dB per decade.'], ['Ripple by PSRR only', 'lnr_dc', '0 / 1', '0', '', D, 'The line regulation acts on slow input changes only.'], ['Output to ground', 'rdis', 'Ω', '1 MΩ', '> 0', D, 'The resistance inside the part.'], ['Enable to ground', 'ren', 'Ω', '1 MΩ', '> 0', D, 'en5, en_pg and adj5. The pull-down inside the EN pin.'], ['Negative output', 'neg', '0 / 1', '0 (neg3 1)', '', D, 'The output is below the reference pin.'], ['Current limit', 'ilim', 'A', '0.6 (ams1117 1.0)', '> 0', D, ''], ['Quiescent current', 'iq', 'A', '50 µA', '≥ 0', D, ''], ['ADJ pin current', 'iadj', 'A', '50 µA', '≥ 0', F, 'adj3.'], ['Enable threshold', 'ven_on', 'V', '1.0', '≥ 0', D, ''], ['Output resistance', 'rout', 'Ω', '0.02', '> 0', F, ''], ['ADJ transconductance', 'gm', 'A/V', '10<sup>4</sup>', '> 0', F, 'adj5.']])}
${example('An LM317 at 5 V', ['Place an LDO IC, variant adj3. Wire IN to 9 V, put a 240 Ω resistor between OUT and ADJ and a 720 Ω resistor between ADJ and ground, and add a 100 mA load.', 'Probe OUT.'], 'OUT settles at 1.25 x (1 + 720/240) = 5.0 V. Lower the input with its slider and the output follows the input 1.2 V below once it is in dropout.')}
<h4>Buck converter ICs</h4>
${facts('buckic', 'U', 'async, module: VIN, SW, GND, FB, EN, BST. sync: plus PG.', 'async (external diode), sync, module', 'approximate')}
<p>Regulates V(FB) to vref, so the external divider sets the output, and sources the inductor current from SW. By default it’s an averaged model, fast and smooth. Set <b>ripple</b> above 0.5 for the switching peak-current-mode form, which shows the real switch node and ripple in a transient. EN has a pull-up to VIN, so an open EN enables. The reference soft-starts over ss_time.</p>
${params([['Feedback voltage', 'vref', 'V', '0.8', '> 0', D, ''], ['Switching frequency', 'fsw', 'Hz', '500 kHz', '> 0', D, 'Switching form.'], ['Switch current limit', 'ilim', 'A', '3', '> 0', D, ''], ['High-side / low-side Rds(on)', 'ron_hs, ron_ls', 'Ω', '0.1, 0.08', '> 0', D, ''], ['Soft-start time', 'ss_time', 's', '1 ms', '≥ 0', D, ''], ['Maximum duty', 'dmax', '', '0.95', '0.05 to 1', F, ''], ['Enable threshold', 'ven_on', 'V', '1.2', '≥ 0', F, ''], ['Quiescent current', 'iq', 'A', '0.5 mA', '≥ 0', D, ''],
  ['Switching form', 'ripple', '', '0', '0 to 1', F, 'Above 0.5: switching.'], ['Error-amp gain', 'kp', 'A/V', '2', '> 0', F, ''], ['Dead time', 'deadtime', 's', '20 ns', '≥ 0', F, 'sync.'], ['Reverse current limit', 'ilim_neg', 'A', '0 (diode emulation)', '≥ 0', F, '']])}
<h4>Boost converter ICs</h4>
${facts('boostic', 'U', 'async: SW, GND, FB, EN, VIN. sync: plus VOUT.', 'async (MT3608), sync', 'approximate')}
<p>Peak-current-mode boost: a low-side switch from SW to ground, a PI loop on FB, slope compensation. The async type needs an external diode. EN has a pull-down, so an open EN disables it. It runs above 2 V input.</p>
${params([['Feedback voltage', 'vref', 'V', '0.6', '> 0', D, ''], ['Switching frequency', 'fsw', 'Hz', '1.2 MHz', '> 0', D, ''], ['Switch current limit', 'ilim', 'A', '4', '> 0', D, ''], ['Switch on resistance', 'ron', 'Ω', '0.08', '> 0', D, ''], ['Maximum duty', 'dmax', '', '0.9', '0.05 to 0.98', D, ''], ['Soft-start time', 'ss_time', 's', '1 ms', '≥ 0', F, ''], ['Slope compensation', 'slope', 'A/s', '0.3 x ilim x fsw', '≥ 0', F, '']])}
<h4>Load switches, eFuses and ideal diodes</h4>
${facts('loadsw', 'U', 'loadsw: VIN, VOUT, ON, GND. efuse: VIN, VOUT, EN, ILIM, GND. ideal_diode: IN, OUT, CE, GND. hiside: IN, OUT, ON, GND.', 'loadsw, efuse, ideal_diode, hiside', 'approximate')}
<p>A switch with a controlled output rise and no reverse current. The output of an eFuse rises in a straight line over the rise time, so the inrush into a capacitor is constant (1.3.0). The other types rise smoothly. The eFuse limits current to k_ilim / R_ILIM and shuts off after t_flt in limit, until its enable is toggled. The ideal diode conducts only forward, with about 20 mV drop.</p>
${params([['On resistance', 'ron', 'Ω', '0.03', '> 0', D, ''], ['Output rise time', 't_rise', 's', '1 ms', '> 0', D, ''], ['ILIM constant', 'k_ilim', 'A·Ω', '10<sup>5</sup>', '> 0', F, 'eFuse limit = k_ilim / R_ILIM.'], ['ON / EN threshold', 'von', 'V', '1.0', '≥ 0', D, 'On above it.'], ['Enable hysteresis', 'von_hys', 'V', '0', '≥ 0', D, 'Off below the threshold less this value.'], ['Enable active low', 'en_low', '0 / 1', '0', '', D, 'On below the threshold, off above threshold plus hysteresis.'], ['Threshold from VIN', 'von_ref', '0 / 1', '0', '', D, 'The threshold counts from VIN instead of GND, as a high-side gate does.'], ['Current limit', 'ilim', 'A', '2', '> 0', D, 'Load switch: limits only when you set it.'], ['Quick output discharge', 'qod', '0 / 1', '1', '', F, '100 Ω on VOUT while off.'], ['Fault time', 't_flt', 's', '1 ms', '> 0', F, 'eFuse.']])}
${example('A load switch with enable hysteresis', ['Place a load switch with 5 V on VIN and 50 Ω on VOUT. Set <b>ON / EN threshold</b> to 1 V and <b>Enable hysteresis</b> to 0.2 V.', 'Drive ON with a pulse that rises from 0 to 2 V in 50 ms and falls again in 50 ms.', 'Run a transient of 100 ms and probe ON and OUT.'], 'The output comes on as ON passes 1.0 V on the way up and goes off at 0.8 V on the way down.')}
<h4>Li-ion chargers and battery protection</h4>
${facts('charger', 'U', 'tp4056: TEMP, PROG, GND, VCC, BAT, STDBY, CHRG, CE. mcp73831: STAT, VSS, VBAT, VDD, PROG.', 'tp4056, mcp73831', 'approximate, TP4056 verified ±0.08 %')}
<p>Constant current set by the resistor on PROG (I = k_prog / R_PROG), a trickle below v_trickle, constant voltage at vfloat, termination below i_term. The status outputs are open drain: CHRG low while charging, STDBY low when done.</p>
${params([['Regulation voltage', 'vfloat', 'V', '4.2', '> 0', D, ''], ['PROG constant', 'k_prog', 'V', '1200 (mcp73831 1000)', '> 0', D, ''], ['Termination ratio', 'i_term', 'x I_chg', '0.1', '0 to 1', D, ''], ['Trickle threshold', 'v_trickle', 'V', '2.9', '> 0', D, ''], ['Minimum input', 'vin_min', 'V', '4.0', '> 0', F, '']])}
${facts('batprot', 'U', 'OD, CS, OC, TD, VCC, GND', 'none (DW01A class)', 'approximate')}
<p>Drives the discharge-FET gate OD low on overdischarge or overcurrent and the charge-FET gate OC low on overcharge, each after its delay.</p>
${params([['Overcharge detection', 'v_oc', 'V', '4.25', '> 0', D, ''], ['Overdischarge detection', 'v_od', 'V', '2.4', '> 0', D, ''], ['Overcurrent detection', 'v_ocp', 'V', '0.15', '> 0', D, 'On CS.'], ['Delays', 't_oc, t_od, t_ocp', 's', '80 ms, 40 ms, 10 ms', '≥ 0', D, ''], ['Short-circuit threshold', 'v_sc', 'V', '1.35', '> 0', F, 'Trips with no delay.']])}
<h4>Power modules and off-line switchers</h4>
${facts('psu_module', 'PS', 'dcdc: VIN, GND, VOUT, EN. dcdc_iso: VIN+, VIN-, VOUT+, VOUT-. acdc: L, N, V+, V-.', 'dcdc, dcdc_iso, acdc', 'approximate')}
<p>A finished module: a Thevenin output of vout behind rout, input power = output power / eff, on above vin_min. The isolated and AC types keep input and output separate. The output isn’t current limited. It warns above 110 % of pout.</p>
${params([['Output voltage', 'vout', 'V', '5', 'any', D, ''], ['Output power', 'pout', 'W', '3', '> 0', D, ''], ['Efficiency', 'eff', '', '0.75', '0.05 to 1', D, ''], ['Input range', 'vin_min, vin_max', 'V', '4.5, 5.5 (acdc 85, 265 V RMS)', '', D, ''], ['Output resistance', 'rout', 'Ω', '0.05', '> 0', F, ''], ['Ripple', 'ripple, fsw', 'V p-p, Hz', '0.05, 65 kHz', '', D, '']])}
${facts('offline', 'U', 'buck: D, S, FB, BP. flyback: D, S, FB, VDD.', 'buck, flyback', 'approximate')}
<p>An averaged on/off off-line switcher (LNK, TNY class): the switch current from D to S rises while FB is below vfb, limited to half of ilim and by Rds(on). The supply pin is regulated from the drain.</p>
${params([['Current limit', 'ilim', 'A', '0.25', '> 0', D, ''], ['Feedback threshold', 'vfb', 'V', '1.65', '> 0', D, ''], ['MOSFET on resistance', 'rds_on', 'Ω', '24', '> 0', D, '']])}
<h4>Motor drivers</h4>
${facts('hbridge2', 'U', 'in_in: AIN1, AIN2, BIN1, BIN2, AOUT1, AOUT2, BOUT1, BOUT2, VM, GND, nSLEEP. pwm_dir: AIN1, AIN2, PWMA, BIN1, BIN2, PWMB, STBY, AO1, AO2, BO1, BO2, VM, VCC, GND.', 'in_in (DRV8833, L298), pwm_dir (TB6612)', 'approximate')}
<p>Four half bridges with body diodes and dead time. in_in truth table per channel: 00 coast, 10 forward, 01 reverse, 11 brake. pwm_dir: IN1 and PWM forward, IN2 and PWM reverse, PWM low brakes, STBY low turns everything off. Overcurrent protection: a switch current above ilim turns that bridge off (a W_RATING warning) and it retries after 1.6 ms, as the DRV8833 does.</p>
${params([['Output on resistance', 'ron', 'Ω', '0.36', '> 0', D, 'High plus low side.'], ['Overcurrent trip', 'ilim', 'A', '2', '> 0', F, 'Per switch. The bridge retries after 1.6 ms.'], ['Dead time', 'deadtime', 's', '200 ns', '≥ 0', F, '']])}
${facts('stepdrv', 'U', 'EN, MS1, MS2, MS3, RST, SLP, STEP, DIR, VMOT, GND, 1A, 1B, 2A, 2B, VDD, VREF', 'a4988, drv8825', 'approximate')}
<p>Each rising STEP edge moves one microstep in the direction of DIR. MS1 to MS3 set full to 1/16 (A4988) or 1/32 (DRV8825) stepping. The winding currents follow sine and cosine of the step angle, limited by VREF / (8 rsense) for the A4988 or VREF / (5 rsense) for the DRV8825. Set ripple above 0.5 for the chopper form.</p>
${params([['Sense resistor', 'rsense', 'Ω', '0.1', '> 0', D, ''], ['Current limit', 'ilim', 'A', '1', '> 0', D, 'Used when VREF is not wired.'], ['Output on resistance', 'ron', 'Ω', '0.32', '> 0', D, 'Chopper form.'], ['Off time', 'toff', 's', '20 µs', '> 0', D, ''], ['Chopper form', 'ripple', '', '0', '0 to 1', F, '']])}
`;

export const protection = () => `
<h3>Diodes, thyristors and protection</h3>
<p>Diodes are fitted to their forward voltage at a test current, and breakdown is a smooth clamp with a dynamic resistance. Thyristors latch on a trigger and hold until their current falls below the holding current.</p>
${tbl(['Part', 'Type', 'Pins', 'What it does', 'Parameters (default)'], [
  ['Bidirectional TVS', '<code>diode</code>, variant tvs_bi', 'anode, cathode', 'Clamps at ± bv in both directions.', 'bv (6.8 V), rdyn (0.5 Ω), cj0 (100 pF)'],
  ['Bridge rectifier', '<code>bridge</code> (D)', 'ac1, ac2, +, -', 'Four diodes with reverse breakdown.', 'vf (1 V) at if_test (1 A), bv (1000 V), cj0 (20 pF)'],
  ['Dual diode', '<code>diode2</code> (D)', 'cc: a1, a2, k. ca: k1, k2, a. series: a, mid, k. dual: a1, k1, a2, k2', 'Two diodes in one package.', 'kind (signal: 0.75 V at 10 mA, bv 75 V, or schottky: 0.4 V, bv 30 V), is, n, bv, cj0 (2 pF)'],
  ['ESD protection array', '<code>esd</code> (D)', '1ch: io, gnd. 2ch: io1, io2, gnd. 4ch, 2ch_vbus, 4ch_vbus, usblc6 (6 pins)', 'Steering diodes to gnd and VBUS and a TVS clamp.', 'vbr (6.5 V), vc (12 V) at ipp (5 A), cj (1 pF) per line'],
  ['Current-regulating diode', '<code>crd</code> (D)', 'anode, cathode', 'Holds a constant current above the knee voltage.', 'ip (10 mA), vk (2.5 V)'],
  ['SCR', '<code>scr</code> (Q)', 'anode, cathode, gate', 'Fires on gate current above igt, on breakover above vdrm or on dV/dt above dvdt_crit. Holds above ih.', 'igt (200 µA), ih (5 mA), vtm (1.4 V) at itm (5 A), vgt (0.8 V), vdrm (600 V), dvdt_crit (50 V/µs)'],
  ['TRIAC', '<code>triac</code> (Q)', 'mt1, mt2, gate', 'Fires on gate current of either sign above igt (quadrant 4 only if allowed) or above vdrm.', 'igt (10 mA), ih (15 mA), vtm (1.5 V) at itm (10 A), vgt (1 V), vdrm (600 V), quadrants (123)'],
  ['DIAC, SIDAC, surge suppressor', '<code>diac</code> (D)', 'a, b', 'Breaks over at vbo in either direction.', 'vbo (32 V, sidac 120, tss 58), dv fold-back (6 V), ih, ron'],
  ['Varistor (MOV)', '<code>mov</code> (RV)', 'a, b', 'I = 1 mA x (V / v1ma)<sup>alpha</sup>. Warns when the absorbed energy exceeds e_max.', 'v1ma (470 V), alpha (30), c (100 pF), r_bulk (1 Ω), e_max (10 J)'],
  ['Gas discharge tube', '<code>gdt</code> (GDT)', '2pin: a, b. 3pin: a, b, gnd', 'Sparks over at v_spark (higher for fast edges), glows, then arcs above i_glow, extinguishes below i_hold.', 'v_spark (90 V), v_arc (15 V), v_glow (0.7 x v_spark), i_glow (0.5 A), i_hold (0.1 A), k_imp (0.1)'],
], 'blocks')}
${example('A crowbar with an SCR', ['Place a 12 V source with 1 Ω in series, an SCR across the output, a 9.1 V Zener from the output to the gate through 100 Ω, and 1 kΩ from gate to cathode.', 'Raise the source slowly with its slider.'], 'Above about 9.8 V the Zener drives the gate, the SCR fires and shorts the output, and it stays on until the source drops below the point where the current falls under ih.')}
`;

// ------------------------------------------------------------------ transmission lines chapter
export const tline = () => `
<p>A transmission line carries a wave with a delay, so reflections, ringing and termination effects appear as on a real board or cable. BetterSPICE computes the line's impedance, delay and loss from its geometry, from a PCB trace to a coax cable, and simulates it with the same method of characteristics as ngspice's <code>T</code> element, with skin and dielectric loss.</p>
${pair('tline', 'A microstrip: cross section, geometry and the computed Z0, delay and loss.', 'tline-diff', 'A differential microstrip pair: Zdiff, Zcm and delay.')}
<h3>The two parts</h3>
${tbl(['Part', 'Type', 'Pins', 'Cross sections'], [
  ['Transmission line', '<code>tline</code> (T)', 'A+, A-, B+, B-. A- and B- are the reference (return) conductor of each end.', 'ideal (Z0, delay), microstrip, stripline, cpwg (coplanar waveguide with ground), wire (over ground), pair, coax, twisted'],
  ['Differential pair', '<code>tline_diff</code> (T)', 'A1, A2, B1, B2, refA, refB', 'microstrip, stripline, twisted (over ground), wires (parallel, over ground), ideal (Zodd, Zeven)'],
])}
<p>Place them from the library's Transmission lines family or ${m('Place', 'Transmission line')}. The cross section picker in the inspector changes the geometry. Changing it resets the geometry fields to that section's defaults but keeps the length, the loss fit frequency, the sections and the reference tie.</p>
<h3>The geometry fields</h3>
${params([
  ['Length', 'len', 'm', 'ideal 1, PCB 0.1 (cpwg 0.05), cables 1', '> 0', D, 'Every section.'],
  ['Impedance Z0', 'z0', 'Ω', '50', '> 0', D, 'Ideal.'],
  ['Velocity factor', 'vf', '', '0.66 (pair 0.5)', '0 to 1', D, 'Ideal.'],
  ['Delay', 'td', 's', '0 (from length)', '≥ 0', D, 'Ideal. Overrides vf.'],
  ['Series R / shunt G per m', 'r, g', 'Ω/m, S/m', '0', '≥ 0', D, 'Ideal.'],
  ['Odd / even-mode Z0', 'z0o, z0e', 'Ω', '50, 70', '> 0', D, 'Ideal pair. Zdiff = 2 Zodd, Zcm = Zeven / 2.'],
  ['Trace width', 'w', 'm', 'microstrip 3 mm, stripline 0.24 mm, cpwg 1 mm, pairs 0.15 mm', '> 0', D, ''],
  ['Dielectric height', 'h', 'm', 'microstrip 1.6 mm, stripline 0.3 mm to each plane, cpwg 0.8 mm, wire 5 mm (centre above the plane)', '> 0', D, ''],
  ['Gap or spacing', 's', 'm', 'cpwg 0.2 mm to ground, pair 6 mm centre to centre, PCB pairs 0.2 mm edge to edge', '> 0', D, ''],
  ['Copper thickness', 't', 'm', '35 µm (diff stripline 18 µm)', '≥ 0', 'Inspector, copper weight picker', '0 uses zero-thickness formulas and no conductor loss. 1 oz = 34.79 µm.'],
  ['Dielectric εr', 'er', '', 'FR-4 4.5 (stripline 4.2), coax 2.25, twisted 2.3, air 1', '1 to 300', D, ''],
  ['Loss tangent', 'tand', '', 'PCB 0.02, coax and twisted 2 x 10<sup>-4</sup>, wires 0', '0 to 1', D, ''],
  ['Wire diameter', 'd', 'm', 'wire and pair 1 mm, coax inner 0.81 mm, twisted 0.511 mm (AWG 24)', '> 0', 'Inspector, AWG and mm² pickers', ''],
  ['Insulation', 'ins', 'm', 'twisted 0.2 mm, others 0', '≥ 0', D, ''],
  ['Effective εr', 'ereff', '', 'twisted 2.0, others estimated', '0 to 300', D, '0 estimates it from the insulation.'],
  ['Dielectric diameter', 'dout', 'm', '2.95 mm', '> d', D, 'Coax.'],
  ['Shield thickness', 'tsh', 'm', '0.15 mm', '≥ 0', D, 'Coax braid resistance.'],
  ['Twists per m', 'twist', '1/m', '30', '≥ 0', D, 'Twisted pair.'],
  ['Loss fit frequency', 'floss', 'Hz', '100 MHz', '> 0', D, 'Where the transient loss is fitted, and where the calculator reports loss.'],
  ['Sections', 'nseg', '', '0 (automatic)', '0 to 64', D, 'Lossy lines are split into up to 16 sections automatically.'],
  ['Reference tie', 'rref', 'Ω', '1 mΩ', '≥ 0', D, 'Ties A- to B-. 0 isolates the two ends as in SPICE.'],
  ['Resistivity', 'rho', 'Ω·m', '1.72 x 10<sup>-8</sup> (copper)', '> 0', F, ''],
])}
<h3>The formulas</h3>
${tbl(['Cross section', 'Method'], [
  ['Microstrip', 'Hammerstad and Jensen with thickness correction. 3 mm on 1.6 mm FR-4 gives about 50 Ω.'],
  ['Stripline', 'Wheeler with thickness correction, centred trace.'],
  ['Coplanar waveguide', 'Conformal mapping, conductor-backed, zero thickness.'],
  ['Wire over ground', '60 acosh(2h / d) Ω in air, with the insulation\'s effect.'],
  ['Pair, twisted pair', '120 acosh(s / d) Ω in air. Twisted defaults give about 100 Ω and a velocity factor of 0.705.'],
  ['Coax', '60 / √εr · ln(dout / d). The defaults are RG-58: 50 Ω, velocity factor 0.667.'],
  ['Differential microstrip', 'Kirschning and Jansen.'],
  ['Differential stripline', 'Cohn.'],
])}
<p>Conductor loss has a DC resistance and a skin term that grows with √f. Dielectric loss grows with frequency through the loss tangent. The inspector's <b>Computed</b> block shows Z0 (or Zdiff, Zodd, Zeven and Zcm), εeff, velocity factor, delay per metre and total, L, C and R per metre, and loss in dB at the fit frequency, with warnings when a formula is outside its fitted range.</p>
${fig('tline-coax', 'A coax cable: the defaults are RG-58, about 50 Ω and 5 ns per metre.', 'narrow')}
<h3>Reflections</h3>
${tbl(['Far-end termination', 'What returns to the source after the round trip'], [
  ['Open', 'The step doubles.'], ['Short', 'The step inverts back to zero.'], ['Resistor ZL', 'A reflection of (ZL - Z0) / (ZL + Z0).'], ['Matched (ZL = Z0)', 'No reflection.'],
])}
${example('See a reflection', ['Open <b>Transmission lines</b>, the open-end example, or place a pulse source with 50 Ω in series, a 1 m coax and nothing at the far end.', 'Probe both ends and simulate 50 ns with a 50 ps maximum step.'], 'The near end steps to half, the far end jumps to the full value 5 ns later, and the near end reaches the full value after 10 ns. Put 50 Ω at the far end and the near end steps once to half and stays.')}
<h3>Simulation</h3>
${bullets([
  'Transient: the exact method of characteristics, as ngspice\'s T element. Arriving edges are breakpoints, so they aren’t smeared. The timestep is limited to the line delay only while waves are travelling.',
  'Loss: the line is split into sections with lumped resistance, skin cells and dielectric cells fitted at floss, so the DC resistance and the loss at floss are exact.',
  'AC: the exact lossy two-port at every frequency.',
  'DC: the line is a wire with its resistance.',
  'A line shorter than about 0.2 mm (under 1 ps of delay) acts as a wire and doesn’t slow the simulation.',
  'Exported to ngspice as T, LTRA or a ladder of R, L, C and T elements, so Simulate and the netlist export include it.',
])}
<p>Command line: <code>bspice tline-calc microstrip w=3m h=1.6m er=4.5 len=0.1</code> prints the same numbers, and <code>bspice tline-calc board.bsc --part T1</code> computes a line from a circuit. <code>3m</code> is 3 mm (milli).</p>
`;
