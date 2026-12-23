// Part IV, Quick reference: the one-page card, the keyboard shortcuts by task, and the glossary.
// Keys come from docs/HOTKEYS.md (generated from the app), so the card cannot drift from the app: a curated key that
// HOTKEYS.md no longer has is reported by the build and left off the card.
import { readFileSync, existsSync } from 'node:fs';
import path from 'node:path';
import { root, fig, tbl, k, act, m, ref, pref, idx, esc } from '../lib.mjs';
import { DIAG } from './fix.mjs';

function hotkeys() {
  const f = path.join(root, 'docs', 'HOTKEYS.md');
  if (!existsSync(f)) return [];
  return readFileSync(f, 'utf8').split(/\r?\n/).filter(l => /^\| `/.test(l)).map(l => l.split('|').slice(1, -1).map(c => c.trim()))
    .map(([key, action, scope, menu]) => ({ key: key.replace(/`/g, ''), action, scope, menu }));
}
// Commands that exist only in development builds (the AI demo) are left out of the manual.
const HK = hotkeys().filter(h => !/\(demo\)/i.test(h.action));
const GESTURE = /click|drag|wheel|pinch|scroll|middle|arrow keys/i;
const keyCell = key => GESTURE.test(key) || /\s/.test(key.replace(/^Arrow keys$/, '')) ? act(key) : k(key);
export const missingKeys = [];
const look = (key, label) => {
  const h = HK.find(x => x.key === key && !/placing|selection/.test(x.scope));
  if (!h) { missingKeys.push(key); return ''; }
  return `<span>${k(key)}</span><span>${label ?? esc(h.action.replace(/…$/, ''))}</span>`;
};
const CARD_KEYS = [
  ['Place', [['R'], ['C'], ['L'], ['D'], ['Q'], ['M'], ['U', 'Op-amp'], ['V'], ['A', 'Sine source'], ['G'], ['W'], ['N'], ['P', 'Probe'], ['Shift+P', 'Meter probe (shows its value)'], ['Esc', 'Stop placing (once), then clear the selection']]],
  ['Edit', [['Ctrl+Z'], ['Ctrl+Y'], ['Space', 'Rotate, also while placing or dragging a part, and with the part\'s own key. Shift turns it the other way'], ['Ctrl+E', 'Mirror'], ['Del'], ['Ctrl+D'], ['Ctrl+C'], ['Ctrl+V'], ['Ctrl+M', 'Assign model'], ['Ctrl+Shift+D', 'Bypass part (or put it back)'], ['Ctrl+G', 'Make a sheet from the selection']]],
  ['Run the live simulation', [['Ctrl+R', 'Run / Pause'], ['.', 'Step one timestep'], ['Ctrl+Shift+Backspace', 'Reset to t = 0'], ['1', '1 ms per second'], ['2', '10 ms per second'], ['3', '100 ms per second'], ['4', 'Real time']]],
  ['Simulate and analyse', [['F5', 'Simulate (transient)'], ['F6', 'Simulation setup'], ['F7', 'AC sweep'], ['Shift+F7', 'Parameter step'], ['F8', 'DC sweep'], ['F9', 'Operating point'], ['Shift+F8', 'FFT'], ['Ctrl+F5', 'Run the last analysis again']]],
  ['View and find', [['Ctrl+1', 'Schematic'], ['Ctrl+2', 'Analysis view'], ['Ctrl+3', 'Split'], ['F', 'Zoom to fit'], ['/', 'Search the library'], ['Ctrl+K', 'Command palette'], ['E', 'Examples'], ['Alt+1', 'Scope tab'], ['Alt+6', 'Diagnostics tab'], ['Ctrl+B', 'Hide library'], ['Ctrl+J', 'Hide dock'], ['Ctrl+F6', 'Next pane'], ['?', 'Every shortcut']]],
  ['Files and tabs', [['Ctrl+N', 'New circuit'], ['Ctrl+O', 'Open'], ['Ctrl+S', 'Save'], ['Ctrl+W', 'Close tab'], ['Ctrl+Tab', 'Next tab'], ['Ctrl+I', 'Import KiCad or EasyEDA Pro'], ['Ctrl+Shift+G', 'Report']]],
];
const CARD_CODES = ['E_NO_GROUND', 'E_FLOATING_NET', 'E_VSRC_LOOP', 'E_NEWTON', 'E_TIMESTEP', 'E_PARAM', 'W_NO_MODEL', 'E_NGSPICE_MISSING'];
const FIX1 = Object.fromEntries(DIAG.flatMap(([, rows]) => rows).map(([c, , f]) => [c, f]));
const card = () => {
  const keysBlock = ([g, list]) => `<h4>${g}</h4><div class="keys">${list.map(([key, label]) => look(key, label)).join('')}</div>`;
  return `
<p class="small dim">Print this page and the next on one sheet. Every line is in the chapters that follow, and the keys are read from the app's own list.</p>
<div class="card"><div class="grid">
  <div>${CARD_KEYS.slice(0, 2).map(keysBlock).join('')}</div>
  <div>${CARD_KEYS.slice(2, 4).map(keysBlock).join('')}</div>
  <div>${CARD_KEYS.slice(4).map(keysBlock).join('')}
    <h4>Mouse</h4><div class="keys"><span>${act('Drag from a pin')}</span><span>Draw a wire</span><span>${act('Double-click a part')}</span><span>Assign model</span><span>${act('Double-click a value')}</span><span>Edit it in place</span><span>${act('Right-click')}</span><span>Part or net menu</span><span>${act('Wheel')}</span><span>Zoom at the pointer</span><span>${act('Middle-drag')}</span><span>Pan</span><span>${act('Right-click empty canvas')}</span><span>Paste here, place, fit</span><span>${act('Drag a library tile')}</span><span>Place it where you drop</span></div>
  </div>
</div></div>
<div class="card" style="break-before:page"><div class="grid">
  <div><h4>Typing numbers</h4>${tbl(['Type', 'Means'], [['<code>4k7</code>, <code>4.7k</code>', '4 700'], ['<code>100n</code>', '100 × 10⁻⁹'], ['<code>2u2</code>, <code>2.2µ</code>', '2.2 × 10⁻⁶'], ['<code>10m</code>', '0.01 (milli)'], ['<code>1Meg</code>, <code>1M</code>', '1 000 000 in fields'], ['<code>1R5</code>', '1.5'], ['<code>10 kΩ</code>, <code>5V</code>', 'units are ignored'], [k('Up') + ' / ' + k('Down'), 'next value (Shift: finer, Ctrl: a decade)'], [k('PageUp') + ' / ' + k('PageDown'), 'next standard value (E12, E6, rails)']])}
  <p>On the command line and in netlists <code>1M</code> is milli. Write <code>1Meg</code> everywhere.</p>
  <h4>Files</h4>${tbl(['File', 'Holds'], [['<code>.bsc</code>', 'A circuit, with probes and settings'], ['<code>.bspart</code>', 'A part from a datasheet'], ['<code>.bssym</code>', 'A schematic symbol'], ['<code>.cir</code>', 'An exported ngspice netlist']])}</div>
  <div><h4>Signs on screen</h4>${tbl(['You see', 'Means'], [['<b>running</b> / <b>paused</b> (status bar)', 'Live simulation on or paused. ' + k('Ctrl+R') + '.'], ['<b>idle</b>', 'Empty sheet: nothing to run'], ['Red <b>Halted</b>', 'Stopped on an error. Click it.'], ['<b>Live MNA · WASM</b>', 'Fast live engine'], ['<b>Live MNA · JS</b>', 'Slower fallback, same results'], ['<b>ngspice 47 ready</b>', 'Vendor models can run'], ['Red badge', 'An error: ' + k('Alt+6')], ['Amber badge', 'Warnings only'], ['<b>example</b> on a tab', 'Not your file: Save as']])}
  <h4>Voltage colours</h4><p>New look (the default on a fresh install): one voltage scale from 1 mV to 1 kV, pale yellow to green at 48 V and blue past 50 V, red to purple for negative, and current dots that grow with the current. Classic look: positive green, negative red, zero grey, current dots yellow, and ${k('Ctrl+Shift+K')} switches to orange and blue. ${m('View', 'Live look')} picks the look.</p>
  <h4>MCU code</h4><p><code>pin LED out</code>, <code>pin BTN in pullup</code>, <code>bus I i2c SDA SCL</code>. <code>loop</code>, <code>every 1ms</code>, <code>when BTN falls</code>, <code>wait 10ms</code>. <code>pin LO complement HI dead 200ns</code>. I²C needs pull-ups. ${ref('mcu')}.</p>
  <h4>Which result to trust</h4><p>Live shows. Simulate (${k('F5')}) measures, with vendor models in ngspice or PSpice for TI.</p></div>
  <div><h4>Codes you meet most</h4>${tbl(['Code', 'Fix'], CARD_CODES.map(c => [`<code>${c}</code>`, FIX1[c] ?? '']))}
  <h4>When stuck</h4><p>${ref('trouble')}. ${ref('diagnostics')}. ${ref('tasks', 'Task index')}.</p></div>
</div></div>`;
};

