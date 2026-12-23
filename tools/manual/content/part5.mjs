// Part V (UI side): import and export. Part VI: examples, shortcuts, accuracy, troubleshooting.
import { readFileSync, existsSync } from 'node:fs';
import path from 'node:path';
import { root, fig, pair, tbl, k, act, m, note, caution, steps, bullets, example, fields, ref, code, esc, prose } from '../lib.mjs';
import { EXAMPLES, N } from './part1.mjs';

// ------------------------------------------------------------------ import
export const importCh = () => `
<p>${m('File', 'Import KiCad / EasyEDA / LTspice / Altium / Multisim / SPICE…')} (${k('Ctrl+I')}), or Import in the toolbar, reads a schematic from another tool and opens it as a new circuit in its own tab.</p>
${tbl(['Tool', 'Files'], [
  ['KiCad 6 to 10', '<code>.kicad_sch</code>, <code>.kicad_pro</code>, or a <code>.zip</code> of the project'],
  ['EasyEDA Pro', '<code>.epro</code>, <code>.epro2</code>, or a local project <code>.eprj</code> or <code>.eprj2</code>'],
  ['LTspice', '<code>.asc</code>'],
  ['Altium Designer', '<code>.SchDoc</code>, the project <code>.PrjPcb</code>, or a <code>.zip</code> of the project folder'],
  ['Multisim 11 to 14', '<code>.ms11</code>, <code>.ms12</code>, <code>.ms13</code>, <code>.ms14</code>'],
  ['SPICE netlist', '<code>.cir</code>, <code>.net</code>, <code>.sp</code>, <code>.spi</code>, <code>.spice</code>, <code>.ckt</code>'],
])}
<p>An LTspice schematic comes in with its parts, wiring, symbols and SPICE models. Each part gets the model LTspice itself would use: the <code>.model</code> lines on the schematic, the files it includes and LTspice\'s standard libraries. Symbols come from the <code>.asy</code> files next to the schematic, or from an installed LTspice. LTspice's 104 standard symbols (resistor, capacitor, inductor, sources, diodes, transistors, op-amps and the rest) also work without LTspice, in the web app too. A vendor or custom symbol needs its <code>.asy</code> file next to the schematic. A value such as <code>200</code> is 200 ohm, as in LTspice. LTspice hierarchical blocks and digital gates come in as boxes.</p>
<p>A Multisim design keeps Multisim's values, SPICE models and sheet positions. BetterSPICE draws its own symbols there and wires them. Potentiometers, variable parts and interactive sources come in at the setting saved in the file, switches in their default position. The function generator becomes a source, the oscilloscope's inputs and Multisim's probes become probes, and the Import report lists the readings Multisim saved with its probes, so the two can be compared. Multisim 10 and older and Multisim Live <code>.msjs</code> files are not read: save the design again in Multisim 11 or newer, or export a SPICE netlist.</p>
<p>An Altium design comes in with its sheets, sheet symbols and wiring, and nets join across sheets the way the project's net identifier scope says (hierarchical, flat or global). In the desktop app choose the <code>.PrjPcb</code>, and its sheets are read from the same folder. In a browser choose a <code>.zip</code> of the project folder. Each part keeps its parameters and the simulation model it names. Signal harnesses and repeated (multi-channel) sheets are not followed yet, and the Import report names each one.</p>
<p>A SPICE netlist has no drawing: every element becomes a part, placed with the sources on the left and wired part to part. <code>.model</code>, <code>.subckt</code>, <code>.param</code> and <code>.include</code> are read, and <code>.tran</code>, <code>.ac</code>, <code>.dc</code> and <code>.op</code> fill the Analysis setup. B sources and other elements without a part of their own come in as a block that Simulate runs as written.</p>
${fig('ltspice-import', 'LTspice\'s astable multivibrator example after the import, with probes on the two collectors, in Split view after a Simulate run.', '', { crop: [280, 84, 1000, 890] })}
${caution('Hierarchical KiCad designs.', 'Choose the project <code>.zip</code>. A <code>.kicad_sch</code> or <code>.kicad_pro</code> chosen on its own cannot bring its sub-sheet files with it. LTspice models are also in the library.')}
<h3>What the importer does</h3>
${steps([
  'Reads every symbol, wire, label, power flag, junction and sheet.',
  'Matches each symbol to a BetterSPICE device by its library name, value and reference, with a rule for each kind of part: resistors, capacitors, inductors, diodes, transistors, op-amps, regulators, connectors and more.',
  'Maps the symbol\'s pins to the device\'s pins and checks that every net still has the same pins as in the source.',
  'Keeps parts it can\'t match as boxes with their pins, so the drawing is complete.',
  'Adds a DC source for each supply rail named like a voltage (for example <code>+3V3</code>) that nothing drives, so the board can run.',
  'Where a part names a vendor model in the project, keeps it for Simulate and fits the live model from the catalog model of the same name.',
])}
<p>A bare resistor value from KiCad or EasyEDA, such as <code>500</code>, is 500 Ω. The three-digit marking code (<code>104</code> = 100 nF) is read on capacitors only. An <code>.epro</code> that holds an entry over 256 MB is refused at once with a short message, before anything is unpacked.</p>
${fig('import-cir', 'The Import report of a SPICE netlist dropped on the window.')}
${pair('import-multisim', 'A Multisim .ms13 file.', 'import-altium', 'An Altium .SchDoc: a part it could not match is placed as a box, with Assign model.')}
<h3>The Import report</h3>
${fig('import-report', 'The Import report after a KiCad import.')}
<p>While the importer runs, a message says <i>"Importing &lt;file&gt;…"</i>, and a second import waits for it. The report opens after the import. It has a summary sentence, number tiles and sections. Rows that name a part are links: a click selects the part, zooms to it (no further than a fit, 1.3×) and closes the report. Parts that were not recognised have an <b>Assign model…</b> button. ${m('File', 'Import report…')} reopens the report of an imported tab.</p>
${tbl(['Item', 'Meaning'], [
  ['Format, Grid in mm', 'The source tool and its grid.'],
  ['Components, Recognised, Not recognised, Skipped', 'How many symbols, how many became simulated devices, how many stayed boxes, and how many have no electrical meaning (logos, mounting holes).'],
  ['Recognised share', 'Recognised as a percentage of the parts that could be.'],
  ['Nets in the source / in the circuit, Pins checked', 'The net check: every net must keep the same pins.'],
  ['Joined with ~ labels, Nets merged', 'Nets joined by name, as the source tool did.'],
  ['Not recognised (placed as boxes)', 'Shown first. Each part with its symbol and the reason.'],
  ['Errors', 'Shown first, red: problems that stopped part of the import, counted in the summary line, such as <i>"0 warnings, 1 error"</i>.'],
  ['Warnings', 'Amber: importer diagnostics with their codes and fixes, and <code>I_MODEL_FIT</code> where live values came from a catalog model.'],
  ['Recognised', 'Each part: reference, symbol, device type and variant, value, model, confidence, pin map and the rule that matched it.'],
  ['Skipped, Added supplies, Sheets', 'What was left out, which sources were added, and the sheet structure.'],
])}
${note('Boards without supplies or models.', 'An imported board draws completely, but ICs without a model leave their nets undetermined, and a board with no source runs at 0 V. A circuit with no source raises <code>W_NO_SOURCE</code> and the message <i>"No supply in the imported circuit: add a DC source."</i> Assign models to the ICs that matter and add a source.')}
${example('Import a KiCad project', ['Zip the KiCad project folder.', 'Press ' + k('Ctrl+I') + ' and choose the zip.', 'Read the Not recognised section. Assign a model to each IC that matters (' + k('Ctrl+M') + ').', 'Add a DC source if the report didn\'t add one, and press Ctrl+R.'], 'The board runs. Hover any net to read its voltage, and probe the rails to check them.')}
<p>Command line: <code>bspice import board.kicad_sch --out board.bsc --report report.json</code>, with <code>--flat</code> for one flat sheet and <code>--no-supplies</code> to add no sources (${ref('cli')}).</p>
`;

