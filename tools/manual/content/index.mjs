// The manual's structure: front matter, then the Guide (Learn, How do I, Fix, Quick reference), then the Reference
// behind a divider. Each chapter: { key (for cross-references), title, short (running head), kind, body() }.
// kind: tutorial | howto | explanation | reference | lookup. indexHeadings: false (do not index the h3s), 'sub'
// (index them under the chapter), or default (index each h3 as its own entry).
import { FRONT as FRONT_PAGES } from './front.mjs';
import { LEARN } from './learn.mjs';
import { HOWTO, taskSee } from './howto.mjs';
import { FIX } from './fix.mjs';
import { QUICKREF, SYNONYMS, GLOSSARY } from './quickref.mjs';
import { installDetails, windowCh, menus } from './part1.mjs';
import { drawing, sheets, library, inspector } from './part2.mjs';
import { live, scope, accurate, analyses, analysisView } from './part3.mjs';
import { models, wizard, symbols, templates } from './parts-models.mjs';
import { importCh, exportCh, examples, verify, viewerCh } from './part5.mjs';
import { mcuCh } from './mcu.mjs';
import { calculators } from './calculators.mjs';
import { calcDivider } from './calc-divider.mjs';
import { calcFilter, calcAtten } from './calc-filter.mjs';
import { calcTau, calcLc } from './calc-tau.mjs';
import { calcCrystal, calcReactance } from './calc-crystal.mjs';
import { calcLed, calcThermal } from './calc-led.mjs';
import { calcOpamp } from './calc-opamp.mjs';
import { calc555 } from './calc-555.mjs';
import { calcBuck } from './calc-buck.mjs';
import { calcTrace } from './calc-pcb.mjs';
import { calcVia, calcImpedance, calcWire } from './calc-pcb2.mjs';
import { calcDb } from './calc-db.mjs';
import * as D from './devices.mjs';
import * as R from './reference.mjs';

export const VERSION = '1.3.0';
export const DATE = '25 December 2026';
export const FRONT = FRONT_PAGES;

