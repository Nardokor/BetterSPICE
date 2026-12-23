// The model catalogue: where models come from, how they are checked, the statuses, conversion, PSpice, retired models.
import { readFileSync, existsSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { root, fig, tbl, note, bullets, steps, example, code, ref, esc } from '../lib.mjs';

const CAT = JSON.parse(readFileSync(path.join(root, 'ui', 'public', 'catalog', 'categories.json'), 'utf8'));
const fmt = n => n == null ? '–' : Number(n).toLocaleString('en-US');
const S = CAT.status_counts ?? {};
// Datasheet status of the shipped catalog (1.2.0): models with a datasheet-check record, and models rewritten from their datasheet
// (source rawfix, file under audit/ or dsfix/, the same rule as ui/src/panels/library/origin.ts). Read here, never typed.
const DSC = (() => {
  const dir = path.join(root, 'ui', 'public', 'catalog');
  const checked = JSON.parse(readFileSync(path.join(dir, 'datasheet-check.json'), 'utf8')).count;
  let corrected = 0;
  for (const f of readdirSync(dir).filter(f => /^models-.*\.json$/.test(f))) {
    for (const m of JSON.parse(readFileSync(path.join(dir, f), 'utf8'))) if (m.source === 'rawfix' && /^(audit|dsfix)\//.test(m.file ?? '')) corrected++;
  }
  return { checked, corrected, unverified: CAT.total - checked };
})();
export const dscCounts = DSC;
const BROKEN = (() => { const f = path.join(root, 'library', 'broken', 'catalog', '_summary.json'); try { return existsSync(f) ? JSON.parse(readFileSync(f, 'utf8')) : null; } catch { return null; } })();

export const catalogue = () => `
<p class="lead">The catalog holds ${fmt(CAT.total)} vendor models (the catalog of 1.3.0). Every one was run before it was listed, and a model that cannot run in any engine isn’t in the app.</p>
<h3>Datasheet status of a model</h3>
<p>Every model in the library shows where it stands against its maker’s datasheet. Of the ${fmt(CAT.total)} models, ${fmt(DSC.checked)} were compared with their datasheet and ${fmt(DSC.unverified)} were not yet.</p>
${tbl(['Tag', 'Means', 'Where it shows'], [
  ['<b>Checked</b> mark', 'The model’s key figures were compared with the datasheet. A flagged mark names the figure that differs and the sheet’s value.', 'Library rows, Inspector, Assign model'],
  ['<b>Unverified</b> (amber)', 'Not yet checked against its datasheet. The model runs, but check its figures before you rely on it.', 'Library rows, the model dialog, the Inspector'],
  ['<b>Corrected from datasheet</b>', 'The vendor’s file was wrong against its datasheet and was rewritten. Hover the tag to see the vendor file it replaced. The vendor’s original stays as it was; the library lists the corrected copy.', 'Library rows, the model dialog'],
])}
<p>${fmt(DSC.corrected)} models carry <b>Corrected from datasheet</b>. The Datasheet checked filter shows only the checked ones.</p>
<h3>What runs in the live view</h3>
<p>Simulate runs the vendor model. The live view runs the closest model BetterSPICE has for the part, made from the vendor model or the datasheet. From 1.3.0 most kinds have one:</p>
${tbl(['Kind of part', 'What runs live', 'What was compared with the vendor model'], [
  ['Diodes, transistors, MOSFETs, JFETs', 'The vendor\'s own parameters. BSIM3 cards included. A card only ngspice can read gets a fit on its measured curves.', 'The curves at the working points'],
  ['Capacitors, inductors, ferrites, varistors', 'A capacitor with ESR and ESL, an inductor with DCR and saturation, or a varistor measured from a current drive', 'Impedance over frequency, or voltage against current'],
  ['Transformers and coupled inductors', 'The vendor\'s own network with its full inductance matrix', 'DC and AC at every pin'],
  ['Coax and transmission lines', 'A line with its impedance, delay and loss', 'DC and AC at every pin'],
  ['Op-amps and comparators', 'An op-amp with gain-bandwidth, phase margin, slew rate, offset, bias current, swing and supply current, or a comparator with its output levels and delay', 'Each of these figures'],
  ['Instrumentation, difference and fully differential amplifiers', 'Op-amps with the gain, reference and gain resistor pins of the part', 'Gain, bandwidth, slew rate, swing and supply current'],
  ['Linear regulators and references', 'The vendor\'s network where it converts, else a regulator with dropout, current limit, line and load regulation, PSRR and enable', 'Each of these figures'],
  ['Switching regulators', 'The vendor\'s network where it converts, else a controller that switches cycle by cycle, with its error amplifier, compensation, current limit, soft start, enable and undervoltage lockout', 'Output voltage, ripple, frequency and a load step'],
  ['Load switches and eFuses', 'A switch with on resistance, enable threshold, hysteresis, rise time and current limit', 'Each of these figures'],
  ['Hot-swap and ideal-diode controllers', 'A controller that drives the gate of your MOSFET, with its current limit, enable and power good', 'The gate, the limit and the thresholds'],
  ['Half-bridge gate drivers', 'The vendor\'s network, run in a half bridge', 'Every edge and level of both gates'],
  ['Voltage detectors and supervisors', 'A supervisor with detection and release threshold, delay and output type', 'The thresholds and the delay'],
  ['Current-sense amplifiers (TI)', 'A current-sense amplifier with the gain of the part number', 'The gain'],
  ['Analog switches, triacs and dual MOSFETs', 'A switch, a triac or two MOSFETs on the pins of the part', 'On state, thresholds and trigger currents'],
  ['Logic, registers, counters and timers', 'A gate, a register, a counter, a timer or a measured truth table', 'Every row of the table, the delay and the edges'],
  ['Encrypted models', 'A model built from the figures of the datasheet. The encrypted file is never opened.', 'The datasheet figures'],
  ['Anything else', 'A load on every pin. The tag reads <b>Loads pins only</b>.', 'The resistance and the supply current'],
])}
<p>The tag on the part names the largest error (${ref('library#The Generic tag')}). To look at one model from a terminal, <code>bspice models show &lt;part&gt;</code> prints its live parameters. <code>bspice models live-cover</code> counts the whole catalog.</p>
${example('Find a part that runs live', ['Type <code>tlv90</code> in the library search.', 'Compare the tags of the rows and place the TLV9022.', 'Give it 5 V, a sine on one input and 2.5 V on the other, and probe the output with a pull-up.'], 'The tag gives the largest error of the live model. The output switches as the sine passes 2.5 V, in the live view and in Simulate.')}
<h3>Where the models come from</h3>
${tbl(['Source', 'What it is', 'Models'], [
  ['Vendor downloads (<code>library/raw</code>)', 'Model files from manufacturers\' websites (TI, Analog Devices, Infineon, Vishay, Murata, Würth, Rohm, Nexperia, onsemi and many more) and curated community collections, each folder with a SOURCE.md naming where and when it came from.', fmt(CAT.sources?.raw?.count)],
  ['Vendor fixes (<code>library/raw-fix</code>)', 'Newer or corrected files fetched from vendor sites to replace models that didn’t run, with the URL, date, licence and checksum of every file.', fmt(CAT.sources?.rawfix?.count)],
  ['KiCad Spice Library', 'The KiCad community collection of vendor models.', fmt(CAT.sources?.kicad?.count)],
  ['LTspice library', 'The models of your LTspice installation, read from <code>%LOCALAPPDATA%\\LTspice\\lib</code>.', fmt(CAT.sources?.ltspice?.count)],
  ['BetterSPICE part files', 'Parts made with the Part Wizard, in <code>parts/library</code> and My parts.', ''],
])}
<p>Identical definitions found in several places are listed once, keeping the vendor's own copy first. The vendor model files themselves aren’t part of the installer: the library lists them, and Simulate needs the files, so run from a folder that has the model library or point <code>BSPICE_MODELS</code> at it (${ref('env')}). A file a model includes is looked for next to it, in its folder and collection, in LTspice's standard libraries and in BetterSPICE's own generic library.</p>
<h3>How every model is checked</h3>
${steps([
  '<b>Parse.</b> The file is read in any of the usual encodings, and each <code>.model</code> or <code>.subckt</code> becomes an entry with its part number, maker, format (PSpice, LTspice, HSPICE or generic SPICE), pins and kind.',
  '<b>Classify.</b> The kind (diode, Zener, Schottky, LED, NPN, PNP, N or P MOSFET, JFET, op-amp, comparator, regulator, reference, timer, logic, other) comes from the card type, the part number, the pin names and the vendor\'s comments. Pins win over names: a "MOSFET" with VDD and VOUT pins is an IC.',
  '<b>Extract.</b> The definition is cut out with everything it uses, so it runs on its own.',
  '<b>Run in a test circuit for its kind</b> in ngspice, first exactly as the vendor wrote it, then converted to ngspice syntax if that fails.',
  '<b>Check the behaviour.</b> Running isn’t enough: a MOSFET must switch, an op-amp must follow as a buffer, a regulator must regulate. If the named pin order doesn’t work, BetterSPICE searches for the pins electrically.',
  '<b>Fit the live model.</b> The measurements give the parameters the live engine uses for that part.',
])}
<h3>The test circuits</h3>
${tbl(['Kind', 'Test', 'What is measured'], [
  ['Diode', 'Forward sweep 0 to 5 V, reverse sweep past the breakdown', 'Vf at 1 mA, 10 mA, 100 mA and 1 A, reverse current at 5 V, breakdown at 1 mA'],
  ['BJT', 'Gummel plot at Vce = 2 V, output curve at Ib = 100 µA', 'Vbe at 1 mA, hFE at 1 mA and 10 mA, Early voltage'],
  ['MOSFET', 'Transfer and output curves at 5 or 10 V, both polarities, with 10, 15 and 20 V gate drive for power parts', 'Threshold, maximum current, Rds(on)'],
  ['JFET', 'Transfer at Vds = 10 V', 'Idss, Vgs(off)'],
  ['Op-amp', 'Unity buffer at ±5, ±15, ±2.5 V and single 5 V, open loop, step', 'Offset, supply current, swing, gain, gain-bandwidth, phase margin, output impedance, slew rate'],
  ['Comparator', 'Threshold sweep and step with a pull-up', 'Threshold, output levels, delay'],
  ['Regulator', 'Line and load sweeps, with enables tied active', 'Output voltage, dropout, line regulation, supply current, output resistance'],
  ['Reference', 'Shunt or series sweep', 'Voltage, dynamic resistance or line regulation'],
  ['Logic', 'Inputs driven with a binary count, outputs pulled up', 'Levels, toggling, delay, truth table for named gates'],
  ['Timer', '555 astable at a known frequency', 'Frequency within a factor of two'],
  ['Other', 'Every pin to ground through 1 MΩ, operating point', 'That it runs'],
])}
<p>Runs that do not converge are retried with gentler solver settings. Discrete models (<code>.model</code> cards) are also run in BetterSPICE\'s own engine and compared point by point with ngspice.</p>
<h3>How models are filed</h3>
<p>The catalog files each model under the kind of part it is. Zener and TVS diodes are filed as Zeners even when their subcircuit holds only plain diodes. In the library, the TVS families (SMAJ, SMBJ, P6KE, 1.5KE, SMF, TPSMx, Würth WE-TVS and others) are listed under <b>Protection › TVS</b>, ESD diodes (ESDxx, PESD) under <b>Protection › ESD</b>, and the rest under <b>Diodes › Zener</b>. Tantalum, polymer and niobium oxide capacitor models (AVX TAJ, TPS, TCJ, NOJ) are listed under <b>Passives › Capacitors</b> and not as diodes. Power MOSFETs whose vendor model calls an inner subcircuit (Infineon OptiMOS, CoolMOS and CoolSiC) are listed under <b>Transistors › MOSFET</b>.</p>
${fig('library-protection', 'The Protection family of the library, with its TVS and ESD groups.', 'narrow', { crop: false })}
<h3>Status</h3>
${tbl(['Status', 'Dot in the library', 'Meaning', 'Models'], [
  ['Works', 'green', 'Runs in ngspice exactly as the vendor wrote it.', fmt(S.w)],
  ['Converted', 'amber', 'Runs after conversion to ngspice syntax. Simulate runs the converted text.', fmt(S.c)],
  ['Verified in PSpice', 'green', 'Cadence-encrypted, runs in PSpice for TI. Simulate runs it in PSpice.', fmt(S.p)],
  ['Replaced', 'red, with "replaced by"', 'Doesn’t run, but a working model of the same part stands in for it.', fmt(S.replaced)],
])}
<p>A model whose file has a problem the catalog check found, such as a missing include, shows a red dot with the reason. Fit classes in the model dialog: <b>exact</b> (the live engine uses the vendor card with ngspice\'s equations), <b>approx</b> (a behavioural fit from the measurements, with its error), <b>accurate-only</b> (Simulate only).</p>
<h3>Dialects and conversion</h3>
<p>Vendor models are written for PSpice, LTspice, HSPICE, TINA and Micro-Cap. Each is tried as written first. If ngspice rejects it, BetterSPICE converts it to native ngspice syntax, one definition at a time, and records which rules it used. Some of the rules:</p>
${tbl(['Construct', 'Becomes'], [
  ['HSPICE <code>\'expr\'</code>, nested braces', 'ngspice <code>{expr}</code>'],
  ['PSpice <code>IF</code>, <code>LIMIT</code>, <code>PWR</code>, <code>PWRS</code>, <code>STP</code>, <code>&</code>, <code>|</code>', 'Ternaries, min/max, pow with the sign kept, logical operators'],
  ['LTspice <code>uplim</code>, <code>dnlim</code>, <code>buf</code>, <code>inv</code>, <code>uramp</code>, <code>table()</code>', 'Equivalent expressions, a clamped pwl() for tables'],
  ['E and G sources with <code>VALUE</code>, <code>TABLE</code>, <code>LAPLACE</code>', 'B-sources, clamped tables, an exact state-space network for rational Laplace functions'],
  ['PSpice voltage and current switches', 'A B-source with PSpice\'s switch law'],
  ['LTspice Rser, Lser, Rpar, Cpar', 'Explicit elements'],
  ['PSpice U digital devices, LTspice A devices', 'XSPICE digital primitives with interface bridges'],
  ['Vendor values ngspice rejects (BV = 0, NSUB = 0, division by a zero parameter)', 'Repaired, each repair named'],
])}
<p>When Simulate has to use the converted text, a warning names it. Constructs with no ngspice equivalent (for example a PSpice Chebyshev filter or a delay in a Laplace function) make the model fail with that reason.</p>
<h3>PSpice for encrypted models</h3>
<p>Many Texas Instruments models are encrypted by Cadence, readable only by PSpice. BetterSPICE never decrypts them. On the desktop, with PSpice for TI installed, the catalog check ran each one in PSpice, hidden, through the same test circuits, and fitted the live simulation from the results. Simulate runs a circuit with such a model in PSpice (${ref('accurate#PSpice for encrypted models')}). Models encrypted for other simulators (LTspice encrypted files, HSPICE <code>.protect</code>) cannot run in either engine.</p>
<h3>Replacements</h3>
<p>A model that doesn’t run, but whose part exists elsewhere in a form that does, is replaced: the library row says "replaced by <i>X</i> from <i>Y</i>" and placing it places the working one. Same part means the same part number (ignoring case, spaces, dashes and a package suffix), the same device class and compatible pins. Vendor downloads rank above other libraries, and models that work as written rank above converted ones.</p>
<h3>Retired models</h3>
<p>A model that doesn’t run in ngspice, doesn’t pass in PSpice and has no working replacement is retired after every fix has been tried: it’s removed from the app and recorded in <code>library/broken</code>. ${BROKEN ? `The last run retired ${fmt(BROKEN.total ?? BROKEN.count)} models.` : ''}</p>
${tbl(['File', 'What it holds'], [
  ['<code>library/broken/README.md</code>', 'Counts per kind, the main causes and examples.'],
  ['<code>library/broken/index.csv</code>', 'One row per retired model: id, part number, kind, maker, source, file, line, status, reason, and what was tried.'],
  ['<code>library/broken/catalog/</code>', 'The full records, so a rebuild can restore them.'],
  ['<code>library/broken/files/</code>', 'Copies of the model files. The originals are never moved or deleted.'],
])}
<p>What was tried is listed per model: the dependency search, the conversion, running the tests again with every current fix, PSpice for encrypted models, the replacement search and the vendor download. Every rebuild of the catalog first puts the retired models back and judges them again, so a model that a later fix makes runnable returns to the library by itself.</p>
<h3>Commands for the catalog</h3>
${tbl(['Command', 'What it does'], [
  ['<code>bspice models show &lt;part or id&gt;</code>', 'The catalog entry, its status with the reason, and its live-view parameters.'],
  ['<code>bspice models stats --md</code>', 'Counts per kind and status.'],
  ['<code>bspice models convert &lt;file&gt; &lt;name&gt;</code>', 'The ngspice-native text of one model, with the rules used.'],
  ['<code>bspice models validate --mpn &lt;part&gt; --force</code>', 'Runs one model\'s tests again.'],
  ['<code>bspice models live-cover</code>', 'Counts what the live view runs for every model, per kind, with the stored errors. <code>--json &lt;file&gt;</code> writes one record per model.'],
  ['<code>bspice models generic --mpn &lt;part&gt;</code>', 'Measures one vendor model and fits its live model again. <code>--all --resume</code> goes on with the whole catalog.'],
  ['<code>bspice models check</code>', 'Checks the whole catalog for missing files, definitions and includes.'],
  ['<code>python tools/model-index/rebuild.py --retire</code>', 'Rebuilds the catalog from the sources, tests everything that changed, and retires what still fails.'],
])}
${example('Find out why a model was replaced', ['Search the library for the part. The row says "replaced by …".', 'Run <code>bspice models show &lt;part number&gt;</code> in a terminal.'], 'The JSON shows the status, the reason with the ngspice message and the vendor file and line, and the replacement it points to.')}
`;
