// Part III: simulating (live, probes and scopes, dock tabs, Simulate, analyses, the Analysis view, diagnostics)
import { fig, pair, tbl, k, act, note, tip, caution, steps, bullets, example, fields, ref, code, callout, pins, pin, m } from '../lib.mjs';

// ------------------------------------------------------------------ live
const live = () => `
<p>The live simulation starts when a circuit opens and runs while you edit. The status bar says <b>running</b> or <b>paused</b>. Every frame it solves the circuit's equations for the next stretch of circuit time and redraws the colours, dots and readings.</p>
${fig('live-run', 'An active high-pass filter running. Wire colour is voltage, the dots are current, the scope shows the input and output.')}
<h3>Run, pause, step and reset</h3>
${tbl(['Control', 'Key', 'What it does'], [
  ['Run / Pause', k('Ctrl+R'), 'Starts or pauses the live simulation (the browser viewer keeps Space for this). Holding Space and dragging pans.'],
  ['Step', k('.'), 'Advances by one timestep. Pause first to see one step at a time.'],
  ['Reset', k('Ctrl+Shift+Backspace'), 'Restarts at t = 0 from the circuit\'s start state (below), with counters cleared.'],
  ['Sim time', 'toolbar', 'The simulated time since the last reset, four digits with a prefix.'],
])}
<p><b>An empty schematic has nothing to run</b> (from 1.0.0). With no part on the sheet, Run, Simulate, ${k('F5')}, ${k('Ctrl+R')}, the Analysis view’s Run buttons and the run commands of the menus are off, and a key or the palette says why: <i>The schematic is empty. Place a part first, then run it.</i> The first part you place turns them on and the live view starts.</p>
${fig('empty-toolbar', 'The toolbar of an empty schematic: Run, step and Simulate are greyed out until a part is placed.')}
<h3>Start at rest or from the operating point</h3>
<p>The live simulation can start in two ways. <b>At rest</b> (power-on): every node at 0 V, capacitors empty, inductors without current. A first RC filter then visibly charges. <b>From the operating point</b>: the circuit starts already settled, as if it had been running for a long time, the way a regulator example opens at its output voltage.</p>
${tbl(['Circuit', 'Starts'], [
  ['Made with ' + m('File', 'New') + ' (or a new tab)', 'At rest.'],
  ['An example, or a file saved before this option', 'From the operating point.'],
  ['A circuit where a capacitor or inductor has an <b>Initial voltage</b> or <b>Initial current</b>', 'From those values, as <code>ic</code> does in SPICE. Setting any initial value, even 0, makes the whole live start use initial conditions.'],
])}
<p>${m('Simulate', 'Start at rest (power-on)')} shows a tick when the open circuit starts at rest. Choose it to switch, and the simulation restarts from t = 0. The choice is saved in the circuit file. Reset (above) starts again the same way. It applies to the live simulation only: Simulate starts from the operating point unless the circuit asks for initial conditions (${ref('accurate#Settings saved in the circuit')}).</p>
<p><b>Initial voltage</b> and <b>Initial current</b> are in the part\'s full parameter list (<b>All N parameters</b> in the inspector).</p>
<h3>Timebase and speed</h3>
<p>The timebase sets how much simulated time passes per real second. A 50 Hz mains waveform is unreadable at real time on a screen, but at 10 ms per second one cycle takes two real seconds.</p>
${fields([
  ['Timebase slider', '1 to 1000 of the chosen unit, per second', 'from the circuit, else 10 ms/s', 'Drags within the chosen unit and snaps to 1, 2 and 5 near each decade. A drag past the right end rolls on into the next unit (1000 ns, then 1.1 µs and on), past the left end into the one before.'],
  ['Timebase field', 'a number, or a number with a unit', '', '<code>20</code> means 20 of the chosen unit. <code>20n</code>, <code>20 ns</code>, <code>1e-8</code> and <code>2m</code> are absolute and switch the unit. Enter applies, Esc cancels.'],
  ['Unit', 'ps, ns, µs, ms, s', '', 'A new unit lands next to the old value: a unit up starts at 1 of it, a unit down at 1000 of it.'],
  ['Range', '1 ps/s to 10 s/s', '', 'Slower than 1 ps/s or faster than 10 s/s is clamped.'],
])}
${tbl(['Key', 'Speed preset', 'Good for'], [
  [k('1'), '1/1000: 1 ms per second', 'Switching converters, PWM, oscillators in the kHz range'],
  [k('2'), '1/100: 10 ms per second', 'Mains rectifiers, audio'],
  [k('3'), '1/10: 100 ms per second', 'RC charging, slow filters'],
  [k('4'), '1x: real time', 'Thermal and battery circuits, relays, motors'],
])}
<p>The live engine also has a timestep, shown in the toolbar and status bar. It's set per circuit (1 µs for a new circuit) and kept small enough for the circuit's fastest events. When the computer can't keep up, simulated time runs slower than the timebase rather than becoming inaccurate.</p>
<p>The scope shows the last 6 real seconds, so a fast timebase puts many cycles on screen. At 12 ms/s a 13 kHz oscillator fills the window with about 900 cycles, and the scope draws them as a solid band between each trace's lowest and highest value, as an oscilloscope does. Zoom in with the wheel while it runs: like shortening an oscilloscope's time per division, a zoomed view makes the scope sample faster, and each cycle keeps its real shape at any timebase. Zoomed out, the scope keeps only a few points per screen pixel, so a fast timebase doesn't load the computer. Detail is captured only while you're zoomed in: zoom in before you pause to inspect cycles, because data recorded while zoomed out stays coarse. The part of the window older than two zoomed views is dropped and fills in again when you zoom out.</p>
<h3>Live quality</h3>
<p>The menu after the timebase unit sets what the live view may give up to keep the timebase. <b>Simulate</b> (${k('F5')}) never changes with it.</p>
${tbl(['Setting', 'What the live view does'], [
  ['<b>Exact</b> (the default, every session)', 'Runs the circuit as drawn, at its own step. When this computer cannot run it at the timebase, the view runs slower. The toolbar shows the real speed in amber, for example <i>0.16× speed</i> (hover it for the circuit time per second), and a banner over the schematic says why, with <b>Balanced</b> and <b>Fast</b> buttons. A circuit with fast sources or a short <code>sim.dt</code> can be far slower than the timebase: a 6 MHz sine needs 20 steps a cycle.'],
  ['<b>Balanced</b>', 'Keeps the timebase by raising the live step above the circuit\'s own, to at most a 200th of the timebase. Edges, ringing and MHz ripple are drawn coarser.'],
  ['<b>Fast</b>', 'As Balanced, and every sine source faster than 1000 divided by the timebase (1 MHz at 1 ms/s, 1 kHz at 1 s/s) is held at its average. Each one is named in the banner, tagged <i>Averaged in live view</i> on the schematic and listed in Diagnostics.'],
])}
${fig('live-quality', 'A buck converter at a timebase of 1 s/s in Exact: the toolbar says the real speed in amber, and the banner offers Balanced and Fast.', '', { crop: false, width: 150 })}
<p>While Balanced or Fast changes anything, the banner says <b>Reduced accuracy</b> and names what is changed, and it offers <b>Back to Exact</b>. A switching circuit whose edges set the step (PWM) can still run slower than the timebase in Fast. The banner then names the slower step too.</p>
<p><b>What the speed texts say</b> (from 1.1.0). The texts are short, and the longer explanation is in the tooltip. The toolbar reads <i>0.21× speed</i>: circuit time per real second divided by the timebase. When the view keeps up it says nothing. The banner reads, for example, <i>0.24× speed · Balanced: step 40 ns, set by switching edges</i> when the circuit's own edges hold the step and Balanced cannot go faster, or <i>Reduced accuracy · Balanced: step 50 µs (circuit 200 ns)</i> when Balanced raised the step and drew edges coarser. In Exact, when the computer is behind, it reads <i>0.21× speed · Exact</i> with the <b>Balanced</b> and <b>Fast</b> buttons. The status bar shows <b>Step</b> as the mean step really taken with the allowed maximum beside it, for example <i>39.7 ns (max 50 µs)</i>.</p>
<h3>Changing the circuit while it runs</h3>
${bullets([
  'Changing a value, by typing or with a slider, applies at once and keeps the circuit\'s state. Turn a potentiometer and watch a capacitor charge to the new level. Change a capacitor\'s value and it keeps its voltage, change an inductor\'s value and it keeps its current, and a diode\'s capacitance changes the same way. Before 0.7.0 the node voltage jumped to a different value at the edit. Simulate always starts from the beginning of the run.',
  'Adding, deleting or rewiring parts also keeps the state of the parts that stay. A relay keeps its contacts as they were.',
  'A value you set while it runs (typed or picked, not dragged) starts the live step again from first order, as a fresh run would, so the next steps are as accurate as Simulate\'s. A frequency or period you change becomes that source\'s step limit at once, and a value that rebuilds the part, such as a capacitor\'s ESR, keeps the step the timebase and Live quality set. A dragged slider keeps its step.',
  'Clicking a switch toggles it. Push buttons stay pressed while the mouse button is down.',
  'An LED glows in proportion to its current: visible from 0.5 mA, with a solid lit body, a pale core and a wide soft halo that is full size at its rated current. Relays, switches and potentiometers draw their state.',
  'Readings are cleaned of numerical noise. A voltage, current or power below a billionth of the circuit\'s own scale reads 0 in the inspector, Measurements, the scope legend and the hover card. The exact value is in the tooltip, and exported CSV and copied data keep the raw numbers.',
])}
<h3>Several circuits at once</h3>
<p>Each open circuit tab keeps its own live simulation. When you switch away, BetterSPICE parks it with its traces, scope history, logic recordings, timebase, diagnostics, and its running or paused state, and picks it up when you come back: a rectifier that was paused at 150 ms is still paused at 150 ms. BetterSPICE keeps up to four background tabs. Beyond that a tab restarts from t = 0. A circuit you open fresh always runs. While the Analysis view fills the whole window, the live view redraws about four times a second instead of sixty to save work. The engine keeps running and the scope keeps every sample.</p>
<h3>Current dots</h3>
<p>Dots move along wires and through parts in the direction of conventional current. They are display only. How they look depends on the live look (below). In the New look the dots grow with the current, from a small faint dot at 1 µA to a long bright dash at 20 A, always 28 pixels apart. Their speed is nearly even up to about 1 A (50 pixels a second at 1 µA, 107 at 1 A) and only gets clearly faster for large currents (387 at 10 A). A dot never moves so far in one frame that it seems to run backwards. In the Classic look the dots are yellow, of one size, and their speed follows the square root of the current.</p>
${tbl(['Control', 'Key', 'What it does'], [
  ['Current slider', 'toolbar', 'Dot speed from 0.01x to 100x. It snaps to 1x in the middle. Double-click for 1x.'],
  ['Faster / slower', k(']') + ' / ' + k('['), 'x1.5 or /1.5 per press, beyond the slider\'s range if needed.'],
  ['Fit', k('Shift+]') + ' or <b>Fit</b>', 'Sets the speed so the largest current in the selection, or in the whole circuit, moves about 150 pixels per second, by the speed rule of the live look in use. Select a part first to study its current.'],
  ['Reset', 'View menu', 'Back to 1x.'],
])}
<p>If Windows is set to reduce motion, the wires show fixed arrows for the current direction instead of moving dots.</p>
<h3>Energy view</h3>
<p>${k('Alt+E')}, the lightning bolt in the toolbar, or ${m('View', 'Energy view')} shows where the power of the running circuit comes from and where it goes. It is off when the app starts and it replaces the current dots while it is on. With it off, the canvas costs what it did before.</p>
${fig('energy-view', 'The energy view on the 12 V to 5 V buck: bands on the wires that carry power, the parts that give and take it, and the ledger in a corner.', '', { crop: false, width: 160 })}
${tbl(['What you see', 'What it means'], [
  ['Flow bands', 'A band lies on every wire that carries power. Its width grows with the power on a log scale (the thinnest band is a thousandth of the widest). Its dashes move from the end the power comes from to the end it goes to. The power on a wire is its voltage to ground times its current. With reduced motion set, an arrowhead replaces the moving dashes.'],
  ['Parts that give power', 'An orange outline and the words <i>gives 5.8 W</i>. A part that takes power says <i>takes</i>.'],
  ['Parts that make heat', 'An orange wash that deepens with the loss.'],
  ['Capacitors and inductors', 'A level that rises with the energy held (½CV² or ½LI²) against the part\'s own largest value of the last 30 seconds, and the words <i>holds 26 µJ</i>.'],
  ['Ledger', 'A panel with <b>Input</b> (net power of the sources and the power flags with a voltage), <b>Output</b> (the loads), <b>Losses</b> (including capacitor ESR and inductor DCR), <b>Stored change</b>, <b>Efficiency</b> and <b>Energy held</b>. <b>Residual</b> is input minus output, losses and stored change. It is zero when every pin current is accounted for, and the panel says <i>Does not balance</i> in red when it is not. Click a row to select the part.'],
], 'fields')}
${bullets([
  'The ledger stands in a corner where it covers no part, label or note. When the circuit leaves no room, it opens folded to its header, which shows the input power and the efficiency. The plus button unfolds it.',
  '<b>Average</b> is a moving average over about half a second of wall time, so a switching circuit reads steadily. <b>Instant</b> shows each frame as it is, ripple included.',
  'The load is an LED, lamp, motor, speaker or buzzer, or a resistor named RL, RLOAD or LOAD. The <b>Load</b> button on a resistor\'s row changes that for the session. A part parameter <code>load</code> set to true or false is saved with the circuit. Without a load there is no efficiency.',
  'A switching circuit can have edges faster than the engine\'s steps. The moving average then cannot split the loss between the parts. The ledger tests for this, and when a test fails the panel says <i>Not measurable at this timebase</i> with the reason and shows no losses or efficiency. A slower timebase or <b>Instant</b> still works. The flyback example is such a case.',
  'The power on a wire is relative to ground. Transformers and chokes show the power they take as stored change, because their stored energy is not modelled.',
])}
<h3>Loss model</h3>
<p>A MOSFET, an IGBT or a diode can run as an ideal switch that adds up its own losses from the figures of its datasheet (1.3.0). Use it to compare parts and frequencies in a converter without a vendor model. Select the part and set <b>Loss model</b> to Yes. The fields of the analog model give way to these, and come back when you set it to No.</p>
${tbl(['Field', 'Key', 'Unit', 'Parts', 'What to enter'], [
  ['<b>Rds(on)</b>', '<code>lm_ron</code>', 'Ω', 'MOSFET', 'On resistance at the working temperature. It holds for both current directions.'],
  ['<b>Vce(sat)</b>', '<code>lm_vce</code>', 'V', 'IGBT', 'Drop at the test current.'],
  ['<b>Forward voltage</b>, <b>Body diode Vf</b>, <b>Freewheel diode Vf</b>', '<code>lm_vf</code>', 'V', 'Diode, MOSFET, IGBT with a diode', 'Drop of the diode at the test current.'],
  ['<b>Slope resistance</b>', '<code>lm_rd</code>', 'Ω', 'IGBT, diode', 'Rise of the drop with current. Default: 2 % of the drop at the test current.'],
  ['<b>Turn-on energy</b>, <b>Turn-off energy</b>', '<code>lm_eon</code>, <code>lm_eoff</code>', 'J', 'MOSFET, IGBT', 'Energy of one turn-on and one turn-off.'],
  ['<b>Recovery energy</b>', '<code>lm_err</code>', 'J', 'All', 'Energy the diode loses when it is turned off. 0 for a Schottky diode or a GaN part.'],
  ['<b>Test current</b>, <b>Test voltage</b>', '<code>lm_itest</code>, <code>lm_vtest</code>', 'A, V', 'All', 'Where the datasheet gives the energies. Take the point nearest to your circuit.'],
], 'fields')}
<p>A field you leave alone takes the part's own <b>Rds(on)</b>, <b>Vce(sat)</b> or forward voltage when it has one. Everything else starts at the typical value of its class:</p>
${tbl(['Class', 'Drop', 'Eon', 'Eoff', 'Err', 'At'], [
  ['Power MOSFET, N', '25 mΩ, body diode 1.3 V', '29 µJ', '5.3 µJ', '2.9 µJ', '25 A, 28 V'],
  ['Power MOSFET, P', '60 mΩ, body diode 1.3 V', '15 µJ', '14 µJ', '2.4 µJ', '16 A, 28 V'],
  ['SiC MOSFET', '60 mΩ, body diode 4.8 V', '60 µJ', '20 µJ', '12 µJ', '13.2 A, 400 V'],
  ['GaN transistor', '7 mΩ, reverse 1.7 V', '1.5 µJ', '0.6 µJ', '0', '16 A, 50 V'],
  ['Small MOSFET, N', '2 Ω, body diode 0.9 V', '30 nJ', '30 nJ', '30 nJ', '0.2 A, 30 V'],
  ['Small MOSFET, P', '5 Ω, body diode 0.9 V', '20 nJ', '20 nJ', '20 nJ', '0.13 A, 30 V'],
  ['IGBT', '1.5 V, freewheel diode 1.65 V', '310 µJ', '460 µJ', '60 µJ', '20 A, 400 V'],
  ['Rectifier diode', '1 V', '', '', '200 µJ', '1 A, 400 V'],
  ['Fast diode', '1.2 V', '', '', '10 µJ', '1 A, 400 V'],
  ['Signal diode', '1 V', '', '', '0.2 nJ', '10 mA, 20 V'],
  ['Schottky diode', '0.45 V', '', '', '0', '1 A, 20 V'],
])}
<p><b>How it counts.</b> Conduction loss is voltage times current while the part conducts. Every switching event adds the energy from the datasheet, scaled with the current and the voltage it really switched: E = E<sub>test</sub> · (I / I<sub>test</sub>) · (V / V<sub>test</sub>). The switch pays for turn-on and turn-off, and the diode pays for its recovery, so one commutation is counted once. A switch that turns on into its own conducting diode costs nothing.</p>
${tbl(['Where you read it', 'What it shows'], [
  ['Live values of the part', '<b>Switch</b> On or Off, <b>Total loss</b>, <b>Conduction loss</b> and <b>Switching loss</b> in W over the last switching period, <b>Turn-on energy</b>, <b>Turn-off energy</b> and <b>Recovery energy</b> of the last event, the totals since the start, and the junction temperature when the part has a thermal resistance.'],
  ['A probe', 'Right-click the part and choose Probe a physical quantity. Signals: <code>@M1[p_loss]</code>, <code>p_cond</code>, <code>p_sw</code>, <code>e_on</code>, <code>e_off</code>, <code>e_rr</code>, <code>e_cond</code>, <code>e_sw</code> and <code>tj</code>.'],
  ['Energy view', 'A row <b>Switching loss</b>. The ideal circuit does not deliver this power, so it stands beside the balance. The heat of the part and the efficiency include it.'],
  ['Measurements', '<b>Loss</b> gives the average over a window, with limits. Pick a part, or leave it empty for the sum of all of them.'],
])}
<p>Simulate runs the circuit in the BetterSPICE engine with the losses. When a vendor model takes the run to ngspice, the part is an ideal switch without losses there, and a note says <i>Read the losses in the live view.</i> A Faust program cannot hold a loss model. A capacitor straight across the switch adds no turn-on loss, and Rds(on) does not follow the gate voltage or the temperature.</p>
${example('What costs more, conduction or switching', ['Open the example <b>Buck converter losses, 48 V to 12 V, 5 A</b> and run it.', 'Select M1 and read its live values.', 'Press ' + k('Alt+E') + ' to see the heat on the parts.', 'Halve the width and the period of VG1 for 200 kHz.'], 'At 100 kHz M1 loses 1.86 W: 1.69 W by switching and 0.17 W by conduction. D1 loses 3.12 W, nearly all of it in its 0.8 V drop. At 200 kHz the switching loss of M1 doubles to 3.4 W and its conduction loss stays the same.')}
<h3>Tolerance band</h3>
<p>${m('View', 'Tolerance band')} (also in the scope menu under Display, off by default) shades, around each scope trace, the range it takes with the parts at the ends of their tolerance: resistors 1 %, capacitors 10 % and inductors 20 % unless a part says otherwise. Extra live engines, one per corner and each in its own worker, follow every edit and the timebase and never run ahead of the trace. Every corner runs when they fit (up to 8, or 16 with <b>every corner</b>), otherwise the two extremes, and the label in the scope header says which, for example <b>Band 4 of 4 corners</b>. The corners are those <code>bspice app tolerance --mode worst</code> picks, and the trace itself does not change. The band stays off, with its reason in the label, with Balanced or Fast quality, while the MCU debugger is used, or when the machine has too few free workers or memory.</p>
${fig('tol-band-scope', 'The tolerance band on an RC charge and discharge: each trace is shaded over the range its four corners take. The label at the right of the scope header says how many corners run.')}
<h3>Heavy circuits</h3>
<p>In the desktop app a circuit with 100 parts or more runs the live view on the native engine, about 1.4x as fast as WebAssembly on a 578-part board, with the same frames bit for bit. The status bar then reads <b>Live MNA · native</b>. Smaller circuits, the browser viewer and a board with the tolerance band on stay on WebAssembly.</p>
${fig('statusbar-native', 'The status bar of an RC ladder of 151 parts: the live view runs on the native engine.')}
<h3>Live equals Simulate</h3>
<p>Set the live timebase to Simulate's step and the live view gives the same numbers as Simulate, to the last digit, on every step up to and including the stop time (the stop time is the live run's last breakpoint, as in Simulate). Both use the integration method of the Simulation setup, Gear and Backward Euler included (1.3.0). Every example is checked this way.</p>
<h3>Energy view and the scope history</h3>
<p>With the run paused, move the scope's playhead back through the history and Energy view shows that moment: its figures and colours follow the playhead, like the wires. Clear the playhead to go back to live.</p>
<h3>Drawing</h3>
<p>The schematic is drawn again only when something on it changes (a value, the view, an edit), and the current dots and wire colours draw on the graphics card where it can, with the processor as the fallback.</p>
<h3>Live look</h3>
<p>${m('View', 'Live look')} has two entries, <b>New</b> and <b>Classic</b>. New is the default, also on a copy that was updated. The look you pick here is remembered.</p>
${pair('live-look-classic', 'The Classic look: colours stretched to this circuit, yellow dots of one size.', 'live-look-new', 'The New look: one voltage scale, dots sized by current.')}
${tbl(['', 'New', 'Classic'], [
  ['Wire colour', 'One absolute scale, so the same voltage always has the same colour, in every circuit. A lighter wire always means a smaller voltage.', 'Stretched to the circuit\'s voltage range, 10 V unless the circuit file sets another.'],
  ['Positive voltage', 'Pale yellow at 1 mV, through lime, to green at 48 V. Then through teal to blue at 100 V, and deeper blue up to 1 kV, so anything past the 50 V safety mark reads at once.', 'Green, or orange with the orange and blue colours.'],
  ['Negative voltage', 'Red only: pale rose, red at -48 V, then crimson and purple at -100 V.', 'Red, or blue with the orange and blue colours.'],
  ['Near 0 V', 'Neutral grey. Noise such as a nanovolt stays grey, and the colour blends in smoothly up to 1 mV.', 'Neutral grey.'],
  ['Current dots', 'Size and brightness show the current (above).', 'Yellow, of one size.'],
  ['Colour choice', k('Ctrl+Shift+K') + ' is greyed out and says that voltage colours belong to the Classic look.', k('Ctrl+Shift+K') + ' switches between green and red and orange and blue.'],
], 'fields')}
<p>The light theme keeps the same order of colours and keeps them readable on a light background. The New look draws as fast as Classic.</p>
<h3>Voltage legend</h3>
<p>In the New look a slim bar in the bottom-right corner of the schematic shows the colour scale: +1 kV at the top, 0 V grey in the middle, -1 kV at the bottom, log in decades, labelled at 1 mV, 1 V, 48 V, 100 V and 1 kV and their negatives. Hold the pointer over a wire, pin or net label and its voltage is marked on the bar with its value. The legend moves left of the sheet overview when that is open and never takes a click. ${m('View', 'Voltage legend')} hides it, and the choice is remembered. The Classic look has no legend.</p>
<h3>Hover readouts</h3>
${tbl(['Pointer over', 'The card shows'], [
  ['A wire', 'The name and voltage of the net, and the current in that wire.'],
  ['A net label, power flag or port', 'The name and voltage of the net.'],
  ['A pin', 'The part and pin, the voltage of the pin, the current into it and the power of the part. A pin is also where a drag draws a wire.'],
  ['A part', 'V, I and P of the part, and for a part with more pins the voltage and current of each pin.'],
], 'fields')}
${fig('live-hover-wire', 'The card over a wire: its net, its voltage and the current in it. The legend marks the same voltage.', '', { crop: false })}
${fig('live-hover-pin', 'The card over a pin: the voltage of the pin, the current into it and the power of the part.', '', { crop: false })}
<p>The values are the ones the inspector shows, at its update rate (<b>Update</b> in Measurements) while the circuit runs. Paused, they are the paused moment, or the moment under the scope's playhead. The card never takes a click, and it is off while you drag, draw a wire or place a part.</p>
<h3>Voltage colours</h3>
${fig('voltage-colours', 'Orange and blue voltage colours of the Classic look: orange positive, blue negative.')}
<p>In the Classic look, wire colour goes from the zero colour at 0 V to the full positive or negative colour at the circuit's voltage range, 10 V unless the circuit file sets another. ${k('Ctrl+Shift+K')}, or ${m('View', 'Voltage colours')}, switches between the default green and red scale and the orange and blue scale. In the New look this entry is greyed out, because that look has one scale for every circuit.</p>
<h3>Halted</h3>
<p>When the engine can't continue, for example because a node has no DC path to ground, it stops. The Run button turns into a red <b>Halted</b> button, the canvas shows <b>Halted · <i>code</i></b>, and the Diagnostics tab lists the reason with the part, the net and the fix (${ref('diagnostics')}). Fix the circuit and the simulation starts again.</p>
<h3>Live MNA · JS</h3>
<p><b>What you see:</b> the status bar says <b>Live MNA · JS</b> and the live simulation runs slower than usual. <b>Cause:</b> the WebAssembly engine could not load (an <code>E_ENGINE</code> warning says why), so the live view runs on the JavaScript engine. <b>Fix:</b> none is needed, and a restart usually brings the WebAssembly engine back. From 0.8.0 the JavaScript engine runs every part type the main engine has, microcontrollers and their programs, ctrl scripts, logic packages, motors and converters included, on the same device equations. It solves the operating point when the circuit loads, finds switching edges and breakpoints, and sizes its steps by the truncation error, as the main engine does. A part that no engine can simulate is left out of the run with a <code>W_SYMBOL_ONLY</code> warning, and the rest of the circuit keeps running.</p>
<h3>How the live engine works</h3>
<p>The live engine is a circuit solver, not an animation. It writes the circuit as equations by modified nodal analysis (MNA), turns capacitors and inductors into companion models for each timestep, and solves the nonlinear parts by Newton iteration. It's compiled to WebAssembly so it keeps up with your edits.</p>
<p>It is the engine Simulate uses, and the two agree: the first live step is exactly the first step of Simulate, and at the same step the live view reproduces Simulate bit for bit. Both use the Simulation setup's integration method. The live view's gmin is always 1 pS. When the setup asks for another, the live view shows a <code>W_LIVE_SETUP</code> note.</p>
<p>A vendor subcircuit runs in Simulate. In the live view it runs on its fitted stand-in where it has one: the four UC3843 examples run live on the <code>uc384x</code> controller with a TL431 and an opto fitted to the vendor models, and are checked against the vendor models in Simulate. A vendor part with no stand-in, such as TI's averaged PWM models, has its pins open in the live view, and its message says it is accurate-only. From 1.3.0 far more kinds run live (${ref('catalogue#What runs in the live view')}), and a tag names the error of the fit (${ref('library#The Generic tag')}).</p>
<p>A vendor power inductor runs in the live view as an inductor fitted to its model. For the 1,293 Vishay inductors of the catalog (IHLP and the other families), the fit also holds the inductance against current that the vendor model gives, measured with a 100 A current ramp and stored as a <b>lisat</b> curve (0.8.1). The inductance then falls with current in the live view as it does in Simulate, so a converter that drives one into saturation shows it while you draw. For an IHLP 4.7 µH part the stored curve follows the vendor model within 0.3 % up to three times its 50 % saturation current.</p>
`;

