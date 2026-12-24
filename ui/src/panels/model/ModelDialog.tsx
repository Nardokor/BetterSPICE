// Assign model dialog: Library (compatible models), Quick model (datasheet basics -> fitted params), Advanced (raw params).
import { pickModelFiles, useForPart } from '@/panels/import/modelImport';
import { userParts } from '@/editor/userlib';
import { signal } from '@preact/signals';
import { useEffect, useMemo, useState } from 'preact/hooks';
import { closeDialog, openDialog, showToast, logActivity, activeTool } from '@/state/ui';
import { doc, applyOps, setParam, editor, type Part } from '@/shell/adapters';
import { assignModel, tool as editorTool } from '@/state/circuit';
import { eng, engNum, parseEng } from '@/shell/format';
import { EngInput } from '@/shell/EngInput';
import { PwlEditor } from '@/panels/inspector/PwlEditor';
import { CurveEditor } from '@/panels/inspector/CurveEditor';
import { tlineDefs } from '@/panels/inspector/tline';
import { Icon } from '@/shell/icons';
import { downloadText } from '@/shell/files';
import * as D from '@/agent/desktop';
import { CATALOG } from '@/editor';
import { registerSymbol, type SymbolDoc } from '@/editor/symbols/usersym';
import { mosFitDefaults } from '@/editor/symbols/catalog';
import { GateCapsHint } from '@/panels/inspector/GateCapsHint';
import { makerName, models, partDocs, loadCatalog, ensureKinds, ensureAll, kindsForType, statusText, replacedText, replacementOf, pspiceBadge, simulateRuns, foldSearch, type Model } from '@/panels/library/catalog';
import { pspiceAvailable } from '@/agent/desktop-shell';
import { paramRefusal } from '@/engine/wasm';
import { ensureFits, fitOf, fitsReady, loadFit, placeAs } from '@/panels/library/fits';
import { ensureEquivs, equivOf, equivPlacement, equivsReady, loadEquiv, onEquivsLoaded } from '@/panels/library/equivs';
import { neededPins } from '@/panels/library/neededPins';
import { rolePinmap, icPinout } from '@/panels/library/pinroles';
import { VirtualList } from '@/panels/library/VirtualList';
import { paramDefs, typeKeys, basicDefs, TYPE_NAME, type ParamDef } from '@/panels/inspector/params';
import { hinted, isUnsetRaw, unsetText, yesNo } from '@/panels/inspector/paramHints';
import { ParamInput, ScrubLabel } from '@/panels/inspector/ParamInput';
import { liveStart, livePush, liveEnd } from '@/panels/inspector/ParamSlider';
import { QUICK, kindOf, quickKindOf, quickModel, fieldsFromBspart, fitLocal, bspartElectrical, bspartKind, type QuickKind } from './quick';
import { hotkeyParen } from '@/shell/commands';
/** a sentence that starts with a fragment ("in the browser Simulate ...") */
const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

export type ModelTab = 'library' | 'quick' | 'advanced' | 'text';
export const modelTarget = signal<{ partId: string; tab: ModelTab } | null>(null);

/** Open the model dialog for a part (also exported from '@/shell'). */
export function openModelDialog(partId: string, tab: ModelTab = 'library') {
  modelTarget.value = { partId, tab };
  openDialog('model');
}

/** Same kind and compatible pinout; a generic IC box (`subckt`) takes any vendor subcircuit (a `.model` card has no pin
 *  list for its box: 29 k transistor and diode cards headed its list), unknown imported parts any vendor SPICE model. */
function compatible(part: Part): Model[] {
  if (part.type === 'subckt') return models.value.filter(m => m.dialect !== 'BSPART' && m.card === 'subckt');
  return models.value.filter(m => !CATALOG[part.type] ? m.dialect !== 'BSPART' : m.type === part.type);
}

/** .bspart units as written: Ohm -> Ω, and the degree sign the files leave out (C, C/W, ppm/C, V/C are degrees Celsius). */
const unitText = (u: unknown) => (u === 'Ohm' ? 'Ω' : typeof u === 'string' ? u.replace(/(^|\/)C$/, '$1°C').replace(/^C\/W$/, '°C/W') : '');

function specRows(m: Model): [string, string][] {
  const j = partDocs.get(m.mpn);
  const rows: [string, string][] = [['Manufacturer', m.mfr || '–'], ['Model format', m.dialect], ['Status', statusText(m)]];
  if (m.pins?.length) rows.push(['Pins', m.pins.join(' ')]);
  if (j) {
    for (const sec of ['electrical', 'noise', 'thermal'] as const) {
      for (const [k, q] of Object.entries<any>(j[sec] ?? {}).slice(0, 10)) {
        const v = q?.typ ?? q?.max ?? q?.min;
        if (typeof v === 'number') rows.push([k.replace(/_/g, ' '), eng(v, unitText(q.unit))]);
      }
    }
    if (j.package?.name) rows.push(['Package', `${j.package.name}${j.package.pins ? ` · ${j.package.pins.length} pins` : ''}`]);
  } else if (m.file) rows.push(['File', m.file]);
  const fit = fitOf(m);
  if (fit) rows.push(['Live view', fit.class === 'exact' ? 'Vendor model card, exact' : (fit as { sim?: string }).sim === 'pspice' || m.pspice ? `Fitted from PSpice (approximate). ${cap(simulateRuns({ pspice: true }))}` : 'Fitted from the vendor model']);
  else if (m.pspice) rows.push(['Live view', `No live-view fit. ${cap(simulateRuns(m, false))}`]);
  else if (m.dialect !== 'BSPART' && m.card === 'subckt' && m.id && equivOf(m)) rows.push(['Live view', `Approximation: ${equivOf(m)!.how ?? 'a fitted equivalent'}. ${cap(simulateRuns(m))}`]);
  else if (m.dialect !== 'BSPART' && fitsReady(m.kind)) {
    // the equivalents of a two-terminal subcircuit (bspice models equiv) load on demand: ask, and the dialog redraws when they are in
    if (m.card === 'subckt' && m.id && !equivsReady(m.kind)) void ensureEquivs(m.kind);
    else rows.push(['Live view', m.card === 'subckt' ? `No fit: left out of the live view. ${cap(simulateRuns(m, false))}` : `No mapping: generic values in the live view. ${cap(simulateRuns(m))}`]);
  }
  return rows;
}

/** The parameters a part gets with model `m`: the library file (so Simulate loads the vendor model), the live-view values
 *  fitted from the vendor model (model-params, when its kind is loaded: see loadFit / placementOf), the values fitted
 *  from a .bspart (these win), and the pin map. Used by the dialog and by placing a model straight from the library. */
