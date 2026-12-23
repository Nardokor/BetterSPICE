// Part I, Learn: install, four tutorials, the concepts chapter and a tour of the window.
import { meta, fig, pair, tbl, k, m, note, tip, caution, adm, steps, bullets, see, ifsee, recover, example, ref, term, idx, callout, code } from '../lib.mjs';
import { DIAG_COUNT } from './fix.mjs';


// ------------------------------------------------------------------ install
const install = () => `
<p class="lead">BetterSPICE installs in one step and opens on a circuit that's already running. ngspice comes with the installer, so you need nothing else for the tutorials.</p>
<p>The BetterSPICE website, <b>https://bspicesim.com</b>, is the place to start: a simplified live demo that runs in your browser (<b>Try it</b>), this manual online (<b>bspicesim.com/manual/</b>) and the design calculators. In the app, ${m('Help', 'BetterSPICE website')} opens it (${ref('menus#The BetterSPICE website')}).</p>
<h3>Install the desktop app</h3>
${steps([
  'Run <code>BetterSPICE-&lt;version&gt;-Windows-Full-Setup.exe</code>, or <code>-Windows-Setup.exe</code> for the app without the vendor model files. Keep <b>Just me</b> and press <b>Next</b>. That needs no administrator rights. <b>Everyone on this PC</b> does (' + ref('install-details#Install for everyone on the PC') + ').' + see('The installer adds BetterSPICE to the Start menu, adds the Microsoft WebView2 runtime if Windows lacks it, and registers the file types <code>.bsc</code> (circuit), <code>.bspart</code> (part) and <code>.bssym</code> (symbol).'),
  'Start BetterSPICE from the Start menu.' + see('A bridge rectifier feeding an LDO opens, already running. The status bar at the bottom says <b>ngspice 47 ready</b>.') + ifsee('ngspice not found,', 'the tutorials still work. Only circuits with vendor models need ngspice. ' + ref('install-details#ngspice for vendor models') + ' says where BetterSPICE looks for it.'),
])}
<p>Double-click any <code>.bsc</code> file in Explorer to open it. If BetterSPICE is already open, the file opens in a new tab of the same window. Double-click a <code>.bspart</code> or <code>.bssym</code> file to add that part or symbol to <b>My parts</b>.</p>
<h3>Optional: PSpice for TI</h3>
<p>You need this only for Texas Instruments models that Cadence has encrypted. Install the free PSpice for TI from ti.com into its default folder (<code>C:\\Cadence\\PSpiceTI</code>). BetterSPICE finds it and runs those models in it, hidden. ${ref('accurate#PSpice for encrypted models')} explains the limits.</p>
<h3>NixOS</h3>
<p>On NixOS, use the Nix package rather than the AppImage. It builds BetterSPICE from source on the system's own WebKitGTK, Mesa and graphics drivers, with ngspice from nixpkgs and the <code>bspice</code> command line. The installer's <code>Linux/NixOS</code> folder has the flake (the source), a prebuilt copy you can import without building, and a README with the NixOS and home-manager lines.</p>
${steps([
  'Copy the flake folder to the NixOS computer and add the model library zip to the Nix store once:' + code(`
nix-store --add-fixed sha256 BetterSPICE-0.2.1-Model-Library.zip`),
  'Run it, or install it into your profile:' + code(`