// ------------------------------------------------------------------ shortcuts by task
const TASK_GROUPS = [
  ['Place parts and draw', h => h.menu === 'Place' || /^Place /.test(h.action)],
  ['Select and edit', h => h.menu === 'Edit' || /Nudge/.test(h.action)],
  ['Run the live simulation', h => h.menu === 'Simulate' && !/^F[56]$/.test(h.key)],
  ['Simulate and analyse', h => h.menu === 'Analysis' || /^F[56]$/.test(h.key)],
  ['View, panes and windows', h => h.menu === 'View'],
  ['Files', h => h.menu === 'File'],
  ['Tools, examples and help', h => ['Tools', 'Examples', 'Help'].includes(h.menu)],
  ['Dialogs and the editor', h => true],
];
const shortcuts = () => {
  const keys = HK.filter(h => !GESTURE.test(h.key) || /^Arrow keys$/.test(h.key));
  const gestures = HK.filter(h => GESTURE.test(h.key) && !/^Arrow keys$/.test(h.key));
  const used = new Set();
  const groups = TASK_GROUPS.map(([g, test]) => [g, keys.filter(h => !used.has(h) && test(h) && used.add(h))]);
  return `
<p class="lead">Every key the app knows, grouped by what you’re doing. The list is read from <code>docs/HOTKEYS.md</code>, which the app generates. ${k('?')} shows the same list in the app, and there every key can be changed: press <b>Edit</b> on a row, then press the new keys. ${k('Esc')} cancels, ${k('Backspace')} clears the key, and a <b>Reset</b> button on a changed row (and <b>Reset all to defaults</b> at the bottom) puts the defaults back. A key that another command already holds is named, and you choose <b>Replace</b> or <b>Cancel</b>. ${k('Esc')}, ${k('F1')} and ${k('Ctrl+Shift+R')} cannot be taken. Menus, the palette, the toolbar tips and the hints in the status bar show your keys. The tables below list the defaults.</p>
${fig('keys-edit', 'The shortcuts list with a row waiting for its new key.')}
<p>Editor keys act on the schematic canvas. Shell keys work everywhere outside text fields. While you type in a field, only Ctrl combinations, F-keys and ${k('Esc')} reach the app. While a dialog or menu is open, only ${k('Esc')} and ${k('Ctrl+K')} do. Keys are matched by letter, so they work on any keyboard layout. In the browser version on a Mac, ${k('Cmd')} works wherever this manual says ${k('Ctrl')}.</p>
${groups.filter(([, l]) => l.length).map(([g, list]) => `<h3>${g}</h3>${tbl(['Key', 'Action', 'Where it works'], list.map(h => [keyCell(h.key), esc(h.action), `<span class="small dim">${esc(h.scope)}</span>`]), 'keys')}`).join('')}
<h3>Mouse on the canvas</h3>
${tbl(['Gesture', 'Result'], [
  ...gestures.map(h => [act(h.key), esc(h.action)]),
  [act('Click'), 'Select. ' + k('Shift') + ' or ' + k('Ctrl') + ' toggles in the selection.'],
  [act('Drag on empty canvas'), 'Box select. Left to right: fully inside. Right to left: touching.'],
  [act('Drag a part'), 'Move the selection.'],
  [act('Hold Space and drag'), 'Pan. Space on its own rotates.'],
  [act('Click a switch'), 'Toggle it while running.'],
], 'keys')}
<h3>Mouse in plots</h3>
${tbl(['Gesture', 'Result'], [[act('Hold the pointer over a plot'), 'Read every trace.'], [act('Drag'), 'Box zoom.'], [act('Wheel'), 'Zoom in time.'], [act('Ctrl-drag, Shift-drag, right-drag or middle-drag'), 'Pan.'], [act('Double-click'), 'Reset the zoom.'], [act('Drag a cursor line'), 'Move cursor A or B.']], 'keys')}
<h3>Mouse in the logic analyzer</h3>
${tbl(['Gesture', 'Result'], [[act('Click'), 'Cursor A.'], [act('Shift-click'), 'Cursor B.'], [act('Wheel'), 'Zoom.'], [act('Drag'), 'Pan.'], [act('Double-click'), 'Follow live again.']], 'keys')}
`;
};