export function modelParams(part: Pick<Part, 'type' | 'variant' | 'p'>, m: Model): Record<string, unknown> {
  const params: Record<string, unknown> = {};
  const fit = fitOf(m);
  if (fit && fit.type === part.type) {
    Object.assign(params, fit.params);
    if (Array.isArray(fit.pinmap)) params.pinmap = fit.pinmap;
    // a vendor .model card is the whole device model: the part's own model values (defaults, a variant's preset, an earlier
    // card's keys) that the card does not set are cleared (null), so the engine uses its defaults there, as ngspice does
    if (m.card !== 'subckt' && CARD_TYPES.has(part.type)) {
      const info = CATALOG[part.type];
      const own = [...typeKeys(part.type), ...Object.keys(info?.params ?? {}), ...Object.values(info?.variantParams ?? {}).flatMap(o => Object.keys(o)), ...Object.keys(part.p ?? {})];
      for (const k of own) if (!(k in params) && !INSTANCE_KEYS.has(k) && typeof part.p?.[k] !== 'string') params[k] = null;
    }
    // a MOSFET fit (a subcircuit's too) is the whole device: the generic presets it does not set go, and a level-1 fit on
    // the power symbol keeps that symbol's old fixed gate caps, never its VDMOS preset (catalog mosFitDefaults)
    const fv = fit.variant === 'vdmos' ? 'power' : fit.variant ?? part.variant;
    const more = mosFitDefaults(part.type, fv, { ...fit.params, ...(fit.variant === 'vdmos' ? { vdmos: 1 } : {}) });
    for (const [k, v] of Object.entries(more)) if (!(k in params)) params[k] = v;
    // a VDMOS card runs the ngspice VDMOS model (engine flag `vdmos`); the symbol is the power MOSFET (placeAs)
    if (fit.variant === 'vdmos') params.vdmos = 1;
  }
  // a .bspart's values and package pin map belong to that part only, not to a vendor model that shares its name (a
  // TL431 from the catalog got the TL431.bspart's {function: pin number} map, which Simulate cannot use)
  const j = m.dialect === 'BSPART' ? partDocs.get(m.mpn) : undefined;
  const kind = kindOf(part);
  if (j && kind) Object.assign(params, fitLocal(kind, { ...Object.fromEntries(QUICK[kind].map(f => [f.key, f.def])), ...fieldsFromBspart(j, kind) }, part.type));
  if (j && Array.isArray(j.package?.pins)) {
    const map: Record<string, string> = {};
    for (const p of j.package.pins) if (p.function && p.function !== 'nc' && !(p.function in map)) map[p.function] = String(p.number);
    params.pinmap = map;
  }
  // lib is relative to the model's catalog source root (LTspice library, library/raw, KiCad); the simulator resolves it there
  if (m.file && m.dialect !== 'BSPART') { params.lib = m.file; if (m.source) params.libSource = m.source; if (m.id) params.modelId = m.id; if (m.line) params.modelLine = m.line; }
  return params;
}

/** Types a vendor `.model` card describes completely (diode, BJT, MOSFET / VDMOS, JFET). */
const CARD_TYPES = new Set(['diode', 'led', 'npn', 'pnp', 'nmos', 'pmos', 'njf', 'pjf']);
/** Instance settings a card never carries: kept when a card is assigned (colour, temperature, parallel count, pre-bias resistors). */
const INSTANCE_KEYS = new Set(['color', 'temp', 'dtemp', 'mult', 'area', 'r1', 'r2', 'lib', 'libSource', 'modelId', 'modelLine', 'pinmap', 'sliders']);

/** Type, variant and parameters to place catalog model `m` with, after loading its live-view fit. `note` says what the
 *  user should know (no live-view fit, placed as its own IC box, encrypted, broken); the caller shows it. */
export async function placementOf(m: Model): Promise<{ type: string; variant?: string; params: Record<string, unknown>; note?: string }> {
  const fit = await loadFit(m);
  let { type, variant } = placeAs(m, fit);
  let params = modelParams({ type, variant, p: {} }, m);
  const notes: string[] = [];
  const pins = m.pins ?? [];
  const isSub = m.card === 'subckt' && m.dialect !== 'BSPART';
  const fitted = !!fit && fit.type === type;
  const eq = isSub && (!fitted || pins.length > (fit.pinmap?.length ?? 0)) ? await loadEquiv(m) : undefined;
  const dropped = isSub && fitted ? neededPins(pins, fit, eq?.needs) : [];
  if (isSub && dropped.length && eq && eq.equiv.type !== 'nport') {
    // drawn with all its pins, and the live view runs the fit behind them
    type = 'subckt'; variant = undefined;
    params = { ...modelParams({ type, p: {} }, m), ...equivPlacement(m, icPinout(pins), eq) };
    delete params.pinmap;
    notes.push(`The ${fit!.type} symbol has no pin for ${dropped.join(', ')}. All pins are drawn on ${m.mpn}`);
  } else if (isSub && dropped.length) {
    // the live-view device has no pin for a supply / input / enable of the vendor part (a series reference's VIN): Simulate
    // would leave it on 1 GΩ, so draw the part with its own pins instead
    type = 'subckt'; variant = undefined;
    params = { ...modelParams({ type, p: {} }, m), pinout: icPinout(pins), title: m.mpn };
    delete params.pinmap;
    notes.push(`The live-view ${fit!.type} has no pin for ${dropped.join(', ')}, so ${m.mpn} is placed with its own ${pins.length} pins. The live view leaves it out and ${simulateRuns(m, false)}`);
  } else if (isSub && !fitted && eq) {
    // a stored equivalent (capacitor / inductor / resistor / diode fitted to the vendor model, bspice models equiv): the
    // box keeps the subcircuit's own pins and runs as that engine part in the live view; Simulate runs the vendor model
    type = 'subckt'; variant = undefined;
    params = { ...modelParams({ type, p: {} }, m), ...equivPlacement(m, icPinout(pins), eq) };
    delete params.pinmap;
    notes.push(`${m.mpn} runs in the live view as an approximation (${eq.how ?? 'a fitted equivalent'}). ${cap(simulateRuns(m))}`);
  } else if (isSub && !fitted) {
    // no fitted record: the device's pin order is unknown, so map pins by name or draw the subcircuit's own pins
    const map = CATALOG[type] && type !== 'subckt' ? rolePinmap(type, variant, pins) : null;
    if (map) params.pinmap = map;
    else if (pins.length) {
      type = 'subckt'; variant = undefined;
      params = { ...modelParams({ type, p: {} }, m), pinout: icPinout(pins), title: m.mpn };
      delete params.pinmap;
    }
    notes.push(`${m.mpn} has no live-view model${map ? '' : `, so it is placed with its own ${pins.length} pins`}. The live view leaves it out and ${simulateRuns(m, false)}`);
  } else if (!isSub && m.dialect !== 'BSPART' && !fit && m.id) {
    notes.push(`${m.mpn} has no live-view parameters, so the live view uses generic ${CATALOG[type]?.name ?? type} values. ${cap(simulateRuns(m))}`);
  }
  if (m.status === 'enc') notes.push('it is encrypted and runs only in the vendor\'s simulator, so Simulate will refuse it');
  else if (m.issue) notes.push(`it cannot be simulated as listed: ${m.issue}`);
  else if (m.status === 'bad') notes.push('it failed validation in ngspice, so Simulate will probably fail on it');
  return { type, variant, params, note: notes.length ? notes.join('. ').replace(/^./, c => c.toUpperCase()) + '.' : undefined };
}