// ------------------------------------------------------------------ probes and scopes
const scope = () => `
<p>Probes are the signals you want to watch. The scope plots them live, the analyses plot them in the Analysis view, and the report includes them. On the schematic each probe has a tag in its trace colour with its name. A <b>meter probe</b> also shows its value in the tag, all the time (10 updates a second, set with <b>Update</b> in the Measurements header, and while paused the value at the scope's playhead). Place one with the <b>Meter probe</b> tool (${k('Shift+P')}, the gauge button next to the probe in the toolbar, or Place > Meter probe), or tick <b>Show value on the schematic</b> for any probe: in the inspector when the probe is selected, or in the right-click menu of its name in the scope. Put a tag wherever you want the reading: with the probe tool, click the wire or part where the value should show, and the tag lands there. Drag any tag to move it. Away from its probe, a dashed line joins them. Double-click a tag to put it back beside its probe. Tag positions are saved with the circuit and are part of undo. Probes are saved in the circuit file, can be selected on the canvas and are part of undo.</p>
<h3>Probe tags and meter probes</h3>
${tbl(['What', 'How'], [
  ['Place a tag where you want it', 'With the probe tool, click the wire or part where the reading should show: the tag lands there. A tag is a small box in the trace colour with the probe\u2019s name, and the value when the probe shows it.'],
  ['Move a tag', 'Drag it anywhere. Away from its probe, a dashed line joins them. Tags follow the probe through moves, rotation and mirroring, and keep their place at any zoom.'],
  ['Name the probe', 'Double-click its tag. See the next section. Esc during a drag, or switching tab, cancels the drag and nothing moves.'],
  ['Put a tag back', 'Right-click the probe and choose <b>Tag back beside the probe</b>.'],
  ['Meter probe', k('Shift+P') + ', or the gauge button in the toolbar. The probe shows its live value in the tag. ' + k('P') + ' gives the plain probe again, and so does Esc.'],
  ['<b>Show value on the schematic</b>', 'A tick box in the inspector when the probe is selected, and an entry in the right-click menu of the trace name in the scope. A meter probe on a net that already has a probe turns that probe\u2019s value on.'],
  ['Colours', 'A tag and its ring use the trace colour chosen in the scope, also inside a sheet.'],
])}
<p>Tag positions and the value switch are saved with the circuit (the probe\u2019s <code>tag</code> and <code>value</code>) and are part of undo.</p>
${fig('probe-tags', 'Two meter probes: V in and V out show their live values in the tags on the wires.', '', { crop: false, width: 140 })}
<h3>Names and colours of probes</h3>
<p>A probe has a name of its own. Type it in the <b>Name</b> field of the inspector, double-click the probe’s tag on the schematic, double-click its chip in the scope or Analysis legend, or choose <b>Name…</b> in the probe’s right-click menu. Clear the field to go back to the automatic name, such as <code>V OUT</code>. A voltage and a current probe that share one tag read <code>V name</code> and <code>I name</code>. Two probes with the same name get a warning in the inspector.</p>
<p>The name shows everywhere the probe does: the schematic tag, the scope legend, the statistics table, the hover card, the CSV headers, the logic analyzer channels, every analysis (transient, AC gain and phase, DC, parameter step, FFT, tolerance and All signals), kept references, the exports and the report. In a measurement the name works as a signal. Renaming updates every view at once and does not run the analysis again.</p>
<p>Each probe keeps one colour, stored with it. Removing another probe never recolours it, and every analysis draws the probe’s traces in that colour. A parameter step draws later values of the step in a shade toward the background. Pick a colour from the swatches in the right-click menu of a trace in the scope. In <b>All signals</b>, an engine signal that a probe reads shows under the probe’s name and colour, and other names read in the scope’s words (<code>V(PWM)</code> as <code>V PWM</code>, <code>I(R1)</code> as <code>I R1</code>).</p>
${fig('probe-name', 'A probe named Filter output: the name field in the inspector, the tag on the schematic and the scope legend.')}
<h3>Adding probes</h3>
${tbl(['How', 'Probe', 'Label'], [
  ['Probe tool ' + k('P') + ', click a wire', 'The net voltage to ground, named after the net (a label, or a part pin)', '<code>V OUT</code>'],
  ['Meter probe tool ' + k('Shift+P') + ', click a wire or part', 'The same probes as the probe tool, with the live value shown in the tag on the schematic', '<code>V OUT 4.98 V</code>'],
  ['Probe tool, click near a pin', 'The voltage at that pin', '<code>V U1 pin 2</code>'],
  ['Probe tool, click the body of a two-pin part', 'The current through it', '<code>I R1</code>'],
  ['Probe tool, click the lead of a pin of a part with three or more pins (next to the pin, not on its end)', 'The current into that pin', '<code>I Q1 B</code>'],
  ['Right-click a pin of a part with three or more pins, <b>Probe this pin’s current</b>', 'The current into that pin. On a point the pin shares with another part, that part’s menu offers it as <b>Probe the current into Q1 B</b>', '<code>I Q1 B</code>'],
  ['Inspector, <b>Add to scope</b>', 'The voltage across a two-pin part, or at pin 1 of a one-pin part', '<code>V C1</code>'],
  ['Right-click a part, <b>Add probe</b>', 'The current through a two-pin part, otherwise the voltage at pin 1', '<code>I C1</code>'],
  ['Right-click a wire, <b>Add probe (scope)</b>', 'The net voltage', '<code>V net</code>'],
  ['Probe tool on a net of an isolated side', 'The voltage against that side\'s own ground (a differential probe)', '<code>V OUT (ISO2)</code>'],
  ['Probe tool, ' + act('Shift+click') + ' on an isolated side', 'The voltage against the main ground GND, even on an isolated side', '<code>V OUT (vs GND)</code>'],
  ['Split view, ' + act('Alt+click') + ' a net or part', 'A trace in the Analysis view, not a saved probe', ''],
])}
<h3>Physical quantities</h3>
<p>From 1.0.0, motors, fans, steppers, servos, solenoids, relays, thermistors, speakers and the other behavioural parts report what they physically do as signals: a motor’s speed in rpm, its shaft angle, torque and back-EMF, a relay’s armature and contact state, a thermistor’s temperature. Right-click the part, choose <b>Probe a physical quantity…</b> and pick one, or select the part and click a row of its <b>Live values</b> in the inspector.</p>
${tbl(['Where', 'What you get'], [
  ['Schematic', 'A small square at the corner of the part, with the tag and its live value outside the symbol: <code>rpm M1  2431 rpm</code>. rpm, lx, mm, h, min and W/m² have no SI prefix.'],
  ['Scope', 'A trace on its own axis in its unit, like any probe.'],
  ['Simulate', 'A trace in its own pane of the plot. In <b>All signals</b> the quantities are the <b>Q</b> signals, named <code>@M1[rpm]</code>.'],
  ['Measurements', 'Read by name: <i>max of rpm M1</i>, the rise time of the speed.'],
  ['Command line and agents', '<code>bspice tran --probes "@M1[rpm]"</code>, <code>get_waveform</code> and <code>measure</code> by name, and <code>bspice op</code> lists every readout with its unit.'],
])}
<p>The values are the part’s own readouts after every step, so nothing the engine solves changes. The circuit file keeps the probe, and a file without one opens as before.</p>
<h3>A probe for voltage, current or both</h3>
<p>Select a probe, or right-click it, and choose <b>Measures</b>: <b>Voltage</b>, <b>Current</b> or <b>Both</b>. Current is offered on a pin of a two-pin part and on a wire with exactly two part pins on it. It is the current into the part\'s first pin. On a net where several pins meet there is no single current path, so only voltage is offered and the inspector says why.</p>
${fig('probe-vi', 'A probe set to Both on the RC circuit: one trace of each in the scope, the volts in one chart and the amps in their own chart below, and the inspector with Measures, Tag and Scope.', '', { crop: false, width: 160 })}
${tbl(['Setting', 'What it does'], [
  ['Measures', 'Voltage, Current or Both.'],
  ['Tag', 'What the tag on the canvas reads: the name, the voltage, the current or both, for example <code>OUT  4.98 V  1.21 A</code>.'],
  ['Scope', 'Which scope the probe draws in, and whether it draws the voltage, the current or both.'],
])}
${fig('pin-probe', 'A probe on the base pin of a transistor, I Q1 B: the current into that pin has its own trace in the scope.', '', { crop: [280, 84, 1000, 896] })}
<p>A pin current also works in Simulate for a part with a vendor model: the desktop app puts a 0 V source in series with that pin only for the ngspice run, so the vendor model is not changed. A PSpice run has no pin currents. Neither do a built-in op-amp or transmission line in an ngspice run, because they are written as subcircuits, and a warning names the part.</p>
<p>A probe set to Both puts one trace of each on the scope. With <b>Currents: Own row</b> the amps get a row of their own in the pane. With <b>Right axis</b> they share the voltage row on a second axis at the right. The Analysis view plots the same quantities. In the file it is two ordinary probes (a voltage probe and a current probe that share a <code>pair</code>), so older builds and older files work as before. In the MCP tools the probe operation takes <code>quantity</code> with <code>"v"</code>, <code>"i"</code> or <code>"vi"</code>.</p>
<p>Labels follow one rule everywhere: the net\'s name if it has one (<code>V OUT</code>), else the part and pin (<code>V R1 pin 2</code>), the same words the hover card uses. On an isolated side the probe, the part menu\'s <b>Add probe</b> and the net menu\'s <b>Add probe (scope)</b> measure against that side\'s ground, because a voltage against a ground the side isn't connected to would show the float of the whole side. Capacitors, transformers, optocouplers, solid-state relays, relays and isolators keep their two sides apart, so they aren't joined by a probe. Probing the same pair twice finds the existing probe.</p>
<p>To remove a probe, right-click its name in the scope header and choose <b>Remove from scope</b> (or press Del while that menu is open), click the <b>×</b> that appears when you hold the pointer over the name, or click the probe on the canvas and press Del. Undo brings it back.</p>
${fig('scope', 'The Scope tab: two voltage probes, each with its live value in the header.')}
<h3>The scope</h3>
${bullets([
  'The scope keeps the most recent 6 seconds of real time. At a timebase of 10 ms/s that is 60 ms of circuit time. The axis shows the time since the run started: it starts at 0 when you press Restart, and the right end shows the time of the newest sample in brighter text.',
  'Traces of different units in one pane, such as a voltage and a current, get a row each, with a shared time axis, so both stay readable. A pane that shows both has a <b>Currents: Own row | Right axis</b> switch in its header. <b>Right axis</b> draws the currents over the voltages, with their own scale on a second axis at the right in the current\'s colour. <b>Own row</b> gives them their own row below. The choice is also in the scope menu under Display, and new panes start with the last one you made. Even a small pane shows at least three labelled values on its axis.',
  'A scope with no probes shows one line, <i>No probes yet. Select a part and press Add to scope, drag a trace name here, or</i>, and a <b>Probe tool (P)</b> button, with no axes. It still accepts a trace dragged onto it. A scope with no data yet reads 0 … window, never a negative time, and a new run resets each scope\'s own zoom.',
  'The header of each scope shows its name, a chip per trace with its colour and latest value, and buttons for adding traces (<b>+</b>), the probe tool, pop out and remove.',
  'The <b>+</b> button lists every net of the circuit (its voltage) and every two-pin part (its current), with a search box. Click an entry to add it to that scope. An entry with a ✓ is already shown, and a click removes it. Enter picks the first match.',
  'Click a trace chip to hide or show it. Right-click it for its own menu: <b>Remove from scope</b>, <b>Hide (keep recording)</b>, <b>Show value on the schematic</b>, <b>Rename…</b>, its colour, <b>Currents on a right axis</b> when the pane has both, <b>Move to pane 2</b> or <b>Move to a new pane</b>, and <b>Spectrum (FFT)</b>. Drag a chip onto another pane to move the trace there.',
  'Hold the pointer over the plot to read every trace at that instant. The readout has one digit more than the axis ticks (2.92 ms against 1 ms ticks). Drag a box to zoom, use the wheel to zoom in time, Ctrl-drag or right-drag to pan, and double-click to reset. Neighbouring ticks never read the same: an ordinary axis gains digits as you zoom in (65.501 ms, 65.502 ms), and when a label would need more than 6 significant digits or would not fit, the base is written once in the corner and the ticks show the offset from it.',
  'The header has the <b>− Digits Auto +</b> control beside the trace values. It sets how many significant digits the readouts show, from 3 to 9, and is shared with the Analysis view (' + ref('analysis-view#Axis labels and readout digits') + '). A narrow dock drops the word Digits, and a very narrow one leaves the setting to <b>Readout digits</b> in the scope menu.',
  'The dock header has <b>Zoom in</b>, <b>Zoom out</b>, <b>Cursors</b>, <b>Fit</b>, <b>Link time axes</b> (the chain button, on by default), <b>Clear history</b> (clears the history of all scopes and restarts the auto scale) and <b>Pop out the dock</b>. Zoom, cursors and fit are greyed on a tab with no data yet. When the window is narrow, the dock tabs scroll, with ‹ and › arrows on the side that has more tabs. Each tab\'s tooltip shows its key.',
  'With the run paused and the time axis zoomed in, the vertical axis <b>fits the voltages and currents in view</b>, as the Analysis plot does. The <b>Fit Y</b> button in the dock header and <b>Scale, Fit Y to the zoomed view when paused</b> in the scope menu turn this off, which keeps the axis of the whole record. The choice is remembered. While the run is going the scale works as before.',
  'The corner of a scope shows <b>Hold</b>, <b>Trig ↑</b> or <b>Trig ↓</b>, <b>Max</b> or <b>Fixed</b> while those options are on.',
])}
${fig('scope-digits', 'A paused scope at Digits 6: the control in the scope header, the trace chip and the hover readout with six digits.')}
${fig('scope-empty', 'A new circuit’s scope before any probe: one line and a Probe tool button, no axes.', '', { crop: false, width: 150 })}
<h3>Probe suggestions</h3>
<p>The empty scope of a circuit that has no probes offers up to four key nets to probe. They are chips with a live value each: an output or a labelled net, the switching node, an inductor current and the input rail. The offer sits inside the scope's empty space and is never a pop-up.</p>
${fig('scope-suggest', 'A buck converter without probes: the scope offers its output, switching node, inductor current and input rail, with live values.', '', { crop: false, width: 150 })}
${bullets([
  'Hold the pointer over a chip and its net lights up on the schematic. The chip\'s tooltip says why it was picked.',
  'Click a chip to add that probe. <b>Add these N</b> adds all of them in one undo step.',
  'The offer shows once per circuit. <b>Not now</b>, using a suggestion, or adding probes any other way hides it for good.',
  m('View', 'Suggest probes') + ' turns the offer off for every circuit. Turn it on again the same way.',
  'A scope with probes is unchanged. The offer shows on the top sheet only.',
])}
<h3>Several panes</h3>
<p>There is one way to make a pane: drag a trace chip, and a strip, <b>Drop here for a new pane</b>, shows under the last pane while you drag. Drop the trace on it and it gets a pane of its own below, on the same time axis. The strip is there only during the drag and takes no room from the panes. <b>Move to a new pane</b> in a chip's right-click menu does the same without a drag. The Analysis and Split views make panes the same way. Click a pane to make it the target: new probes go there. The <b>×</b> on a pane's header removes it, and its traces move to the pane above. Which pane each probe is on is saved in the circuit, so a file with probes on pane 3 opens with three panes. Each scope remembers its display choices (stacked, stats, scale, trigger and its edge), and Link time axes is remembered too.</p>
<p>With <b>Link time axes</b> on (the chain button in the dock header, on by default), zooming, panning or resetting any scope moves every scope to the same time window, so related signals line up. Turn it off to zoom each scope on its own. <b>Fit</b> returns every scope to the full window.</p>
<h3>Scrubbing a paused run</h3>
<p>Pause the simulation (${k('Ctrl+R')} or <b>Pause</b>) and one <b>Go to</b> bar appears below all the scopes. Its ends are the start of the run (0 s after Restart or Clear) and the time you paused. While running, the scopes show only the last screen of time. Once paused they hold the whole run, so you can scrub or zoom out back to the start.</p>
${fig('scope-scrub', 'A paused run: the Go to bar under the scopes and the orange playhead with the value of each trace.')}
${bullets([
  'The playhead starts at the end of the paused run, and Restart clears the paused window and the playhead. Type a time in the box, for example <code>65.5m</code> or <code>65.5 ms</code>, and press Enter, or drag the slider through the run.',
  'The slider follows the zoom. Zoomed out, a drag sweeps the whole run. Zoomed in, the playhead moves at the scale of the plot, so a drag of one plot width moves it one screen of time. Click the track to jump there. The shaded band on the track, the window the scopes show, can be dragged too. With the slider focused, the arrow keys step (Shift for bigger steps), Home and End go to the ends.',
  'An orange playhead marks that time on every scope, with a box listing the value of each trace there.',
  'When the scopes are zoomed in and linked, they centre on the playhead and keep their zoom, so you can step through the run in detail.',
  'The view stays on what you were looking at when you paused. Double-click a plot, or zoom out, to see the whole run.',
  'A very long run keeps all of it at a coarser spacing: once it holds 262,144 points per trace it drops every other point, so short spikes from early in the run can be thinner than they were live.',
  'Drag the playhead line on any plot to move it. The × at the end of the bar removes it. Pressing Run again removes it and the scopes follow the run again.',
])}
${example('Step through an overload', ['Open a circuit with a load step and press ' + k('Ctrl+R') + ' a little after the step.', 'Wheel-zoom one scope until the step fills the window: all scopes follow.', 'Type the step time in <b>Go to</b> and press Enter, then drag the slider a little either side.'], 'Every scope centres on the step, and the playhead boxes show the voltages and currents at each instant.')}
<h3>The scope menu</h3>
${fig('scope-menu', 'The scope menu, opened by right-clicking the plot.')}
<p>The menu has groups, and one group is open at a time: <b>Traces</b>, <b>Scale</b>, <b>Time (all scopes)</b>, <b>Trigger</b>, <b>Display</b>, <b>Panes and windows</b>, then <b>Export CSV</b>. It fits the window height and scrolls when it must.</p>
${tbl(['Group', 'Entry', 'What it does'], [
  ['Traces', 'A tick per trace', 'Shows or hides the trace.'],
  ['', '<b>Rename</b>', 'Renames the trace in place: one undo step. The probe keeps its point, scope and colour.'],
  ['', 'Colour swatches', 'One of the six trace colours, or the default (by order). Saved with the probe.'],
  ['', '<b>→ 2</b>, <b>→ 3</b> …', 'Moves the trace to that scope.'],
  ['', '<b>FFT</b>', 'Shows the spectrum of that trace in the FFT tab.'],
  ['', '<b>Remove</b>', 'Deletes the probe from the circuit.'],
  ['', '<b>Add probe to this scope</b> (P)', 'Makes this scope the target and starts the probe tool.'],
  ['Scale', 'Auto fit', 'The vertical range follows the data. It grows at once and shrinks only after the traces used less than half of it for a second, so it doesn\'t jump. Paused, it fits at once.'],
  ['', 'Max hold (grow only)', 'The range only grows.'],
  ['', 'Fix current scale', 'Freezes the range as it\'s now.'],
  ['', 'Manual min and max', 'Type a Min and a Max for each unit shown (volts, amps), for example <code>-5</code> and <code>500m</code>. A field left empty follows the auto scale on that side. Min has to be below Max, and nothing changes until it is. The same entry is in the Analysis view\'s Scale menu.'],
  ['', 'Readout digits', 'The <b>− Digits Auto +</b> control: how many significant digits the readouts of every scope and the Analysis view show, 3 to 9 or Auto (' + ref('analysis-view#Axis labels and readout digits') + ').'],
  ['Time (all scopes)', 'Faster (window ÷ 2) / Slower (window × 2)', 'Halves or doubles the time window.'],
  ['', 'Reset zoom, Clear scope history', ''],
  ['Trigger', 'Off (free running)', 'The trace scrolls.'],
  ['', 'Rising edge / Falling edge', 'Holds the newest matching edge of the source trace at a quarter of the window, at the middle of the trace\'s range, so a periodic signal stands still.'],
  ['', 'Source: <i>trace</i>', 'Click to cycle the trigger source.'],
  ['Display', 'Stack traces', 'One pane per trace instead of overlaid.'],
  ['', 'Show stats (max, min, RMS, freq, duty)', 'A table per trace with Max, Min, Avg, RMS, P-P, Freq and Duty over the visible window.'],
  ['', 'Cursors', 'Cursor lines A and B with a readout.'],
  ['', 'Hold picture', 'Freezes the picture while the simulation keeps running.'],
  ['Panes and windows', 'Move <i>trace</i> to a new pane, Remove pane N', 'Gives a trace a pane of its own, or removes a pane. A removed pane\'s traces move to a neighbour.'],
  ['', 'Pop pane N out / Put pane N back', 'Moves the pane into its own window and back. Move pane N to scope window k joins another one.'],
  ['', 'Pop all panes out / Pop out dock', 'All panes, or the whole dock, in their own window.'],
  ['Export CSV', '', 'Saves the rows in the visible window as <code>scopeN.csv</code>: a time column in run time and one column per trace with its unit.'],
])}
${fig('scope-stats', 'Show stats: maximum, minimum, average, RMS, peak to peak, frequency and duty cycle for each trace.')}
<p>Average and RMS are weighted by time. Frequency and duty cycle are measured at the middle level with hysteresis, and show a dash when the signal has no real swing.</p>
<h3>Cursors</h3>
<p>Cursors put two vertical lines on the plot, A (solid) and B (dashed), at 30 % and 70 % of the window. Drag a line to move it. The readout on the right lists the time at A and B, their difference Δ and 1/Δ in hertz, and each trace's value at A and B with the difference. The same cursors work in the scope, the Bode and FFT tabs and the Analysis view.</p>
${example('Measure a ripple and its frequency', ['Open <b>Diode circuits</b> and a bridge rectifier example.', 'Probe the output and set the timebase to 10 ms per second.', 'Right-click the scope, choose <b>Show stats</b>, then <b>Rising edge</b> in Trigger.'], 'The waveform stands still. The stats table shows P-P, the ripple, and Freq, 100 Hz for a 50 Hz full-wave bridge.')}
<h3>Bode tab</h3>
${fig('bode-dock', 'The Bode tab in the dock.')}
<p>The Bode tab shows the last AC sweep: magnitude in dB and phase in degrees against a logarithmic frequency axis, for the probes. Before any AC sweep it says <i>"No AC result yet. Set up an AC sweep (F7) to see gain and phase here."</i> Zoom and cursors work as in the scope.</p>
<h3>FFT tab</h3>
${fig('fft-dock', 'The FFT tab: the spectrum of a Wien-bridge oscillator.')}
<p>The FFT tab shows the live spectrum of one scope trace, the one chosen with <b>FFT</b> in the scope menu or the first trace. Levels are RMS values, so a 1 V peak sine reads -3.01 dBV in every window. The line under the plot gives the record length, the sample rate, the bin spacing and the resolution bandwidth.</p>
${fig('fft-readouts', 'The FFT tab with peaks, harmonics and distortion on: the strongest tones with frequency and level, the harmonics tagged, and THD, THD+N, SNR, SINAD, SFDR and ENOB.')}
${tbl(['Control', 'What it does', 'Key'], [
  ['Window', 'Hann, Hamming, Blackman, Blackman-Harris, flat top or rectangular.', k('W')],
  ['Averaging', 'Linear, exponential or max hold, with a count. ' + k('R') + ' restarts it.', k('A')],
  ['Unit', 'dBV, dBm into a load you type, V rms or V peak.', k('U')],
  ['Axis', 'Logarithmic or linear frequency.', k('L')],
  ['Peaks', 'Marks the strongest tones with frequency and level.', k('P')],
  ['Harmonics', 'Tags the fundamental and its harmonics.', k('H')],
  ['Distortion', 'THD, THD+N, SNR, SINAD, SFDR and ENOB of the strongest tone, which is found automatically.', k('D')],
  ['Freeze', 'Holds the picture.', k('Space')],
])}
<p>The keys work with the plot focused. The choices are remembered. The Analysis view\'s FFT (${ref('analyses#FFT')}) reads peak amplitude in its dBV. Use it for the spectrum of an accurate transient.</p>
<h3>Logic analyzer</h3>
${fig('logic', 'A binary counter driving LEDs, with the Logic tab open.')}
<p>${k('Alt+4')} opens the Logic tab, a digital waveform viewer that shares its time axis with the first scope (with linked scopes, with the shared window).</p>
${tbl(['Group', 'What appears'], [
  ['DEVICE OUTPUTS', 'The digital outputs of logic gates, flip-flops, counters and control blocks, named like <code>U3.q0</code>, and buses like <code>U2.d</code>.'],
  ['PROBED NETS', 'Nets you added with <b>Add to logic analyzer…</b> from a wire\'s right-click menu, labelled <code>D net</code>, read as high or low at the threshold you chose.'],
])}
${tbl(['Control', 'What it does'], [
  ['Live / Hold', 'Follows the newest sample, or holds the picture. Panning or zooming back to the live end follows the run again.'],
  ['+ / −', 'Zooms time in or out by a factor of two. The dock header has the scope\'s own zoom in, zoom out, cursors and Fit buttons on this tab.'],
  ['Fit', 'Shows the whole recording when the run is paused, and the live window while it runs. A double-click on the plot does the same.'],
  ['History bar', 'Under the plot: the run start and end times, a band for the window you are looking at, and a <b>Go to</b> box. Click the bar to jump, drag the band to scroll through the recording. It works while the run goes and while it is paused, and it sets cursor A.'],
  ['Find', 'Type a decoded value, as <code>0x41</code>, <code>65</code>, <code>b101</code>, a character or some text. ' + k('Enter') + ' goes to the next match and ' + k('Shift+Enter') + ' to the previous one. The matches are outlined and counted.'],
  ['Export', 'Saves the channel edges as a CSV file. The decoded table has its own <b>Save CSV</b>.'],
  ['Bus format', 'Hex, Dec or Bin for bus values.'],
  ['Trigger', 'Off, Normal or Single. Single waits for the next matching edge after you arm it (earlier edges don\'t count), then pauses the simulation with the window held on that edge and the trigger marker still shown.'],
  ['Signal and condition', 'The trigger signal and Rising edge, Falling edge, Any change, or Value = with a value box.'],
  ['Clear cursors', 'Removes cursors A and B.'],
  ['Mouse', 'Click sets cursor A, Shift-click cursor B (Δt and 1/Δt top right). Drag a cursor line to move it. The wheel zooms about the pointer, and a drag pans. The window cannot go before the first sample or past the live time.'],
])}
<p>Buses are drawn as segments with their value, single bits as high and low lines, and unknown states as a red band. Each signal keeps its last 8192 edges. The engine checks a net you added with <b>Add to logic analyzer…</b> against its threshold on every step, so the channel catches every edge the engine computes, however long the scope’s timebase is.</p>
<p>When there are more channels than fit, the channel rows scroll. Turn the wheel over the channel names (over the plot the wheel still zooms in time), drag the bar at the right edge or click its track, or press the up and down arrows or Page Up and Page Down. The decoder lanes and the time axis stay where they are.</p>
<h3>Decoders</h3>
${fig('logic-decoders', 'The Logic tab on the two-MCU CAN example: the CAN decoder lane under the channels, and the decoded table with the start of frame, the identifier and the length.')}
<p>The <b>Decoders</b> button adds a UART, I2C, SPI, CAN, 1-Wire, PWM or Manchester decoder. Pick its channels (a guess is made from the names) and its settings. Decoded frames are drawn over the waveforms in their own lane, and <b>Table</b> lists them with the time, kind and value. Click a row to put the cursors on that frame. Errors are marked in red. The decoders are saved in the circuit, so an example or a shared file opens with its decoded lanes. Save keeps them and Undo takes a change back. The channel names, colours and buses belong to the session.</p>
${tbl(['Decoder', 'What it reads'], [
  ['UART', 'Bytes, also as text. Framing and parity errors and a short byte are marked. The baud rate can be Auto.'],
  ['I2C', 'The 7-bit address, read or write, data, ACK or NACK, start, repeated start and stop. An acknowledge cut off by the end of a recording does not end before it starts. A control block’s own outputs show only what the master drives: to see the slave’s ACK add the net itself.'],
  ['SPI', 'Modes 0 to 3, with an optional chip select. A clock paused in the middle of a word is marked.'],
  ['CAN', 'One logic-level line, dominant low: a controller’s RX (the bus as it reads it) or TX. It finds the start of frame on an idle bus, takes out the stuff bits and reads standard (11-bit) and extended (29-bit) identifiers, remote frames, the length, the data bytes and the CRC, which it checks. The ACK slot reads ACK when a receiver drove it, so decode RX to see it: TX shows NACK there, because the sender leaves the slot recessive. Errors are stuff error, CRC error and form error. Bit rate Auto finds the rate from the shortest pulse. Try <code>mcu-can-two-nodes</code>.'],
  ['1-Wire', 'The one data line. A low of 480 µs or more is a reset, a low that a device starts up to 300 µs later is its presence pulse (or <i>No presence</i> when none comes), and each time slot is a bit: a low shorter than 15 µs is a 1, a longer one a 0, eight of them a byte, least significant bit first. <b>overdrive</b> uses the faster timing. Try <code>one-wire-reset-presence-pulse</code>.'],
  ['PWM', 'The duty and the frequency of every period of a pulse train, from one rising edge to the next (the falling edge with <b>active low</b>).'],
  ['Manchester', 'A line with a transition in the middle of every bit. A rising one is a 1 in the IEEE 802.3 convention and a falling one in the G. E. Thomas convention (pick which). It shows the bits on one lane and words of the length you set on another, and marks a missing mid-bit transition as a violation. The bit rate on Auto comes from the shortest pulse, which is half a bit. Set it when every bit alternates, because then all pulses are a whole bit long. Try <code>manchester-encoder-xor</code>.'],
])}
<p>Other controls of the tab: <b>Channels</b> renames a channel, picks its colour or hides it, and several 1-bit channels ticked together make a bus with <b>Group</b>, read in hex, decimal, binary or ASCII. <b>Measure</b> gives the period, frequency, high and low widths and duty of a channel over the window or between the cursors. The trigger takes a value or a pattern such as <code>5</code>, <code>0x1F</code> or <code>b10x1</code>, where <code>x</code> is a bit that does not matter. With the plot focused: <b>+</b> and <b>-</b> zoom, the left and right arrows pan, the up and down arrows scroll the channels, <b>L</b> live or hold, <b>C</b> clears the cursors, <b>T</b> the table, <b>H</b> channels, <b>D</b> decoders, <b>M</b> measure and <b>F</b> the next format.</p><p>The window always shows the recording. Zooming the running scope keeps the Logic tab live with the scope's time span. It only holds when the scope is paused or zoomed into the past. A held window that has drifted outside the recording (after a long run, a Restart or a scope zoom) goes back to Live by itself. While you haven't set a zoom of your own, the time span widens until the busiest signal shows a few edges, so a slow signal is never an empty lane. Switching to another document tab starts the Logic tab live for that circuit.</p>
${example('Trigger on a counter', ['Open <b>Counters and registers</b> and a binary counter example.', 'Press ' + k('Alt+4') + '. Set Trigger to <b>Normal</b>, the signal to the most significant bit and the condition to <b>Rising edge</b>.'], 'The picture locks on each rollover of the top bit. Click and Shift-click two edges to read their spacing.')}
<h3>Console</h3>
<p>The Console tab shows the lines that programmable control blocks print with <code>log()</code> and that microcontrollers print with <code>print</code>, and their script errors: the clock time, the simulated time, the part and the message. Error lines are red and counted on the tab. Click a line to select the part. It keeps the last 5000 lines, from every circuit you opened in the session. ${m('Tools', 'Clear console')} empties it (greyed when it's empty, and the message offers Undo). ${ref('ctrl')} and ${ref('mcu')} describe the scripting.</p>
${fig('console-filter', 'The Console with its level chips, channel chips and search box.')}
<p>Chips filter the lines by level (information, warnings, errors) and by channel (Log, MCU, Serial). The search box takes words that must all appear, <code>"a phrase"</code>, <code>-word</code> to leave lines out and <code>part:U1</code> for one part. ${k('Ctrl+F')} or ${k('/')} focuses it and ${k('Esc')} clears it. Identical lines in a row fold into one line with a count (<b>Group repeats</b>). <b>Copy</b> (${k('Ctrl+Shift+C')}) and <b>Save</b> write the lines shown as text, ${k('Ctrl+L')} clears with Undo, and <b>Follow</b> (or ${k('End')}) keeps the newest line in view. Scrolling up pauses it.</p>
<h4>The input bar for a USB-UART bridge</h4>
<p>When the circuit has a USB-UART bridge (a <code>chip</code> of variant <code>usb_uart</code>, ${ref('dev-iface#Chips and displays')}), the Console gets an input bar under the lines. The bridge is the Console's other end: what the microcontroller sends to it shows as lines, tagged with the bridge's designator, and what you type goes out on the bridge's TXD pin to the microcontroller's RX.</p>
${fig('console-send', 'The Console with a USB-UART bridge: the MCU\’s line from UB, and below the input bar with the text sent, echoed with an arrow.')}
${tbl(['Part of the bar', 'What it does'], [
  ['Name of the bridge', 'The bridge that sends. With more than one bridge in the circuit, it is a list: pick the one to send through.'],
  ['Text box', 'Type text and press Enter, or click <b>Send</b>. The bridge adds the ending set in its <b>Console line ending</b> field (<code>lf</code> by default, or <code>cr</code>, <code>crlf</code>, <code>none</code>) and sends the bytes as 8N1 at its baud rate.'],
  ['<code>→ text</code> line', 'Each text you send is echoed in the Console with an arrow, so the log shows both directions.'],
], 'fields')}
<p>Text goes out only once the live simulation has started (press Play first, otherwise an error line follows the arrow line), and the bridge must be powered (VCC above 2.5 V). A line that reaches the bridge with the wrong baud rate arrives garbled and raises <code>W_UART</code> (${ref('diagnostics')}).</p>
<h3>Activity</h3>
<p>The Activity tab (${k('Alt+7')}) lists every edit and run, by you or by an AI agent: the time, the author (<b>you</b>, or the agent's name in violet), what happened and the parts. It includes undo and redo, opening, importing and exporting, runs such as <i>"Ran transient in 42 ms"</i>, reloads from disk and take-overs. Click a row to highlight its parts and zoom to them. It keeps the last 2000 entries. ${m('Tools', 'Clear activity log')} (${k('Ctrl+Alt+L')}) empties it.</p>

`;