// ------------------------------------------------------------------ glossary
const G = [
  ['AC sweep', 'A small-signal analysis that plots gain and phase against frequency around the DC operating point. Key ' + k('F7') + '.', 'analyses#AC sweep'],
  ['Activity', 'The dock tab that logs every edit and run, by you or an AI agent. ' + k('Alt+7') + '.', 'scope#Activity'],
  ['Advanced view', 'The full design view of a calculator: corners, tolerance and temperature, checks with their margin, the parts to order, plots over the range, library pickers and Verify in simulation. Beside it is the Simple view.', 'calculators#Simple and Advanced'],
  ['AI agent', 'A program such as Claude Code that edits and simulates the open circuit through the bspice MCP server.', 'agents'],
  ['Analysis view', 'The area that shows the result of the analysis tab you have open (each tab keeps its own last result): plots, cursors, the operating point table. ' + k('Ctrl+2') + '.', 'analysis-view'],
  ['Approximate', 'The class of behavioural device models, measured against a vendor model or a reference circuit.', 'concepts#Exact and approximate'],
  ['Badge', 'A small count on the status bar\'s Diagnostics item: red for errors, amber when there are only warnings.', 'tour#Signs of state'],
  ['BetterSPICE engine', 'The built-in solver that Simulate uses for circuits without vendor model files. In the browser it runs as WebAssembly.', 'accurate#Which engine runs'],
  ['Bode plot', 'Gain in dB and phase in degrees against frequency on a log axis: the result of an AC sweep.', 'analyses#AC sweep'],
  ['Bus', 'A thick line that stands for a group of signals. The member wires carry the connections.', 'sheets#Buses'],
  ['Calculator', 'One of 17 design calculators (filter, LED resistor, via, trace impedance, dB and more) that can place a checked circuit. ' + k('Ctrl+Shift+C') + '.', 'calculators'],
  ['Catalogue', 'The searchable set of vendor models inside the library, each run in a test circuit before it was listed.', 'catalogue'],
  ['Class', 'Exact or approximate: how closely a device type matches ngspice, shown in every device table.', 'concepts#Exact and approximate'],
  ['Command palette', 'A search box over every command, part and model. ' + k('Ctrl+K') + '.', 'menus#Command palette'],
  ['Complementary PWM', 'Two PWM outputs that are never high together, with a dead time between them: <code>pin LO complement HI dead 200ns</code> in the MCU language.', 'mcu#PWM'],
  ['Console', 'The dock tab that shows what programs print and what a USB-UART bridge receives, with an input bar to send text through the bridge. ' + k('Alt+5') + '.', 'scope#Console'],
  ['Convergence', 'The solver finding a consistent set of voltages at an instant. When it cannot, you get E_NEWTON or E_TIMESTEP.', 'trouble#Red Halted, a red badge, or a diagnostic code'],
  ['CCVS, CCCS', 'Current-controlled voltage source (H) and current source (F). The current they sense goes through their own <b>s+ / s-</b> port, wired in series with the branch.', 'dev-sources#Current-controlled voltage source (H)'],
  ['Convergence doctor', 'The retry the engine makes by itself when a run does not converge. It keeps the first setting that works and reports it as W_CONVERGENCE_AIDS.', 'accurate#Convergence doctor'],
  ['Current dots', 'Moving dots on wires whose speed shows the current. Display only.', 'live#Current dots'],
  ['Cursor', 'One of two vertical lines, A and B, that read values and the time between them on a plot.', 'scope#Cursors'],
  ['Decoder', 'A lane of the Logic tab that reads a channel as UART, I2C, SPI, CAN, 1-Wire, PWM or Manchester and lists the frames. Saved in the circuit.', 'scope#Decoders'],
  ['DC operating point', 'The steady DC state of the circuit: every net voltage and part current. Key ' + k('F9') + '.', 'analyses#Operating point'],
  ['DC sweep', 'An analysis that steps one source slowly and plots the steady result. Key ' + k('F8') + '.', 'analyses#DC sweep'],
  ['Diagnostic', 'A coded report of a problem: severity, code, a message naming the part and net, and the fix.', 'diagnostics'],
  ['Digitizer', 'The Part Wizard tool that reads points off an image of a datasheet graph from two clicked ticks on each axis.', 'wizard#Step 6: Curves'],
  ['Document tab', 'The tab above the canvas for each open circuit. Untitled circuits are numbered, examples say example, and the list at the right end of the strip shows them all.', 'window#Tabs'],
  ['Dead time', 'The gap between one PWM output turning off and its complement turning on, so a half bridge never shorts. <code>dead 200ns</code>.', 'mcu#PWM'],
  ['Dock', 'The tabbed area under the canvas: Scope, Bode, FFT, Logic, Console, Diagnostics, Activity.', 'tour'],
  ['Energy view', 'The canvas mode that draws bands of power on the wires and a ledger of input, output and losses. ' + k('Alt+E') + '.', 'live#Energy view'],
  ['Fit Y', 'The scope button that fits the vertical axis to the traces in view when a run is paused and zoomed.', 'scope#The scope'],
  ['Full screen (calculators)', 'The calculator window over the whole app window, with every section of an Advanced view at once. ' + k('F11') + '.', 'calculators#Full screen'],
  ['Faust', 'A language for audio programs. BetterSPICE exports a circuit as one and plays it.', 'export#The Faust tab'],
  ['Generic tag', 'The mark on a vendor part that runs live on a generic model, with the error of the fit.', 'library#The Generic tag'],
  ['Generic (no vendor model)', 'What the inspector shows for a part with no model: it simulates with built-in typical values.', 'concepts#Parts, models and where a value comes from'],
  ['E_ code', 'An error diagnostic. The run stops until you fix it.', 'diagnostics'],
  ['Encrypted model', 'A vendor model that Cadence encrypted, so only PSpice can read it. Mostly Texas Instruments parts.', 'accurate#PSpice for encrypted models'],
  ['Exact', 'The class of devices that use the same equations as ngspice and are compared with it signal by signal.', 'concepts#Exact and approximate'],
  ['FFT', 'A spectrum computed from a waveform. The FFT analysis uses a transient. The FFT tab shows a live trace.', 'analyses#FFT'],
  ['Fitted model', 'A behavioural model whose parameters were measured by running a vendor model. The live simulation uses it for vendor chips.', 'models#How models run'],
  ['Floating net', 'A net with no DC path to ground, for example between two capacitors. E_FLOATING_NET.', 'trouble#Red Halted, a red badge, or a diagnostic code'],
  ['Follow AI', 'The switch that makes your view follow what an AI agent touches. ' + k('Ctrl+Shift+F') + '.', 'agents#What you see while an agent works'],
  ['Gear', 'Gear-2, a second order integration method that damps ringing in stiff circuits. Chosen on the Transient tab.', 'analyses#Transient'],
  ['Global label', 'A net name that joins nets on every sheet. ' + k('Shift+N') + '.', 'drawing#Labels, flags and ground'],
  ['gmin', 'A tiny conductance to ground the solver adds when a DC point is hard to find.', 'analyses#Operating point'],
  ['Ground', 'Net 0, the 0 V reference every voltage is measured from. Every circuit needs one. ' + k('G') + '.', 'concepts#Nets and ground'],
  ['Halted', 'The state of the live simulation after an error it cannot get past. Click the red Halted button.', 'live#Halted'],
  ['Hierarchical sheet', 'A block of the circuit inside a box with ports, opened by double-click.', 'sheets'],
  ['ic', 'A part parameter that sets the initial voltage of a capacitor or current of an inductor at t = 0. The inspector calls it Initial voltage or Initial current.', 'dev-passive'],
  ['Inspector', 'The pane on the right that shows and edits the selected part.', 'inspector'],
  ['Ground domain', 'All grounds with the same name, such as ISO1: one net with its own isolation values. The main ground is the domain with no name.', 'howto-draw#Start a new ground domain'],
  ['Isolated ground', 'A ground with its own name (ISO1): a separate 0 V for a transformer secondary or an optocoupler output, tied to the main ground only through 1 GΩ and 10 pF, which belong to its domain.', 'concepts#Nets and ground'],
  ['Key figures', 'The numbers that matter for a vendor model (gain-bandwidth, slew rate, dropout and so on), each marked bench, measured, fit, card or sheet.', 'models#Key figures of a vendor model'],
  ['Library', 'The left pane: every placeable part type and every model, in families.', 'library'],
  ['Library picker', 'The part of a calculator that ranks real parts of the model library for the design: inductors and regulators for the buck and boost stage, op-amps for the op-amp gain stage.', 'calculators#Parts from the library'],
  ['Live engine', 'The solver behind the live simulation: Live MNA · WASM, or · JS as a fallback.', 'live'],
  ['Live simulation', 'The simulation that runs all the time while you draw, colouring wires and moving dots.', 'live'],
  ['Loss model', 'A MOSFET, IGBT or diode as an ideal switch that adds up the losses of its datasheet.', 'live#Loss model'],
  ['Loop gain', 'The gain a small signal picks up on one trip around a feedback loop. The Loop gain tab opens the loop at a break point and reports the crossover, phase margin and gain margin.', 'analyses#Loop gain'],
  ['Margins strip', 'The line above an AC result with the −3 dB points, crossovers and phase and gain margins.', 'analyses#AC sweep'],
  ['max step', 'The largest timestep a Simulate run can take. The Transient tab calls it Maximum timestep. Empty means Auto, a step chosen from the circuit.', 'accurate#Auto maximum step'],
  ['MCP', 'Model Context Protocol: how AI agents connect to BetterSPICE through bspice mcp.', 'agents'],
  ['MCU program', 'The code of a microcontroller, written in a small language of pins, buses and blocks (<code>loop</code>, <code>every</code>, <code>when</code>). Edited on the Code tab.', 'mcu'],
  ['Measurement', 'A named result of a run, such as a rise time or a -3 dB frequency, with optional limits that give PASS or FAIL.', 'analysis-view#Measurements'],
  ['Meter probe', 'A probe that shows its live value in its tag on the schematic. ' + k('Shift+P') + '.', 'scope#Probe tags and meter probes'],
  ['MNA', 'Modified nodal analysis: the method both engines use to write the circuit equations.', 'live'],
  ['Model', 'The description of how a part behaves that an engine simulates.', 'models'],
  ['Model card', 'A one-line SPICE model (.model) for a diode, transistor or JFET.', 'models#How models run'],
  ['Monte Carlo', 'A tolerance analysis that draws every part value at random inside its tolerance and repeats the run.', 'analyses#Tolerance'],
  ['My parts', 'Your own parts and symbols, at the top of the library.', 'symbols#My parts'],
  ['Noise analysis', 'An analysis of the noise at an output over a frequency sweep: the density, the share of each part and the totals. The Noise tab.', 'analyses#Noise'],
  ['Net', 'A set of pins joined by wires, labels or flags, all at one voltage.', 'concepts#Nets and ground'],
  ['Net label', 'A name on a wire. Labels with the same name on a sheet are one net. ' + k('N') + '.', 'drawing#Labels, flags and ground'],
  ['Newton iteration', 'The repeated solving the engines do at each instant until the voltages agree.', 'live'],
  ['ngspice', 'The open-source SPICE simulator that Simulate uses for vendor model files. Ships with the desktop app.', 'accurate#ngspice and vendor models'],
  ['Not comparable', 'A part ngspice cannot simulate (the MCU, ctrl scripts, behavioural blocks). verify checks it against a closed form or a datasheet window instead, and never counts it as a failure.', 'verify#The verification set'],
  ['Overstress warning', 'W_OVER_POWER, W_OVER_VOLTAGE, W_OVER_CURRENT or W_DIODE_ACROSS_SOURCE: a part runs over its rating.', 'accurate#Ratings and stress warnings'],
  ['Pole-zero analysis', 'An analysis that finds the poles and zeros of a transfer function at the operating point. The Pole-zero tab.', 'analyses#Pole-zero'],
  ['Parameter step', 'An analysis repeated once per value of one parameter, curves overlaid. ' + k('Shift+F7') + '.', 'analyses#Parameter step'],
  ['Part', 'What you place on the sheet, such as R1 or U2.', 'concepts#Parts, models and where a value comes from'],
  ['Part file', 'A .bspart file: a real part with datasheet values, pins and an optional model.', 'files#Part files (.bspart)'],
  ['Part Wizard', 'The eight-step dialog that makes a part file from a datasheet. ' + k('Ctrl+Shift+N') + '.', 'wizard'],
  ['Pill', 'A state label at the bottom left of the canvas. It shows only Halted. Running and paused are in the status bar.', 'tour#Signs of state'],
  ['Power flag', 'A named supply symbol such as VCC that joins every flag of that name. ' + k('Shift+G') + '.', 'drawing#Labels, flags and ground'],
  ['Probe', 'A measurement point you place and save: a net voltage, a pin voltage or a part current. ' + k('P') + '.', 'scope#Adding probes'],
  ['PSpice for TI', 'Texas Instruments\' free PSpice, which Simulate runs hidden for encrypted models.', 'accurate#PSpice for encrypted models'],
  ['Pull-up', 'A resistor from a line to the supply, so it rests high. I²C lines and an open-drain output need one. An MCU input can use its own with <code>pullup</code>.', 'mcu#I²C'],
  ['Quick model', 'A model fitted to a few datasheet numbers. ' + k('Ctrl+Shift+M') + '.', 'models#Quick model tab'],
  ['Readout digits', 'How many significant digits the readouts of the Analysis view and the scopes show, 3 to 9 or Auto: the Digits control beside the trace values.', 'analysis-view#Axis labels and readout digits'],
  ['Reference (kept run)', 'A result kept with Keep as reference, drawn dashed behind later runs of the same kind.', 'analysis-view#Keep as reference'],
  ['Scope', 'The live plot of your probes in the dock, like an oscilloscope.', 'scope#The scope'],
  ['Sense port', 'The s+ and s- pins of a CCVS or CCCS: a 0 V branch (an ideal ammeter) whose current controls the source.', 'dev-sources#Current-controlled voltage source (H)'],
  ['Share link', 'A web address that holds the whole circuit after the #, so whoever opens it sees the circuit running in the viewer.', 'export#Share link and interactive HTML'],
  ['Sheet port', 'A connection inside a hierarchical sheet to a pin of its symbol in the parent. ' + k('Alt+P') + '.', 'sheets#Ports and global labels'],
  ['Sheet tab', 'The <b>↳</b> tab of a sheet you opened, after its circuit’s tab. It’s the same document, not a file.', 'sheets#Editing a subcircuit'],
  ['SI prefix', 'A letter that scales a number: f, p, n, u (µ), m, k, Meg, G, T.', 'inspector#Typing numbers'],
  ['Simple view', 'The quick view of a calculator: the main values, one set of results and a plot. Beside it is the Advanced view.', 'calculators#Simple and Advanced'],
  ['Simulate', 'The command (' + k('F5') + ') that runs a transient you can measure, with vendor models where there are any. Also the analyses.', 'accurate'],
  ['Split view', 'The schematic on top and the Analysis view below. A plain click edits, Alt+click adds a trace. ' + k('Ctrl+3') + '.', 'window#Views'],
  ['Standard value', 'A value from a preferred series, such as E12 for resistors. PageUp and PageDown step through them in a number field.', 'inspector#Typing numbers'],
  ['Start at rest', 'Starting the live simulation at 0 V with every capacitor empty, as at power-on. New circuits start this way. Examples start from the operating point. Simulate > Start at rest (power-on).', 'live#Start at rest or from the operating point'],
  ['Status bar', 'The line at the bottom: the live engine and whether it’s running or paused, timestep, diagnostics badge and a hint.', 'window#The status bar in detail'],
  ['Subcircuit', 'A SPICE model built from other elements (.subckt), as vendors ship for op-amps and regulators. A blank Subcircuit / IC can also be built by hand: double-click it and it becomes a sheet.', 'sheets#Editing a subcircuit'],
  ['Symbol', 'The drawing of a part on the schematic, with its pins. Stored in .bssym files.', 'symbols'],
  ['Timebase', 'How much circuit time the live simulation covers per real second. Not time per division.', 'live#Timebase and speed'],
  ['Timestep', 'The length of one solver step. The live engine uses a fixed one, Simulate an adaptive one up to max step.', 'live#Timebase and speed'],
  ['Tolerance analysis', 'Many runs with part values changed inside their tolerances, as Monte Carlo or worst case. It gives the spread, the yield and which parts matter.', 'analyses#Tolerance'],
  ['Transient', 'An analysis through time from t = 0 to the stop time. Simulate (' + k('F5') + ') runs one.', 'analyses#Transient'],
  ['uic', 'Use initial conditions: start a transient from the ic values instead of the DC operating point.', 'accurate#Settings saved in the circuit'],
  ['USB-UART bridge', 'A <code>chip</code> of variant <code>usb_uart</code> (CH340C). Its UART side sends and receives 8N1 bytes, and its USB side is the Console.', 'dev-iface#Chips and displays'],
  ['Vendor model', 'A model file from a part\'s manufacturer, such as TI or ADI, run in ngspice or PSpice.', 'catalogue'],
  ['Verify in simulation', 'The last tab of every calculator’s Advanced view: it places the design’s circuit and runs it, with the calculator’s numbers as the measurement limits.', 'calculators#Placing the circuit and checking it'],
  ['Viewer', 'The browser build that runs a circuit without the desktop app. It opens share links and interactive HTML files.', 'viewer'],
  ['W_ code', 'A warning diagnostic. The run continues.', 'diagnostics'],
  ['Worst case', 'A tolerance analysis that sets every part to its low or high end and runs the corners.', 'analyses#Tolerance'],
  ['Yield', 'The share of tolerance runs whose measurement falls inside the allowed limits.', 'analyses#Tolerance'],
];
export const GLOSSARY_COUNT = G.length;
/** Glossary terms and where each is explained, for the index. */
export const GLOSSARY = G.map(([t, , r]) => ({ term: t, ref: r }));
const glossary = () => `
<p class="lead">The words this manual uses with a set meaning. Each entry ends with where it’s explained.</p>
<dl class="gloss">${G.map(([t, d, r]) => `<div><dt>${idx(t + '>glossary')}${esc(t)}</dt><dd>${d} <span class="gref">p.&nbsp;${pref(r)}</span></dd></div>`).join('')}</dl>
`;

