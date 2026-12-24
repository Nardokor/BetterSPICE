// Part II: drawing circuits (placing and wiring, sheets and buses, the library, the inspector)
import { fig, pair, tbl, k, note, caution, steps, bullets, example, fields, params, ref, term, code, m, act, see } from '../lib.mjs';

// ------------------------------------------------------------------ drawing
const drawing = () => `
<p>Draw on the canvas, the large area in the middle of the window. Parts, wires and labels snap to a grid of 20 px at 100 % zoom. The live simulation keeps running while you draw, so a part starts working the moment its pins connect.</p>
<h3>Placing parts</h3>
${steps([
  'Press the part\'s key, click its symbol in the library, drag its tile from the library onto the canvas, or choose it from the Place menu.',
  'The part follows the pointer as a ghost, hanging from the middle of its pins, in every turn and mirror. While it does, press its own key again or ' + k('Space') + ' to rotate it 90°, and ' + k('Ctrl+E') + ' to mirror it. Another part\'s key switches the ghost to that part: ' + k('V') + ', click, ' + k('R') + ' gives a resistor. So does the key of another variant of the same part, for example ' + k('Shift+D') + ' while placing a diode gives an LED.',
  'Click to drop it. The tool stays active so you can drop another. A double-click drops one part and opens nothing. One ' + k('Esc') + ' or a right-click stops placing. The next ' + k('Esc') + ' clears the selection.',
])}
${fig('placing', 'Placing a resistor: the part follows the pointer until you click.')}
${tbl(['Key', 'Part', 'Key', 'Part'], [
  [k('R'), 'Resistor', k('Q') + ' / ' + k('Shift+Q'), 'NPN / PNP transistor'],
  [k('C'), 'Capacitor', k('M') + ' / ' + k('Shift+M'), 'N / P-channel MOSFET'],
  [k('L'), 'Inductor', k('J'), 'JFET'],
  [k('D') + ' / ' + k('Shift+D'), 'Diode / LED', k('U'), 'Op-amp'],
  [k('V'), 'DC voltage source', k('A') + ' / ' + k('Alt+A'), 'Sine / pulse source'],
  [k('I'), 'DC current source', k('B'), 'Power block (LDO, buck, boost and more)'],
  [k('K') + ' / ' + k('Shift+K'), 'Relay / latching relay', k('S'), 'Switch'],
  [k('X'), 'Subcircuit or IC box', k('G'), 'Ground'],
  [k('Shift+F'), 'Fuse', k('Y') + ' / ' + k('Shift+Y'), 'Crystal / oscillator module'],
  [k('H') + ' / ' + k('Shift+H'), 'Header / test point', k('Alt+G') + ' / ' + k('Alt+L'), 'Logic gates / 74xx packages'],
  [k('Alt+T'), 'Transformers', k('Shift+O'), 'Optocouplers'],
  [k('Z') + ' / ' + k('Shift+Z'), 'Analog / Hall sensor', k('Alt+M'), 'DC motors and fans'],
])}
<p>The keys in the last four rows come from the library's families and are only registered when the key is free and the part exists, so ${m('Help', 'Keyboard shortcuts')} shows the exact set in your version.</p>
<h3>Wires</h3>
${bullets([
  '<b>Drag from a pin.</b> Move over a pin or a wire end until the pointer becomes a crosshair and the hint says <i>"Drag to draw a wire"</i>, press and drag to another pin, and release. A press on a pin always starts a wire, even where a diagnostic marker sits.',
  '<b>Wire tool.</b> Press ' + k('W') + ', click a start point, click each corner, and the chain ends by itself when it lands on a pin, a wire end or another wire. Double-click, a right-click or ' + k('Esc') + ' also ends it.',
  '<b>Bends.</b> Each click places a two-segment orthogonal wire. Whether it goes across first or down first follows the direction you moved the mouse first.',
  '<b>The wire goes where you draw it.</b> A wire drawn with the wire tool, or dragged from a pin, is exactly the straight line or the L you chose. It does not detour and it does not tie its ends with net labels. It joins every pin, wire end and flag it touches, and it splits where it crosses a pin or a wire end. Drawing across a part shorts that part, and the part shows <code>W_PART_SHORTED</code>. A wire that joins two named nets into one reports <code>W_NETS_JOINED</code>.',
  '<b>Junctions.</b> A wire that ends on the middle of another wire connects to it, and a dot is drawn where three or more wires meet. Wires that only cross don\'t connect.',
  '<b>Stretching.</b> Moving a part drags its wires with it, each wire staying on its own net. This is the one place where a wire still routes around other pins: where every route is blocked, the two ends get a pair of net labels with the net\'s name instead of a wire through a pin. Dragging the end of an existing wire does the same. Drag a free wire end, or the end of a selected wire, to lengthen or shorten it.',
  '<b>Hitting a wire.</b> A wire can be clicked within a quarter grid of it, more at high zoom. The wire under the pointer is marked.',
  '<b>Open pins.</b> A pin with nothing on it gets a small open dot 1.5 s after your last edit, so it doesn\'t flicker while you draw. Hold the pointer over it for the message.',
])}
${example('Wire a voltage divider', ['Place a DC source (' + k('V') + '), two resistors (' + k('R') + ') and a ground (' + k('G') + ').', 'Drag from the source\'s top pin to the first resistor, from the first resistor to the second, and from the second to ground.', 'Drag from the source\'s bottom pin to the same ground.'], 'The wires take colour as soon as the loop closes. Hover the middle wire to read its voltage.')}
<h3>Labels, flags and ground</h3>
${tbl(['Key', 'Element', 'What it connects'], [
  [k('N'), 'Net label', 'Every label with the same name on the same sheet is one net. Click a point and type the name. The tool suggests NET1, NET2 and so on.'],
  [k('Shift+N'), 'Global label', 'Every global label with the same name is one net on every sheet. The default name is SDA.'],
  [k('Shift+G'), 'Power flag', 'A named supply symbol, VCC by default. A flag connects to every flag and label with the same name. Styles: bar, arrow, ground, chassis.'],
  ['Library, ' + k('Shift+G'), 'Power flag with a voltage', 'A flag with a voltage is an ideal DC source from its net to the main ground. Place <b>Rail +5V</b>, <b>+3.3V</b>, <b>+12V</b>, <b>-12V</b> or <b>-5V</b> from the library (Sources, group <i>Power flags and rails</i>, found by searching power, rail, +5V, VCC, supply or voltage source), from <b>Place › Power: +5V</b>, or press ' + k('Shift+G') + ' and tick <b>Drives the net with a voltage</b> in the inspector, then type a voltage (it has a slider like a DC source). The name and the value are separate: a flag named VCC can carry +3.3V, and typing +5V or -3.3V as the name fills the value too. Every flag of one name shares one source. Two voltages on one name is an error that names both flags, and another source on the net is the usual parallel-source error. A flag without a voltage only names the net. A +5V and a -5V flag in one circuit are two sources (the sign is part of the name of the source, <code>PWR_P5V</code> and <code>PWR_N5V</code>), so a split supply drawn with flags runs.'],
  [k('G'), 'Ground', 'The 0 V reference, net 0: the main ground. Every circuit needs at least one. While the ground follows the pointer, ' + k('Tab') + ' steps through the main ground, each isolated domain already on the sheet (ISO1, ISO2…) and a new domain.'],
  ['Library', 'Isolated ground', 'The open triangle under <b>Sources</b>, or ' + k('G') + ' then ' + k('Tab') + ': a ground of its own ground domain, named ISO1, ISO2 and so on (<b>Ground name</b> in the inspector). Grounds with the same name are one net, kept apart from net 0 except through the isolation resistance (1 GΩ) and capacitance (10 pF), which belong to the domain: set them on any symbol of it and every symbol follows. A ground whose name is cleared, GND or 0 is the main ground again, and the main ground has no isolation fields. ' + ref('howto-draw#Keep sides isolated with their own grounds') + ' has the steps.'],
  [k('Alt+P'), 'Sheet port', 'Inside a hierarchical sheet, a named connection to the sheet symbol in the parent. On the top sheet a message explains that a net label does that job there.'],
])}
${fig('power-flag', 'A VCC power flag with 3.3 V: the Inspector has the net name, the box Drives the net with a voltage, and the voltage with its slider.')}
<p>Names can't contain spaces. Use an underscore instead. An empty name is refused with <i>"Type a name or press Esc."</i> Double-click a net label to rename that net.</p>
<p>A net label is a flag that points right, left, up or down. Select one or more labels and press ${k('R')} (${k('Shift+R')} turns the other way), or right-click a label and choose <b>Rotate label</b>, or pick the side with the four arrow buttons in the inspector. A side chosen by hand stays when the label is moved or other parts are edited.</p>
<h3>Graphics</h3>
<p>Text (${k('T')}), lines (${k('Shift+L')}), rectangles (${k('Shift+R')}) and circles (${k('Alt+C')}) have no electrical meaning. Use them for notes, titles and boxes around blocks. Drag to draw a line, rectangle or circle.</p>
<p>For text, click where the note goes and type: the note is typed right there on the schematic, in its final size and colour. Enter starts a new line. The bar above it makes the text larger or smaller, bold, or aligned left, centred or right. ${k('Ctrl+Enter')}, Done or a click elsewhere places it, and ${k('Esc')} throws it away. Double-click a note to change it the same way. A note emptied this way is removed. Each edit is one undo step.</p>
<h3>Selecting</h3>
${tbl(['Action', 'How'], [
  ['Select one item', 'Click it. Parts, wires, labels, flags, probes, sheets and graphics can all be selected.'],
  ['Add or remove', 'Shift-click or Ctrl-click toggles an item in the selection.'],
  ['Box select', 'Drag on empty canvas. Left to right (solid box) selects what is fully inside. Right to left (dashed box) also selects what the box touches. Hold Shift or Ctrl to add to the selection.'],
  ['Select all', k('Ctrl+A') + ' selects everything on the current sheet.'],
  ['Clear', 'Click empty canvas, or press ' + k('Esc') + '.'],
])}
<h3>Editing</h3>
${tbl(['Action', 'How'], [
  ['Move', 'Drag the selection. Wires stretch to stay connected. The arrow keys nudge by one grid step, with Shift by five. A burst of nudges is one undo step.'],
  ['Rotate / mirror', k('Space') + ' (with Shift, counter-clockwise) / ' + k('Ctrl+E') + '. Every part turns and mirrors, grounds, test points, connectors and power and rail flags included, alone or in a selection, and keeps its turn when copied. Four turns put a part back exactly.'],
  ['Delete', k('Del') + ' or ' + k('Backspace')],
  ['Copy, cut, paste', k('Ctrl+C') + ', ' + k('Ctrl+X') + ', ' + k('Ctrl+V') + '. Paste puts the middle of the copied group on the grid point under the mouse (the middle of the view when the paste comes from a menu or the toolbar). If that exact spot would put a copied pin, wire end or label on something already there, so the copy would join nets by accident, it goes to the nearest free grid point. Pasted parts get the next free designators, so R1 becomes R4 if R1 to R3 exist.'],
  ['Duplicate', k('Ctrl+D') + ' puts the copy centred on the mouse when the pointer is on the canvas and not over the selection itself. Otherwise, and from the menu, it pastes a copy two grid steps down and right. Either way the copy is selected. Pasting or duplicating hundreds of parts takes about a second. Four quarter turns of a selection put it back exactly where it was.'],
  ['Undo / redo', k('Ctrl+Z') + ' / ' + k('Ctrl+Y') + '. Each tab keeps up to 2,000 steps (300 for a big board, and a message says once when old steps drop off). One slider drag, one typed edit or one drag is one step. Edits made by an AI agent undo the same way.'],
  ['Edit a value in place', 'Double-click the value label (4k7, 10u) and type. The hint says <i>"For example 4.7k, 10u or 2.2e-3 · Enter to apply"</i>.'],
  ['Open the model dialog', 'Double-click the part.'],
  ['Toggle a switch', 'Click it while the circuit runs. Push buttons are pressed only while you hold the mouse button. Rotary switches step through their positions. The same click works on a latching relay’s test lever, solder jumpers, a touch pad, a PIR motion sensor and an opto-interrupter slot (each flips its live state), and steps an encoder knob by one detent. <b>Toggle</b> and <b>Step one detent</b> are in the part’s right-click menu too.'],
])}
${fig('rotate-all', 'Grounds, test points, power flags and connectors, each in its four turns.')}
<p>Copy also puts the selection on the system clipboard as text, so it can be pasted into another BetterSPICE window. Paste also accepts a whole <code>.bsc</code> file's text from the clipboard. Dropping files on the window works too: a <code>.bsc</code> or <code>.json</code> opens in a new tab (as an unsaved copy, without its path), a <code>.bspart</code> or <code>.bssym</code> goes to My parts, and a KiCad or EasyEDA Pro file is imported.</p>
<h3>Bypassing a part</h3>
<p>To compare the circuit with and without a part (the snubber, an extra filter capacitor, an optional pull-up), bypass it instead of deleting it and undoing. The part stays in the drawing, the file and the parts list. The live view, Simulate, the SPICE export, the report, tolerance runs and <code>bspice verify</code> leave it out.</p>
${tbl(['Choice', 'What the simulation sees'], [
  ['<b>In circuit</b>', 'The part as drawn. The default.'],
  ['<b>Bypassed: open</b>', 'The part not fitted: exactly the circuit with the part deleted. Its pins stay wired as they are, so a net only it held floats, and the diagnostic names it: <i>R5 is bypassed (open), so net X floats</i>.'],
  ['<b>Bypassed: short</b>', 'A wire between its two pins, for a part with two pins only (a resistor, capacitor, inductor, diode, fuse or source). The two nets become one.'],
])}
${bullets([
  'Select one part or several, then press ' + k('Ctrl+Shift+D') + ' (' + m('Edit', 'Bypass part') + '): every selected part is bypassed as open, or put back when all of them already are. Each change is one undo step.',
  'Or right-click a part: <b>Bypass (open)</b>, <b>Bypass (short)</b> or <b>Put back in the circuit</b>. Or use the Inspector\u2019s <b>Simulation</b> row: <b>In circuit</b>, <b>Bypassed: open</b>, <b>Bypassed: short</b>. With several parts selected, both act on all of them. ' + m('Edit', 'Bypass part as a short') + ' and ' + m('Edit', 'Put part back in the circuit') + ' are in the menu and the palette too.',
  'A bypassed part is drawn faint and hatched inside a dashed box with an OPEN or SHORT tag, a shorted one with a line across it in the colour of its net, and its value line ends in <i>bypassed</i>. Exported images show it the same way.',
  'It draws no power, has no stress or rating warnings and is not in the energy ledger. The Inspector says <i>Not simulated</i>, the Measurements table <i>bypassed \u00b7 open</i>, and its current probes <i>bypassed</i>, never a stale number.',
  'A parameter step of a bypassed part is refused, since every run would be the same circuit. A source that is bypassed cannot drive an AC, DC, noise or pole-zero analysis: the message gives that reason.',
  'The file keeps the choice on the part as <code>"bypass": "open"</code> or <code>"short"</code>. Older versions open the file and simulate the part as usual.',
])}
${pair('bypass-canvas', 'R1 bypassed as a short and RL bypassed as open: faint, hatched, tagged SHORT and OPEN.', 'bypass-inspector', 'The Inspector’s Simulation row for RL, with the live values replaced by Not simulated.')}
<h3>The right-click menus</h3>
${fig('context-menu', 'Right-click a part.')}
<div class="g2">${fig('context-net', 'Right-click a wire: the net menu.', 'half', { crop: false })}${fig('context-canvas', 'Right-click empty canvas.', 'half', { crop: false })}</div>
${tbl(['On', 'Entries'], [
  ['A part', '<b>Edit value…</b> (the inline editor), <b>Toggle</b> (switches), <b>Assign model…</b> and <b>Quick model…</b> (only for types that take one: resistors and capacitors have no Quick model), <b>Rotate</b>, <b>Mirror</b>, <b>Copy</b>, <b>Duplicate</b>, <b>Delete</b>, <b>Bypass (open)</b> and <b>Bypass (short)</b> (two-pin parts), or <b>Put back in the circuit</b> on a bypassed part, <b>Add probe</b> (the current through a two-pin part, otherwise the voltage at pin 1) or <b>Remove probe <i>label</i></b> when it\'s probed, <b>Create module from selection</b>, <b>Properties</b> (jumps to the inspector). On a Subcircuit / IC with no vendor model also <b>Edit subcircuit</b>.'],
  ['A sheet', '<b>Edit subcircuit</b> (opens the inside in its own tab), <b>Copy</b>, <b>Duplicate</b>, <b>Rotate</b>, <b>Delete</b>.'],
  ['A wire, label or flag', '<b>Rename net…</b> (renames every label of the net on this sheet) or <b>Add net label…</b>, <b>Highlight net</b> (for 3 s), <b>Select connected</b>, <b>Add probe (scope)</b> for the net voltage, and <b>Add to logic analyzer…</b>, which asks for the logic threshold in volts (default 1.65, with the hint "5 V CMOS 2.5 · 3.3 V CMOS 1.65 · TTL 1.4").'],
  ['A ground', 'On any ground: <b>Start a new ground domain (ISO3)</b>, which makes that ground the first symbol of the next free domain. On an isolated ground also <b>Rename domain ISO1…</b> (renames every ground symbol, power flag, global and net label of that name on the sheet, in one undo step) and <b>Make it the main ground</b>.'],
  ['Empty canvas', '<b>Paste here</b>, <b>Place resistor</b>, <b>Place capacitor</b>, <b>Place DC source</b>, <b>Place ground</b>, <b>Wire</b>, <b>Net label</b>, <b>Fit view</b>, <b>Select all</b>.'],
  ['Anywhere with a tool active', 'Cancels the wire in progress, otherwise returns to the Select tool.'],
])}
<h3>Readings under the pointer</h3>
<p>Hold the mouse over anything while the circuit runs.</p>
${tbl(['Over', 'Shows'], [
  ['A part', 'Its designator, type and value, and its voltage, current and power. Parts with 3 to 10 pins also list each pin\'s voltage and current. Controllers show their duty cycle. A reading smaller than a billionth of the circuit\'s own scale shows as 0, not as solver residue such as 4 fA.'],
  ['A wire', 'The net name, its voltage and the current in that wire.'],
  ['A ground', 'The main ground: <i>Main ground</i> and the current into it. An isolated ground: <i>Isolated ground · ISO1</i>, <i>V vs GND</i> (how far the isolated side floats from the main ground) and <i>I barrier</i> (the current through the isolation barrier).'],
  ['A label or flag', 'The net name and voltage.'],
  ['A sheet symbol', 'The sheet name and file, and the voltage on each of its ports.'],
  ['A probe', 'What it measures and its value. Del removes it.'],
  ['A diagnostic marker', 'The code, the message and the fix.'],
])}
<h3>Moving around</h3>
${tbl(['Action', 'How'], [
  ['Zoom', 'Mouse wheel or touchpad pinch, at the cursor. Ctrl and the wheel zooms faster. ' + k('Ctrl+=') + ' and ' + k('Ctrl+-') + ' zoom at the centre. Range 2 % to 500 %.'],
  ['Pan', 'Middle-drag, right-drag, two-finger scroll on a touchpad, or hold Space and drag. '],
  ['Fit', k('F') + ' fits the whole sheet in the window. Opening a circuit fits it too.'],
  ['Change a value', 'Hold the pointer over a number field or slider (the timebase too) and turn the wheel: one step (10, 20, 50), ' + k('Shift') + ' a fine step (10 to 11), ' + k('Alt') + ' ×10. ' + k('Alt') + ' and the wheel over a part steps its value through standard values: E12, or E24 / E96 for a resistor, capacitor or inductor with a tolerance of 5 % / 1 % or better. A small tile above the part shows the new value; one ' + k('Ctrl+Z') + ' undoes the whole turn.'],
  ['Overview', 'The <b>Overview</b> button at the bottom right opens a minimap of the whole sheet with the visible area marked. Click or drag in it to move. It shows the number of parts and the zoom, and opens by itself on sheets with more than 300 parts. <b>Hide</b> closes it.'],
])}
${fig('overview', 'The overview minimap, bottom right of the canvas.')}
<p>At small zoom, parts are drawn as plain boxes and net-label text is left out so large boards stay fast.</p>
`;