// ------------------------------------------------------------------ Simulate and its engines
const accurate = () => `
<p class="lead">Simulate runs a transient from t = 0 to the stop time in the toolbar and plots your probes in the Analysis view. BetterSPICE picks the engine, so you never choose one.</p>
<h3>Running Simulate</h3>
${steps([
  'Set <b>Simulate for</b> (the stop time, default 200 ms) and <b>max step</b> (the largest timestep, <b>Auto</b> unless you type one) in the toolbar.',
  'Place probes on the signals you want to see.',
  'Press ' + k('F5') + ' or click <b>Simulate</b>. From the Schematic view the window splits so the schematic stays visible. In Split and Analysis it stays as it is.',
  'While it runs, the Simulate button shows the percentage, the seconds so far and Cancel, and the Analysis view a progress bar. Click either to cancel.',
  'When it finishes, the plot shows your probes. In Split, hold ' + k('Alt') + ' and click a net or a part on the schematic to add more traces.',
])}
${fig('simulate-f5', 'Simulate: the result in Split view.')}
<h3>Which engine runs</h3>
${tbl(['The circuit contains', 'Desktop app', 'Browser'], [
  ['Only built-in parts and discrete vendor models (diodes, BJTs, MOSFETs, JFETs)', 'The BetterSPICE engine', 'The BetterSPICE engine in WebAssembly'],
  ['Vendor subcircuit models (op-amps, regulators, current-sense amplifiers, references)', 'ngspice-47 with the vendor\'s own files. The progress line says <b>in ngspice (vendor models)</b>.', 'Not available. A banner says the circuit needs the desktop app.'],
  ['Cadence-encrypted vendor models', 'PSpice for TI, hidden. The progress line says <b>in PSpice (encrypted vendor models)</b>.', 'Not available.'],
])}
<p>You never choose the engine. A circuit is sent to ngspice when it has a part with a vendor model file, and to PSpice when one of those files is Cadence-encrypted. Everything else stays in the BetterSPICE engine, which is faster. Logic parts (gates, flip-flops, latches and the counter) are written into those ngspice runs as well, so a circuit that mixes them with vendor models runs whole, and a gate or flip-flop output switches at the moment its input crosses the threshold, not up to a step later. A transient starts exactly at the operating point, also with JFETs, capacitors and inductors.</p>
<h3>What the plot shows</h3>
${bullets([
  'Your probes, named as on the schematic. A circuit without probes shows <i>"No probes: press P and click a net, or Alt+click a net/part in Split view to add a trace"</i>, not every node at once.',
  'In Split view, ' + act('Alt+click') + ' a net (voltage) or a two-pin part (current) on the schematic to add its trace. It stays until you remove it. A plain click selects and edits as usual.',
  'A run that has warnings of its own, such as <i>F1 blew at t = 1 ms</i> for a fuse, shows them in the note under the result, unless Diagnostics already lists them.',
  '<b>All signals</b> in the plot toolbar shows every node voltage and branch current the run kept, with a signal list beside the plot.',
  'Placing or deleting a probe while a result is shown updates the plot at once. It re-reads the result, or reruns when the last run took less than two seconds.',
])}
<h3>Progress, cancel and errors</h3>
${bullets([
  'A run never fails silently. A run that takes more than a moment shows its progress.',
  'Pressing ' + k('F5') + ' during a run says <i>"A simulation is already running (N s, P %). Press Cancel to stop it, then Simulate again."</i>',
  'A failed run shows a red banner, <b>Simulation failed:</b> with the reason, which stays until you press <b>Dismiss</b>.',
  'A run in the browser\'s built-in engine can\'t be cancelled halfway. The app shows a message to that effect and the run stops by itself at the stop time.',
  'Results belong to the circuit they ran on. Opening another circuit clears them, and a run in flight on a changed circuit is discarded with a message.',
  'Some vendor op-amp and current-sense models have no DC operating point at 0 V. If ngspice finds none, BetterSPICE runs the transient again from 0 V with every capacitor discharged, as at power-up. A warning tells you it did this. The run doesn\'t fail.',
  'When ngspice finds the DC point only through its transient fallback, Simulate runs Newton iteration again from that state with every node set, so a TI macromodel such as the OPA2990 lands on the point PSpice gives. Transients, DC sweeps and AC analyses start from that point.',
  'A switching circuit with no DC point, such as the UC3843 boost and SEPIC examples, never settles. The search then stops after a short power-up and the run starts from 0 V with a warning. The search never stops a run for memory: a helper run over the memory limit is skipped.',
  'The bar names the step: <i>Step 5 of 6: Simulating in ngspice</i> until the engine is done, then <i>Wrapping up</i>.',
])}
<h3>Threads</h3>
<p>${m('Simulate', 'Threads')} sets how many processor cores simulations may use: <b>Auto</b> (the default) or a fixed number. Auto uses every core but one, so the window stays responsive while a run goes on. The choice is remembered on this computer. The status bar always shows what may run side by side, for example <b>Steps and tolerance 16 threads</b>, and after a run it says what that run used: <b>Last run 1 thread (a transient goes step by step)</b>, or <b>Last run 5 threads</b> after a parameter step. Hold the pointer over it for the setting and the reason.</p>
${tbl(['Run', 'Threads it uses'], [
  ['Simulate, a transient, AC or DC sweep, an operating point', 'One for the steps, because each time step depends on the one before. A big circuit, whose device load takes more than about 9 µs a step, evaluates its parts on up to 4 threads and adds their contributions in the same order as one thread, so the result is the same to the last bit. A typical circuit stays on one thread: its step takes a few microseconds, less than it costs to hand work to another thread.'],
  ['Parameter step of a circuit without vendor models', 'One worker per value, up to the setting (Auto: all cores but two, because the live simulation keeps one).'],
  ['Parameter step of a circuit with vendor models (desktop app)', 'Its ngspice runs go side by side, up to the setting. Each extra run goes to a hidden ngspice worker process. Circuits that need PSpice still take turns.'],
  ['ngspice device models', 'BSIM3 and BSIM4 MOSFET models are evaluated on up to the setting’s threads inside ngspice. Other models run on one.'],
])}
<p>Results don't depend on the setting: a run on one thread and on many gives the same numbers, in the same order. From 0.5.0 every exp, log, power and sine of the engine comes from one correctly rounded math library, in the desktop app, the command line and the live view alike, so a circuit also gives the same numbers on Windows, Linux and macOS. Processors with AVX2 and FMA take a faster path that gives the same bits. Set Threads to <b>1</b> to keep the other cores free for something else, for example a long build.</p>
${tip('Command line.', 'Every <code>bspice</code> command takes <code>--threads auto</code> or <code>--threads N</code>, and the variable <code>BSPICE_THREADS</code> sets the same thing. <code>bspice verify</code> runs its circuits side by side and prints, for example, <i>"Simulated on 23 threads (144 circuits in 0.9 s)"</i> (' + ref('cli#Conventions') + ').')}
<h3>Auto maximum step</h3>
<p>Leave <b>max step</b> empty, or type <code>auto</code>, and Simulate picks the step from the circuit. The step is the smallest of these, rounded down to a short number such as 1, 2, 5 or 8 times a power of ten:</p>
${bullets([
  'a fiftieth of the period of each source (sine, square, pulse, function generator, or the switching frequency of a block),',
  'a fifth of a slow edge of a source: the rise or fall of a pulse, or a ramp of a piecewise-linear source. A step that ends inside a slow ramp lets a transistor switch off too fast and lift its collector above the supply. An edge so short that it would need more than 50 000 steps is left to the solver, which crosses it from corner to corner as a sharp edge,',
  'a fiftieth of the PWM period that the code of a microcontroller or control block sets (<code>pwm 25kHz</code>, <code>pwm(0, 20000.0, d)</code>), like a source,',
  'a twentieth of an RC time constant, for a capacitor and a resistor that share a net that can move,',
  'a fiftieth of an LC period, where the windings of a transformer count as inductors,',
  'a twentieth of the L/R time constant of a resistor in series with an inductor,',
  'a 25th of the period of the ring that an inductor makes with the capacitance of the diodes and transistors on its net, which the parts put there themselves (the coil of a relay with the drain capacitance of its MOSFET). The trapezoidal rule reads a ring slow by (2π/N)² / 12 for N points per period, 0.5 % at 25 points. A ring that 50 000 steps would resolve with fewer than 10 points is left alone, because a capped step reads it no better and costs time,',
  'a thousandth of the stop time.',
])}
<p>Time constants, edges and rings are estimates, so they never ask for more than 50 000 steps over the stop time. A source’s own period is what the circuit is driven at, so it goes down to a ten-millionth of the stop time. When a limit holds the step back, the reason says <i>limited to 50,000 steps over the stop time</i>, and the notice before a long run names what set an Auto step in one muted line. The Transient setup then says <i>Auto, from the circuit: 8 µs</i> with the reason, for example <i>50 points per period of V2's 100 kHz source</i>, and the toolbar field reads <b>Auto 50 µs</b>. A value you type still wins, and with one typed the setup says how to go back. Auto is not written into the circuit file, and a file that has a saved step keeps it. Every analysis uses the resolved step, and so do the pre-run estimate, the long-run notice and an AI agent's <code>run_analysis</code>.</p>
${fig('setup-auto', 'The Transient setup with the maximum timestep left empty: Auto, with the step and the reason.', '', { crop: false })}
${bullets([
  '<b>Vendor models.</b> A run that goes through ngspice counts only the limits from sources, PWM and the stop time, because ngspice chooses its own internal steps and a guessed limit made a vendor model fail that ran at 1 µs.',
  '<b>When an Auto run fails in ngspice,</b> Simulate repeats it at 2 µs in a fresh ngspice process and reports it in a note (<code>W_AUTO_STEP_FALLBACK</code>). The retry gives the same answer as typing 2 µs yourself.',
  '<b>A ring that reads slow.</b> The inductive-load flyback example rang at 38.7 kHz at the stop time divided by 1000, where the part values give 41.1 kHz. With the ring rule the step is 800 ns and the ring reads 40.95 kHz.',
])}
<p>The old fixed step of 1 µs was wrong both ways. A Colpitts oscillator read 951.6 kHz where 997 kHz is right, and a 14 Hz astable took 400 000 steps. Auto reads the Colpitts at 997.7 kHz and runs the astable in about a twentieth of the time.</p>
<h3>Start-up kick for oscillators</h3>
<p>Some oscillators sit exactly balanced in a simulation and never start, where a real one starts from noise. When a transient of a circuit with something that has gain and something that stores energy sits still, BetterSPICE repeats it with a 5 µV pulse on one input of the part with gain. If that run oscillates, the Analysis view offers it, once per circuit:</p>
${fig('kick-offer', 'The offer after a run that sat balanced: Kick it, Always kick oscillators or Not now.', '', { crop: false, width: 150 })}
${bullets([
  '<b>Kick it</b> shows the kicked run at once. Its note says <i>Started with a 5 µV kick on U1\'s input at t = 0, because the circuit sat exactly balanced.</i> Your circuit file is never changed.',
  '<b>Always kick oscillators</b> kicks every balanced oscillator from now on, and a message confirms it. It is saved on this computer, and ' + m('Simulate', 'Always kick oscillators') + ' turns it off.',
  '<b>Not now</b> hides the offer for this circuit.',
  m('Simulate', 'Simulate with a start-up kick') + ' asks for a kick directly, without waiting for an offer.',
])}
<p>A run that already starts is never changed, and a circuit where the kick dies away, such as a stable follower, shows nothing.</p>
<p>The live view does the same. When it sits still for a second in a circuit that could oscillate, and a trial run of the kicked circuit, off screen, shows that the kick starts it, a bar over the schematic offers the kick once per circuit, with the same three choices. <b>Kick it</b> puts the same 5 µV pulse, one live step long, on the input of the part with gain at the present time of the live view, and the oscillator starts. One offer serves the live view and Simulate together. A live view that moves is never kicked, and neither is a circuit driven by a pulse, a sine, a function generator or an MCU: it is not waiting for noise. The kick goes into the circuit the engine runs, never into your file.</p>
<h3>Integration method and long runs</h3>
<p>The Transient tab has an <b>Integration method</b>. <b>Trapezoidal</b> is the default and keeps the most detail. <b>Gear-2</b> is a variable-step second order method that damps ringing in stiff circuits. <b>Backward Euler</b> is first order and the most stable, and it damps real ringing too. The choice is saved in the circuit as <code>method</code>.</p>
<p><b>Trapezoidal ringing guard.</b> The trapezoidal rule does not damp a very fast mode, such as a junction capacitance across a conducting junction or a switch node that drives an inductor: the value reverses direction at every step and only the step size hides it. The engine watches every charge and flux. When one reverses three steps in a row, the next four steps use Gear-2 and the trapezoidal rule resumes, with no restart. A signal that the steps resolve never does this, and a growing oscillation, such as an oscillator starting up, is left alone. There is nothing to set. A run set to Gear or backward Euler is not watched. When the guard acted, the run carries a note, <code>W_TRAP_GEAR</code>, tagged <i>Solver ringing damped</i>, that says when it first happened, how many times and what share of the steps it took. It is a note and not a fault, and it needs nothing from you. To run Gear throughout, set the method to Gear in the setup. In the live view the note goes out once, at the first window. On an interleaved buck at a 20 ns step the guard removes a 26 mV limit cycle that the plain rule had, and the cost is a few percent more steps.</p>
<p>Before a long or data-heavy transient starts, the Analysis view says how long it will take and how much data it holds, with <b>Run</b>, <b>Keep less</b> when it holds more than 240 MB, a faster <b>Gear</b> setting that names its step, or <b>Cancel</b>. The estimate comes from the stop time, the maximum step and the measured cost of a step: the speed of this circuit's last Simulate run, else a guess from the live view, which then reads <i>Up to about</i>. <b>Run</b> keeps every signal at every step, gigabytes too, and the notice says when that needs more memory than is free now. <b>Keep less</b> keeps the probes at every step and every other signal as the lowest and highest value of short time slices. While a run goes, the bar shows the percentage and the time left. The time left is projected from the speed of the last seconds of the run (the last quarter of the run so far, at least 3 s) and follows the run. A run that slows down, as a switching circuit does once its start-up is over, says <i>at least</i>, because the end can be slower again. A run that turns out to take longer than 30 seconds shows the same figure in a notice during it, with the two buttons below.</p>
<p><b>Vendor-model runs (ngspice).</b> ngspice adds a point at every switching edge, so a switching circuit makes far more points than its stop time over its maximum step: the mains flyback example makes about 4.95 million where its setup gives 90,000. Before the first run of such a circuit the notice counts <i>at least</i> that many steps. While the run goes, from 3 % of the way on, the Analysis view says where it is heading when that is big: the points, the result size, the memory it needs and the limit, 80 % of the memory free when the run started. The points are projected from the recent progress, and said as <i>at least</i> while each part of the run makes more points than the part before. <b>Stop and keep less</b> stops it and runs it again with only the probed signals, each at every step. <b>Keep going</b> lets it run. A run heading over the limit stops by itself with <code>E_MEMORY</code> and keeps nothing, in a box with the ways out: a shorter stop time, a larger maximum step, or <b>Keep less and run again</b>. The next run of the circuit counts with the points the last one made, so its notice gives the real size. Keep less in ngspice keeps only the probed signals, so a circuit with no probe is told to add one first. Nothing is thinned unless you choose Keep less.</p>
${fig('run-memory', 'The mains flyback example in ngspice with a 3 GB limit: the warning (heading for about 3.3 million points of 70 signals, 1.9 GB of results and 5.6 GB of memory) with Stop and keep less and Keep going, the time notice that follows the run, and the run so far.', '', { crop: [280, 84, 1000, 890] })}
<p><b>The run so far.</b> While a long Simulate transient goes in the desktop app, the Analysis view draws the waveform so far, about once a second, with an <b>In progress</b> chip that gives the time reached out of the stop time. The picture is thinned to short slices that keep the lowest and highest value, so a spike still shows. Export CSV and PNG wait, and the full result replaces it when the run ends.</p>
<p>When the estimate passes 30 seconds, the notice gives a faster choice: Gear-2 with a maximum step four times larger. It takes up to four times fewer steps where the maximum step sets them, but a switching circuit takes most of its steps at its edges, and those stay, so the notice promises no time. It also states the two drawbacks of that choice.</p>
${fig('long-run-notice', 'The long-run notice on a 20 s run at a 100 ns step: the estimate, the faster choice with its two drawbacks, and the two buttons.')}
${bullets([
  '<b>Switch to Gear and 400 ns</b> (the button names the new step) writes the setup, confirms it in a message, cancels the run and runs again.',
  '<b>Keep trapezoidal</b> changes nothing, and the next long run shows the notice again.',
  'Nothing switches without the click.',
])}
<h3>Convergence doctor</h3>
<p>When a run stops because the solver did not converge (<code>E_NEWTON</code>, <code>E_SINGULAR</code> or <code>E_TIMESTEP</code>), the engine tries again by itself and stops at the first setting that works. The order is a slower, finer DC solve with more Newton iterations, a larger gmin (1 nS, then 100 nS), Gear-2 integration, a maximum step ten times smaller, the last two together with gmin, an operating point found by a short transient from rest, and a DC solve that goes on after a singular matrix. For an operating point the first three and the last two apply. The result is the run that worked, and a <code>W_CONVERGENCE_AIDS</code> row says in plain words which setting worked, names the part at fault where it can, and gives a sentence on how to fix it (a switch that flips in no voltage range, a source edge of zero time, an ideal source on a gate).</p>
${bullets([
  'When the setting can be saved, the row has a <b>Fix convergence</b> button. It writes the method, the maximum step or gmin into the Simulate setup as one undo step.',
  'A run that converges the first time is never touched and takes the same steps as before.',
  'In the live view the same ladder runs on a step that fails, and the settings it found stay on until you reset.',
  'For vendor models Simulate has its own retry with ngspice\'s aids, reported with the same code.',
  'An agent reads the row with <code>get_diags</code>. It carries <code>apply</code>, for example <code>{"method": "gear", "maxStep": 2e-7}</code>, which can be written to <code>sim.simulate</code>.',
])}
<h3>Ratings and stress warnings</h3>
<p>A part that carries a rating and runs over it gets a warning, a red pulse on the canvas and a row in the Diagnostics tab, with no need to open the inspector. The codes are <code>W_OVER_POWER</code>, <code>W_OVER_VOLTAGE</code> and <code>W_OVER_CURRENT</code>. <code>W_DIODE_ACROSS_SOURCE</code> needs no rating: a diode or LED across both pins of a DC source, carrying more than 5 A (1 A for an LED), has nothing to limit its current. A part with no rating is never warned about. In a transient the power is the average over 1 % of the run and voltage and current are peaks. The live view keeps a warning for 2.5 s after the last frame that went over, so a pulsed load does not flicker. ${ref('diagnostics')} lists the codes.</p>
<h3>Settings saved in the circuit</h3>
<p>A circuit file can carry the Simulate settings it needs in <code>sim.simulate</code>. The Transient tab opens with them, and Simulate applies them:</p>
${tbl(['Key', 'Example', 'What it does'], [
  ['<code>stop</code>, <code>maxStep</code>', '<code>0.075</code>, <code>1e-6</code>', 'The stop time and largest timestep, as in the toolbar.'],
  ['<code>method</code>', '<code>"gear"</code>', 'The integration method: <code>trap</code>, <code>gear</code> or <code>be</code>.'],
  ['<code>uic</code>', '<code>true</code>', 'Start from initial conditions (a power-up from 0 V). A circuit that sets it always starts this way, even when the Transient tab says no.'],
  ['<code>options</code>', '<code>"rshunt=1e10 abstol=1e-9"</code>', 'ngspice options the circuit needs, added as an <code>.options</code> line. Only <i>name=value</i> words pass, so a file can\'t add other commands to the run.'],
])}
<p>Use <code>options</code> for models that need a looser tolerance. The op-amp macromodels from TI, for example, can stall ngspice with <i>"timestep too small"</i> when their output reaches a rail, and <code>abstol=1e-9</code> cures that without changing the results.</p>
<h3>ngspice and vendor models</h3>
<p>When a part has a vendor model, Simulate writes a netlist with the vendor's own <code>.lib</code> or <code>.sub</code> file included, the pin map from the symbol to the model, and the analysis. Models written for PSpice, LTspice or HSPICE are converted to ngspice syntax first where needed. ${ref('catalogue#Dialects and conversion')} describes what is converted.</p>
${bullets([
  '<b>Several vendor libraries in one circuit.</b> Vendor macromodels reuse helper names with other contents: two TI op-amps both have a <code>VNSE_0</code> with their own noise figures. Each library gets a namespace of its own. A <code>.subckt</code>, <code>.model</code>, <code>.param</code> or <code>.func</code> that an earlier library or the circuit defines differently is renamed in that library\'s lines only, and a comment in the netlist lists the renames. A circuit with one vendor model gets the same netlist as before. <code>bspice export-spice</code> and <b>File, Export SPICE netlist</b> write the deck Simulate runs, with a <code>* left out:</code> comment where a line was left out (see the next point).',
  '<b>Only reviewed lines reach ngspice</b> (from 1.1.0). Circuit files and model files pass an allowed list: element cards, the reviewed dot cards, model types and options go through. A line that could read a file, run a shell command or start a program, such as a <code>.control</code> block, a <code>shell</code> line, an <code>.include</code> or <code>.lib</code> line inside model text, or a code model that starts programs, is left out. The run warns with how many lines were left out and why. Counter tables of <code>d_state</code> models still load from BetterSPICE\'s own state folder.',
  '<b>Library sections.</b> <code>.lib "file" SECTION</code> reads only that section of the file, as ngspice and HSPICE do.',
  '<b>LTspice OTAs and flip-flops</b> follow LTspice: the source and sink current limits (<code>Isrc</code>, <code>Isink</code>, a default <code>Iout</code> of 10 µA), <code>PowerUp</code> and <code>Ioffset</code>. In an SR or D flip-flop, reset wins over set.',
  '<b>PSpice LAPLACE blocks</b> take the coefficients each instance sets, and a leading denominator coefficient of 0 runs the lower-order transfer function, as PSpice does. ngspice has no LAPLACE source, so the conversion runs from the start.',
  '<b>PSpice voltage-controlled switches</b> keep their off resistance: a 1 TΩ ROFF stays 1 TΩ. Before 0.8.0 it ran as 17.6 MΩ, which made the clamps of TI op-amps leak.',
  '<b>Op-amp pins by name.</b> An op-amp model whose pin names give each of in+, in-, out, V+ and V- once is placed by those names, so the MAX4091 buffers as it should.',
  '<b>Panel switches.</b> Every contact of a switch goes to ngspice as a resistor at the lever position in the schematic: the on resistance when closed, the off resistance when open (1.3.0).',
  '<b>Gear from the start.</b> The mains flyback and the boost PFC examples run Gear from the start, because their trapezoidal run always rang and was run again with Gear.',
])}
${tip('Large vendor models.', 'A transient with many vendor subcircuits, for example five op-amps and fifteen current-sense amplifiers, takes about 30 seconds in ngspice. The progress bar shows how far it has got.')}
<h3>PSpice for encrypted models</h3>
<p>About 18 000 models in the catalog are encrypted by Cadence, mostly Texas Instruments parts. ngspice can't read them, but PSpice for TI can. When the circuit contains one and PSpice for TI is installed, Simulate runs the whole circuit in PSpice, hidden, and reads the result back.</p>
${tbl(['Limit', 'Why', 'What to do'], [
  ['One run at a time', 'PSpice for TI runs one simulation per Windows session.', 'Wait for a run to finish, or close your own PSpice window, before pressing Simulate.'],
  ['At most four probed signals', 'The free PSpice for TI keeps at most four traces.', 'Probe the four signals you need. The run repeats with the ones you choose. The full Cadence PSpice has no such limit (point <code>BSPICE_PSPICE</code> to it).'],
  ['Desktop only', 'PSpice is a Windows program.', 'Use the desktop app.'],
  ['Approximate live simulation', 'The live simulation uses parameters fitted in PSpice.', 'Use Simulate for numbers you rely on.'],
])}
<p>PSpice takes the first definition of a subcircuit name for every instance. When two libraries of the circuit define a subcircuit of the same name (OPAMP3A is in four encrypted TI files), the later part is called through a small wrapper library, so each part gets its own model. Library rows for these models say <i>"Cadence-encrypted, verified in PSpice"</i>. If PSpice isn't installed, the run stops with a message that names PSpice for TI and where to get it.</p>
<h3>Simulate and the live simulation</h3>
${tbl(['', 'Live simulation', 'Simulate'], [
  ['Purpose', 'Watch the circuit while you design', 'A result you can measure, for a fixed stop time'],
  ['Timestep', 'Fixed by the circuit, kept small', 'Adaptive, never above max step'],
  ['Agreement', 'The same engine: the first step is Simulate\'s, and at the same step the frames are the same bit for bit', 'The reference'],
  ['Vendor subcircuits', 'Fitted behavioural models', 'The vendor\'s own files in ngspice or PSpice'],
  ['Output', 'Colours, dots, readings, scope', 'The Analysis view: plots, cursors, CSV, PNG'],
])}
`;