// ------------------------------------------------------------------ synonyms for the index (reader's words to the manual's)
export const SYNONYMS = [
  ['frequency response', 'AC sweep', 'analyses#AC sweep'], ['noise floor', 'Noise analysis', 'analyses#Noise'], ['poles and zeros', 'Pole-zero analysis', 'analyses#Pole-zero'], ['CAN bus', 'Decoders', 'scope#Decoders'], ['I2C, SPI, UART decoder', 'Decoders', 'scope#Decoders'], ['Bode', 'AC sweep', 'analyses#AC sweep'], ['bias point', 'DC operating point', 'analyses#Operating point'],
  ['quiescent point', 'DC operating point', 'analyses#Operating point'], ['stability', 'phase margin, Loop gain', 'howto-sim#Find the frequency response and the phase margin'],
  ['phase margin', 'AC sweep, margins strip', 'analyses#AC sweep'], ['gain margin', 'AC sweep, margins strip', 'analyses#AC sweep'],
  ['oscilloscope', 'scope', 'scope#The scope'], ['component', 'part', 'concepts#Parts, models and where a value comes from'], ['node', 'net', 'concepts#Nets and ground'],
  ['earth', 'ground', 'concepts#Nets and ground'], ['0 V', 'ground', 'concepts#Nets and ground'], ['subckt', 'subcircuit', 'models#How models run'],
  ['.model', 'model card', 'models#How models run'], ['did not converge', 'E_NEWTON', 'trouble#Red Halted, a red badge, or a diagnostic code'],
  ['convergence failure', 'E_NEWTON, E_TIMESTEP', 'trouble#Red Halted, a red badge, or a diagnostic code'], ['timestep too small', 'E_TIMESTEP', 'trouble#Models and the library'],
  ['singular matrix', 'E_SINGULAR', 'diagnostics'], ['error codes', 'diagnostics', 'diagnostics'], ['speed', 'timebase', 'live#Timebase and speed'],
  ['time per division', 'timebase', 'live#Timebase and speed'], ['waveform viewer', 'Analysis view (Show results)', 'analysis-view'], ['results window', 'Analysis view', 'analysis-view'],
  ['bottom panel', 'dock', 'tour'], ['hotkeys', 'keyboard shortcuts', 'shortcuts'], ['keyboard', 'keyboard shortcuts', 'shortcuts'], ['settings', 'there’s no settings dialog; see window', 'window#Themes and colours'],
  ['preferences', 'there’s no settings dialog; see window', 'window#Themes and colours'], ['ripple', 'check a power supply', 'howto-sim#Check a power supply: start-up, load step and ripple'],
  ['overshoot', 'check a power supply', 'howto-sim#Check a power supply: start-up, load step and ripple'], ['settling time', 'Simulate', 'concepts#When to trust which result'],
  ['THD', 'FFT', 'howto-sim#See the spectrum and distortion of a signal'], ['harmonic distortion', 'FFT', 'howto-sim#See the spectrum and distortion of a signal'],
  ['worst case', 'tolerance analysis', 'howto-sim#Check a circuit across component tolerances'], ['Monte Carlo', 'tolerance analysis', 'howto-sim#Check a circuit across component tolerances'], ['histogram', 'tolerance analysis', 'analyses#Tolerance'], ['pass fail', 'measurements', 'analysis-view#Measurements'], ['rating warning', 'overstress warning', 'accurate#Ratings and stress warnings'], ['will not converge', 'convergence doctor', 'accurate#Convergence doctor'], ['where does the power go', 'energy view', 'live#Energy view'], ['read a graph from an image', 'digitizer', 'wizard#Step 6: Curves'], ['send a circuit to someone', 'share link', 'export#Share link and interactive HTML'],
  ['LTspice', 'vendor models; import', 'catalogue#Dialects and conversion'], ['HSPICE', 'vendor models', 'catalogue#Dialects and conversion'], ['OrCAD', 'PSpice for TI', 'accurate#PSpice for encrypted models'],
  ['Cadence', 'PSpice for TI', 'accurate#PSpice for encrypted models'], ['KiCad', 'import', 'import'], ['EasyEDA', 'import', 'import'], ['Claude', 'AI agent', 'agents'],
  ['scripting', 'command line; control blocks', 'cli'], ['hierarchy', 'hierarchical sheet', 'sheets'], ['schematic symbol', 'symbol', 'symbols'],
  ['datasheet', 'Part Wizard; Quick model', 'wizard'], ['crash', 'autosave and recovery', 'window#Autosave and recovery'], ['dark mode', 'themes', 'window#Themes and colours'],
  ['light mode', 'themes', 'window#Themes and colours'], ['print', 'export image; report', 'export'], ['Halted', 'troubleshooting', 'trouble#Red Halted, a red badge, or a diagnostic code'],
  ['H source', 'CCVS', 'dev-sources#Current-controlled voltage source (H)'], ['F source', 'CCCS', 'dev-sources#Current-controlled current source (F)'], ['current-controlled source', 'CCVS, CCCS', 'dev-sources#Current-controlled voltage source (H)'],
  ['serial terminal', 'USB-UART bridge, Console', 'scope#Console'], ['send text to the MCU', 'USB-UART bridge, Console', 'scope#Console'], ['CH340', 'USB-UART bridge', 'dev-iface#Chips and displays'],
  ['half bridge', 'complementary PWM, dead time', 'mcu#PWM'], ['shoot-through', 'complementary PWM, dead time', 'mcu#PWM'], ['td, r= (PWL)', 'PWL source: Time offset, Repeat', 'dev-sources#Piecewise-linear source'],
];

export const QUICKREF = { id: 'p4', roman: 'IV', title: 'Quick reference', tab: 'Quick ref', blurb: 'The one-sheet card, every keyboard shortcut grouped by task, and a glossary of the words this manual uses.', chapters: [
  { key: 'card', title: 'Quick reference card', short: 'Card', kind: 'lookup', body: card, indexHeadings: false, minitoc: false },
  { key: 'shortcuts', title: 'Keyboard shortcuts by task', short: 'Keyboard shortcuts', kind: 'lookup', body: shortcuts, indexHeadings: 'sub' },
  { key: 'glossary', title: 'Glossary', kind: 'lookup', body: glossary, indexHeadings: false, minitoc: false },
] };