/** The model to place or assign for library entry `m`: its working stand-in when `m` is broken or encrypted and the
 *  catalog names one (`replacedBy`, tools/model-index/replace.py), with the toast text that says so; else `m`. */
export async function placementTarget(m: Model): Promise<{ model: Model; note?: string }> {
  if (!m.replacedBy || (m.status !== 'bad' && m.status !== 'enc' && !m.issue)) return { model: m };
  const r = await replacementOf(m);
  if (!r) return { model: m };
  const why = m.status === 'enc' ? 'is encrypted' : m.issue ? 'cannot be used as listed' : 'fails in ngspice';
  return { model: r, note: `${m.mpn}${m.origin ? ` (${m.origin})` : ''} ${why}: ${replacedText(m)} instead` };
}

/** Place a library model: waits for its fit (normally prefetched with the list), then starts placing. `say`: shown instead of the model's note. */
/** The latest library pick: a model is read before it is on the pointer, so a pick made meanwhile (another row, a part
 *  key, Esc) wins over an earlier one that finishes reading later (a slow vendor subcircuit put itself on the pointer over
 *  the model clicked after it). */
let pickSeq = 0;
/** The model whose data is being read after its row was clicked (a vendor subcircuit takes about a second): its row says
 *  so and the pointer is busy until the part is on it or the pick is given up (null otherwise). */
export const pickPending = signal<string | null>(null);
export const pickKey = (m: Model) => m.id ?? `${m.mpn}|${m.file ?? ''}`;
if (typeof document !== 'undefined') pickPending.subscribe(v => document.documentElement.classList.toggle('bs-picking', !!v));
export async function placeModel(m: Model, say?: string) {
  const seq = ++pickSeq, tool0 = editorTool.peek();
  pickPending.value = pickKey(m);
  try {
    const { model, note: rep } = await placementTarget(m);
    const { type, variant, params, note } = await placementOf(model);
    // a part drawn as its own IC box takes the LTspice symbol of its model when this computer has one (never bundled), else the
    // resistors of a passive network in the generated box
    const draw = type === 'subckt' ? await libraryDrawing(model) : undefined;
    if (seq !== pickSeq || editorTool.peek() !== tool0) return;
    pickPending.value = null;
    placeNow(type, variant, model.mpn, draw?.res && type === 'subckt' && typeof params.pinout === 'string' ? { ...params, res: draw.res, pinout: icPinout(model.pins ?? [], draw.res) } : params, say ?? [rep, note].filter(Boolean).join('. '), draw?.symbol ? { symbol: draw.symbol.id, symPins: draw.symPins } : undefined);
  } finally { if (seq === pickSeq) pickPending.value = null; }
}
/** What the model draws beyond the box the pin list gives (desktop app only; the desktop reads the files): its LTspice symbol and
 *  `symPins` (registered, so the file the part is saved in carries it), else `res`, the resistors of a passive network (`p.res`).
 *  Placing from the library and Assign model both ask here, so a part looks the same either way (tracker P13, P23). */
export async function libraryDrawing(m: Model): Promise<{ symbol?: SymbolDoc; symPins?: string[]; res?: string } | undefined> {
  if (!m.id || m.card !== 'subckt' || m.dialect === 'BSPART' || !D.isDesktop()) return undefined;
  try {
    const r = await D.modelSymbol(m.id);
    if (!r) return undefined;
    if (r.symbol?.id && Array.isArray(r.symPins)) { registerSymbol(r.symbol as SymbolDoc, false); return { symbol: r.symbol as SymbolDoc, symPins: r.symPins }; }
    return typeof r.res === 'string' && r.res ? { res: r.res } : undefined;
  } catch { return undefined; }
}
function placeNow(type: string, variant: string | undefined, mpn: string, params: Record<string, unknown>, msg: string, extra?: Record<string, unknown>) {
  activeTool.value = 'place';
  editor.place(type, variant, mpn, params, extra);
  if (msg) showToast(msg, 7000);
}

/** Keys that describe the assigned vendor model (cleared on Assign when the new model does not set them). */
const STALE_KEYS = ['lib', 'libSource', 'modelId', 'modelLine', 'pinmap', 'equiv', 'modelText'];

