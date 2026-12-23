// Part V and VI reference chapters: file formats, AI agents, the command line, diagnostics, environment variables.
import { tbl, k, note, bullets, steps, example, fields, code, ref, esc, fig, m } from '../lib.mjs';

// ------------------------------------------------------------------ files and formats
export const files = () => `
<p>BetterSPICE keeps everything in plain JSON text files that you can read, diff and keep in version control. All three formats are UTF-8. A file saved by Notepad with a byte-order mark opens normally. UTF-16, binary files and files over 64 MB are refused with a message that names the cause. Keys BetterSPICE doesn’t know are kept when a file is saved, so other tools can store their own data.</p>
${tbl(['Extension', 'What it is', 'Opened by'], [
  ['<code>.bsc</code>', 'A circuit', 'Double-click, ' + m('File', 'Open') + ', the command line, AI agents'],
  ['<code>.bspart</code>', 'A part: identity, datasheet values, pins, optional symbol and SPICE model', 'Double-click (adds to My parts), the Part Wizard, <code>bspice parts</code>'],
  ['<code>.bssym</code>', 'A schematic symbol', 'Double-click (adds to My parts), the symbol editor'],
  ['<code>.cir</code>', 'An ngspice netlist, written by Export SPICE netlist', '<code>bspice ngspice</code>, ngspice'],
  ['<code>.verify.json</code>', 'The settings of a verification circuit', '<code>bspice verify</code>'],
])}
<h3>Saving</h3>
${bullets([
  'Save writes to a temporary file first and then replaces the old one, so a crash cannot leave a half-written circuit.',
  'The desktop app watches the open file: if another program changes it (an AI agent, a text editor or git), the circuit reloads in place as one undo step, and the changed parts flash. Its own saves aren’t reloaded.',
  'Hierarchical sheets are stored inside the circuit file, or as separate files next to it.',
  'Custom symbols and part files a circuit uses are copied into it, so it opens on another computer.',
])}
<h3>Circuit files (.bsc)</h3>
${tbl(['Key', 'Type', 'Meaning'], [
  ['<code>bsc</code>', '1', 'Format version. Required.'],
  ['<code>name</code>, <code>description</code>, <code>category</code>', 'text', 'Title, a line saying what to watch, and the examples category.'],
  ['<code>sim</code>', 'object', 'Simulation settings, see below.'],
  ['<code>parts</code>', 'list', 'The components.'],
  ['<code>wires</code>', 'list of [x1, y1, x2, y2]', 'Wire segments in grid units. Only their ends connect.'],
  ['<code>labels</code>', 'list of {name, at}', 'Net labels. The same name is the same net on a sheet.'],
  ['<code>power</code>', 'list of {net, at, style}', 'Power flags, global by name. style: bar, arrow, gnd, chassis.'],
  ['<code>globals</code>, <code>ports</code>', 'list of {name, at}', 'Global labels, and sheet ports inside a child sheet.'],
  ['<code>probes</code>', 'list', 'Scope probes: {label, kind (v, vd or i), at, ref, part, pin, scope, color, value, tag}. <code>value: true</code> shows the live value in the probe\u2019s tag. <code>tag: [dx, dy]</code> is where the tag sits, in grid units from the probed point (absent: beside the probe). <code>color</code> is the trace colour.'],
  ['<code>graphics</code>', 'list', 'Text, lines, rectangles, circles, arcs, polylines. No electrical meaning.'],
  ['<code>sheets</code>', 'list', 'Hierarchical sheets: {id, name, file or doc, at, size, pins}.'],
  ['<code>buses</code>, <code>busEntries</code>', 'list', 'Drawing aids. They never connect.'],
  ['<code>symbols</code>, <code>partDefs</code>', 'object', 'Custom symbols and part files embedded in the circuit.'],
])}
${tbl(['sim key', 'Meaning'], [
  ['<code>dt</code>', 'The live engine\'s maximum timestep in seconds.'],
  ['<code>speed</code>', 'The starting timebase: simulated seconds per real second.'],
  ['<code>start</code>', '<code>"rest"</code>: the live simulation starts at 0 V with capacitors empty (power-on). Absent or <code>"op"</code>: it starts from the DC operating point. New circuits write <code>"rest"</code>. Simulate > Start at rest (power-on) toggles it. The live simulation only: Simulate doesn’t use it.'],
  ['<code>vRange</code>', 'The voltage at which wire colours are full.'],
  ['<code>simulate</code>', '{stop, maxStep, method, uic, options}: the Transient setup, also used by <code>bspice tran</code>. <code>method</code> is trap, gear or be. <code>uic: true</code> always starts from 0 V. <code>options</code> is a string of ngspice <i>name=value</i> options (' + ref('accurate#Settings saved in the circuit') + ').'],
  ['<code>ac</code>', '{source, fStart, fStop, ppd, out}: the AC setup.'],
])}
<p>A part is <code>{id, type, variant, pins, p}</code>: the designator, the device type, the symbol variant, its pin points in the order the device lists them, and its parameters in SI units. A part can also have <code>sliders</code> (the inspector slider ranges), <code>symbol</code> and <code>symPins</code> for a custom symbol. Model references live in <code>p</code>: <code>model</code>, <code>lib</code>, <code>libSource</code>, <code>modelId</code>, <code>modelLine</code>, <code>pinmap</code>.</p>
<p>A microcontroller (<code>mcu</code>) keeps its program in <code>p.code</code>, as text in the MCU language (${ref('mcu')}). Its pins come from the <code>pin</code> and <code>bus</code> lines of that text, and the part\u2019s <code>pins</code> are laid out again when the code changes. The memory, flash and RTC chips and the USB-UART bridge are <code>chip</code> parts with the variants <code>eeprom</code>, <code>spi_flash</code>, <code>rtc</code> and <code>usb_uart</code>. The bridge keeps its settings in <code>p.baud</code>, <code>p.send</code>, <code>p.send_at</code>, <code>p.eol</code>, <code>p.dtr</code>, <code>p.rts</code> and <code>p.flow</code>. A battery keeps its chemistry in <code>variant</code> and its start in <code>soc</code>.</p>
${tbl(['Part (type)', 'Pins', 'Keys in <code>p</code>'], [
  ['PWL source (<code>vpwl</code>)', '+, -', '<code>points</code> [[t, v], …] in s and V. <code>td</code>, the time offset in s (default 0). <code>r</code>, the repeat time in s, a time before the last point (absent: the points play once, 0: the whole list repeats). SPICE <code>PWL(…) r=… td=…</code>.'],
  ['Voltage-controlled sources (<code>vcvs</code>, <code>vccs</code>)', '+, -, c+, c-', '<code>gain</code> (V/V), <code>gm</code> (S).'],
  ['Current-controlled voltage source (<code>ccvs</code>)', '+, -, s+, s-', '<code>rt</code> in Ω (default 1000). The current into s+ and out of s- is sensed. SPICE <code>H</code> with a 0 V source.'],
  ['Current-controlled current source (<code>cccs</code>)', '+, -, s+, s-', '<code>gain</code> in A/A (default 1). SPICE <code>F</code> with a 0 V source.'],
  ['Pulse source (<code>vpulse</code>)', '+, -', '<code>v1</code>, <code>v2</code>, <code>delay</code>, <code>rise</code>, <code>fall</code>, <code>width</code>, <code>period</code>. Times are 0 or more. Edges and width longer than the period warn <code>W_PARAM</code>.'],
  ['Digital filter, lookup table, state machine (<code>filter</code>, <code>lut</code>, <code>fsm</code>)', 'in, out, gnd; in0 …, out0 …, gnd', '<code>coeffs</code>, <code>table</code> [[in, out], …], <code>states</code> [{name, out}], <code>transitions</code> [{from, to, after, when}], <code>initial</code>. The inspector edits them as tables.'],
  ['MCU (<code>mcu</code>)', 'from the code', '<code>code</code>. A complementary output is declared in it: <code>pin LO complement HI dead 200ns</code>.'],
], 'fields')}
<p> A sine source can carry <code>delay</code>. A sheet made with <b>Edit subcircuit</b> is an ordinary entry in <code>sheets</code>, with the inside in <code>doc</code>.</p>
${code(`{
  "bsc": 1,
  "name": "RC step",
  "sim": { "simulate": { "stop": 0.005, "maxStep": 1e-5 } },
  "parts": [
    { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 6]], "p": { "v": 1 } },
    { "id": "R1", "type": "res", "pins": [[0, 0], [6, 0]], "p": { "r": 1000 } },
    { "id": "C1", "type": "cap", "pins": [[6, 0], [6, 6]], "p": { "c": 1e-6 } },
    { "id": "GND", "type": "gnd", "pins": [[3, 6]] }
  ],
  "wires": [[0, 6, 3, 6], [3, 6, 6, 6]],
  "labels": [{ "name": "OUT", "at": [6, 0] }]
}`)}
<h4>How nets are formed</h4>
${bullets([
  'Pins, wire ends, labels, flags and ports on the same grid point are one net. A point in the middle of a wire doesn’t connect. The editor splits the wire at a T.',
  'Labels, flags and ports with the same name join. Global labels and power flags join across sheets, labels and ports only within their sheet.',
  'Ground is every gnd part, a flag with style gnd or net GND, and a label named GND or 0.',
  'Net names come from labels and flags. Unnamed nets are named after their first point, like <code>N@12,4</code>. Inside sheets names get the sheet prefix, <code>S1/</code>.',
  'Pin currents are measured into the part.',
])}
<h3>Part files (.bspart)</h3>
<p>A part file describes a real part from its datasheet. Every value has its minimum, typical and maximum where the datasheet gives them, its unit, its test conditions and the page it came from.</p>
${tbl(['Section', 'Contents'], [
  ['<code>bspart</code>', '"1.0". Must be the first key.'],
  ['<code>kind</code>', 'The template, for example <code>regulator.ldo</code>. It decides the device type and the fields (' + ref('templates') + ').'],
  ['<code>identity</code>', 'mpn (required), manufacturer, family, description, aliases, lifecycle, tags.'],
  ['<code>package</code>', 'name, mounting (smd, tht, chassis, module), pins (number, name, function), fields.'],
  ['<code>electrical</code>, <code>noise</code>, <code>thermal</code>', 'The values. Each one: min, typ, max, unit, conditions, source {page, table, row, figure}, unverified, note.'],
  ['<code>curves</code>', 'Points read from datasheet graphs, sorted by x.'],
  ['<code>model</code>', 'live (device, variant, parameters that override the derived ones, pin map) and spice (file, sha256, name, type, dialect, pins, encrypted).'],
  ['<code>provenance</code>', 'datasheet (file, sha256, url, revision, date), author, created, tool, verified_by, notes.'],
  ['<code>symbol</code>', 'An optional custom symbol, as in a .bssym.'],
])}
${code(`"vdo": { "typ": 0.25, "max": 0.4, "unit": "V",
         "conditions": { "iout": 0.6, "ta": 25 },
         "source": { "page": 4, "table": "Electrical Characteristics", "row": "Dropout Voltage" } }`)}
<p>Rules: units are SI base units (store 0.25 V, never 250 mV), min ≤ typ ≤ max, every value inside its field\'s sanity range, pin numbers unique, every simulation pin on a package pin. A bare number is shorthand for a typical value. The live model uses the typical value, or the middle of min and max. <code>bspice parts validate</code> checks a file and names every problem, for example <i>"electrical.vout: min 3.4 V is greater than typ 3.3 V, expected min ≤ typ ≤ max"</i>. A template\'s TODO placeholders give <code>E_PART_TODO</code> until they are filled.</p>
<h3>Symbol files (.bssym)</h3>
<p>Symbols are outlines on the 20 px grid, with the origin near the body centre and y pointing down. Pin connection points are whole grid units, drawings can use tenths.</p>
${tbl(['Key', 'Meaning'], [
  ['<code>bssym</code>', '1, in standalone files.'], ['<code>id</code>', 'Lower-case letters, digits, dots, dashes and underscores. Parts refer to it by id.'],
  ['<code>name</code>, <code>description</code>, <code>title</code>, <code>titleAt</code>', 'Library text, and the bold title in the body.'], ['<code>body</code>', '[x0, y0, x1, y1]: the body box.'],
  ['<code>pinNames</code>, <code>pinNumbers</code>', 'inside or hidden, outside or hidden.'],
  ['<code>pins</code>', '{name, number, at, side (l, r, t, b), role, length, shape, hideName}.'],
  ['<code>graphics</code>', 'line, polyline, rect, circle, arc, text, with width and dash. No fills.'],
  ['<code>variants</code>', 'Alternative drawings a part picks with symVariant.'],
])}
${code(`{ "bssym": 1, "id": "ap2112", "name": "AP2112 LDO", "body": [-3, -2, 3, 2], "title": "AP2112",
  "pins": [
    { "name": "VIN",  "number": "1", "at": [-5, -1], "side": "l", "role": "power_in" },
    { "name": "EN",   "number": "3", "at": [-5,  1], "side": "l", "role": "in" },
    { "name": "GND",  "number": "2", "at": [ 0,  4], "side": "b", "role": "power_in" },
    { "name": "NC",   "number": "4", "at": [ 5,  1], "side": "r", "role": "nc" },
    { "name": "VOUT", "number": "5", "at": [ 5, -1], "side": "r", "role": "power_out" } ] }`)}
`;

