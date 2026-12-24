// Part I: getting started (what it is, install, a first circuit, the window, menus and the palette)
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import path from 'node:path';
import { root, meta, fig, pair, tbl, k, act, note, caution, steps, bullets, example, fields, ref, code, term, callout, esc, m } from '../lib.mjs';

const CATALOG = JSON.parse(readFileSync(path.join(root, 'ui', 'public', 'catalog', 'categories.json'), 'utf8'));
export const EXAMPLES = JSON.parse(readFileSync(path.join(root, 'examples', 'index.json'), 'utf8'));
const exCats = [...new Set(EXAMPLES.map(e => e.category))];
const VERIFY_N = existsSync(path.join(root, 'verification', 'circuits')) ? readdirSync(path.join(root, 'verification', 'circuits'), { recursive: true }).filter(f => String(f).endsWith('.verify.json')).length : 0;
const TEMPLATES = readdirSync(path.join(root, 'parts', 'templates')).filter(f => f.endsWith('.json') && f !== 'index.json').length
  + readdirSync(path.join(root, 'parts', 'templates', 'ext')).filter(f => f.endsWith('.json')).length;
export const N = { catalog: CATALOG.total, examples: EXAMPLES.length, exCats: exCats.length, verify: VERIFY_N, templates: TEMPLATES };
const fmt = n => Number(n).toLocaleString('en-US');

// ------------------------------------------------------------------ 02
const installDetails = () => `
<p>The steps to install are in ${ref('install')}. This chapter is the detail: what goes where, where BetterSPICE looks for ngspice and PSpice, and how the desktop app and the browser version differ.</p>
<h3>What the installer puts where</h3>
${tbl(['Location', 'What it holds'], [
  ['Install folder', '<code>betterspice.exe</code>, <code>bspice.exe</code> (the command line), <code>ngspice.dll</code> and its code models (<code>vendor\\ngspice\\bin</code>), the <code>examples</code> folder and the model catalog (the list of models). The vendor model files themselves aren\'t installed: Simulate finds them in a folder with the model library (' + ref('catalogue#Where the models come from') + ').'],
  ['<code>%APPDATA%\\BetterSPICE\\window.json</code>', 'Window size, position and maximised state. Restored at the next start if the monitor is still there.'],
  ['<code>%APPDATA%\\BetterSPICE\\recent.json</code>', 'The last 10 circuits you opened or saved. File shows 8 of them.'],
  ['<code>%APPDATA%\\BetterSPICE\\parts\\</code>', 'My parts: the <code>.bspart</code> and <code>.bssym</code> files you made or added.'],
  ['<code>%APPDATA%\\BetterSPICE\\agent-token</code>', 'The key an AI agent needs to reach the running app (' + ref('agents') + ').'],
  ['<code>%APPDATA%\\BetterSPICE\\betterspice.log</code>', 'Problems the app can\'t show anywhere else, and start-up timings. It restarts at 1 MB and keeps the previous one as <code>.old</code>. ' + m('Help', 'About BetterSPICE') + ' shows the folder.'],
])}
<h3>Install for everyone on the PC</h3>
<p>From 1.3.0 the Windows setup asks <b>Who is it for?</b> and offers two choices. The Model Library setup asks the same.</p>
${tbl(['Choice', 'Where it goes', 'Rights', 'Start menu'], [
  ['<b>Just me</b> (the default)', 'The app folder of your user account', 'None', 'Yours'],
  ['<b>Everyone on this PC</b>', '<code>C:\\Program Files\\BetterSPICE</code>', '<i>Needs administrator rights.</i> Windows asks when you press Next. If you refuse, the page comes back.', 'Every user\'s'],
])}
<p>Settings, recent files, My parts and circuits stay separate for each user. Your own copy stays when you add one for everyone. The setup page then reads <i>You already have your own copy. Uninstall it afterwards in Settings &gt; Apps.</i></p>
<p><b>Without questions.</b> The same choice works from a command line or a deployment tool:</p>
${code(`BetterSPICE-<version>-Windows-Setup.exe /S /AllUsers`)}
${tbl(['Switch', 'What it does'], [
  ['<code>/S</code>', 'No windows. Installs for you alone.'],
  ['<code>/AllUsers</code>', 'For everyone, in Program Files, with Start menu entries for every user. Run it as administrator, or Windows asks for permission.'],
  ['<code>/CurrentUser</code>', 'For you alone, also when a copy for everyone is there.'],
  ['<code>/D=&lt;folder&gt;</code>', 'Another folder. Last on the line, without quotes.'],
])}
<p>With neither <code>/AllUsers</code> nor <code>/CurrentUser</code>, a setup updates the copy that is there. With none there, or with your own, it installs for you alone. The exit code is 0 when it is done and 1223 when permission was refused.</p>
<p><b>Updates.</b> ${m('Help', 'Check for updates')} updates both kinds of copy. For a copy in Program Files the dialog says <i>Windows asks for permission.</i> Confirm it and the patch installs. The step with the rights checks the signature of the patch itself.</p>
${example('One copy for a classroom PC', ['Open a terminal as administrator in the folder with the setup.', 'Run <code>BetterSPICE-&lt;version&gt;-Windows-Full-Setup.exe /S /AllUsers</code>.', 'Sign in as another user and open the Start menu.'], 'BetterSPICE is in the Start menu of every user, and each has their own settings and parts.')}
<h3>ngspice for vendor models</h3>
<p>Simulate runs circuits with vendor subcircuit models (op-amps, regulators, current-sense amplifiers, references) in ngspice-47 through <code>ngspice.dll</code>. The installer ships it. BetterSPICE looks for it in this order:</p>
${steps([
  'The place named by the environment variable <code>BSPICE_NGSPICE</code>, as a full path to the library or its folder. An empty or relative value is ignored.',
  'Next to the program, or in its <code>vendor\\ngspice\\bin</code> (the Windows install). The Linux packages and the Mac app have their own folders inside the install.',
  'In <code>vendor\\ngspice\\bin</code> of a source checkout. <code>scripts\\fetch-ngspice.ps1</code> downloads it there.',
  'On Linux, the system\'s <code>libngspice.so.0</code> (the distribution package).',
])}
<p>That is a fixed list. The working folder and the folders above the program are never searched, so a circuit opened from a folder cannot bring its own ngspice.</p>
<p>The status bar says <b>ngspice 47 ready</b> when it's found and <b>ngspice not found</b> when it's not. From 1.1.0 the message and the status bar tooltip give the fix for this system. On Windows: reinstall, or set <code>BSPICE_NGSPICE</code> to <code>ngspice.dll</code> or its folder. On macOS: reinstall (the library must be built for this Mac and validly signed), or set it to <code>libngspice.dylib</code>. On Linux: reinstall, install your distribution's <code>libngspice0</code>, or set it to <code>libngspice.so</code>. The command line and the agent tools give the same text. Without ngspice, Simulate still runs circuits made only of built-in parts and discrete vendor models (diodes, transistors) in the BetterSPICE engine. A circuit that needs ngspice stops with a banner, <code>E_NGSPICE_MISSING</code>, and never fails silently.</p>
<h3>PSpice for TI</h3>
<p>Some Texas Instruments models are encrypted by Cadence and only PSpice can read them. If PSpice for TI is installed (free from ti.com, default folder <code>C:\\Cadence\\PSpiceTI</code>), Simulate runs those models in PSpice, hidden, and shows the result like any other run. The progress line says <b>Simulating in PSpice (encrypted vendor models)</b>. The environment variable <code>BSPICE_PSPICE</code> points to another installation, or turns PSpice off when set to <code>0</code>. ${ref('accurate#PSpice for encrypted models')} explains the limits.</p>
<h3>The browser version</h3>
<p>The browser version is online at <b>https://app.bspicesim.com</b>, free and with nothing to install, and is always the latest release. The same interface runs in a current Chrome or Edge. Files open through the browser's file picker and save as downloads. Your own parts are kept in the browser's storage (IndexedDB). Simulate and the analyses run the BetterSPICE engine compiled to WebAssembly, in a pool of background workers. The browser version can't run ngspice or PSpice.</p>
<p>From 1.3.0 the browser version lists every model of the catalog. A vendor part with a Generic tag runs there on that model in the live view and in Simulate (${ref('library#The Generic tag')}). An encrypted model without one runs only in the desktop app, and a notice names the part. The vendor model files are not in the browser version. The desktop app simulates the vendor model. ${m('Help', 'Licences and notices')} lists what the browser version ships.</p>
<h3>The installed app in your browser</h3>
<p>From 0.8.2 the installed app also runs in a tab of your web browser, with everything the window has: ngspice and PSpice, the vendor library, your own parts, native Open and Save, reports, verify and the agents. ${m('View', 'Open in browser')} opens it, or start <code>betterspice.exe --browser</code> (a shortcut can carry that switch). The address is <code>http://127.0.0.1:47810/</code>, on this computer only.</p>
${tbl(['Question', 'Answer'], [
  ['What runs where', 'A second BetterSPICE process with no window does the work. The page talks to it the same way the window does, so every command gives the same result. The window can stay open beside it.'],
  ['A second tab', m('View', 'Open in browser') + ' again, or <code>--browser</code> again, opens a new tab of the same process. A bookmark of the address works while the process runs.'],
  ['How it stops', 'It quits by itself about a minute and a half after its last tab closed. Unsaved work in a closing tab gets the browser’s own <b>Leave site?</b> prompt, and the autosave copy is kept.'],
  ['Open and Save', 'The app’s own dialogs. They open on the desktop and may come up behind the browser: look in the taskbar.'],
  ['Settings', 'The page keeps its own theme, keys, layout and autosave copy, apart from the window’s. Your parts library and recent files are the same folder as the window’s.'],
  ['Keys', 'Keys the browser keeps for itself (Ctrl+W, Ctrl+T, Ctrl+N) close or open browser tabs and never reach BetterSPICE.'],
  ['Safety', 'It answers only on 127.0.0.1, only pages it served itself, and only with the key from <code>%APPDATA%\\BetterSPICE\\browser-token</code>, which the app hands to the page when it opens the tab. Other websites cannot reach it.'],
  ['Updates', 'From the window only. In the browser, Help, Check for updates is greyed out.'],
])}
<h3>The command line</h3>
<p><code>bspice.exe</code> runs the same engine without a window: check circuits, run analyses into CSV, render pictures, build reports, import boards and verify against ngspice. It's installed next to the app. ${ref('cli')} lists every command and option.</p>
<h3>Desktop or browser</h3>
${tbl(['Feature', 'Desktop window', 'Installed app in the browser', 'Browser version'], [
  ['Editor, live simulation, scopes, logic analyzer, inspector, library, model dialog, Part Wizard, symbol editor, examples, import, export image and netlist', 'Yes', 'Yes', 'Yes'],
  ['Native Open and Save dialogs, Save as remembering the folder', 'Yes', 'Yes (the dialogs open on the desktop)', 'File picker and downloads'],
  ['Recent files', 'Yes', 'Yes', 'No'],
  ['File associations, one window for every file opened from Explorer', 'Yes', 'No, those files go to the window', 'No'],
  ['Reload when the open file changes on disk', 'Yes', 'Yes', 'No'],
  ['Window size and position remembered, Save / Don\'t save / Cancel on close', 'Yes', 'The browser\'s "Leave site?" prompt', 'The browser\'s "Leave site?" prompt'],
  ['ngspice for vendor models, PSpice for encrypted models', 'Yes', 'Yes', 'No, generic models on the built-in engine'],
  ['Faust programs: Compile, Listen, Render, Save WAV', 'Yes', 'Yes', 'Yes'],
  ['Native live engine for heavy circuits', 'Yes', 'Yes', 'No, WebAssembly'],
  ['Report', 'Native, with every analysis', 'Native, with every analysis', 'Built in the page: schematic, parts, operating point, waveforms, diagnostics'],
  ['AI agents', 'Built in, port 47800', 'Port 47800 when the window is not running', 'Through <code>bspice serve</code> on the same computer'],
  ['Pop-out windows for scopes, the dock and the Analysis view', 'Yes', 'Yes, if pop-ups are allowed', 'Yes, if pop-ups are allowed'],
  ['My parts storage', '<code>%APPDATA%\\BetterSPICE\\parts</code>', '<code>%APPDATA%\\BetterSPICE\\parts</code>', 'Browser storage'],
  ['Autosave and recovery of unsaved circuits', 'Yes', 'Yes, a copy of its own', 'Yes'],
  ['Check for updates, install patch file', 'Yes', 'No, from the window', 'No, a tab says when a newer build is published'],
  ['Help, Report a problem with Send', 'Yes', 'Yes', 'Yes'],
  ['Help, Suggest a feature with Send', 'Yes', 'Yes', 'Yes'],
  ['Short links in the Share dialog, Your short links with Delete', 'No, the link holds the circuit', 'No, the link holds the circuit', 'Yes'],
  ['A phone-wide screen offers the viewer', 'No', 'No', 'Yes'],
])}
<h3>System requirements</h3>
${tbl(['Requirement', 'Value'], [
  ['Operating system', 'Windows 10 or 11, 64-bit'],
  ['Memory', '8 GB. Large vendor-model transients in ngspice use more.'],
  ['Display', 'The window needs at least 1024 x 640. The layout is designed for 1440 x 900 and up, and opens at 1600 x 1000.'],
  ['Fonts', 'Barlow and JetBrains Mono are loaded from Google Fonts. Offline, the app falls back to the system sans-serif.'],
  ['Browser version', 'A current Chrome or Edge'],
])}
`;