// ------------------------------------------------------------------ sheets and buses
const sheets = () => `
<p>A hierarchical sheet puts part of a circuit inside a box. The box has a port for every net that leaves it. It keeps big schematics readable and lets you reuse a block. Sheets simulate as part of the whole circuit: the engine flattens them automatically.</p>
<h3>Making a sheet from a selection</h3>
${steps([
  'Select the parts, wires and labels that belong together. Drag a box around them.',
  'Press ' + k('Ctrl+G') + ', or right-click a part and choose <b>Create module from selection…</b> (Edit menu too).' + see('The <b>Create module</b> dialog opens: the module\u2019s name, and one row for every net that crosses the selection.'),
  'Check the rows. Each pin has a name (the net\u2019s label when it has one, else the part and pin it touches), a direction and a side. Press Enter, or <b>Create module</b>. Esc cancels and changes nothing.',
])}
<p>The selection becomes one sheet symbol, named S1, S2 and so on, with a pin for every net that crossed the edge of the selection. The whole change is one undo step and the new symbol is selected. A selection of modules becomes a module of modules.</p>
<p>The box is put where it stands clear: not on another part, wire, name or box, with its pins level with the wires that arrive so they run straight in. When the selection\u2019s own place is crowded it takes the nearest clear one (the wires follow). A bus drawn with the selection (its line, entries and label) moves in with it and leaves nothing behind.</p>
<h3>The Create module dialog</h3>
${tbl(['Part of the dialog', 'What it does'], [
  ['Name', 'The module\u2019s name, drawn above its box. Up to 60 characters.'],
  ['Pin name', 'Up to 64 characters, and spaces and symbols are fine. Two pins cannot share a name (two nets would join), a name cannot be a vector like <code>D[0..7]</code>, a name may hold <code>/</code> or <code>:</code> (it never joins an inner module\u2019s net of a similar path), and it cannot be a name a net label or flag inside the selection uses for another net. <code>0</code> and <code>GND</code> (any case) are the ground: a pin so called on a net that is not the ground would tie that net to the ground and change the circuit, so the dialog and the pin window refuse it. The dialog says which rule a name breaks and keeps <b>Create module</b> disabled until it is fixed.'],
  ['Direction', '<b>Input</b>, <b>Output</b> or <b>Both</b>. It is guessed from the parts: a net driven inside (a source, an IC output pin) is an output. A net read inside (an IC input, a gate or base) or driven only from outside is an input. A net with only passive parts is Both. The line under each row says what the guess rests on, and changes to \u201cdirection set by you\u201d when you edit it. Inputs go on the left and outputs on the right by default.'],
  ['Side', 'Left, right, top or bottom. A pin that is Both faces the wiring around it.'],
  ['Required', 'A net that also touches something outside the selection must be a pin, or the circuit would change, so it cannot be left out. Nets wholly inside can be added from <b>Add a pin for a net inside</b> and removed again.'],
  ['Ground', 'Ground symbols inside tie to the main ground of the whole circuit, so ground is not a pin.'],
])}
<p><b>Direction is a label.</b> It changes how a pin is drawn (a small triangle pointing into the box for an input, out of it for an output, a diamond for Both), how the pin window sorts it and what the monitor watches. It never changes the solved circuit: a pin marked output can still carry current in either direction. A file from before directions has none, which reads as Both and is drawn as before.</p>
<p><b>Copies are independent.</b> Copy, paste and duplicate (Ctrl+C, Ctrl+V, Ctrl+D) give a module its own copy of the circuit inside: editing one never changes another. A file does not share one definition between boxes. A copy keeps the name with a number added (<code>Filter 2</code>, <code>Filter 3</code>) and takes the next free id (S2, S3).</p>
<h3>Wiring modules together</h3>
<p>A module box is wired like a part. Drag from a pin with the wire tool, or from a part\u2019s pin to a module pin. The wires follow when you move the box. A box stays upright (Rotate and Mirror leave its pins where they are, and nothing is disconnected). You can also join modules <b>without a wire</b>: put a net label on a pin of one module and a label of the same name on a pin of another module, or on any wire or part on the same sheet. Labels with one name join on one sheet, and the same name inside a module is a different net.</p>
<h3>Tying a pin to a net inside</h3>
<p>Inside a module, a pin reaches the circuit in one of two ways, and both mean the same thing: a <b>sheet port</b> (${k('Alt+P')}) of the pin\u2019s name on a wire, or a <b>net label</b> of the pin\u2019s name on a wire. No port is needed. The pin window shows which one a pin has (\u201cTied by a port\u201d, \u201cby a net label\u201d, \u201cNot tied inside\u201d) and what it reaches. A label inside a module never joins a label of the same name in another module or on the parent sheet unless the name is a pin of that module. A <b>global label</b> still joins everywhere, and two copies of a module stay separate circuits.</p>
<h3>The module pin window</h3>
${steps([
  'Click a module, or open it. Then choose <b>Module pins…</b> from its right-click menu or the inspector, double-click one of its pins, or press ' + k('Alt+8') + '.' + see('The <b>Modules</b> tab of the dock shows Inputs, Outputs and Both in separate groups, for the selected module or the one you have open. <b>Pin to this module</b> keeps it when the selection moves.'),
  'Each pin has its name (type, press Enter), direction, side, up and down arrows (order on its side), the net inside it is tied to, what it joins outside, and its live voltage and current.',
  'To tie a pin, choose a net by name from <b>Tie to a net inside…</b>, or press <b>Pick on the sheet</b>, which opens the module and takes one click on a wire or pin inside.',
  'To add a pin, type its name at the bottom, choose direction, side and (optionally) the net, and press Enter. To remove one, press its cross: the window says what that cuts, and Ctrl+Z puts it back.',
])}
<p>Every change is one undo step and shows on the box at once. Renaming a pin also renames the ports and net labels inside that carry its name, so nothing disconnects. Renaming onto another pin\u2019s name is refused. A name too long for the box widens it on the side that has room. When neither side has, the box keeps its size and the drawing shortens the name with an ellipsis (the pin window shows it whole). The pop-out button at the top right opens the window as its own window to keep beside the schematic; <b>Dock back</b> returns it. The current shown is the current that flows into the module through the pin.</p>
<h3>Watching inputs against outputs</h3>
<p><b>Put inputs and outputs on a scope</b> (pin window, inspector, or the module\u2019s right-click menu) adds a voltage probe on every pin marked Input or Output, grouped and named <code>S1 IN</code> and <code>S1 OUT</code> (one scope pane each, titled with the group). The probes are saved with the circuit, and renaming a pin keeps its probe. The <b>Monitor</b> tab lists every module of the sheet with its input and output voltages live (or at the scope\u2019s playhead while paused, or at the playhead of a Simulate run) and the gain from a chosen input to a chosen output, in V/V and dB. Several modules are watched together.</p>
${example('Pack a filter into a block', ['Open the example <b>Filters, Active high-pass</b>.', 'Box-select the op-amp and its two resistors and two capacitors.', 'Press ' + k('Ctrl+G') + ', type <code>HPF</code>, press Enter.'], 'One box named HPF replaces the filter, with ports for the input, output and supplies. The scope still shows the same waveforms, because the circuit hasn\'t changed.')}
<h3>Editing a subcircuit</h3>
<p>The <b>Subcircuit / IC</b> part (${k('X')}) is a box with pins and, until you give it a vendor model, nothing inside. You can build its inside yourself.</p>
${steps([
  'Place a Subcircuit / IC (' + k('X') + ') and wire the things around it to its pins.',
  'Double-click it, or right-click it and choose <b>Edit subcircuit</b>.' + see('The part becomes a sheet in the same place, with the same name (X1), and the wiring around it is kept. The canvas shows the inside, with one port for every pin, and a new tab <b>↳ X1</b> appears after the circuit\u2019s tab.'),
  'Draw the circuit between the ports.',
  'Click the circuit\u2019s own tab to go back to the top level. Click <b>↳ X1</b> to go back in.' + see('The circuit simulates with what you drew: the sheet is flattened into the circuit as for any sheet.'),
])}
${fig('subckt-tab', 'The inside of X1: ports 1 and 2 on the left, 3 and 4 on the right, and two 1 kΩ resistors drawn between them. The tab strip shows the circuit\u2019s tab and the tab <b>↳ X1</b>.')}
${tbl(['Detail', 'How it works'], [
  ['Which parts', 'Only a Subcircuit / IC with no vendor model, no <code>lib</code> and no custom symbol. With a vendor model, a double-click still opens the model dialog.'],
  ['Pins and ports', 'Every pin becomes a port at the same place on the same side, so the wires keep their connections. Two pins with the same name become <code>name</code> and <code>name_2</code>. The sheet is named after the part\u2019s title, or its id.'],
  ['Undo', 'The whole change is one undo step. Undo brings the part back and removes the tab.'],
  ['The ↳ tab', 'Every sheet you open shows as a <b>↳</b> tab after its circuit\u2019s tab, however you opened it. It\'s the same document: edits go straight into the circuit and are saved, simulated and undone with it. The tab has no file of its own. The <b>×</b> or a middle click closes only the tab, and so does ' + k('Ctrl+W') + ' while it\'s showing.'],
  ['Existing sheets', 'Right-clicking any sheet gives the same <b>Edit subcircuit</b> and <b>Module pins…</b>. The box stays upright.'],
])}
<h3>Opening and leaving a sheet</h3>
${fig('hierarchy', 'Inside a sheet. The breadcrumb at the top left leads back to the parent.')}
${bullets([
  '<b>Open:</b> double-click the sheet symbol. The canvas shows the inside of the sheet, and a <b>↳</b> tab for it appears next to the circuit’s tab.',
  '<b>Breadcrumb:</b> the bar at the top left shows <code>Top › Sheet name</code>. Click a level to go there.',
  '<b>Up:</b> the Up button, or ' + k('Backspace') + ' with nothing selected, goes up one level.',
  '<b>Names inside a sheet:</b> parts inside a sheet are listed with a prefix, such as <code>S1/R3</code>, in Measurements, probes and diagnostics.',
])}
<h3>Ports and global labels</h3>
<p>Inside a sheet, place a <b>Sheet port</b> (${k('Alt+P')}) on each net that must reach the parent. The sheet symbol grows a matching port. Use a <b>Global label</b> (${k('Shift+N')}) for a net that every sheet shares without wiring, such as a clock or a supply.</p>
<h3>Sheets in files</h3>
<p>A sheet is normally stored inside the circuit file. A sheet can also live in its own file next to the circuit, which is how imported KiCad designs keep their sub-sheets. The desktop app reads and writes those files next to the top circuit, and reads every level of them as the circuit opens, so the live view and Simulate run them without opening each one first. If a sheet file can't be read, or holds its own circuit, Diagnostics names it.</p>
<h3>Buses</h3>
${bullets([
  '<b>Bus</b> (' + k('Shift+W') + ') draws a thick line that stands for a group of signals.',
  '<b>Bus entry</b> (' + k('Shift+E') + ') connects one member wire to the bus, one grid step diagonally. ' + k('R') + ' turns the entry through its four directions while placing.',
  'The member wires carry the connection. Name them with net labels so the same names on both sides of the bus join.',
])}
`;