// ------------------------------------------------------------------ AI agents
const TOOLS = [
  ['open_circuit', 'path or json', 'Opens a circuit, like File, Open.'], ['get_circuit', '', 'The circuit, the file, the selection and the view.'],
  ['save_circuit', 'path', 'Saves it.'], ['apply', 'ops', 'Applies a list of edits as one undo step.'],
  ['add_part', 'type, id, at, rot, mirror, variant, pins, p', 'Places a part. With p.modelId it takes the catalog model\'s live values.'],
  ['add_wire', 'a, b, via', 'Draws a wire. A diagonal becomes two segments.'], ['set_param', 'id, key, value', 'Sets a parameter, the variant or the designator.'],
  ['delete', 'ids', 'Deletes elements.'], ['move', 'ids, dx, dy', 'Moves elements, wires follow.'],
  ['select', 'ids', 'Selects in your view (app only).'], ['view_focus', 'ids or points', 'Pans your view there, unless you turned Follow AI off (app only).'],
  ['view_set', 'zoom, center', 'Sets your view (app only).'], ['open_panel', 'name', 'inspector, diagnostics, activity, scope, bode, fft, examples, palette, wizard, simsetup, about, shortcuts (app only).'],
  ['set_mode', 'mode', 'schematic, analysis or split (app only).'], ['show_trace', 'probe', 'Shows a probe\'s trace (app only).'],
  ['annotate', 'at, text', 'Pins a note on the schematic (app only).'], ['run_live', 'speed', 'Runs the live simulation (app only).'], ['pause', '', 'Pauses it (app only).'],
  ['simulate', 'analysis, stop, maxStep, source, out, at, fStart, fStop, ptsPerDec, start, step', 'Runs op, tran, ac, dc, noise, pz or loopgain, with ngspice or PSpice for vendor models, and returns the signals and measurements. noise and pz need out, the output net. loopgain needs at, the break point. An engineering text value such as 10m is taken.'],
  ['run_analysis', 'as simulate, plus out, all, start', 'Runs the analysis in the Analysis view you see.'],
  ['get_measurements', 'names', 'Live probe values and min, max, mean, RMS, peak to peak and final of the last run.'],
  ['get_waveform', 'name, maxPoints, from, to', 'A signal\'s data, thinned to maxPoints (500).'], ['get_diags', '', 'The diagnostics.'],
  ['screenshot', '', 'A picture of your canvas, or a render when there’s no window.'],
  ['list_parts', 'query', 'Part files in the parts library.'], ['parts_list', 'query, kind, source', 'My parts and the part library.'], ['parts_get', 'id', 'One part or symbol with its data.'],
  ['create_part', 'bspart, replace', 'Validates a part file and saves it to My parts and the circuit.'], ['create_symbol', 'symbol, replace', 'Saves a symbol.'],
  ['place_part', 'partRef, at, rot, mirror, id, p', 'Places a part from My parts or the library (app only).'], ['symbols_list', 'builtin', 'The symbols, and optionally the built-in ones.'],
  ['list_examples', 'query, category, offset, limit', 'The example circuits.'], ['open_example', 'path or name, newTab', 'Opens an example as an unsaved copy, in a new tab unless the current one is empty.'],
  ['import_file', 'path or name and base64, flat, addSupplies, open', 'Imports a KiCad or EasyEDA Pro file.'],
  ['get_report', 'out, fftProbe, maxChars', 'Writes the HTML report and returns its text.'], ['verify_circuit', '', 'Compares the engine with ngspice on this circuit.'], ['export_faust', 'method, source, outputs, controls, sr, oversample, opamps, solver, out', 'Writes the circuit as a Faust program (.dsp).'],
  ['report_problem', 'text, kind, circuit, contact, log, send', 'Shows what a problem report or a suggestion would hold. With send it asks you first, and goes only when you accept.'],
  ['get_events', '', 'Events since the last call: edits, selection, view, simulation state, diagnostics, activity.'],
];
export const agents = () => `
<p>An AI agent such as Claude Code works in the same circuit you see, with the same operations as your own clicks, and you watch it happen. It connects through MCP, the Model Context Protocol, with the server <code>bspice mcp</code>. When the desktop app isn’t running, the same tools edit circuit files on disk instead.</p>
<h3>The BetterSPICE skill</h3>
<p>From 1.0.0 <code>bspice mcp</code> also serves a skill, <code>betterspice</code>, through the MCP Skills extension: the rules for your window (a new tab, never over your work), headless runs, numbers with units and the analysis that gave them, the <code>.bsc</code> model and a tested recipe from an empty circuit to a result. Claude Code 2.1.331 or later lists it as <code>bspice:betterspice</code> and loads it when a task fits. <code>BSPICE_MCP_SKILLS=0</code> turns it off.</p>
<p><b>Drawn for you.</b> A circuit an agent builds for your window or your files is drawn with real symbols and wires. One whose parts are joined only by net labels, near or far apart (<code>LABEL_TIE</code>, <code>LABEL_ROUTED</code>), is refused with the fix. Label sketches are fine in a scratch circuit nobody looks at, or when you ask for one. On an empty schematic the run tools answer that there is nothing to run, instead of a missing-ground error.</p>
<h3>Setting up Claude Code</h3>
${code(`claude mcp add bspice -- "C:\\Program Files\\BetterSPICE\\bspice.exe" mcp`)}
<p>Or in an MCP configuration file:</p>
${code(`{ "mcpServers": { "bspice": { "command": "C:\\\\Program Files\\\\BetterSPICE\\\\bspice.exe", "args": ["mcp"],
                     "env": { "BSPICE_AGENT_NAME": "claude" } } } }`)}
${bullets([
  'The app listens on <code>ws://127.0.0.1:47800</code>, on this computer only. <code>BSPICE_PORT</code> changes the port for both the app and the agent.',
  'The agent needs the key in <code>%APPDATA%\\BetterSPICE\\agent-token</code>, which the MCP server reads by itself. Treat it as a secret.',
  'The agent\'s name, shown as <b>AI · <i>name</i></b>, is <code>BSPICE_AGENT_NAME</code>, else the name the agent reports, else <i>agent</i>.',
  'If the app isn’t running, the tools work on files ("headless"). If the app is running but the connection fails, every result carries this note: <i>"Note: this ran headless on files, NOT in the BetterSPICE window: …"</i>',
])}
<h3>What you see while an agent works</h3>
${fig('ai-presence', 'An agent at work: the top bar says what it is doing, its cursor marks the part, and Activity logs each edit.')}
${tbl(['What you see', 'Meaning'], [
  ['<b>Following AI: <i>name</i> · <i>action</i></b>', 'The bar at the top of the canvas names the agent and what it’s doing. Its cursor moves to each part it touches. The bar fades four seconds after its last action.'],
  ['<b>Follow AI</b>', 'The pill appears once an agent has talked to the window in this session; the View menu entry is always there. On by default: your view pans and zooms to what the agent touches. Turn it off (' + k('Ctrl+Shift+F') + ') to keep your view where it’s while its edits still appear.'],
  ['<b>Take over</b> or ' + k('Esc'), 'Stops the agent: its edits are refused for 10 seconds, and Follow AI turns off. Reading tools still work.'],
  ['<b>AI badge</b>', 'In the inspector, on parts an agent changed last.'],
  ['<b>Activity</b>', 'Every edit and run, with the agent\'s name in violet.'],
  ['Pinned notes', 'Violet notes the agent pinned to the schematic. Click to dismiss.'],
])}
<p>Edits by an agent are normal undo steps: ${k('Ctrl+Z')} takes them back. Parts and symbols an agent creates go to My parts.</p>
<h3>In the Claude chat</h3>
${tbl(['What you see', 'Meaning'], [
  ['<b>BetterSPICE card</b>', 'A tool that opens, imports, edits or simulates a circuit shows it as a card in the chat: the schematic, each run’s plot and the parts. <b>Open in BetterSPICE</b> opens it in the app.'],
  ['<b>Long runs</b>', 'Simulate, tolerance, failure estimate, derating, report and verify can run in the background. The chat shows their progress and the result when they end.'],
  ['<b>A question</b>', '<code>bspice mcp</code> asks you before it overwrites a file or changes the circuit open in your window, and asks for the circuit when none is named.'],
  ['<b>Your file</b>', 'An agent can hand over the circuit or import file itself, not a path on your computer.'],
])}
<h3>Every tool</h3>
${tbl(['Tool', 'Arguments', 'What it does'], TOOLS.map(([t, a, w]) => [`<code>${t}</code>`, a ? `<span class="small">${esc(a)}</span>` : '', w]), 'cli')}
<h3>Edits (ops)</h3>
<p>Every change is an op. A list of ops sent with <code>apply</code> is one undo step, and if one op fails, none is applied.</p>
${tbl(['Op', 'Fields', 'Effect'], [
  ['<code>add</code>', 'part {type, id, variant, p, pins or at, rot, mirror, symbol, symPins}', 'Adds a part. A missing or taken id gets the next free one.'],
  ['<code>wire</code>', 'a, b, via (hv or vh)', 'Adds a wire.'], ['<code>move</code>', 'ids, dx, dy', 'Moves elements.'], ['<code>rotate</code>', 'ids, dir', 'Rotates 90°.'], ['<code>mirror</code>', 'ids', 'Mirrors.'],
  ['<code>set</code>', 'id, key, value', 'Sets a parameter (null removes it), the variant, the id, the pins, the slider ranges, or a source type.'],
  ['<code>del</code>', 'ids', 'Deletes elements.'], ['<code>label</code>', 'name, at', 'A net label.'], ['<code>probe</code>', 'probe {label, kind, at or part, scope}', 'A probe.'],
  ['<code>doc</code>', 'key, value', 'name, description, category, or a sim key.'],
  ['<code>power</code>, <code>global</code>, <code>port</code>, <code>graphic</code>, <code>sheet</code>, <code>bus</code>, <code>busEntry</code>, <code>subcircuit</code>', '', 'Flags, labels, ports, drawings, sheets, buses (app only).'],
])}
<p>Coordinates are whole grid units. Element ids: parts by designator, wires <code>w:x1,y1,x2,y2</code>, labels <code>l:name@x,y</code>, probes <code>p:label</code>. Working on files without the app, <code>add</code> with <code>at</code> places two-pin parts and ground by itself. Other parts need explicit pins.</p>
${example('Ask an agent to design a filter', ['Open the app and start Claude Code with the bspice server configured.', 'Ask: <i>"Build a 1 kHz second-order Sallen-Key low-pass with a TL072 and show me its Bode plot."</i>'], 'The presence bar shows each step as the agent places parts, wires them, probes the output and runs the AC sweep in the Analysis view in front of you. Press Esc at any time to take over.')}
<h3>Errors an agent can get</h3>
${tbl(['Code', 'Meaning'], [
  ['-32700, -32600', 'The message isn’t JSON, or not a valid request.'], ['-32601', 'Unknown tool or method.'], ['-32602', 'A missing or wrong argument. The message names it.'],
  ['-32001', 'Not authenticated, or you took over (retry in N seconds).'], ['-32002', 'No BetterSPICE window is connected.'],
  ['-32003', 'The window didn’t answer within 30 s (600 s for simulations).'], ['-32010', 'The tool ran and failed. The diagnostics are attached.'], ['-32603', 'An unexpected failure in the window.'],
])}
<h3>The control API for your own scripts</h3>
<p>Any program can drive the app over WebSocket JSON-RPC 2.0: connect to <code>ws://127.0.0.1:47800/?token=&lt;token&gt;&amp;agent=&lt;name&gt;</code>, call <code>hello</code>, then <code>subscribe</code> to events (<code>circuit.changed</code>, <code>selection.changed</code>, <code>view.changed</code>, <code>sim.state</code>, <code>sim.diags</code>, <code>sim.frame</code> at most ten a second, <code>file.changed</code>, <code>activity</code>), and call the same methods as the tools above. <code>bspice serve</code> runs the same server without a window, for the browser version.</p>
`;