/** Assigns through circuit.assignModel (one undo step; wires follow pins when the variant changes). */
async function assign(part: Part, picked: Model) {
  const { model: m, note: rep } = await placementTarget(picked);
  const fit = await loadFit(m);
  const fitted = !!fit && fit.type === part.type;
  // A vendor subcircuit goes on a drawn symbol only when its pins are certain: by the pin map of its fit, or by real pin names. Else it goes
  // on the pointer with all its pins, and the drawn part stays.
  let names: number[] | null = null;
  const onPointer = (say: string) => placeModel(m, rep ? `${rep}. ${say}` : say);
  if (m.card === 'subckt' && m.dialect !== 'BSPART' && part.type !== 'subckt') {
    const eq = await loadEquiv(m);
    if (fitted) {
      // an op-amp or comparator symbol cannot take a pin the model needs. A reference or regulator is assigned: which of its pins may stay
      // open is not measured (LT1009 leaves out ADJ, rightly)
      const needs = part.type === 'opamp' || part.type === 'comparator' ? neededPins(m.pins ?? [], fit, eq?.needs) : [];
      if (needs.length) return onPointer(`${m.mpn} needs ${needs.join(', ')}. Place it with all its pins.`);
    } else {
      // its live model has the part's own pins: on the symbol the live view would run the symbol's values
      if (eq?.equiv?.type && eq.equiv.type !== 'nport') return onPointer(`${m.mpn} runs live with its own pins. Place it with all its pins.`);
      names = m.pins ? rolePinmap(part.type, CATALOG[part.type]?.variants?.some(v => v.id === m.variant) ? m.variant : part.variant, m.pins) : null;
      if (!names) return onPointer(`The pins of ${m.mpn} do not match ${part.id}. Place it with all its pins.`);
    }
  }
  const params = modelParams(part, m);
  const want = fit?.type === part.type && fit.variant ? (fit.variant === 'vdmos' ? 'power' : fit.variant) : m.variant;
  const variant = want && want !== part.variant && CATALOG[part.type]?.variants?.some(v => v.id === want) ? want : undefined;
  if (names) params.pinmap = names;
  // the model's own drawing: its LTspice symbol, or the resistors of a passive network in the box (null clears the old model's)
  const draw = part.type === 'subckt' && m.pins?.length && m.card === 'subckt' ? await libraryDrawing(m) : undefined;
  if (part.type === 'subckt' && m.pins?.length && m.card === 'subckt') {
    const po = icPinout(m.pins, draw?.res);
    params.pinout = po; params.title = m.mpn;
    params.res = draw?.res ?? null;
    // the new model's live-view equivalent replaces the old one's (null clears it)
    const eq = await loadEquiv(m);
    params.equiv = eq ? equivPlacement(m, po, eq).equiv : null;
  }
  // the previous model's file references and pin map go with it: a .bspart or a model without a definition line kept
  // the old `lib` / `modelId` / `modelLine` (Simulate then looked for the new name in the old file), and a .model card
  // kept the old subcircuit's pin map
  for (const k of STALE_KEYS) if (part.p?.[k] !== undefined && !(k in params)) params[k] = null;
  // the symbol: the model's .asy, or the box again when the part still has an LTspice symbol of the model before (a user's own symbol stays)
  const sym = draw?.symbol && (!part.symbol || String(part.symbol).startsWith('ltspice-')) ? { doc: draw.symbol, symPins: draw.symPins ?? [] } : !draw?.symbol && String(part.symbol ?? '').startsWith('ltspice-') ? null : undefined;
  assignModel(part.id, m.mpn, { variant, params, ...(sym !== undefined ? { symbol: sym } : {}) });
  showToast(`${rep ? rep + '. ' : ''}${m.mpn} assigned to ${part.id}${m.status === 'enc' ? ' · encrypted: Simulate cannot run it' : m.issue ? ` · ${m.issue}` : ''}`, rep || m.issue || m.status === 'enc' ? 8000 : 2400);
}

import { mismatchOfModel, mismatchSentence, MARK_TEXT } from '@/panels/library/datasheetMismatch';
import { ModelKeyFigures } from '@/panels/library/KeyFiguresView';
import { ModelSymbolBlock } from './ModelSymbol';
import { DatasheetNote } from '@/panels/library/DatasheetNote';
import { CheckMark, CheckPanel, CorrectedMark, UnverifiedFor } from '@/panels/library/DatasheetCheck';
import { GenericFor } from '@/panels/library/GenericTag';
import { checkOfModel, ensureChecks } from '@/panels/library/dsCheckStore';
import { ModelCompare, COMPARE_COLORS, MAX_COMPARE } from './ModelCompare';

