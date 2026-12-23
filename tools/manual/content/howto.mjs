// Part II, How do I...?: the task index and goal-titled task pages, assembled from the reference chapters.
import { fig, tbl, k, m, act, note, tip, caution, see, ref, pref, task, code, esc } from '../lib.mjs';

// Every task: the group chapter key, its title (a goal), and the other words readers use for it.
// The task index and the index's see-entries are generated from this list.
export const TASKS = [];
const T = (group, title, syn, body) => { TASKS.push({ group, title, syn }); return task(title, body); };

// ------------------------------------------------------------------ draw and edit
const draw = () => [
T('howto-draw', 'Place, rotate and wire parts', ['add a component', 'draw a schematic', 'connect parts', 'rotate', 'mirror'], {
  goal: 'Put parts on the sheet, turn them the right way and connect them.',
  before: 'An open circuit. ' + k('Ctrl+N') + ' starts a new one.',
  steps: [
    'Press the part\'s key, for example ' + k('R') + ' for a resistor, or click its tile in the library.' + see('The part follows the pointer.'),
    'Press the same key again, or ' + k('Space') + ', to rotate it 90°. ' + k('Ctrl+E') + ' mirrors it. Another part\'s key switches to that part.',
    'Click to drop it. Click again to drop another of the same part.',
    'Press ' + k('Esc') + ' once to stop placing.',
    'Move the pointer onto a pin until it becomes a crosshair, drag to another pin and release.' + see('A wire joins the two pins. Each click of the Wire tool (' + k('W') + ') places a corner instead.'),
  ],
  result: 'The parts are connected and the live simulation runs them at once: wires take colour as soon as a loop closes.',
  ifNot: [
    ['A second copy of the part when you meant to stop', 'Press ' + k('Esc') + ' after the last drop, or ' + k('Ctrl+Z') + ' to remove the extra one.'],
    ['A wire end in mid-air', 'It missed the pin. Drag the end onto the pin: the pointer is a crosshair when it\'s on one.'],
    ['Two wires cross but don\'t connect', 'Wires connect only at ends and pins. End one wire on the other: a junction dot appears.'],
  ],
  seeAlso: `${ref('drawing#Placing parts')} (every place key), ${ref('drawing#Wires')}, ${ref('shortcuts')}.`,
}),
T('howto-draw', 'Name nets and use ground and power flags', ['net label', 'node name', 'supply rail', 'VCC', 'GND', 'global label', '0 V reference'], {
  goal: 'Give nets names, so readings and probes say OUT and VCC, and join nets without drawing wires.',
  steps: [
    'Press ' + k('N') + ' (net label) and click a wire.',
    'Type the name, for example <code>OUT</code>, and press ' + k('Enter') + '. Names can\'t contain spaces: use an underscore.',
    'For a supply, press ' + k('Shift+G') + ' (power flag), click the wire and type <code>VCC</code>. Every flag and label named VCC is one net.',
    'Press ' + k('G') + ' for ground: the 0 V reference, net <code>0</code>. Every circuit needs one.',
  ],
  result: 'Holding the pointer over a wire shows its name and voltage. Probes on it are named after it, like <code>V OUT</code>.',
  ifNot: [['<i>"Type a name or press Esc."</i>', 'An empty name is refused. Type one, or press ' + k('Esc') + '.'], ['Two labels with the same name didn\'t join', 'Net labels join only on the same sheet. Use a global label (' + k('Shift+N') + ') across sheets.']],
  seeAlso: `${ref('drawing#Labels, flags and ground')}, ${ref('concepts#Nets and ground')}.`,
}),
T('howto-draw', 'Keep sides isolated with their own grounds', ['isolated ground', 'floating ground', 'galvanic isolation', 'optocoupler', 'transformer', 'ISO1', 'secondary side', 'second ground', 'ground domain'], {
  goal: 'Draw circuits whose sides don\'t share the main ground, such as the secondary of a transformer or the output of an optocoupler, and tie them together only through the isolating part.',
  before: 'A circuit with a main ground (' + k('G') + ').',
  steps: [
    'Press ' + k('G') + ', then ' + k('Tab') + ' until the ghost under the pointer is named <code>ISO1</code>. Or open <b>Sources</b> in the library and take <b>Isolated ground</b> (the open triangle). Click it onto the 0 V wire of the isolated side.' + see('A message names the domain, for example <i>Isolated ground ISO1 (new domain)</i>, and the name is under the triangle.'),
    'Place more grounds of the same name on that side as needed. Grounds with the same name are one net, like labels.',
    'For another isolated side, press ' + k('Tab') + ' again while placing, until the name is a new one such as <code>ISO2</code>. (' + ref('howto-draw#Start a new ground domain') + ' has the other ways.)',
    'Join the sides only through the isolating part: a transformer (' + ref('dev-passive') + '), an optocoupler or a digital isolator.',
    'To read a voltage on an isolated side, press ' + k('P') + ' and click its net. The probe is against that side’s own ground and its name carries the side, for example <code>V OUT (ISO2)</code>. ' + act('Shift+click') + ' reads against the main ground instead and is named <code>V OUT (vs GND)</code>.',
    'To change the isolation, select any ground of the side and edit <b>Isolation resistance</b> or <b>Isolation capacitance</b> in the inspector.' + see('Every ground of that domain follows, in one undo step. The main ground has no isolation fields, only its name.'),
  ],
  result: 'Each isolated side is its own net family, tied to the main ground only through its isolation barrier: <b>Isolation resistance</b> (1 GΩ) in parallel with <b>Isolation capacitance</b> (10 pF). The values belong to the domain, not to one symbol. Hold the pointer over an isolated ground: <i>Isolated ground · ISO1</i>, with <i>V vs GND</i> (the float across the barrier) and <i>I barrier</i>. The example <b>Isolated grounds: transformer and optocoupler</b> has two such sides.',
  ifNot: [
    ['<code>W_ISO_TIED</code>: <i>"Isolated ground ISO1 is joined to the main ground, so it is not isolated."</i> and the canvas tag <b>ISO1 tied to GND</b> (amber)', 'A wire, label or main ground symbol sits on the isolated side. Click <b>Show the tie</b> in Diagnostics to select the joining wires and labels and remove them. Or click <b>Make it the main ground</b> if the two are meant to be one. Two isolated domains joined into one offer <b>Name them all ISO1</b>.'],
    ['<code>E_NO_GROUND</code>: <i>"The circuit has only isolated grounds (ISO1) and no main ground."</i>', 'Isolated grounds are measured from the main ground. Place one ground (' + k('G') + ') with no name.'],
    ['<code>E_SINGULAR</code> on a net of an isolated side', 'Its isolation is too perfect for the solver at that step. Raise <b>Isolation capacitance</b> or lower <b>Isolation resistance</b> of that side’s ground.'],
    ['A probe reads a few volts too high or low on an isolated side', 'It was made with ' + act('Shift+click') + ', which measures against GND. Make it again with the probe tool and a plain click.'],
  ],
  seeAlso: `${ref('drawing#Labels, flags and ground')}, ${ref('concepts#Nets and ground')}, ${ref('scope#Adding probes')}.`,
  extra: fig('iso-grounds', 'Two isolated grounds, ISO1 and ISO2 (open triangles), next to the main ground. T1 and U1 are the only links between the sides. The probe names end in the ground they are measured against, such as <i>(ISO1)</i>. The inspector shows the selected ground’s name and its isolation barrier.', '', { crop: [280, 100, 1320, 620] }),
}),
T('howto-draw', 'Start a new ground domain', ['new ground', 'ISO2', 'another isolated side', 'rename ground domain', 'make main ground', 'ground name'], {
  goal: 'Give a part of the circuit its own isolated ground, rename a domain, or turn an isolated ground back into the main ground.',
  before: 'A circuit with a main ground. Isolated sides need one.',
  steps: [
    'Press ' + k('G') + '.' + see('A ground follows the pointer.'),
    'While the ground follows the pointer, press ' + k('Tab') + ' until the ghost shows the name you want.' + see('The ghost steps main ground, then each isolated domain on the sheet (ISO1, ISO2…), then a new free domain (<code>ISO<i>n</i></code>). A message names the choice. Another ' + k('Tab') + ' returns to the main ground.'),
    'Click the 0 V wire of the new side.',
    'To start a domain from a ground that\'s already placed, right-click it and choose <b>Start a new ground domain (ISO3)</b>. That ground becomes the first symbol of the next free domain.',
    'To rename a domain, right-click any of its grounds and choose <b>Rename domain ISO1…</b>, type the new name and press ' + k('Enter') + '.' + see('Every ground symbol, power flag, global label and net label of that name on the sheet takes the new name, in one undo step.'),
    'To turn an isolated side back into the main ground, right-click one of its grounds and choose <b>Make it the main ground</b>.' + see('The side joins net 0, and the <b>ISO1 tied to GND</b> tag and its warning go away. One undo brings the isolation back.'),
  ],
  result: 'Every ground with the same name is one domain, with its own isolation resistance and capacitance. The inspector’s <b>Ground name</b> field does the same job by hand: empty, GND or 0 is the main ground, any other name is a domain.',
  ifNot: [
    ['Pressing ' + k('G') + ' again turned the ground instead of changing it', 'While placing, a part’s own key rotates it. Use ' + k('Tab') + ' to change the domain.'],
    ['The new name is refused', 'Names can\'t contain spaces, and GND and 0 mean the main ground: use <b>Make it the main ground</b>.'],
  ],
  seeAlso: `${ref('howto-draw#Keep sides isolated with their own grounds')}, ${ref('drawing#Labels, flags and ground')}.`,
  extra: fig('iso-menu', 'The right-click menu of an isolated ground: start a new domain, rename this one, or make it the main ground.', '', { crop: false, width: 70 }),
}),
T('howto-draw', 'Select, move, copy and undo', ['duplicate', 'copy paste', 'box select', 'nudge', 'undo', 'redo'], {
  goal: 'Change the drawing without breaking connections.',
  steps: [
    'Click a part, or drag a box on empty canvas. Left to right selects what is fully inside, right to left also what it touches.',
    'Drag the selection to move it. Wires stretch to stay connected. The arrow keys nudge by one grid step, with ' + k('Shift') + ' by five.',
    'Press ' + k('Ctrl+D') + ' to duplicate, or ' + k('Ctrl+C') + ' and ' + k('Ctrl+V') + ' to paste at the pointer.' + see('Copies get the next free designators: R1 becomes R4 if R1 to R3 exist.'),
    'Press ' + k('Ctrl+Z') + ' to undo and ' + k('Ctrl+Y') + ' to redo. Each tab keeps up to 2,000 steps (300 for a big board), and says once when old steps drop off.',
  ],
  result: 'Every edit, including a whole slider drag and an AI agent\'s edits, is one undo step.',
  seeAlso: `${ref('drawing#Selecting')}, ${ref('drawing#Editing')}.`,
}),
T('howto-draw', 'Find a part or a vendor model in the library', ['search parts', 'find a model', 'part number', 'MPN', 'component library'], {
  goal: 'Find a part by its number, maker or function and place it with its model.',
  steps: [
    'Press ' + k('/') + ' to jump to the library search.',
    'Type a part number, maker or function, for example <code>IRLZ44</code> or <code>logic level mosfet</code>. Every word must match. A value and a kind, such as <code>10k resistor</code>, offers a generic part with that value first.' + see('Results in sections: <b>My parts</b>, <b>Symbols</b>, <b>Examples</b> and <b>Models</b>. Exact part numbers come first, one row per part number with <b>+N other models</b>.'),
    'Optional: click a source chip such as <b>TI</b> or <b>Verified only</b> to narrow the list.',
    'Press ' + k('Down') + ' to highlight a row and ' + k('Enter') + ' to place it, or click a row, or drag it onto the canvas. Click the sheet to drop it.' + see('The part is placed with its model, its pin map and its live values.'),
  ],
  result: 'Simulate runs the vendor\'s own file for that part. A green status dot means it runs in ngspice as it is.',
  ifNot: [['No results', 'The card shows near matches and <b>Clear filters</b>. Try a function search such as <code>ldo 3.3</code>.'], ['A message that the model was replaced', 'The model fails in every engine. A working model of the same part was placed instead.']],
  seeAlso: `${ref('library')}, ${ref('catalogue')}.`,
}),
T('howto-draw', 'Type exact values and tune them with sliders', ['change a value', 'SI prefix', 'potentiometer', 'slider range', 'set resistance'], {
  goal: 'Set a part\'s value exactly, or sweep it by hand while the circuit runs.',
  steps: [
    'Click the part. The inspector shows its main parameters. Select several parts of one type to set them all at once.',
    'Click a field (its value is selected), type the value with an SI prefix, for example <code>4k7</code>, <code>100n</code> or <code>1Meg</code>, and press ' + k('Enter') + '.' + see('The value applies at once and keeps the circuit running.'),
    'To step to a neighbour, press ' + k('Up') + ' or ' + k('Down') + ' in the field, or ' + k('PageUp') + ' and ' + k('PageDown') + ' for the next standard value. The chevron at the right of the field lists the standard values.',
    'To tune, drag the slider under the field, or drag the field\'s label sideways. The whole drag is one undo step.',
    'Optional: set the slider\'s <b>Min</b>, <b>Max</b> and <b>Log</b> under it for a useful range. A field with no slider has a small slider button beside its label.',
  ],
  result: 'The value is saved with the part. Double-clicking a value label on the canvas edits it in place too.',
  ifNot: [['A red line under the field', 'The text isn\'t a value the part can take. <code>1,5</code> (comma decimal), <code>1.2.3</code>, <code>12/3</code>, junk after the number such as <code>4k7x</code>, zero for a resistance and a negative delay are refused with a reason, and the old value stays.'], ['A value a million times off', 'In fields, <code>M</code> is mega. Write <code>1Meg</code> for mega and <code>1m</code> for milli to be safe.']],
  seeAlso: `${ref('inspector#Typing numbers')}, ${ref('inspector#Sliders')}.`,
}),
T('howto-draw', 'Organise a big circuit with sheets and buses', ['hierarchy', 'subcircuit', 'block', 'sub-sheet', 'bus'], {
  goal: 'Put a block of the circuit inside a box with ports, so the top sheet stays readable.',
  steps: [
    'Select the parts, wires and labels of the block.',
    'Press ' + k('Ctrl+G') + '. In the <b>Create module</b> dialog type a name, for example <code>HPF</code>, check the pin names and directions, and press ' + k('Enter') + '.' + see('One box replaces the selection, with a pin for every net that crossed its edge, inputs on the left and outputs on the right. Esc instead cancels and changes nothing.'),
    'Wire the box like a part, or join modules with net labels: a label on a pin, and the same label elsewhere on the sheet.',
    'Double-click the box to open it. ' + k('Backspace') + ' with nothing selected goes back up. Double-click a pin to see its pin window (' + k('Alt+8') + ').',
    'To add a pin later, use the pin window, or inside the module put a <b>Sheet port</b> (' + k('Alt+P') + ') or a net label of the pin’s name on the net.',
  ],
  result: 'The circuit simulates exactly as before. Parts inside are named with a prefix, like <code>S1/R3</code>. Direction is only a label for drawing, sorting and monitoring.',
  seeAlso: `${ref('sheets')}.`,
}),
T('howto-draw', 'Build the inside of a subcircuit myself', ['edit subcircuit', 'blank IC', 'make a block', 'sub-sheet tab', 'X1', 'subckt'], {
  goal: 'Place a box with pins and draw what is inside it, without a vendor model.',
  steps: [
    'Press ' + k('X') + ' and place a <b>Subcircuit / IC</b>. Wire the circuit around it to its pins.',
    'Double-click it, or right-click it and choose <b>Edit subcircuit</b>.' + see('The box becomes a sheet and opens in its own tab, <b>\u21b3 X1</b>, with one port for every pin.'),
    'Draw the circuit between the ports, as on any sheet.',
    'Click the circuit\'s tab to go back to the top level, and <b>\u21b3 X1</b> to go back in. The \u00d7 on the \u21b3 tab closes only that tab.',
  ],
  result: 'The circuit runs with what you drew inside. One undo brings the plain box back.',
  ifNot: [['A double-click opens the model dialog', 'The part has a vendor model. Only a blank Subcircuit / IC can be edited this way.']],
  seeAlso: `${ref('sheets#Editing a subcircuit')}.`,
}),
].join('');

