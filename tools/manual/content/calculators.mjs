// Part VII, Design calculators: the calculator window (this file) and one chapter per calculator (calc-*.mjs).
// 0.7.0 the 17 calculators, 0.8.0 the divider's Solve mode, 0.8.1 the Simple and Advanced views, full screen, the library
// pickers and Verify in simulation. Facts from ui/src/calc (CalcWindow.tsx, Picker.tsx, adv/kit.tsx, run.ts, lib/num.ts).
import { tbl, k, m, bullets, ref, note, tip, fig, pair, example } from '../lib.mjs';

/** The 17 calculators: chapter key, title as in the app, group, one line. */
export const CALCS = [
  ['calc-divider', 'Voltage divider', 'Circuit', 'Any one of Vs, R1, R2 and Vout from the other three, or the best standard pair. Advanced: worst case over tolerance and temperature, an ADC input as the load, ratings and surge.'],
  ['calc-filter', 'Low pass / high pass filter', 'Circuit', 'Passive RC, RL and LC ladder filters. Advanced: active Sallen-Key and MFB filters of order 1 to 8 with the op-amp, step, delay and tolerance.'],
  ['calc-lc', 'LC resonance and Q', 'Circuit', 'Resonance, characteristic impedance, Q and bandwidth of a tank or series circuit.'],
  ['calc-reactance', 'Reactance', 'Circuit', 'XL and XC at a frequency, the part for a reactance, the frequency for a reactance.'],
  ['calc-tau', 'Time constant', 'Circuit', 'RC and L/R time constants, the step response and the time to reach a level.'],
  ['calc-atten', 'Attenuator pads', 'Circuit', 'Pi and T pads. Advanced: bridged T, minimum-loss L, unequal ports, power per resistor, tolerance and parasitics.'],
  ['calc-led', 'LED resistor', 'Parts', 'Series resistor for an LED string. Advanced: corners of supply, Vf bin and temperature, current sink and CC regulator, parallel strings, PWM and light.'],
  ['calc-opamp', 'Op-amp gain', 'Parts', 'Inverting, non-inverting, difference and summing stages. Advanced: the op-amp picker, DC error budget, bandwidth, phase margin, noise and tolerance.'],
  ['calc-555', '555 timer', 'Parts', 'Astable and monostable. Advanced: the exact charge model of four chips, design from a target, corners and tolerance.'],
  ['calc-buck', 'Buck and boost stage', 'Parts', 'Duty, inductor, capacitors and peak current. Advanced: the inductor and regulator pickers, three peak currents, losses, power stage response.'],
  ['calc-crystal', 'Crystal load capacitors', 'Parts', 'The two load capacitors, pulling and the gain margin of the oscillator.'],
  ['calc-thermal', 'Heatsink and junction', 'Parts', 'Junction, case and heatsink temperatures. Advanced: Foster stages, interface materials, PCB copper, pulses, a shared heatsink.'],
  ['calc-trace', 'Trace current and width', 'PCB', 'Width for a current and rise (IPC-2221, IPC-2152). Advanced: corners, plane and board, fusing, pulses, insert in a wire.'],
  ['calc-via', 'Via current and parasitics', 'PCB', 'R, L, C, current and thermal resistance of a via. Advanced: plating, stubs, arrays, return vias.'],
  ['calc-impedance', 'Trace impedance', 'PCB', 'Microstrip, stripline and differential pairs. Advanced: stack-up, roughness, loss, crosstalk and a TDR check.'],
  ['calc-wire', 'Wire gauge and fusing', 'PCB', 'AWG and mm² wire: resistance, drop, current from a heat balance, fusing. Advanced: bundles, insulation, faults.'],
  ['calc-db', 'dB and unit converter', 'Units', 'dBm, dBW, dBV, dBu, volts and watts. Advanced: levels with crest factor, noise floor, an RF chain with noise figure.'],
];