// ------------------------------------------------------------------ export
export const exportCh = () => `
<h3>Export image</h3>
${fig('export-image', 'Export image: format, colours, background and what to include.')}
<p>${m('File', 'Export image (SVG / PNG)…')} (${k('Ctrl+Shift+P')}) saves a picture of the whole open sheet with a small margin, without the grid or the selection. The preview updates as you change the options.</p>
${fields([
  ['Format', 'SVG, PNG', 'SVG', 'SVG stays sharp at any size, for documents. PNG is for chat and slides.'],
  ['Colours', 'Light (print), Dark, As on screen', 'Light (print)', 'The colour theme of the picture.'],
  ['Live voltage colours', 'Off, On', 'Off', 'Wires coloured by their present voltage, or neutral.'],
  ['Background', 'Filled, Transparent', 'Filled', ''],
  ['Diagnostic markers', 'Hide, Show', 'Hide', 'Include the red and amber markers.'],
  ['Resolution', '1x, 2x, 4x', '2x', 'PNG only. Pixels per screen pixel at 100 % zoom.'],
])}
<p>The file is named after the circuit, for example <code>rc-filter.svg</code> or <code>rc-filter@2x.png</code>. A PNG is at most 16 384 px on a side, and a sheet too large for 4x is exported at the largest scale that fits, with a message. An empty sheet gives <i>"Nothing to export: the sheet is empty."</i></p>
<h3>Export SPICE netlist</h3>
${fig('export-netlist', 'Export SPICE netlist: the format on the left, the netlist on the right.')}
<p>${m('File', 'Export SPICE netlist…')} (${k('Ctrl+Alt+N')}) shows the circuit as an ngspice netlist and saves it as <code>.cir</code>. <b>Flat</b> merges the sheets. <b>Hierarchical</b> writes one <code>.subckt</code> for each sheet. <b>Written</b> counts the lines and transistors, and names the parts that were left out. <b>Copy</b> puts the netlist on the clipboard and <b>Export .cir</b> saves it. Parts that are only a symbol are left out and the message counts them. It also names sheets left out because their contents aren't loaded. From 0.7.0 it also writes comparators, the 555 and 556 timers, regulators of every kind, LDOs, supercapacitors, three-terminal capacitors, ferrite beads, crystals, resonators and varistors with the datasheet fields they carry, each checked against ngspice. From 0.8.0 the voltage-controlled switch exports with the engine's own smooth law and is compared point by point. From 1.3.0 panel switches export at the position they have in the schematic. Relays, motors, self-heating thermal parts, memories and microcontrollers have no netlist equivalent. From 1.1.0 the file is the deck Simulate runs: a line that the run leaves out of model text, such as a <code>.control</code> block, is a <code>* left out:</code> comment in it too. For a circuit with a vendor model, <code>bspice export-spice</code> writes the netlist Simulate runs, with the vendor libraries in their namespaces. If the export fails, the message gives the first problems with their fixes and the rest go to Diagnostics as <code>E_EXPORT</code>.</p>
<p>The example <code>basics/rc-charge.bsc</code> exports as:</p>
${code(`* RC charge and discharge
* exported by bs-engine for ngspice
V1 IN 0 DC 0 PULSE(0 5e0 0 1e-6 1e-6 5e-3 1e-2)
R1 IN C1 1e3
C1 C1 0 1e-6`)}
<p>Every model parameter is written out, so ngspice's own defaults never change the result. Transmission lines export as T or LTRA elements. Behavioural parts (power blocks, controllers, most of the extended library) are written as comments, because ngspice has no equivalent.</p>
<h3>Export EasyEDA Pro project and KiCad schematic</h3>
<p>${m('File', 'Export EasyEDA Pro…')} and ${m('File', 'Export KiCad schematic…')} (desktop app only) write the circuit for board layout: an EasyEDA Pro <code>.epro2</code> project, or a KiCad <code>.kicad_sch</code> with its <code>.kicad_pro</code> next to it under the same name. An existing <code>.kicad_pro</code> is kept. The command line does the same with <code>bspice export-easyeda</code> and <code>bspice export-kicad</code>.</p>
<p>The dialog offers a short file name: the circuit name cut at whole words to 24 characters, then the date. Type any name; the extension stays fixed. <b>Save</b> (or Enter) opens the Save dialog in the circuit's folder. <b>Parts</b> is the count the export draws. <b>Left out</b> says what is not written; click it to open the list. KiCad names each part it skips with the reason. EasyEDA names kinds (probes, parts with no pins, rectangles), not single parts. If the circuit cannot be exported, one line says why and Save stays off.</p>
<h3>Export Faust</h3>
${fig('export-faust', 'Export Faust: the options on the left, the program on the right.', '', { crop: [300, 180, 1000, 640] })}
<p>${m('File', 'Export Faust program (.dsp)…')} writes an audio circuit as a <a href="https://faust.grame.fr">Faust</a> program (<code>.dsp</code>). It runs as a plugin, a standalone application or in a web page. The program on the right follows the options as you change them.</p>
${tbl(['Option', 'What it does'], [
  ['Method', '<b>Linear (sos)</b>: the small-signal response as second-order sections. <b>Nonlinear (dk)</b>: keeps diodes, transistors and pots, solved each sample. <b>Wave digital (wdf)</b>: a <code>wdmodels.lib</code> tree for series-parallel circuits with one diode port. <b>Auto</b> picks dk when the circuit needs it.'],
  ['Inputs', 'The voltage sources fed by the audio input. Default: the AC analysis source.'],
  ['Outputs', 'The voltage probes written out. Default: every probe not on a source.'],
  ['Sample rates', 'One set of matrices per rate ticked.'],
  ['Op-amps', '<b>Linear</b> or <b>Clip at the rails</b>.'],
  ['Port solver', '<b>Newton</b>, <b>Table</b> or <b>Omega</b>. Table and Omega run several times faster.'],
  ['Oversampling', '2 to 8 sub-steps per sample, for fewer aliases.'],
])}
<p>Pots and variable parts become sliders in a dk program. <b>Compile</b> compiles the program in the app and shows the time, the number of inputs and outputs and the sliders, or the error with its line. <b>Listen</b> opens the Faust tab (below). <b>Copy</b> puts the program on the clipboard. <b>Export .dsp</b> saves it. Germanium transistors, with their leakage and a base resistance that follows the current, run as in the simulator (1.3.0). CLI: <code>bspice export-faust f.bsc -o f.dsp</code>. Agents: the <code>export_faust</code> tool.</p>
<h3>The Faust tab</h3>
<p>From 1.3.0 you can hear a circuit without leaving the app. <b>Listen</b> in the Export Faust dialog hands the program to the <b>Faust</b> tab of the bottom dock. <b>Play</b> compiles it, runs it offline for one second as a check, then plays it. A program that gives a value that is not a number, or more than 1 kV, is not played: lower the input level. The browser version has the same tab.</p>
${fig('faust-tab', 'The Faust tab with the RAT distortion: the signal, the outputs, a slider for each pot and a render against the transient analysis.')}
${tbl(['Control', 'What it does'], [
  ['<b>Play</b>, <b>Stop</b>', 'Starts and stops the sound. The line beside it reads <i>Loading the Faust compiler…</i>, <i>Compiling…</i>, <i>Checking the program offline…</i>, then <i>Playing at 48000 Hz</i>. A dk program is exported again at the rate of your audio device.'],
  ['<b>Signal</b>', 'What goes into the circuit (next table).'],
  ['<b>Level (peak)</b>, <b>Full scale</b>', 'The input level in volts, 0.0001 to 100 V. For a file and a live input it is the voltage at full scale.'],
  ['<b>Inputs</b>', 'Shown with two or more inputs: tick the ones that get the signal.'],
  ['<b>Outputs</b>, <b>Left</b> and <b>Right</b>', 'Which output goes to which speaker.'],
  ['<b>Monitor</b>', 'Loudness, in dB per volt of the output, from −60 to 0. It starts at −20. The speakers are clamped at full scale.'],
  ['<b>Peak</b>', 'The peak voltage of the left and right output. With a live input also the input peak in percent of full scale.'],
  ['Sliders', 'One for each pot or variable part of the program. They show after the first Play. A slider moves the part in the schematic too, and turning the pot in the schematic moves the slider.'],
  ['<b>Render</b>', 'Draws the program against the transient analysis (below).'],
  ['<b>Save WAV</b>', 'Runs the program offline on this input and saves every output as a channel of a 32-bit float WAV file, 1.0 = 1 V: 5 s, or the whole file. Not for a live input.'],
  ['<b>Close</b>', 'Closes the tab and releases the audio device.'],
], 'fields')}
${tbl(['Signal', 'What plays'], [
  ['<b>Sine</b>', 'A sine at the frequency you set, 1 Hz to 20 kHz.'],
  ['<b>Sweep</b>', '20 Hz to 20 kHz in 4 s, logarithmic, in a loop.'],
  ['<b>Noise</b>', 'White noise, a loop of 2 s.'],
  ['<b>Impulses</b>', 'Two a second.'],
  ['<b>File</b>', 'An audio file in a loop, its channels mixed to one. WAV, FLAC, MP3, OGG, M4A and AAC, as far as the system reads them.'],
  ['<b>Circuit</b>', 'The circuit\'s own input sources over its simulation time, in volts, in a loop. A source that holds still becomes a 1 kHz sine of 1 V.'],
  ['<b>Live</b>', 'A microphone or an audio interface, for example a guitar. Pick the input and, on a two-channel interface, <b>Both, mixed</b>, <b>First</b> or <b>Second</b>. The system asks once for the microphone. The tab shows the latency.'],
], 'fields')}
${caution('Use headphones with a live input.', 'Speakers near the microphone feed the program back into itself. Set <b>Full scale</b> to the voltage your input gives at its loudest. When the input clips, the peak shows a warning: lower the gain of the interface.')}
<p><b>Edit while it plays.</b> Change a part and the app exports, compiles and checks the program again, then fades it in over 20 ms. The sliders keep their positions. When the changed circuit can no longer be exported, the last program goes on and a line says why. With another circuit in front the line reads <i>not following: another circuit is open</i>.</p>
<p><b>Render</b> runs the program on the circuit's own sources and draws three curves: the program, the model the export works with, and the transient analysis. The legend gives the relative RMS difference of each pair, as <code>bspice verify-faust</code> measures it. For dk and wdf it names the tolerance. <b>Clear</b> removes the plot.</p>
${tbl(['Message', 'What to do'], [
  ['<i>Faust compile error at line N</i>', 'Change the method or the options in Export Faust, then press Listen again. With your own edits, look at that line.'],
  ['<i>The program gave a value that is not a number while it played, so its output is muted.</i>', 'Lower the input level and press Play again.'],
  ['<i>The circuit no longer exports</i>', 'The line names the part. Undo the change or pick another method.'],
  ['<i>The browser keeps its echo cancellation on</i>', 'The input is not the signal as it is. Turn the effect off in the browser or the system, or use the desktop app.'],
  ['<i>could not be read as audio</i>', 'Save the file as WAV and pick it again.'],
])}
${example('Hear a distortion pedal', ['Open the example <b>RAT distortion</b> (Audio).', 'Choose ' + m('File', 'Export Faust program (.dsp)…') + ', set <b>Op-amps</b> to <b>Clip at the rails</b> and press <b>Listen</b>.', 'Set <b>Left</b> and <b>Right</b> to OUT, choose <b>Sine</b> with 220 Hz and 0.1 V, and press <b>Play</b>.', 'Move the slider <b>DIST</b>.'], 'The tone gets harsher as you turn it up, and the pot in the schematic moves with the slider. <b>Render</b> compares the program with the transient analysis. With <b>Linear</b> op-amps the two differ, because the op-amp of a RAT clips.')}
<h3>Generate report</h3>
<p>${m('File', 'Generate report…')} (${k('Ctrl+Shift+G')}) opens a short dialog. Tick the sections you want and press <b>Generate</b>. The file is one HTML page with the fonts inside it, so it opens the same offline. On screen it follows the app\'s theme. Printed to PDF it is always on white paper, with a page break before each section and no plot cut by a page edge. The plots are vector graphics, so they stay sharp at any zoom and in print.</p>
${fig('report-dialog', 'The Generate report dialog: one tick box per section, which sections have a result, and Run what is missing.', '', { width: 105 })}
<p>The report covers every analysis that has been run for the circuit in this session. Each one gets its own section.</p>
${tbl(['Section', 'What it holds'], [
  ['Summary', 'The circuit name, the date, the BetterSPICE version and the engine. A table of every named measurement with its value, its limits and PASS or FAIL. Four verdicts in plain words with their numbers: all measurements pass, the tolerance yield, no overstress, and no convergence aids needed.'],
  ['Schematic and parts', 'The schematic picture. The part list with values, tolerances, the model (vendor or generic, with its source) and the ratings that are set. The operating point of each part against its ratings, with the margin in percent. A margin under 20 percent reads LOW MARGIN, below zero reads OVER.'],
  ['Transient', 'One plot per probe, the statistics of each signal, the named measurements, and the kept reference run drawn dashed behind the plot of the same signal.'],
  ['AC', 'The Bode plots with the -3 dB points marked. For a loop gain, the 0 dB crossing, the phase margin and the gain margin. Gain and phase at each decade and at the frequencies your measurements name.'],
  ['DC sweep and operating point', 'The operating point tables, and the DC sweep as a plot and a table.'],
  ['Parameter step', 'The curves of every step overlaid on one plot per signal, and the measurements of each step in a table.'],
  ['Tolerance', 'The cloud of runs behind the nominal curve, a histogram of each measurement with its limits, the yield, the sensitivity bars, the statistics table, the toleranced parts, the seed and the number of runs. The same seed gives the same runs as in the app and in the command line.'],
  ['Spectrum', 'The FFT of a probe with the window used, the harmonics table, and THD, THD+N, SNR, SINAD, SFDR and ENOB. The numbers come from the same code as the live FFT tab.'],
  ['Diagnostics and run notes', 'Every warning and error with its fix, the notes of the convergence doctor, and the settings used (integration method, tolerances, step sizes, seed) so the result can be reproduced.'],
  ['Appendix', 'The SPICE netlist, the simulation settings saved in the file, and the verification status of the device models used.'],
])}
<p>In the app, a section is made from the analyses you have run in the session. A selected section with no result carries a short note that it was not run. Tick <b>Run what is missing</b> to run those analyses for the report, with the setup saved in the circuit or with defaults when it has none. The desktop asks where to save <code>name-report.html</code>, and the browser downloads it. The tolerance section needs parts with a tolerance. Measurements without limits cannot fail, so a circuit with none gets no yield. The overstress verdict can only warn about parts that have a rating.</p>
<p>While the report is made, a panel at the bottom of the window shows the step it is on, the run within a tolerance or step analysis, a bar, the percentage and the time so far. Running the missing analyses can take a minute or more on a large circuit. <b>Cancel</b> stops the report after the current step or run, and nothing is saved. When the report is ready the panel reads <i>Report ready</i> while the Save dialog is open, and a message names the file once it is saved. A second Generate while one runs is refused with a message.</p>
${fig('report-progress', 'The report being made: step 3 of 4, the tolerance analysis at run 38 of 200, and Cancel.', '', { width: 100 })}
${fig('report-summary', 'The top of a report: the verdicts and the named measurements with PASS or FAIL.', '', { crop: false, width: 150 })}
${fig('report-tol', 'The tolerance section of the same report: the cloud of runs, the histogram with its limits, the statistics and the sensitivity bars.', '', { crop: false, width: 150 })}
${code(`bspice report circuit.bsc --html out.html
bspice report circuit.bsc --sections summary,tol,spectrum --window blackmanharris --run-missing --theme light
bspice app get-report --sections tol --sections spectrum --out out.html`)}
<p>On the command line and in the agent tool there is no session, so the report includes the analyses the circuit file has a setup for and runs the others only with <code>--run-missing</code>. <code>--sections</code> takes any of <code>summary, parts, tran, ac, dc, step, tol, spectrum, diagnostics, appendix</code>. <code>--theme</code> is <code>auto</code>, <code>dark</code> or <code>light</code>. <code>--fft</code> names the probe for the spectrum and <code>--window</code> is <code>hann</code>, <code>hamming</code>, <code>blackman</code>, <code>blackmanharris</code>, <code>flattop</code> or <code>rect</code>.</p>
<h3>Share link and interactive HTML</h3>
<p>${m('File', 'Share link…')} puts the open circuit into a web address and copies it. The circuit travels inside the address, after the <code>#</code>, compressed. Nothing is uploaded and no server is involved. Whoever opens the link in a browser sees the circuit running in the ${ref('viewer')}. The link opens on the BetterSPICE website, <b>https://bspicesim.com/view/</b>, and the dialog copies it to the clipboard as soon as it opens (<i>Copied to the clipboard</i> under the link, and <b>Copy link</b> copies it again). The dialog shows the link, its length and the viewer address it starts with. A link over 2000 characters is marked <i>long</i>, because some chat apps and forums cut those. A circuit that needs more than 60000 characters is <i>too big for a link</i>, and the dialog offers the two other ways. The <b>Viewer address</b> field is empty for the default, the viewer on bspicesim.com. Type another address to make links to your own copy of the viewer (${ref('viewer#Where the viewer lives')}).</p>
${fig('share-dialog', 'The Share link dialog: the link, its length and the viewer address.', '', {})}
<p><b>Short links in the web app</b> (app.bspicesim.com). There the Share dialog keeps a copy of the circuit on the BetterSPICE server and gives a short link, which opens the circuit in the full app. Each link is kept for a year. <b>Your short links</b> lists the links this browser made, each with <b>Delete</b> (asked once more): a deleted link stops opening for everyone who has it. Deleting needs the key this browser kept, so clearing the site’s data loses the way to delete them, and another Cloudflare location may serve a cached copy for up to a day. When a short link cannot be made, the dialog gives the long link, with the circuit inside it.</p>
<p>${m('File', 'Export interactive HTML…')} saves one <code>.html</code> file with the viewer, the engine and the circuit inside. It is about 3.7 MB, opens by double-click from disk and needs no network, so it works as an email attachment or on a forum that allows file attachments.</p>
<h3>Export data</h3>
${tbl(['From', 'How', 'File'], [
  ['A scope', 'Right-click, <b>Export CSV</b>', '<code>scopeN.csv</code>: time and one column per trace'],
  ['The Analysis view', '<b>Export CSV</b> in the plot toolbar', '<code>transient.csv</code>, <code>bode.csv</code>, <code>operating-point.csv</code>'],
  ['The Analysis view', '<b>PNG</b>', 'The plot with its legend'],
  ['The command line', '<code>bspice tran … --out f.csv</code>', 'Any analysis to CSV'],
])}
`;