// ------------------------------------------------------------------ simulate and measure
const sim = () => [
T('howto-sim', 'Watch a circuit run, slow it down or pause it', ['run', 'pause', 'timebase', 'speed', 'real time', 'reset'], {
  goal: 'See a fast signal move at a speed you can follow.',
  steps: [
    'Press ' + k('Ctrl+R') + ' to run or pause the live simulation.',
    'Choose a speed: ' + k('1') + ' 1 ms/s, ' + k('2') + ' 10 ms/s, ' + k('3') + ' 100 ms/s, ' + k('4') + ' real time. Or type a timebase in the toolbar, such as <code>20u</code>.' + see('The scope always shows the last 6 real seconds, so at 1 ms/s it spans 6 ms of circuit time.'),
    'Paused, press ' + k('.') + ' to advance one timestep.',
    'Press ' + k('Ctrl+Shift+Backspace') + ' to restart at t = 0, from the circuit’s start state (a new circuit: capacitors empty).',
  ],
  result: 'A 1 kHz signal at 1 ms/s draws one period per second. Use ' + k('1') + ' for switching converters, ' + k('2') + ' for mains and audio, ' + k('3') + ' for RC charging, ' + k('4') + ' for thermal and battery circuits.',
  seeAlso: `${ref('live#Timebase and speed')}.`,
}),
T('howto-sim', 'Start a circuit from rest or from the operating point', ['power-on', 'initial conditions', 'capacitor starts empty', 'startup transient', 'ic', 'initial voltage', 'settled state'], {
  goal: 'Choose whether the live simulation shows the start-up, a capacitor charging from empty, or begins already settled.',
  before: 'An open circuit with a capacitor or an inductor in it.',
  steps: [
    'Open the ' + m('Simulate') + ' menu and look at <b>Start at rest (power-on)</b>.' + see('A tick means the circuit starts at rest: 0 V everywhere, capacitors empty. A circuit made with File > New is ticked. Examples and older files aren\'t.'),
    'Choose it to change the tick.' + see('The simulation restarts at t = 0. At rest, a first RC charges on the scope. Unticked, the same circuit sits at its DC operating point from the first instant. A message says which one you got.'),
    'To start one part somewhere else, select the capacitor or inductor and click <b>All N parameters</b>. Type a value in <b>Initial voltage</b> (capacitor) or <b>Initial current</b> (inductor).' + see('The circuit starts with that value instead.'),
    'Press ' + k('Ctrl+Shift+Backspace') + ' any time to start again the same way.',
  ],
  result: 'The choice is saved in the circuit file. It changes the live simulation only. Simulate (' + k('F5') + ') starts from the operating point unless the circuit asks for initial conditions.',
  ifNot: [
    ['A capacitor shows 0 in <b>Initial voltage</b> but starts charged', 'Without an initial value a part starts from the operating point when the circuit doesn\'t start at rest. The field shows 0 until you set one.'],
    ['After setting one initial value every other capacitor also starts at 0', 'Setting any initial value, even 0, makes the whole start use initial conditions, as <code>uic</code> does in SPICE.'],
  ],
  seeAlso: `${ref('live#Start at rest or from the operating point')}, ${ref('accurate#Settings saved in the circuit')}, ${ref('concepts#How a run starts')}.`,
}),
T('howto-sim', 'Probe a signal and read it on the scope', ['scope', 'oscilloscope', 'measure voltage', 'measure current', 'trace', 'waveform'], {
  goal: 'Plot a voltage or a current live, and keep it for every analysis and the report.',
  steps: [
    'Press ' + k('P') + ' (probe tool).',
    'Click a wire for the net voltage (not the label itself), near a pin for that pin\'s voltage, or the body of a two-pin part for its current.' + see('A trace named like <code>V OUT</code> or <code>I R1</code> appears on the scope, with its latest value in the header.'),
    'Press ' + k('Esc') + ' to stop probing.',
    'Hold the pointer over the plot to read every trace at that instant.',
  ],
  result: 'Probes are saved in the circuit. Simulate and the analyses plot them, and the report includes them. On an isolated side the probe is against that side’s own ground and its name carries the side, <code>V OUT (ISO2)</code>. ' + act('Shift+click') + ' reads against GND, <code>V OUT (vs GND)</code>.',
  ifNot: [['A probe named after a pin, like <code>V C1 pin 1</code>', 'The net has no name. Label it (' + k('N') + ') and probe the label.'], ['<i>"… already shows this net"</i> and nothing new on the scope', 'That net or current is already probed. Its probe is selected and flashes on the canvas.']],
  seeAlso: `${ref('scope#Adding probes')}, ${ref('scope#The scope menu')}.`,
}),
T('howto-sim', 'Measure time, amplitude and frequency with cursors and stats', ['delay', 'rise time', 'peak to peak', 'RMS', 'frequency', 'duty cycle', 'measure'], {
  goal: 'Read a time difference, a level or a frequency off a plot.',
  steps: [
    'Click <b>Cursors</b> in the dock header, or in the Analysis view\'s toolbar.' + see('Lines A (solid) and B (dashed), with a readout.'),
    'Drag A and B to the two points.' + see('The readout gives the time at each, Δ, 1/Δ in hertz, and each trace\'s value at A and B.'),
    'For levels, right-click the scope and choose <b>Show stats</b>.' + see('Max, Min, Avg, RMS, P-P, Freq and Duty for each trace over the visible window.'),
    'For a steady picture of a periodic signal, choose <b>Rising edge</b> under Trigger in the same menu.',
  ],
  result: 'The same cursors work in the scope, the Bode and FFT tabs and the Analysis view.',
  seeAlso: `${ref('scope#Cursors')}, ${ref('analysis-view#The tools')}.`,
}),
T('howto-sim', 'Run a transient with Simulate', ['exact transient', 'time domain', 'F5', 'accurate run', 'tran'], {
  goal: 'Get a result you can measure, from t = 0 to a stop time, with vendor models where the circuit has them.',
  before: 'Probes on the signals you want (' + k('P') + ').',
  steps: [
    'In the toolbar, set <b>Simulate for</b> (the stop time), for example <code>5m</code>.',
    'Set <b>max step</b>, for example <code>1u</code>. Use a tenth of the fastest edge you care about.',
    'Press ' + k('F5') + '.' + see('The view splits: the schematic on top, the Analysis view below. The Simulate button shows the percentage and <b>Cancel</b> while it runs.'),
    'Hold ' + k('Alt') + ' and click a net or a two-pin part on the schematic to add its trace. A plain click only selects.',
  ],
  result: 'Signals against time, ready for cursors, Export CSV and PNG. BetterSPICE chose the engine: the progress line says when it used ngspice or PSpice.',
  ifNot: [['A red banner <i>Simulation failed:</i>', 'Read the reason and press <b>Dismiss</b>. ' + ref('trouble#Models and the library') + ' lists the usual ones.'], ['Edges look rounded', 'Lower <b>max step</b> and run again.']],
  seeAlso: `${ref('accurate')}, ${ref('analyses#Transient')}.`,
}),
T('howto-sim', 'Find the frequency response and the phase margin', ['Bode plot', 'AC analysis', 'gain margin', 'stability', '-3 dB', 'bandwidth', 'cutoff frequency', 'loop gain'], {
  goal: 'Plot gain and phase against frequency and read the −3 dB point and the margins.',
  steps: [
    'Press ' + k('F7') + '.' + see('The first time, Simulation setup opens on the <b>AC sweep</b> tab. Once the circuit has an AC setup, ' + k('F7') + ' runs it at once and ' + k('F6') + ' opens the setup.'),
    'Check <b>Input source</b>: the source that gets the 1 V small-signal stimulus. Its pick button lets you click the source on the schematic instead.',
    'Set the range, for example <code>1</code> Hz to <code>1Meg</code> Hz, and <b>Points per decade</b>.',
    'Click <b>Run AC sweep</b>, which also saves the setup.' + see('A Bode plot of every probe. The strip above it gives the −3 dB frequencies and, for a loop, the gain crossover, the phase margin, the phase crossover and the gain margin.'),
  ],
  result: 'A phase margin under 45° and a gain margin under 6 dB show in amber. The Bode tab in the dock keeps the last sweep.',
  ifNot: [['No margins in the strip', 'Margins need a loop gain that crosses 0 dB. Probe the loop, not the closed-loop output.'], ['<i>Unknown source</i>', 'Choose one of the circuit\'s sources. The message lists them.']],
  seeAlso: `${ref('analyses#AC sweep')}, ${ref('t2')}.`,
}),
T('howto-sim', 'Sweep a part value and compare the curves', ['parameter step', '.step', 'sweep resistor', 'what if', 'compare values'], {
  goal: 'Run the same analysis for several values of one parameter, overlaid.',
  steps: [
    'Press ' + k('Shift+F7') + '. The first time it opens the setup on the <b>Parameter step</b> tab. Later it runs the saved step.',
    'In <b>Parameter</b>, type the part and key, for example <code>R1.r</code> or <code>C1.c</code>. The keys are in the device tables.',
    'In <b>Values</b>, type up to 12 values separated by commas, for example <code>500, 1k, 2k, 4k</code>.',
    'Choose the analysis in <b>Analysis to repeat</b>: <b>Transient</b>, <b>AC sweep</b> or <b>DC sweep</b>.',
    'Click <b>Run parameter step</b>.' + see('One curve per value, named like <code>V OUT · R1.r = 2k</code>.'),
  ],
  result: 'Each run uses the setup on its own tab. In the browser the values run in parallel.',
  ifNot: [['<i>"X has no value "key", its values: …"</i>', 'Use one of the keys the message lists.']],
  seeAlso: `${ref('analyses#Parameter step')}.`,
}),
T('howto-sim', 'Plot a transfer curve with a DC sweep', ['DC analysis', 'transfer characteristic', 'IV curve', 'diode curve', 'sweep a source'], {
  goal: 'Sweep one source slowly and plot the steady result at each value.',
  steps: [
    'Press ' + k('F8') + '. The first time it opens the setup on the <b>DC sweep</b> tab. Later it runs the saved sweep.',
    'Choose the <b>Swept source</b>: a DC voltage or current source.',
    'Set <b>Start value</b>, <b>Stop value</b> and <b>Increment</b>, for example <code>0</code>, <code>2</code>, <code>5m</code>. The defaults are 0 to twice the source’s value in about 500 steps.',
    'Click <b>Run DC sweep</b>.' + see('The probes against the source value.'),
  ],
  result: 'For a diode in series with 100 Ω the current stays near zero until about 0.6 V, then rises steeply.',
  ifNot: [['A battery can\'t be swept', 'Use a DC voltage or current source.']],
  seeAlso: `${ref('analyses#DC sweep')}.`,
}),
T('howto-sim', 'Find the DC operating point of every net', ['bias point', 'quiescent point', 'DC voltages', 'node voltages', 'OP'], {
  goal: 'Get a table of every net voltage and every part current at DC.',
  steps: [
    'Press ' + k('F9') + '.' + see('A table: probes first, then <code>V(net)</code> for every net, then <code>I(part)</code> and, for runs in the BetterSPICE engine, <code>P(part)</code>.'),
    'Type in the filter box to find a row.',
    'Click <b>Export CSV</b> to keep it.',
  ],
  result: 'Nets are named after their labels, so label them. A value that\'s only solver residue, such as a femtovolt on a net that\'s really at 0 V, reads 0. Hold the pointer over it for the exact value. <b>Copy as table</b> keeps the raw numbers.',
  ifNot: [['<code>W_GMIN_SHUNT</code>', 'Some net has no real DC path. Give it one.'], ['<code>W_DC_CYCLE</code>', 'The circuit oscillates and has no DC point. Use a transient.']],
  seeAlso: `${ref('analyses#Operating point')}.`,
}),
T('howto-sim', 'See the spectrum and distortion of a signal', ['FFT', 'harmonics', 'THD', 'spectrum analyser', 'noise floor'], {
  goal: 'Turn a waveform into a spectrum and compare the harmonics with the fundamental.',
  before: 'A probe on the signal, and a Transient stop time long enough for many periods.',
  steps: [
    'Press ' + k('Shift+F8') + '. The first time it opens the setup on the <b>FFT</b> tab. Later it runs the saved FFT.',
    'Choose the <b>Signal</b> (a probe) and a <b>Window</b>: <b>Blackman</b> for distortion, <b>Rectangular (none)</b> for signals periodic in the window.',
    'Set <b>Use data from</b> past the start-up, for example <code>10m</code>.',
    'Click <b>Run FFT</b>.' + see('The spectrum in dB. The harmonics sit below the fundamental by the distortion.'),
  ],
  result: 'For a quick look while it runs, choose <b>FFT</b> on a trace in the scope menu: the FFT tab shows it live.',
  ifNot: [['<i>Asks for a longer stop time</i>', 'Fewer than 16 samples were left. Lengthen the Transient stop time.']],
  seeAlso: `${ref('analyses#FFT')}, ${ref('scope#FFT tab')}.`,
}),
T('howto-sim', 'Check a power supply: start-up, load step and ripple', ['ripple', 'load transient', 'soft start', 'overshoot', 'settling time', 'regulator', 'buck converter', 'LDO'], {
  goal: 'Measure how a supply starts, how it answers a load change and how much ripple it leaves.',
  before: 'A supply circuit. The examples in <b>Linear regulators</b> and <b>Switching converters</b> are ready to use. <b>LDO load-transient response</b> already has a load step.',
  steps: [
    'Probe the output and the input (' + k('P') + ').',
    'For a load step, place a current source (' + k('I') + ') from the output to ground. In the inspector, change its <b>Source type</b> to a pulse and set the two load currents.',
    'Set <b>Simulate for</b> past the start-up and the step, and <b>max step</b> to a tenth of the switching period, for example <code>50n</code> for 1 MHz.',
    'Press ' + k('F5') + '.' + see('The output rising with its soft start, then the dip and recovery at the load step.'),
    'Zoom to the end of the run, turn on <b>Cursors</b>, and read the ripple peak to peak.',
  ],
  result: 'Start-up time, the dip and its recovery, and the steady ripple, from one run. The report (' + k('Ctrl+Shift+G') + ') also lists the ripple over the last 20 % of each probe.',
  ifNot: [['Ripple far smaller than expected', 'Lower <b>max step</b>: a large step smooths the switching edges.'], ['The run is very slow', 'Shorten <b>Simulate for</b>, or set <b>Start saving at</b> to skip the start-up.']],
  seeAlso: `${ref('t3')}, ${ref('analyses#Transient')}, ${ref('export#Generate report')}.`,
}),
T('howto-sim', 'Check a circuit across component tolerances', ['tolerance', 'worst case', 'min typ max', 'corner', 'Monte Carlo', 'yield', 'spread', 'histogram'], {
  goal: 'See how far a result moves when the parts are off their nominal values, and how many builds would still meet the specification.',
  before: 'A circuit with a measurement that has limits, for example the -3 dB frequency of a filter between 1.5 kHz and 1.7 kHz (' + ref('howto-sim#Set a pass or fail limit on a result') + '). A resistor counts as 1 %, a capacitor as 10 % and an inductor as 20 % until you set a tolerance.',
  steps: [
    'Select a part and set <b>Tolerance</b> in the inspector, for example 5 for a capacitor. Under <b>All parameters</b> choose <b>Tolerance distribution</b>: Gauss, or Uniform.',
    'Press ' + k('Shift+F9') + '. The first time it opens the setup on the <b>Tolerance</b> tab.',
    'Choose the <b>Analysis to repeat</b>, for example AC sweep. Choose <b>Monte Carlo</b> and <b>Runs</b> 200, or <b>Worst case</b>.',
    'Click <b>Run tolerance</b>.' + see('All runs drawn over each other with the nominal run on top, then a histogram of each measurement, the yield and a bar per part.'),
    'Type the lowest and highest allowed value under the histogram.' + see('The share of runs inside shows at once as the yield.'),
    'Read <b>Which parts matter</b>. Tighten the part with the longest bar first.',
  ],
  result: 'The spread of the result with its mean, sigma, minimum and maximum, and the yield. The same seed gives the same runs, here and in <code>bspice</code>. <b>Export CSV</b> writes one row per run.',
  ifNot: [
    ['No yield is shown', 'Measurements without limits cannot fail. Type the limits under the histogram, or set them in the measurement.'],
    ['The yield is lower than expected', 'A run the engine could not solve counts as a failure. Open the table to see how many.'],
    ['Worst case gives a mean and sigma that look odd', 'Worst case runs corners, not a random sample. Read its minimum and maximum.'],
  ],
  seeAlso: `${ref('analyses#Tolerance')}, ${ref('analysis-view#Measurements')}, ${ref('analyses#Parameter step')} for one part at a time.`,
}),
T('howto-sim', 'Set a pass or fail limit on a result', ['measurement', 'pass fail', 'limit', 'specification', 'rise time', 'overshoot', 'settling time', 'efficiency'], {
  goal: 'Name a result of a run, such as a rise time or a -3 dB frequency, and have the app judge it against limits.',
  before: 'A circuit with a result on screen, for example an AC sweep of a filter.',
  steps: [
    'Run the analysis. Under the plot is the <b>Measurements</b> bar (closed at the start).',
    'Click <b>Add measurement</b>.',
    'Choose what to measure, for example the -3 dB frequency, and the signal, for example <code>V out</code>.',
    'Type the lowest and highest allowed value, for example <code>1.5k</code> and <code>1.7k</code>, and click <b>Add</b>.' + see('A row with the value and <b>PASS</b> or <b>FAIL</b>.'),
  ],
  result: 'The measurement is saved in the circuit and evaluated after every run. In a parameter step it is shown for every value. In a tolerance analysis it is judged in every run, which gives the yield.',
  ifNot: [
    ['FAIL and a reason', 'A limit on a value that cannot be measured counts as a FAIL and the row says why. For a rise time, start the window before the edge and end it after the output has settled.'],
    ['The measurement is not listed after another analysis', 'The panel lists the measurements that fit the analysis on screen. Run the kind of analysis the measurement reads.'],
  ],
  seeAlso: `${ref('analysis-view#Measurements')}.`,
}),
T('howto-sim', 'Compare a run with an earlier one', ['reference', 'before and after', 'compare runs', 'keep a trace', 'difference'], {
  goal: 'Keep results on screen and see how a change moves the next one.',
  steps: [
    'Run a transient, DC sweep or AC sweep.',
    'Click <b>Keep as reference</b> in the Analysis toolbar.',
    'Change the circuit, for example a capacitor value, and run the same analysis again.' + see('The kept traces are drawn dashed behind the new ones.'),
    'Hold the pointer over the plot.' + see('The readout shows the difference of each trace to the reference.'),
    'Keep more runs the same way (up to five, each in its own colour). Click a run’s chip to hide or show it.',
    'Click the <b>×</b> on a chip to delete that run when you are done.',
  ],
  result: 'The kept runs are not saved with the circuit. Only runs of the same kind are drawn against them.',
  seeAlso: `${ref('analysis-view#Keep as reference')}.`,
}),
T('howto-sim', 'See where the power goes in a circuit', ['energy', 'power flow', 'losses', 'efficiency', 'heat', 'where does the power go'], {
  goal: 'Watch the power move through the circuit and read the input, the output and the losses.',
  before: 'A running circuit with a load. A resistor named RL, RLOAD or LOAD, an LED, a lamp or a motor counts as the load.',
  steps: [
    'Press ' + k('Alt+E') + ', or click the lightning bolt in the toolbar.' + see('Bands lie on the wires that carry power. Parts that give power have an orange outline. Parts that make heat get an orange wash.'),
    'Read the ledger in the corner: <b>Input</b>, <b>Output</b>, <b>Losses</b>, <b>Efficiency</b> and <b>Energy held</b>.',
    'Click a row of the ledger to select that part.',
    'Switch between <b>Average</b> and <b>Instant</b> to see the ripple.',
  ],
  result: 'The <b>Residual</b> is zero when every pin current is accounted for. The panel says <i>Does not balance</i> in red when it is not.',
  ifNot: [
    ['<i>Not measurable at this timebase</i>', 'A switching circuit has edges faster than the engine\'s steps. Use a slower timebase or <b>Instant</b>.'],
    ['No efficiency', 'The circuit has no part the app takes as the load. Click <b>Load</b> on the resistor\'s row.'],
  ],
  seeAlso: `${ref('live#Energy view')}.`,
}),
T('howto-sim', 'Estimate the losses of a converter', ['switching loss', 'conduction loss', 'loss model', 'Eon', 'Eoff', 'efficiency from datasheet'], {
  goal: 'See what a MOSFET, IGBT or diode loses, from its datasheet and without a vendor model.',
  steps: [
    'Select the switch and set <b>Loss model</b> to Yes.' + see('The Inspector shows the on state, the switching energies and the test point.'),
    'Copy Rds(on) or Vce(sat), the turn-on and turn-off energy, and the current and voltage they were measured at.',
    'Do the same for the diode, with its forward voltage and recovery energy.',
    'Run the circuit and select the part.' + see('Its live values show the conduction and the switching loss.'),
    'Add the measurement <b>Loss</b> with a limit to keep it.',
  ],
  result: 'The losses follow the current, the voltage and the frequency of the circuit. ' + k('Alt+E') + ' shows them on the parts.',
  ifNot: [['The switching loss reads 0', 'The part turns on or off without current or voltage across it. A switch that turns on into its own conducting diode costs nothing.'], ['A part keeps switching', 'Its gate is driven from ground while its source moves. Drive the gate from the source.']],
  seeAlso: `${ref('live#Loss model')}, ${ref('live#Energy view')}.`,
}),
T('howto-sim', 'Fix a run that will not converge', ['did not converge', 'E_NEWTON', 'E_SINGULAR', 'E_TIMESTEP', 'halted', 'convergence', 'Gear'], {
  goal: 'Get a run past a Newton or time step failure and keep the fix.',
  steps: [
    'Run the circuit. The engine retries by itself and keeps the first setting that works.' + see('A <code>W_CONVERGENCE_AIDS</code> row in Diagnostics (' + k('Alt+6') + ') says which setting worked and names the part at fault where it can.'),
    'Read the sentence in the row. It often names the cause: a switch that flips in no voltage range, a source edge of zero time, an ideal source on a gate.',
    'To run that way from the start, click <b>Fix convergence</b> in the row.' + see('The setup now holds the method, maximum step or gmin. Ctrl+Z takes it back.'),
    'Better, fix the cause the row names.',
  ],
  result: 'A run that converges the first time is never touched. If the doctor finds nothing that works, the run stops with the error and the part with the largest update.',
  ifNot: [['The row has no button', 'The setting cannot be saved in the setup. Follow the sentence in the row.']],
  seeAlso: `${ref('accurate#Convergence doctor')}, ${ref('trouble#Red Halted, a red badge, or a diagnostic code')}.`,
}),
T('howto-sim', 'Measure voltage and current at one point', ['probe', 'voltage and current', 'power at a point', 'both', 'current probe'], {
  goal: 'Read the voltage and the current of one place, on the scope and in a tag on the schematic.',
  steps: [
    'Press ' + k('P') + ' and click a pin of a two-pin part, or the wire between two part pins.',
    'Select the probe. In the inspector, set <b>Measures</b> to <b>Both</b>.' + see('The scope gets two traces: volts on the left axis, amps on the right.'),
    'Set <b>Tag</b> to show the voltage and the current on the canvas, for example <code>OUT  4.98 V  1.21 A</code>.',
  ],
  result: 'The Analysis view plots the same two quantities. The current is the current into the part\'s first pin.',
  ifNot: [['Current is not offered', 'On a net where several pins meet there is no single current path, so only voltage is offered. Probe a pin of a two-pin part instead.']],
  seeAlso: `${ref('scope#A probe for voltage, current or both')}.`,
}),
T('howto-sim', 'Zoom a paused trace to fit the screen', ['Fit Y', 'vertical zoom', 'autoscale', 'paused scope'], {
  goal: 'Look at a small detail of a paused run with the vertical axis fitted to it.',
  steps: [
    'Press ' + k('Ctrl+R') + ' to pause.',
    'Zoom the time axis on the scope with the wheel or by dragging a box.' + see('The vertical axis fits the traces in view, as in the Analysis view.'),
    'To keep the axis of the whole record instead, click <b>Fit Y</b> in the dock header, or turn off <b>Scale, Fit Y to the zoomed view when paused</b> in the scope menu.',
  ],
  result: 'The choice is remembered. While the run is going the scale works as before.',
  seeAlso: `${ref('scope#The scope')}.`,
}),
T('howto-sim', 'Look at digital signals on the logic analyzer', ['logic analyzer', 'digital waveform', 'bus value', 'trigger on edge', 'counter'], {
  goal: 'See gates, counters and buses as high and low lines with their values.',
  steps: [
    'Press ' + k('Alt+4') + '.' + see('The Logic tab lists the digital outputs of gates, flip-flops, counters and control blocks.'),
    'To add an analog net, right-click its wire and choose <b>Add to logic analyzer…</b>. Give the threshold in volts (1.65 for 3.3 V CMOS).',
    'Set <b>Trigger</b> to <b>Normal</b>, choose the signal and <b>Rising edge</b>. <b>Single</b> waits for the next edge after you arm it, then pauses with the window held on that edge.',
    'Click one edge and ' + act('Shift-click') + ' another.' + see('Δt and 1/Δt at the top right.'),
  ],
  result: 'The picture locks on each trigger. Double-click the plot to follow the live time again.',
  seeAlso: `${ref('scope#Logic analyzer')}, ${ref('digital')}.`,
}),
T('howto-sim', 'Go back in time in a paused run', ['scrub', 'playhead', 'replay', 'history', 'go to a time'], {
  goal: 'Pause the live simulation and look at any instant since the start of the run.',
  steps: [
    'Press ' + k('Ctrl+R') + ' to pause.' + see('A <b>Go to</b> bar appears under the scopes. Paused, the scopes hold the whole run.'),
    'Type a time in the box, for example <code>65.5m</code>, and press ' + k('Enter') + ', or drag the slider.' + see('An orange playhead on every scope, with the value of each trace at that time.'),
    'Zoom one scope with the wheel: linked scopes follow and centre on the playhead.',
    'Press ' + k('Ctrl+R') + ' to run again. The playhead goes away.',
  ],
  result: 'A very long run keeps all of it at a coarser spacing, so a short early spike can look thinner than it did live.',
  seeAlso: `${ref('scope#Scrubbing a paused run')}.`,
}),
].join('');

