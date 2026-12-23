// Part IV (second half): the model dialog, the Part Wizard, the symbol editor and My parts, and the template reference
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { root, fig, pair, tbl, k, note, steps, bullets, example, fields, ref, code, esc, prose, m } from '../lib.mjs';

const TDIR = path.join(root, 'parts', 'templates');
const TINDEX = JSON.parse(readFileSync(path.join(TDIR, 'index.json'), 'utf8'));
const TEMPLATES = TINDEX.map(t => ({ ...t, ...JSON.parse(readFileSync(path.join(TDIR, t.file), 'utf8')) }));

// ------------------------------------------------------------------ the model dialog
export const models = () => `
<p>Every part can carry a model: the description of how it behaves, which the engines simulate. The model dialog finds, fits and edits models. Open it by double-clicking the part, with ${k('Ctrl+M')}, the right-click menu, or <b>Assign model…</b> in the inspector. ${k('Ctrl+Shift+M')} opens it on the Quick model tab, and <b>All N parameters</b> in the inspector on the All parameters tab.</p>
<p>The header shows the part, its type and variant, and its model. The three tabs are <b>Library</b>, <b>Quick model</b> (for part kinds that have one) and <b>All parameters</b>. All three change the same model, so switching tabs never loses a value. <b>Done</b>, Esc or a click outside closes it.</p>
<h3>Library tab</h3>
${fig('model-library', 'Assign model, Library tab, for an N-channel MOSFET.')}
${bullets([
  'The search box searches the models that fit this part: the same device type. A generic IC box accepts any vendor subcircuit. Every word must match.',
  'Chips filter by maker (<b>Any maker</b> and up to 12 makers) and by format (<b>Any format</b>, SPICE, LTspice, PSpice, HSPICE, BSPART).',
  'The list puts BetterSPICE part files first, then working vendor models, then encrypted ones. The present model is marked <b>· current</b>.',
  'Click a row to see it on the right. Double-click to assign it and close.',
])}
${fig('model-preview', 'A vendor op-amp selected in the Library tab: maker, format, status, pins and the Live view line.')}
<p>The preview on the right shows the model name and description, the manufacturer, the format, the status, the pins of a subcircuit, the file, and for part files the electrical, noise and thermal values and the package. The <b>Live view</b> line says how the live engine will treat it:</p>
${tbl(['Live view line', 'Meaning'], [
  ['Vendor model card, exact', 'A discrete model. The live engine uses the same equations as ngspice.'],
  ['Fitted from the vendor model', 'A subcircuit whose live parameters were measured by running the vendor model.'],
  ['Live view: fitted from PSpice (approximate)', 'A Cadence-encrypted model, measured in PSpice. Simulate runs the vendor model in PSpice.'],
  ['No fit: left out of the live simulation', 'Simulate only. The live simulation treats the part as open.'],
  ['No mapping: generic values in the live simulation', 'The live simulation uses typical values. Simulate uses the vendor card.'],
])}
<p><b>Assign</b> is one undo step. It sets the model, changes the symbol variant if the model needs other pins, sets the live parameters and the pin map, and stores the file reference that Simulate loads. A message confirms it, with a warning when something needs attention:</p>
${bullets(['<i>"its N pins (…) do not match this op-amp: Simulate may wire it wrongly. Place it from the library to get its own pins."</i>', '<i>"encrypted: Simulate cannot run it"</i>, for models no engine can read.', 'For a model with a working stand-in, the stand-in is assigned and the message names it.'])}
<p>When nothing fits, the list says <i>"No compatible model … Use the Quick model tab to build one from datasheet values."</i></p>
<h3>Add a maker's model file</h3>
<p>When the library has no model for your part, add the maker's file. In the model dialog (<b>Assign model…</b>), open the <b>Library</b> tab and click <b>Add model file…</b>. Pick the SPICE model file (.lib, .mod, .sub, .cir or a .zip), with its .asy symbol if you have it.</p>
<p><b>Model found</b> shows what was read, with the file name beside <b>From</b>:</p>
${bullets(['<b>Pins</b>: the pin names, matched by name or in SPICE order. <b>Edit</b> lists each pin of the SPICE line with a choice of pin name. Set them to the datasheet’s pinout and click <b>Done</b>. A pin name picked twice stops the add until each pin is picked once.', '<b>Model</b>: the model or subcircuit name and its syntax (LTspice, PSpice or SPICE). <b>Show text</b> shows the model text, read-only.', '<b>Symbol</b>: <b>Built-in</b>, or the maker’s drawing when the files hold one. <b>Edit</b> picks between <b>Symbol from the maker</b> and <b>Built-in symbol</b>.', '<b>Stored</b>: in the part, so the circuit opens on any computer. Files that are not used are listed as <b>Left out</b>.', '<b>Live view values, from the model card</b>: the figures the live view uses.', '<b>Datasheet values</b>: how many are filled. <b>Add missing values</b> opens a field for each (for example Vds max, Id max, Rds(on) max for a MOSFET); type the datasheet’s value.'])}
<p>The part is saved in <b>My parts</b>, under its type's shelf. <b>Use for</b> <i>part</i> adds it and assigns it to the part the dialog was opened for. <b>Add part</b> adds it to My parts only. <b>Add and place</b> (when no part was picked) adds it and puts one on the schematic. <b>Cancel</b> adds nothing. The <b>My models</b> chip of the Library tab lists your own models of the part's type, each with <b>Use for</b> <i>part</i>.</p>
<p><b>No model found</b> means the files hold no model BetterSPICE can read. Each line says what is wrong and what to do.</p>
<h3>Compare models before you assign one</h3>
${fig('model-compare', 'The Library tab with three MOSFET models ticked: their curves in one colour each, and the key figures side by side.')}
<p>Each row of the Library tab has a tick box on its left. Tick two or three models and the right side becomes <b>Compare N models</b>:</p>
${bullets([
  '<b>Curves</b>, one colour per model: forward current against forward voltage for diodes, Zeners, Schottkys and LEDs, drain current against gate voltage and Rds(on) against gate voltage for MOSFETs, and current gain against collector current for BJTs.',
  '<b>Lines</b> are the live-view model of each part, drawn from its fitted parameters with the SPICE device equations. <b>Dots</b> are the catalog’s bench results, measured on the vendor model itself in ngspice. Where the two agree, the live view behaves like the vendor model. A model with no fitted parameters shows its dots only. A MOSFET card above level 1 has no square-law line.',
  '<b>Key figures</b> side by side, with the condition of each row under its name (Vf at 1 mA, hFE at 10 mA and so on).',
  '<b>Assign</b> on a model’s line assigns it. <b>Remove</b> takes a model out of the comparison and <b>Clear</b> ends it. A fourth tick box stays greyed until you remove one.',
])}
<h3>Key figures of a vendor model</h3>
<p>A part with a vendor model has a <b>Key figures</b> section in the inspector, under <b>Model</b>. The same list is in the model dialog, under the picked model\'s name, and on a card that opens when the pointer rests on a library row for about half a second. It shows the figures that matter for the kind of part, with units.</p>
${fig('key-figures', 'The model dialog with the LM358 picked: its key figures, each with a mark that says where the number comes from.')}
${tbl(['Part', 'Figures'], [
  ['Op-amp', 'Gain-bandwidth, slew rate, open-loop gain, input offset, supply current, how far the output stays from each rail, rail-to-rail output (yes or no), phase margin, output impedance and the supply it was measured on.'],
  ['Comparator', 'Propagation delay, input offset against the reference, output high and low, supply current.'],
  ['Regulator, reference', 'Output voltage, dropout at the load it was measured with, quiescent current, line and load regulation. For a reference: voltage, dynamic resistance or line regulation, input needed.'],
  ['MOSFET, BJT', 'MOSFET: gate threshold and R<sub>DS(on)</sub> at V<sub>GS</sub> = 10 V. BJT: h<sub>FE</sub> at 1 mA, 10 mA and 1 A, V<sub>BE</sub>, V<sub>CE(sat)</sub> and the Early voltage.'],
  ['Diode, Zener, Schottky, LED, JFET', 'V<sub>F</sub> at 1 mA to 1 A, leakage, breakdown or Zener voltage, C<sub>j0</sub> and t<sub>t</sub> where the model card has them. JFET: I<sub>DSS</sub> and V<sub>GS(off)</sub>.'],
  ['Timer, logic', 'Frequency, duty, delay and a truth-table check.'],
])}
<p>Each row has a mark that says where the number comes from.</p>
${tbl(['Mark', 'Meaning'], [
  ['bench', 'Measured on the vendor model by BetterSPICE\'s test circuits (<code>bspice models validate</code>) and stored with the catalog.'],
  ['measured', 'The same bench, run now in the desktop app because the catalog had no stored result.'],
  ['fit', 'From the fitted live-view model.'],
  ['card', 'A parameter of the vendor model card, as written.'],
  ['sheet', 'From the maker\'s datasheet.'],
])}
<p>Where the datasheet table has the same quantity, it is printed under the model\'s own number (<i>datasheet typ 2 mV, max 7 mV</i>), so you can see how far the model is from the sheet. The footer lists what the bench does not measure, such as noise, PSRR and hysteresis. Nothing is guessed to fill a gap. The desktop app measures a model on demand when the catalog has no result for it, in a separate process, so the window stays usable. The browser build shows what the catalog stores. An encrypted model shows the datasheet figures where the table has them and says that it is encrypted.</p>
<p>Dropout, quiescent current and regulation are measured at the load and input stated in the row (10 mA at 5 V, input 3 V above the output), not at the datasheet\'s 1 A. An adjustable regulator is measured with a divider that sets about 5 V, so its quiescent current is left out. From a script: <code>bspice models info LM358 --lines</code>, or the <code>model_info</code> MCP tool.</p>
<h3>A model that differs from its own datasheet</h3>
<p>A few vendor models are marked <b>≠ datasheet</b>: in the library list and the search results, in the Library tab of this dialog, and in the inspector next to the model name. The mark is a note, not a fault: the model is the vendor's own file, and it differs from <i>the same vendor's</i> datasheet for that part (a Diotec model is only ever compared with Diotec's sheet; another maker's sheet for the same part number can say something else). Pointing at the mark, or opening the model in the dialog or the inspector's Model section, gives the sentence: which figure, the model's value at the sheet's own test condition, the sheet's limit or typical, and the sheet's name and revision.</p>
<p>A figure is listed when the model is outside the sheet's minimum or maximum by more than 10 % of the limit, or, where the sheet gives only a typical value, when the model is at least twice or at most half of it. The note never changes a run, adds no diagnostic and stops nothing. A part without a record looks as before.</p>
<p>To change it: <b>Edit a copy of this model</b> (below) changes the vendor's own values in a copy kept in your circuit; or pick another model (<b>Assign model…</b>), build a model from the datasheet's own numbers (the <b>Quick model</b> tab, where the part kind has one), or <b>Remove model</b> in the inspector. A part that runs an edited copy no longer shows the note: it is no longer the vendor's model.</p><h3>Model text tab: edit a copy of a vendor model</h3><p>For a part that has a vendor model the dialog has a <b>Model text</b> tab. <b>Edit a copy of this model</b> reads the vendor's text of the model (with the models it needs) into an editor. Change a value, for example <code>Vf=1.0</code> to <code>Vf=0.4</code> in a Diotec diode, and press <b>Use this copy</b>. The text is stored in the circuit file with the part (<code>modelText</code>), the inspector marks the part <b>edited copy</b>, and Simulate (F5) runs the copy in ngspice, and its warnings name the edited copy. The vendor's file is never written. <b>Apply changes</b> stores further edits, Ctrl+Z takes each step back, and <b>Use the vendor model again</b> drops the copy. Assigning another model or the Quick model also drops it.</p><p>The copy is plain SPICE text: the app does not check it, and a mistake shows as an ngspice error in Simulate. The live view keeps using the values it fitted to the vendor model, so it does not follow edits to the text. Trust Simulate for a part with an edited copy. Reading the vendor's text needs the desktop app.</p>
<h3>Quick model tab</h3>
${fig('model-quick', 'Quick model: datasheet numbers on the left, fitted parameters on the right.')}
<p><i>Type the basics from the datasheet. The model is fitted as you type. Nothing changes on the part until you press Apply.</i> The right side lists the fitted parameters and any notes. The fit is the same one the command line and the AI tools use.</p>
${tbl(['Part', 'Datasheet fields (default)', 'Keys for bspice parts quick'], [
  ['Diode, Schottky', 'Forward voltage V_F (1.0 V) at forward current I_F (1 A), breakdown voltage V_BR (1000 V), reverse current I_R (5 µA), junction capacitance C_J (15 pF), reverse recovery t_rr (2 µs)', '<code>vf, if, vbr, ir, trr, cj</code> (Schottky: <code>vf, if, vbr, cj</code>)'],
  ['Zener', 'Zener voltage V_Z (5.1 V) at test current I_Z (49 mA), dynamic impedance Z_Z (7 Ω)', '<code>vz, iz, zz</code>'],
  ['LED', 'Forward voltage V_F (2.0 V) at I_F (20 mA), series resistance (2 Ω)', '<code>vf, if, color</code>'],
  ['NPN, PNP', 'Current gain h_FE (200), V_BE(on) (0.65 V) at I_C (10 mA), V_CE(sat) (0.2 V), transition frequency f_T (300 MHz)', '<code>hfe, ic, vbe, vaf, cob, cib, ft</code>'],
  ['N, P MOSFET', 'Threshold V_GS(th) (2 V), R_DS(on) (20 mΩ) at V_GS (10 V), I_D max (30 A), input capacitance C_iss (1.5 nF), body diode V_SD (0.9 V)', '<code>vth, rds_on, vgs, ciss, crss</code> or <code>qg</code>, <code>id_max</code>'],
  ['Op-amp, comparator', 'Gain-bandwidth (1 MHz), slew rate (0.5 V/µs, typed as <code>500k</code>), offset voltage (2 mV), output headroom to the rails (1.5 V, 0 for rail-to-rail), supply current (0.5 mA)', '<code>gbw, slew, vos, rail, iq, avol_db, rout</code> (comparator: <code>tpd, hyst, opendrain</code>)'],
  ['Relay', 'Coil voltage (5 V), coil resistance (125 Ω), pick-up voltage (3.75 V), drop-out voltage (0.5 V), contact resistance (0.1 Ω)', '<code>v_coil, r_coil, v_pick, v_drop, r_contact</code>'],
  ['Inductor', 'Inductance (10 µH), DC resistance (50 mΩ), saturation current (3 A)', '<code>l, dcr, isat</code>'],
  ['Switch', 'On resistance (10 mΩ), off resistance (1 GΩ)', '<code>ron, roff</code>'],
  ['TVS, varactor, JFET', 'Command line and AI tools only', '<code>vbr, vc, ipp, cj</code>, <code>cj, vbr</code>, <code>vgs_off, idss</code>'],
])}
<p>Resistors and capacitors have no Quick model tab: type their value in the inspector. The fields start from the part's present part file where it has one. <b>Apply to <i>part</i></b> sets the fitted values. A part that had a vendor model is renamed <i>model</i> (fitted) and no longer loads the vendor file. <b>Save as .bspart</b> writes the result as a part file (<code>mpn-quick.bspart</code>).</p>
${example('Model a MOSFET from its datasheet', ['Place an N-channel MOSFET (' + k('M') + ') and select it.', 'Press ' + k('Ctrl+Shift+M') + '. Type V_GS(th) <code>1.8</code>, R_DS(on) <code>8m</code> at V_GS <code>4.5</code>, C_iss <code>2.2n</code>.', 'Press <b>Apply</b>.'], 'The fitted vto and kp appear on the right and in the inspector. The part now switches at about 1.8 V and conducts with 8 mΩ at 4.5 V of gate drive.')}
<h3>All parameters tab</h3>
${fig('model-advanced', 'All parameters: every parameter of the part, in groups, with search.')}
<p>Every parameter the part\u2019s model reads, with the value the simulation uses. The list starts with a sticky <b>search</b> box that matches the name, the key, the unit and the group (Esc clears it) and a <b>Changed from default</b> filter with its count.</p>
${tbl(['Group', 'Holds'], [
  ['<b>Main</b>', 'The fields the inspector shows.'],
  ['<b>Model</b>', 'The rest of the type\u2019s documented parameters. A diode shows saturation current, ideality, series resistance, breakdown, capacitances and transit time. A MOSFET its level-1, 2 or 3 or VDMOS fields. An op-amp, a regulator, a logic gate and the mixed-signal blocks show every key the engine reads, with a label and a unit.'],
  ['<b>Vendor model file</b>', 'The lib, libSource, modelId and modelLine of an assigned card.'],
  ['<b>Other</b>', 'Keys the part carries that no field describes.'],
])}
${tbl(['In each row', 'What it does'], [
  ['Name and key', 'The name in bold, the key under it. Drag the name sideways to scrub the value.'],
  ['The value', 'The same field as in the inspector: short form while you type, ' + k('Up') + ' / ' + k('Down') + ' and ' + k('PageUp') + ' / ' + k('PageDown') + ', the standard values list, a red line for a refused value. Choices read <b>No</b> and <b>Yes</b> or by name, not 0 and 1.'],
  ['<i>in Ω · 0.1 Ω … 10 MΩ · default 1 kΩ</i>', 'The unit, the allowed range and the default the engine uses for this part. Some defaults depend on other fields: an LED\u2019s colour, a fuse\u2019s rating, a depletion MOSFET\u2019s threshold.'],
  ['<b>Reset</b>', 'Shown when the value differs from the default. It removes the key, so the engine uses its own default again. An orange bar marks a changed row.'],
])}
<p>Edits apply live and are normal undo steps. Esc in a field cancels that edit, not the dialog. In a window narrower than 900 px the table has two columns. When a vendor card has a different name for a key, such as <code>cjo</code> for <code>cj0</code>, the row edits the key the part carries. The key is what a parameter step uses (<code>Q1.bf</code>) and what an AI agent sets.</p>
<h3>Cards, variants and quick models</h3>
${bullets([
  '<b>Assigning a vendor card replaces the model.</b> For a diode, LED, BJT, MOSFET or JFET card, the part\u2019s own model values that the card doesn’t set are cleared, so the part simulates as the card says. Instance settings (colour, temperature, area, multiplier) stay. Power MOSFET cards (VDMOS) are placed as the <i>power</i> variant, with their gate-drain capacitance, gate resistance and body diode.',
  '<b>Changing the variant brings the variant\u2019s physics.</b> A rectifier switched to Zener gets a 5 V breakdown, and back again loses it. Only values still at the old variant\u2019s preset change. Values you set, or that a card set, are kept.',
  '<b>Quick models fit what the part reads.</b> A comparator gets a delay, a hysteresis and an open-collector choice, a P-channel MOSFET a negative threshold, a relay its coil and contact values, and a BJT its transit time from fT.',
])}
<h3>How models run</h3>
${tbl(['Model type', 'Live simulation', 'Simulate'], [
  ['Built-in parts', 'Exact device equations', 'The same engine with an adaptive timestep'],
  ['Discrete vendor models (.model D, NPN, PNP, NMOS, PMOS, NJF, PJF)', 'ngspice\'s equations for that model, in the live engine', 'The same, or ngspice when the circuit also has subcircuits'],
  ['Vendor subcircuits (.subckt: op-amps, regulators, current-sense amplifiers, references)', 'A fitted behavioural model where one exists, typical values otherwise', 'The vendor\'s subcircuit in ngspice (desktop)'],
  ['Cadence-encrypted vendor models', 'Parameters fitted in PSpice', 'The vendor model in PSpice for TI (desktop with PSpice)'],
  ['BetterSPICE part files', 'Behavioural model from the datasheet values', 'The part\'s SPICE model when the file names one, else the behavioural model'],
])}
`;