function LibraryTab({ part }: { part: Part }) {
  const [q, setQ] = useState('');
  const [mfr, setMfr] = useState<string | null>(null);
  const [dia, setDia] = useState<string | null>(null);
  // My models: the user's own parts of this type (added from a maker's file or saved before), assigned in one click
  const [mine, setMine] = useState(false);
  const myModels = userParts.value.filter(u => u.source === 'user' && u.kind === 'part' && !u.error && u.type === part.type);
  // one list per catalog state: a fresh array every render reset the scroll on each click (resetOn) and refiltered 300 k models
  const all = useMemo(() => compatible(part), [models.value, part.type]);
  // makers as companies (aliases merged, collector tags dropped), the 12 with the most models
  const mfrs = useMemo(() => {
    const n = new Map<string, number>();
    for (const m of all) { const k = makerName(m.mfr); if (k) n.set(k, (n.get(k) ?? 0) + 1); }
    return [...n].sort((a, b) => b[1] - a[1]).slice(0, 12).map(([k]) => k).sort();
  }, [all]);
  const dias = useMemo(() => [...new Set(all.map(m => m.dialect))].sort(), [all]);
  const list = useMemo(() => {
    const t = foldSearch(q).split(/\s+/).filter(Boolean);
    // models that run first (a broken copy of the same part listed first was picked by default); within that, models of
    // the part's own variant (a rectifier's list began with Zeners and TVS), and last the subcircuits whose pins cannot
    // be mapped onto this part
    const rankQ = (m: Model) => (m.dialect === 'BSPART' ? 0 : m.issue || m.status === 'bad' ? 3 : m.status === 'enc' ? 2 : 1);
    const own = (m: Model) => (!part.variant || !m.variant || m.variant === part.variant ? 0 : 1);
    const unmapped = (m: Model) => (part.type !== 'subckt' && CATALOG[part.type] && m.card === 'subckt' && m.pins?.length && m.pins.length !== part.pins.length && !rolePinmap(part.type, part.variant, m.pins) ? 1 : 0);
    const score = (m: Model) => unmapped(m) * 100 + own(m) * 10 + rankQ(m);
    return all.filter(m => (!mfr || makerName(m.mfr) === mfr) && (!dia || m.dialect === dia) && t.every(x => m.hay.includes(x))).sort((a, b) => score(a) - score(b));
  }, [all, q, mfr, dia]);
  const cur = typeof part.p?.model === 'string' ? part.p.model : '';
  const [sel, setSel] = useState<Model | null>(null);
  // (a pick the search has filtered away is not shown: "Assign 13003" stayed next to a list of 2N3904s)
  const pick = (sel && list.includes(sel) ? sel : null) ?? list.find(m => m.mpn === cur) ?? list[0] ?? null;
  // the live-view equivalents of a kind arrive on demand (specRows asks): redraw the "Live view" row when they are in
  const [, setEquivTick] = useState(0);
  useEffect(() => onEquivsLoaded(() => setEquivTick(n => n + 1)), []);
  // models ticked for comparison (two or three: their curves and key figures side by side)
  const [cmp, setCmp] = useState<Model[]>([]);
  const cmpAt = (m: Model) => cmp.indexOf(m);
  const toggleCmp = (m: Model) => setCmp(c => (c.includes(m) ? c.filter(x => x !== m) : c.length >= MAX_COMPARE ? c : [...c, m]));
  const comparing = cmp.length >= 2;
  // the picked model's fits (and a subcircuit's equivalents) load on demand, then the "Live view" row is drawn: a generic
  // IC box's list loads its shards without fits, so that row never appeared there, and elsewhere only after another click
  useEffect(() => {
    if (!pick?.id || pick.dialect === 'BSPART') return;
    let live = true;
    void Promise.all([ensureFits(pick.kind), pick.card === 'subckt' ? ensureEquivs(pick.kind) : null]).then(() => { if (live) setEquivTick(n => n + 1); });
    return () => { live = false; };
  }, [pick]);
  return (
    <div class={'md-lib' + (comparing ? ' cmp-on' : '')}>
      <div class="md-list">
        <div class="md-srow"><label class="srch"><Icon name="search" size={18} /><input placeholder={`Search ${all.length.toLocaleString('en-US')} compatible model${all.length === 1 ? '' : 's'}`} value={q} aria-label="Search compatible models" onInput={e => setQ((e.currentTarget as HTMLInputElement).value)} /></label>
          <button class="btn2" title="A SPICE model file or a .zip, with its .asy symbol if you have it" onClick={() => pickModelFiles(part.id)}>Add model file…</button></div>
        <div class="chips">
          <button class={'chip' + (!mfr && !mine ? ' on' : '')} onClick={() => { setMfr(null); setMine(false); }}>Any maker</button>
          <button class={'chip mine' + (mine ? ' on' : '')} title="Models you added from a file" onClick={() => setMine(!mine)}>My models</button>
          {mfrs.map(x => <button key={x} class={'chip' + (mfr === x ? ' on' : '')} onClick={() => setMfr(mfr === x ? null : x)}>{x}</button>)}
        </div>
        <div class="chips">
          <button class={'chip' + (!dia ? ' on' : '')} onClick={() => setDia(null)}>Any format</button>
          {dias.map(x => <button key={x} class={'chip' + (dia === x ? ' on' : '')} onClick={() => setDia(dia === x ? null : x)}>{x}</button>)}
        </div>
        {mine ? (myModels.length === 0 ? <div class="empty">No models of this type in My parts yet. Add model file… reads a maker's file.</div> :
          <ul class="md-mine">{myModels.map(u => <li key={u.id}><b>{u.name}</b><span class="muted">{u.description ?? u.file}</span>
            <button class="btn2" onClick={() => { void useForPart(u.id, part.id).then(t => { showToast(t, 3000); closeDialog(); }); }}>Use for {part.id}</button></li>)}</ul>) :
        list.length === 0 ? <div class="empty">No compatible model{q ? ` matches “${q}”` : ' in the catalog yet'}. Use the Quick model tab to build one from datasheet values.</div> :
          <VirtualList items={list} resetOn={`${part.id}|${q}|${mfr}|${dia}`} rowHeight={44} label="Compatible models" class="md-v" render={m => (
            <div class={'mrow-c' + (cmpAt(m) >= 0 ? ' ticked' : '')}>
            <label class="cmp-tick" title={cmpAt(m) < 0 && cmp.length >= MAX_COMPARE ? `Compare up to ${MAX_COMPARE} models` : `Compare ${m.mpn} with other models`}>
              <input type="checkbox" checked={cmpAt(m) >= 0} disabled={cmpAt(m) < 0 && cmp.length >= MAX_COMPARE} aria-label={`Compare ${m.mpn}`} onChange={() => toggleCmp(m)} />
              {cmpAt(m) >= 0 && <i style={{ background: COMPARE_COLORS[cmpAt(m)] }} />}
            </label>
            <button class={'mrow' + (pick === m ? ' on' : '')} onClick={() => setSel(m)} onDblClick={() => { assign(part, m); closeDialog(); }}>
              <b>{m.mpn}{m.mpn === cur ? ' · current' : ''}{mismatchOfModel(m) && <span class="dsm" data-ds-mark title={mismatchSentence(mismatchOfModel(m)!)}>{MARK_TEXT}</span>}{checkOfModel(m) ? <CheckMark c={checkOfModel(m)!} /> : <UnverifiedFor m={m} />}<CorrectedMark m={m} /><GenericFor m={m} /></b><span class="d">{replacedText(m) ?? m.issue ?? <>{m.desc}{m.mfr ? ' · ' + m.mfr : ''}{m.origin ? ' · ' + m.origin : ''}</>}</span>{m.pspice && !m.issue ? <em class={'tag psp' + (pspiceAvailable() === true ? '' : ' off')} title={statusText(m)}>{pspiceBadge()}</em> : <em class="tag">{m.dialect}</em>}<i class={'st ' + (m.issue ? 'bad' : m.status)} title={statusText(m)} />
            </button>
            </div>
          )} />}
      </div>
      <div class="md-prev">
        {comparing ? <ModelCompare list={cmp} onAssign={m => { assign(part, m); closeDialog(); }} onRemove={m => toggleCmp(m)} onClear={() => setCmp([])} /> : pick ? <>
          <h3>{pick.mpn}<UnverifiedFor m={pick} /><CorrectedMark m={pick} /></h3>
          <p class="muted">{pick.desc}</p>
          <CheckPanel c={checkOfModel(pick)} quiet />
          <ModelSymbolBlock m={pick} />
          {pick.dialect !== 'BSPART' && <><h4 class="kf-h">Key figures</h4><ModelKeyFigures m={pick} /></>}
          <table class="meas spec"><tbody>{specRows(pick).map(([k, v]) => <tr key={k}><td class="m-id">{k}</td><td class="fig">{v}</td></tr>)}</tbody></table>
          {mismatchOfModel(pick) && <DatasheetNote rec={mismatchOfModel(pick)!} />}
          <p class="muted cmp-hint">{cmp.length === 1 ? `${cmp[0].mpn} is ticked. Tick one or two more models to compare their curves and key figures.` : 'Tick two or three models in the list to compare their curves and key figures.'}</p>
          <button class="btn2 pri" onClick={() => { assign(part, pick); closeDialog(); }}>Assign {pick.mpn}</button>
        </> : <div class="empty">Pick a model to see its key specs.</div>}
      </div>
    </div>
  );
}