// ------------------------------------------------------------------ build parts and choose models
const parts = () => [
T('howto-parts', 'Choose the model a part uses', ['assign model', 'vendor model', 'SPICE model', 'change model', 'model card'], {
  goal: 'Give a placed part a manufacturer\'s model, so Simulate runs the real part.',
  steps: [
    'Double-click the part, or select it and press ' + k('Ctrl+M') + '.' + see('The model dialog on the <b>Library</b> tab, listing models that fit this kind of part.'),
    'Type the part number in the search box. Filter by maker or format with the chips.',
    'Click a row to see its maker, pins, status and the <b>Live view</b> line on the right.',
    'Click <b>Assign</b>.' + see('A message confirms it. The inspector header names the model.'),
  ],
  result: 'Assign is one undo step. It sets the model, the pin map and the live values, and the file Simulate loads.',
  ifNot: [['<i>"its N pins (…) do not match this op-amp"</i>', 'Place the model from the library instead, so it brings its own pins.'], ['<i>"encrypted: Simulate cannot run it"</i>', 'Choose another model of the part, or install PSpice for TI if it\'s a TI model.']],
  seeAlso: `${ref('models#Library tab')}, ${ref('t3')}.`,
}),
T('howto-parts', 'Get a model from datasheet numbers', ['Quick model', 'fit a model', 'datasheet values', 'no model available'], {
  goal: 'Build a working model from a few datasheet numbers when the library has none. Resistors and capacitors need none: type their value.',
  steps: [
    'Select the part and press ' + k('Ctrl+Shift+M') + '.' + see('The Quick model tab: datasheet fields on the left, fitted parameters on the right.'),
    'Type the values from the datasheet, for example for a MOSFET V_GS(th) <code>1.8</code>, R_DS(on) <code>8m</code> at V_GS <code>4.5</code>.' + see('The fitted parameters update as you type.'),
    'Click <b>Apply</b>.',
    'Optional: click <b>Save as .bspart</b> to keep it as a part file.',
  ],
  result: 'The part now behaves as the datasheet says at the test point. A part that had a vendor model is renamed <i>model</i> (fitted) and no longer loads the vendor file.',
  seeAlso: `${ref('models#Quick model tab')}.`,
}),
T('howto-parts', 'Run a program on a microcontroller', ['MCU', 'Arduino', 'firmware', 'GPIO', 'blink an LED', 'code', 'UART', 'I2C', 'SPI', 'CAN', 'PWM', 'ADC'], {
  goal: 'Write a short program for a microcontroller and watch its pins drive the circuit around it.',
  before: 'A circuit with a supply, and an LED with a resistor to wire to the chip.',
  steps: [
    'Place the generic MCU (type <code>microcontroller</code> in the library search) and wire VDD and GND.',
    'Select it, click <b>Code</b> in the inspector and pick a <b>Template…</b>, for example <b>Blink</b>.' + see('The chip grows a pin for every <code>pin</code> and <code>bus</code> line.'),
    'Wire the new pins to the circuit and press ' + k('Ctrl+R') + '. Edit the program in the code box and click away to apply it.',
    'Open Diagnostics (' + k('Alt+6') + ') if the status line under the code shows a warning, and add what it says: a pull-up, a series resistor.',
  ],
  result: 'The program runs in simulated time and drives the pins like real ones. Probe a pin to see it on the scope.',
  ifNot: [['A red line in the code box', 'The status line says what to write instead, for example a unit after <code>wait</code>.'], ['<code>W_MCU_PIN</code> or <code>W_MCU_BUS</code>', 'A floating input, an overloaded pin or a missing I\u00b2C pull-up. ' + ref('mcu#Warnings you may see') + ' lists each fix.']],
  seeAlso: `${ref('mcu')}, ${ref('mcu#Templates and examples')}.`,
}),
T('howto-parts', 'Make a part from a datasheet', ['Part Wizard', 'new part', 'custom part', 'bspart', 'create component'], {
  goal: 'Turn a datasheet into a part file with min, typ and max values, pins and an optional symbol and SPICE model.',
  steps: [
    'Press ' + k('Ctrl+Shift+N') + ' and choose a template, for example <b>Power · LDO regulator IC</b>. Or type a part number in step 1, for example <code>TL431</code>: when the library knows it, a line says <i>TL431 is a Voltage reference in the library</i>, and <b>Start from it</b> fills the template, the part number, the maker and the description.',
    'Type the part number and the manufacturer (already filled if you started from a part number).',
    'Fill in the electrical values with their datasheet pages. Fields marked * are required for simulation.',
    'Pick the package (SOT-23-5, SOIC-8, ...), name the pins as the datasheet does and click <b>Auto-assign functions</b>, then check each device pin has a package pin. Optionally draw a symbol, import a KiCad one or pick one from My parts.',
    'On step 7, press <b>Run the test circuit</b> to compare the model with your values, and attach the vendor SPICE file if there\'s one.',
    'On step 8, click <b>Save to My parts</b>.' + see('The part appears in My parts at the top of the library.'),
  ],
  result: 'A <code>.bspart</code> file. The live model uses the typical values. Progress is saved as you type, so you can close the wizard and come back.',
  ifNot: [['A red check in <b>Checks</b>', 'Click it to jump to its step. The field itself says what is wrong.'], ['Save to My parts is greyed', 'A check still fails. <b>Download draft</b> saves the file as it is.'], ['Change a saved part', 'Press <b>Edit part</b> on it in My parts.']],
  seeAlso: `${ref('t4')}, ${ref('wizard')}, ${ref('templates')}.`,
}),
T('howto-parts', 'Add a datasheet graph to a part', ['curve', 'digitize', 'paste a table', 'datasheet graph', 'R_DS(on) vs temperature', 'fit the model'], {
  goal: 'Put a graph from a datasheet into a part file, and fit the model to it where the model can use it.',
  before: 'The Part Wizard open on step 6, <b>Curves</b>.',
  steps: [
    'Find the editor for the graph, for example <b>Output capacitance vs drain voltage</b>.',
    'If the datasheet has a table, copy two columns and press ' + k('Ctrl+V') + ' on the grid.' + see('The rows appear in the grid with the units converted.'),
    'If you only have the graph, paste a screenshot (' + k('Win+Shift+S') + ', then ' + k('Ctrl+V') + ') or drop the image file on the area, and click <b>Digitize an image</b>.',
    'Click two known ticks on the x axis and type their values, say whether the axis is linear or logarithmic, then do the same for y.',
    'Click along the curve, or pick the curve\'s colour and press <b>Trace the colour</b>. Remove strays with <b>Undo last</b>, then press <b>Use N points</b>.',
    'Press <b>Fit to the model</b>, check the dashed curve and the error, and press <b>Apply to the model</b>.',
  ],
  result: 'The curve is saved with the part and marked <i>read by eye</i> if you digitized it. The fitted parameters appear on step 7.',
  ifNot: [
    ['A unit error under the grid', 'The unit does not fit the axis. Type the value in the unit the axis shows, or let the header carry it.'],
    ['A warning that the model is far from the points', 'The model\'s equation does not describe this part well, for example a square law against a power MOSFET at high current. Keep the curve and leave the fit out.'],
  ],
  seeAlso: `${ref('wizard#Step 6: Curves')}.`,
}),
T('howto-parts', 'Draw or edit a symbol', ['symbol editor', 'custom symbol', 'pinout', 'IC box', 'bssym'], {
  goal: 'Draw a schematic symbol with the pins where you want them.',
  steps: [
    'Press ' + k('Ctrl+Alt+B') + ', or <b>Edit symbol</b> on a row in My parts.',
    'To begin from an existing symbol, use the <b>Start from</b> card: type a name and pick a library symbol, or click <b>Import .kicad_sym…</b> to read a KiCad symbol library (the other symbols of the file are offered in the same search as <i>kicad: NAME</i>). Its body, pins and drawing are copied in, in one undo step. Or start empty:',
    'In <b>Pin list</b>, type one pin per line as <code>number name function</code>, for example <code>1 VIN in</code>.',
    'Click <b>Auto-place pins</b>.' + see('The pins laid out as an IC box: supplies on top, grounds at the bottom, inputs left, outputs right.'),
    'Fix anything the <b>Audit</b> card lists. Saving is off while it shows errors.',
    'Click <b>Save to My parts</b>.',
  ],
  result: 'A <code>.bssym</code> file in My parts, or the symbol inside the part you were editing.',
  seeAlso: `${ref('symbols')}.`,
}),
T('howto-parts', 'Run a model that is encrypted', ['PSpice', 'Cadence encrypted', 'TI model', 'encrypted model'], {
  goal: 'Simulate a Texas Instruments model that only PSpice can read.',
  before: 'The desktop app and PSpice for TI, installed free from ti.com.',
  steps: [
    'Place or assign the model. Its library row says <i>"Cadence-encrypted, verified in PSpice"</i>.',
    'Probe at most four signals: PSpice for TI keeps no more.',
    'Close any PSpice window of your own.',
    'Press ' + k('F5') + '.' + see('The progress line says <b>in PSpice (encrypted vendor models)</b>. The result appears like any other run.'),
  ],
  result: 'The whole circuit ran in PSpice, hidden. The live simulation uses parameters fitted in PSpice, so it\'s approximate.',
  ifNot: [['A message that names PSpice for TI', 'It\'s not installed, or <code>BSPICE_PSPICE</code> points elsewhere.'], ['<code>E_MODEL</code>: needs PSpice for some parts and ngspice for others', 'Replace the parts on one side.']],
  seeAlso: `${ref('accurate#PSpice for encrypted models')}.`,
}),
T('howto-parts', 'Replace a model that does not run', ['broken model', 'retired model', 'model fails', 'stand-in', 'replacement'], {
  goal: 'Get a working model for a part whose model fails.',
  steps: [
    'Read the diagnostic (' + k('Alt+6') + '). It names the part and the file.',
    'Double-click the part and search its part number.',
    'Choose a row with a green or amber dot, from another library if needed, and click <b>Assign</b>.',
    'If nothing fits, build one with Quick model (' + k('Ctrl+Shift+M') + ').',
  ],
  result: 'Models that fail in every engine aren\'t in the library at all. Where a working model of the same part exists, placing the broken one places that instead, with a message.',
  seeAlso: `${ref('catalogue#Retired models')}, ${ref('trouble#Models and the library')}.`,
}),
].join('');