// ------------------------------------------------------------------ library
const library = () => `
<p>The library is the left pane. It holds every placeable part type and every model in the catalog, sorted into families such as Passives, Sources, Diodes and thyristors, Transistors, Analog ICs and Power management. An open family shows chips that pick a sub-group, and each sub-group is an outlined block with its <b>Symbols</b> (the tiles you place) and its <b>Models</b> (the vendor models that belong to it).</p>
${pair('library', 'An open family: chips at the top, then one outlined block for each sub-group, with its Symbols and its Models.', 'library-search', 'Searching TLV9062: the TI model, with pins and maker.')}
<h3>Searching</h3>
${bullets([
  'Press ' + k('/') + ' to jump to the search box. ' + k('Esc') + ' clears it. ' + k('Up') + ' and ' + k('Down') + ' highlight a result and ' + k('Enter') + ' places it. ' + k('Enter') + ' with nothing highlighted places the first one.',
  'Type a value with a kind of part, such as <code>10k resistor</code>, <code>100nF</code>, <code>5V source</code> or <code>4.7uH</code>, and the first result is a generic part with that value.',
  'Type part numbers, makers, functions or descriptions. Every word must match. <code>IRLZ44</code>, <code>logic level mosfet</code> and <code>texas instruments comparator</code> all work.',
  'Spelling of part numbers is forgiving: <code>irf 540</code>, <code>irf-540</code> and <code>IRF540</code> are the same search, and a part number one or two letters off still finds the part.',
  'Results are listed in sections: <b>My parts</b>, <b>Symbols</b> (part types, click to place), <b>Examples</b> (click to open) and <b>Models</b>. Exact part numbers rank first, then prefixes, then other matches, working models before ones with problems, and BetterSPICE part files first. Symbols rank by their own name (exact, then prefix, then a word, then anywhere) before matches in a group\'s name, so <code>isolated</code> lists <b>Isolated ground</b> ahead of the resistor arrays named <i>4 isolated</i>. Each part number has one row, from its best source, with <b>+N other models</b> to show the rest.',
  'When models match, only the first two examples are shown, headed <i>Examples · 2 of 6 · E opens all</i>, so the models stay in view. With no model match, all matching examples show.',
  'The catalog loads in pieces. The first results appear at once and a line says how much is loaded. When the search finds parts, symbols or examples but no model, the models section is one quiet line instead of an empty block.',
  'When nothing matches, the card shows near matches, how many results there would be without the filters, and buttons to <b>Clear filters</b> or <b>Clear search</b>. It suggests a function search such as <code>ldo 3.3</code> or building a Quick model.',
])}
${fig('library-search-mosfet', 'Searching IRLZ44: every IRLZ44 model from every library, with its source.', 'narrow')}
${fig('library-search-plain', 'Searching the plain number 1N5819: the part, the examples that use it and every vendor model of it.', 'narrow')}
<h3>Source filters</h3>
${tbl(['Chip', 'Shows'], [
  ['All', 'Everything. Clicking it clears the other chips.'], ['BSPART', 'BetterSPICE part files: a symbol, a model and the datasheet limits in one file.'],
  ['LTspice', 'Models in LTspice syntax.'], ['PSpice', 'Models in PSpice syntax.'], ['TI', 'Texas Instruments, including Burr-Brown and National.'], ['ADI', 'Analog Devices, including Linear Technology and Maxim.'],
  ['HSPICE', 'Models in HSPICE syntax.'], ['Verified only', 'Models that ran in ngspice unchanged or after conversion, with no known issue.'],
  ['Datasheet checked', 'Models whose key figures were compared with the maker’s datasheet (from 1.0.0). The rest carry the amber <b>Unverified</b> tag (from 1.1.0).'],
])}
<p><b>Datasheet checked marks.</b> A model compared with its datasheet carries a mark on its row, in the Inspector and in Assign model: checked, or flagged with the figure that differs and the sheet’s value. A flag is shown only after it was confirmed on the sheet’s page. A part checked against the maker’s series datasheet (one sheet for a family of inductors or thermistors) reads <i>Checked against the series datasheet</i> with the series code. A model without a mark runs, but its figures were not compared with a datasheet yet.</p>
<p><b>Unverified and Corrected from datasheet</b> (from 1.1.0). A model with no datasheet check carries an amber <b>Unverified</b> tag on its library row, in the model dialog and in the Inspector. Hover it for the reason. A model that was fixed from its datasheet carries <b>Corrected from datasheet</b>; its tooltip names the vendor file it replaced, and that file is kept unchanged. The numbers are in ${ref('catalogue#Datasheet status of a model')}.</p>
${fig('unverified-tags', 'Library rows with the amber Unverified tag, the Corrected from datasheet tag and a checked mark.', 'narrow', { crop: false })}
<p><b>Not parts.</b> Helper sub-models, process cards, generic behavioural blocks and test benches that came with the vendor libraries are not listed, searched or counted as parts. A saved circuit that names one still opens and runs.</p>
<p><b>Multi-pin diodes in the live view</b> (from 1.0.0). Dual diodes, bridge rectifiers, ESD and TVS arrays and diode arrays run in the live view as the vendor’s own network, element by element, checked beside the vendor model in ngspice. Behavioural sources inside a vendor network (SPICE B, and E or G with VALUE or TABLE) run there too, as the part type <code>bsrc</code>. A model that still has no live network says which element stopped it.</p>
<p>Chips can be combined. They apply to the search results and to the model lists in the tree.</p>
<h3>Families and subcategories</h3>
<p>The tree opens with Passives and Sources expanded and remembers which families you opened, and where you scrolled to. A <b>Recent</b> family at the top lists the parts you placed last. Tiles and model rows can be dragged onto the canvas. The part drops where you release it. Orange marks only the open family (a 2 px bar, its caret and icon), the chip you picked and the tile under the pointer. Everything else is white, grey and hairlines. An open family has a row of chips: <b>All</b>, then one chip for each sub-group, such as Op-amps or Comparators. The mouse wheel scrolls the row sideways. Each sub-group block shows:</p>
${tbl(['Item', 'Meaning'], [
  ['Header', 'The sub-group\'s name, the key that places its part where there\'s one, and how many symbols and models it holds.'],
  ['Level badge', 'Shown only when a group isn\'t exact, so no badge means the device equations are exact (checked against ngspice). <b>Behavioural</b>: a fitted behavioural model. <b>Pass-through</b>: the vendor model runs as it is. <b>Placeholder</b>: drawn and exported, not simulated yet. The tooltip of a badge has this legend.'],
  ['Symbols zone', 'Tiles with each symbol style, for example a resistor as a box or a zigzag. Click one to place it. <b>symbol only</b> means the engine has no model for it, so it\'s drawn and exported but left out of the simulation. <b>planned</b> means it\'s not in the editor yet.'],
  ['Models zone', 'The group\'s top three vendor models, and <b>Show all</b> for the full list. <b>← back</b> returns to the tree.'],
])}
<h3>Every model once, and Show all</h3>
<p>Every vendor model appears exactly once, under its own sub-group. Kinds that several groups share are split: diodes into rectifier and signal, regulators into LDO and DC/DC, and logic chips by their 74xx or 4000 function (gates, buffers, flip-flops, counters, shift registers, multiplexers, monostables). Models that the catalog could not classify go to the group of what they are: capacitor, inductor, ferrite bead, common-mode choke, resistor, transformer, varistor, thermistor, thyristor or crystal. Within a group, verified models come first, then the most common ones.</p>
<p><b>Show all</b> opens one group on its own. It has a search box for part numbers, makers and words, a pill for each of the top five makers with a <b>+N</b> button for the rest, source pills (Verified, Built-in parts, LTspice, PSpice) and a count such as <i>39 of 6,280</i>. The list has two sections: verified models, then models that need PSpice, are encrypted or fail. ${k('Up')}, ${k('Down')} and ${k('Enter')} work from both search boxes.</p>
${fig('library-showall', 'Show all for op-amps: its own search, maker and source pills, the count, and the verified models first.', 'narrow')}
<p>The unsorted vendor models, about 95 000 of them, load only when you ask: when you open a family that needs them, press <b>Show all</b> or search. Until then such a family shows how many groups it has, and a group shows a <b>Load</b> button. This keeps the app\'s memory use low at start-up.</p>
<h3>Switch, Relay and Generic IC</h3>
<p>There is one <b>Switch</b> tile and one <b>Relay</b> tile. A Switch has a pill for toggle, push and SPDT, and a Relay one for SPST, SPDT and latching. Click a pill to place that variant, or drag it onto the canvas. <b>Generic IC</b> is one tile, a box whose pin names, sides and title you type in the inspector. It takes a vendor subcircuit through <b>Assign model</b>, and <b>Move pins</b> changes where its pins sit.</p>
<h3>Model rows</h3>
<p>Each model row shows the part number, a description, the maker and the origin, a format tag (SPICE, LTspice, PSpice, HSPICE, BSPART) and a status dot.</p>
${tbl(['Dot', 'Tooltip', 'What Simulate does'], [
  ['Green', 'Verified: runs in ngspice unmodified.', 'Runs the vendor model in ngspice.'],
  ['Amber', 'Verified after conversion to ngspice syntax.', 'Runs the converted model in ngspice.'],
  ['Green, PSpice', 'Cadence-encrypted, verified in PSpice.', 'Runs the vendor model in PSpice for TI (desktop with PSpice installed).'],
  ['Red with a replacement', 'Replaced by <i>X</i> from <i>Y</i>.', 'Placing it places the working stand-in instead and a message names the swap.'],
])}
<p>Models that can't run in any engine are no longer in the catalog (${ref('catalogue#Retired models')}).</p>
<h3>Placing from the library</h3>
<p>Click a symbol tile or a model row, then click the canvas. Placing a model from the library sets up everything the part needs to simulate:</p>
${bullets(['the device type,', 'the pin map from the symbol pins to the model pins,', 'the parameters the live simulation uses,', 'the reference to the vendor file that Simulate loads.'])}
<p>A message appears in three special cases: the model has no live fit, the model is placed as its own IC box with the vendor's pins, or a working stand-in replaces the model.</p>
${example('Place a vendor op-amp', ['Press ' + k('/') + ' and type <code>tlv9062</code>.', 'Click the TLV9062 row in Models, then click the canvas.', 'Wire it as a follower and press ' + k('F5') + '.'], 'The live simulation runs the fitted op-amp model. Simulate runs TI\'s own model in ngspice.')}
<h3>The Generic tag</h3>
<p>The live view runs most vendor parts on a model of BetterSPICE's own: a fit to the vendor model, a logic block with the same truth table or a model built from the datasheet. From 1.3.0 such a part carries a tag in the library list, in Assign model, in the Inspector header and on its pinned live card.</p>
${fig('generic-tag', 'Op-amps and comparators in the library list, tagged with the error of their live models.', '', { width: 84 })}
${tbl(['Tag', 'What it means'], [
  ['<b>Generic 0.7 %</b>', 'The largest error of the fit against the vendor model, over every figure that was compared. Below 0.1 % it reads <b>Generic &lt; 0.1 %</b>, above 999 % <b>Generic &gt; 999 %</b>.'],
  ['<b>Generic</b>', 'No error is stored for it, or you changed a value or the model text of the part. A logic block reads this too: it has the same truth table.'],
  ['<b>Loads pins only</b>', 'The part loads its pins with the measured resistance and supply current. Its function does not run live.'],
  ['No tag', 'The model runs with the vendor\'s own numbers, or it is a generic part with no vendor model.'],
])}
<p>Point at the tag for one more line. In the desktop app it says <i>Simulate runs the vendor model.</i>, or <i>The vendor model needs PSpice.</i> when PSpice is not on the PC. In the browser version Simulate runs the generic model too, and the line says <i>The desktop app simulates the vendor model.</i></p>
<p>The error compares two models. It says nothing about the datasheet: that is the <b>Unverified</b> or <b>Checked</b> mark (${ref('catalogue#Datasheet status of a model')}). What the live view runs for each kind of part is in ${ref('catalogue#What runs in the live view')}.</p>
${example('Check how close the live view is', ['Place a vendor op-amp from the library.', 'Read the tag in the Inspector header and point at it.', 'Press ' + k('F5') + ' and compare the plot with the live scope.'], 'The tag gives the largest error of the fit. The live view shows the generic model, and Simulate shows the vendor model.')}
<h3>My parts</h3>
<p>My parts is the first family. It lists the parts and symbols you made with the Part Wizard and the symbol editor, those an AI agent made, and files you added. Its header has <b>New symbol…</b> and <b>New part…</b>. Each row has <b>Edit symbol</b>, and your own items have <b>Remove</b>, which asks <b>Confirm</b> first. Below your own parts, <b>Part library</b> lists the read-only parts shipped with BetterSPICE. With none of your own, the My parts row reads <b>N in the part library</b>. ${ref('symbols#My parts')} has the details.</p>
`;