function QuickTab({ part, kind }: { part: Part; kind: QuickKind }) {
  const fields = QUICK[kind];
  const [vals, setVals] = useState<Record<string, string>>(() => {
    const j = typeof part.p?.model === 'string' ? partDocs.get(part.p.model) : undefined;
    const fromPart = j ? fieldsFromBspart(j, kind) : {};
    return Object.fromEntries(fields.map(f => [f.key, String(fromPart[f.key] ?? f.def)]));
  });
  const [fit, setFit] = useState<{ params: Record<string, number>; source: 'wasm' | 'local'; notes?: string[]; error?: string } | null>(null);
  const nums = useMemo(() => Object.fromEntries(Object.entries(vals).map(([k, v]) => [k, parseEng(v)]).filter(([, v]) => isFinite(v as number))) as Record<string, number>, [vals]);
  useEffect(() => { let live = true; quickModel(kind, nums, part).then(r => { if (live) setFit(r); }); return () => { live = false; }; }, [nums, kind]);
  // fitted from the values as they are now: Enter in a field applies at once, before the effect above has refitted
  // (the previous fit, for the value before the last one typed, used to be applied)
  const fitNow = () => quickModel(kind, nums, part).then(r => { setFit(r); return r; });
  const apply = async () => {
    if (!fit) return;
    const now = await fitNow();
    if (now.error) return;
    // the fitted parameters replace a vendor model: say so in the name and drop the vendor file reference, so the
    // inspector, measurements, report and Simulate (ngspice) never claim or load the vendor model
    const cur = typeof part.p?.model === 'string' ? (part.p.model as string).replace(/ \(fitted\)$/, '') : '';
    const meta: { op: 'set'; id: string; key: string; value: unknown }[] = [];
    if (cur) meta.push({ op: 'set', id: part.id, key: 'model', value: `${cur} (fitted)` });
    for (const k of ['lib', 'libSource', 'modelId', 'modelLine', 'modelText']) if (part.p?.[k] !== undefined) meta.push({ op: 'set', id: part.id, key: k, value: null });
    // a quick MOSFET model is level 1: a VDMOS part's preset values go with it (catalog mosFitDefaults)
    if (Number(part.p?.vdmos ?? 0) !== 0) for (const [k, v] of Object.entries(mosFitDefaults(part.type, part.variant, now.params))) if (part.p?.[k] !== undefined && !(k in now.params)) meta.push({ op: 'set', id: part.id, key: k, value: v });
    applyOps([...Object.entries(now.params).map(([key, value]) => ({ op: 'set' as const, id: part.id, key, value })), ...meta], 'user', `Quick model for ${part.id} from datasheet values`);
    showToast(`Quick model applied to ${part.id}${cur ? `: ${cur} (fitted)` : ''}`);
  };
  const saveBspart = async () => {
    const fit = await fitNow();
    if (fit.error) return;
    const mpn = ((typeof part.p?.model === 'string' && part.p.model.replace(/ \(fitted\)$/, '')) || part.id) + '-quick';
    const j = { bspart: '1.0', kind: bspartKind(kind, part), identity: { mpn, description: `Quick model from datasheet basics (${kind})` }, electrical: bspartElectrical(kind, nums),
      model: { live: { device: part.type, ...(part.variant ? { variant: part.variant } : {}), p: fit?.params ?? {} } },
      provenance: { author: 'BetterSPICE quick model', created: new Date().toISOString().replace(/\.\d+Z$/, 'Z'), tool: fit?.source === 'wasm' ? 'bs-parts quick_model' : 'ui local fit' } };
    const name = mpn.toLowerCase().replace(/[^a-z0-9.+-]+/g, '-') + '.bspart';
    const text = JSON.stringify(j, null, 2) + '\n';
    try {
      if (D.isDesktop()) { const pth = await D.saveFile(text, null, name, [{ name: 'BetterSPICE part', extensions: ['bspart'] }]); if (pth) showToast(`Saved ${name}`); }
      else { downloadText(name, text); showToast(`Saved ${name}`); }
      logActivity('user', `Saved quick model ${name}`, [part.id]);
    } catch (e) { showToast(`Could not save: ${e instanceof Error ? e.message : String(e)}`); }
  };
  return (
    <div class="md-quick">
      <div class="md-qf">
        <p class="muted">Type the datasheet basics. Nothing changes until Apply.</p>
        {fields.map(f => (
          <label key={f.key} class="qrow">
            <span class="nm">{f.label}<small>{f.help}</small></span>
            <EngInput class="input" label={f.label} unit={f.unit} value={vals[f.key]} onChange={v => setVals({ ...vals, [f.key]: v })} />
          </label>
        ))}
      </div>
      <div class="md-prev">
        <h3>Fitted parameters</h3>
        {!fit?.error && <p class="muted">{fit?.source === 'wasm' ? 'Fitted by the same routine the command line and the AI tools use.' : part.type === 'relay' ? 'Fitted with the same rules as the command line, for a relay\'s coil and contacts.' : 'Approximate fit made in this window (the engine package is not loaded).'}</p>}
        {fit?.error && <p class="badtxt">{fit.error}</p>}
        {fit?.notes?.map((n, i) => <p key={i} class="muted">{n}</p>)}
        <table class="meas spec"><tbody>{fit && !fit.error && Object.entries(fit.params).map(([k, v]) => <tr key={k}><td class="m-id">{k}</td><td class="fig">{typeof v !== 'number' ? String(v) : Math.abs(v) < 1e-3 && v !== 0 ? v.toExponential(3) : eng(v, '', 4)}</td></tr>)}</tbody></table>
        <div class="save-row">
          {/* a refused fit has no values of these fields: Apply wrote the fallback's instead, next to the error */}
          <button class="btn2 pri" disabled={!fit || !!fit.error} onClick={apply}>Apply to {part.id}</button>
          <button class="btn2" disabled={!fit || !!fit.error} onClick={saveBspart}>Save as .bspart</button>
        </div>
      </div>
    </div>
  );
}

/** Every field All parameters lists: a transmission line's cross-section fields, the type's fields that apply, and
 *  anything else the part carries (the inspector's "All N parameters" counts these). */
export function advancedDefs(part: Part): ParamDef[] {
  const defs = [...(tlineDefs(part) ?? paramDefs(part) ?? [])];
  // a key covered by a field that does not apply to this part (a buck's dropout, a level-3 parameter on a level-1
  // MOSFET) is one the engine ignores: not listed
  const known = new Set([...defs.map(d => d.key), ...typeKeys(part.type)]);
  const extra = { ...(CATALOG[part.type]?.params ?? {}), ...(part.p ?? {}) } as Record<string, unknown>;
  for (const [k, v] of Object.entries(extra)) {
    if (known.has(k) || k === 'model' || k === 'code' || k === 'pinmap') continue;
    // a PWL source's points get the points table; other structured values (tables, an equivalent) have no field here
    if (k === 'points' && Array.isArray(v)) { defs.push({ key: k, label: 'Points', def: '' }); continue; }
    if (typeof v === 'object') continue;
    defs.push({ key: k, label: k.replace(/_/g, ' '), def: v as number | string, ...(typeof v === 'string' ? { text: true } : {}) });
  }
  return defs;
}

/** Heading a parameter is listed under in All parameters: its own group, else the inspector's fields (Main), the rest
 *  of the type's documented fields (Model), the vendor model file references, and anything else the part carries. */
const VENDOR_KEYS = new Set(['lib', 'libSource', 'modelId', 'modelLine']);
const GROUP_ORDER = ['Main', 'Model', 'Vendor model file', 'Other'];
function groupOf(d: ParamDef, main: Set<string>, documented: Set<string>): string {
  if (d.group) return d.group;
  if (main.has(d.key) || (d.canon && main.has(d.canon))) return 'Main';
  if (VENDOR_KEYS.has(d.key)) return 'Vendor model file';
  return documented.has(d.key) ? 'Model' : 'Other';
}