// ------------------------------------------------------------------ analyses
const analyses = () => `
<p>The Analysis menu runs the classic SPICE analyses. ${k('F6')} opens <b>Simulation setup</b>, with one tab per analysis, an explanation beside every field, and a Run button. The setup is saved in the circuit file.</p>
<h3>The setup dialog</h3>
${bullets([
  'Tabs: Transient, AC sweep, DC sweep, Operating point, Parameter step, FFT, THD, Tolerance, Noise, Pole-zero and Loop gain. The last three are in the Analysis menu and have no function key.',
  'Values read from the circuit show in engineering notation (<code>1G</code>, <code>1µ</code>, <code>1.59155k</code>, up to six digits so nothing is lost on save), and the fields read them back.',
  'Number fields check what you type as you type. Text that\'s not a number turns red with <i>"Not a number. Use values like 200m, 1u, 10k, 1Meg."</i> and disables Run.',
  'The dialog puts the focus in its first field and keeps ' + k('Tab') + ' inside. ' + k('Enter') + ' anywhere runs, also from a number field. <b>Reset tab</b> restores that tab\'s defaults. <b>Close</b> (or ' + k('Esc') + ') keeps your changes without running.',
  '<b>Run</b> closes the dialog and runs, and the result shows as for every run: from the Schematic view the window splits. In Split and Analysis it stays.',
  'A new circuit fills the setup from its own parts: the AC and DC sources are real sources of the circuit, the step parameter is its first resistor, the FFT signal its first probe.',
  'Source, output node, parameter and probe fields list what the circuit has to choose from, and say when a name you typed isn\'t in it. A current source\'s DC sweep is in amperes.',
  'The source, output-node and probe fields have a <b>pick on schematic</b> button: the dialog closes, you click the source, net or probe on the canvas, and it opens again with the field filled. Esc cancels. Clicking something that doesn\'t fit says why.',
  'The settings of every tab are saved in the circuit file, as an undoable edit that marks the circuit changed, and a circuit reopens on the analysis it showed last. Running an analysis doesn\'t mark the circuit changed and isn\'t an undo step.',
])}
<p><b>The analysis keys.</b> ${k('Shift+F5')} (transient), ${k('F7')} (AC), ${k('F8')} (DC), ${k('Shift+F7')} (step) and ${k('Shift+F8')} (FFT) run that analysis with the setup saved in the circuit. The first time, when the circuit has no setup for it, the key opens the setup instead, and <b>Run</b> there saves it, so the key runs it from then on. The setup header reads <i>F7 runs it from now on · F6 opens this setup</i>. ${k('F6')} opens the setup of the current analysis at any time, and the toolbar\'s <b>.ac</b> and <b>.step</b> buttons open theirs. ${k('F9')} runs the operating point at once. ${k('F5')} runs a transient with the toolbar\'s stop time and max step.</p>
${tbl(['Analysis', 'Key', 'Result'], [
  ['Transient', k('Shift+F5') + ', or ' + k('F5') + ' to run it directly', 'Signals against time'],
  ['AC sweep', k('F7'), 'Gain and phase against frequency, with -3 dB points and margins'],
  ['DC sweep', k('F8'), 'Signals against a swept source value'],
  ['Operating point', k('F9') + ' runs it at once', 'A table of node voltages and branch currents'],
  ['Parameter step', k('Shift+F7'), 'One curve per parameter value, circuit temperature or corner of supply and temperature, overlaid'],
  ['FFT', k('Shift+F8'), 'A spectrum in dB against frequency'],
  ['THD', k('F6') + ', THD tab', 'THD and THD+N of one signal, with harmonics and a limit'],
  ['Tolerance', k('Shift+F9'), 'Monte Carlo or worst case on the part tolerances'],
  ['Noise', 'Analysis menu', 'Noise density at an output, each part’s share, and the totals'],
  ['Pole-zero', 'Analysis menu', 'Poles and zeros of a transfer function, on the s-plane and in a table'],
  ['Loop gain', 'Analysis menu', 'Bode plot of a feedback loop with the crossover, phase margin and gain margin'],
])}
<h3>Transient</h3>
${fig('setup-tran', 'Setup, Transient tab.')}
<p><i>Runs the circuit through time, like a scope capture: voltages and currents from t = 0 to the stop time.</i></p>
${fields([
  ['Stop time', 'seconds, above 0', '200m', 'How long the simulated capture is. Also the <b>Simulate for</b> field in the toolbar.'],
  ['Start saving at', 'seconds, 0 or more', '0', 'Results before this time are computed but not kept, to skip the start-up. It must be earlier than the stop time: otherwise the field says <i>"Must be earlier than the stop time…"</i> and Run is greyed.'],
  ['Maximum timestep', 'seconds, above 0, or empty or <code>auto</code>', 'Auto', 'The solver never takes a longer step. Smaller is more precise and slower. Empty means Auto: the step is chosen from the circuit (' + ref('accurate#Auto maximum step') + '). Also the <b>max step</b> field in the toolbar.'],
  ['Integration method', 'Trapezoidal (accurate), Gear-2 (damps ringing), Backward Euler (most stable)', 'Trapezoidal', 'Trapezoidal keeps the most detail. Gear-2 (second order) damps ringing in stiff circuits and allows a larger step, at some cost in accuracy. Backward Euler (first order) is the most stable and damps the most. Used by ngspice runs and by the BetterSPICE engine. Choose a damped method when the run warns <code>W_TRAP_RINGING</code> (a numerical oscillation of the trapezoidal rule, explained in the Fix chapter).'],
  ['Start from initial conditions', 'No (DC operating point), Yes (ic values)', 'No (DC operating point)', 'Yes skips the DC operating point and starts capacitors and inductors at their <code>ic</code> values. Used by ngspice runs. The BetterSPICE engine starts from <code>ic</code> values when the circuit sets them. A circuit can set this, the method and ngspice options itself (' + ref('accurate#Settings saved in the circuit') + ').'],
])}
${example('A buck converter start-up', ['Open <b>Switching converters</b>, a synchronous buck.', 'Press ' + k('Shift+F5') + '. Set Stop time <code>2m</code> and Maximum timestep <code>50n</code>. Press Enter.'], 'The output rises to its set voltage with the soft start, and the inductor current shows the ripple. Zoom into the end to read the steady ripple.')}
<h3>AC sweep</h3>
${fig('setup-ac', 'Setup, AC sweep tab.')}
<p><i>Finds the small-signal frequency response, gain and phase, around the operating point.</i> The circuit is linearised at its DC operating point, the input source gets a 1 V small-signal stimulus, and every probe is plotted relative to it.</p>
${fields([
  ['Input source', 'a source designator', 'the circuit\'s first source', 'The source that gets the 1 V stimulus. An unknown name is refused with the list of the circuit\'s sources.'],
  ['Start frequency', 'Hz', '1', 'The lowest frequency.'],
  ['Stop frequency', 'Hz', '1Meg', 'The highest frequency.'],
  ['Points per decade', 'number, at least 1', '50', 'Frequencies per decade.'],
  ['Output node', 'a net name, optional', 'empty', 'Also plot this net, written <code>VOUT</code> or <code>V(VOUT)</code>. Probes are always plotted.'],
])}
<p>The result is a Bode plot: magnitude in dB and phase in degrees. Where the gain is below −200 dB the phase isn't drawn, and when every probe sits at that floor the result says <i>"No small-signal path from V1 to … at this operating point"</i>. The phase is unwrapped, so it runs on past −180° without jumping by 360°, in the plot and in <code>bode.csv</code>. The margins strip above it shows, for the output trace, the <b>-3 dB</b> frequencies (up to two), the <b>Gain crossover</b>, the <b>Phase margin</b> (amber below 45°), the <b>Phase crossover</b> and the <b>Gain margin</b> (amber below 6 dB).</p>
${fig('analysis-ac', 'AC sweep of the active high-pass filter: gain and phase.')}
<h3>DC sweep</h3>
${fig('setup-dc', 'Setup, DC sweep tab.')}
<p><i>Slowly sweeps one source and records the steady-state result at each value.</i></p>
${fields([
  ['Swept source', 'a DC voltage or current source', 'the circuit\'s first source', 'A battery can\'t be swept. The message suggests a DC voltage or current source instead.'],
  ['Start value', 'V or A', '0', 'The first value.'],
  ['Stop value', 'V or A', 'twice the source\'s value', 'The last value. For a 300 mV source the default sweep is 0 to 600 mV.'],
  ['Increment', 'V or A', 'about 1/500 of the range', 'The step between values (1 mV for a 300 mV source).'],
])}
<p>The caption of the result carries units, for example <i>V1 0 V to 600 mV</i>.</p>
${example('A diode curve', ['Place a DC source, a 100 Ω resistor and a diode in series, and probe the current through the diode.', 'Press ' + k('F8') + '. Sweep the source from <code>0</code> to <code>2</code> in <code>5m</code> steps.'], 'The current stays near zero until about 0.6 V across the diode, then rises steeply, limited by the resistor.')}
<h3>Operating point</h3>
${fig('setup-op', 'Setup, Operating point tab.')}
<p><i>Solves the DC steady state once.</i> ${k('F9')} runs it at once without the dialog.</p>
${fields([
  ['Gmin stepping', 'Automatic, Off', 'Automatic', 'If the first attempt fails, adds tiny conductances to ground and removes them step by step.'],
  ['Source stepping', 'Automatic, Off', 'Automatic', 'If gmin stepping fails too, ramps the sources up from zero.'],
])}
<p>Off only applies to ngspice runs. The BetterSPICE engine uses both when it needs them. The result is a table: probes first, then <code>V(net)</code> for every net, then <code>I(part)</code> and, for runs in the BetterSPICE engine, <code>P(part)</code>. Nets are named as on the schematic: a label, else a part pin such as <code>V(C1 pin 2)</code>. Click a row to mark its net or part on the schematic. With more than 12 rows a filter box appears, and 300 rows show until <b>Show all</b>. <b>Copy as table</b> puts the table on the clipboard. Export CSV writes Quantity, Value and Unit.</p>
${fig('analysis-op', 'Operating point table.')}
<p><b>Show on schematic</b> above the table (or ${m('View', 'Operating point on the schematic')}) writes the result on the circuit: every net's DC voltage (ground left out) beside its net label or along one of its wires, and the current of every two-pin part that carries DC current, with a small arrow in the direction it flows through the part. A capacitor carries none and gets no label. The text is small and muted, the numbers are those of the table, and each one is placed clear of parts, labels, probe tags and the other values. When there is no room for one, it is left out: zoom in, or read it in the table. The values go away as soon as the circuit changes and come back with the next ${k('F9')}. The switch is remembered.</p>
${fig('op-on-schematic', 'An operating point shown on the schematic: the DC voltage of every net and the current of every two-pin part, with an arrow for its direction.', '', { crop: false })}
<h3>Parameter step</h3>
${fig('setup-step', 'Setup, Parameter step tab.')}
<p><i>Repeats the chosen analysis once per parameter value, circuit temperature or corner, and overlays the results.</i></p>
${fields([
  ['Step', 'A part value, Temperature, Corners: supply and temperature', 'A part value', 'What changes from run to run. The fields below change with it.'],
  ['Parameter', '<code>part.key</code>', 'the first resistor, <code>R1.r</code>', 'A part value: the value to step, written as the designator, a point and the parameter key: <code>R1.r</code>, <code>C1.c</code>, <code>V1.v</code>. The keys are in the parameter tables of the device chapters, from ' + ref('dev-passive') + ' on.'],
  ['Values', 'a comma list, at most 12', '100, 220, 470, 1k, 2.2k', 'A part value: the values to run. For parameters other than resistance the default is half, the same and double the present value.'],
  ['Supply source', 'a source of the circuit', 'the first DC source', 'Corners: the source whose voltage (or current) is the supply.'],
  ['Supply values', 'min, nominal, max', 'the source\'s value and 10 % either side', 'Corners: the supply values, for example <code>10.8, 12, 13.2</code>.'],
  ['Temperatures (°C)', 'a list, or a range <code>-40 to 125 step 25</code>', '-40, 25, 85', 'Temperature and Corners: the circuit temperatures. At most 12 runs, corners included (3 supply values times 4 temperatures).'],
  ['Analysis to repeat', 'Transient, AC sweep, DC sweep, Operating point', 'Transient', 'Which analysis, with the setup of its own tab.'],
  ['Probe to plot', 'a probe label, optional', 'every probe', 'Only this probe, for example <code>V out</code>.'],
])}
${pair('step-temp-setup', 'Parameter step set to Temperature: the list of temperatures.', 'step-corners-setup', 'Parameter step set to Corners: supply values and temperatures.', {width:80}, {width:80})}
${fig('analysis-step-corners', 'Corners over a transient: an LED circuit at supply 4.5, 5 and 5.5 V and -40 and 85 °C, one labelled curve per run.')}
<p>Each curve is named like <code>V out · R1.r = 470</code>, <code>V out · 85 °C</code> or <code>V out · VIN 10.8 V, -40 °C</code>, drawn in the probe's colour with each later run a shade lighter. The Measurements panel shows one column per run, also for an AC sweep or an operating point. The Analysis bar shows the progress as a percentage. The runs go in parallel, one per processor core up to the Threads setting. Errors name the problem, for example <i>"X has no value "key", its values: …"</i>.</p>
<p><b>Circuit temperature.</b> The last row of every setup tab is <b>Circuit temperature</b> in °C: every analysis and the live view run at it, and the live view follows a change at once. Empty means each part's own default: 27 °C for diodes and transistors, as in ngspice, and 25 °C for references, regulators and op-amp drift, as in their datasheets. At it run the full SPICE temperature equations of diodes, BJTs, MOSFETs, JFETs and IGBTs (a silicon junction at a fixed current falls about 2 mV per °C), resistors, capacitors and inductors that have <code>tc1</code> / <code>tc2</code>, op-amp offset drift <code>vos_tc</code>, reference and regulator <code>tc</code>, the ambient of thermistors and polyfuses, and the thermal noise of resistors. Vendor models in ngspice get <code>.temp</code>. A part with its own <b>Device temperature</b> keeps it. Plain R, C and L, sources and behavioural blocks do not depend on temperature. A temperature step or the corners set the circuit temperature of each run.</p>
<p>The command line does the same with <code>--temp -40,25,85</code> (or <code>"-40 to 125 step 25"</code>) and <code>--corners VIN=10.8,12,13.2</code> on <code>bspice op</code>, <code>tran</code>, <code>ac</code>, <code>dc</code> and <code>noise</code>. Agents use the <code>temp_sweep</code> tool.</p>
${pair('analysis-step', 'Parameter step over a transient: an RC charge for four resistor values.', 'analysis-step-ac', 'Parameter step over an AC sweep: a high-pass filter for four capacitor values.')}
<h3>Tolerance</h3>
${fig('setup-tol', 'Setup, Tolerance tab.')}
<p><i>Repeats an analysis many times with the part values changed inside their tolerances. It answers how much the result moves and how many builds would still meet the specification.</i></p>
<p><b>Tolerance of a part.</b> Select a part and set <b>Tolerance</b> (percent) in the inspector, and <b>Tolerance distribution</b> under All parameters. <b>Gauss</b> means the tolerance is the 3-sigma limit and a draw is cut at plus and minus 3 sigma. <b>Uniform</b> means every value inside the tolerance is equally likely. The two are saved in the circuit as <code>p.tol</code> and <code>p.tolDist</code>. In this analysis a resistor with no tolerance counts as 1 %, a capacitor as 10 % and an inductor as 20 %. Sources and batteries are exact unless they get one, and a tolerance of 0 makes any part exact. Every other analysis keeps the exact value of every part.</p>
${fields([
  ['Analysis to repeat', 'Transient, AC sweep, DC sweep or Operating point', 'Transient', 'The analysis to run again, with the settings of its own tab.'],
  ['Method', 'Monte Carlo, Worst case', 'Monte Carlo', 'Monte Carlo draws every part at random. Worst case sets every part to its low or high end.'],
  ['Runs', '1 to 20000', '200', 'The number of Monte Carlo runs.'],
  ['Seed', 'a whole number', '1', 'The same seed gives the same runs, here and in <code>bspice</code>.'],
  ['Order corners by', 'a measurement', 'the first', 'Worst case with more than 8 toleranced parts orders its corners by this measurement.'],
])}
<p>More parts than resistors, capacitors and inductors have a tolerance of their own, set in the inspector under <b>Accuracy</b>: the input offset limit of an op-amp or comparator (<code>vos_max</code>), the forward voltage spread of an LED or diode (<code>vf_tol</code>), a zener voltage (<code>bv_tol</code>), a regulator output (<code>tol</code>), a crystal frequency (<code>ppm_tol</code>), a transformer ratio (<code>ratio_tol</code>), the 555 threshold and trigger levels, NTC, PTC and RTD resistance, sensor sensitivity and offset, and the offset and gain error of an ADC or DAC. A part is varied only when it sets the value, and an old circuit gives the same runs for its resistors, capacitors and inductors. The full list is in <code>docs/DEVICES.md</code> under Tolerance analysis keys.</p>
<p>Worst case runs every corner (2 to the power of the number of parts) up to 8 parts. With more parts it first moves one part at a time, then sets the most sensitive part, the two most sensitive, and so on, all pushing the chosen measurement up and all pushing it down. That finds the extremes of a smooth response in 4 runs per part. No more than 6 runs go at the same time. The runs use the built-in engine, like a parameter step, and a circuit with vendor models runs with their fitted models.</p>
${fig('tol-ac', 'A tolerance analysis of the RC low-pass filter, 200 Monte Carlo runs: the cloud of runs behind the nominal curve, the histogram of the -3 dB frequency, the yield against the typed limits and the bars of which parts matter.')}
<p>What is judged is the circuit\'s <b>measurements</b> that fit the analysis (${ref('analysis-view#Measurements')}). A circuit with none uses the final value of its first probes, or the -3 dB frequency for an AC sweep. The result has these parts.</p>
${tbl(['Part of the result', 'What it shows'], [
  ['The cloud', 'All runs drawn over each other, with the nominal run on top.'],
  ['Spread of', 'A histogram of one measurement, marked with the nominal value and the mean, with sigma, minimum and maximum beside it.'],
  ['Yield', 'Type the lowest and highest allowed value and the share of runs inside shows at once. Limits saved in a measurement start there. A run the engine could not solve counts as a failure.'],
  ['Which parts matter', 'A bar per part with its share of the spread. For Monte Carlo it is the squared correlation of the part value with the measurement. For worst case it is the change of the measurement when the part goes from low to high.'],
  ['Table', 'Every measurement with nominal, mean, sigma, minimum, maximum and yield. <b>Export CSV</b> writes one row per run.'],
])}
${fig('tol-worst', 'The same circuit as a worst case: the 4 corners run from 1.432 kHz to 1.786 kHz, outside the limits 1.5 kHz to 1.7 kHz, so every corner fails. Read the minimum and maximum, not the mean.')}
<p>Worst case runs corners, so its mean, sigma and yield describe the corners only. Agents reach this with the <code>tolerance</code> tool.</p>
<h3>FFT</h3>
${fig('setup-fft', 'Setup, FFT tab.')}
<p><i>Turns a transient result into a spectrum.</i> The FFT first runs a transient with the Transient tab's stop time and maximum timestep, then analyses one probe.</p>
${fields([
  ['Signal', 'a probe label', 'the first probe', 'Whose waveform is analysed.'],
  ['Window', 'Hann, Blackman, Rectangular (none)', 'Hann', 'The taper against leakage. Amplitudes are corrected for the window: a 1 V sine reads 0 dBV with every window. Rect keeps exact amplitudes for signals that are periodic in the window.'],
  ['Points', '4096, 16384, 65536, 262144', '65536', 'The least number of points taken from the waveform. The FFT takes at least one per simulated sample, so nothing folds down, and past 2<sup>20</sup> points each point is the average of the waveform over its interval. More points show higher frequencies. The frequency resolution is set by the length of the data: the stop time minus <b>Use data from</b>.'],
  ['Use data from', 'seconds', 'half the transient', 'Skips the start-up. The field warns when it\'s past the end of the run. At most the first half of the run is skipped. With fewer than 16 samples left the run asks for a longer stop time.'],
])}
${fig('analysis-fft', 'FFT of a Wien-bridge oscillator.')}
${example('Distortion of an amplifier', ['Open a transistor amplifier example and probe its output.', 'Set the Transient stop time to <code>50m</code>, then press ' + k('Shift+F8') + '. Window <b>Blackman</b>, Use data from <code>10m</code>.'], 'The fundamental stands out with its harmonics below it. Their height in dB below the fundamental is the distortion.')}
<h3>THD</h3>
${fig('setup-thd', 'Setup, THD tab.')}
<p><i>Measures the distortion of one signal in whole periods.</i> The THD tab runs a transient of the settle and analysed periods and measures the signal with the engine's Fourier core. It has no window, so there is no leakage.</p>
${fields([
  ['Signal', 'a probe label', 'the first probe', 'The net to measure.'],
  ['Fundamental', 'From the source, Given', 'From the source', 'From the source takes the frequency of the circuit\'s sine source. Given takes the Frequency below. It is never guessed.'],
  ['Harmonics', '1 to 50', '9', 'THD counts the harmonics 2 up to this number.'],
  ['Settle periods', 'whole number', '5', 'Whole periods skipped before the measurement starts.'],
  ['Analysed periods', 'whole number', '20', 'Whole periods measured.'],
  ['THD+N bandwidth', 'Hz', '20k', 'THD+N counts everything from 22 Hz up to here, minus the fundamental. Empty counts the whole spectrum.'],
  ['Show', 'dB and %, dB, %', 'dB and %', 'The unit of the result.'],
  ['Highest THD', 'dB', '-40', 'The limit. Set in the result, and empty for none.'],
])}
${fig('analysis-thd', 'The THD tab: Spectrum and Harmonics views, the THD and THD+N figures and the limit.')}
<p>The result has three views. <b>Spectrum</b> shows the spectrum and the figures. <b>Harmonics</b> draws a line per harmonic at its frequency with its amplitude. <b>Sweeps</b> repeats the run over an amplitude or a frequency and plots THD against it. The result has one warning bar when its figures are not reliable, for example when the largest step is too coarse for the harmonics asked. THD and THD+N are also measurements of the circuit, so a limit can be saved with the circuit, judged in the report, and run from <code>bspice</code> and the agent tools.</p>
${example('Distortion of a clipping amplifier', ['Open an amplifier example with a sine source and probe its output.', 'Choose the <b>THD</b> tab in Simulation setup, leave Fundamental on From the source, and press <b>Run</b>.', 'Set Highest THD to <code>-40</code> and sweep the amplitude.'], 'THD rises as the output nears the supply rails. The limit shows where it passes -40 dB.')}
<h3>Noise</h3>
${fig('setup-noise', 'Setup, Noise tab.')}
${fig('analysis-noise', 'The Noise tab on a common-emitter amplifier: the density at the output, the share of each part, the totals and the table of parts.', '', { crop: [280, 84, 1000, 896] })}
<p><i>Finds the electrical noise at an output over a frequency sweep.</i> It is the analysis of ngspice’s <code>.noise</code>. Every part with noise adds its sources at the operating point.</p>
${fields([
  ['Output node', 'a net, or <code>V(OUT,REF)</code> for two nets', '', 'Whose noise is measured. The <b>pick on schematic</b> button fills it from a click.'],
  ['Input source', 'a source of the circuit', 'V1', 'The source the noise is referred to: input noise is the output noise divided by the gain from this source.'],
  ['Start frequency, Stop frequency', 'Hz', '1 and 1Meg', 'The sweep. The totals are integrated over it.'],
  ['Points per decade', 'whole number', '20', 'How many frequencies are computed per factor of ten.'],
])}
${tbl(['Part', 'Noise it adds'], [
  ['Resistor', 'Thermal noise 4kT/R.'],
  ['Diode, BJT', 'Shot noise 2qI, and flicker noise KF · I<sup>AF</sup> / f. RS, RB, RC and RE add thermal noise.'],
  ['MOSFET, JFET', 'Channel noise 4kT · (2/3) gm and flicker noise. MOSFET levels 1 to 3 follow ngspice’s NLEV (default 2).'],
  ['Built-in op-amp', 'The thermal noise of its 1 Ω pole node.'],
  ['Ideal sources, capacitors, inductors without resistance', 'None. A behavioural block with no noise model is named under the table.'],
])}
<p>Set <b>KF</b> and <b>AF</b> on a part, or in its model card, for flicker noise. A circuit with vendor models runs in ngspice in the desktop app, so the noise sources inside the vendor subcircuits count. The result shows:</p>
${bullets([
  '<b>Total output noise</b> in V rms over the sweep, and the <b>input-referred</b> total (V for a voltage source, A for a current source). Type a band in <b>Integrate from … to</b> and the totals, the table and the shading follow that band. The integration takes the density as a power law between two points, as ngspice does, so 1/f and white noise integrate exactly.',
  'The <b>density</b> in V/√Hz on log-log axes: the total and each part’s own curve. <b>Input-referred</b> switches the plot to the input. Under it, <b>Share of the noise power</b> stacks what each part adds at every frequency (the six largest, the rest as Other parts). Hold the pointer over the plot for the values at a frequency.',
  'A table of every part: its rms output noise over the band, its share of the noise power and its noise sources (thermal, rb, ib, ic, flicker). Hold the pointer over a row to mark the part on the schematic.',
])}
<p>The result was checked against ngspice-47 on a divider, an RC filter, a common-emitter amplifier, an op-amp amplifier, MOSFET and JFET stages and a diode: the densities agree to 0.005 % and the output totals to 0.003 %. ngspice’s own input-referred total holds the gain of each interval’s upper point over the whole interval, which reads up to 11 % high at 10 points per decade. BetterSPICE integrates the input-referred density itself.</p>
<h3>Pole-zero</h3>
${fig('analysis-pz', 'The Pole-zero tab on a Sallen-Key filter: poles (×) and zeros (○) on the s-plane, and the table with frequency, Q and damping.', '', { crop: [280, 84, 1000, 896] })}
<p><i>Finds the poles and zeros of the transfer function from an input source to an output node,</i> at the operating point, like ngspice’s <code>.pz</code>. A voltage source gives V(OUT)/V(V1), a current source V(OUT)/I(I1).</p>
${fields([
  ['Output node', 'a net, or <code>V(OUT,REF)</code>', '', 'The output of the transfer function.'],
  ['Input source', 'a source of the circuit', 'V1', 'The input: a voltage source gives a voltage gain, a current source a transimpedance.'],
])}
<p>The result shows the roots on the s-plane (poles as ×, zeros as ○). <b>Log axes</b> spread roots that lie decades apart and <b>Linear axes</b> show them as they are. The table lists each root in rad/s, its natural frequency in Hz, and Q and damping ζ for a complex pair. A pole in the right half plane is flagged, because the circuit is unstable. The summary gives the DC gain and the constant k in H(s) = k · Π(s − z) / Π(s − p).</p>
<p>The roots are the eigenvalues of the circuit’s small-signal matrices, each refined and checked. The result checks itself: the response rebuilt from the poles, zeros and k is compared with a direct AC solve, and the line under the table says how well they agree. ngspice’s <code>.pz</code> searches for roots one at a time and often gives up on filters and amplifiers (<i>iteration limit reached</i>). Where it finishes, BetterSPICE agrees with it to 10 significant figures. A transmission line has no finite set of poles and zeros and is refused. Pole-zero handles at most 600 unknowns, so run it on the stage that sets the response.</p>
<h3>Loop gain</h3>
${fig('setup-loop', 'Setup, Loop gain tab.')}
${fig('analysis-loop', 'The Loop gain tab on an op-amp that drives a capacitive load: the loop gain T(f) as a Bode plot, with the crossover, the phase margin and the gain margin.', '', { crop: [280, 84, 1000, 896] })}
<p><i>Measures how stable a feedback loop is:</i> an op-amp circuit, a linear regulator, a switching regulator with an averaged or vendor model. It plots the loop gain T(f), the gain a small signal picks up on one trip around the loop.</p>
${fields([
  ['Break point', 'a wire, a pin, a net or a 0 V source', '', 'Where the loop is opened. Press the pick button and click a wire of the loop, or type <code>U1.in-</code> (that pin is cut off its net, the usual choice is the inverting input of the error amplifier), a net that joins exactly two pins such as <code>FB</code>, a 0 V voltage source already in series with the loop such as <code>VINJ</code>, or <code>wire:x,y</code> (what the pick writes). A circuit with a 0 V source in series opens with it filled in.'],
  ['Start frequency, Stop frequency', 'Hz', '10 and 10Meg', 'The sweep. The stop should lie well above the crossover.'],
  ['Points per decade', 'whole number', '20', 'How many frequencies are plotted per factor of ten. The crossover and the margins are solved exactly between points, so they do not depend on it.'],
])}
${bullets([
  'The <b>crossover</b> is where |T| falls through 1 (0 dB).',
  'The <b>phase margin</b> is 180° plus the phase of T at the crossover. Below 45° the step response rings, at 0° the loop oscillates.',
  'The <b>gain margin</b> is how far |T| is below 0 dB where the phase reaches -180°, at the -180° crossing nearest 0 dB, as margin() of MATLAB and python-control takes it. There is none when the phase never gets there. A margin at or below zero means the loop is unstable at this gain.',
  'The gain at the start of the sweep, and a table of every crossing. A conditionally stable loop crosses 0 dB several times, and the margins in the header are at the highest crossing.',
])}
<p>The circuit is not changed: the break exists only during the analysis. Any point that the whole loop signal passes through gives the same loop gain, and the direction of the break does not matter, because the analysis finds it. At the break it injects a 1 V signal in series and, in a second solve, a 1 A signal into the node, and combines the two (the double injection of Middlebrook, in the form of Tian, Kolar and Middlebrook). Unlike a single voltage injection, which needs a low impedance on one side of the break and a high one on the other, this is exact for any loop, also where the parts at the break load each other. A circuit with vendor models runs both injections in ngspice in the desktop app. An op-amp with a capacitive load agrees with its loop gain worked out by hand to 3e-9 at every frequency, and on four vendor regulator examples it agrees with the AC sweep to 0.001 %. Try the example <b>Loop gain of an op-amp driving a capacitive load</b> in Op-amp circuits.</p>
<h3>Failure estimate</h3>
<p><i>Finds which single part failures break the circuit, and how likely that is.</i> The failure estimate runs the circuit as built, then once per failure mode of every part (open, short, drift), one fault at a time, and judges each run with the circuit's measurements and their limits. A fault that pushes another part over its rating destroys that part, and the circuit runs again with the damage (a cascade). It runs from the <b>Failure estimate</b> tab of Simulation setup (next to Tolerance), from the command line as <code>bspice app fmea</code>, and from an agent as the <code>fmea</code> tool. Its results are also the failure section of the report.</p>${fig('analysis-fmea', 'The Failure estimate result: one card per measurement with its chance of leaving its limits, the interval and what drives it, and the FMEA table.')}
${bullets([
  'Every row names the part, the mode, the severity (0 to 4), the change of each measurement and the parts the fault destroyed.',
  'The failure modes, shares and rates are a built-in table per part kind, an own estimate except three lists that quote a published source. A part can carry its own with <code>fm</code> and <code>fit</code>.',
  'A part with no rating is never destroyed by a cascade, so a green result on an unrated circuit is not no risk.',
  'The setup has the mission time (hours or years), the temperature, cascades on or off, the rate spread and <b>Fails at</b>, which counts a part as failed below its rating. <b>Rates and modes</b> edits the shares and rates per part type and per part. The result has an <b>Export CSV</b>.',
  'Right-click a part and choose <b>Fail this part</b> to run it open, shorted or drifted in the live view only. The part is hatched until you put it back.',
  '<b>Probability over a mission time</b>: set <code>sim.failure</code> with the mission hours, the temperature, a rate factor and a reliability structure (groups of parts in parallel or k of n). The result gives the failure probability of the system and ranks the parts by Birnbaum importance.',
])}
${example('A shunt monitor that loses its load', ['Open <b>Power management</b> and the example <code>high-side-shunt-failure-estimate</code>.', 'Run <code>bspice app fmea</code> on it, or ask an agent to run the <code>fmea</code> tool.'], 'The report lists the fuse, the shunts, the connector and the load as faults. For 87,600 hours at 55 °C the probability of failure is 0.109 %, as the hand calculation in the guide gives.')}
`;