// ------------------------------------------------------------------ the Part Wizard
export const wizard = () => `
<p>${m('Tools', 'Part Wizard…')} (${k('Ctrl+Shift+N')}), or <b>New part…</b> in My parts, turns a datasheet into a BetterSPICE part file (<code>.bspart</code>) in eight steps. Every value takes a minimum, typical and maximum, its test conditions and the datasheet page it came from. The file holds the part number, the values, the pins and package, an optional custom symbol, model parameters you tuned and an optional vendor SPICE model. ${ref('files#Part files (.bspart)')} describes the file.</p>
<p>Progress is saved as you type. Close the wizard, go back and forth between steps or reload the app, and every field is still there. The right side always shows the file as it’s being written and a <b>Checks</b> card. Fields marked * are required for simulation. Everything else improves accuracy.</p>
${tbl(['Button', 'What it does'], [
  ['The step bar', 'Click any step once a part type is chosen. Finished steps show a tick, and a step you left with a problem shows a red mark.'],
  ['Back / Next', 'Moves one step. Next waits for a part type (and, for Any device, the device type). Problems never block Next: the footer says how many are on this step, and nothing is lost.'],
  ['Skip optional', 'On steps 3 to 7, jumps one step ahead.'],
  ['Save to My parts', 'On the last step. Waits until every check passes.'],
])}
<h3>Step 1: Part type</h3>
${fig('wizard-0', 'Step 1, Part type.')}
<p>Choose a part type. Search by name, kind or device, or browse the types grouped by library family. Each tile shows the symbol, the name, the number of fields, how many are required and how many variants the type has. Choosing one fills the pin table with the pins the simulation needs. There are ${TEMPLATES.length} part types with 1,310 fields in all. ${ref('templates')} lists every one with its fields.</p>
<p>You can also type a part number in the search box, for example <code>TL431</code>. When the library knows it, a line reads <i>TL431 is a Voltage reference in the library</i> with a <b>Start from it</b> button, which fills in the type, the part number, the maker and the description for you.</p>
${tbl(['Control', 'What it does'], [
  ['Open .bspart…', 'Opens a part file to edit it (or to start from it). A file that doesn’t read is refused with the reason and your draft stays. Saving puts the part in My parts.'],
  ['Edit a saved part…', 'Lists My parts and the shipped part library. A My parts item is edited in place: Save replaces it, and a new part number renames it. A library part opens as a copy that saves to My parts.'],
  ['Any device', 'In <b>Other</b>: a part of any device type the engine simulates, for the ones without a datasheet template (potentiometer, battery, flip-flop, supervisor, transmission line and more). Pick the device type below the search; the part keeps that device\'s own parameters (step 3).'],
])}
<p>Switching to another type keeps what you typed for the first one (switching back brings it back). The pin table follows the new type only while it is still the old type's default. A table you edited stays.</p>
<h3>Step 2: Identity</h3>
${fig('wizard-1', 'Step 2, Identity.')}
${fields([
  ['Part number (MPN) *', 'text', '', 'The full orderable part number, with the voltage option and package suffix, from the ordering table. It names the file: lower case, unsafe characters replaced by dashes. When My parts already has this number, the hint names the existing file at once.'],
  ['Manufacturer', 'text', '', 'The company on the datasheet cover.'],
  ['Family', 'text', '', 'The series name shared by all options, for example AP2112.'],
  ['Description', 'text', '', 'One line: what it is, the key ratings, the package. The library search finds it.'],
  ['Datasheet URL', 'text', '', 'Stored in the file\'s provenance. A link without <code>https://</code> is flagged.'],
  ['Datasheet file', 'a PDF', '', '<b>Browse…</b> picks it (desktop). Only the file name is recorded. Keep the PDF next to the part file.'],
])}
<p><b>Type options</b> below the identity appear for the types that have them:</p>
${tbl(['Option', 'For', 'What it sets'], [
  ['Variant', 'every type with variants (relay contact form, sensor kind, controller mode, MOSFET depletion or 4-pin, Any device)', 'The device variant; it decides the pins the model has.'],
  ['Gate function', 'Logic gate', 'NOT, AND, OR, NAND, NOR or XOR (NAND until set).'],
  ['Channel', 'JFET', 'N or P channel.'],
  ['Topology', 'Voltage reference', 'Series (out, gnd) or shunt (cathode, anode, ref; TL431 style).'],
  ['Colour', 'LED', 'The colour it glows in the live view.'],
])}
<h3>Step 3: Electrical</h3>
${fig('wizard-2', 'Step 3, Electrical: min, typ, max, conditions and page.')}
<p>A table per group of the part type, such as Electrical characteristics and Noise and ripple. Each row has the parameter with its symbol, the <b>Min</b>, <b>Typ</b> and <b>Max</b> columns the type allows, the unit, and <b>Where to find it in the datasheet</b> with a box for the page number. Under a row with test conditions, small boxes take them: V<sub>F</sub> <i>at</i> I<sub>F</sub>, R<sub>DS(on)</sub> <i>at</i> V<sub>GS</sub>. The model is fitted at those conditions, so they change the result: a MOSFET's R<sub>DS(on)</sub> at 4.5 V gives a different model than the same value at 10 V. A bar above the table names the attached datasheet and counts how many fields are filled.</p>
<p>Values take SI prefixes and may carry their unit: <code>250m</code>, <code>55u</code>, <code>4k7</code>, <code>2.2 µF</code>, <code>250 mV</code> in a volt field. A slew rate typed as <code>13 V/us</code> is converted to V/s. Every value is checked as you type, and the message stands under the field:</p>
${tbl(['You type', 'The message'], [
  ['<code>abc</code>', '"abc" isn’t a number (examples: 4.7k, 10m, 2.2u, 1e-3)'],
  ['<code>5 mA</code> in an Ω field', '"mA" isn’t Ω; type the value in Ω (prefixes like m, µ, k are fine)'],
  ['<code>-1</code> for a resistance', 'outside 1 µΩ to 1000 TΩ (the sanity range of the part standard; check the sign and the prefix)'],
  ['min 5k, typ 4k7', 'min, typ and max must be in increasing order (min ≤ typ ≤ max)'],
  ['page <code>0</code>', 'datasheet page "0" must be a whole number from 1'],
  ['a required field left empty', 'required: the live model needs this value'],
])}
<p>For an <b>Any device</b> part this step is the device's own parameter table instead: the same fields as the inspector, with the model default as the placeholder.</p>
<h3>Step 4: Pins and package</h3>
${fig('wizard-3', 'Step 4, Pins and package.')}
${bullets([
  '<b>Common package</b>: SOT-23, SOT-23-5, SOT-223, SOIC-8, TSSOP, DIP-8 to DIP-40, TO-92, TO-220, DPAK, QFN-16 to QFN-48 (with the exposed pad as the last pin), LQFP, headers and more. Picking one names the package, sets the mounting and gives the pin table that many rows. Rows are never removed silently: with more rows than the package has, a line offers <b>Remove the last N</b>.',
  '<b>Package name</b> and <b>Mounting</b>: surface mount, through hole, chassis (screw, panel) or module / board. Any name can be typed.',
  '<b>Device pins</b>: a chip per pin of the simulation model, for example <i>in → 1</i>, <i>out → 5</i>, <i>gnd → 2</i>. A device pin with no package pin is red.',
  '<b>Pins</b>: one row per package pin with its number, its name on the datasheet and its <b>Function</b>: one of the device pins, <b>nc</b> (not connected) or <b>other</b> (kept in the file, left open in the simulation). A number used twice or left empty is flagged on its row.',
  '<b>+ Add pin</b> adds a row. <b>Pin count</b> and <b>Set</b> make the table exactly that long (any count up to 1024). <b>Auto-assign functions</b> fills unassigned functions from the datasheet names (VIN becomes in, GND becomes gnd, +IN becomes in+, NC becomes nc). <b>One pin per device pin</b> (press twice) starts the table again from the device.',
  'Several package pins may share a function, such as the four source pins of an SO-8 MOSFET: they are tied together in the model. Power pins are pins like any other (v+, vcc, gnd). One part is one unit: for a dual op-amp or a quad gate, map one unit and mark the other unit\'s pins nc. The checks flag two pins that share a function.',
])}
<p><b>Symbol</b>: the preview shows the symbol the part will have.</p>
${tbl(['Button', 'What it does'], [
  ['Draw symbol… / Edit symbol…', 'Opens the symbol editor over the wizard on the pin table (number, name, function). <b>Use in part</b> brings the symbol back attached.'],
  ['Library symbol…', 'Attaches a symbol you saved in My parts (or one of a saved part).'],
  ['Import KiCad symbol…', 'Reads a <code>.kicad_sym</code> library and attaches its first symbol; with several, a list picks one.'],
  ['Sync symbol', 'Shown when the symbol and the pin table differ: renamed pins take the table\'s names, pins the table lacks are removed, new table pins are added (a plain box is laid out again).'],
  ['Use built-in', 'Drops the custom symbol.'],
])}
<p>Symbol and pin table stay one list: when a symbol is attached (from the editor, the library or KiCad), the table takes its pin numbers and names and gets a row for every symbol pin it lacks. When the table was still the type's default, the functions are assigned again from the symbol's pin names.</p>
<h3>Step 5: Thermal</h3>
${fig('wizard-4', 'Step 5, Thermal.')}
<p>The type's thermal fields, such as θJA, θJC and the maximum junction temperature, in the same table layout as step 3.</p>
<h3>Step 6: Curves</h3>
${fig('wizard-5', 'Step 6, Curves.')}
<p>One editor for each graph the part type has: V<sub>F</sub> against I<sub>F</sub>, R<sub>DS(on)</sub> against gate voltage and against temperature, C<sub>iss</sub>, C<sub>oss</sub> and C<sub>rss</sub> against V<sub>DS</sub>, gate charge, open-loop gain and phase against frequency, dropout against load, PSRR, inductance against current and more. Curves are optional and are saved with the part. An editor has four ways in.</p>
${tbl(['Way in', 'How'], [
  ['Type rows', 'In the x and y grid. The unit of each axis is next to the cell. SI prefixes (<code>250m</code>, <code>4.7k</code>, <code>10u</code>) and units (<code>45 mΩ</code>, <code>10 kHz</code>) work. A unit that does not fit the axis is an error, not a silent change.'],
  ['Paste a table', 'Copy two columns from the PDF, a web page or a spreadsheet and press ' + k('Ctrl+V') + ' on the grid, or press <b>Paste table from clipboard</b>. <b>Paste table…</b> shows how the text was read before you use it. Tabs, several spaces, semicolons and commas are understood, as are decimal commas, a header with units (<code>Vgs (V)  Rds(on) (mΩ)</code> converts mΩ to Ω), units inside the cells and a table turned on its side. With more than two number columns you choose which two to use. Lines it could not read are listed.'],
  ['Digitize an image', 'Paste a screenshot of the datasheet graph (' + k('Win+Shift+S') + ', then ' + k('Ctrl+V') + '), drop an image file on the area, or open one. Click two known ticks on the x axis and type their values, then the same for y, saying whether each axis is linear or logarithmic. Click along the curve, or pick the curve\'s colour on the line and press <b>Trace the colour</b> to follow it. Remove strays with <b>Undo last</b>. <b>Use N points</b> fills the grid.'],
  ['Edit the grid', 'Rows may be in any order. The file stores them sorted by x, and each x needs one y.'],
])}
${fig('wizard-curves-paste', 'A pasted R_DS(on) against temperature table: the header\'s mΩ were converted to Ω and the rows sit in the grid.', '', { crop: false, width: 160 })}
${fig('wizard-curves-digitize', 'Digitizing an image of a capacitance graph. The graph here is drawn by the capture script to a known curve, so the result can be checked.', '', { crop: false, width: 160 })}
<p>Digitized points are marked <i>read by eye</i> because a click is good to about a pixel. On a linear axis 400 pixels high that is 0.25 % of the span. On a logarithmic axis of three decades over 340 pixels it is about 2 % of the value. Each curve has a live plot with linear or logarithmic axes, the datasheet page, a note and the test conditions under the graph. <b>Undo</b> and <b>Redo</b> in the wizard header take back and redo a pasted table or a digitized curve.</p>
<p><b>Fit to the model.</b> For the curves the model can use, <b>Fit to the model</b> fits the model\'s equation to your points, shows the fitted parameters, draws the fitted curve dashed over the points and gives the error. <b>Apply to the model</b> writes the parameters into the part\'s model parameters, which step 7 shows. The fits are diode, LED and Schottky V<sub>F</sub> against I<sub>F</sub>, BJT V<sub>BE</sub> against I<sub>C</sub>, MOSFET transfer curve and R<sub>DS(on)</sub> against V<sub>GS</sub>, MOSFET C<sub>oss</sub> against V<sub>DS</sub>, IGBT and JFET transfer curves, diode capacitance against reverse voltage, op-amp open-loop gain against frequency, LDO dropout against load and the Zener knee. A warning appears when the model is far from the points. The other curves are saved with the part and the live model does not read them yet.</p>
<h3>Step 7: Model and verify</h3>
${fig('wizard-6', 'Step 7, Model and verify.')}
${bullets([
  '<b>Live model</b>: names the device type and variant the part simulates as.',
  '<b>Model parameters</b>: the parameters of that device, the same as in the inspector. <b>Used now</b> is what the simulation uses, marked <i>from the datasheet fields</i> (fitted from your values: V<sub>F</sub> at I<sub>F</sub> gives the diode\'s saturation current, R<sub>DS(on)</sub> at V<sub>GS</sub> and V<sub>GS(th)</sub> the MOSFET\'s transconductance, h<sub>FE</sub> the transistor\'s gain) or <i>model default</i>. Type a value in <b>Your value</b> to override one, for example to match a curve; it’s saved in the file\'s <code>model.live.p</code>. <b>Show all N parameters</b> lists every one.',
  '<b>Verify</b>: <b>Run the test circuit</b> places the part, exactly as it will be placed from My parts, in a small test circuit for its type and compares the result with your values: forward current into a diode (V<sub>F</sub>, and V<sub>Z</sub> or V<sub>BR</sub> in reverse), h<sub>FE</sub> and V<sub>BE</sub> of a transistor, R<sub>DS(on)</sub> and the off state of a MOSFET, I<sub>DSS</sub> of a JFET, an op-amp follower, a comparator both ways, a loaded regulator, a reference. Other types are checked to load and solve with every pin tied to ground through 1 MΩ. A green line matches within the tolerance; an amber one tells you to check the field and its test condition.',
  '<b>Vendor SPICE model</b> (optional, used by Simulate): <b>Attach…</b> picks the model file and reads its <code>.SUBCKT</code> lines: the subcircuit (the one named like the part, else the first; a list when there are several) and its nodes. A table maps each node to a package pin, filled in by name, number or order. Also the dialect (spice3, pspice, ltspice, hspice) and whether it’s encrypted (detected from the file). The path is relative to the part file.',
])}
<h3>Step 8: Save</h3>
${fig('wizard-7', 'Step 8, Save.')}
${tbl(['Button', 'What it does'], [
  ['Save to My parts', 'Stores the part in My parts: it’s in the library at once, the library search finds it, with its symbol. The message has <b>Place now</b>. When My parts already has another part with this number, a line asks <b>Replace</b> or <b>Cancel</b> first. Editing a saved part, the button reads <b>Save changes to My parts</b>; a new part number renames the part (the old file goes).'],
  ['Save file / Download', 'Desktop: a Save dialog. Browser: a download. With failing checks it reads <b>Download draft</b>.'],
  ['Copy JSON', 'Copies the file text to the clipboard.'],
  ['Start a new part', 'Press twice. Clears every field and the saved progress.'],
])}
<p>My parts takes only a part that passes every check, and the last check is the library's own load of the file: what’s saved always loads back. Opening a saved part again shows every value as saved, and keys the wizard has no field for (notes, the table a value came from, aliases, a later version's sections) are written back unchanged.</p>
<h3>The checks</h3>
${tbl(['Kind', 'Check'], [
  ['Error', 'Part number missing. Any device without a device type. A required field empty. A value that isn’t a number, in another unit or outside the part standard\'s range. Min, typ and max not in order. A bad datasheet page or test condition. A pin row without a number, or a number used twice. With a custom symbol: a device pin with no package pin, or a symbol error. A SPICE node without a package pin. The file wouldn’t load.'],
  ['Warning', 'A pin without a function. A device pin with no package pin (built-in symbol). Several pins sharing one device pin. A function that isn’t a pin of the model. A package whose pin count differs from the table. A symbol out of step with the pin table. For an LDO: the minimum input voltage minus the output voltage is below the dropout.'],
  ['OK', 'Every value is a number in its unit, in range and in order. Every device pin has a package pin. The SPICE nodes are mapped. The part loads back as it will be saved.'],
])}
<p>Each check starts with its step number; click it to jump there. An LDO also shows a dropout preview: the output voltage against the input voltage.</p>
<h3>What placing a part file does</h3>
<p>Placing a part from My parts turns its kind into a device type, for example <code>regulator.ldo</code> into a power block of kind LDO, and sets the live parameters from the datasheet values (the typical value, or the middle of min and max). The rules are the same as in the command line's <code>bspice parts</code>. Every part type's values reach the model, a relay's coil voltage as much as a MOSFET's threshold. Parameters typed on step 6 win. A custom symbol replaces the built-in one. Extra package pins, such as several ground pins or an exposed pad, are tied to their device pin for simulation. A broken file shows its error on the library row.</p>
${example('An LDO part from a datasheet', ['Press ' + k('Ctrl+Shift+N') + ' and choose <b>Regulator · LDO</b>.', 'Part number <code>AP2112K-3.3TRG1</code>, manufacturer Diodes Incorporated.', 'Output voltage min <code>3.234</code>, typ <code>3.3</code>, max <code>3.366</code>, page <code>4</code>. Dropout typ <code>250m</code> at I<sub>OUT</sub> <code>600m</code>. Maximum output current <code>600m</code>. Minimum output capacitor <code>1u</code>.', 'Pick <b>SOT-23-5</b>, name the pins 1 VIN, 2 GND, 3 EN, 4 NC, 5 VOUT and press <b>Auto-assign functions</b>.', 'On step 6 press <b>Run the test circuit</b>: the output reads 3.3 V under load.', 'Press <b>Save to My parts</b>.'], 'The part appears in My parts. Placed in a circuit, it regulates to 3.3 V and drops out 250 mV below its input at full load.')}
${example('Edit a saved part', ['In My parts, press <b>Edit part</b> on the part.', 'Change a value, or the part number to rename it.', 'Press <b>Save changes to My parts</b>.'], 'The part is replaced (or renamed) and parts you place from now on use the new values.')}
<p>Command line: <code>bspice parts new --template ldo -o my.bspart</code> writes a template with TODO markers, and <code>bspice parts validate my.bspart</code> lists what’s still missing (${ref('cli')}).</p>
`;