function AdvancedTab({ part }: { part: Part }) {
  const [q, setQ] = useState('');
  const [changedOnly, setChangedOnly] = useState(false);
  const typed = tlineDefs(part) ?? paramDefs(part) ?? [];
  const documented = new Set(typed.map(d => d.key));
  const main = new Set(basicDefs(part.type, part.variant, typed).map(d => d.key));
  const defs = advancedDefs(part).map(d => hinted(part.type, d));
  /** the value a key goes back to: the documented default, else what the editor places the part with */
  const dfltOf = (d: ParamDef) => (documented.has(d.key) ? d.def : CATALOG[part.type]?.params?.[d.key] ?? d.def);
  /** Reset: a documented key is removed, so the engine uses its own default (which the def shows; writing it back would
   *  store "auto" as text, or an `ic` that puts the whole circuit on initial conditions); a catalog key gets its value */
  const resetKey = (d: ParamDef) => setParam(part.id, d.key, documented.has(d.key) ? undefined : dfltOf(d));
  const changed = (d: ParamDef) => { const raw = part.p?.[d.key]; const df = dfltOf(d); return raw !== undefined && !(unsetText(d) !== undefined && isUnsetRaw(raw)) && String(raw) !== String(df) && !(typeof df === 'number' && parseEng(String(raw)) === df); };
  const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = defs.filter(d => (!changedOnly || changed(d)) && terms.every(t => `${d.label} ${d.key} ${d.unit ?? ''} ${groupOf(d, main, documented)}`.toLowerCase().includes(t)));
  const groups = GROUP_ORDER.concat([...new Set(shown.map(d => groupOf(d, main, documented)))].filter(g => !GROUP_ORDER.includes(g)))
    .map(g => [g, shown.filter(d => groupOf(d, main, documented) === g)] as const).filter(([, ds]) => ds.length);
  const nChanged = defs.filter(changed).length;
  return (
    <div class="md-adv">
      <div class="md-adv-bar">
        <label class="srch"><Icon name="search" size={18} /><input placeholder={`Search ${defs.length} parameter${defs.length === 1 ? '' : 's'} by name, key or unit`} value={q} aria-label="Search parameters" onInput={e => setQ((e.currentTarget as HTMLInputElement).value)} onKeyDown={e => { if (e.key === 'Escape' && q) { e.stopPropagation(); setQ(''); } }} /></label>
        <button class={'chip' + (changedOnly ? ' on' : '')} aria-pressed={changedOnly} onClick={() => setChangedOnly(!changedOnly)}>Changed from default · {nChanged}</button>
      </div>
      <p class="md-adv-hint">Edits apply to {part.id} at once, Ctrl+Z undoes. Type 4k7, 10u or 1meg. Up/Down steps, drag a name to scrub.</p>
      <div class="arow hd"><span>Parameter</span><span>Value</span><span>Unit · range · default</span><span /></div>
      {groups.length === 0 && <div class="empty">No parameter matches “{q}”.</div>}
      {groups.map(([g, ds]) => (
        <section key={g} class="agrp">
          <h4 class="agrp-h">{g}<span>{ds.length}</span></h4>
          {ds.some(d => d.key === 'cgs') && <GateCapsHint part={part} />}
          {ds.map(d => {
            // a key that can be unset (∞, auto, from the operating point) and is not set: an empty field with that text
            const ut = unsetText(d);
            const raw = ut !== undefined && isUnsetRaw(part.p?.[d.key]) ? '' : part.p?.[d.key] ?? d.def;
            const id = `adv-${d.key}`;
            const nm = <span class="nm"><b>{d.label}</b><code class="key">{d.key}{d.canon ? ` (= ${d.canon})` : ''}</code></span>;
            // PWL points: the points table, not one long comma-separated line
            if (d.curve) return <div key={d.key} class="arow pwl-row">{nm}<CurveEditor part={part} keyName={d.key} spec={d.curve} compact /></div>;
            if (d.key === 'points' && (part.type === 'vpwl' || Array.isArray(raw))) return <div key={d.key} class="arow pwl-row">{nm}<PwlEditor part={part} compact /></div>;
            const df = dfltOf(d);
            const isNum = !d.options && !((d.text && ut === undefined) || typeof raw === 'string' && raw !== '' && !isFinite(parseEng(raw)));
            const v = isNum && raw !== '' ? (typeof raw === 'number' ? raw : parseEng(String(raw))) : NaN;
            const unit = d.unit ?? '';
            const range = d.min !== undefined && d.max !== undefined ? `${engNum(d.min, unit)} … ${engNum(d.max, unit)}` : '';
            const dtext = ut !== undefined && documented.has(d.key) ? ut : d.options && yesNo(d.options) ? (String(df) === '1' ? 'Yes' : 'No') : typeof df === 'number' ? (isFinite(df) ? engNum(df, unit, 4) : '∞') : String(df || '–');
            return (
              <div key={d.key} class={'arow' + (changed(d) ? ' changed' : '')}>
                {isNum ? <span class="nm"><ScrubLabel htmlFor={id} text={d.label} def={d} v={v} check={x => paramRefusal(part, d.key, x)} onStart={() => liveStart(`${part.id}.${d.key}`)} onLive={x => livePush(part.id, d.key, x)} onEnd={liveEnd} /><code class="key">{d.key}{d.canon ? ` (= ${d.canon})` : ''}</code></span> : nm}
                <div class="aval">
                  {d.options ? (
                    <select id={id} class="input" value={String(raw)} onChange={e => { const x = (e.currentTarget as HTMLSelectElement).value; setParam(part.id, d.key, isFinite(Number(x)) ? Number(x) : x); }}>
                      {!d.options.includes(String(raw)) && <option value={String(raw)}>{String(raw)}</option>}
                      {d.options.map(o => <option key={o} value={o}>{yesNo(d.options!) ? (o === '0' ? 'No' : 'Yes') : o}</option>)}
                    </select>
                  ) : !isNum ? (
                    <input id={id} class="input" value={String(raw)} aria-label={d.label}
                      onKeyDown={e => { const t = e.currentTarget as HTMLInputElement; if (e.key === 'Enter') t.blur(); else if (e.key === 'Escape') { e.stopPropagation(); t.value = String(raw); t.blur(); } }}
                      onChange={e => setParam(part.id, d.key, (e.currentTarget as HTMLInputElement).value)} />
                  ) : (
                    <ParamInput id={id} label={d.label} def={d} class="input" value={raw === '' ? '' : isFinite(v) ? String(v) : '∞'} onChange={x => setParam(part.id, d.key, x)} onUnset={ut !== undefined ? () => setParam(part.id, d.key, undefined) : undefined} check={x => paramRefusal(part, d.key, x)} />
                  )}
                </div>
                <span class="rng">{[unit && `in ${unit}`, range, `default ${dtext}`].filter(Boolean).join(' · ')}</span>
                <span class="ares">{changed(d) && <button class="linkbtn" title={`Back to ${dtext}`} aria-label={`Reset ${d.label} to ${dtext}`} onClick={() => resetKey(d)}>Reset</button>}</span>
              </div>
            );
          })}
        </section>
      ))}
    </div>
  );
}