// ------------------------------------------------------------------ bring work in and out
const io = () => [
T('howto-io', 'Import a KiCad or EasyEDA Pro design', ['KiCad', 'EasyEDA', 'import schematic', 'kicad_sch', 'epro'], {
  goal: 'Open a schematic from another tool as a circuit that runs.',
  before: 'For a hierarchical KiCad design, a zip of the whole project folder.',
  steps: [
    'Press ' + k('Ctrl+I') + ' and choose the file: <code>.kicad_sch</code>, <code>.kicad_pro</code>, a project <code>.zip</code>, <code>.epro</code> or <code>.eprj</code>. You can also drop the file on the window.' + see('<i>"Importing &lt;file&gt;…"</i> while it runs, then a new tab and the <b>Import report</b>.'),
    'Read <b>Not recognised</b> in the report: parts placed as boxes. Click a row to select and zoom to its part.',
    'Click <b>Assign model…</b> on each IC that matters. ' + m('File', 'Import report…') + ' reopens the report later.',
    'If the report added no supply, place a DC source on the supply net.',
    'Press ' + k('Ctrl+R') + ' if the circuit is paused.' + see('The board runs. Hold the pointer over a net to read its voltage.'),
  ],
  result: 'Every net keeps the same pins as in the source. The report says how many it checked.',
  ifNot: [['<i>"No supply in the imported circuit: add a DC source"</i>', 'Place a DC source on the supply net.'], ['<code>E_IMPORT_FORMAT</code>', 'KiCad 5 files aren\'t read. Save the design in KiCad 6 or later.']],
  seeAlso: `${ref('import')}.`,
}),
T('howto-io', 'Save a picture, a plot or the data', ['export image', 'PNG', 'SVG', 'CSV', 'screenshot', 'copy plot'], {
  goal: 'Get the schematic, a plot or the numbers into a document or a spreadsheet.',
  steps: [
    'For the schematic, press ' + k('Ctrl+Shift+P') + '. Choose <b>SVG</b> for documents or <b>PNG</b> for slides, and <b>Light (print)</b> colours. <b>Copy PNG</b> puts the picture on the clipboard for a chat or a slide.',
    'For a plot, click <b>PNG</b> in the Analysis view\'s toolbar.',
    'For data, click <b>Export CSV</b> in the Analysis view, or right-click a scope and choose <b>Export CSV</b>.',
  ],
  result: 'Files named after the circuit, such as <code>rc-filter.svg</code>, <code>transient.csv</code> or <code>scope1.csv</code>.',
  ifNot: [['<i>"Nothing to export: the sheet is empty."</i>', 'Open the circuit you meant, or draw something first.'], ['<i>"Nothing to export: run an analysis first."</i>', 'Run the analysis, then export.']],
  seeAlso: `${ref('export')}.`,
}),
T('howto-io', 'Write a report', ['report', 'documentation', 'HTML report', 'print to PDF', 'in-depth report', 'datasheet for my design'], {
  goal: 'Make one file that shows the circuit, every analysis you ran and whether it passes.',
  before: 'A circuit you have run. The report covers the analyses run in this session.',
  steps: [
    'Press ' + k('Ctrl+Shift+G') + '.' + see('A dialog with one tick box per section.'),
    'Tick the sections you want. Tick <b>Run what is missing</b> to run analyses you have not run yet.',
    'Press <b>Generate</b>.' + see('A panel at the bottom shows the step, the runs and the time. Desktop: then a Save dialog for <code>name-report.html</code>. Browser: the file downloads.'),
    'Open the file in a browser and print it to PDF if you need one.',
  ],
  result: 'One HTML file with the fonts inside. The summary lists every named measurement with PASS or FAIL and four verdicts. Further sections hold the parts against their ratings, each analysis, the tolerance results, the spectrum, the diagnostics and the netlist.',
  seeAlso: `${ref('export#Generate report')}.`,
}),
T('howto-io', 'Send a circuit to someone who has no BetterSPICE', ['share', 'link', 'viewer', 'interactive HTML', 'email a circuit', 'forum'], {
  goal: 'Let someone open your circuit and watch it run in a browser, with nothing to install.',
  steps: [
    'Choose ' + m('File', 'Share link…') + '.' + see('The dialog shows the link, its length and the viewer address.'),
    'Click <b>Copy link</b> and paste the link into your message.',
    'If the dialog says the link is too long or too big, choose ' + m('File', 'Export interactive HTML…') + ' instead and attach the file.',
  ],
  result: 'The circuit travels inside the link, after the <code>#</code>, and nothing is uploaded. The other person sees it running with the scope, the sliders and the inspector.',
  ifNot: [['The reader cannot open the link', 'The link needs the internet: it opens the viewer on bspicesim.com. For a reader who is offline, use Export interactive HTML and send the file.'], ['A part runs as a generic device in the viewer', 'The viewer has no vendor model library. Open the circuit in the desktop app once, so it stores the live equivalent in the file.']],
  seeAlso: `${ref('export#Share link and interactive HTML')}, ${ref('viewer')}.`,
}),
T('howto-io', 'Export a netlist for another simulator', ['netlist', 'ngspice', 'cir', 'LTspice', 'SPICE export'], {
  goal: 'Write the circuit as a SPICE netlist that ngspice runs.',
  steps: [
    'Press ' + k('Ctrl+Alt+N') + '.' + see('The dialog shows the netlist and names the symbol-only parts that were left out.'),
    'Press <b>Export .cir</b> and pick a folder.',
    'Run it with <code>bspice ngspice file.cir</code>, or in ngspice.',
  ],
  result: 'Hierarchical sheets are flattened and every model parameter is written out. Behavioural parts that ngspice has no equivalent for become comments.',
  ifNot: [['<code>E_EXPORT</code>', 'The message gives the first problems and their fixes. The rest are in Diagnostics.']],
  seeAlso: `${ref('export#Export SPICE netlist')}, ${ref('files')}.`,
}),
T('howto-io', 'Listen to an audio circuit', ['Faust', 'audio', 'guitar', 'hear', 'WAV', 'play a circuit', 'effect pedal'], {
  goal: 'Hear a filter, an amplifier or a pedal, and turn its pots while it plays.',
  before: 'A voltage source at the input and a voltage probe at the output.',
  steps: [
    'Choose ' + m('File', 'Export Faust program (.dsp)…') + '.' + see('The program is on the right. Its method, inputs and outputs are on the left.'),
    'Press <b>Listen</b>.' + see('The Faust tab opens in the bottom dock.'),
    'Pick a signal: a sine, a file or <b>Live</b> for a guitar.',
    'Press <b>Play</b> and move a slider.',
  ],
  result: 'The pot in the schematic moves with the slider. <b>Save WAV</b> keeps the sound, and <b>Render</b> compares the program with the transient analysis.',
  ifNot: [['It is too quiet', 'Raise <b>Monitor</b>. It starts at −20 dB per volt.'], ['It howls', 'A live input hears the speakers. Use headphones.']],
  seeAlso: `${ref('export#The Faust tab')}.`,
}),
T('howto-io', 'Run simulations from a script', ['command line', 'bspice', 'batch', 'CI', 'automation', 'headless'], {
  goal: 'Check and simulate circuits without the window, for scripts and build servers.',
  steps: [
    'Open a terminal in the install folder, or add it to your path.',
    'Check a folder of circuits: <code>bspice validate examples</code>.',
    'Run an analysis to CSV: <code>bspice tran rc.bsc --stop 10m --max-step 10u --out run.csv</code>.',
    'Use the exit code: 0 success, 1 diagnostics with errors, 2 a usage error.',
  ],
  result: 'The same engine and the same files as the app. Vendor-model runs need the app, or <code>export-spice</code> and <code>ngspice</code>.',
  ifNot: [['<i>Unknown option</i>', 'The message lists the options that command knows.'], ['A value a thousand million times off', 'On the command line <code>1M</code> is milli. Write <code>1meg</code>.']],
  seeAlso: `${ref('cli')}.`,
}),
T('howto-io', 'Hand a task to an AI agent and check what it did', ['Claude', 'AI', 'MCP', 'agent', 'automate design'], {
  goal: 'Let an AI agent edit and simulate the circuit you have open, while you watch.',
  before: 'Claude Code (or another MCP client) set up with the <code>bspice mcp</code> server (' + ref('agents#Setting up Claude Code') + ').',
  steps: [
    'Open the circuit in the desktop app.',
    'Ask the agent, for example <i>"Add a 10 µF output capacitor and show me the ripple."</i>' + see('A bar at the top of the canvas names the agent and what it\'s doing. Its cursor moves to each part it touches.'),
    'Press ' + k('Esc') + ' or <b>Take over</b> at any time to stop it.',
    'Open <b>Activity</b> (' + k('Alt+7') + ') to read every edit and run it made.',
    'Press ' + k('Ctrl+Z') + ' to undo any of its edits.',
  ],
  result: 'Parts it changed carry an <b>AI · <i>name</i></b> badge in the inspector. Parts and symbols it creates go to My parts.',
  ifNot: [['<b>AI agents cannot connect</b>', 'Set <code>BSPICE_PORT</code> to a free port for both the app and the agent.']],
  seeAlso: `${ref('agents')}.`,
}),
].join('');