// ------------------------------------------------------------------ examples (a curated path; the in-app browser has all of them)
const CURATED = [
  ['Start here', [
    ['basics/voltage-divider.bsc', 'Read a net voltage, and see a load pull a divider down.'],
    ['basics/rc-charge.bsc', 'One time constant on the scope: 63 % after τ.'],
    ['filters/rc-low-pass.bsc', 'The Quick start circuit: a corner frequency you can check by hand.'],
    ['basics/led-current-limit.bsc', 'Sliders: change R and watch the LED current follow.'],
    ['basics/rlc-series-resonance.bsc', 'Resonance: the capacitor voltage is Q times the input.'],
    ['basics/lc-tank.bsc', 'Initial conditions (ic) and a ringing that decays.'],
  ]],
  ['Measure with the analyses', [
    ['filters/sallen-key-low-pass.bsc', 'AC sweep: a second-order slope of −40 dB per decade.'],
    ['filters/active-high-pass.bsc', 'AC sweep and the margins strip on an active filter.'],
    ['transistor-amplifiers/common-emitter.bsc', 'Operating point of a biased stage, then its gain.'],
    ['logic-families/cmos-inverter-transfer.bsc', 'DC sweep: a transfer curve.'],
    ['oscillators/wien-bridge.bsc', 'FFT of an oscillator and its harmonics.'],
    ['basics/rlc-damping-comparison.bsc', 'Three damping cases side by side, the idea behind a parameter step.'],
    ['transistor-amplifiers/common-emitter-noise.bsc', 'The Noise tab: which part adds the noise of an amplifier stage.'],
    ['filters/sallen-key-poles-zeros.bsc', 'The Pole-zero tab: the poles of a second-order filter with their Q.'],
    ['op-amp-circuits/opamp-capacitive-load-loop-gain.bsc', 'The Loop gain tab: the phase margin of an op-amp that drives a capacitor.'],
  ]],
  ['Power', [
    ['diode-circuits/bridge-rectifier-transformer.bsc', 'Ripple on a reservoir capacitor, measured with Show stats.'],
    ['linear-regulators/opamp-series-regulator.bsc', 'Tutorial 3: a regulation loop, then a vendor op-amp model.'],
    ['linear-regulators/ldo-load-transient.bsc', 'A load step: the dip and recovery of an LDO.'],
    ['switching-converters/buck-12v-to-5v.bsc', 'A buck converter: inductor ripple and start-up.'],
    ['switching-converters/sync-buck.bsc', 'Dead time in a synchronous buck.'],
    ['switching-converters/boost-5v-to-12v.bsc', 'A boost converter and its output ripple.'],
    ['power-management/buck-ic-12v-to-3v3-load-step.bsc', 'A buck IC block with a load step.'],
    ['protection/tvs-surge-clamp.bsc', 'A TVS clamping a surge: peak voltage and current.'],
  ]],
  ['Analog signal', [
    ['op-amp-circuits/inverting-amplifier.bsc', 'Gain set by two resistors.'],
    ['op-amp-circuits/integrator.bsc', 'Square in, triangle out.'],
    ['op-amp-circuits/difference-amplifier.bsc', 'Common-mode rejection.'],
    ['sensors/photodiode-tia.bsc', 'A transimpedance amplifier.'],
    ['sensors/low-side-current-sense.bsc', 'Current sensing with a shunt and an amplifier.'],
    ['audio/lm386-audio-amp.bsc', 'An audio amplifier into a speaker.'],
  ]],
  ['Digital and mixed signal', [
    ['digital-and-mixed/binary-counter-leds.bsc', 'The logic analyzer on a counter.'],
    ['oscillators/555-astable.bsc', 'A 555 blinker: duty cycle with Show stats.'],
    ['digital-and-mixed/comparator-pwm.bsc', 'PWM from a comparator and a triangle wave.'],
    ['mixed-signal/fsm-traffic-light.bsc', 'A programmable state machine block.'],
    ['digital-control/digital-pi-buck.bsc', 'A control block closing a buck converter loop.'],
    ['digital-control/mcu-blink.bsc', 'The smallest MCU program: an LED toggled every 500 ms.'],
    ['digital-control/mcu-pot-pwm-fan.bsc', 'ADC to PWM: a pot sets a fan speed.'],
    ['digital-control/mcu-i2c-oled.bsc', 'An MCU writes text to an I2C OLED. Delete a pull-up to see the warning.'],
    ['digital-control/mcu-can-two-nodes.bsc', 'Two MCUs on a CAN bus with transceivers. The Logic tab opens with the CAN frames decoded.'],
    ['displays/seven-segment-4-digit-multiplex.bsc', 'A four-digit display scanned digit by digit.'],
    ['latches-and-flip-flops/jk-flip-flop.bsc', 'A JK flip-flop: hold, set, reset and toggle.'],
    ['mixed-signal/pll-lock.bsc', 'A PLL locking: watch the control voltage settle.'],
  ]],
  ['Lines, motors and interfaces', [
    ['transmission-lines/tline-open-end.bsc', 'A reflection: the step doubles at an open end.'],
    ['transmission-lines/tline-series-termination.bsc', 'Series termination of a fast driver.'],
    ['motors/h-bridge-speed-direction-ramp.bsc', 'An H-bridge with PWM speed and direction.'],
    ['electromechanical/relay-driver-flyback.bsc', 'A relay coil and its flyback diode.'],
    ['interface/i2c-bus-pull-ups-rise-time.bsc', 'I2C pull-ups and rise time.'],
    ['interface/rs485-link.bsc', 'An RS-485 link.'],
  ]],
];
export const examples = () => {
  const byFile = Object.fromEntries(EXAMPLES.map(e => [e.file, e]));
  const cats = [...new Set(EXAMPLES.map(e => e.category))];
  const missing = CURATED.flatMap(([, l]) => l).filter(([f]) => !byFile[f]).map(([f]) => f);
  if (missing.length) console.warn('examples missing from examples/index.json:', missing.join(', '));
  return `
<p class="lead">BetterSPICE ships ${N.examples} example circuits in ${cats.length} categories. Each opens running, with probes on the signals worth watching and a description that says what to try. This chapter is a path through ${CURATED.reduce((n, [, l]) => n + l.length, 0)} of them. The in-app browser (${k('E')}) has every one and searches them all.</p>
${fig('examples', 'The example browser.')}
<h3>The example browser</h3>
${tbl(['Key or gesture', 'What it does'], [
  ['Type', 'Searches names, descriptions and categories.'],
  [k('Up') + ' / ' + k('Down'), 'Moves through the list.'],
  [k('Left') + ' / ' + k('Right'), 'Changes category, when not searching.'],
  [k('Enter') + ' or ' + act('click'), 'Opens the example in a new tab.'],
  [k('Shift+Enter') + ' or ' + act('Shift-click'), 'Opens it in a new tab too. Nothing is replaced, so no unsaved work is lost.'],
  [k('Esc'), 'Closes the browser.'],
])}
<p>While you search, the browser shows the number of results and each category's match count. The Examples menu has one entry per category, and the library search lists matching examples too. The desktop reads the <code>examples</code> folder next to the app, or the folder in <code>BSPICE_EXAMPLES</code>.</p>
${CURATED.map(([group, list]) => `<h3>${group}</h3>${tbl(['Example', 'What it teaches'], list.filter(([f]) => byFile[f]).map(([f, why]) => [`<b>${esc(byFile[f].name)}</b><br><span class="dim small"><code>${esc(f)}</code></span>`, why]), 'ex2')}`).join('')}
<h3>Every category</h3>
<p>${cats.map(c => `${esc(c)} <span class="dim">(${EXAMPLES.filter(e => e.category === c).length})</span>`).join(', ')}.</p>
`;
};