// ------------------------------------------------------------------ symbol editor and My parts
export const symbols = () => `
<p>${m('Tools', 'Symbol editor…')} (${k('Ctrl+Alt+B')}) draws a schematic symbol: pins, lines, rectangles, circles, arcs, polylines and text. It also opens from <b>New symbol…</b> and <b>Edit symbol</b> in My parts and from <b>Draw symbol…</b> / <b>Edit symbol…</b> on step 4 of the Part Wizard, over the wizard, on the part's pin table. While it’s open every other shortcut is off except Esc.</p>
${fig('symbol-editor', 'The symbol editor with the IC-box generator.')}
<h3>What Save does</h3>
${tbl(['Opened from', 'Title', 'Main button', 'Result'], [
  ['Tools or New symbol…', 'New symbol', 'Save to My parts', 'A <code>.bssym</code> file in My parts'],
  ['Edit symbol on a symbol', 'Edit symbol <i>id</i>', 'Save to My parts', 'Replaces that symbol'],
  ['Edit symbol on a part', 'Symbol of <i>MPN</i>', 'Save part to My parts', 'The part file with its new symbol'],
  ['The Part Wizard', 'Symbol for <i>MPN</i>', 'Use in part', 'The symbol goes into the part being made; the pin table of the wizard takes its pin numbers and names, so both stay one list'],
])}
<p><b>Download .bssym</b> saves the symbol as a file. Saving is disabled while the audit lists errors.</p>
<h3>Move pins of a placed part</h3>
<p>Select one part, then press <b>Move pins…</b> in the <b>Symbol</b> section of the inspector, or choose ${m('Edit', 'Move pins (edit symbol)…')}. The part's symbol opens in the symbol editor, as a symbol of its own. Drag the pins to new grid points, then press <b>Save</b>. The part now uses that symbol, and the inspector says <i>own symbol</i>. An op-amp's + and − marks move with their pins. ${m('Edit', 'Use the built-in symbol')}, or the <b>Use the built-in symbol</b> link in the inspector, goes back.</p>
${fig('move-pins', 'Move pins on an op-amp: its symbol in the symbol editor, with the pins ready to drag.', '', { crop: [120, 68, 1360, 935] })}
<h3>The layout</h3>
<p>The header has the symbol's <b>Id</b> (lower case, cleaned as you type), its <b>Title</b> (text drawn in the body), the pin count and the audit state. The tools are on the left, the canvas in the middle on a 20 px grid, and on the right the Properties, Audit, Orientations and Pin list cards.</p>
<h3>Start from an existing symbol</h3>
<p>The <b>Start from</b> card has a search field. Type a name and pick a library symbol: its body, pins and drawing are copied into the editor, while the id and the title you gave stay. It’s one undo step. <b>Import .kicad_sym…</b> reads a KiCad symbol library: the pins of unit 1 with their side, role and shape, and the rectangles, polylines and circles, at 1.27 mm to one grid step. The editor opens on the first symbol of the file, and the others are offered in the same search as <i>kicad: NAME</i>. A new symbol's audit reads <b>to do</b> until the first Save.</p>
<h3>Tools</h3>
${tbl(['Tool', 'Key', 'How it works'], [
  ['Select', k('V'), 'Click a pin or drawing. Drag to move. Pins snap to whole grid steps and take the side they are on. Drawings snap to half steps, with Alt to tenths. Drag empty space to pan.'],
  ['Pin', k('P'), 'Click a grid point outside the body. The pin gets the next name and number and the side it’s on.'],
  ['Line, Rectangle, Circle, Arc', k('L') + ', ' + k('R') + ', ' + k('C') + ', ' + k('A'), 'Drag to draw. Alt for fine steps. The radius is the drag distance.'],
  ['Polyline', k('Y'), 'Click points. Double-click, Enter or clicking the last point again finishes.'],
  ['Text', k('T'), 'Click to drop a text and return to Select.'],
  ['IC box', '', 'Lays the pins out as an IC: supplies on top, grounds at the bottom, outputs right, inputs left.'],
  ['Fit body', '', 'Fits the body rectangle around the pins.'],
  ['Zoom fit', k('F'), 'Fits the view.'],
  ['Delete', k('Del'), 'Removes the selected pin or drawing.'],
  ['Undo / redo', k('Ctrl+Z') + ' / ' + k('Ctrl+Y') + ' or ' + k('Ctrl+Shift+Z'), '200 steps. Each has a button in the tool column, Redo under Undo.'],
])}
<p>The wheel zooms, right or middle drag pans. Esc cancels a drawing in progress, then returns to Select, then closes the editor. With unsaved edits, Esc or a click outside first shows a line asking for another press; press again within 4 seconds to discard them. <b>Cancel</b> discards at once.</p>
<h3>Properties</h3>
${tbl(['Selected', 'Fields'], [
  ['A pin', '<b>Name</b>, <b>Number</b>, <b>X</b>, <b>Y</b>, <b>Side</b> (left, right, top, bottom), <b>Role</b> (in, out, bidir, tristate, passive, power in, power out, open collector, open emitter, nc, unspecified), <b>Shape</b> (line, inverted, clock, inverted clock) and <b>Length</b> of the lead.'],
  ['A drawing', 'Position, end point, radius, start and end angle for arcs, text and size, <b>Closed</b> for polylines, line width 0.5 to 4 px.'],
  ['Nothing (the body)', 'The body corners, the name shown in the library, <b>Pin names</b> inside or hidden, <b>Pin numbers</b> outside or hidden.'],
])}
<h3>Pin list</h3>
<p>Type one pin per line as <code>number name function</code>, for example <code>1 VIN in</code>, and press <b>Auto-place pins</b> to lay them out as an IC box. A suffix <code>:l</code>, <code>:r</code>, <code>:t</code> or <code>:b</code> on the name forces a side, such as <code>VIN:t</code>. A line with only a name uses its line number. Lines starting with <code>#</code> are comments.</p>
${code(`# LDO, SOT-23-5
1 VIN in
2 GND gnd
3 EN in
4 NC nc
5 VOUT out`)}
${fig('symbol-pins', 'Auto-place pins: the pin list on the right laid out as an IC box.')}
<h3>Audit</h3>
<p>The audit runs as you edit.</p>
${tbl(['Kind', 'Checks'], [
  ['Errors (block saving)', 'An id that isn’t lower-case letters, digits, dots, dashes and underscores. A body with no area. No pins. A pin with no name or number. A pin number used twice, or not on the part\'s package. A pin off the grid, two pins on one point, a pin not on its stated side. A polyline with one point. A circle or arc with no radius. Empty text. A filled shape (symbols are outlines). A line width outside 0 to 4.'],
  ['Warnings', 'A pin on the body edge with no lead. A drawing outside the body. A name or text that doesn’t fit in the body. Overlapping names or numbers.'],
])}
<p>Problem pins turn red or amber on the canvas. The <b>Orientations</b> card shows the symbol at 0°, 90°, 180° and 270°, mirrored and not, with text kept upright as on the schematic.</p>
<h3>My parts</h3>
${fig('my-parts', 'My parts in the library.')}
${bullets([
  'My parts is the first family in the library. It lists what you saved from the Part Wizard and the symbol editor, what AI agents made, and files you added.',
  'Desktop: the files are in <code>%APPDATA%\\BetterSPICE\\parts</code> as <code>.bspart</code> and <code>.bssym</code>. Files you copy there appear at the next start. Browser: they are kept in the browser\'s storage.',
  'Saving a part with the number of another part in My parts asks before replacing it.',
  'Click a row to place it. <b>Edit part</b> opens a part in the Part Wizard: your own parts are saved back in place (a new part number renames them), a library part opens as a copy. <b>Edit symbol</b> opens the symbol editor on it. <b>Remove</b> deletes your own items after <b>Confirm</b>.',
  '<b>New part…</b> opens the Part Wizard on the new part you were making, or on a fresh one after an edit.',
  '<b>Part library</b> below lists the parts shipped with BetterSPICE. They are read only.',
  'A damaged file shows its error on its row and cannot be placed.',
])}
`;