/** A part that runs a vendor model file (its text can be copied and edited). */
export const hasVendorModel = (part: Part) => typeof part.p?.model === 'string' && !!part.p.model && (typeof part.p?.lib === 'string' || typeof part.p?.modelId === 'string');

/** "Edit a copy of this model": the vendor's text goes into the circuit as `modelText`, Simulate runs the copy, the vendor
 *  file is never written. The live view keeps the values fitted to the vendor model. */
function ModelTextTab({ part }: { part: Part }) {
  const saved = typeof part.p?.modelText === 'string' ? part.p.modelText : '';
  const [draft, setDraft] = useState<string | null>(saved || null);
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => { setDraft(saved || null); setErr(''); }, [part.id, saved]);
  const name = typeof part.p?.model === 'string' ? part.p.model : '';
  const load = async () => {
    setBusy(true); setErr('');
    try {
      const { filePath } = await import('@/state/circuit');
      const r = await D.modelText(JSON.stringify(doc.peek()), part.id, filePath.peek());
      setDraft(String(r.text));
    } catch (e) {
      const d = D.normalizeDiags(e);
      setErr(d.length ? d.map(x => x.message).join(' ') : String((e as Error)?.message ?? e));
    } finally { setBusy(false); }
  };
  const apply = () => {
    if (draft == null || !draft.trim()) return;
    applyOps([{ op: 'set', id: part.id, key: 'modelText', value: draft }, { op: 'set', id: part.id, key: 'modelLine', value: null }], 'user', `Edited copy of ${name} for ${part.id}`);
    showToast(`${part.id} now runs its own copy of ${name}. The vendor file is untouched`);
  };
  const back = () => {
    applyOps([{ op: 'set', id: part.id, key: 'modelText', value: null }], 'user', `${part.id} back to the vendor model ${name}`);
    setDraft(null);
  };
  const dirty = draft != null && draft !== saved;
  return (
    <div class="md-text" data-model-text>
      <p class="md-adv-hint">{saved
        ? <>This part runs <b>an edited copy</b> of {name}, kept in the circuit file. Simulate{hotkeyParen('sim.simulate')} uses the copy. The vendor's file is untouched, and Undo{hotkeyParen('edit.undo')} takes an applied edit back. The live view does not follow edits to this text.</>
        : <>The vendor's text for {name}. Make a copy to change values in it: the copy is stored with the circuit and Simulate{hotkeyParen('sim.simulate')} runs it, marked as edited. The vendor's file is never changed.</>}</p>
      {draft == null
        ? <div class="md-text-start"><button class="btn2 pri" disabled={busy} onClick={load}>{busy ? 'Reading…' : 'Edit a copy of this model'}</button>{err && <p class="insp-note bad" role="alert">{err}</p>}</div>
        : <>
          <textarea class="md-text-area" aria-label={`Model text of ${name}`} spellcheck={false} wrap="off" value={draft} onInput={e => setDraft((e.currentTarget as HTMLTextAreaElement).value)} onKeyDown={e => { if (e.key === 'Escape') e.stopPropagation(); }} />
          <div class="md-text-bar">
            <button class="btn2 pri" disabled={!draft.trim() || (!!saved && !dirty)} onClick={apply}>{saved ? 'Apply changes' : 'Use this copy'}</button>
            {dirty && saved && <button class="btn2" onClick={() => setDraft(saved)}>Discard edits</button>}
            {saved && <button class="btn2" onClick={back}>Use the vendor model again</button>}
            {!saved && <button class="btn2" onClick={() => setDraft(null)}>Cancel</button>}
            <span class="muted">{draft.split(String.fromCharCode(10)).length} lines</span>
          </div>
        </>}
    </div>
  );
}

export function ModelDialog() {
  const t = modelTarget.value;
  const part = t ? doc.value.parts.find(p => p.id === t.partId) : undefined;
  useEffect(() => {
    void ensureChecks();
    loadCatalog().then(() => { if (!part) return; if (part.type === 'subckt' || !CATALOG[part.type]) ensureAll(); else ensureKinds(kindsForType(part.type)); });
  }, [part?.id, part?.type]);
  const [tab, setTab] = useState<ModelTab>(t?.tab ?? 'library');
  useEffect(() => { if (t) setTab(t.tab); }, [t?.partId, t?.tab]);
  // the part is gone (an agent deleted it, an undo): close instead of leaving an invisible dialog that blocks the keys
  useEffect(() => { if (!part) closeDialog(); }, [part]);
  if (!part) return null;
  const kind = quickKindOf(part);
  const tabs: [ModelTab, string][] = [['library', 'Library'], ...(kind ? [['quick', 'Quick model'] as [ModelTab, string]] : []), ['advanced', 'All parameters'], ...(hasVendorModel(part) ? [['text', 'Model text'] as [ModelTab, string]] : [])];
  const curTab = tab === 'quick' && !kind ? 'library' : tab;
  return (
    <div class="backdrop" onMouseDown={e => { if (e.target === e.currentTarget) closeDialog(); }}>
      <div class="dlg mdl" role="dialog" aria-label="Assign model">
        <div class="dlg-h">
          <h2>Assign model</h2>
          <span class="pill">Part <b>{part.id}</b></span>
          <span class="pill">{TYPE_NAME[part.type] ?? CATALOG[part.type]?.name ?? part.type}{part.variant ? ` · ${part.variant}` : ''}</span>
          {typeof part.p?.model === 'string' && <span class="pill">Model <b>{part.p.model}</b></span>}
          <span class="x">Esc to close</span>
        </div>
        <div class="tabs" role="tablist">
          {tabs.map(([id, l]) => <button key={id} role="tab" aria-selected={curTab === id} class={curTab === id ? 'on' : ''} onClick={() => setTab(id)}>{l}</button>)}
        </div>
        <div class="mdl-b">
          {curTab === 'library' && <LibraryTab part={part} />}
          {curTab === 'quick' && kind && <QuickTab part={part} kind={kind} />}
          {curTab === 'advanced' && <AdvancedTab part={part} />}
          {curTab === 'text' && <ModelTextTab part={part} />}
        </div>
        <div class="dlg-f"><span>{curTab === 'advanced' ? 'The inspector shows the main fields of the same model, so switching loses nothing.' : 'Basic fields stay in the inspector. Switching tiers keeps every value.'}</span><span class="grow" /><button class="btn2" onClick={closeDialog}>Done</button></div>
      </div>
    </div>
  );
}