// ------------------------------------------------------------------ command line
export const cli = () => `
<p><code>bspice.exe</code> runs the BetterSPICE engine without a window, with the same circuit files. It’s installed next to the app.</p>
<h3>Conventions</h3>
${tbl(['Topic', 'Rule'], [
  ['Invocation', '<code>bspice &lt;command&gt; [file] [options]</code>. No command prints the usage.'],
  ['Exit codes', '0 success, 1 diagnostics with errors or a failed check, 2 a usage error.'],
  ['Output', 'Results (JSON, CSV, netlists, tables) on standard output. Diagnostics as one JSON object per line. Progress and summaries on standard error.'],
  ['Options', '<code>--name value</code>, <code>--name=value</code> or <code>-o value</code>. Negative numbers work: <code>--start -5</code>. An option a command doesn’t know is an error that lists the ones it does know, never ignored.'],
  ['Numbers', 'SI suffixes f, p, n, u (or µ), m, k, meg, g, t and mil, case-insensitive (so <code>1M</code> is milli, <code>1meg</code> mega). Trailing units are ignored: <code>5ms</code>.'],
  ['Threads', '<code>--threads auto</code> (the default) or <code>--threads N</code> on any command. validate and verify run their files side by side on that many threads, and ngspice runs that overlap go to hidden ngspice worker processes. Auto is every core but one. <code>BSPICE_THREADS=N</code> sets the same thing, and <code>--threads 1</code> makes runs sequential. Results are the same on any thread count (' + ref('accurate#Threads') + ').'],
  ['Engine', 'op, tran, ac, dc, noise, pz and loopgain use the built-in engine. Vendor-model runs in ngspice need export-spice and ngspice, or the app.'],
])}
<h3>Every command</h3>
${tbl(['Command', 'Options', 'What it does'], [
  ['<code>validate &lt;file|folder&gt;…</code>', '', 'Checks circuits without simulating: ground, floating nets, source loops, pins, parameters. A folder is searched for .bsc files. Exit 1 on any error.'],
  ['<code>op &lt;file&gt;</code>', '--out', 'DC operating point: net names, node voltages, pin currents and power per part.'],
  ['<code>tran &lt;file&gt;</code>', '--stop, --max-step, --probes, --out', 'Transient. Defaults from the file\'s sim.simulate, max step stop/1000. <code>--probes</code> takes signal names split at the commas outside brackets (<code>"V(OUT),@M1[rpm]"</code>) and keeps only those signals at every step, in a vendor-model (ngspice) run too (from 1.1.0).'],
  ['<code>ac &lt;file&gt;</code>', '--source, --fstart (1), --fstop (1 MHz), --ppd (20), --out', 'AC sweep: magnitude in dB and phase per signal, relative to a 1 V stimulus on the source.'],
  ['<code>dc &lt;file&gt;</code>', '--source, --start, --stop, --step, --out', 'DC sweep of a source.'],
  ['<code>render &lt;file&gt;</code>', '--png (required), --scale (20)', 'A PNG picture of the schematic.'],
  ['<code>export-spice &lt;file&gt;</code>', '-o', 'An ngspice netlist, every model parameter written out.'],
  ['<code>report-problem --text &lt;file&gt;</code>', '--kind, --circuit, --contact, --log, --send', 'Reports a problem or suggests a feature. Prints what would be sent and asks (' + ref('window#Report a problem') + ').'],
  ['<code>export-faust &lt;file&gt;</code>', '--method, --source, --output, --controls, --sr, --iters, --oversample, --opamps, --solver, --fmax, --list, -o', 'A Faust program (.dsp) of an audio circuit: sos (small-signal), dk (nonlinear, pots as sliders) or wdf (wave digital filter).'],
  ['<code>verify-faust &lt;folder|file&gt;</code>', '', 'Checks each Faust export against the engine (AC, transient, slider positions). Exit 1 on any failure.'],
  ['<code>ngspice &lt;netlist&gt;</code>', '--analysis, --out', 'Runs a netlist in the bundled ngspice.'],
  ['<code>verify &lt;folder|file&gt;</code>', '--html, --json, --failures, --all, --grid union|ngspice', 'Runs circuits in BetterSPICE and ngspice and compares every signal. Exit 1 on any failure.'],
  ['<code>verify-vendor</code>', '--models, --html', 'Checks vendor model conversion and pin mapping against direct ngspice runs.'],
  ['<code>verify-approx</code>', '--models, --json', 'Measures the behavioural models against reference circuits.'],
  ['<code>verify-status</code>', '', 'The verification status of every device type, as JSON.'],
  ['<code>report &lt;file&gt;</code>', '--html, --fft, --svg', 'The self-contained HTML report.'],
  ['<code>import &lt;file&gt;</code>', '--out, --report, --no-supplies, --flat, --schematic, --quiet', 'KiCad or EasyEDA Pro to .bsc.'],
  ['<code>parts list [folder]</code>', '--query', 'Lists part files.'],
  ['<code>parts show &lt;file|MPN&gt;</code>', '', 'Prints a part file and its problems.'],
  ['<code>parts validate &lt;file|folder&gt;…</code>', '', 'Checks part files.'],
  ['<code>parts new --template &lt;kind&gt;</code>', '-o', 'A new part file with TODO markers and datasheet hints.'],
  ['<code>parts quick &lt;kind&gt; key=value…</code>', '', 'Fits model parameters to datasheet numbers.'],
  ['<code>parts quick defaults &lt;type&gt; [variant]</code>', '', 'The typical values of a device type.'],
  ['<code>tline-calc &lt;variant&gt; key=value…</code>', '--diff, or &lt;file&gt; --part', 'The transmission line calculator.'],
  ['<code>models …</code>', '', 'The model catalog tools (' + ref('catalogue#Commands for the catalog') + ').'],
  ['<code>mcp</code>', '', 'The MCP server for AI agents.'],
  ['<code>serve</code>', '--port (47800)', 'The control API without a window, for the browser version.'],
  ['<code>help</code>, <code>version</code>', '', 'Usage and version.'],
], 'cli')}
<h3>Examples</h3>
${code(`bspice validate examples
bspice op examples\\basics\\voltage-divider.bsc
bspice tran examples\\basics\\rc-charge.bsc --stop 10m --max-step 10u --out run.csv
bspice ac filter.bsc --source V1 --fstart 10 --fstop 100k --ppd 50 --out bode.csv
bspice dc divider.bsc --source V1 --start 0 --stop 5 --step 0.1
bspice render board.bsc --png board.png --scale 30
bspice export-spice rc.bsc -o rc.cir
bspice ngspice rc.cir --analysis ".tran 1u 5m" --out ng.csv
bspice report psu.bsc --html psu-report.html
bspice import board.kicad_sch --out board.bsc --report import.json
bspice parts new --template ldo -o ap2112.bspart
bspice parts validate parts\\library
bspice parts quick diode vf=0.7 if=10m
bspice tline-calc microstrip w=3m h=1.6m er=4.5 len=0.1
bspice verify verification\\circuits --html verification\\report.html`)}
<h3>Output formats</h3>
<p><b>--out</b> omitted or <code>json</code> prints JSON, <code>csv</code> prints CSV, and anything else is a file name (CSV when it ends in .csv). A transient\'s CSV has a time column and one column per signal, <code>V(net)</code> and <code>I(part)</code>. An AC CSV has frequency and a dB and degrees column per signal. An operating point cannot be CSV.</p>
${code(`> bspice parts quick diode vf=0.7 if=10m
{"type":"diode","variant":"rectifier","p":{"is":2.93e-9,"n":1.8,"rs":0.0},
 "notes":["n = 1.8 assumed; give vf2 at if2 to fit it."]}