// ------------------------------------------------------------------ design with the calculators (0.8.1)
const calc = () => [
T('howto-calc', 'Size a part with a calculator and place it', ['calculator', 'design a filter', 'led resistor', 'divider resistors', 'calculate a value'], {
  goal: 'Work a value out with one of the 17 calculators and put it into the circuit.',
  before: 'An open circuit. To fill the calculator from parts, select them first.',
  steps: [
    'Press ' + k('Ctrl+Shift+C') + ' and type what you want, for example <code>led</code> or <code>divider</code>, then ' + k('Enter') + '.' + see('The calculator window opens on it. With parts selected, the calculators that fit them are listed first, with their values filled in.'),
    'Type the values you know. Press <b>SOLVE</b> above the value you want worked out.' + see('That field reads SOLVED and shows the result. The tiles, warnings and plot follow every change.'),
    'Read the amber warnings: each says what is off and what to change.',
    'Press the orange place button, such as <b>Place and run AC analysis</b>, or <b>Apply to the selected …</b> to write the value into the parts you selected.',
  ],
  result: 'The circuit is placed at a free spot with its source and probes, and its analysis runs. One ' + k('Ctrl+Z') + ' takes it all away again.',
  ifNot: [
    ['<b>Apply to the selected …</b> is missing or greyed', 'It needs the right parts selected: two resistors for the divider, an inductor and a capacitor for LC.'],
    ['Names changed to V2 or OUT2', 'The circuit already used those names. The measurements follow the new names.'],
    ['The values are not the ones you typed last time', 'Values are kept while the app runs. <b>Reset to the defaults</b> starts over.'],
  ],
  seeAlso: `${ref('calculators')}, and each calculator’s own chapter.`,
}),
T('howto-calc', 'Check a calculator design in the simulator', ['verify in simulation', 'calculator check', 'pass fail limits', 'advanced calculator'], {
  goal: 'Run the design a calculator gives in the simulator, with the calculator’s numbers as the pass limits.',
  steps: [
    'In the calculator, press <b>Advanced</b> beside its title.' + see('The Advanced view: tabs with green, amber or red dots, the inputs on the left, the cards on the right.'),
    'Fix what the red and amber checks say, then open the last tab, <b>Verify in simulation</b>.' + see('A table of each check, the calculator’s value, the analysis that checks it and its limit.'),
    'Press the place-and-run button, such as <b>Place circuit and run AC</b> or <b>Run corners</b>.',
  ],
  result: 'The circuit is placed and run, and the Measurements list marks each check <b>PASS</b> or <b>FAIL</b>, with <b>All pass</b> in its header when every one passes.',
  ifNot: [
    ['A row says <i>not simulated</i>', 'The engine has no model for it (light output, board heat, antennas). The row says why.'],
    ['A measurement fails', 'Read its value against its limits in the Measurements list, then the Verify table’s method column: it names what the simulator does differently.'],
  ],
  seeAlso: `${ref('calculators#Placing the circuit and checking it')}.`,
}),
T('howto-calc', 'Design a buck or boost stage and pick its inductor', ['smps', 'switching regulator', 'inductor selection', 'power stage', 'dc-dc converter'], {
  goal: 'Size a switching stage over its input range and choose a real inductor and regulator from the library.',
  steps: [
    'Open the buck and boost stage (type <code>buck</code>) and press <b>Advanced</b>. Choose Buck or Boost, the rectifier and the control.',
    'Type the input range, the output, the load, the switching frequency and the ripple target.' + see('L needed, the three peak currents (full load, current limit, start-up), the efficiency and the warnings.'),
    'Open the <b>Inductor</b> tab and press <b>From library</b>.' + see('The inductors that fit the L window, each with the whole design worked out, the best first.'),
    'Select a row and press <b>Use this part</b>. For the controller, press <b>Regulator from library</b> in Controller limits.',
    'Open <b>Verify in simulation</b> and press <b>Run three corners</b>.',
  ],
  result: 'The stage runs at Vin min, nominal and max with the part’s own saturation curve, and twelve measurements pass against the calculator.',
  ifNot: [
    ['No inductor passes', 'Widen the L window or the size filters, or tick <b>Parts with no Isat in the catalog</b>.'],
    ['<i>On-time at Vin max is … under the … minimum</i>', 'Lower the switching frequency to the value the warning gives.'],
  ],
  seeAlso: `${ref('calc-buck')}.`,
}),
T('howto-calc', 'Choose an op-amp for a gain stage', ['op-amp selection', 'opamp picker', 'offset budget', 'find an op amp'], {
  goal: 'Find the op-amps of the library that meet a gain stage’s swing, speed, stability and DC error.',
  steps: [
    'Open the op-amp gain (type <code>op amp</code>), press <b>Advanced</b>, and set the stage, gain, rails, signal and load.',
    'Press <b>Op-amp from library</b>.' + see('The filters are set from the design. Every op-amp in them is worked out, the best 30 get the full circuit analysis, and the table lists them by worst-case DC error.'),
    'Select a row to see where each of its figures comes from, then press <b>Use this part</b>.',
    'Type the datasheet maximum for any figure the model lacks (the notes name them), then open <b>Verify in simulation</b> and press <b>Place with</b> the part.',
  ],
  result: 'The stage runs with the part’s vendor model, and its gain is checked against the calculator.',
  ifNot: [['The part you want is not in the 30', 'Narrow the filters (GBW, slew, vendor, input type): the 30 are the best of what passes them.'], ['A DC error far over the limit after Use this part', 'The model has no offset and 3 mV stands in for it. Type the datasheet Vos max.']],
  seeAlso: `${ref('calc-opamp#The op-amp picker')}.`,
}),
T('howto-calc', 'Size a PCB trace and check it in the circuit', ['trace width', 'track current', 'pcb ampacity', 'insert in wire', 'copper width'], {
  goal: 'Find the trace width for a current, then put the trace into a wire of your circuit with its hot resistance.',
  steps: [
    'Open Trace current and width (type <code>trace</code>) and press <b>Advanced</b>. Type the current, the rise allowed, the copper and the length.' + see('<b>Width to draw</b>, sized on the thinnest copper and the narrowest etch.'),
    'Close the window, click the wire the current flows in, and open the calculator again.',
    'Open <b>Verify in simulation</b> and press <b>Insert in wire and run</b>.',
  ],
  result: 'R_TRACE sits in the wire at the trace temperature, the live view runs, and two measurements check the current and the drop against the calculator.',
  ifNot: [['<b>Insert in wire and run</b> is greyed', 'Select a straight horizontal or vertical wire at least 4 grid units long (8 for a via).'], ['Both measurements fail', 'The wire carries more than the design current. Raise the current in the calculator.']],
  seeAlso: `${ref('calc-trace')}, ${ref('calc-via')}, ${ref('calc-wire')}.`,
}),
].join('');