// ------------------------------------------------------------------ 04
const windowCh = () => `
<p>Every part of the window in detail. ${ref('tour')} has the map with the ten numbered areas.</p>
<h3>The toolbar in detail</h3>
${fig('toolbar', 'The toolbar. Run / Pause is orange while the live simulation runs. The Simulate group is on the right.')}
${tbl(['Group', 'Controls'], [
  ['File', 'New, Open, Save, Import'],
  ['Undo', 'Undo, Redo'],
  ['Clipboard', 'Cut, Copy, Paste'],
  ['Transform', 'Rotate, Mirror, Delete'],
  ['Zoom', 'Zoom in, Zoom out, Zoom to fit'],
  ['Draw', 'Select tool, Wire, Bus, Ground, Power flag, Probe. The active tool is highlighted.'],
  ['Nets', 'Net label, Global label, Sheet port, Bus entry'],
  ['Graphics', 'Text, Line, Rectangle, Circle'],
  ['Run', '<b>Run / Pause</b>. When the live engine stops on an error it becomes a red <b>Halted</b> button that opens Diagnostics. Then Step, Reset and the simulated time.'],
  ['Timebase', 'Simulated time per real second: a slider, a field, a unit list (ps, ns, µs, ms, s) and "/s". Range 1 ps/s to 10 s/s. ' + ref('live#Timebase and speed') + ' explains it.'],
  ['Current', 'Current dot speed, 0.01x to 100x, and <b>Fit</b>. Display only, the simulation doesn\'t change.'],
  ['Timestep', 'The live engine\'s timestep, read only.'],
  ['Simulate', '<b>Simulate for</b> and <b>max step</b> are the Transient setup\'s stop time and maximum timestep. <b>Simulate F5</b> runs it. An empty <b>max step</b> reads <b>Auto</b> with the step, for example <b>Auto 50 µs</b>: BetterSPICE picks it from the circuit (' + ref('accurate#Auto maximum step') + ').'],
  ['.ac', 'Shows the AC range, for example <code>1 Hz–1 MHz</code>. Click to open the AC setup.'],
  ['.step', 'Shows the stepped parameter and the number of values, for example <code>R1.r ×5</code>. Click to open the step setup.'],
])}
<p>When the window is narrow, the groups that matter least fold into a <b>More tools</b> menu first, and they come back as soon as there's room. Then the <b>Simulate for</b> and <b>max step</b> labels go (the fields keep their tooltips), then the file buttons and the bus, ground and power tools fold. The timebase and current sliders stay until after that: the current slider folds next, and only then does the timebase become a compact <b>Timebase 10 ms/s ▾</b> button (a click opens the full slider, value and unit, and Esc or a click outside closes it). With room again, the timebase slider is the first thing to come back. Select, Wire, Probe and Meter probe never fold, and Undo and Redo fold last.</p>
<p>Number fields in the toolbar show the value with its unit, such as <code>200 ms</code>. Click a field to select its value, type <code>200m</code>, <code>0.2</code> or <code>1u</code>, and press Enter. A second click places the caret. Esc cancels. Text that's not a number turns the field red and a message says what was kept, for example <i>"Simulate for: "abc" is not a value (try 4.7k, 100n, 2.2u), kept 200 ms."</i></p>
<h3>The status bar in detail</h3>
${fig('statusbar', 'The status bar.')}
${tbl(['Item', 'Shows'], [
  ['Engine', '<b>Live MNA · WASM</b> for the fast engine, <b>Live MNA · native</b> in the desktop app for a circuit of 100 parts or more (the same frames, about 1.4x as fast on a 578-part board), <b>Live MNA · JS</b> when the WebAssembly engine could not load and the slower JavaScript fallback runs, then <b>· running</b>, <b>· paused</b> or <b>· halted</b> (after an error). <b>Live MNA · idle</b> on an empty sheet. Hold the pointer over it for what the engine does. This is where the run state is shown: the canvas no longer has Running and Paused pills.'],
  ['Accurate', 'Desktop: <b>checking…</b>, then <b>ngspice 47 ready</b> or <b>ngspice not found</b>. Browser: <b>built-in engine</b>.'],
  ['Step', 'The live engine\'s timestep.'],
  ['Cost', 'Microseconds of computer time per simulated step.'],
  ['Nodes', 'The number of nets in the circuit.'],
  ['Render', 'Frames per second while running, a dash when paused.'],
  ['Threads', 'What may run side by side, always shown: <b>Steps and tolerance 16 threads</b> is how many threads parameter steps, Monte Carlo runs and the analysis pool may use. After a run it also says what that run used, for example <b>Last run 1 thread (a transient goes step by step)</b> or <b>Last run 5 threads</b> for a parameter step. Hold the pointer over it for the Threads setting and the reason a single transient uses one core: each time step needs the one before it (' + ref('accurate#Threads') + ').'],
  ['Diagnostics', 'A red badge with the number of errors, an amber badge with the number of warnings, or <b>none</b>. The badge is red only when there\'s an error. Warnings alone are amber. Open pins are counted once your edits have paused for 1.5 s. Click it to open Diagnostics (' + k('Alt+6') + ').'],
  ['Hint', 'What the active tool does, for example <i>"Wire: click to start, click to bend or end · double-click ends · Esc stops"</i>. With no tool active: <i>"Ctrl+R run · . step · R C L D place · Ctrl+K everything · E examples"</i>.'],
])}
<h3>Canvas overlays</h3>
<p>The canvas shows only what needs your attention. The one state pill is the red <b>Halted · <i>code</i></b> pill at the bottom left, which opens Diagnostics. Running and paused aren't drawn on the canvas: they are in the status bar and on the toolbar's <b>Run</b> / <b>Pause</b> button. The engine's description (MNA, Newton iteration, companion models, explained in ${ref('live#How the live engine works')}) is the tooltip of the status bar's engine item. An AI agent at work adds the presence bar (${ref('agents')}). Inside a hierarchical sheet a breadcrumb sits at the top left (${ref('sheets')}). The <b>Overview</b> button at the bottom right opens the minimap (${ref('drawing#Moving around')}).</p>
<h3>Tabs</h3>
<p>Every open circuit has a tab above the canvas. The tab shows the file name, with a dot when there are unsaved changes, and the full path as its tooltip. The window title follows the active tab: <i>name</i> • - BetterSPICE, where the dot marks unsaved changes. What a tab says depends on where the circuit came from:</p>
${tbl(['The tab reads', 'It is'], [
  ['<b>rc-lowpass.bsc</b>', 'A circuit saved in a file.'],
  ['<b>untitled · not saved</b>, <b>untitled 2 · not saved</b>, …', 'A new circuit that was never saved. Each new one gets the next number, so tabs never share a name. ' + m('File', 'New') + ' reuses an untouched empty untitled tab instead of opening another.'],
  ['<b>RC low-pass, 1.6 kHz · example</b>', 'An example, named by its title. It\'s not your file: ' + m('File', 'Save as') + ' keeps a copy, and the first Save asks for a name. The menu bar says <i>an example: Save as keeps a copy</i> until you do.'],
])}
${fig('tabs-list', 'Five open circuits, three examples and two untitled ones, with the list open from the arrow at the right end.', '', { crop: [350, 0, 650, 191], width: 136 })}
<p>Double-click the tab of an unsaved circuit or an example to rename the circuit in place (one undo step). With many tabs, ‹ and › arrows appear at the ends of the tab strip and the active tab always scrolls into view. The down-arrow button (▾) at the right end of the strip lists every open circuit with its state and unsaved dot: pick one to switch to it.</p>
<p>Switching tabs keeps each circuit's live simulation as you left it: its traces, scope history, logic recordings, timebase, and whether it was running or paused. A circuit you open fresh always runs. BetterSPICE keeps up to four background tabs this way. A tab beyond that restarts from t = 0 when you return. The tool goes back to Select on a switch.</p>
${tbl(['To', 'Do this'], [
  ['Switch tab', act('Click') + ' it, or ' + k('Ctrl+Tab') + ' and ' + k('Ctrl+Shift+Tab') + '.'],
  ['Close a tab', act('Click') + ' its <b>×</b>, ' + act('middle-click') + ' it, or press ' + k('Ctrl+W') + '. A tab with unsaved changes asks <b>Save</b>, <b>Don\'t save</b> or <b>Cancel</b> in place.'],
  ['Open a new tab', 'New (unless the open tab is an untouched empty circuit), Open, Import, opening an example while you have work open, crash recovery, files opened from Explorer and files dropped on the window all open new tabs.'],
  ['See every tab', 'Click the down-arrow button at the right end of the tab strip, or use the ‹ and › arrows.'],
  ['Rename an unsaved circuit', act('Double-click') + ' its tab, type the name and press ' + k('Enter') + '.'],
])}
<h3>Views</h3>
${tbl(['View', 'Key', 'Shows'], [
  ['Schematic', k('Ctrl+1'), 'The canvas and the dock.'],
  ['Analysis', k('Ctrl+2'), 'Only the Analysis view: the result of the last analysis.'],
  ['Split', k('Ctrl+3'), 'The schematic on top and the Analysis view below. In Split a plain click selects, drags and wires as in the Schematic view. ' + act('Alt+click') + ' a net or a two-pin part adds its trace.'],
])}
<p>Every way of starting a run shows its result the same way: ${k('F5')}, ${k('Ctrl+F5')}, ${k('F9')}, the analysis keys, and <b>Run</b> in the setup. From the Schematic view the window splits, so the schematic stays visible. In Split and Analysis the view stays as it is.</p>
<h3>Resizing panes</h3>
<p>${m('View', 'Hide library')} (${k('Ctrl+B')}), ${m('View', 'Hide inspector and measurements')} (${k('Ctrl+Shift+B')}) and ${m('View', 'Hide dock')} (${k('Ctrl+J')}) give the canvas more room. They are remembered, and a command that needs a hidden pane (a dock tab key, the library search, My parts) shows it again.</p>
<p>Every pane edge can be dragged: the library width, the inspector width (260 px to 45 % of the window), the Measurements height, the dock height and the split height. Double-click an edge to put that one back. ${k('Ctrl+F6')} moves the keyboard focus to the next pane (library search, canvas, inspector or dock, skipping hidden panes) and ${k('Ctrl+Shift+F6')} to the previous one. The pane's name is announced to screen readers. With an edge focused, the arrow keys move it by 16 px, with Shift by 64 px. The sizes are remembered, and sizes saved on a larger monitor are fitted to the window. ${m('View', 'Reset pane sizes')} puts every pane back.</p>
<h3>Themes and colours</h3>
<p>${m('View', 'Theme')} has five themes. Each changes every colour of the window, the canvas, the scope and the plots, and the layout stays the same. ${k('Ctrl+Shift+L')} moves to the next one.</p>
${pair('window', 'Dark, the default: a near-black ground.', 'window-graphite', 'Graphite: dark gray, softer than Dark (0.8.2).')}
${pair('window-slate', 'Slate: a cool blue-gray between Graphite and Gray (0.8.3).', 'window-gray', 'Gray: light gray with no white, softer than Light (0.8.2).')}
${fig('window-light', 'Light: white panels, for printing and bright rooms.', 'narrow', { crop: false })}
${tbl(['Theme', 'Ground and panels', 'For'], [
  ['<b>Dark</b>', '#0D0D0D and #1A1A1A, white text', 'The default.'],
  ['<b>Graphite</b>', '#1E1E1E and #282828, off-white text', 'Long sessions: less glare than Dark, the same orange and the same voltage colours.'],
  ['<b>Slate</b>', '#202730 and #29313C, off-white text', 'A cool blue-gray between Graphite and Gray, tinted with the navy of the brand. The orange is unchanged and still reads 4.6:1 as text.'],
  ['<b>Gray</b>', '#E0E0E0 and #EBEBEB, near-black text', 'A light theme without white. Orange stays the colour of buttons, outlines and selections, and orange text is a darker #A04400 so it reads 4.8:1. The canvas voltage colours are tuned to its gray canvas.'],
  ['<b>Light</b>', '#F5F5F5 and white', 'Printing and bright rooms.'],
])}
<p>Every text colour of the five themes is at least 4.5:1 against its background (WCAG AA). In ${m('File', 'Export image')}, <b>Light (print)</b> and <b>Dark</b> draw the plain Light or Dark colours, and <b>As on screen</b> draws the theme in use, Graphite, Slate or Gray included. A report follows the theme’s base, dark or light.</p>
${tbl(['Setting', 'Key', 'What changes'], [
  ['Theme', m('View', 'Theme') + ', ' + k('Ctrl+Shift+L') + ' for the next', 'Dark, Graphite, Slate, Gray or Light, above.'],
  ['Live look', 'View, Live look', '<b>New</b> (the default) or <b>Classic</b>, the look of version 0.3 and earlier. The look you pick is kept (' + ref('live#Live look') + ').'],
  ['Voltage colours', k('Ctrl+Shift+K'), 'Classic look only. Default: positive wires green, negative red, zero grey, current dots yellow. Design colours: positive orange, negative blue, zero grey, dots white. The colour saturates at the circuit\'s voltage range, 10 V by default. In the New look the entry is greyed out, because that look has one scale for every circuit.'],
])}
<p>The theme, the live look, the voltage colours, the pane sizes, hidden panes, the current dot speed, the view mode, the dock tab, the library filter chips, the open library families and its scroll position are remembered for the next start. There's no separate settings dialog. Open, Save and Export dialogs start in the open file's folder, or the last folder you used.</p>
<h3>Messages</h3>
<p>Short messages (toasts) appear at the top right of the canvas, up to three at a time. A coloured rule marks the kind: red for a failure. Some carry one button, such as <b>Undo</b> after Clear activity log, or <b>Place now</b> after a part is saved to My parts. Click a message to close it. It stays while the pointer is over it. Every message is also listed in Activity as a <b>notice</b>, so you can read it again later.</p>
${fig('t1-duplicate-toast', 'A message at the top right of the canvas: probing a net twice adds nothing.', '', { width: 120, crop: false })}
<h3>What's new</h3>
<p>A short panel lists what a version brings. It opens by itself once, on the first start after the app's version changed. On the very first start of a computer the welcome card (see the guided tours) comes first and What's new opens after it closes. Any other open dialog is waited for too. Close it with <b>Close</b> or ${k('Esc')}. ${m('Help', 'What\'s new')} opens it at any time. A patch release without notes shows nothing.</p>
${fig('whatsnew', 'The What\'s new panel.', 'narrow', { crop: false })}
<p><b>New in 1.3.0.</b> More vendor models run in the live view, with a <b>Generic</b> tag that shows the error of the fit (${ref('library#The Generic tag')}). Encrypted regulators, converters and eFuses run live on the figures of their datasheet. Simulate applies the multiplier, temperature and coefficients of a resistor, capacitor or inductor card, and runs LTspice ideal diodes and BSIM3 MOSFETs as the vendor wrote them. More circuits start live, also with the supply pins of an op-amp still open (${ref('accurate#Convergence doctor')}). Circuits with gate drivers, switch blocks and controllers start from the right state. A live regulator, reference, op-amp, comparator or 555 draws the whole current its output gives. Coax cable models without a shunt conductance pass AC in Simulate. A MOSFET, IGBT or diode can run as a loss model (${ref('live#Loss model')}). <b>Compile</b> and <b>Listen</b> play a Faust program in the app (${ref('export#The Faust tab')}). The Windows setup installs for one user or for everyone (${ref('install-details#Install for everyone on the PC')}). The app speaks German, Japanese, Polish and Turkish next to Chinese (${ref('menus#Languages')}). The browser version lists every model of the catalog (${ref('install-details#The browser version')}). The live view uses the integration method of the Simulation setup, Gear included. <code>bspice report-problem</code> and the agent tool <code>report_problem</code> send a problem report. Waveform math reads probe names with spaces and your own probe names (${ref('analysis-view#Waveform math')}). A wire from a power flag, a net label or a sheet port shows its current and its energy. Panel switches run in Simulate. Regulators have the fields PSRR corner, Dropout at zero current, Negative output, Output to ground and Enable to ground, op-amps have Second pole, comparators have output levels, and load switches have Enable hysteresis, Enable active low and Threshold from VIN. An exported diode clipper follows the circuit at any input level. New audio examples: a RAT distortion, a Bad Monkey overdrive and a Harmonic Percolator fuzz.</p>
<h3>Pop-out windows</h3>
<p>The whole dock, any scope, all scopes together and the Analysis view can each move into their own window, which you can put on a second monitor. They show the same live data, with no copying. Close the window or press <b>Dock back</b> to return it. Keys pressed in a pop-out, such as Ctrl+R, reach the main window. Pop-outs close when the app closes.</p>
<h3>Start where you left off</h3>
<p>The tabs you had open come back at the next start, in the same order, with the tab you were on in front. Saved files are read again from disk, and a file that is gone is skipped with a note. Examples and unsaved circuits come back from their kept text, still marked unsaved, and a note reads <i>"Reopened N unsaved circuit(s) from &lt;time&gt;. Save to keep it."</i> With nothing to reopen, the app starts with a blank sheet. ${m('File', 'Reopen the last session on start')} turns this off, for a blank start every time.</p>
<h3>Autosave and recovery</h3>
<p>Every circuit with unsaved changes is copied to the app's storage 1.5 seconds after each change. If the app or the computer stops, the next start reopens those circuits in their own tabs, marked unsaved, with the message <i>"Recovered N unsaved circuit(s) from &lt;date&gt;. Save to keep it."</i></p>
<p>In the desktop app, closing the window with unsaved tabs asks <b>Save before closing BetterSPICE?</b> with <b>Save</b>, <b>Don't save</b> and <b>Cancel</b>. Save saves every unsaved tab, asking for a name where there's none.</p>
<p><b>After a crash.</b> When BetterSPICE ended without closing (it crashed, it was stopped, the computer lost power, or the browser tab crashed), the next start asks first. <b>Reopen</b> brings back the circuits that were open, with their unsaved edits. <b>Start fresh</b> opens a blank sheet and keeps the unsaved copies for 7 days: ${m('File', 'Recover unsaved circuits')} reopens them in that time. After a normal close nothing is asked.</p>
<p><b>Two browser tabs.</b> Each tab of the web app keeps its own autosave copy, so a second tab never takes over the first one's unsaved work. Unsaved circuits a closed tab left come back at the next start, beside the stored session.</p>
<p><b>The open file deleted or moved.</b> When another program deletes, renames or moves the open file, the desktop app reports <i>"&lt;name&gt; was deleted or moved on disk. The circuit is still open here and is now unsaved"</i>, and marks the circuit unsaved: Save writes it back to the same path, Save as puts it somewhere else. A program that saves by deleting and writing the file again does not raise it. A file over 1.5 MB opens under a busy note with a spinner.</p>
${caution("Don't save cannot be undone.", "<b>Don't save</b> discards your unsaved changes and also deletes the autosave copy, so BetterSPICE cannot recover the circuit at the next start. Choose <b>Cancel</b> to go back to your work, or <b>Save</b> to keep it.")}
<h3>Report a problem</h3>
<p>${m('Help', 'Report a problem')} sends a bug report to the developer, from the desktop app and the web app. Write what happened in the box. Below it the dialog shows everything <b>Send</b> sends: your text, the version, the build (desktop app or web app), the system and the diagnostics text.</p>
${tbl(['Box (each starts off)', 'What it adds'], [
  ['Attach the open circuit file', 'The circuit as its file, with its sheets. <b>Show the circuit file that will be sent</b> opens it.'],
  ['Attach a picture of the schematic', 'A picture of the schematic on screen, shown in the dialog.'],
  ['Add the open circuit’s part list', 'Names, kinds and values, no wires.'],
  ['Add the last lines of the log', 'The end of the app’s log file (desktop app).'],
  ['Add an address so the developer can answer', 'An email address or GitHub name.'],
])}
<p>Nothing leaves the computer until you press Send. The result line then says the report was sent, with its number, or why it was not. <b>Copy the report</b> copies the text and <b>Open the issue page</b> opens a GitHub issue with the text filled in: neither sends anything. The report goes to report.bspicesim.com, is read only by the developer and is deleted from the service once it is on the developer's PC.</p>
<p><b>From the command line</b> (1.3.0). <code>bspice report-problem</code> builds the same report. Without <code>--send</code> it prints every field and asks. In a script, where nobody can answer, it sends nothing.</p>
${code('bspice report-problem --text report.md --circuit test.bsc --log')}
${tbl(['Option', 'What it adds'], [
  ['<code>--text &lt;file&gt;</code>', 'What happened, from a text file. For a suggestion the first line is the wish.'],
  ['<code>--kind bug</code> or <code>suggestion</code>', 'Report a problem or Suggest a feature. Default bug.'],
  ['<code>--circuit &lt;file.bsc&gt;</code>', 'The circuit file.'],
  ['<code>--contact &lt;address&gt;</code>', 'An address for the answer.'],
  ['<code>--log</code>', 'The last lines of the app log. For a bug only.'],
  ['<code>--send</code>', 'Sends without the question.'],
])}
<p>It prints the report number, or why the report was not taken, with exit code 1. An AI agent has the tool <code>report_problem</code>. You see the whole report as a question, and it goes only when you accept.</p>
${example('See a report before it goes', ['Write one sentence into <code>report.md</code>.', 'Run <code>bspice report-problem --text report.md --circuit test.bsc</code>.', 'Read the list and answer the question.'], 'The list starts with <i>This is what will be sent:</i> and names your text, the version, the build <i>command line</i>, the system, the circuit file with its size and the diagnostics. With a no it ends with <i>Nothing was sent.</i>')}
<h3>Suggest a feature</h3>
<p>${m('Help', 'Suggest a feature')} (under Report a problem) sends a wish to the developer, from the desktop app and the web app. Write what you would like in the first line, and under it what it would help you do. The box <b>This is what will be sent</b> shows every field and picture that <b>Send</b> sends: your text, the version, the build and the system. No diagnostics and no log go with a suggestion.</p>
${fig('suggest-dialog', 'The Suggest a feature dialog with one picture added: the two text boxes, the three tick boxes, the picture with its Remove button and the text that will be sent.', '', { width: 105 })}
${tbl(['Control', 'What it does'], [
  ['What would you like?', 'One line, up to 200 characters, for example <i>a Smith chart for the S-parameter plot</i>. Send stays off until it holds text.'],
  ['What would it help you do?', 'What you are trying to build or measure, and what is hard today.'],
  ['Attach the open circuit file', 'The circuit as its file, so the developer sees the circuit you mean. Off at the start.'],
  ['Attach a picture of the schematic', 'A picture of the schematic on screen, shown in the dialog. Off at the start.'],
  ['Add an address so the developer can answer', 'An email address or GitHub name. Off at the start.'],
  ['Add pictures (up to 3)', 'PNG, JPEG or WebP files, at most 2 MB each. Each is shrunk below 1 MB before it is sent. A thumbnail shows each one, with a <b>Remove</b> button. A fourth picture, a bigger file or another type is refused with the reason next to the button.'],
  ['Copy the text', 'Copies the same text. Nothing is sent.'],
])}
<p>Nothing leaves the computer until you press <b>Send</b>. The result line then gives the suggestion number, or says why it was not sent. The suggestion goes to report.bspicesim.com, is read only by the developer and is deleted from the service once it is on the developer's PC.</p>
`;