> bspice tline-calc microstrip w=3m h=1.6m er=4.5
{"ok":true,"z0":49.66,"epsEff":3.368,"vf":0.545,"td":6.12e-10, ...}`)}
${example('Check every example before a release', ['Run <code>bspice validate examples</code>.', 'Run <code>bspice verify verification\\circuits --failures</code>.'], 'The first prints a summary such as "validated 523 file(s): 0 with errors". The second lists only failing comparisons, and exits 0 when everything passes.')}
`;

// ------------------------------------------------------------------ environment variables and files
export const env = () => `
<p>Environment variables change where BetterSPICE looks for things. The desktop app reads them from your user environment when it starts.</p>
<h3>For users and integrators</h3>
${tbl(['Variable', 'Meaning', 'Default'], [
  ['<code>BSPICE_NGSPICE</code>', 'ngspice.dll, or the folder containing it.', 'Next to the app, or vendor\\ngspice\\bin.'],
  ['<code>BSPICE_PSPICE</code>', 'pspice.exe or its folder. <code>0</code> or <code>off</code> turns PSpice off.', 'Found from the registry, C:\\Cadence\\PSpiceTI, and C:\\Cadence, C:\\Program Files\\Cadence, C:\\OrCAD.'],
  ['<code>BSPICE_PSPICE_TRACES</code>', 'The most traces saved per PSpice run.', '4 for PSpice for TI, unlimited otherwise.'],
  ['<code>BSPICE_PORT</code>', 'The AI agent control port, for the app and the agent.', '47800'],
  ['<code>BSPICE_AGENT_NAME</code>', 'The agent\'s name shown in the app.', 'The name the agent reports.'],
  ['<code>BSPICE_EXAMPLES</code>', 'The folder of example circuits.', 'examples next to the app.'],
  ['<code>BSPICE_PARTS</code>', 'The folder of part files for the command line.', 'parts, searched upward.'],
  ['<code>BSPICE_MODELS</code>', 'Folders, separated by semicolons, searched first for the vendor model library.', 'The repository, %APPDATA%\\BetterSPICE\\models, the working folder.'],
  ['<code>BETTERSPICE_CATALOG</code>', 'The model catalog folder.', 'ui\\public\\catalog, searched upward.'],
  ['<code>BSPICE_THREADS</code>', 'Threads for bspice and the app’s native engines: <code>auto</code> or a number. 1 is sequential. <code>--threads</code> and the app’s Threads menu override it.', 'auto: every core but one.'],
  ['<code>BSPICE_LOAD_THREADS</code>', 'Threads for the device load of one run: a number. Without it a run uses up to 4 when its device load takes more than about 9 µs a step, else one. The result is the same on any number.', 'automatic'],
  ['<code>BSPICE_NO_FMA</code>', '<code>1</code> makes the math library take its plain path on processors with AVX2 and FMA too. The result is the same bits, only slower. For checks.', 'off'],
  ['<code>SPICE_LIB_DIR</code>', 'Where ngspice finds its code models.', 'Set from the ngspice folder.'],
])}
<h3>For debugging</h3>
${tbl(['Variable', 'Meaning'], [
  ['<code>BSPICE_NGSPICE_ECHO</code>', 'Print every ngspice output line to standard error.'],
  ['<code>BSPICE_PSPICE_KEEP</code>', 'Keep the PSpice run folders.'], ['<code>BSPICE_PSPICE_DEBUG</code>', 'Print PSpice\'s dialogs when it hangs.'],
  ['<code>BSPICE_PSPICE_TIMEOUT</code>', 'Seconds per circuit when the catalog is checked in PSpice (60).'],
  ['<code>BSPICE_MODELS_DEBUG</code>, <code>BSPICE_MODELS_DUMP</code>', 'Folders to keep failing, or all, test decks of the catalog check.'],
  ['<code>BSPICE_SEARCH_DEBUG</code>', 'A file for the log of the pin search.'], ['<code>BSPICE_RESOLVE_TRACE</code>', 'Trace how model dependencies are found.'],
  ['<code>BSPICE_VENDOR_DUMP</code>', 'A folder for verify-vendor decks.'],
])}
<h3>Files the desktop app keeps</h3>
${tbl(['In %APPDATA%\\BetterSPICE', 'Purpose'], [
  ['<code>agent-token</code>', 'The AI agent key, made at the first start.'], ['<code>betterspice.log</code>', 'The log, restarted at 1 MB with the previous kept as .old.'],
  ['<code>recent.json</code>', 'Recent files. A damaged one is kept as recent.json.bad.'], ['<code>window.json</code>', 'Window size and position.'],
  ['<code>autosave-discarded</code>', 'Written by Don\'t save, so the autosave copy isn’t recovered.'], ['<code>parts\\</code>', 'My parts.'], ['<code>models\\</code>', 'An optional place for the vendor model library.'],
])}
<h3>Browser storage</h3>
${tbl(['Key', 'Purpose'], [
  ['<code>bs.layout</code>', 'Pane sizes.'], ['<code>bs.currentSpeed</code>', 'The current dot speed.'], ['<code>bspice.autosave.v1</code>', 'Autosave copies of unsaved circuits.'],
  ['<code>bs.partWizard.v1</code>', 'Part Wizard progress.'], ['<code>bspice.agentRelay</code>, <code>bspice.agentPort</code>', 'The browser version\'s agent relay: off, and its port.'],
])}
`;