const ref = (key, extra = {}) => ({ kind: 'reference', ...extra, key });
export const PARTS = [
  LEARN,
  HOWTO,
  FIX,
  QUICKREF,
  { id: 'p5', roman: 'V', reference: true, title: 'The app in detail', tab: 'The app', blurb: 'Every window, menu, pane, tool and analysis field, in the order they appear on screen.', chapters: [
    { ...ref('window'), title: 'The window in detail', short: 'The window', body: windowCh },
    { ...ref('menus'), title: 'Menus and the command palette', short: 'Menus', body: menus, indexHeadings: 'sub' },
    { ...ref('drawing'), title: 'Drawing and editing', body: drawing },
    { ...ref('sheets'), title: 'Hierarchical sheets and buses', short: 'Sheets and buses', body: sheets },
    { ...ref('library'), title: 'The library and model search', short: 'The library', body: library },
    { ...ref('inspector'), title: 'The inspector, values and sliders', short: 'The inspector', body: inspector },
    { ...ref('live'), title: 'Live simulation', body: live },
    { ...ref('scope'), title: 'Probes, scopes and the dock', short: 'Probes and scopes', body: scope },
    { ...ref('accurate'), title: 'Simulate (F5) and its engines', short: 'Simulate', body: accurate },
    { ...ref('analyses'), title: 'Analyses and their setup fields', short: 'Analyses', body: analyses },
    { ...ref('analysis-view'), title: 'The Analysis view', body: analysisView },
  ] },
  { id: 'p6', roman: 'VI', reference: true, title: 'Parts and models', tab: 'Parts', blurb: 'Every device with every parameter, its unit, default, range and where its value comes from. Digital logic, control blocks, transmission lines, the model catalog, the model dialog, the Part Wizard and the symbol editor.', chapters: [
    { ...ref('dev-passive'), title: 'Devices: passives', short: 'Passives', body: D.passive },
    { ...ref('dev-sources'), title: 'Devices: sources', short: 'Sources', body: D.sources },
    { ...ref('dev-semis'), title: 'Devices: semiconductors', short: 'Semiconductors', body: D.semis },
    { ...ref('dev-ics'), title: 'Devices: amplifiers, power blocks and ICs', short: 'Amplifiers and ICs', body: D.ics },
    { ...ref('dev-other'), title: 'Devices: relays, switches, motors and audio', short: 'Relays, switches, motors', body: D.other },
    { ...ref('dev-sensors'), title: 'Devices: sensors, optoelectronics and displays', short: 'Sensors and opto', body: D.sensorsCh },
    { ...ref('dev-power'), title: 'Devices: power ICs, drivers and protection', short: 'Power ICs', body: D.power },
    { ...ref('dev-board'), title: 'Devices: batteries, board parts and analog blocks', short: 'Batteries and board parts', body: D.boardCh },
    { ...ref('dev-iface'), title: 'Devices: interface chips, switches and microcontrollers', short: 'Interface chips', body: D.ifaceCh },
    { ...ref('digital'), title: 'Digital logic', body: D.digital },
    { ...ref('ctrl'), title: 'Programmable control blocks', short: 'Control blocks', body: D.ctrl },
    { ...ref('mcu'), title: 'Programming the MCU', short: 'MCU programs', body: mcuCh },
    { ...ref('tline'), title: 'Transmission lines, PCB traces and cables', short: 'Transmission lines', body: D.tline },
    { ...ref('catalogue'), title: 'The model catalog', body: D.catalogue },
    { ...ref('models'), title: 'The model dialog', body: models },
    { ...ref('wizard'), title: 'Part Wizard', body: wizard, indexHeadings: 'sub' },
    { ...ref('symbols'), title: 'Symbol editor and My parts', short: 'Symbol editor', body: symbols },
  ] },
  { id: 'pcalc', roman: 'VII', reference: true, title: 'Design calculators', tab: 'Calculators', blurb: 'The calculator window, then each of the 17 calculators: its Simple and Advanced views, every field, result, check and warning, the library pickers, how it places and checks its circuit in the simulator, its method and sources, and worked examples.', chapters: [
    { ...ref('calculators'), title: 'The calculator window', short: 'Calculators', body: calculators },
    { ...ref('calc-divider'), title: 'Voltage divider', body: calcDivider },
    { ...ref('calc-filter'), title: 'Low pass and high pass filters', short: 'Filters', body: calcFilter },
    { ...ref('calc-lc'), title: 'LC resonance and Q', body: calcLc },
    { ...ref('calc-reactance'), title: 'Reactance', body: calcReactance },
    { ...ref('calc-tau'), title: 'Time constant', body: calcTau },
    { ...ref('calc-atten'), title: 'Attenuator pads', body: calcAtten },
    { ...ref('calc-led'), title: 'LED resistor and LED driver', short: 'LED driver', body: calcLed },
    { ...ref('calc-opamp'), title: 'Op-amp gain', body: calcOpamp },
    { ...ref('calc-555'), title: '555 timer', body: calc555 },
    { ...ref('calc-buck'), title: 'Buck and boost stage', short: 'Buck and boost', body: calcBuck },
    { ...ref('calc-crystal'), title: 'Crystal load capacitors', short: 'Crystal', body: calcCrystal },
    { ...ref('calc-thermal'), title: 'Heatsink and junction', body: calcThermal },
    { ...ref('calc-trace'), title: 'Trace current and width', short: 'Trace current', body: calcTrace },
    { ...ref('calc-via'), title: 'Via current and parasitics', short: 'Vias', body: calcVia },
    { ...ref('calc-impedance'), title: 'Trace impedance', body: calcImpedance },
    { ...ref('calc-wire'), title: 'Wire gauge and fusing', short: 'Wire gauge', body: calcWire },
    { ...ref('calc-db'), title: 'dB and unit converter', short: 'dB converter', body: calcDb },
  ] },
  { id: 'p7', roman: 'VIII', reference: true, title: 'Files and integration', tab: 'Files', blurb: 'The circuit, part and symbol file formats, importing KiCad and EasyEDA Pro, exporting pictures, netlists and reports, AI agents, and the bspice command line.', chapters: [
    { ...ref('files'), title: 'Files and formats', body: R.files },
    { ...ref('import'), title: 'Importing KiCad and EasyEDA Pro', short: 'Import', body: importCh },
    { ...ref('export'), title: 'Export and reports', body: exportCh },
    { ...ref('viewer'), title: 'The browser viewer', short: 'Browser viewer', body: viewerCh },
    { ...ref('agents'), title: 'Working with an AI agent', short: 'AI agents', body: R.agents },
    { ...ref('cli'), title: 'The command line (bspice)', short: 'Command line', body: R.cli, indexHeadings: 'sub' },
  ] },
  { id: 'p8', roman: 'IX', reference: true, title: 'Lists and data', tab: 'Lists', blurb: 'Example circuits worth opening first, every Part Wizard template field, environment variables, install details and how the engine is verified.', chapters: [
    { ...ref('examples'), title: 'Example circuits', body: examples, indexHeadings: 'sub' },
    { ...ref('templates'), title: 'Part templates reference', short: 'Part templates', body: templates, indexHeadings: 'sub' },
    { ...ref('env'), title: 'Environment variables and files', short: 'Environment variables', body: R.env },
    { ...ref('install-details'), title: 'Install details: files, engines, browser', short: 'Install details', body: installDetails },
    { ...ref('verify'), title: 'Verification', body: verify },
  ] },
];

/** Index see-entries: the reader's words, and every task synonym. */
/** Every glossary term is indexed at the section that explains it. */
export const INDEX_DEFINED = GLOSSARY;
export const INDEX_SEE = [...SYNONYMS.map(([from, to, r]) => ({ from, to, ref: r })), ...taskSee()];