// ------------------------------------------------------------------ inspector
const inspector = () => `
<p>Select a part to show it in the inspector on the right. Everything in it applies to the running simulation at once.</p>
${pair('inspector', 'A power block in the inspector.', 'inspector-resistor', 'A resistor: value and slider.')}
<h3>Layout</h3>
${tbl(['Section', 'What it shows'], [
  ['Header', 'The part\u2019s symbol, its designator (a long one is cut with an ellipsis, the full id shows on hover) and its type · variant. A violet <b>AI · <i>name</i></b> badge marks a part an AI agent edited last. With several parts selected: <i>"N parts selected, showing R1."</i>'],
  ['Readouts', '<b>Voltage</b>, <b>Current</b> and <b>Power</b>, live, ten times a second. A dash when paused. A reading below a billionth of the circuit\u2019s largest voltage or current reads <b>0</b>, so an idle part doesn\'t show pV or fA. Hold the pointer over it for the exact value. A real small signal of the circuit\u2019s own scale still shows.'],
  ['Source type', 'For sources: change the kind of source in place (' + ref('dev-sources#Changing the source type') + ').'],
  ['<b>Parameters</b> (folds)', 'The main parameters of the part, the most useful first, with its label in bold. A slider sits under the main field. Every other number has a small slider button beside its label. A part with four or more fields has headings over them (below). A value that differs from the part\'s default has a reset button beside its label.'],
  ['<b>Model</b> (folds)', 'One line: the model name, or <b>Generic · no vendor model</b>, with a note at the right (<i>generic</i> or <i>vendor</i>). Then <b>Assign model…</b>, <b>Quick model</b> (for parts that have one) and <b>All N parameters</b>.'],
  ['<b>Live values</b> (folds)', 'Everything the simulation knows about the part (below), with the run time at the right.'],
  ['Buttons', '<b>Add to scope</b> probes the voltage across the part. <b>Delete</b>.'],
])}
<p>Click a section heading to fold it. BetterSPICE remembers which sections you folded, for every part. The inspector fits a narrow pane (260 px) and uses the room when you make it wider.</p>
${tbl(['Part', 'What is special'], [
  ['Ground', 'The main ground shows only its <b>Ground name</b>. An isolated ground shows its name, the voltage across the barrier, and <b>Isolation resistance</b> and <b>Isolation capacitance</b>, which apply to every symbol of that domain (<b>mixed</b> appears if an old file disagrees).'],
  ['Capacitor, inductor', 'Under <b>All N parameters</b>: <b>Initial voltage</b> (capacitor) and <b>Initial current</b> (inductor), where a part starts. Empty means <i>from the operating point</i>. See ' + ref('live#Start at rest or from the operating point') + '.'],
  ['Potentiometer', '<b>A to wiper</b> and <b>Wiper to B</b> in ohms, updated as you move the wiper. The wiper position is a plain fraction, 0.75, not 750 m.'],
  ['Battery', 'The chemistry, its curve and the charge at the start (' + ref('dev-sources#Battery') + ').'],
  ['PWL source', 'A table of points, a <b>Time offset</b> and a <b>Repeat the points</b> check box (' + ref('dev-sources') + ').'],
  ['CCVS, CCCS', 'One field (<b>Transresistance</b> or <b>Current gain</b>) and a note on the <b>s+ / s−</b> sense port, which goes in series with the branch to sense. Live value: <b>Sensed current</b> (' + ref('dev-sources') + ').'],
  ['Digital filter, lookup table, state machine', 'Their coefficients, table and states are edited as tables under the block’s fields, with <b>+</b> and <b>×</b> on each row (' + ref('dev-ics#Editing the filter, lookup table and state machine') + ').'],
  ['USB-UART bridge', 'Baud, the text to send, its start time, the line ending of the Console input, DTR, RTS and flow control (' + ref('dev-iface#Chips and displays') + ').'],
  ['Parts with a program', 'A <b>Code</b> tab beside <b>Parameters</b> for the control block and the microcontroller (' + ref('mcu') + ').'],
  ['Probe, wire, label', 'A small card with the voltage, the number of items and the grid point, and <b>Delete</b>. A probe also has <b>Show value on the schematic</b>, and shows the difference for a differential probe and the current for a current probe.'],
])}
<p>Select several parts of one type and variant, and the inspector edits them together: a field shows <b>mixed</b> where their values differ, and one change is one undo step. Sliders, readouts and Add to scope are hidden then.</p>
<p>Right-click a part and choose <b>Properties</b>: the inspector unfolds Parameters and puts the cursor in the main field. For a part with no inspector fields, such as a 555, it opens <b>All parameters</b>.</p>
<h3>Curves from a datasheet</h3>
<p>Some values are a curve rather than one number: a capacitor’s capacitance against DC bias, an inductor’s inductance against current, a battery’s open-circuit voltage against charge, an LED’s I-V curve, a comparator’s delay against overdrive, a reference’s voltage against temperature and a converter’s INL. The curve editor shows the points as a table with a preview plot.</p>
${bullets([
  'Type into a cell. SI prefixes and units work, and ' + k('Tab') + ' and ' + k('Enter') + ' move on. ' + k('Enter') + ' in the last value adds a row.',
  'Use <b>+</b> to insert a point after a row and <b>×</b> to delete one.',
  'Paste two columns copied from a spreadsheet or a datasheet table into any cell. The paste replaces the table. A header line is skipped, tabs, commas, semicolons and spaces all separate the columns, and a bad line refuses the whole paste and names the line.',
  '<b>Edit as text</b> takes the whole table as lines. <b>Clear</b> removes the curve and the part goes back to its plain value.',
  'Every change is one undo step. The curves of the main parameters are in the inspector, the others under <b>All N parameters</b>. Between points the curve is interpolated linearly (or in log x and log y where the axis is logarithmic) and is flat beyond the ends.',
])}
${fig('insp-curve', 'The curve editor for the capacitance of a ceramic capacitor against DC bias: a table of points, a preview plot and Edit as text and Clear.', 'narrow', { width: 62 })}
<h3>Datasheet parameters by part family</h3>
<p>Many parts have optional datasheet fields. A part that sets none behaves exactly as before, and each field shows its unit and engine default under it.</p>
${tbl(['Family', 'Fields'], [
  ['Resistors, capacitors, inductors', 'Temperature coefficients (tc1, tc2, temp, tnom), voltage coefficient, parasitic series L and parallel C, capacitor leakage and a DC-bias curve, inductor self-resonance and a saturation curve.'],
  ['Sources', 'Damping of a sine source (theta), series resistance of a voltage source, parallel resistance of a current source.'],
  ['Diodes, LEDs, BJTs, MOSFETs, JFETs, IGBTs', 'The full SPICE parameter lists, with temperature, flicker noise, and for IGBTs and MOSFETs the gate and tail charges. An LED has a forward-current curve.'],
  ['Op-amps, comparators, references, regulators', 'Offset drift, bias current, CMRR and PSRR, rail headroom, a comparator’s delay against overdrive, a reference’s voltage against temperature, a regulator’s soft start, foldback and the output-capacitor loop, and white noise.'],
  ['Junction self-heating', 'A thermal resistance (<code>rth_ja</code>, or <code>rth_jc</code> plus <code>rth_ca</code>, in K/W) under <b>Self-heating</b> makes a diode, LED, BJT, MOSFET, JFET, IGBT, regulator, op-amp or reference heat with its own power. The operating point and a transient without a thermal capacitance <code>cth</code> find the temperature where heat and temperature agree. With <code>cth</code> the temperature follows the power with that time constant. <code>tamb</code> is the ambient, and the inspector shows the live junction temperature. A part without a thermal resistance is unchanged.'],
  ['POLY sources', 'The controlled sources E, G, H and F take a <code>poly</code> list of coefficients, as a SPICE POLY source does. One control uses the usual four pins. Two to four controls use the variants <i>poly2</i> to <i>poly4</i>. The export writes <code>POLY(n)</code> lines.'],
  ['AC magnitude of a source', '<code>ac_mag</code> (1) and <code>ac_phase</code> (0°) set the drive when that source is the one an AC analysis sweeps. Noise, loop gain and pole-zero ignore them on purpose, as ngspice does, because their results are per unit of the source.'],
  ['Power MOSFET curves', 'Rds(on) against temperature and gate charge as curves in the curve editor. The model fits its temperature coefficients and capacitances to the points.'],
  ['Logic and timers', 'Propagation delays, input thresholds with hysteresis, output levels and input capacitance, and the 555’s divider, thresholds, output drop and discharge resistance.'],
])}
<p>Every key with its unit and default is in <code>docs/DEVICES.md</code> and <code>docs/DEVICES_EXT.md</code>, and the chapters on devices list the main ones.</p>
<p><b>Values that act.</b> From 0.8.0 these datasheet values change the simulation as the datasheet says, each checked against ngspice, a closed form or the datasheet:</p>
${tbl(['Part', 'What the value does'], [
  ['Ceramic capacitor', '<code>dc_bias</code> and <code>vrated</code> lower the capacitance with the DC voltage across it.'],
  ['Trimmer capacitor', 'C = <code>cmin</code> + <code>pos</code> (<code>cmax</code> - <code>cmin</code>).'],
  ['Inductor', 'With <code>isat</code> the inductance falls as L / (1 + (i / isat)²).'],
  ['CD4000 logic', 'A chip with supply pins takes its delay, edges and output resistance from its supply, so it slows at 5 V and speeds up at 15 V.'],
  ['74LS logic', 'The high level is the datasheet\'s Vcc - 1.5 V, not the full supply.'],
  ['Instrumentation and difference amplifier', 'The offset voltage is added, as on the op-amp.'],
  ['OTA', 'The output resistance follows 1 / Iabc, so at Iabc = 0 the output leaks next to nothing, as the LM13700 datasheet says.'],
  ['LDR', 'R = min(r_dark, r10 (lux / 10)^-gamma).'],
  ['CAN and RS-485 drivers', 'About 2 V differential into 60 Ω and 54 Ω, inside ISO 11898-2 and TIA-485.'],
  ['Power MOSFET and IGBT', 'A typed Rds(on) counts. An off IGBT shows its Cres, and the Vce(sat) helper includes the channel drop.'],
  ['Power block', 'A block placed or imported with a variant and no kind (a buck) runs as that variant, and the Inspector shows its fields.'],
  ['State machine, dead time, fuse', 'A fresh state machine with no states sits in one idle state with its outputs low. A dead-time generator starts with outB set by the operating point. No fuse opens at the operating point: an overloaded fuse blows in the transient.'],
  ['Self-heating with cth', 'The temperature follows the power at every step, however small the step.'],
  ['Relay', 'Operate and release time are the datasheet times (' + ref('dev-other#Relays') + ').'],
])}
<h3>Groups, reset and nudging</h3>
${fig('insp-groups', 'A square source with its parameters in groups. Each heading has a short summary, and a changed value has a reset button beside its label.', 'narrow')}
<p>A part with four or more fields gets headings, so a long list reads in pieces. A source has <b>Levels</b>, <b>Timing</b> and <b>Edges</b>, and each heading shows a summary at its right, such as <i>0 V to 5 V</i> or <i>82 kHz, 81.9 % duty</i>. An op-amp has <b>Speed</b> and <b>DC</b>, a regulator <b>Output</b> and <b>Limits</b>, the PWM generator <b>Ramp</b> and <b>Output</b>, a controller <b>Converter</b>, <b>Pins</b> and <b>Outputs</b>, and a transformer <b>Core</b>, <b>Saturation</b>, <b>Core loss</b>, <b>Copper</b> and <b>Readouts</b>. A heading is never empty, and a resistor, a DC source or a diode has none, so they look as before. The main field and its slider stay at the top. Every slider, switch and preset menu is where it was.</p>
<p>A value that differs from the part\'s default has a small <b>reset</b> button beside its label. The default is the value the part is placed with. Click it and the field goes back, as one undo step. With several parts selected it resets all of them in the same step. A part with a vendor model has no reset, because its values belong to the model. <b>All N parameters</b> keeps its own reset.</p>
<p>Click into a number field and press ${k('Up')} or ${k('Down')} to move the value to the next step: 81.9 % becomes 82 %. ${k('Shift')} moves ten steps, and ${k('Ctrl')} moves a tenth of a step. The value stays inside the field\'s limits and never crosses zero. While the field is in use, a line under it shows the keys and the default, for example <i>Up Down one step · Shift x10 · Ctrl fine · default 1 kHz</i>. The same keys work in <b>All N parameters</b>, without the line.</p>
<h3>Typing numbers</h3>
<p>Every number field in BetterSPICE uses one parser.</p>
${tbl(['You type', 'Value', 'Rule'], [
  ['<code>4700</code>, <code>4.7e3</code>', '4700', 'Plain numbers and exponents.'],
  ['<code>4.7k</code>, <code>4k7</code>', '4700', 'An SI prefix, which can stand in for the decimal point.'],
  ['<code>2u2</code>, <code>2.2u</code>, <code>2.2µ</code>', '2.2 x 10<sup>-6</sup>', 'u, U, µ and μ all mean micro.'],
  ['<code>1R5</code>', '1.5', 'R as the decimal point.'],
  ['<code>10m</code>', '0.01', 'm is milli.'],
  ['<code>1M</code>, <code>1meg</code>, <code>1Meg</code>', '1 000 000', 'M and meg in any case are mega.'],
  ['<code>100n</code>, <code>47p</code>, <code>1f</code>', '100 x 10<sup>-9</sup> …', 'n, p, f. Also T and G.'],
  ['<code>10 kΩ</code>, <code>5V</code>, <code>1kHz</code>', '10 000, 5, 1000', 'Spaces and a trailing unit are ignored.'],
  ['<code>1,5</code>, <code>1.2.3</code>, <code>12/3</code>', 'refused', 'A comma decimal, two points or arithmetic are errors, never a silent zero.'],
  ['<code>4k7x</code>, <code>1meter</code>', 'refused', 'Junk after the number is refused with the field\u2019s message. Units after the number (Ω, ohm, F, H, V, A, W, Hz, s, %, °, dB) and the field\u2019s own unit are fine.'],
])}
<p><b>Values written as text in a file.</b> A circuit file can hold a value as text when an AI agent or a person writes the file by hand (<code>"r": "4k7"</code>). The simulation reads such text the SPICE way, as ngspice does: <code>M</code> and <code>m</code> are milli, <code>meg</code> is mega, <code>4k7</code> reads as 4k and <code>2.2 k</code> as 2.2. The schematic label, the inspector, Measurements and the value editor show the value that is simulated, not what the table above would make of the same text, so a part never shows a value it does not run with. Text that is not a number is shown as written. A change made by an agent or by the command line stores a numeric parameter as a number (<code>10n</code> is saved as <code>1e-8</code>) and refuses text that is no number, with a message that says how to write it.</p>
<p>While you edit, the value is written the short way, <code>4.7k</code> or <code>100n</code>, with the unit as a muted tag inside the field, so what you see is what you type. Leaving a field you didn't change adds no undo step. A fraction with no unit reads plainly (<code>0.75</code>). dB, degrees and percent never take prefixes.</p>
${tbl(['Key or gesture', 'In a number field'], [
  [k('Enter'), 'Applies the value. In a text field (the ground name) too.'],
  [k('Esc'), 'Cancels and puts the old value back.'],
  [k('Tab'), 'Applies, then moves to the next field.'],
  [k('Up') + ' / ' + k('Down'), 'In the inspector and in All N parameters: moves to the next step, 4.7 k to 4.8 k and 81.9 % to 82 %. ' + k('Shift') + ' moves ten steps and ' + k('Ctrl') + ' a tenth of a step. Some fields step linearly (a wiper by 0.01, ADC bits by 1). Other number fields, such as the ones in the toolbar and the setup, step the second significant digit, ' + k('Shift') + ' the third digit and ' + k('Ctrl') + ' a whole decade.'],
  [act('Alt + mouse wheel') + ' over a field', 'The same as Up and Down.'],
  [k('PageUp') + ' / ' + k('PageDown'), 'Jumps to the next or previous standard value.'],
  ['The small chevron at the right of the field', 'Opens the list of standard values with the nearest one marked. ' + k('Up') + ', ' + k('Down') + ', ' + k('Home') + ', ' + k('End') + ', ' + k('Enter') + ' and ' + k('Esc') + ' work in it.'],
  [act('Drag a label sideways'), 'Scrubs the value: 6 pixels per step, ' + k('Shift') + ' for finer steps, held inside the field\u2019s limits. The whole drag is one undo step, also with several parts selected.'],
])}
${fig('insp-presets', 'The standard values of a resistor: E12 values around the present one, the nearest marked.', 'narrow', { crop: undefined })}
${tbl(['Field', 'Standard values'], [
  ['Resistance', 'E12 (1.0, 1.2, 1.5 … 8.2) in each decade.'],
  ['Capacitance, inductance', 'E6 over the decade below, the value\u2019s own decade and the decade above.'],
  ['Supply and source voltages', 'DC source, pulse and square high levels, logic supply, regulator output, reference voltage, battery voltage: the common rails (1.8, 3.3, 5, 12 V …).'],
  ['Frequency', 'Sine, function generator, PWM and controller rate.'],
  ['Others', 'Battery capacity, fuse trip currents, Zener voltages, op-amp gain-bandwidth and BJT beta.'],
])}
<p>A value the part can't take is refused as you type, with a red line under the field that says why. The old value stays.</p>
${tbl(['Refused', 'Message'], [
  ['<code>abc</code>', '<i>"abc" is not a value: try 4k7, 10u, 1meg</i> (with the field\u2019s unit).'],
  ['Zero or below, for resistance, capacitance, inductance, frequency and period', '<i>must be above zero</i>'],
  ['A negative ESR, series resistance, delay, rise or fall time', '<i>cannot be negative</i>'],
  ['A wiper outside 0 to 1', 'Held inside the range.'],
  ['2.5 for ADC bits or a cell count', '<i>must be a whole number</i>'],
])}
<p>A field can also be empty on purpose. An empty field with a grey hint, such as <i>auto</i> or <i>from the operating point</i>, means the key isn't set and the simulation uses its own rule. Type a number to override it. Clear the field, or type <code>auto</code>, to go back. A diode\u2019s breakdown voltage takes <code>∞</code> or an empty field for no breakdown.</p>
${caution('M is mega here, milli in SPICE files.', 'In BetterSPICE fields <code>1M</code> is one million. In a netlist, a vendor model file and on the <code>bspice</code> command line, <code>M</code> means milli. Type <code>1Meg</code> and you get a million everywhere.')}
${caution('Mils.', 'The inspector does not know mil: <code>10mil</code> reads as 10 milli, 0.01. Type 0.254 mm as <code>254u</code> instead. The circuit file and the command line do accept <code>10mil</code> as 254 µm.')}
<h3>Sliders</h3>
<p>The main field of a part has a slider under it, and so does any field you gave a range. For every other number, a small slider button beside its label shows the slider on demand, and BetterSPICE remembers it for that part type and field. On sources the slider sits on the field that matters: pulse and square High, sine Amplitude, generator Frequency, battery charge. Square and pulse sources also show sliders for frequency, duty cycle, rise time and fall time (a pulse source for its period and width), and sine sources for frequency, phase and DC offset. The small slider button beside a label still hides one. Drag it and the running circuit follows, at most once per screen frame. The whole drag is one undo step. Under the slider:</p>
${fields([
  ['Min', 'number', 'see below', 'The left end of the slider. Negative values are allowed. It reads as quiet text until you hover it.'],
  ['Max', 'number', 'see below', 'The right end.'],
  ['Log', 'on or off', 'on for wide positive ranges', 'Equal steps per decade instead of equal steps. Needs Min and Max on the same side of zero.'],
])}
<p>The range belongs to that part until you delete it. It stays when the slider moves, when you select the part again, through Undo and Redo, in the saved file and in a copy of the part. Setting it is not an undo step, and a new part starts with the default range.</p>
${fig('insp-slider-range', 'A DC source with its Voltage slider set to -10 V to 30 V: the range stays with the part through slider moves, Undo and Redo, saving and copying.', 'narrow', { width: 62 })}
<p>The default range is the parameter\u2019s own range where it has one, logarithmic when it spans 100:1 or more. Signed quantities such as volts and amps get a range around zero (a signed value at 0 gets ±10 V), percentages 0 to 1, angles -180° to 180°, and anything else one tenth to ten times the value. A start delay (the sine, square, pulse and function generator <b>Start delay</b>, the PWL <b>Time offset</b>) is the exception: its slider spans one period of the source, 0 to 1 / frequency, so on a 100 kHz source it runs from 0 to 10 µs instead of 0 to 1 s. The range you set is saved with the part in the circuit file.</p>
${example('Tune an LED resistor with a slider', ['Open <b>Basics</b> and an LED example, or place a DC source, a resistor and an LED.', 'Select the resistor. Set Min to <code>100</code>, Max to <code>10k</code> and tick Log.', 'Drag the slider and watch the LED and the current in the readouts.'], 'The LED glows brighter as the resistance falls. The Current readout follows the slider.')}
<p>While the circuit runs, a dragged slider, and a number scrubbed by its label, moves the value smoothly in run time. The value goes from where it is to the newest value over the time between two mouse events, instead of jumping once per screen frame, and ends exactly where you stopped. A typed value or an arrow-key step applies at once. The tolerance band follows the same ramp.</p>
<h3>Where parameter values come from</h3>
<p>Every value a part simulates with has a source. The inspector shows the result, and the model dialog shows the source.</p>
${tbl(['Source', 'When', 'Example'], [
  ['Built-in typical value', 'A part placed from a key or a symbol tile, with no model assigned. The inspector says <b>Generic (no vendor model)</b>.', 'A new NPN has bf = 100, is = 10 fA.'],
  ['Vendor model card', 'A discrete model (.model D, NPN, PNP, NMOS, PMOS, NJF, PJF) assigned from the library. The live engine uses the same equations as ngspice for that card.', 'A 2N3904 takes bf, is, vaf and the capacitances from the vendor file.'],
  ['Fitted from the vendor model', 'A vendor subcircuit (op-amp, regulator). The live simulation uses a behavioural model whose parameters were fitted by running the vendor model. Simulate runs the vendor file itself.', 'TLV9062: gbw and slew measured from TI\'s model.'],
  ['Fitted from PSpice', 'A Cadence-encrypted vendor model, measured in PSpice for TI. Approximate in the live simulation. Simulate runs the vendor model itself.', 'A TI LDO whose model only PSpice can read.'],
  ['Quick model', 'You typed datasheet numbers in the Quick model tab and pressed Apply.', 'Vth = 2 V and Rds(on) = 20 mΩ at 10 V become vto and kp.'],
  ['Part file (.bspart)', 'A part made with the Part Wizard. Each value has a minimum, typical and maximum and the datasheet page. The live model uses the typical value, or the middle of min and max.', 'An LDO with V_OUT min 3.234, typ 3.3, max 3.366 V, page 4.'],
  ['Imported board', 'A part read from KiCad or EasyEDA keeps the value printed on the schematic, and the catalog model of the same name where one is found.', '10k on the KiCad symbol becomes r = 10 kΩ.'],
  ['You', 'Typed in the inspector, in place on the canvas, with a slider, in the All parameters tab, or by an AI agent.', ''],
])}
<p>The device chapters of Part VI, from ${ref('dev-passive')} on, list every parameter of every device with its default, unit, range and source.</p>
<h3>Live values</h3>
<p>Under the Voltage, Current and Power readouts, <b>Live values</b> lists everything the simulation knows about the selected part, with the run time it shows at the right. Click the heading to fold it, and it stays folded for the next part you select.</p>
${bullets([
  'The part\u2019s own quantities first. A MOSFET shows Vgs, Vds, Id, Ig, its overdrive (Vgs − Vth, from the model\u2019s threshold) and its region: Off, Linear or Saturation (a conducting depletion MOSFET isn\'t Off). A BJT shows Vbe, Vce, Ic, Ib, Ie, β (Ic / Ib) and its region: Off, Active or Saturation. β is left out when the transistor is off. A diode or LED shows Vf and If, an IGBT Vge, Vce and Ic, and a JFET Vgs, Vds and Id.',
  'ICs show what matters for them. An op-amp: Vin+ − Vin−, Vout, Iout and the headroom to the rails. A comparator: its output state. A power block: Vin, Vout, Iout, Iin, efficiency and dissipation. A reference: Vout, or Vka and Ika for a shunt.',
  'Parts from the extended library (sensors, relays, thermal parts, batteries, chargers) show their readouts under names with units, such as <i>Body temperature (°C)</i> or <i>Resistance</i>. Hold the pointer over one for the raw key.',
  'Power: the sum of V·I over its pins. Negative means the part delivers power, as a source does.',
  'The voltage and the current at every pin, named as on the symbol (V d, I g ...). A current is positive into the part.',
])}
<p>The readouts change 10 times a second. <b>Update</b> in the Measurements header sets it to 4, 10 or 30 times a second for Measurements, the inspector and the probe tags, and BetterSPICE remembers the choice. While the simulation is paused, put the scope\u2019s playhead on an earlier moment (drag it, or type a time in <b>Go to</b>): the inspector, Measurements and the values on the probe tags show that moment, also inside a sheet. Press Run to go back to live values.</p>
<h3>All parameters</h3>
<p>The inspector shows the main parameters. <b>All N parameters</b> in its Model section opens the <b>All parameters</b> tab of the model dialog, which lists every parameter the part\u2019s model reads, with the value the simulation uses. ${ref('models#All parameters tab')} describes it. A value you haven't set shows the engine\u2019s own default for that part, so what you read is what is simulated.</p>
<h3>Measurements</h3>
${fig('measurements', 'The Measurements panel.', 'narrow')}
<p>The Measurements panel under the inspector lists every part except ground, with its value and its live voltage, current and power. The numbers change 10 times a second, or as set with <b>Update</b> in its header (4/s, 10/s or 30/s). While paused, they show the moment under the scope's playhead, so scrubbing the scope scrubs this table too. Parts inside sheets carry the sheet prefix. Click a row to select the part on the canvas. The view pans to it if it's off screen. A filter box narrows the list, and the Part, V, I and P column heads sort it. Long values stay on one line, with the full text on hover. The panel says <b>Live</b> or <b>Paused</b>, and its top edge can be dragged to make it taller. The list scrolls smoothly even with thousands of parts.</p>
`;

export { drawing, sheets, library, inspector };