// ------------------------------------------------------------------ 05
// The menu tables are generated from the app's command registry (meta.commands, written by capture.mjs from
// window.__bs.commands()), so a renamed or new command shows up here by itself. DESC adds what each one does.
const fixText = s => String(s ?? '').replace(/â€¦/g, '…').replace(/Â·/g, '·').replace(/Ã—/g, '×').replace(/â€“/g, '–').replace(/â†’/g, '→');
const DESC = {
  'file.new': 'Opens an empty circuit in a new tab, or reuses the open tab when it\'s an untouched empty untitled circuit. A new circuit starts at rest.', 'file.open': 'Opens a <code>.bsc</code> (or <code>.json</code>) circuit in a new tab. A file that\'s already open is brought to the front.',
  'file.save': 'Saves to the circuit\'s file. A circuit with no file of its own (new, an example, an import) asks for a name first.', 'file.saveAs': 'Saves under a new name or in another folder. The browser asks for the name, then downloads.',
  'file.close': 'Closes the tab. With unsaved changes it asks <b>Save</b>, <b>Don\'t save</b> or <b>Cancel</b> first.',
  'file.report': 'Builds one HTML file with the schematic, parts, results and diagnostics (' + ref('export#Generate report') + ').',
  'file.import': 'Reads a schematic from another tool into a new tab (' + ref('import') + ').', 'file.importReport': 'Reopens the Import report of an imported tab. Greyed for other tabs.',
  'file.exportNetlist': 'Writes the circuit as an ngspice netlist (<code>.cir</code>).', 'file.exportPng': 'Saves or copies a picture of the schematic.',
  'file.exportEasyeda': 'Writes the circuit as an EasyEDA Pro project (<code>.epro2</code>). Desktop app only (' + ref('export#Export EasyEDA Pro project and KiCad schematic') + ').', 'file.exportKicad': 'Writes the circuit as a KiCad schematic and project. Desktop app only.',
  'edit.undo': 'Reverses the last edit. Up to 2,000 steps per tab, 300 for a big board.', 'edit.redo': 'Repeats an undone edit.', 'edit.cut': 'Copies the selection and deletes it.',
  'edit.copy': 'Copies the selection, also to the system clipboard as text.', 'edit.paste': 'Pastes at the pointer with new designators.', 'edit.delete': 'Deletes the selection.',
  'edit.duplicate': 'Copies and pastes the selection two grid steps away.', 'edit.selectAll': 'Selects everything on the sheet.', 'edit.rotate': 'Rotates the selection 90° clockwise. With Shift, counter-clockwise. Also rotates the part being placed.',
  'edit.mirror': 'Mirrors the selection left to right. Also mirrors the part being placed.', 'edit.subcircuit': 'Turns the selection into a module, a hierarchical sheet in a box (' + ref('sheets') + ').',
  'part.assignModel': 'Opens the model dialog for the selected part.', 'part.quickModel': 'Fits a model to datasheet numbers.',
  'tab.next': 'The next tab.', 'tab.prev': 'The previous tab.', 'view.schematic': 'The canvas and the dock.', 'view.analysis': 'Only the Analysis view.', 'view.split': 'The schematic on top, the Analysis view below.',
  'view.zoomIn': 'Zooms at the centre.', 'view.zoomOut': 'Zooms at the centre.', 'view.fit': 'Fits the whole circuit in the window, at most 1.3× so a small circuit isn\'t blown up.',
  'view.currentFaster': 'Dot speed ×1.5.', 'view.currentSlower': 'Dot speed ÷1.5.', 'view.currentFit': 'Sets the dot speed from the selected part\'s current.', 'view.currentReset': 'Back to 1×.',
  'view.hideLibrary': 'Hides or shows the library pane. Remembered.', 'view.hideInspector': 'Hides or shows the inspector and Measurements. Remembered.', 'view.hideDock': 'Hides or shows the dock. Remembered.',
  'view.resetLayout': 'Every pane back to its default size.', 'view.scope': 'Opens that dock tab.', 'view.bode': 'Opens that dock tab.', 'view.fft': 'Opens that dock tab.', 'view.logic': 'Opens the logic analyzer.',
  'view.console': 'Opens the Console tab.', 'view.diagnostics': 'Opens the Diagnostics tab.', 'view.activity': 'Opens the Activity log.', 'view.followAI': 'Your view follows an AI agent while it works.',
  'view.vlegend': 'Shows or hides the colour scale in the corner of the schematic (New look). Remembered (' + ref('live#Voltage legend') + ').', 'view.opOnSchematic': 'Writes the last operating point on the schematic: net voltages and part currents (' + ref('analyses#Operating point') + ').',
  'analysis.noise': 'Opens the Noise tab: noise density at an output, each part’s share and the totals (' + ref('analyses#Noise') + ').', 'analysis.pz': 'Opens the Pole-zero tab: the poles and zeros of a transfer function (' + ref('analyses#Pole-zero') + ').', 'analysis.loop': 'Opens the Loop gain tab: crossover, phase margin and gain margin of a feedback loop (' + ref('analyses#Loop gain') + ').',
  'view.theme': 'The next theme, in the order Dark, Graphite, Slate, Gray, Light.', 'view.openBrowser': 'Opens BetterSPICE in a tab of your web browser, with everything the window has (' + ref('install-details#The installed app in your browser') + ').', 'view.theme.dark': 'Near-black, the default.', 'view.theme.graphite': 'Dark gray, softer than Dark.', 'view.theme.gray': 'Light gray with no white, softer than Light.', 'view.theme.light': 'White panels, for printing and bright rooms.', 'view.vcolor': 'Orange and blue wires, or the green and red scale. It belongs to the Classic live look and is greyed out in the New look.', 'view.look.classic': 'The live look of version 0.3 and earlier: wire colours stretched to the circuit, and yellow dots of one size.', 'view.look.new': 'One absolute voltage scale from 1 mV to 1 kV, and current dots whose size and brightness show the current (' + ref('live#Live look') + ').', 'view.vlegend': 'Shows or hides the colour scale of the New look in the corner of the schematic (' + ref('live#Voltage legend') + ').', 'view.opOnSchematic': 'Writes the last operating point (F9) on the schematic: net voltages and two-pin part currents. They go away when the circuit changes (' + ref('analyses#Operating point') + ').', 'view.suggestProbes': 'Ticked: the empty scope of a circuit with no probes offers a few key nets to probe (' + ref('scope#Probe suggestions') + ').', 'analysis.kickRun': 'Runs a transient with a 5 µV pulse on one input of the part with gain, so an oscillator that sits exactly balanced starts (' + ref('accurate#Start-up kick for oscillators') + ').', 'analysis.kickAlways': 'Ticked: an oscillator that sits balanced always gets the start-up kick. Saved on this computer.', 'help.whatsnew': 'Lists what this version brings. It also opens by itself once, on the first start after an update.', palette: 'Search and run any command.', 'view.menuBar': 'Opens the File menu for keyboard use.',
  'scope.addSelection': 'Probes the selected parts.', 'scope.cursors': 'Cursor lines A and B on the scopes.', 'scope.link': 'Zoom and pan every scope together.', 'scope.fit': 'Every scope back to the full window.',
  'tool.select': 'Back to selecting and moving.', 'tool.wire': 'Draw wires.', 'tool.bus': 'Draw a bus.', 'tool.busEntry': 'Join a wire to a bus.', 'tool.label': 'Name a net.', 'tool.global': 'Name a net on every sheet.', 'tool.port': 'A connection out of a hierarchical sheet.',
  'tool.power': 'A named supply symbol.', 'tool.gnd': 'The 0 V reference.', 'tool.probe': 'Probe a voltage or a current.', 'tool.meter': 'The same, and the probe shows its live value in its tag on the schematic.', 'tool.text': 'A note with no electrical meaning.', 'tool.line': 'Drawing only.', 'tool.rect': 'Drawing only.', 'tool.circle': 'Drawing only.',
  'place.subckt': 'A generic IC box for a vendor model, or a box you build the inside of (' + ref('sheets#Editing a subcircuit') + ').', 'place.reg': 'LDO, buck, boost and more. Also opens the Power family in the library.',
  'sim.toggle': 'Runs or pauses the live simulation.', 'sim.step': 'Advances the paused simulation by one timestep.', 'sim.reset': 'Restarts the live simulation at t = 0.', 'sim.startRest': 'Ticked: the live simulation starts from rest (every node 0 V, capacitors empty, as at power-on). Unticked: from the DC operating point. Restarts at t = 0. Saved in the circuit. New circuits are ticked. Examples and older files aren\'t.',
  'view.nextPane': 'Moves the keyboard focus to the next pane: library search, canvas, inspector, dock.', 'view.prevPane': 'Moves the focus to the previous pane.',
  'sim.speed1000': 'Sets the timebase. A message confirms it.', 'sim.speed100': 'Sets the timebase.', 'sim.speed10': 'Sets the timebase.', 'sim.speed1': 'Sets the timebase.',
  'sim.simulate': 'Runs a transient with Simulate. From the Schematic view the window splits to show the result.', 'sim.setup': 'Opens the setup with a tab for every analysis.',
  'analysis.tran': 'Runs the transient with the setup saved in the circuit. With none yet, opens the Transient tab. Run there saves it.', 'analysis.ac': 'Runs the AC sweep with the saved setup, or opens the AC tab the first time.', 'analysis.dc': 'Runs the DC sweep with the saved setup, or opens the DC tab the first time.', 'analysis.op': 'Runs at once and shows the table.', 'analysis.step': 'Runs the parameter step with the saved setup, or opens the Step tab the first time.', 'analysis.fft': 'Runs the FFT with the saved setup, or opens the FFT tab the first time.',
  'analysis.view': 'Switches to the Analysis view (formerly called the waveform viewer).', 'analysis.rerun': 'Repeats the last analysis with its setup.',
  'tools.wizard': 'Builds a part file from a datasheet (' + ref('wizard') + ').', 'tools.symbolEditor': 'Draws a schematic symbol (' + ref('symbols') + ').', 'tools.myParts': 'Opens My parts at the top of the library.', 'tools.calc': 'Opens the calculator picker: type a word and press Enter (' + ref('calculators') + ').', 'tools.calcWindow': 'Opens the calculator window with every calculator in a list.',
  'tools.search': 'Jumps to the library search box.', 'tools.clearActivity': 'Empties the Activity tab. The message offers Undo.', 'tools.clearConsole': 'Empties the Console tab, which keeps every <code>log()</code> and <code>print</code> line of every circuit opened in the session. Greyed when it\'s empty. The message offers Undo.',
  'part.bypass': 'Leaves the selected parts out of the simulation, as if not fitted (open), or puts them back when all of them already are. They stay in the drawing (' + ref('drawing#Bypassing a part') + ').',
  'part.bypassShort': 'Replaces the selected two-pin parts with a wire between their pins in the simulation.', 'part.unbypass': 'Puts the selected bypassed parts back in the circuit.',
  'file.restoreSession': 'Ticked (the default): the tabs of the last session open again at the next start (' + ref('window#Start where you left off') + '). Unticked: a blank sheet every time.',
  'view.tolBand': 'Shades the range each scope trace takes with the parts at the ends of their tolerance, from extra live engines beside the live view. Off by default (' + ref('live#Tolerance band') + ').',
  'view.tolBandEvery': 'The tolerance band from every corner of the toleranced parts, on every free engine. Off: at most 8 engines.',
  'view.plotDrawing.auto': 'The Analysis plot draws on the graphics card where that works, else on the processor. The default (' + ref('analysis-view#Plot drawing') + ').',
  'view.plotDrawing.gpu': 'The Analysis plot always draws on the graphics card (WebGL2).', 'view.plotDrawing.cpu': 'The Analysis plot draws on the processor: compatible, slower with many traces.',
  'sim.predictor': 'Starts each time step of a Simulate transient from a point extrapolated from the last two steps. Off by default: faster on some smooth analog circuits, not exact (' + ref('analysis-view#Newton predictor') + ').',
  'file.recoverKept': 'Reopens the unsaved circuits that Start fresh kept aside after a crash, for 7 days (' + ref('window#Autosave and recovery') + ').',
  'help.suggest': 'Sends a wish to the developer: one line, what it would help you do, up to 3 pictures, and only what you tick of the circuit, a picture of the schematic and your address. Nothing is sent before Send (' + ref('window#Suggest a feature') + ').',
  'help.report': 'Sends a problem report to the developer: your text, the version, the system and the diagnostics, and only what you tick of the circuit, a picture and your address. Nothing is sent before Send (' + ref('window#Report a problem') + ').',
  'help.autoUpdates': 'Ticked (the default): BetterSPICE looks for a newer version at most once a day. Unticked: only Check for updates asks. Desktop app.',
  'help.claude': 'Lets Claude work in this tab of the web app, after you allow it. Web app.', 'help.notices': 'The third-party parts of the web app and their licences. Web app.',
  'examples.open': 'Opens the example browser.', 'help.updates': 'Asks the releases server for a newer version. Desktop app.', 'help.patch': 'Installs a patch file, with no server needed. Desktop app.', 'help.logFolder': 'Opens the folder that holds the app\'s log file, for a bug report. Desktop app.', 'file.quit': 'Closes BetterSPICE. Tabs with unsaved changes ask Save, Don\'t save or Cancel first, as closing the window does. Desktop app.', 'help.manual': 'Opens this manual (the PDF) in your PDF viewer.', 'help.guide': 'Opens the user guide, this manual inside the app (' + ref('menus#The user guide') + '). With the pointer over something, it opens at the section that explains it.', 'help.shortcuts': 'Every shortcut, with a filter box.', 'help.about': 'Version, engines, ngspice, WebView2, the settings folder, and the website.', 'help.website': 'Opens the BetterSPICE website, <b>bspicesim.com</b>, in your web browser: the live demo, the online manual and the calculators (' + ref('menus#The BetterSPICE website') + ').',
};
const ORDER = ['File', 'Edit', 'View', 'Place', 'Simulate', 'Analysis', 'Tools', 'Examples', 'Help'];
// Commands that exist only in development builds are left out.
const DEV_ONLY = /demo/i;
function menuRows() {
  const cmds = (meta.commands ?? []).filter(c => c.menu && !DEV_ONLY.test(c.id + ' ' + c.label));
  const out = {};
  for (const mn of ORDER) {
    let rows = cmds.filter(c => c.menu === mn).map(c => [fixText(c.label), c.hotkey ?? '', DESC[c.id] ?? '']);
    // the place menu: the transmission line submenu as one row, the part keys without a description grouped
    if (mn === 'Place') {
      const tl = rows.filter(r => /^(Transmission line|Differential pair):/.test(r[0]));
      rows = rows.filter(r => !/^(Transmission line|Differential pair):/.test(r[0]));
      if (tl.length) rows.push(['Transmission line ›', '', 'Submenu: ' + tl.map(r => r[0].replace(/^(Transmission line|Differential pair): /, (_, a) => a === 'Differential pair' ? 'differential ' : '')).join(', ') + '.']);
    }
    if (mn === 'File') rows.push(['Recent: <i>file</i>', '', 'Desktop only. The last 8 circuits.'], ['Clear recent files', '', 'Desktop only. Empties the list. The message offers Undo.']);
    // Help > User manual is offered only where the PDF can be found (desktop, or a server that serves it), so the app's command list may not carry it
    if (mn === 'Help' && !rows.some(r => /manual/i.test(r[0]))) rows.unshift(['User manual (PDF)', '', DESC['help.manual'] + ' Desktop, and a browser whose server has the manual.']);
    if (mn === 'Help' && !rows.some(r => /user guide/i.test(r[0]))) rows.unshift(['User guide', 'F1', DESC['help.guide']]);
    if (mn === 'Tools' && !rows.some(r => /^Calculators/.test(r[0]))) rows.push(['Calculators…', 'Ctrl+Shift+C', DESC['tools.calc']], ['Calculator window', '', DESC['tools.calcWindow']]);
    if (mn === 'Examples') rows.push(['<i>Category</i> (N)', '', 'One entry per category. Opens the browser on that category.']);
    if (rows.length) out[mn] = rows;
  }
  return out;
}
const menus = () => {
  const MENUS = menuRows();
  return `
<p>Every command lives in a menu. The same commands are in the command palette, and most have a key. The tables list each entry as the app shows it, read from the app's own command list.</p>
<h3>Using the menus</h3>
${bullets(['Click a menu title to open it. While one is open, moving the pointer over another title switches to it. Click outside to close.',
  'Keyboard: ' + k('F10') + ' opens File. ' + k('Up') + ' and ' + k('Down') + ' move between entries, ' + k('Left') + ' and ' + k('Right') + ' switch menus, ' + k('Enter') + ' runs, ' + k('Esc') + ' closes.',
  'Each row shows a tick when the setting is on, the label and the first shortcut. Greyed rows can\'t run now. Running one anyway, from the palette or a key, shows a message saying why, for example <i>"Select a part first, then assign its model (or double-click the part)."</i>',
  'Long menus use two or three columns. A menu that would run off the right edge of the window moves left to fit. Submenus such as ' + m('Place', 'Transmission line') + ' and ' + m('View', 'Scope tools') + ' open to the side. From the keyboard, ' + k('F10') + ' and the arrow keys walk the menus, ' + k('Right') + ' or ' + k('Enter') + ' on a row with a ▸ opens its submenu and ' + k('Left') + ' comes back.'])}
${Object.entries(MENUS).map(([mn, rows]) => `<h3>${mn}</h3>${has0('menu-' + mn.toLowerCase()) ? `<div class="menurow"><div class="mshot">${fig('menu-' + mn.toLowerCase(), `The ${mn} menu.`, 'menu')}</div><div class="mtable">${menuTbl(rows)}</div></div>` : menuTbl(rows)}`).join('')}
<h3>Languages</h3>
${fig('menu-languages', 'The Languages menu.', '', { crop: [590, 0, 280, 275] })}
<p>${m('Languages')} lists the installed language packs. Pick one and the app switches at once, no restart. The choice is kept for the next start.</p>
<p>Texts a pack lacks show in English. The user manual stays in English. BetterSPICE ships with 简体中文 (Chinese, Simplified), Polski (Polish), Deutsch (German), Türkçe (Turkish) and 日本語 (Japanese).</p>
${fig('lang-switched', 'The app in Chinese.', '', { crop: [0, 0, 1280, 760] })}
<h4>Language packs</h4>
<p>${m('Languages', 'Manage language packs…')} lists each pack, how many texts it has and the one in use.</p>
${fig('lang-dialog', 'The Language packs dialog.', '', { crop: [480, 95, 640, 346] })}
${bullets([
  '<b>Edit texts</b> shows English beside the pack. <b>Missing only</b> keeps the texts still to do. <b>Save</b> writes the pack.',
  '<b>New pack</b> asks for the language name, its English name, a code and the author. <b>Save pack…</b> writes a copy of every text, all empty, and <b>How to translate.txt</b> next to it.',
  '<b>Check packs</b> lists the texts each pack lacks and the keys the app no longer has.',
  '<b>Open packs folder</b> opens the folder the desktop app reads packs from. A pack put there shows up the next time the menu or dialog opens.',
])}
${fig('lang-edit', 'Edit texts: the file and place of each text, the English and this language.', '', { crop: [320, 95, 960, 600] })}
${fig('lang-new', 'New pack: the fields and a preview of the file.', '', { crop: [480, 95, 640, 860] })}
${fig('lang-check', 'Check packs: what each pack lacks.', '', { crop: [480, 95, 640, 740] })}
<p>A pack is a JSON file keyed by the English text: <code>"Pause": "暂停"</code>. <code>{x}</code> marks a value the app fills in. <code>{1}</code>, <code>{2}</code> put those values in another order. An empty text shows the English.</p>
<h3>Command palette</h3>
<p>${k('Ctrl+K')} opens a search box over every command and every part and model in the library. Type part of a name, for example <code>exp png</code> or <code>tlv9062</code>. The search matches letters in order, so a few letters are enough, and whole-word matches rank first. ${k('Up')} and ${k('Down')} choose, ${k('Enter')} runs, ${k('Esc')} closes. With nothing typed, it lists the last five commands you ran from it under <b>Recent</b>. Rows come in menu order (File, Edit, View …). Commands that can't run now are listed dimmed, after the ones that can, so the first row is never one you can't use. ${k('Enter')} on one says why, for example <i>"Select a part first."</i> or <i>"Nothing to undo."</i> Every row shows the command's menu and shortcut, so the palette is also the quickest way to learn the keys.</p>
${pair('palette', 'The command palette (Ctrl+K).', 'shortcuts', 'Help › Keyboard shortcuts (?), with its filter box.')}
<h3>Keyboard rules</h3>
${bullets(['Keys are matched by letter, so they work on any keyboard layout. With a non-Latin layout, punctuation keys follow the key position.',
  'While you type in a text or number field, every shell shortcut with Ctrl or an F-key still works, and the field commits its text first: type a stop time, then press ' + k('F5') + '. Canvas keys such as ' + k('Ctrl+Z') + ' and ' + k('Ctrl+C') + ' act on the text in the field.',
  'A focused slider keeps only its arrow, Home, End and Page keys, and a tick box or button only Space and Enter. Every other shortcut works.',
  'While a dialog or menu is open, only ' + k('Esc') + ' and ' + k('Ctrl+K') + ' reach the app. ' + k('E') + ' opens the examples only when no other dialog is open.',
  'The symbol editor turns every other key off while it\'s open, except ' + k('Esc') + '.',
  k('Esc') + ' does the most useful thing first: in a dialog field, give up the edit of that field, then close a dialog, close a menu, take over from an AI agent, leave a placing or drawing tool, and then clear the selection. So typing <code>999</code> into a field and pressing ' + k('Esc') + ' keeps the old value and leaves the dialog open. The next ' + k('Esc') + ' closes it.'])}
<h3>About</h3>
${fig('about', 'Help › About BetterSPICE.', 'narrow')}
<p>About lists the version, the live engine, the ngspice version, WebView2, Tauri, Windows and the settings folder (<code>%APPDATA%\\BetterSPICE</code>). The browser version shows the version and engine only. The <b>bspicesim.com</b> link above the table opens the website.</p>
<h3>The BetterSPICE website</h3>
<p>${m('Help', 'BetterSPICE website')} opens <b>https://bspicesim.com</b> in your web browser. The desktop app hands that one address to the system's default browser, and the app in a browser tab opens it in a new tab. The website has:</p>
${bullets(['<b>Try it</b> (<b>bspicesim.com/try.html</b>): a simplified live demo in the browser, with example circuits to run and edit and nothing to install. It is the ' + ref('viewer') + '.', '<b>The online manual</b> (<b>bspicesim.com/manual/</b>): this manual as web pages, and the PDF to download.', '<b>The calculators</b> (<b>bspicesim.com/calculators.html</b>): the design calculators of ' + m('Tools', 'Calculators') + ' in the browser.', 'Share links open there: ' + m('File', 'Share link…') + ' gives a <b>bspicesim.com/view/</b> link (' + ref('export#Share link and interactive HTML') + ').'])}
<h3>The user guide</h3>
<p>The user guide is this manual inside the app: the same text, tables and pictures, made from the same source files as the PDF, so the two cannot differ. It is part of the app, so it works offline, in every theme. The same manual is online at <b>bspicesim.com/manual/</b>. Open it with ${m('Help', 'User guide')}, with the <b>F1 help</b> hint at the right end of the status bar, or with ${k('F1')}.</p>
<h4>F1 opens the section about the thing under the pointer</h4>
${bullets([
  'Point at something and press ' + k('F1') + '. A menu or a menu entry, a toolbar button, a library group or tile, the inspector and its fields, a dock tab, a plot, the status bar, or a dialog and its tabs and steps: the guide opens at the section that explains it. Pointing at <b>Run</b> opens ' + ref('live#Run, pause, step and reset') + ', and pointing at the <b>Bode</b> tab opens ' + ref('scope#Bode tab') + '.',
  'On the schematic, a part opens the entry for its type, for example <b>Resistor</b> or <b>MOSFET (N, P)</b> in ' + ref('dev-passive') + ' and ' + ref('dev-semis') + '. A wire opens ' + ref('drawing#Wires') + ', a net label, power flag or ground opens ' + ref('drawing#Labels, flags and ground') + ', and a module box opens ' + ref('sheets') + '. A diagnostic marker opens its code in the table in ' + ref('diagnostics#Every code, A to Z') + '.',
  'With the pointer over nothing in particular, ' + k('F1') + ' opens the guide where you left it, at the contents the first time.',
  'From the keyboard, move to a control with ' + k('Tab') + ' and press ' + k('F1') + ': the guide follows the keyboard focus when you have not moved the pointer since.',
  'It works while a dialog or menu is open, without closing it: the guide appears in front. In a text or number field, ' + k('F1') + ' leaves the text and the caret alone, and the field keeps what you typed.',
  'In a pop-out window (a scope, the dock, the Analysis view), ' + k('F1') + ' opens the guide in that window.',
])}
<h4>Using the guide</h4>
${bullets([
  'The <b>Contents</b> button, and the tree beside the text when the panel is wide, list every chapter. Links in the text jump to the section they name, and <b>Back</b> and <b>Forward</b> (' + k('Alt+Left') + ', ' + k('Alt+Right') + ', or the mouse side buttons) walk your path.',
  'The search box finds every section that has all the words you type, best first. ' + k('Enter') + ' opens the first. The words are marked in the section you open.',
  '<b>Find</b> (' + k('Ctrl+F') + ') searches the section you are reading and steps through the matches with ' + k('Enter') + ' and ' + k('Shift+Enter') + '. Click a picture to enlarge it, and click it again to shrink it.',
  'Three buttons choose where the guide is shown: a <b>floating panel</b> on the right of the window (the default, wide enough to read beside the circuit, and drag its left edge to resize it), a <b>Guide tab</b> in the dock, or its own <b>pop-out window</b>. The panel and the tab are remembered. ' + k('Esc') + ' closes the panel.',
  '<b>PDF</b> in the guide\'s bar, and ' + m('Help', 'User manual (PDF)') + ', open the printable manual where the PDF is installed.',
])}
`;
};
const has0 = n => existsSync(path.join(root, 'docs', 'manual', 'img', n + '.jpg'));
const menuTbl = rows => tbl(['Command', 'Shortcut', 'What it does'], rows.map(([l, h, w]) => [`<b>${l}</b>`, h ? k(h) : '<span class="dim">none</span>', w]), 'cmds');

export { installDetails, windowCh, menus };