// ------------------------------------------------------------------ the Analysis view
const analysisView = () => `
<p>The Analysis view shows the result of the analysis tab you have open, with a caption that names the run. When the window is too narrow for every tab, the strip scrolls and shows ‹ and › arrows, and the open tab is kept in view. Each tab keeps its own last result, per circuit, also across circuit tabs: an AC result is still there after you ran a DC sweep, and a result that arrives after you switched tabs goes to the tab that ran it. A tab that hasn't been run says <i>No operating point result yet</i> (or the name of its analysis) with a <b>Run</b> button. When you change parts or wires after a run, a <b>Circuit edited since this run</b> chip appears. Run again for the current circuit. The Bode dock tab shows the AC result. While a run is going, the plot area says <b>Simulating</b> with a <b>Cancel</b> button. ${k('Ctrl+2')} shows it alone, ${k('Ctrl+3')} under the schematic.</p>
${callout('analysis-ac', pins([[1, 47.5, 2.3], [2, 72.5, 2.3], [3, 32.5, 6.4], [4, 49, 10.1], [5, 33, 13.6], [6, 60, 32], [7, 60, 76]]), 'An AC sweep in the Analysis view. <b>1</b> analysis tabs, <b>2</b> Setup and Run, <b>3</b> tools, <b>4</b> margins strip, <b>5</b> legend, <b>6</b> magnitude pane, <b>7</b> phase pane.', { crop: [280, 84, 1000, 890] })}
${pair('analysis-edited', 'An AC result after a resistor was changed: the chip <b>Circuit edited since this run</b> appears.', 'analysis-notrun', 'The FFT tab of the same circuit, not run yet: it shows that and offers Run.')}
<h3>The bars</h3>
${tbl(['Bar', 'Contents'], [
  [pin(1) + ' ' + pin(2) + ' Top', 'The analysis tabs, a line such as <code>Transient · 4 002 points · 37 ms</code>, <b>Setup F6</b> and <b>Run</b>, which becomes <b>Cancel</b> during a run.'],
  ['Progress', 'While running: a bar and <i>"Step 5 of 6: Simulating in ngspice · 42 % · 6 s · about 30 s left"</i>. A vendor run that heads for a big result shows its memory warning here, with Stop and keep less and Keep going.'],
  ['Error', 'After a failure: <b>Simulation failed:</b> with the reason, and <b>Dismiss</b>.'],
  [pin(3) + ' Tools', 'Pop out, Cursors, One pane per unit, Fit, Export CSV, PNG, All signals, Remove probed traces.'],
  [pin(4) + ' Margins', 'AC results only: −3 dB points, crossovers, phase and gain margin.'],
  [pin(5) + ' Legend', 'One entry per trace. Hold the pointer over a name to light up its net or part on the schematic. The <b>− Digits Auto +</b> control at its right end sets the readout digits (' + ref('analysis-view#Axis labels and readout digits') + '). In a narrow window the toolbar row wraps instead of running under the Inspector.'],
], 'bars')}
<h3>The tools</h3>
${tbl(['Tool', 'What it does'], [
  ['Pop out / Dock back', 'Moves the Analysis view into its own window. The main window then says where it is and offers to bring it back.'],
  ['Cursors', 'Cursor lines A and B with a readout (' + ref('scope#Cursors') + ').'],
  ['One pane per unit', 'On by default: volts, amps and decibels on separate panes with a shared time axis. Off: all traces on one pane.'],
  ['Fit', 'Resets the zoom.'],
  ['Fit Y', 'On by default. Each pane\'s vertical axis fits the part of the run you have zoomed to, and follows zoom and pan. The scope\'s flags <b>Max</b>, <b>Fixed</b> and <b>Manual</b> show, and <b>Fit Y off</b> when it is off. Turn it off to keep the range of the whole run. It also sits in the plot menu under Scale, as <b>Fit Y to the zoomed view</b>, and is remembered.'],
  ['Export CSV', 'Saves the data: <code>transient.csv</code>, <code>bode.csv</code> or <code>operating-point.csv</code>. Up to 200 000 rows it saves at once. In the desktop app a longer run writes every row, in pieces of about 4 MB, so a result of millions of rows saves without filling memory. The desktop asks where to save.'],
  ['PNG', 'Saves the plot with its legend as a picture.'],
  ['All signals / Probes only', 'Works on any run. Every signal is kept at every step. Only <b>Keep less</b>, or the browser version (its engine holds at most 240 MB), keeps the signals that are no probe as the lowest and highest value of short time slices (a spike shorter than a slice still shows). Switching between All signals and Probes only never runs the analysis again. All signals opens a signal list beside the plot: a filter (several words, all must match), <b>V</b> or <b>I</b>, a click on a row to plot it or take it off, and Shift or Ctrl click to pick several. Each row shows the value at the pointer, else at the playhead, else at the end of the run. Drag rows onto a pane, or onto the strip that shows under the last pane while you drag, for a new one. <b>Delete</b> takes a trace off. With more than 16 traces the hover box lists the ten nearest the pointer, and a plot of 100 or more traces stays quick.'],
  ['Remove N probed traces', 'Removes the traces you added by clicking the schematic.'],
])}
<h3>Measurements</h3>
<p>Under the plot of a transient, DC sweep, AC sweep, operating point or parameter step, the <b>Measurements</b> panel lists named measurements with a value and, when limits are set, <b>PASS</b> or <b>FAIL</b>. It starts closed so the plot has the room; its bar still shows the count and the PASS or FAIL badge, a click on <b>Measurements</b> opens it, and <b>Add measurement</b> opens it with the editor. Measurements are saved in the circuit, evaluated after every run, shown for every value of a parameter step, and judged in every run of a tolerance analysis. <b>Export CSV</b> saves the table.</p>
${fig('meas-ac', 'A measurement of the -3 dB frequency of V out with the limits 1.5 kHz and 1.7 kHz: the value and PASS.')}
${tbl(['Measurement', 'What it reads'], [
  ['Minimum, maximum, average, RMS, peak to peak, final value', 'The window From to To, or the whole run when empty. Average and RMS are time-weighted.'],
  ['Value at', 'One time (or swept value), interpolated.'],
  ['Frequency, duty cycle', 'Rising edges through the middle level, with 10 % hysteresis.'],
  ['Rise time, fall time', 'Between the lower and upper threshold (default 10 % and 90 % of the step) on the first edge.'],
  ['Overshoot', 'Percent past the final value after a step.'],
  ['Settling time', 'From the window start until the output stays within a band (default 2 % of the step) of its final value.'],
  ['Ripple', 'Peak to peak after a start time. Set From past the start-up.'],
  ['Delay between signals', 'From the first signal crossing its middle level to the second signal crossing it.'],
  ['Efficiency', 'Average output power over average input power, in percent. Both are expressions of probe labels, for example <code>"Vout"*"Iout"</code> over <code>-"Vin"*"Iin"</code>.'],
  ['Loss', 'Average loss in W of a part with a loss model (' + ref('live#Loss model') + '). Empty: the sum of all of them. Transient only.'],
  ['Gain at, phase at', 'An AC result at one frequency.'],
  ['-3 dB frequency, unity-gain frequency', 'An AC result.'],
  ['Phase margin, gain margin', 'An AC result that is a loop gain. A loop whose low-frequency phase starts near 180 degrees is handled.'],
])}
<p>Rise, fall, overshoot and settling take the first and last value of the window as the two levels when the window holds one clean step (they differ by at least half the swing). Otherwise rise and fall use the minimum and maximum, and overshoot and settling say the window holds no single step. Start the window before the edge and end it after the output has settled. A limit on a value that cannot be measured counts as a FAIL and the row says why. Total harmonic distortion is not a measurement here. It is in the FFT.</p>
<h3>Keep as reference</h3>
<p><b>Keep as reference</b> in the Analysis toolbar keeps the transient, DC sweep or AC sweep on screen. Later runs of the same kind draw it dashed behind their own traces, and the hover readout shows the difference of each trace to it. Up to five runs are kept at once, as Ref 1 to Ref 5, each in its own colour: its traces are named <code>Ref 2 · V out</code>. Each kept run has a chip next to the button: click it to hide or show that run, and its <b>×</b> deletes it. A sixth kept run takes the place of the oldest. Opening or starting another circuit clears them. They are not saved with the circuit, and the report draws the last one shown.</p>
${fig('ref-kept', 'An RC charge after the capacitor was changed: the first run kept as the dashed reference, and the readout with the difference to it.')}
<h3>Waveform math</h3>
<p><b>Math</b> in the Transient plot toolbar (beside <b>Keep as reference</b>) works out new traces from the run's signals. The number on the button is how many math traces are drawn. Click it for the <b>Templates</b> menu: A − B, A × B (power), d/dt, Integral, FFT, Low-pass, Absolute value, RMS window, <b>Type an expression…</b> and <b>Show Math panel</b>. A template adds a row with V(OUT) filled in: change it to the signal you want. Right-click a trace and pick <b>Add math…</b> to start a row with that trace.</p>
<p>The Math panel opens under the toolbar. Each row is M1, M2 … = an expression, with its unit (V × A = W, d/dt of a voltage = V/s), a switch to hide or show it and a bin to delete it. Signals are written V(OUT) or I(RF), other rows by name (M1). A name with spaces works inside the brackets, as the list offers it: <code>V(V3 PIN 1)</code>. A probe you named answers to its own name: INP or <code>V(INP)</code> (1.3.0). Functions are suggested as you type, and a row that cannot be worked out shows why in one line under it. The <b>×</b> closes the panel and the traces stay. Click a math trace's name in the legend to open its row.</p>
<ul>
<li><code>d/dt(x)</code>: the slope, per second (the engine's derivative, correct on uneven time steps).</li>
<li><code>integ(x)</code>: the area under x from the start of the run (A·s for a current).</li>
<li><code>avg(x)</code>: the average from the start of the run.</li>
<li><code>rms(x)</code>: the RMS from the start of the run. <code>rms(x, 1m)</code> is the RMS over a sliding 1 ms window.</li>
<li><code>dB(x)</code>: 20 log10 of the magnitude. A zero reads −400 dB, and the axis leaves those points out.</li>
<li><code>xy(a, b)</code>: b against a, in a pane of its own with a on the x axis, the points joined in time order.</li>
<li><code>FFT(x)</code>: the spectrum, in a pane of its own with a frequency axis, a window list and dBV or V rms.</li>
<li>Also <code>abs</code>, <code>sqrt</code>, <code>square</code>, <code>lp(x, fc)</code> (first-order low-pass), <code>min</code>, <code>max</code>, <code>exp</code>, <code>ln</code>, <code>log10</code>, <code>pow</code>, <code>sin</code>, <code>cos</code>, + − × / and ^, and numbers with SI suffixes (5k, 1m).</li>
</ul>
<p>Each math trace gets a pane of its own. The rows are saved with the circuit and come back when it opens. A current such as I(RF) is only in the run when the part has a current probe: place one first, or the row says the run does not have it. The live scope has the same <b>Math</b> button and panel in its Scope tab, and its math traces update with the scope.</p>
<h3>Fit Y in the Analysis view</h3>
<p>With <b>Fit Y</b> on, zooming in time also rescales each pane vertically, so a small part of a large signal fills the pane. The button in the plot toolbar is lit, and a flag in the corner of the plot names the scale in use.</p>
${fig('analysis-fit-y', 'A transient zoomed in with the wheel: Fit Y has rescaled the vertical axis to the part of the run in view.', '', { crop: [280, 84, 1000, 890] })}
<h3>Notes about a result</h3>
<p>Warnings about a result, such as a node held only by leakage or a switch to Gear after ringing, are one small chip in the header of the first pane (at the end of the legend for the other analyses), for example <b>4 notes</b>. Click it to read them in a panel. Close, Esc or a click outside closes it. A note never covers the traces.</p>
${fig('analysis-notes-open', 'A transient of an op-amp relaxation oscillator with its notes open: the chip at the end of the legend opens the panel.', '', { crop: [280, 84, 1000, 560] })}
<h3>Newton predictor</h3>
<p>${m('Simulate', 'Newton predictor')} (also in Simulation setup, Transient tab, off by default) starts each time step's Newton solve from a point extrapolated from the last two steps. Measured on 92 circuits it is not faster on most of them (up to 1.55x on smooth analog circuits, 1.14x on a 578-part board) and changes results slightly: typically under 0.001 %, up to 6 % of a signal's swing near switching edges. Leave it off unless a long analog run needs it. A run made with it shows a <b>Newton predictor on</b> chip beside its trace names, the measured differences in the chip’s tooltip and in the notes. <code>bspice tran --predictor</code> does the same, and verify always runs exact.</p>
<h3>Plot drawing</h3>
<p>The Analysis plot draws its traces on the graphics card (WebGL2), up to 144 frames a second with 100 traces, from the same minimum and maximum of each pixel column as before, so the picture does not change. ${m('View', 'Plot drawing')} picks <b>Automatic</b> (the default: the graphics card where it works), <b>Graphics card</b> or <b>Processor</b>. Where the card is missing or fails, the processor draws the plot. A big run also needs about 40 % less memory on its way to the plot: its columns are sized up front, and the desktop app sends big pieces compressed when that is faster on the machine.</p>
${fig('menu-view-plot', 'View, Plot drawing: Automatic, Graphics card or Processor.', 'narrow', { crop: [610, 36, 450, 274] })}
<h3>Working with the plot</h3>
${tbl(['Action', 'How'], [
  ['Read values', 'Hold the pointer over the plot. A line follows the pointer and a box lists every trace at that point, up to 16.'],
  ['Zoom', 'Drag a box. A box taller than 12 px also zooms that pane vertically. The wheel zooms in time around the mouse. Neighbouring ticks never read the same (see below).'],
  ['Go to a time', 'The <b>Go to</b> bar below a transient plot: type a time such as <code>65.5m</code> and press Enter, or drag the slider through the run (zoomed in, it moves at the scale of the plot). An orange playhead marks the time with a box of the value of every trace there. When you\'re zoomed in, the view centres on it and keeps the zoom. Drag the playhead line to move it, and click × to remove it.'],
  ['Pan', 'Ctrl-drag, Shift-drag, right-drag or middle-drag.'],
  ['Reset', 'Double-click.'],
  ['Find a trace on the schematic', 'Hold the pointer over its name in the legend. The net or part lights up on the canvas.'],
  ['Add a trace', 'In Split view, ' + act('Alt+click') + ' a net for its voltage or a two-pin part for its current. A plain click selects and edits as in the Schematic view. If the last run kept only the probes, it reruns with the new trace and reports the rerun.'],
])}
${fig('split-crossprobe', 'Split view: a trace added by Alt+clicking a net on the schematic.')}
${fig('analysis-cursors', 'Cursors A and B on a transient, with the readout of both cursors, their difference and 1/Δ.')}
${fig('analysis-goto', 'Go to 2.5 ms: the playhead and the value of every trace at that time.')}
<h3>Axis labels and readout digits</h3>
<p>Every plot (the Analysis view, Split, pop-outs, the live scope, Bode and FFT) writes its ticks so that no two read the same. An ordinary axis looks as it always did. When a label would need more than 6 significant digits or would not fit the axis, as with a 0.2 nV ripple on 15 V, the base is written once, in bold, in the corner of the pane (<b>15.0579 V +</b>) and the ticks show the offset from it (+88 µV to +98 µV). The time axis does the same when you zoom far in: <b>86.5933 µs +</b> at the left of the labels, then +90 ps to +130 ps. dB and degree axes get more decimals, or an offset with one exponent far below one.</p>
${fig('analysis-digits', 'A 5 µV ripple on 15.058 V at Digits 6: the base 15.0579 V written once in the corner, the ticks as offsets in µV, and the trace chip and the playhead with six digits.', '', { crop: [280, 84, 1000, 890] })}
<p><b>− Digits Auto +</b> at the right end of the legend strip (also in Split and the pop-out) and in each live scope's header sets how many significant digits the readouts show, from 3 to 9:</p>
${bullets([
  '<b>−</b> and <b>+</b> step it, the mouse wheel over it steps too, and a click on the number goes back to <b>Auto</b>. Auto keeps the look of earlier versions: 4 digits in tooltips and chips, 3 in tables.',
  'One setting serves the Analysis view and every scope, so a value read in two places shows the same digits. It is remembered.',
  'It covers the hover tooltip, the playhead values, the cursor table, the trace chips, the signal list, the statistics, the operating point table and Measurements.',
  'A number keeps its trailing zeros, so a readout keeps its width while the value moves: 15.0580 V at 6 digits, where Auto reads 15.06 V.',
  'It changes only what is shown. CSV export and <b>Copy as table</b> write every digit. Time readouts already follow the zoom and keep their own digits.',
])}
<p>Traces cycle through yellow, green, orange, blue, violet and red. The vertical range fits the visible data with a small margin. A footnote lists probes the run has no signal for, for example an AC current through a part that has none.</p>
${pair('analysis-dc', 'DC sweep of a voltage divider.', 'analysis-op', 'Operating point table with its filter.')}
`;

export { live, scope, accurate, analyses, analysisView };