// ------------------------------------------------------------------ verification (the data behind the class labels)
export const viewerCh = () => `
<p class="lead">The viewer is a second build of the same interface for people who only need to look at a circuit and play with it. It runs in any current browser as plain static files and installs nothing.</p>
<p>Share links open it on the BetterSPICE website (<b>bspicesim.com/view/</b>), Export interactive HTML puts it inside one file, and the website's <b>Try it</b> page (<b>bspicesim.com/try.html</b>) and its home page run it as a simplified live demo with example circuits (${ref('menus#The BetterSPICE website')}).</p>
<h3>What a viewer user can do</h3>
${bullets([
  'Open a share link (<code>…#c=&lt;circuit&gt;</code>), or an <code>.bsc</code> file with <b>Open file</b>, or drop a file on the page. A file on another site opens with <code>…#u=&lt;address of the .bsc file&gt;</code> when that site allows it (it must send <code>Access-Control-Allow-Origin</code>, or sit on the same host as the viewer).',
  'See the schematic, the live scope (the Scope, FFT, Logic, Console, Diagnostics and Modules tabs), <b>Run / Pause</b>, step, restart, the <b>Timebase</b> and the inspector.',
  'Change values with the inspector fields and their sliders, move parts and change the timebase. Draw wires with the Wire button or ' + k('W') + ' (or drag from a pin), delete with the bin button or ' + k('Del') + ', and undo and redo with ' + k('Ctrl+Z') + ' and ' + k('Ctrl+Y') + '. All of it stays in the window. <b>Revert edits</b> opens the circuit again as it arrived, and reloading the page does the same. Nothing is saved or sent anywhere.',
  'Press ' + k('Ctrl+R') + ' or ' + k('Space') + ' to run or pause.',
])}
<h3>The viewer toolbar</h3>
${fig('viewer', 'The viewer with a share link open: Run, Step and Restart, then Select, Wire, Delete, Undo and Redo, Fit and Inspector, the Timebase, and the Inspector filling its column for the selected R1.')}
${tbl(['Button', 'Key', 'What it does'], [
  ['<b>Run</b> / <b>Pause</b>', k('Space') + ', ' + k('Ctrl+R'), 'Starts or pauses the live simulation. After an engine error it reads <b>Halted</b>. Click it to restart, and the Diagnostics tab says what stopped it.'],
  ['<b>Step</b>, <b>Restart</b>', '', 'One step of the simulation, and back to time zero.'],
  ['<b>Select</b>', k('Esc'), 'Select and move parts. Click a part to see its values in the Inspector.'],
  ['<b>Wire</b>', k('W'), 'Draw a wire: click a pin, click the corners, click the end. ' + k('Esc') + ' stops.'],
  ['<b>Delete</b>', k('Del'), 'Deletes the selection. Greyed while nothing is selected.'],
  ['<b>Undo</b>, <b>Redo</b>', k('Ctrl+Z') + ', ' + k('Ctrl+Y'), 'Steps back and forward through your edits. Greyed when there is nothing to undo or redo.'],
  ['<b>Fit</b>', '', 'Fits the circuit in the window.'],
  ['<b>Inspector</b>', '', 'Shows or hides the Inspector column.'],
  ['<b>Revert edits</b>', '', 'Shown after an edit. Opens the circuit again as it arrived.'],
  ['<b>Open file</b>', '', 'Opens a <code>.bsc</code> file from this computer.'],
  ['Theme', '', 'The next theme: Dark, Graphite, Slate, Gray, Light. Not shown when the viewer is part of a web page.'],
])}
<p>The Inspector fills its column on a wide screen and scrolls to its last field. On a small screen it opens over the scope while a part is selected, with its title and close button kept at the top. Tap an empty spot of the sheet, or its close button, to close it.</p>
<h3>Phones and tablets</h3>
${fig('viewer-phone', 'The viewer in a web page on a phone held upright: one row of icon buttons (run, select, wire, delete, undo, redo, fit) over the circuit (the scope is below).', 'narrow')}
${bullets([
  'In a web page (the website demo, or a page that embeds the viewer with <code>?embed</code>) touch works like a map in a page: one finger scrolls the page, and a swipe over the circuit says <i>Use two fingers to move or zoom the circuit</i>. Two fingers move and zoom the circuit, and a tap is a click: it selects a part, places the points of the Wire tool and presses the buttons.',
  'In its own tab (a share link, an Interactive HTML file) one finger on a part, a pin or a wire is the mouse: drag a part to move it, drag from a pin for a wire. With the Wire tool on, every finger draws. One finger on empty sheet does nothing, two fingers move and zoom.',
  'A phone held upright in a web page gets one row of icon buttons (run, select, wire, delete, undo, redo, fit), with no timebase, step, restart or status line. A phone on its side gets a side-by-side layout.',
  'A small window opens zoomed to the circuit itself, not the whole sheet with its notes.',
])}
<p>The web app’s editor on a screen under 640 px wide says <i>This screen is too narrow for the editor</i> and offers <b>Open the viewer</b>, which runs the circuit live and lets you change values and move parts, or <b>Continue to the editor</b>. The choice is kept for the tab.</p>
<p>The viewer leaves out what needs the desktop app: the file system, the part library, the AI agent connection, updates, the accurate (ngspice) Simulate and the AC sweep.</p>
<h3>Vendor models</h3>
<p>The viewer does not carry the vendor model library. A part with a vendor model runs in the viewer only when its live-view equivalent is stored in the circuit. BetterSPICE adds it when it opens a circuit that uses the model, and it goes into the saved file and into share links. Other vendor parts run as generic devices or not at all, and the viewer says which parts at the top of the canvas. Share does the same check and warns the sender.</p>
<h3>Where the viewer lives</h3>
<p>Links start with the viewer address, which is one setting. The default is the viewer on the BetterSPICE website, <code>https://bspicesim.com/view/</code>, so a link opens for anyone with a web browser. To use your own copy of the viewer instead, type it in the Share dialog (it is kept in the browser as <code>bs.viewerUrl</code>), or build the app with <code>VITE_VIEWER_URL=https://example.org/view</code>.</p>
<p>To build it, run <code>npm run build:viewer</code> in <code>ui/</code>. That writes <code>ui/dist-viewer/</code>, which is the whole viewer: <code>index.html</code>, an <code>assets</code> folder and <code>viewer-single.html</code>, the template Export interactive HTML fills. It uses relative paths, so it works from any folder of any static host, such as GitHub Pages, Netlify, Cloudflare Pages, an S3 bucket or an ordinary web server. No server code runs. Serve <code>.wasm</code> files as <code>application/wasm</code>.</p>
<h3>Privacy</h3>
<p>The link holds the circuit after the <code>#</code>. Browsers do not send that part to the host. The viewer loads no outside fonts, scripts or analytics.</p>
`;