export const calculators = () => `
<p>The calculators design a part of a circuit from what you know, check it against its limits, and then place it in your circuit with the analysis and the measurements that check it in the simulator. There are 17, in four groups. Each has a <b>Simple</b> view, the quick calculator, and an <b>Advanced</b> view, the full design. This chapter is the window and everything the 17 share. Each calculator has its own chapter after it.</p>
<h3>Opening a calculator</h3>
${tbl(['From', 'What happens'], [
  [m('Tools', 'Calculators…') + ' or ' + k('Ctrl+Shift+C'), 'Opens the picker <b>Find a calculator</b>. The key works anywhere in the app, also while the calculator window is open: the picker opens on top of it, and ' + k('Esc') + ' goes back to the window. Only the Console’s text box keeps the key while it has the focus.'],
  [m('Tools', 'Calculator window'), 'Opens the window on the calculator you had open last. The first time it is the low pass / high pass filter.'],
  ['The command palette (' + k('Ctrl+K') + ')', 'One entry per calculator, <i>Calculator: Trace current and width</i> and so on. Type <code>calculator</code> to list them.'],
  ['Right-click a part, <b>Calculate…</b>', 'Selects the part and opens the picker, which lists first the calculators that fit it, with its values filled in.'],
])}
${fig('calc-picker', 'The calculator picker after typing fil.', 'narrow', { crop: false })}
<p>The picker has a search box (<i>Find a calculator: filter, LED, via, impedance, dB…</i>). With the box empty it lists:</p>
${bullets([
  '<b>From your selection</b>, when parts or wires are selected: up to four calculators that fit them, each with the selected names and why it fits (<i>Fills resistance from R3</i>). Opening one fills in those values. Two resistors suggest the divider with R1 from the first and R2 from the second, a resistor and a capacitor an RC low pass at their cutoff, a resistor and an inductor an RL low pass, an inductor and a capacitor the LC calculator, and a selected transmission line or wire the trace impedance or the wire gauge calculator.',
  '<b>Recent</b>: the last three calculators you opened, newest first. ' + k('1') + ', ' + k('2') + ' and ' + k('3') + ' open them from the empty box. Recent is kept between sessions.',
  'Every calculator, under Circuit, Parts, PCB and Units, with the first sentence of what it does.',
])}
<p>Typing filters the list: every word you type must appear in the title, the description, the calculator’s search words or the group name, in any case. Title matches come first. With nothing found it says <i>No calculator matches. Try "filter", "led", "via", "dB".</i> ${k('Up')} and ${k('Down')} move, ${k('Enter')} opens the highlighted calculator, ${k('Esc')} closes the picker, and the mouse highlights and opens as well.</p>
<h3>The calculators</h3>
${tbl(['Group', 'Calculator', 'What it works out', 'Chapter'], CALCS.map(([key, title, group, what]) => [group, `<b>${title}</b>`, what, ref(key)]))}
<h3>The window</h3>
${fig('calc-window', 'The calculator window: the list of calculators, the Simple view of the low pass filter with its inputs, formulas, result tiles and response, and the Related column.')}
${tbl(['Part of the window', 'What it holds'], [
  ['Top bar', 'Where you are (<i>Tools › Calculators › Voltage divider</i>), <b>Find a calculator</b> with its key (opens the picker), <b>Full screen</b> with ' + k('F11') + ', and <b>Close</b>.'],
  ['The list on the left', 'A search box <i>Search calculators</i> (' + k('Enter') + ' opens the first match), the calculators under Circuit, Parts, PCB and Units (the description is the tooltip, the open one is highlighted), and <b>All calculators</b> at the end.'],
  ['The middle', 'The calculator, in its Simple or Advanced view. Its title row holds a large icon, the title, the <b>Simple | Advanced</b> switch, and on the right the chip <i>Results checked by the simulator</i> (Simple, when a button places a circuit and runs it) or the Advanced view’s own choices (stage, pad, mount and so on).'],
  ['<b>Related</b> on the right', 'The calculators that go with this one, <b>See all calculators</b>, and the ways to open the window. Hidden in full screen and in a window narrower than 1400 px.'],
  ['<b>All calculators</b>', 'An overview page: each group with a card per calculator (icon, title, what it does). Click a card to open it.'],
])}
<p>The window is 1480 × 920 px when the app window allows it. Narrower than 1100 px the inputs and the results stack, and narrower than 820 px (a phone, a small window, the calculators on the website) the list is hidden and the calculator takes the whole width in one column: the Advanced view puts its inputs over its results, and its sections take their own height while the page scrolls. ${k('Esc')}, <b>Close</b> or a click on the dark background closes it. Opening another calculator scrolls back to the top.</p>
${fig('calc-overview', 'All calculators: the overview page with a card per calculator in its group.')}
<h3>Simple and Advanced</h3>
${fig('calc-switch', 'The Simple | Advanced switch beside the title, here on the Simple view of the voltage divider.')}
${bullets([
  'Two large buttons beside the title switch the view: <b>Simple</b> (<i>Today’s calculator: the main values and one result set</i>) and <b>Advanced</b> (<i>Corners, checks, parts, plots and the library pickers</i>). All 17 calculators have both.',
  'The window remembers the view of each calculator, also after a restart.',
  'A value typed in one view is the same in the other at once: the supply of the divider, the width of a trace, the cutoff of a filter. A field that is the <b>SOLVED</b> one is not overwritten by an edit in the other view. The first time the Advanced view opens, it takes only the Simple values you changed. A Simple value left at its default does not replace the Advanced default, and the two views start from different examples: the Simple trace is 3 A at a 10 °C rise, the Advanced one 8 A at 20 °C. A quantity only one view has, such as the Simple trace’s IPC method or the Advanced trace’s plating, stays in that view. Each calculator’s chapter lists the values the two share.',
  'The Simple view has a unit menu on most fields. The Advanced view shows each field in a fixed unit written after the box.',
  'Both views keep their values while the app runs, also when the window is closed and opened again.',
  '<b>Reset to the defaults</b> at the bottom of the Simple inputs clears the Simple values, their unit choices and the Advanced values of that calculator. The Advanced view has no reset button of its own.',
])}
<h3>The Simple view</h3>
<p>The left card holds the inputs: choices first (buttons in a row, one pressed), then the fields, then <b>Reset to the defaults</b>. Some choices change the defaults of the fields: switching the buck stage to boost swaps its voltages. The right side shows the formulas as fractions, the result tiles (the main result in orange), warnings in amber and plain notes. Under them are the drawings and plots, the buttons, and the method and its source.</p>
<p><b>SOLVE.</b> A field that can be worked out has a small <b>SOLVE</b> label above its box (<i>Work this value out from the others</i>). Press it on the value you want to find: the field becomes read-only and shows the result, the label reads <b>SOLVED</b> (<i>This value is worked out from the others</i>), and the field that was solved before keeps its last result as a typed value. One field is solved at a time. Each calculator opens with its own field solved, for example the divider’s Vout and the trace’s width. When a choice hides the solved field, the calculator’s default field is solved instead.</p>
<p><b>Values from the circuit.</b> A field that can read the circuit has a second small label beside its name, which says what it reads. A click copies the value in:</p>
${tbl(['Label', 'What it copies'], [
  ['<i>from R3</i>', 'The value of the selected part (the first, or for the divider’s R2 the second).'],
  ['<i>from R3, RMS</i> or <i>from wire, RMS</i>', 'The RMS current of the selected two-pin part or wire, measured over the live view while the window is open.'],
  ['<i>from R3, peak</i>', 'The peak current.'],
  ['<i>from Q1, mean</i>', 'The mean power the part dissipates.'],
])}
<p><b>Typing values.</b> Fields take SI prefixes and units, and the engineering forms <code>4k7</code>, <code>10k</code>, <code>1.5M</code> and <code>4R7</code>, with the unit letter as the decimal point (<code>3V3</code> is 3.3 V, <code>1A5</code> is 1.5 A):</p>
${bullets([
  'Prefixes: T, G, M (mega), k, m (milli), u, µ (micro), n, p, f. <code>meg</code> in any case is mega. A trailing unit (F, Hz, V, Ω, ohm) is allowed. <code>1e-3</code> works.',
  'A number with no unit is in the unit the field’s menu shows.',
  'A number written with its prefix or its base unit is that value whatever the menu shows: <code>4k7</code> or <code>470Ω</code> in a field shown in kΩ is 4.7 kΩ or 470 Ω.',
  'A number written with one of the menu’s units is in that unit, and the menu switches to it: <code>10mil</code>, <code>1in</code>, <code>3cm</code>, <code>1oz</code>, <code>0.25mm</code>. A unit that is itself a prefix letter does not count: <code>2m</code> stays 2 milli.',
  'Text that is not a number (<code>1,5</code>, or <code>3V3</code> in a resistor field), an emptied field or a field left as it was puts back the value it had before.',
  'Results follow while you type a whole number. Text that ends in a letter waits until you press ' + k('Enter') + ' or leave the field. While you edit, the field’s unit stays put, so <code>2000</code> in a kHz field does not jump to MHz.',
  'Until you pick a unit yourself, the menu shows the largest unit that fits the value. A value outside the field’s range turns the field red. Nothing is clamped.',
])}
<p><b>Copy values</b> puts the title, every visible field (<i>R1 (top): 4.7 kΩ</i>, with <i>(solved)</i> on the solved one) and every result on the clipboard as text, one per line.</p>
<h3>The Advanced view</h3>
${fig('calc-adv-window', 'The Advanced view of the buck and boost stage in the window: the head choices, the tabs with their dots, the input groups on the left and the cards of the Design tab.')}
${tbl(['Part', 'What it is'], [
  ['Head choices', 'Buttons in the title row that change the whole design: the stage (buck or boost), the pad type, the mount, the driver, and so on. Each chapter lists them.'],
  ['Tabs', 'One tab per section, <b>Verify in simulation</b> always last. A dot on a tab says how its checks stand: green passes, amber marginal (at least one warning), red fails (at least one failing check). A tab without checks has no dot.'],
  ['Input groups', 'On the left, the groups that belong to the tab shown. Click a group’s title to fold it. A badge beside the title sums the group up (<i>Met</i>, <i>needs 214 kHz</i>, <i>2 × 3</i>).'],
  ['Number fields', 'Each in a fixed unit written after the box. A plain number is in that unit, and a comma works as the decimal point (<code>1,5</code>). A number with a prefix (<code>4.7k</code>, <code>470n</code>, <code>10uH</code>) is in the base unit. ' + k('Enter') + ' or leaving the field takes the value, ' + k('Esc') + ' drops the edit. A value outside the range turns red.'],
  ['<b>SOLVED</b> and <b>PART</b>', 'A field marked SOLVED is worked out from the others. A field marked PART comes from a part picked from the library. Both are read-only.'],
  ['Result tiles', 'Four to a row: the label, the value (orange for the main result, amber or red when a limit is near or passed) and a short line under it.'],
  ['Checks', 'One row per check: a green tick (passes), an amber triangle (marginal), a red cross (fails) or a blue circle (a note), what is checked, the value and its limit, and the margin. The card title says <i>Passes</i>, <i>Marginal</i> or <i>Fails</i> for the worst row. Each chapter gives every check with its limits.'],
  ['Warnings', 'Each gives the fact, the number and the fix: <i>Use R ≥ 330 Ω (10 % margin) or a current sink.</i>'],
  ['Parts lists', 'What to order: the label on the left, the value on the right, the figures that matter in orange. <b>Copy</b> copies it as a line of text.'],
  ['Tables and plots', 'Tables have a highlighted row (the chosen pair, the worst corner). Plots draw the curves with a legend line, dashed for a second case, limit lines in red, bands for a spread and markers at the working point.'],
  ['Source tags', 'A small label after a figure says where it comes from: <b>model</b> (green, read from the vendor SPICE model), <b>datasheet</b> (blue), <b>header</b> (purple, from the model file’s header, its description or the case code) and <b>est.</b> (amber, an estimate). A figure the catalog doesn’t have shows <i>not in catalog</i> and is never guessed.'],
])}
<h3>Full screen</h3>
${fig('calc-adv-buck', 'The buck and boost stage in full screen: every input group in the left column and every card of the Advanced view at once.')}
${bullets([
  k('F11') + ' or <b>Full screen</b> in the top bar gives the calculator window the whole app window, with an orange line along the top. The button then reads <b>Window</b>. ' + k('F11') + ' or <b>Window</b> goes back. The choice is kept after a restart. ' + k('Esc') + ' and <b>Close</b> close the whole window.',
  'The list of calculators folds to a column of icons (the description is the tooltip) and the Related column goes.',
  'The Advanced view has no tabs: every input group is in one column on the left, and every card in a grid of three columns that fills the screen with no page scroll. A card with more rows scrolls inside, a plot fills its card, the head choices show their labels, and the Verify table puts its Method column in a note under it.',
  'Buttons that sit on the Verify tab in the window are also on a card in full screen, so every circuit can be placed from there.',
  'The Simple view is the same, wider.',
  'In a window narrower than 820 px there is no full screen: the <b>Full screen</b> button is not shown and the calculator already fills the window (its sections side by side could not fit there). A full screen chosen in a wider window comes back when the window is wide again.',
])}
<h3>Parts from the library</h3>
<p>Three Advanced views pick real parts from the model library: the inductor and the regulator of the ${ref('calc-buck', 'buck and boost stage')}, and the op-amp of the ${ref('calc-opamp', 'op-amp gain')} stage. The picker takes the place of the tabs, inputs and cards while it is open, and the title row with the switch stays. It has:</p>
${bullets([
  'A head with <b>‹ Back</b> (to the tabs), the title (<i>Inductor from library</i>, <i>Regulator from library</i>, <i>Op-amp from library</i>), what the design needs, and the choice of how to rank.',
  'Filters on the left, set from the design when the picker opens.',
  'The ranked table: each row is the whole design worked out with that part.',
  'The sheet of the selected part, with the source of every figure.',
  '<b>Use this part</b>, which fills the calculator’s fields with the part’s figures (marked <b>PART</b>) and runs every check again, and <b>Place with this model</b>, which places the vendor part with its own model.',
])}
<p>Each picker’s filters, ranking and columns are in its calculator’s chapter.</p>
<h3>Placing the circuit and checking it</h3>
<p>The buttons that place a circuit work the same in every calculator, in both views:</p>
${bullets([
  'The circuit is drawn with library symbols and wires, with its source, labels and probes, at a free spot near the middle of the view, at least three grid squares from anything already there. With no room, it goes to the right of the circuit and the view moves to it.',
  'Names already in use are changed: V1 becomes V2, R_LED becomes R_LED2, OUT becomes OUT2, the probe <i>V out</i> becomes <i>V out2</i>. The change follows into the probes, the analysis source, the measurement signals (V(OUT) becomes V(OUT2)) and the note the button shows.',
  'Everything is one undo step, named after the calculator and the button: the parts, wires, labels and probes, the analysis setup, and the measurements (a measurement of the same name is replaced, the others stay). One ' + k('Ctrl+Z') + ' removes it all.',
  'The window closes, the new parts are selected, and the view changes to the one the button asks for: the split view of schematic and Analysis when an analysis runs, or the live view. A message says what was placed or set (<i>Placed V1, R1, C1.</i>) or gives the button’s own note, for example <i>OUT must read 2.4898 V.</i>',
  'The analysis is stored where the Analysis view keeps it, merged over what the circuit had: transient, AC sweep, DC sweep, operating point, tolerance (worst case or Monte Carlo) and noise. Then it runs and the plot fits the result. In a circuit that already had probes, the calculator’s probes get a scope of their own and the other probes are hidden from the Analysis plot (not deleted).',
  'The measurements carry the calculator’s own numbers as their limits, so the Measurements list marks each one <b>PASS</b> or <b>FAIL</b> and its header shows <b>All pass</b> when every one passes.',
  '<b>Apply to the selected …</b> writes the result into the selected parts as one undo step (<i>Set R3 to 4.7 kΩ.</i>).',
  'A button runs one placement at a time and is greyed while it works. If nothing can be placed it says <i>Nothing to do with these values.</i>, and an edit the circuit refuses says why.',
])}
${fig('calc-verify-lc', 'Place circuit and run AC from the LC calculator’s Verify in simulation tab: the circuit placed, the AC sweep run, and the measurement Gain at f0 marked PASS against the calculator’s limits.')}
<p><b>Verify in simulation</b>, the last tab of every Advanced view, holds a table <i>Calculator vs simulation</i>: each check, the calculator’s value, the analysis and measurement that check it, and the limit. A row the simulator cannot check says <i>not simulated</i> and why (the engine has no photometric model for an LED’s light, for example). Under the table are the buttons that place each check’s circuit and run it.</p>
<h3>When a calculator cannot work the values out</h3>
${tbl(['You see', 'What it means'], [
  ['<i>"These values give no result (…). Check them: a zero, a negative or a very large value is outside what this calculator can work out."</i>', 'A Simple calculator found no result. No tiles are shown.'],
  ['<i>"Some results are not defined for these values. Check zero, negative or very large inputs."</i>', 'Some results are shown as –. The calculator never shows NaN or infinity.'],
  ['<i>"The Advanced view cannot work these values out (…). Change a value or reset the Advanced values."</i>', 'The Advanced view met values it cannot handle. The window stays open. <b>reset the Advanced values</b> puts that calculator’s Advanced values back to its defaults, and changing a value in the Simple view tries again.'],
  ['<i>"This calculator cannot work these values out (…). Change a value or reset the values."</i>', 'The same for the Simple view. <b>reset the values</b> is Reset to the defaults.'],
  ['<i>"The Advanced view could not load: …"</i>', 'The Advanced view’s code did not load. Close and open the window again.'],
])}
<h3>Keys in the calculator window</h3>
${tbl(['Key', 'What it does'], [
  [k('Ctrl+Shift+C'), 'The picker, on top of the window. ' + k('Esc') + ' comes back.'],
  [k('F11'), 'Full screen on or off.'],
  [k('Esc'), 'Closes the window (in the picker: back to the window). In an Advanced number field it drops the edit.'],
  [k('Enter'), 'In a field: takes the value. In the list search: opens the first match. Elsewhere: presses the orange button.'],
  [k('Tab') + ' / ' + k('Shift+Tab'), 'Moves through the window. The focus stays inside it.'],
  [k('Up') + ' / ' + k('Down') + ', ' + k('1') + ' to ' + k('3'), 'In the picker: move, and open a Recent calculator.'],
  [k('Ctrl+K'), 'The command palette, with every calculator.'],
])}
${note('Estimates and checks', 'A calculator gives a design from equations and published data, and says which. The placed circuit and its analysis are the check: where the simulator and the calculator disagree, read the reason in the Verify table, and trust the simulator for the circuit as drawn.')}
`;