nix run .#betterspice-full
nix profile install .#betterspice-full`) + see('The BetterSPICE window. The status bar says that ngspice (nixpkgs\' <code>libngspice</code>) is ready. <code>betterspice</code> without <code>-full</code> leaves out the model library (about 3 GB).'),
])}
<p>The AppImage also runs on NixOS through <code>run-betterspice-nixos.sh</code> in the same folder (it uses <code>appimage-run</code>). If the window stays blank or the start stops with an <b>EGL_NOT_INITIALIZED</b> error, check that <code>hardware.graphics.enable = true</code> is set, then try <code>WEBKIT_DISABLE_DMABUF_RENDERER=1</code> (BetterSPICE's default on Linux) or <code>=0</code> in front of the command.</p>
<h3>Updates and patches</h3>
<p>BetterSPICE keeps itself up to date. At most once a day, shortly after it starts, it reads a signed file on bspicesim.com that names the newest version, and asks GitHub only when the site does not answer. The request carries no circuit, file or personal data. An <b>Update</b> pill with the version number appears in the menu bar when there is a newer one. ${m('Help', 'Check for updates')} asks at once. ${m('Help', 'Check for updates automatically')}, or the same box in the Updates dialog and on the first start's note, turns the check off.</p>
${steps([
  'Click the pill.' + see('What changed, and how much there is to download. For a small change that is a patch: only the files that changed.'),
  'Click <b>Update</b>.' + see('The download and its check. You can keep working: the open app does not change until it starts again.'),
  'Click <b>Restart now</b>.' + see('BetterSPICE closes, asking first about unsaved work, and starts again as the new version. A short panel lists what the version brings. It shows once, and ' + m('Help', 'What\'s new') + ' opens it again.'),
])}
<p>You can also install a patch by hand, with no server and no internet. A patch is one file, <code>BetterSPICE-&lt;version&gt;-Windows-Patch.exe</code>. Double-click it: it finds the installed copy, says what will change and asks. ${m('Help', 'Install patch file')} takes the same file from inside the app. On Linux it is <code>sudo ./BetterSPICE-&lt;version&gt;-Linux-deb-Patch</code>, or <code>-Arch-Patch</code> on Arch.</p>
<p><b>Going back.</b> A patch only goes forward. After an update the Updates dialog says which version you had before and offers <b>Go back to &lt;version&gt;…</b> with the steps to take. On Windows, Debian and Arch the releases since 0.6.0 hold patches only, so going back to one of them takes two steps: install the 0.5.0 full setup from its release page, then the patch of the version you want (for example <code>BetterSPICE-0.9.0-Windows-Patch.exe</code> from the 0.9.0 page). Close BetterSPICE first, and when the setup says a newer version is installed, choose Uninstall before installing and leave the application data unticked, so your settings stay. The app downloads and runs nothing itself.</p>
<p>A patch changes the app's own files only: your circuits, settings and parts, and the model library, stay as they are. Every file is checked against the release's signature before anything changes, and if a file can't be replaced, or the PC stops half way, every file is put back. An AppImage is replaced as a whole. A Nix install can't be changed from inside the app: update it from the new flake (see the NixOS README).</p>
<h3>The browser version</h3>
<p>The same app runs in a current Chrome or Edge, without ngspice and PSpice. ${ref('install-details#Desktop or browser')} lists every difference. The installed desktop app can also open itself in a browser tab, with ngspice and everything else it has (${m('View', 'Open in browser')}, ${ref('install-details#The installed app in your browser')}). The <b>Try it</b> page of the website is the ${ref('viewer')}, a smaller build for looking at a circuit and playing with it.</p>
${tip('Next.', `Run the ${ref('quick', 'Quick start')}, or build your first circuit in ${ref('t1')}.`)}
`;

// ------------------------------------------------------------------ Tutorial 1
const t1 = () => `
<p class="lead">You'll draw an RC low-pass filter, name its nets, set its values and watch it run. It takes about fifteen minutes. At the end the output is a smaller, later copy of the input, and you can change the filter while it runs.</p>
${fig('t1-running', 'What you\'ll build: a 1 V, 1 kHz sine into a 1 kΩ resistor and a 100 nF capacitor, running, with V IN and V OUT on the scope. The corner frequency is 1 / (2π × 1 kΩ × 100 nF) = 1.59 kHz.', '', { width: 140, crop: false, alt: 'The finished RC low-pass filter running in BetterSPICE, with V IN and V OUT on the scope' })}
<div class="outcome"><div><span class="lbl">You need</span>BetterSPICE running (${ref('install')}). Nothing else.</div><div><span class="lbl">You will learn</span>Placing parts by key, wiring, net labels, typing values, probes, the timebase and sliders.</div></div>
<h3>Start a new circuit</h3>
${steps([
  'Press ' + k('Ctrl+N') + '.' + see('A new tab named <b>untitled · not saved</b> opens with an empty sheet and a start hint. The status bar says <b>Live MNA · idle</b>: the ' + term('live simulation') + ' is on, but there\'s nothing in it yet. If the open tab is already an untouched empty untitled circuit, ' + k('Ctrl+N') + ' reuses it. Otherwise a second new circuit is named <b>untitled 2</b>.'),
])}
${fig('t1-empty', 'A new circuit: an empty sheet with the start hint.', '', { width: 110, crop: false })}
<h3>Place the parts</h3>
<p>Each part has a key. The letter is also on its tile in the library on the left.</p>
${steps([
  'Press ' + k('A') + ' (AC source, a sine).' + see('A sine source follows the pointer.'),
  'Click the left part of the sheet.' + see('The source <b>V1</b> stays there. Another one follows the pointer, because placing stays on until you stop it.'),
  'Press ' + k('R') + ' (resistor).' + see('The part following the pointer turns into a resistor, lying horizontally: another part\'s key switches the part you\'re placing.'),
  'Click to the right of V1, level with its top pin.' + see('<b>R1</b> is placed.'),
  'Press ' + k('C') + ' (capacitor).' + see('A capacitor follows the pointer, lying horizontally.'),
  'Press ' + k('C') + ' again.' + see('The capacitor stands upright. While placing, the part\'s own key (or ' + k('Space') + ') rotates it.'),
  'Click to the right of R1.' + see('<b>C1</b> stands upright, right of R1.'),
  'Press ' + k('G') + ' (ground) and click under V1. Click again under C1.',
  'Press ' + k('Esc') + '.' + see('The pointer is free again: one Esc always leaves a placing tool. The sheet holds V1, R1, C1 and two grounds. Nothing is connected yet, so a red marker such as <code>E_SINGULAR</code> can sit on a part: it clears once the circuit is wired.'),
])}
${fig('t1-parts', 'The parts placed, not yet wired.', '', { width: 100, crop: false })}
<h3>Wire it</h3>
${steps([
  'Move the pointer onto the top pin of V1.' + see('The pointer becomes a crosshair and the hint says <i>"Drag to draw a wire"</i>.'),
  'Press the mouse button, drag to the left pin of R1 and release.' + see('A wire joins them.') + ifsee('a wire end in mid-air,', 'it missed the pin. Drag that end onto the pin, or press ' + k('Ctrl+Z') + ' and drag again.'),
  'Drag from the right pin of R1 to the top pin of C1.',
  'Drag from the bottom pin of V1 to the ground under it, and from the bottom pin of C1 to its ground.' + see('As the loop closes, the wires take colour and dots start to move. The circuit was running all along and now has something to run.'),
])}
${caution('Every circuit needs a ground.', 'Without one, the status bar badge turns red with <code>E_NO_GROUND</code> and nothing gets a voltage. Ground is the 0 V reference that every other voltage is measured from. Press ' + k('G') + ' and wire one in.')}
${fig('t1-wired', 'Wired: the wires take colour as soon as the loop closes.', '', { width: 100, crop: false })}
<h3>Name the nets</h3>
<p>A ${term('net')} is everything connected by wires. Naming the two that matter makes every reading say <b>IN</b> and <b>OUT</b> instead of a made-up name.</p>
${steps([
  'Press ' + k('N') + ' (net label) and click the wire between V1 and R1.' + see('A box for the name opens.'),
  'Type <code>IN</code> and press ' + k('Enter') + '.',
  'Click the wire between R1 and C1, type <code>OUT</code>, press ' + k('Enter') + ', then press ' + k('Esc') + '.' + see('The labels <b>IN</b> and <b>OUT</b> sit on the two wires.'),
])}
${fig('t1-labels', 'The nets named IN and OUT.', '', { width: 100, crop: false })}
<h3>Set the values</h3>
${steps([
  'Click R1.' + see('The ' + term('inspector') + ' on the right shows R1. <b>Resistance</b> already reads 1 kΩ, the value you need.'),
  'Click C1. Click the <b>Capacitance</b> field, type <code>100n</code> and press ' + k('Enter') + '.' + see('The field reads 100 nF. Clicking a field selects its old value, so what you type replaces it.') + ifsee('the field turned red,', 'the text isn\'t a number. Type it again: <code>100n</code> means 100 nanofarads.'),
  'Click V1. Type <code>1</code> in <b>Amplitude</b> and press ' + k('Enter') + '.',
  'Type <code>1k</code> in <b>Frequency</b> and press ' + k('Enter') + '.' + see('The small preview in the inspector shows a sine. V1 now makes 1 V peak at 1 kHz.'),
])}
${fig('t1-source', 'The inspector for V1 after the values are set: 1 V, 1 kHz.', '', { width: 70, crop: false })}
<h3>Watch it run</h3>
${steps([
  'Press ' + k('P') + ' (probe) and click the wire that carries the <b>IN</b> label, beside the label.' + see('The Scope tab at the bottom shows a trace named <b>V IN</b>.'),
  'Click the wire that carries the <b>OUT</b> label, then press ' + k('Esc') + '.' + see('A second trace, <b>V OUT</b>. Clicking a probed wire again adds nothing: a message says <i>"V OUT already shows this net"</i>.'),
  'In the toolbar, set the ' + term('timebase') + ' to <code>1m</code> by pressing ' + k('1') + '.' + see('The toolbar shows <b>1 ms/s</b>: one millisecond of circuit time per real second. One 1 kHz period now takes a second to draw.'),
  'Read the scope.' + see('V OUT peaks at about 0.85 V against 1 V at IN, and its peaks come about 89 µs (32°) after the input\'s. At 1 kHz the filter, with its corner at 1.59 kHz, has already started to cut. The note below shows the start-up.'),
  'Click C1 and drag the slider under <b>Capacitance</b> to the right.' + see('V OUT shrinks and slides later while the circuit keeps running.'),
  'Press ' + k('Ctrl+Z') + '.' + see('C1 is back to 100 nF.'),
])}
${note('A new circuit starts at rest.', 'A circuit made with File > New starts at 0 V with every capacitor empty, as if it had just been switched on. C1 charged while you closed the loop, before the probes were on. To watch it, press ' + k('Ctrl+Shift+Backspace') + ': the simulation restarts at t = 0, and V OUT climbs from 0 V and settles into the steady wave within about 0.5 ms of circuit time. To start from the settled DC state instead, turn off ' + m('Simulate', 'Start at rest (power-on)') + '. Examples and older files start from the DC operating point. ' + ref('live#Start at rest or from the operating point') + ' has the details.')}
${caution('The timebase is not time per division.', 'In BetterSPICE the timebase is how much circuit time passes per real second. The scope always shows the last 6 real seconds, so at 1 ms/s it spans 6 ms.')}
${recover([
  ['Grey wires, no dots, a red badge with <code>E_NO_GROUND</code>', 'Place a ground (' + k('G') + ') and wire it to the bottom of V1 and C1.'],
  ['<b>paused</b> in the status bar (<b>Live MNA · WASM · paused</b>)', 'Press ' + k('Ctrl+R') + '.'],
  ['A trace named after a pin, like <b>V C1 pin 1</b>', 'The probe is on a net with no name. Name the net (' + k('N') + '), then probe the label again.'],
  ['A message that the net is already probed', 'Probing the same net twice adds nothing. The existing probe is selected and flashes.'],
  ['A blur on the scope', 'The timebase is too fast. Press ' + k('1') + '.'],
  ['A wire that doesn\'t connect', 'Wires join only at their ends and at pins. Drag from pin to pin, or press ' + k('W') + ' and click both pins.'],
])}
<h3>What you did</h3>
<p>You placed parts with their keys, wired them pin to pin, named the nets, typed values with SI prefixes and watched the result live, changing a part while it ran. Keep this circuit open for ${ref('t2')}.</p>
`;

// ------------------------------------------------------------------ Tutorial 2
const t2 = () => `
<p class="lead">The live simulation shows what a circuit does. To measure it, run it with ${term('Simulate')}. You'll take the filter from Tutorial 1, run a transient, measure the delay with cursors, find the −3 dB point and sweep the resistor. About fifteen minutes.</p>
<div class="outcome"><div><span class="lbl">You need</span>The circuit from ${ref('t1')}, open and running. Or open the example <b>RC low-pass, 1.6 kHz</b> (${k('E')}): it has the same R and C.</div><div><span class="lbl">You will learn</span>Simulate (${k('F5')}), the Analysis view, cursors, the AC sweep, the parameter step and saving.</div></div>
<h3>Run a transient</h3>
${steps([
  'In the toolbar, click <b>Simulate for</b>, type <code>5m</code> and press ' + k('Enter') + '.' + see('The field reads 5 ms: the run covers the first 5 ms of the circuit\'s life.'),
  'Click <b>max step</b>, type <code>1u</code> and press ' + k('Enter') + '.' + see('1 µs: the solver never takes a longer step, so a 1 ms period gets at least 1000 points.'),
  'Press ' + k('F5') + '.' + see('The view splits. The schematic stays on top and the ' + term('Analysis view') + ' below shows V IN and V OUT from 0 to 5 ms. V OUT starts at 0 V and settles within about 0.5 ms (five time constants of 100 µs).') + ifsee('a banner that starts <i>Simulation failed:</i>,', 'read the reason in it, press <b>Dismiss</b>, and go to ' + ref('trouble') + '.'),
])}
${fig('t2-split', 'Split view after F5: the schematic on top, the transient below.', '', { width: 130, crop: false })}
<h3>Measure the delay with cursors</h3>
${steps([
  'Click <b>Cursors</b> in the plot toolbar.' + see('Two vertical lines, A (solid) and B (dashed), and a readout on the right.'),
  'Drag cursor A onto a peak of V IN, for example the one at 4.25 ms.',
  'Drag cursor B onto the next peak of V OUT.' + see('The readout gives Δ of about 89 µs, and V OUT at B of about 0.85 V.'),
])}
${fig('t2-cursors', 'Cursors A and B on a peak of V IN and the next peak of V OUT.', '', { width: 130, crop: false })}
<h3>Find the corner frequency</h3>
${steps([
  'Press ' + k('F7') + '.' + see('<b>Simulation setup</b> opens on the <b>AC sweep</b> tab, because this circuit has no AC setup yet. <b>Input source</b> is already V1, from 1 Hz to 1 MHz. The header says <i>"F7 runs it from now on · F6 opens this setup"</i>.'),
  'Click <b>Run AC sweep</b>.' + see('A Bode plot: gain flat at 0 dB, then falling 20 dB per decade, and phase going from 0° to −90°. The strip above it reads <b>−3 dB at 1.59 kHz</b>. The window stays split. The setup is saved in the circuit, so the next ' + k('F7') + ' runs the sweep at once.'),
])}
${fig('t2-ac', 'The AC sweep. The strip above the plot reads −3 dB at 1.59 kHz.', '', { width: 130, crop: false })}
<h3>Sweep the resistor</h3>
${steps([
  'Press ' + k('Shift+F7') + '.' + see('The <b>Parameter step</b> tab opens, as the circuit has no step setup yet. <b>Parameter</b> is already <code>R1.r</code>, the resistance of R1.'),
  'In <b>Values</b>, type <code>500, 1k, 2k, 4k</code>.',
  'In <b>Analysis to repeat</b>, choose <b>AC sweep</b>.',
  'Click <b>Run parameter step</b>.' + see('Four Bode curves named <code>V OUT · R1.r = 500</code> and so on. Their corners are at about 3.18 kHz, 1.59 kHz, 796 Hz and 398 Hz: double R, half the frequency.'),
])}
${fig('t2-step', 'The parameter step: one Bode curve per value of R1.', '', { width: 130, crop: false })}
<h3>Save</h3>
${steps([
  'Press ' + k('Ctrl+S') + '.' + see('A Save dialog opens. The browser version asks for the name in the window, then downloads the file.'),
  'Type <code>rc-lowpass</code> and press ' + k('Enter') + '.' + see('The tab is named <b>rc-lowpass.bsc</b> and its unsaved dot is gone. The file keeps the parts, wires, probes and every analysis setting you used.'),
])}
${recover([
  ['A plot with no traces and <i>No probes</i>', 'Probe IN and OUT first (Tutorial 1), or hold ' + k('Alt') + ' and click a net in the schematic above the plot. A plain click only selects.'],
  ['The cursors are missing', 'Click <b>Cursors</b> in the toolbar of the plot, not in the dock.'],
  ['A −3 dB point far from 1.59 kHz', 'Check R1 (1 kΩ) and C1 (100 nF) in the inspector, then press ' + k('Ctrl+F5') + ' to run the sweep again.'],
  ['Only one curve after the parameter step', 'Separate the values with commas: <code>500, 1k, 2k, 4k</code>.'],
])}
<h3>What you did</h3>
<p>You measured the filter three ways: a transient in time, an AC sweep in frequency, and a parameter step across four resistor values. ${ref('concepts')} explains why BetterSPICE has both the live simulation and Simulate, and ${ref('howto-sim')} has a page for each kind of measurement.</p>
`;

// ------------------------------------------------------------------ Tutorial 3
const t3 = () => `
<p class="lead">Real chips come with the manufacturer's own SPICE model. You'll open a ready-made linear regulator, give its op-amp a Texas Instruments model, and run that model in ngspice with Simulate. About ten minutes. Desktop app only.</p>
<div class="outcome"><div><span class="lbl">You need</span>The desktop app with <b>ngspice 47 ready</b> in the status bar.</div><div><span class="lbl">You will learn</span>Assigning a ${term('vendor model')}, what the live simulation does with it, and how to read the output and its ripple from a Simulate run.</div></div>
<h3>Open the regulator</h3>
${steps([
  'Press ' + k('E') + ', type <code>op-amp series</code>, select <b>Op-amp series regulator (LM317 principle)</b> and press ' + k('Enter') + '.' + see('A 12 V supply with 1 V of 100 Hz ripple feeds transistor Q1. Op-amp U1 compares the divided output (FB) with a 1.25 V reference and holds V out at 5 V. The scope shows V in, V out and V FB.'),
])}
<h3>Give the op-amp a vendor model</h3>
${steps([
  'Double-click U1.' + see('The model dialog opens on the <b>Library</b> tab, listing op-amp models.'),
  'Type <code>lm358</code> in the search box.' + see('LM358 rows from several libraries. The first, marked <b>BSPART</b>, is a BetterSPICE part file. The others are vendor SPICE models.'),
  'Click the row <b>LM358 · Subcircuit · 5 pins · Texas Instruments</b>, format <b>SPICE</b>.' + see('The preview on the right shows the maker, the pins and the <b>Live view</b> line: the live simulation uses a model fitted to TI\'s, and Simulate runs TI\'s file itself.'),
  'Click <b>Assign LM358</b>.' + see('A message says <i>"LM358 assigned to U1"</i>. The inspector header for U1 now names LM358.') + ifsee('a warning that the pins don\'t match,', 'choose another LM358 row with five pins, or place the LM358 from the library instead.'),
])}
${fig('t3-model', 'The model dialog with the TI LM358 subcircuit selected. The preview shows its pins and the Live view line.', '', { width: 150, crop: false })}
<h3>Run it with the vendor's model</h3>
${steps([
  'Press ' + k('F5') + '.' + see('The progress line says <b>in ngspice (vendor models)</b>. After a few seconds the Analysis view shows the three probes over 100 ms.'),
  'Read V out.' + see('V out sits at 5.00 V from the first instant, because a transient starts from the DC operating point, while V in swings between 11 V and 13 V.'),
  'Drag a box around V out to zoom in on it.' + see('A ripple of about 0.26 mV peak to peak at 100 Hz, against 2 V peak to peak at the input: the loop gain of the op-amp removes about 78 dB of it.'),
])}
${note('Live and Simulate differ here.', 'The live simulation runs a model fitted to the LM358, and its ripple is far smaller, about a microvolt: the fit doesn\'t carry the finite power-supply rejection of TI\'s model. The Simulate result comes from TI\'s own file. ' + ref('concepts#When to trust which result') + ' says which to use for what.')}
${tip('See the start-up.', 'Press ' + k('F6') + ', set <b>Start from initial conditions</b> to <b>Yes: start from the ic values</b>, and run again. The run then starts from 0 V and shows the output rising.')}
${recover([
  ['<b>ngspice not found</b>, and a banner with <code>E_NGSPICE_MISSING</code>', 'Reinstall BetterSPICE, or point <code>BSPICE_NGSPICE</code> to <code>ngspice.dll</code> (' + ref('env') + ').'],
  ['<i>"timestep too small"</i> in the banner', 'The model stalled at a rail. ' + ref('accurate#Settings saved in the circuit') + ' shows the <code>abstol=1e-9</code> option that cures it.'],
  ['The run takes a long time', 'Vendor models are slower than built-in parts. The progress bar shows how far it has got. <b>Cancel</b> stops it.'],
])}
<h3>What you did</h3>
<p>You replaced a generic op-amp with a manufacturer's model, and BetterSPICE chose ngspice to run it without being asked. The same steps work for regulators, references and current-sense amplifiers: ${ref('howto-parts#Choose the model a part uses')}.</p>
`;

// ------------------------------------------------------------------ Tutorial 4
const t4 = () => `
<p class="lead">When a part has no model, make one from its datasheet. You'll turn the AP2112K-3.3 LDO regulator into a BetterSPICE part with the ${term('Part Wizard')}, then place it and watch it regulate. About fifteen minutes, with the datasheet open beside you.</p>
<div class="outcome"><div><span class="lbl">You need</span>The AP2112 datasheet (Diodes Incorporated). Any LDO datasheet works the same way.</div><div><span class="lbl">You will learn</span>Templates, min / typ / max values with page numbers, pin mapping, and My parts.</div></div>
<h3>Choose the template</h3>
${steps([
  'Press ' + k('Ctrl+Shift+N') + '.' + see('<b>New part</b> opens on step 1, <b>Part type</b>, with the part types grouped by family.'),
  'Type <code>ldo</code> and click the tile <b>LDO regulator IC</b>.' + see('The header reads <b>Type Power · LDO regulator IC</b>, the step bar unlocks, and the right side starts showing the file being written.'),
])}
${fig('t4-template', 'Step 1, Part type, after typing ldo: the LDO templates.', '', { width: 150, crop: false })}
<h3>Fill in what the datasheet says</h3>
${steps([
  'Click <b>Next</b>. In <b>Part number (MPN)</b>, type <code>AP2112K-3.3TRG1</code>. In <b>Manufacturer</b>, type <code>Diodes Incorporated</code>.',
  'Click <b>Next</b>. In the <b>Output voltage</b> row, type <code>3.234</code>, <code>3.3</code> and <code>3.366</code> under Min, Typ and Max, and <code>4</code> as the page.' + see('The <b>Checks</b> card turns the output voltage check green.'),
  'In <b>Dropout voltage</b>, type <code>250m</code> under Typ and <code>400m</code> under Max, page <code>4</code>.',
  'Click <b>Next</b>. In <b>Common package</b>, pick <b>SOT-23-5</b>: the pin table gets five rows. Name them 1 VIN, 2 GND, 3 EN, 4 NC, 5 VOUT and click <b>Auto-assign functions</b>. Set EN to <b>other</b>.' + see('The device pin chips read <i>in → 1</i>, <i>gnd → 2</i>, <i>out → 5</i>. The simulation uses IN, GND and OUT. EN is kept in the file for the drawing and the datasheet. (The variant <b>en5</b> on step 2 has an EN pin in the model too.)'),
  'Click <b>Skip optional</b> until step 7 and press <b>Run the test circuit</b>, then go on to step 8, <b>Save</b>. Click <b>Save to My parts</b>.' + see('A message: <i>Saved AP2112K-3.3TRG1 to My parts</i>, with a <b>Place now</b> button.'),
])}
${fig('wizard-2', 'Step 3, Electrical: Min, Typ and Max, the unit, and the page of the datasheet each value came from.', '', { crop: [62, 50, 1100, 560] })}
${fig('t4-saved', 'Saved to My parts: the message offers Place now.', '', { width: 120, crop: false })}
<h3>Try the part</h3>
${steps([
  'Open a new circuit (' + k('Ctrl+N') + '). In the library, open <b>My parts</b> and click <b>AP2112K-3.3TRG1</b>, then click the sheet.',
  'Place a DC source (' + k('V') + ') of <code>5</code> V on its input, a <code>33</code> Ω resistor (' + k('R') + ') from its output to ground, and a ground on its GND pin.',
  'Hold the pointer over the output wire.' + see('3.30 V: the typical value you typed. The load draws 100 mA.'),
  'Select the source and type <code>3.4</code>, then <code>3.3</code>, in its voltage field.' + see('At 3.4 V in, the output still reads 3.30 V. At 3.3 V in it falls to 3.25 V: the input has come within the dropout. At 100 mA the dropout is only about 50 mV. The 250 mV you typed is at the full 600 mA.'),
])}
${recover([
  ['A red check, <i>No package pin is mapped to IN, GND, OUT</i>', 'Go back to step 4 and give each of those functions a package pin.'],
  ['The part is missing from My parts', 'Step 8 has two buttons. <b>Save to My parts</b> adds it to the library. <b>Save</b> only writes a file.'],
  ['The output reads 0 V', 'Check that the GND pin is wired to ground and the source is on IN, not OUT.'],
])}
<h3>What you did</h3>
<p>You made a part file (<code>.bspart</code>) with real datasheet limits, and BetterSPICE built its live model from the typical values. ${ref('wizard')} describes every step and check, and ${ref('templates')} lists every template.</p>
`;

// ------------------------------------------------------------------ concepts
const FLOW_SVG = `<svg viewBox="0 0 520 96" width="100%" role="img" aria-label="From drawing to answer: the drawing becomes nets and parts, the checks run, then the live simulation or Simulate solves it and you read the result" style="font-family:Barlow;font-size:11px">
<g fill="none" stroke="#0D0D0D" stroke-width="1.2">${[0, 1, 2, 3].map(i => `<rect x="${i * 132}" y="20" width="110" height="52" rx="2"/>`).join('')}</g>
<g fill="#FF6B00">${[0, 1, 2].map(i => `<path d="M${i * 132 + 126} 46 l-14 -5 v10 z"/>`).join('')}</g>
<g fill="#0D0D0D" font-weight="700">${['Your drawing', 'Nets and parts', 'Live or Simulate', 'What you read'].map((t, i) => `<text x="${i * 132 + 8}" y="38">${t}</text>`).join('')}</g>
<g fill="#444">${[['parts, wires,', 'labels, values'], ['checks run here:', 'E_ and W_ codes'], ['solve the circuit', 'equations'], ['colours, scope,', 'plots, tables']].map(([a, b], i) => `<text x="${i * 132 + 8}" y="54">${a}</text><text x="${i * 132 + 8}" y="66">${b}</text>`).join('')}</g>
</svg>`;
const concepts = () => `
<p class="lead">BetterSPICE runs every circuit in two ways. The ${term('live simulation')} shows what it does while you draw. ${term('Simulate')} measures it, with the manufacturers' own models where a part has one. <b>Live shows. Simulate measures.</b></p>
<h3>Two ways to run a circuit</h3>
${tbl(['', 'When it runs', 'Use it to'], [
  ['<b>Live simulation</b>', 'Always, from the moment a circuit opens. ' + k('Ctrl+R') + ' pauses it.', 'See the circuit work while you edit. Built-in parts and discrete vendor models (diodes, transistors) use the same equations as ngspice. Vendor chips such as op-amps use a model fitted to the vendor\'s.'],
  ['<b>Simulate</b>', 'When you press ' + k('F5') + ', or run an analysis from the <b>Analysis</b> menu.', 'Measure: transient, AC sweep, DC sweep, operating point, parameter step, FFT. Circuits with vendor chips run the vendor\'s own model files in ngspice, or in PSpice for TI when Cadence encrypted the model. Both run hidden.'],
])}
<p>You never choose the engine. A Simulate run of built-in parts uses the ${term('BetterSPICE engine')}. A circuit with a vendor model file goes to ${term('ngspice')}, and one with an encrypted file goes to ${term('PSpice for TI')}. ${ref('accurate#Which engine runs')} has the full rule.</p>
<h3>How a run starts</h3>
<p>The live simulation of a circuit made with ${m('File', 'New')} starts <b>at rest</b>: every node at 0 V, every capacitor empty, as at power-on. A first RC filter then charges where you can see it. Examples and files saved before this option start from the ${term('DC operating point')}, the settled state, so a regulator opens already regulating. ${m('Simulate', 'Start at rest (power-on)')} switches the circuit between the two and restarts it from t = 0. Simulate always starts from the operating point, unless the circuit asks for initial conditions (${ref('accurate#Settings saved in the circuit')}).</p>
<h3>From drawing to answer</h3>
<figure class="col"><div style="padding:2mm 0">${FLOW_SVG}</div><figcaption><span class="fn">Flow</span><span>Every change to the drawing goes through the same path, many times a second for the live simulation.</span></figcaption></figure>
<p>Before the circuit is solved, BetterSPICE checks it for a ground, a path from every net to ground, and sources that short themselves. A problem becomes a ${term('diagnostic')}: a code, a sentence that names the part and the net, and the fix. <code>E_</code> codes stop the run. <code>W_</code> codes are warnings and it keeps running. There are ${DIAG_COUNT} codes, all in ${ref('diagnostics')}.</p>
<h3>Nets and ground</h3>
<p>A ${term('net')} is a set of pins joined by wires, labels or flags. Every pin on a net has the same voltage. Two labels with the same name are one net even with no wire between them. A wire that only crosses another doesn't connect to it.</p>
<p>${term('Ground')} (key ${k('G')}) is net <code>0</code>, the 0 V reference. Every voltage BetterSPICE shows is measured from it, so every circuit needs one, and every net needs a DC path to it. A net that only connects through capacitors has nothing to set its voltage (<code>E_FLOATING_NET</code>).</p>
<p>A side that must not share that ground, such as a transformer secondary or the output of an optocoupler, gets an ${term('isolated ground')}: a ground symbol with its own name, like <code>ISO1</code>. All grounds with that name are one ${term('ground domain')}. Its side is referenced to net 0 only through a 1 GΩ, 10 pF isolation barrier, the way a real isolation barrier leaks. The barrier belongs to the domain: change it on any symbol of the domain and it changes for all of them.</p>
<h3>Parts, models and where a value comes from</h3>
<p>A ${term('part')} is what you place: R1, Q3, U2. Its ${term('model')} says how it behaves. A new part simulates with built-in typical values, and the inspector says <b>Generic (no vendor model)</b>. Assigning a model from the library replaces them.</p>
${tbl(['Value comes from', 'When', 'Example'], [
  ['Built-in typical value', 'A part placed from a key or a tile, with no model.', 'A new NPN has bf = 100.'],
  ['Vendor model card', 'A discrete model (.model D, NPN, NMOS and so on) from the library. The live simulation uses the same equations as ngspice.', 'A 2N3904 takes bf, is and vaf from the vendor file.'],
  ['Fitted from the vendor model', 'A vendor subcircuit, such as an op-amp. The live simulation uses a behavioural model fitted by running the vendor\'s. Simulate runs the vendor file itself.', 'TLV9062: gain-bandwidth and slew rate measured from TI\'s model.'],
  ['Quick model', 'Datasheet numbers you typed in the Quick model tab.', 'Vth = 2 V and Rds(on) = 20 mΩ become vto and kp.'],
  ['Part file (.bspart)', 'A part made with the Part Wizard. The live model uses the typical value, or the middle of min and max.', 'An LDO with V_OUT 3.234, 3.3, 3.366 V.'],
  ['You', 'Typed in the inspector, on the canvas, with a slider, or set by an AI agent.', ''],
])}
<h3>Exact and approximate</h3>
<p>Every device type is in one of two ${term('Class', 'classes')}. ${term('Exact')} devices use the same equations as ngspice and are compared with it signal by signal. ${term('Approximate')} devices are behavioural models measured against a reference. The class is in every device table in Part VI and in the report.</p>
${tbl(['Class', 'Devices', 'How it\'s checked'], [
  ['Exact', 'Resistor, capacitor, inductor, sources, switch, diode, BJT, MOSFET level 1, JFET, controlled sources, transformer', 'The same netlist runs in BetterSPICE and ngspice-47, and every signal is compared within a tolerance (' + ref('verify') + ').'],
  ['Approximate', 'Power blocks, controller ICs, op-amp macromodels, sensors', 'Compared with the vendor model or a transistor-level reference. The report gives the error.'],
])}
<h3>When to trust which result</h3>
${tbl(['Your question', 'Use'], [
  ['Does the circuit work, and how does it react when I change it?', 'The live simulation.'],
  ['What exactly is the ripple, the overshoot or the settling time?', 'Simulate (' + k('F5') + ') with a small <b>max step</b>.'],
  ['Does an op-amp clip, and how close does it get to its rails?', 'Simulate with the vendor model. The live simulation uses a fitted model.'],
  ['What are the gain and phase margins?', 'The AC sweep (' + k('F7') + ').'],
  ['Does it still work across component tolerances?', 'A parameter step over the minimum, typical and maximum values.'],
])}
${caution('Vendor models have limits too.', 'A vendor macromodel is a model, not the part. The TI TLV9062 model cannot drive its output below about 50 mV from the negative rail, while the datasheet allows 20 mV. Check results that depend on the edge of a model against the datasheet.')}
<h3>If you know SPICE</h3>
${bullets([
  'You never choose an engine. The live view always runs the BetterSPICE engine, and Simulate picks BetterSPICE, ngspice or PSpice for TI from the models in the circuit.',
  'Probes and every analysis setting are saved in the circuit file.',
  'In input fields, <code>M</code> and <code>Meg</code> both mean mega. In a netlist or vendor file, and on the <code>bspice</code> command line, <code>M</code> means milli. Type <code>1Meg</code> to be safe everywhere.',
  'The ' + term('timebase') + ' is circuit time per real second, not time per division.',
  'Vendor <code>.lib</code> and <code>.subckt</code> files from TI, ADI, LTspice, PSpice and HSPICE run in ngspice, converted where needed (' + ref('catalogue#Dialects and conversion') + ').',
  'Hierarchical sheets are flattened before the solve. <code>uic</code>, the integration method and <code>.options</code> can be stored in the circuit (' + ref('accurate#Settings saved in the circuit') + ').',
])}
<h3>Desktop and browser</h3>
<p>The Windows desktop app has everything in this manual. The browser version has the editor, the live simulation, the analyses in the BetterSPICE engine, the library, the Part Wizard and the symbol editor, but no ngspice or PSpice runs, no native file dialogs and no recent files (${ref('install-details#Desktop or browser')}).</p>
`;

// ------------------------------------------------------------------ tour of the window
function windowFigure() {
  const R = meta.regions ?? {};
  const W = 1600, H = 1000;
  const marks = [
    ['menu', 1, 0.33, 0.5], ['toolbar', 2, 0.5, 0.5], ['simgrp', 3, 0.5, 0.5], ['viewsw', 4, 0.5, 0.5], ['library', 5, 0.5, 0.35], ['canvas', 6, 0.5, 0.3],
    ['inspector', 7, 0.5, 0.5], ['measurements', 8, 0.5, 0.2], ['dock', 9, 0.4, 0.45], ['status', 10, 0.5, 0.5],
  ].filter(([nm]) => R[nm]).map(([nm, i, fx, fy]) => { const r = R[nm]; return `<span class="pin" style="left:${((r.x + r.w * fx) / W * 100).toFixed(2)}%;top:${((r.y + r.h * fy) / H * 100).toFixed(2)}%">${i}</span>`; }).join('');
  return callout('window', marks, 'The BetterSPICE window with a circuit running. The numbers match the table below.', { alt: 'The BetterSPICE window with ten numbered areas: menu bar, toolbar, Simulate group, view switch, library, canvas, inspector, Measurements, dock and status bar' });
}
const pinCell = n => `<span class="pin inline">${n}</span>`;
const tour = () => `
<p class="lead">One window holds everything. There's no settings dialog: what you change is remembered.</p>
${windowFigure()}
${tbl(['', 'Area', 'What it\'s for'], [
  [pinCell(1), '<b>Menu bar</b>', 'File, Edit, View, Place, Simulate, Analysis, Tools, Examples, Help. On the right: the <b>Follow AI</b> switch, the circuit name with <b>saved</b>, <b>edited</b>, <b>not saved</b> or <b>an example: Save as keeps a copy</b>, and the view switch.'],
  [pinCell(2), '<b>Toolbar</b>', 'File, undo, drawing tools, <b>Run</b> / <b>Pause</b>, Step, Reset, the circuit time, the timebase and the current dots.'],
  [pinCell(3), '<b>Simulate group</b>', '<b>Simulate for</b> (stop time), <b>max step</b> and the <b>Simulate</b> button (' + k('F5') + ').'],
  [pinCell(4), '<b>View switch</b>', 'Schematic, Analysis or Split.'],
  [pinCell(5), '<b>Library</b>', 'Search, source filters, My parts and the part families with their symbols and models.'],
  [pinCell(6), '<b>Canvas</b>', 'The schematic. While it runs, wire colour is voltage and moving dots are current. Hold the pointer over anything for its readings.'],
  [pinCell(7), '<b>Inspector</b>', 'The selected part: live readings, model, parameters with sliders.'],
  [pinCell(8), '<b>Measurements</b>', 'Every part with its value, voltage, current and power, live.'],
  [pinCell(9), '<b>Dock</b>', 'The Scope, Bode, FFT, Logic, Console, Diagnostics and Activity tabs.'],
  [pinCell(10), '<b>Status bar</b>', 'The live engine and whether it\'s running or paused, the timestep, the diagnostics badge and a hint for the active tool.'],
], 'legend')}
<h3>Signs of state</h3>
${tbl(['You see', 'It means'], [
  ['<b>running</b> or <b>paused</b> after the engine name in the status bar', 'The live simulation is on, or paused (' + k('Ctrl+R') + '). Nothing is drawn on the canvas for these two states.'],
  ['A red <b>Halted · <i>code</i></b> pill on the canvas and a red <b>Halted</b> button in the toolbar', 'The live simulation stopped on an error. Click either to open Diagnostics. This is the only state that\'s also shown on the canvas.'],
  ['A number on the status bar\'s Diagnostics badge', 'Red when there\'s an error, amber when there are only warnings. Click it, or press ' + k('Alt+6') + '.'],
  ['<b>Live MNA · WASM · running</b> in the status bar', 'The fast live engine. <b>Live MNA · JS</b> is the slower fallback for when the fast engine cannot load. <b>idle</b> instead of running: the sheet is empty.'],
  ['<b>ngspice 47 ready</b>', 'Simulate can run vendor models (desktop).'],
  ['A dot on a tab', 'Unsaved changes. BetterSPICE autosaves them for recovery anyway.'],
  ['<b>example</b> after a tab name', 'An example you opened. It\'s not your file: Save as keeps a copy.'],
  ['A violet <b>AI · <i>name</i></b>', 'An AI agent is working in this circuit (' + ref('agents') + ').'],
])}
<p>Every area is described in detail in ${ref('window')}.</p>
`;


// ------------------------------------------------------------------ the guided tours
const tours = () => `
<p class="lead">BetterSPICE teaches itself on a practice circuit. The <b>Quick intro</b> takes about two minutes. The <b>Full tour</b> goes through every part of the app, a chapter at a time. Both ask you to do the thing, with your own mouse and keys.</p>
<h3>Start a tour</h3>
<p>The first time BetterSPICE opens on a computer, a welcome card offers both. It shows once. <b>Not now</b> closes it and says where the tours are. They are always under <b>Help</b>: <b>Quick intro</b> and <b>Full tour</b>. The command palette (${k('Ctrl+K')}) finds them too: type <code>tour</code>.</p>
<h3>What a step looks like</h3>
<p>The window dims and turns gray everywhere except the part the step is about, which stays at full brightness inside a thin orange outline. A card sits beside it, never on top of it, with a pointer to the thing, a title, a sentence or two, <b>Step N of M</b> and a progress bar. The spotlight follows the real element when you resize the window or open a pane.</p>
${tbl(['On the card', 'What it does'], [
  ['<b>Next</b> and <b>Back</b>', 'Move one step on or back. The first step has no Back. ' + k('→') + ' or ' + k('Enter') + ' is Next and ' + k('←') + ' is Back, on a step you only read.'],
  ['<b>Try it</b> steps', 'Wait for you. The card says <b>Waiting for you</b> until the change is really there (a part placed, a wire joining two pins, a probe added, a run started), then <b>Done</b> and Next. While it waits, only the highlighted area answers clicks.'],
  ['<b>Do it for me</b>', 'Makes the same change itself, so you can see it done. Ctrl+Z takes it back like any edit.'],
  ['<b>Skip step</b>', 'Goes on without doing it. Later steps put in what they need themselves, so nothing gets stuck.'],
  ['<b>Not quite</b>', 'A short correction when you did something else, for example placed a different part.'],
  ['<b>Skip tutorial</b> or ' + k('Esc'), 'Asks <b>Leave the tour?</b>. ' + k('Esc') + ' first closes a menu, a dialog or a tool you have open, then asks.'],
])}
<h3>Your own work is not touched</h3>
${bullets([
  'The tour works in its own tab, <b>Practice circuit</b>. Your circuits stay in their tabs, with their unsaved edits, undo history, selection and view, exactly as they were.',
  'The practice circuit is never saved, never autosaved and never counted as unsaved changes, so closing the window in the middle of a tour asks nothing and leaves nothing behind.',
  'What the tour changes in the window (the view, hidden panes, the dock tab, run or pause, the timebase, the library search) is put back when it ends.',
])}
<h3>The Quick intro</h3>
<p>Eight steps: find parts in the library, place a resistor (${k('R')}), wire it in, close the loop, add a probe (${k('P')}), run it and read the scope (${k('Ctrl+R')}, ${k('1')} to ${k('4')}), change a value while it runs, and where to come back to.</p>
<h3>The Full tour</h3>
<p>Eleven chapters, listed when you start it. Pick any chapter. The list ticks the ones you finished, and <b>Continue</b> takes you back to the step you left, even after you close the app.</p>
${tbl(['Chapter', 'Covers'], [
  ['1 The window', 'Menus, toolbar, library, sheet, inspector, dock, the command palette.'],
  ['2 Drawing and editing', 'Place, move, rotate, name nets, undo, copy and delete.'],
  ['3 Parts and the library', 'Search, vendor filters, My parts, the Part Wizard, family keys.'],
  ['4 Models', 'Vendor models, the <b>≠ datasheet</b> note, Assign model, Edit a copy of a model, Quick model.'],
  ['5 Live simulation and the inspector', 'Pause and step, the timebase, changing a part while it runs, colours and current dots.'],
  ['6 Probes, scopes and the dock', 'Probes, trace chips, a second scope, the Bode and FFT tabs.'],
  ['7 Simulate and analysis', 'F5 transient, F7 AC sweep, the other analyses, the Analysis view.'],
  ['8 Sheets, subcircuits and modules', 'Create a module, open it, the pin window, the Monitor, back up.'],
  ['9 Digital, control and MCU', 'Gates, the logic analyzer, the Console, controllers.'],
  ['10 Reports, export and import', 'The report, image and netlist export, KiCad and EasyEDA Pro import.'],
  ['11 Examples, AI agents and help', 'The examples, working with an AI agent, the shortcut list, Help.'],
])}
`;

export const LEARN = { id: 'p1', roman: 'I', title: 'Learn', tab: 'Learn', blurb: 'Install, a guided first circuit in two parts, a vendor model, a part of your own, and how BetterSPICE thinks. Read it in order once.', chapters: [
  { key: 'install', title: 'Install and start', kind: 'howto', body: install },
  { key: 't1', title: 'Tutorial 1: Draw an RC filter and watch it run', short: 'Tutorial 1', kind: 'tutorial', body: t1, indexHeadings: false },
  { key: 't2', title: 'Tutorial 2: Measure it exactly', short: 'Tutorial 2', kind: 'tutorial', body: t2, indexHeadings: false },
  { key: 't3', title: 'Tutorial 3: A regulator with a vendor model', short: 'Tutorial 3', kind: 'tutorial', body: t3, indexHeadings: false },
  { key: 't4', title: 'Tutorial 4: Make a part with the Part Wizard', short: 'Tutorial 4', kind: 'tutorial', body: t4, indexHeadings: false },
  { key: 'concepts', title: 'How BetterSPICE thinks', kind: 'explanation', body: concepts },
  { key: 'tour', title: 'A tour of the window', kind: 'explanation', body: tour },
  { key: 'tours', title: 'The guided tours', kind: 'explanation', body: tours },
] };