// ------------------------------------------------------------------ the template reference (Part VI)
const FAMILY = { generic: 'Any device', analog: 'Analog ICs', audio: 'Audio', connectors: 'Connectors and mechanical', controller: 'Power management', converter: 'Data converters', digital: 'Logic and digital', logic: 'Logic and digital', diode: 'Diodes and thyristors', diodes: 'Diodes and thyristors', displays: 'Displays', driver: 'Power management', electromech: 'Electromechanical', interface: 'Interface', mcu: 'Microcontrollers and programmable', mixed: 'Mixed-signal', motors: 'Motors and actuators', opto: 'Optoelectronics', passive: 'Passives', passives: 'Passives', power: 'Power management', regulator: 'Power management', protection: 'Protection', rf: 'RF', sensors: 'Sensors', sources: 'Sources', timing: 'Timing', transistor: 'Transistors', transistors: 'Transistors' };
export const templates = () => {
  const groups = {};
  for (const t of TEMPLATES) { const f = t.kind.split('.')[0]; const fam = FAMILY[f] ?? f[0].toUpperCase() + f.slice(1); (groups[fam] ??= []).push(t); }
  const cols = c => (c ?? []).join(', ');
  return `
<p>Every Part Wizard template, with every field it asks for, where in the datasheet to find it, and the live-model parameter it sets. <b>Columns</b> says which of min, typ and max the field takes. Required fields are marked *. <b>Sets</b> names the simulation parameter the value feeds, where it feeds one directly. The others are kept in the part file and used by checks, reports and the datasheet limits.</p>
<p>The template files are in <code>parts/templates</code>. A template's <b>kind</b> becomes the device type shown after <i>device</i> in each heading when the part is placed.</p>
${Object.entries(groups).sort((a, b) => a[0].localeCompare(b[0])).map(([fam, ts]) => `<h3>${esc(fam)}</h3>` + ts.sort((a, b) => a.label.localeCompare(b.label)).map(t => `
<h4>${esc(t.label.replace(/·/g, '·'))} <span class="dim small">(<code>${esc(t.kind)}</code>, device <code>${esc(t.device ?? 'of your choice')}${t.reg_kind ? ' ' + esc(t.reg_kind) : ''}</code>)</span></h4>
${t.kind === 'generic.device' ? `<p class="small">A part of any of the ${(t.devices ?? []).length} device types the engine simulates. It has no datasheet fields: the Part Wizard asks for the device's own parameters (the inspector's fields), saved in <code>model.live.p</code>, and maps its pins like any other part.</p>` : ''}
<p class="small">Simulation pins: ${(t.pins ?? []).map(p => `<code>${esc(p)}</code>`).join(', ') || 'none'}.${t.variants?.length ? ` Symbol variants: ${t.variants.map(v => esc(typeof v === 'string' ? v : v.name ?? v.id ?? '')).filter(Boolean).join(', ')}.` : ''}${t.curves?.length ? ` Curves: ${t.curves.map(c => esc(c.label)).join(', ')}.` : ''}</p>
${!(t.fields ?? []).length ? '' : tbl(['Field', 'Symbol', 'Unit', 'Columns', 'Sets', 'Where to find it in the datasheet'], (t.fields ?? []).map(f => [`<b>${esc(f.label)}</b>${f.required ? ' *' : ''}`, esc(f.symbol ?? ''), esc(f.unit ?? ''), cols(f.columns), f.param ? `<code>${esc(f.param)}</code>` : '', prose(f.datasheet_hint)]), 'tpl')}`).join('')).join('')}`;
};
export const TEMPLATE_COUNT = TEMPLATES.length;