// ------------------------------------------------------------------ the task index
// Extra phrases readers use that lead to a troubleshooting or reference page rather than a task.
const PHRASES = [
  ['Stop it halting (didn\'t converge, E_NEWTON)', 'trouble#Red Halted, a red badge, or a diagnostic code'],
  ['Find out why every voltage is 0 V', 'trouble#Nothing happens, or every reading is 0 V'],
  ['Understand an E_ or W_ code', 'diagnostics'],
  ['Know which result to trust', 'concepts#When to trust which result'],
  ['Learn every key', 'shortcuts'],
  ['Read a circuit file by hand', 'files#Circuit files (.bsc)'],
  ['Set up ngspice or PSpice', 'install-details#ngspice for vendor models'],
  ['Open an example circuit', 'examples'],
  ['Change the colours or the theme', 'window#Themes and colours'],
  ['Pop a scope out onto a second monitor', 'window#Pop-out windows'],
  ['Recover unsaved work after a crash', 'window#Autosave and recovery'],
  ['Simulate a transmission line or PCB trace', 'tline'],
  ['Script a control block (PWM, state machine)', 'ctrl'],
];
// Built once at load, so TASKS is complete before the task index and the index use it.
const BODIES = { draw: draw(), sim: sim(), parts: parts(), io: io(), calc: calc() };
const taskIndex = () => {
  const rows = [
    ...TASKS.map(t => ({ goal: t.title, syn: t.syn, ref: `${t.group}#${t.title}` })),
    ...PHRASES.map(([goal, r]) => ({ goal, syn: [], ref: r })),
  ].sort((a, b) => a.goal.localeCompare(b.goal));
  return `
<p class="lead">Find your goal, in your own words. The grey words are what other people call the same thing, so a search for "Bode" or "bias point" lands here too.</p>
${tbl(['I want to …', 'Page'], rows.map(r => [`<b>${esc(r.goal)}</b>${r.syn.length ? ` <span class="syn">(${r.syn.map(esc).join(', ')})</span>` : ''}`, pref(r.ref)]), 'tasks')}
`;
};
/** Index see-entries from the task synonyms. */
export const taskSee = () => TASKS.flatMap(t => t.syn.map(s => ({ from: s, to: t.title, ref: `${t.group}#${t.title}` })));

export const HOWTO = { id: 'p2', roman: 'II', title: 'How do I…?', tab: 'How do I', blurb: 'One page per job, titled by the goal. Each says what you need first, gives the steps, what you should see, what to do if it doesn\'t work, and where to read more.', chapters: [
  { key: 'tasks', title: 'Task index', kind: 'lookup', body: taskIndex, indexHeadings: false, minitoc: false },
  { key: 'howto-draw', title: 'Draw and edit', kind: 'howto', body: () => BODIES.draw, indexHeadings: false },
  { key: 'howto-sim', title: 'Simulate and measure', kind: 'howto', body: () => BODIES.sim, indexHeadings: false },
  { key: 'howto-parts', title: 'Build parts and choose models', short: 'Parts and models', kind: 'howto', body: () => BODIES.parts, indexHeadings: false },
  { key: 'howto-io', title: 'Bring work in and out', kind: 'howto', body: () => BODIES.io, indexHeadings: false },
  { key: 'howto-calc', title: 'Design with the calculators', short: 'Calculators', kind: 'howto', body: () => BODIES.calc, indexHeadings: false },
] };