export const verify = () => `
<p>BetterSPICE sorts its devices into two classes, exact and approximate, and says which class every part is in, in reports and in the library's level badges (a group shows a badge only when it's not exact). ${ref('concepts#Exact and approximate')} explains what the classes mean. This chapter is how they are checked.</p>
<h3>The verification set</h3>
<p>${N.verify} circuits in <code>verification/circuits</code> each come with an expected result. Run the check yourself:</p>
${code('bspice verify verification/circuits --html verification/report.html')}
<p>It runs every circuit in both engines, compares every signal and writes an HTML report with overlay plots: BetterSPICE solid, ngspice dashed. The logic parts are part of those ngspice runs, and an inductor's current is compared with its parallel Rp and Cp included. It exits with 1 if any circuit fails. <code>--failures</code> lists only failures, <code>--json</code> writes machine-readable results.</p>
${tbl(['Set (1.2.0)', 'Circuits', 'Analyses', 'Signals', 'Result'], [
  ['<code>verification/circuits</code>', '462', '865', '5,818', 'all pass: 4,698 against ngspice, 1,120 against a closed form or a datasheet window. From 1.0.0, 17 of them check every kind and variation of signal source.'],
  ['<code>verification/params</code> (datasheet parameters)', '74', '117', '417', 'all pass'],
  ['<code>bspice verify examples --all</code>', '239 of the 1,002 examples compared point by point (the 1.2.0 run)', '566', '4,224', 'all pass. The rest hold approximate-class parts or vendor models and are skipped or measured as approximate, with the parts named.'],
])}
<p><b>Not comparable is not a failure.</b> A comparison with ngspice fails only when ngspice has the function, a model or element for the part, and the results disagree. Parts ngspice cannot simulate, such as the microcontroller, ctrl scripts and behavioural blocks with no ngspice element, are checked on BetterSPICE's own result against a closed form or a datasheet window instead. 162 of the circuits are checked that way, and the run notes <i>closed-form checks on bs-engine's result (no ngspice reference for these parts)</i>. A run that compares nothing says SKIP with the reason and exits with 1, never <i>0 / 0 pass</i>. A circuit with vendor models is compared with the deck Simulate runs, and a switching one is measured by its steady state (the means of the last quarter, the switching frequency and the duty).</p>
<h3>The beta test suite</h3>
<p>One runner checks a build before a release: <code>python tools/test/run_tier.py quick</code>, <code>prerelease</code> or <code>weekly</code>. Its entries cover verify and the parameter circuits, the live view against Simulate (about 6,350 checks) and the native engine against WebAssembly bit for bit, about 1,100 checks in the real app with 84 screenshot baselines and 25 import fixtures, edge cases and fuzzers for the command line, MCP and the file readers, the update path on a mock server, Linux in WSL, and the Rust and UI test suites. A skip is never counted as a pass, and a failing check of a known bug names the bug. <code>tools/test/README.md</code> describes the tiers and how to run one entry.</p>
<h3>The model catalog</h3>
<p>Every model in the library was run before it was listed. ${ref('catalogue')} explains how: each model is placed in a test circuit for its kind, run in ngspice (or PSpice for encrypted models), and checked for sensible behaviour. Models that can't run in any engine aren't in the app.</p>
<h3>Comparison with ngspice and LTspice</h3>
<p><code>docs/ROBUSTNESS.md</code> counts how often each simulator reads a netlist and runs it to the end. The same netlists, 1,061 analyses from 271 verification circuits and 193 example circuits, went through BetterSPICE and ngspice 47 on 16 November 2026. BetterSPICE ran 1,060 of them to the end with its convergence rescue switched off (<code>bspice --rescue off</code>), which is the same footing as ngspice and LTspice, and all 1,061 with it on: the rescue fired once. ngspice did not finish 8. LTspice 26.1.1 was not run again for this release. Its column holds the runs of 8 November 2026 for the 678 analyses whose netlist is byte for byte the same as then, and it could not read 3 of them, because they use ngspice-only parameters.</p>
${tbl(['', 'BetterSPICE (rescue off)', 'BetterSPICE (default)', 'ngspice', 'LTspice (8 November 2026)'], [
  ['Netlist read (1,061 analyses)', '1,061', '1,061', '1,061', '675 of 678'],
  ['Ran to the end', '1,060', '1,061', '1,053', '675 of 678'],
  ['Within the strict verify tolerances of ngspice', '929 of 1,052', '930 of 1,053', 'reference', '420 of 672'],
  ['Median time per run', '0.06 s', '0.06 s', '0.08 s', '0.51 s'],
])}
<p>The agreement row uses a strict point-by-point rule, stricter than <code>bspice verify</code>, which passes every one of its signals, so 929 of 1,052 is not a contradiction. LTspice differs more because its device models differ from ngspice's. Method, failure messages and limits are in the page.</p>
<h3>The numbers</h3>
${tbl(['What', 'Number'], [
  ['Vendor models in the catalog (1.2.0, 12 December 2026)', `<span class="n">${Number(N.catalog).toLocaleString('en-US').replace(/,/g, ' ')}</span>`],
  ['Example circuits (1.3.0)', `<span class="n">${N.examples}</span> in ${N.exCats} categories`],
  ['Part Wizard templates', `<span class="n">${N.templates}</span>`],
  ['Engine verification circuits', `<span class="n">${N.verify}</span>`],
])}
`;
