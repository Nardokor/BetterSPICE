// Inspector: selected part header, live V / I / P, parameters with units and sliders, model picker, AI badge.
import { useEffect, useState } from 'preact/hooks';
import { signal } from '@preact/signals';
import type { ComponentChildren } from 'preact';
import { selection, doc, readingOf, setParam, editor, lastAuthor as docAuthor, type Part } from '@/shell/adapters';
import { gndDomain, type BscProbe } from '@/engine/types';
import { quantityOf, offerFor, scopeChoice } from '@/engine/probepair';
import { ProbeNameField } from './ProbeName';
import { floored } from '@/state/sim';
import { lastAuthor, rememberPref, showToast } from '@/state/ui';
import { showModulePins, watchModule, moduleTarget } from '@/panels/modules/state';
import { editSubcircuit, netOfPt, setProbeQuantity, setProbeTag, setProbeScope } from '@/editor/menu';
import { eng, engNum } from '@/shell/format';
import { engineValue } from '@/engine/format';
import { potSplit } from '@/engine/pot';
import { EngInput } from '@/shell/EngInput';
import { Sym } from '@/panels/library/symbols';
import { paramDefs, TYPE_NAME, TYPE_SYM, basicDefs, type ParamDef } from './params';
import { openModelDialog, advancedDefs, hasVendorModel } from '@/panels/model/ModelDialog';
import { quickKindOf } from '@/panels/model/quick';
import { TlineExtra, TlineGeo, tlineDefs } from './tline';
import { ParamSlider, liveStart, livePush, liveEnd } from './ParamSlider';
import { ParamInput, ScrubLabel, SliderToggle, sliderShown, ResetBtn, SubHead } from './ParamInput';
import { differs, groupFields, groupOfKey } from './groups';
import { hinted, isUnsetRaw, softRange, unsetText, yesNo } from './paramHints';
import { uiRequest } from '@/editor/signals';

import { CodeTab } from './CodeTab';
import { basicDefaultsFor } from './basicDefaults';
import { applyOps, describeIds, labelSide, parseWireId, topology } from '@/state/circuit';
import { readoutFrame, pointV, probeValue } from '@/state/sim';
import { CATALOG } from '@/editor';
import { SOURCE_TYPES, isSourceType } from '@/editor/retype';
import { SourceFields } from './FuncGen';
import { BlockTable, BLOCK_TABLE_TYPES } from './BlockTables';
import { LiveValues } from './LiveValues';
import { PartRating } from './PartRating';
import { FuseBox } from './FuseBox';
import { BypassToggle } from './BypassToggle';
import { bypassOf } from '@/editor/bypass';
import { probeBypass, probeUnit } from '@/engine/probe';
import { readoutLabel } from './ext-readouts';
import { kindOf } from '@/editor/rating';
import { WireFields } from './WireFields';
import { PowerFlagFields } from './PowerFlagFields';
import { XfmrEditor, XfmrCalc } from './XfmrEditor';
import { CmcCurves } from './CmcCurves';
import { CurveEditor } from './CurveEditor';
import { mismatchOfPart, mismatchSentence, MARK_TEXT } from '@/panels/library/datasheetMismatch';
import { DatasheetNote } from '@/panels/library/DatasheetNote';
import { CheckMark, CheckPanel, UnverifiedMark } from '@/panels/library/DatasheetCheck';
import { GenericForPart } from '@/panels/library/GenericTag';
import { checkOfPart, ensureChecks, isUnverifiedPart } from '@/panels/library/dsCheckStore';
import { GateCapsHint } from './GateCapsHint';
import { PartKeyFigures } from '@/panels/library/KeyFiguresView';
import { PREVIEW_TYPES } from '@/engine/sourcewave';
import { editPartSymbol, resetPartSymbol } from '@/editor/partSymbolEdit';
import { paramRefusal } from '@/engine/wasm';
import { codeTabRequest } from '@/engine/mcuDebug';

/** Fields for types without a hand-written definition: numeric defaults from the editor catalog. */
/** Display names for the stored values of the inspector's drop-downs (the stored value stays the same). */
const OPTION_NAMES: Record<string, string> = {
  ldo: 'LDO (linear)', buck: 'Buck (step-down)', boost: 'Boost (step-up)', buckboost: 'Buck-boost', chargepump: 'Charge pump', iso: 'Isolated DC/DC', ref: 'Voltage reference',
  red: 'Red', orange: 'Orange', yellow: 'Yellow', green: 'Green', blue: 'Blue', white: 'White', uv: 'Ultraviolet', ir: 'Infrared', amber: 'Amber',
  sar: 'SAR', sigma_delta: 'Sigma-delta', fir: 'FIR filter', iir: 'IIR filter', biquad: 'Biquad',
  linear: 'Linear', cubic: 'Cubic', step: 'Step', trap: 'Trapezoidal', sine: 'Sine', gear: 'Gear', be: 'Backward Euler',
  unipolar: 'Unipolar', bipolar: 'Bipolar', signal: 'Signal', schottky: 'Schottky',
  lf: 'LF', cr: 'CR', crlf: 'CR + LF', none: 'None', auto: 'Auto', off: 'Off', no: 'No', yes: 'Yes',
  hann: 'Hann', blackman: 'Blackman', rect: 'Rectangular', tran: 'Transient', ac: 'AC', dc: 'DC',
  hc: 'HC', hct: 'HCT', ahc: 'AHC', lvc: 'LVC', cd4000: 'CD4000', ls: 'LS',
};
const optionName = (o: string) => OPTION_NAMES[o] ?? o;

function catalogDefs(type: string): ParamDef[] {
  const p = CATALOG[type]?.params ?? {};
  return Object.entries(p).filter(([, v]) => typeof v === 'number' || typeof v === 'string' && v.length < 40)
    .map(([key, v]) => ({ key, label: key.replace(/_/g, ' ').replace(/^./, c => c.toUpperCase()), def: v as number | string, ...(typeof v === 'string' ? { text: true } : {}) }));
}
import { addToScope } from '@/panels/scope/scope-state';


/** Inspector sections folded or open (Parameters, Model; Live values keeps its own), remembered with the view prefs. */
const sections = signal<Record<string, boolean>>({});
rememberPref('inspSections', sections, v => !!v && typeof v === 'object' && !Array.isArray(v));

const Chev = () => <svg class="insp-chev" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M3.5 2 6.5 5 3.5 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" /></svg>;

/** A titled, foldable block of the inspector. */
function Section({ id, title, aside, children }: { id: string; title: string; aside?: ComponentChildren; children: ComponentChildren }) {
  const open = sections.value[id] !== false;
  return (
    <section class={'insp-sec' + (open ? ' open' : '')} data-sec={id}>
      <button type="button" class="insp-sec-h" aria-expanded={open} onClick={() => { sections.value = { ...sections.value, [id]: !open }; }}><Chev />{title}{aside !== undefined && <span class="insp-sec-x">{aside}</span>}</button>
      {open && children}
    </section>
  );
}

let scrubSeq = 0;
/** merge key of the group scrub in progress: one undo step per drag */
let groupScrubKey = '';
function Field({ part, d: d0, all }: { part: Part; d: ParamDef; all?: Part[] }) {
  const d = hinted(part.type, d0);
  const typical = basicDefaultsFor(part.type, part.variant);
  // a key the part does not set shows the default the engine uses (paramDefs), not bs-parts' typical values: those
  // are only where the slider starts
  // a field that can be unset (∞, auto, from the operating point) shows "" with that text as its placeholder
  const ut = unsetText(d);
  const rawOf = (p: Part) => (ut !== undefined && isUnsetRaw(p.p?.[d.key]) ? '' : p.p?.[d.key] ?? d.def);
  const raw = rawOf(part);
  // several parts of one type selected: the field edits all of them (one undo step) and says "mixed" where they differ
  const many = all && all.length > 1 ? all : null;
  const mixed = !!many && many.some(p => String(rawOf(p)) !== String(raw));
  const set = (value: unknown) => {
    if (!many) { setParam(part.id, d.key, value); return; }
    applyOps(many.map(p => ({ op: 'set', id: p.id, key: d.key, value })), 'user', { summary: `${d.label} of ${many.map(p => p.id).join(', ')}` });
  };
  if (d.options) {
    return (
      <div class="insp-field">
        <label class="insp-lab" for={`f-${d.key}`}>{d.label}</label>
        <select id={`f-${d.key}`} class="input" value={mixed ? '' : String(raw)} onChange={e => { const v = (e.currentTarget as HTMLSelectElement).value; if (v !== '') set(isFinite(Number(v)) ? Number(v) : v); }}>
          {mixed && <option value="">mixed</option>}
          {/* a value the list does not name (an LED's amber, a doubler) is shown as it is: the select fell back to the first entry */}
          {!mixed && !d.options.includes(String(raw)) && <option value={String(raw)}>{optionName(String(raw))}</option>}
          {d.options.map(o => <option key={o} value={o}>{yesNo(d.options!) ? (o === '0' ? 'No' : 'Yes') : optionName(o)}</option>)}
        </select>
        {d.note && <span class="insp-note">{d.note}</span>}
      </div>
    );
  }
  if ((d.text && ut === undefined) || (typeof raw === 'string' && raw !== '' && !isFinite(engineValue(raw, part.type, d.key)))) {
    // a ground's name: suggest the isolated domains in use and the next free one
    const doms = part.type === 'gnd' && d.key === 'net' ? groundNames() : null;
    return (
      <div class="insp-field">
        <label class="insp-lab" for={`f-${d.key}`}>{d.label}</label>
        <input id={`f-${d.key}`} class="input insp-in" value={mixed ? '' : String(raw)} placeholder={mixed ? 'mixed' : doms ? 'main ground' : undefined} list={doms ? 'f-gnd-names' : undefined}
          onKeyDown={e => { const t = e.currentTarget as HTMLInputElement; if (e.key === 'Enter') t.blur(); else if (e.key === 'Escape') { t.value = mixed ? '' : String(raw); t.blur(); } e.stopPropagation(); }}
          // the text is kept as typed (a trailing space is the gap before the next pin of a pin list) and trimmed when the field is left
          onChange={e => set((e.currentTarget as HTMLInputElement).value)}
          onBlur={e => { const v = (e.currentTarget as HTMLInputElement).value; if (v.trim() !== v) set(v.trim()); }} />
        {doms && <datalist id="f-gnd-names">{doms.map(n => <option key={n} value={n} />)}</datalist>}
        {d.note && <span class="insp-note">{d.note}</span>}
      </div>
    );
  }
  // (text from a file or an agent, "10k", is shown as the engine reads it: that is the value simulated)
  const v = typeof raw === 'number' ? raw : raw === '' ? NaN : engineValue(String(raw), part.type, d.key);
  const canSlide = isFinite(v) && !many;
  const check = (x: number) => paramRefusal(part, d.key, x);
  const slider = canSlide && sliderShown(part, d.key, !!d.main);
  // scrubbing the label: a live edit per step, one undo step per drag (several parts: one op for all of them)
  // (the key lives outside the render: every step re-renders the inspector, and a key kept in this closure was lost)
  // the part's default: what it is placed with (its variant's, else its type's value), else the engine's own; a field
  // that can be unset has none of its own (reset removes the key)
  const vp = CATALOG[part.type]?.variantParams?.[part.variant ?? ''] ?? {}, cp = CATALOG[part.type]?.params ?? {};
  const placed = [d.key, d.canon].map(k => (k ? vp[k] ?? cp[k] : undefined)).find(x => x !== undefined);
  const dflt: unknown = placed ?? (ut !== undefined ? undefined : d.def);
  // (a vendor model's values are that part's own: no reset to the generic part's, also not as one of several selected)
  const changedOf = (p: Part) => !p.p?.model && !(ut !== undefined && isUnsetRaw(p.p?.[d.key])) && differs(p.p?.[d.key], dflt);
  const changed = (many ?? [part]).some(changedOf);
  const dfltText = dflt === undefined ? (ut ?? '') : typeof dflt === 'number' ? (isFinite(dflt) ? engNum(dflt, d.unit ?? '', 4) : '∞') : String(dflt);
  const reset = () => applyOps((many ?? [part]).filter(changedOf).map(p => ({ op: 'set' as const, id: p.id, key: d.key, value: dflt })), 'user',
    { summary: `${d.label} of ${(many ?? [part]).map(p => p.id).join(', ')} back to the default${dfltText ? ` (${dfltText})` : ''}` });
  const scrub = many
    ? { onStart: () => { groupScrubKey = `scrub:group:${++scrubSeq}`; }, onLive: (x: number) => applyOps(many.map(p => ({ op: 'set' as const, id: p.id, key: d.key, value: x })), 'user', { merge: groupScrubKey, mergeAny: true, summary: `${d.label} of ${many.map(p => p.id).join(', ')}` }), onEnd: () => {} }
    : { onStart: () => liveStart(`${part.id}.${d.key}`), onLive: (x: number) => livePush(part.id, d.key, x), onEnd: () => liveEnd() };
  return (
    <div class={'insp-field' + (d.main ? ' main' : '')}>
      <div class="insp-lc">
        <ScrubLabel htmlFor={`f-${d.key}`} text={d.label} def={d} v={mixed ? NaN : v} check={check} {...scrub} />
        {canSlide && !d.main && <SliderToggle part={part} k={d.key} label={d.label} on={slider} />}
        {changed && <ResetBtn label={d.label} dflt={dfltText} onReset={reset} />}
      </div>
      <ParamInput id={`f-${d.key}`} label={d.label} def={d} value={mixed ? 'mixed' : raw === '' ? '' : isFinite(v) ? String(v) : '∞'} onChange={x => set(x)} onUnset={ut !== undefined ? () => set(undefined) : undefined} check={check} hint={dfltText} soft={softRange(part.type, d.key)} />
      {slider && <ParamSlider part={part} k={d.key} label={d.label} v={v} unit={d.unit} dmin={d.min} dmax={d.max} def={typeof (typical?.[d.key] ?? d.def) === 'number' ? Number(typical?.[d.key] ?? d.def) : undefined} />}
      {d.note && <span class="insp-note">{d.note}</span>}
    </div>
  );
}

/** Right-click > Properties: the inspector opens on the part's main field (Parameters unfolded); a part whose values
 *  live only in All parameters (an IC box, a 555) opens that dialog instead. */
function focusMain(id: string) {
  const part = doc.peek().parts.find(p => p.id === id);
  if (!part) return;
  const defs = paramDefs(part) ?? catalogDefs(part.type);
  if (defs.length === 0 && part.type !== 'gnd' && part.type !== 'vpwl' && advancedDefs(part).length > 0) { openModelDialog(part.id, 'advanced'); return; }
  if (sections.peek().params === false) sections.value = { ...sections.peek(), params: true };
  // after the shell's own focus (App.tsx focuses the first field one frame later)
  requestAnimationFrame(() => requestAnimationFrame(() => {
    const el = document.querySelector<HTMLElement>('.insp-fields .insp-field.main input, .insp-fields .insp-field.main select') ?? document.querySelector<HTMLElement>('.insp-fields input, .insp-fields select');
    el?.focus();
  }));
}

/** Isolated ground names in the circuit, then the next free ISOn (a new domain). */
function groundNames(): string[] {
  const used = [...new Set(doc.value.parts.filter(p => p.type === 'gnd').map(p => gndDomain(p.p)).filter(Boolean))];
  let k = 1;
  while (used.includes(`ISO${k}`)) k++;
  return [...used, `ISO${k}`];
}

/** Back to the generic part: the vendor model's name, file and pin map go (one undo step), its fitted values stay. */
function removeModel(part: Part) {
  const keys = ['model', 'lib', 'libSource', 'modelId', 'modelLine', 'pinmap', 'equiv', 'modelText'].filter(k => part.p?.[k] !== undefined);
  applyOps(keys.map(key => ({ op: 'set' as const, id: part.id, key, value: null })), 'user', { summary: `Removed the vendor model of ${part.id}` });
}

/** A potentiometer's two resistances at the wiper, as the engine uses them. */
function PotSplit({ part }: { part: Part }) {
  const { ra, rb } = potSplit(part);
  return (
    <div class="insp-read">
      <div class="stat"><div class="stat-lab">A to wiper</div><div class="stat-fig">{eng(ra, 'Ω')}</div></div>
      <div class="stat"><div class="stat-lab">Wiper to B</div><div class="stat-fig">{eng(rb, 'Ω')}</div></div>
    </div>
  );
}

/** Live V / I / P: its own component so only it re-renders at 10 Hz. */
function Readouts({ id }: { id: string }) {
  const r = readingOf(id);
  // a bypassed part has no live values: the simulation leaves it out (the Simulation row above says how)
  const by = bypassOf(doc.value.parts.find(p => p.id === id));
  if (by) return <div class="insp-read insp-read-byp" data-bypass-read><div class="stat"><div class="stat-lab">Live values</div><div class="stat-fig">Not simulated · bypassed ({by})</div></div></div>;
  return (
    <div class="insp-read">
      <div class="stat" title={r ? eng(r.v, 'V', 6) : undefined}><div class="stat-lab">Voltage</div><div class="stat-fig">{r ? eng(floored(r.v, 'V'), 'V') : '–'}</div></div>
      <div class="stat" title={r ? eng(r.i, 'A', 6) : undefined}><div class="stat-lab">Current</div><div class="stat-fig">{r ? eng(floored(r.i, 'A'), 'A') : '–'}</div></div>
      <div class="stat" title={r ? eng(r.p, 'W', 6) : undefined}><div class="stat-lab">Power</div><div class="stat-fig">{r ? eng(floored(r.p, 'W'), 'W') : '–'}</div></div>
    </div>
  );
}

export function Inspector() {
  const [tab, setTab] = useState<'params' | 'code'>('params');
  // right-click > Properties (a request made up to a second ago also counts: the inspector may mount because of it)
  useEffect(() => uiRequest.subscribe(r => { if (r && r.kind === 'edit' && r.id && Date.now() - r.t < 1000) focusMain(r.id); }), []);
  // a program stopped at a breakpoint or a step: its Code tab shows where (McuDebug.tsx)
  useEffect(() => codeTabRequest.subscribe(r => { if (r && Date.now() - r.t < 1000) setTab('code'); }), []);
  const sel = selection.value;
  const id = sel.find(i => doc.value.parts.some(p => p.id === i)) ?? sel[0];
  const part = id ? doc.value.parts.find(p => p.id === id) : undefined;
  if (!part && sel.length) return <OtherSelection ids={sel} />;
  if (!part) return <div class="empty">Select a part to edit it while the simulation runs.</div>;
  const who = docAuthor.value[part.id] ?? lastAuthor.value[part.id];
  const tl = tlineDefs(part);
  const defs = tl ?? paramDefs(part) ?? catalogDefs(part.type);
  const isCtrl = part.type === 'ctrl' || part.type === 'mcu'; // parts with a Code tab
  // every selected element is a part of this type: edit them together (plain parameter fields only)
  const selParts = sel.map(i => doc.value.parts.find(p => p.id === i)).filter((p): p is Part => !!p);
  const group = sel.length > 1 && selParts.length === sel.length && selParts.every(p => p.type === part.type && p.variant === part.variant)
    && !tl && part.type !== 'wireseg' && !PREVIEW_TYPES.has(part.type) && !isCtrl ? selParts : null;
  // ground, flags, labels and other parts with nothing to set: no model or parameter rows
  const bare = defs.length === 0 && Object.keys(part.p ?? {}).length === 0 && !Object.keys(CATALOG[part.type]?.params ?? {}).length;
  // an isolated ground's isolation belongs to its domain: shown and set for every symbol of it; the main ground has none
  const dom = part.type === 'gnd' ? gndDomain(part.p) : '';
  const domParts = dom ? doc.value.parts.filter(p => p.type === 'gnd' && gndDomain(p.p) === dom) : null;
  const shownDefs = (ds: ParamDef[]) => (part.type === 'gnd' && !dom ? ds.filter(d => d.key !== 'r_iso' && d.key !== 'c_iso') : ds);
  const model = typeof part.p?.model === 'string' && part.p.model ? part.p.model as string : '';
  const dsm = model ? mismatchOfPart(part) : undefined;
  void ensureChecks();
  const dsc = model ? checkOfPart(part) : undefined;
  const edited = !!model && typeof part.p?.modelText === 'string' && part.p.modelText.trim() !== '';
  const typeName = TYPE_NAME[part.type] ?? CATALOG[part.type]?.name ?? part.type;
  const nAll = advancedDefs(part).length;
  // keyed by part: a field being typed in belongs to its part, never to the next one selected (an AI select, a reload)
  return (
    <div class="insp" key={group ? sel.join(' ') : part.id}>
      <div class="insp-head">
        <span class="insp-icon"><Sym name={part.type === 'gnd' && gndDomain(part.p) ? 'gndIso' : TYPE_SYM[part.type] ?? 'reg'} w={30} h={22} /></span>
        <div class="insp-t">
          <div class="insp-title"><span class="insp-id" title={group ? group.map(p => p.id).join(', ') : part.id}>{group ? `${group.length} × ${typeName}` : part.id}</span>{!group && who && who.startsWith('ai:') && <span class="ai-badge" title={`Last edited by ${who.slice(3)}`}>AI · {who.slice(3)}</span>}</div>
          <div class="insp-type">{part.type === 'gnd' ? (gndDomain(part.p) ? `Isolated ground · ${gndDomain(part.p)}` : 'Main ground') : <>{typeName}{part.variant && part.type !== 'xfmr_wdg' ? ` · ${part.variant}` : ''}</>}</div>
          {!group && model && <div class="insp-mtag" title={`Model: ${model}`}>{model}</div>}
          {!group && edited && <span class="dsm edited" data-edited-mark title="This part runs an edited copy of the vendor model, kept in the circuit. Simulate uses the copy. The vendor file is untouched.">edited copy</span>}
          {!group && dsm && <span class="dsm" data-ds-mark title={mismatchSentence(dsm)}>{MARK_TEXT}</span>}
          {!group && (dsc ? <CheckMark c={dsc} /> : model && isUnverifiedPart(part) && <UnverifiedMark />)}
          {!group && model && <GenericForPart part={part} />}
        </div>
      </div>
      {group ? <div class="insp-note multi">Editing {group.map(p => p.id).join(', ')} together. A value set here goes to all of them.</div>
        : selection.value.length > 1 && <div class="insp-note multi">{selection.value.length} parts selected, showing {part.id}.</div>}
      <BypassToggle part={part} />
      {/* the main ground is 0 V by definition: no readouts and nothing to add to a scope */}
      {!group && !(part.type === 'gnd' && !dom) && <Readouts id={part.id} />}
      {part.type === 'pot' && <PotSplit part={part} />}
      {isCtrl && (
        <div class="insp-tabs" role="tablist">
          <button role="tab" aria-selected={tab === 'params'} class={tab === 'params' ? 'on' : ''} onClick={() => setTab('params')}>Parameters</button>
          <button role="tab" aria-selected={tab === 'code'} class={tab === 'code' ? 'on' : ''} onClick={() => setTab('code')}>Code</button>
        </div>
      )}
      {isCtrl && tab === 'code' ? <CodeTab part={part} /> : bare ? null : <>
        <Section id="params" title={group ? `Parameters · all ${group.length}` : 'Parameters'}>
          <div class="insp-fields">
            {isSourceType(part.type) && (
              <div class="insp-field wide">
                <label class="insp-lab" for="f-srctype">Source type</label>
                <select id="f-srctype" class="input" value={part.type} onChange={e => setParam(part.id, 'type', (e.currentTarget as HTMLSelectElement).value)}>
                  {SOURCE_TYPES.map(s => <option key={s.type} value={s.type}>{s.label}</option>)}
                </select>
              </div>
            )}
            <TlineGeo part={part} />
            {(part.type === 'fuse' || part.type === 'pptc') && !group && <FuseBox part={part} />}
            {part.type === 'xfmr_wdg' && !group && <XfmrEditor part={part} />}
            {part.type === 'wireseg' ? <WireFields part={part} /> : PREVIEW_TYPES.has(part.type) ? <SourceFields part={part} /> : groupFields(shownDefs(tl ?? basicDefs(part.type, part.variant, defs)), d => groupOfKey(part.type, part.variant, d.canon ?? d.key, d.group)).map(g => [
              g.group ? <SubHead key={'h:' + g.group} title={g.group} /> : null,
              ...g.items.map(d => d.curve ? (group ? null : <CurveEditor key={d.key} part={part} keyName={d.key} spec={d.curve} />) : <Field key={d.key} part={part} d={d} all={group ?? (domParts && d.key !== 'net' ? domParts : undefined)} />)])}
            <TlineExtra part={part} />
            {part.type === 'xfmr_wdg' && !group && <XfmrCalc part={part} />}
            {part.type === 'cmc' && !group && <CmcCurves part={part} />}
            {kindOf(part) && <PartRating parts={group ?? [part]} />}
            {BLOCK_TABLE_TYPES.has(part.type) && !group && <BlockTable part={part} />}
            {defs.length === 0 && !BLOCK_TABLE_TYPES.has(part.type) && <div class="insp-note">No editable parameters here.{nAll ? ' The part’s values are in All parameters.' : ''}</div>}
          </div>
        </Section>
        {!group && part.type !== 'gnd' && (
          <Section id="model" title="Model" aside={model ? 'vendor' : 'generic'}>
            <div class="insp-model">
              <span class="mname" title={model || 'No vendor model: the part runs on the parameters above'}>{model || <>Generic <span class="muted">· no vendor model</span></>}</span>
              <button class="insp-btn sm" onClick={() => openModelDialog(part.id, 'library')}>Assign model…</button>
            </div>
            {dsm && <DatasheetNote rec={dsm} />}
            {model && <CheckPanel c={dsc} quiet />}
            <GateCapsHint part={part} />
            <div class="insp-more">
              {/* a resistor's "quick model" only restates its value */}
              {quickKindOf(part) && <button class="linkbtn" onClick={() => openModelDialog(part.id, 'quick')}>Quick model from datasheet</button>}
              <button class="linkbtn" onClick={() => openModelDialog(part.id, 'advanced')}>{`All ${nAll} parameter${nAll === 1 ? '' : 's'}`}</button>
              {hasVendorModel(part) && <button class="linkbtn" data-edit-copy title={edited ? 'The edited copy of the model text' : "Copy the vendor's model text into this circuit and change values in it. The vendor file is untouched"} onClick={() => openModelDialog(part.id, 'text')}>{edited ? 'Model text…' : 'Edit a copy of this model…'}</button>}
              {model && <button class="linkbtn" title="Back to the generic part: Simulate no longer loads the vendor model. The values stay" onClick={() => removeModel(part)}>Remove model</button>}
            </div>
          </Section>
        )}
        {!group && !['gnd', 'wireseg', 'label'].includes(part.type) && (
          <Section id="symbol" title="Symbol" aside={typeof (part as any).symbol === 'string' ? 'own' : 'built-in'}>
            <div class="insp-model">
              <span class="mname" title="Where the pins sit. Move pins opens the symbol editor: drag the pins to new grid points and Save.">{typeof (part as any).symbol === 'string' ? <>{String((part as any).symbol)} <span class="muted">· own symbol</span></> : <>Built-in <span class="muted">· drag pins in the editor</span></>}</span>
              <button class="insp-btn sm" data-move-pins onClick={() => { void editPartSymbol(part.id); }}>Move pins…</button>
            </div>
            {typeof (part as any).symbol === 'string' && <div class="insp-more"><button class="linkbtn" onClick={() => resetPartSymbol(part.id)}>Use the built-in symbol</button></div>}
          </Section>
        )}
        {!group && model && part.type !== 'gnd' && (
          <Section id="figures" title="Key figures" aside="vendor model">
            <PartKeyFigures part={part} />
          </Section>
        )}
      </>}
      {!group && <LiveValues part={part} />}
      <div class="insp-actions">
        {!bare && !group && !(part.type === 'gnd' && !dom) && <button class="insp-btn" onClick={() => addToScope(part.id, editor.addProbe(part.id))}>Add to scope</button>}
        <button class="insp-btn ghost" onClick={() => editor.deleteSelection()}>Delete <kbd>Del</kbd></button>
      </div>
    </div>
  );
}

/** What a probe measures (voltage, current or both), what its tag reads and what goes to the scope. */
function ProbeQuantity({ probe }: { probe: BscProbe }) {
  const d = doc.value, have = quantityOf(d.probes, probe), offer = (topology.value, offerFor(d, probe, netOfPt));
  const tag = !probe.value ? 'name' : probe.tagShow === 'v' || probe.tagShow === 'i' ? probe.tagShow : 'vi';
  const seg = (name: string, label: string, cur: string, opts: [string, string, string, boolean?][], on: (v: any) => void) => (
    <div class="insp-check insp-side">
      <span class="sp-seg" role="group" aria-label={name}>
        <span class="sp-seg-l">{label}</span>
        {opts.map(([v, t, tip, off]) => <button key={v} aria-pressed={cur === v} title={tip} aria-label={`${name}: ${t}`} class={off ? 'dim' : ''} onClick={() => on(v)}>{t}</button>)}
      </span>
    </div>
  );
  // a part's physical quantity: only what its tag shows (the name, or the name and the live value)
  if (probe.kind === 'q') return seg('Probe tag shows', 'Tag', tag === 'name' ? 'name' : 'vi', [['name', 'Name', 'Name only'], ['vi', 'Value', 'Name and live value']], t => setProbeTag(probe, t));
  return (
    <>
      {seg('Probe measures', 'Measures', have, [['v', 'Voltage', 'Voltage at the probe point'], ['i', 'Current', offer.i ? 'Current through the part (into its first pin)' : offer.why, !offer.i], ['vi', 'Both', offer.i ? 'Voltage and current, two traces' : offer.why, !offer.i]], q => { setProbeQuantity(probe, q); })}
      {!offer.i && have === 'v' && <div class="insp-note">{offer.why}</div>}
      {seg('Probe tag shows', 'Tag', tag, [['name', 'Name', 'Name only'], ['v', 'V', 'Voltage'], ['i', 'I', 'Current'], ['vi', 'V + I', 'Voltage and current']].filter(([v]) => have === 'vi' || v === 'name' || v === 'vi' || v === (have === 'v' ? 'v' : 'i')).map(([v, t, tip]) => [v, v === 'vi' && have !== 'vi' ? 'Value' : t, tip] as [string, string, string]), t => setProbeTag(probe, t))}
      {have === 'vi' && seg('Probe on the scope', 'Scope', scopeChoice(d.probes, probe), [['v', 'V', 'Only the voltage trace'], ['i', 'I', 'Only the current trace'], ['vi', 'V + I', 'Both traces']], q => setProbeScope(probe, q))}
    </>
  );
}

/** Wires, net labels and probes: what they are and the live voltage there. */
function OtherSelection({ ids }: { ids: string[] }) {
  const first = ids[0];
  let pt: [number, number] | undefined, title = describeIds(ids), kind = 'Selection';
  const w = parseWireId(first);
  if (w) { pt = [w[0], w[1]]; kind = 'Wire'; }
  else if (first.startsWith('pw:')) { const m = /@(-?\d+),(-?\d+)$/.exec(first); if (m) pt = [+m[1], +m[2]]; kind = 'Power flag'; }
  else if (first.startsWith('l:')) { const m = /@(-?\d+),(-?\d+)$/.exec(first); if (m) pt = [+m[1], +m[2]]; kind = 'Net label'; }
  const probe = first.startsWith('p:') ? doc.value.probes.find(p => 'p:' + p.label === first) : undefined;
  if (probe) { pt = probe.at; kind = 'Probe'; }
  const module = first.startsWith('sh:') && ids.length === 1 ? (doc.value.sheets || []).find(s => 'sh:' + s.id === first) : undefined;
  if (module) kind = 'Module';
  const netLabel = first.startsWith('l:') ? doc.value.labels.find(l => `l:${l.name}@${l.at[0]},${l.at[1]}` === first) : undefined;
  // a probe reads what its tag and the scope show: V(at), V(at) − V(ref) or the current into its part
  const f = readoutFrame.value;
  const v = probe ? (f ? probeValue(probe, f, doc.value) : NaN) : pt ? pointV(pt, f) : NaN;
  const qPart = probe?.kind === 'q' ? doc.value.parts.find(q => q.id === probe.part) : undefined;
  const unit = probe ? probeUnit(probe, doc.value) : 'V', what = probe?.kind === 'i' ? 'Current' : probe?.kind === 'q' ? (readoutLabel(qPart?.type ?? '', probe.q ?? '')?.label ?? String(probe.q)) : probe?.kind === 'vd' ? 'Difference' : 'Voltage';
  // one power flag is keyed by its point: its voltage slider renames "+5V" to "+5.1V" while it is dragged, and a new key
  // per name remounted the panel and ended the drag after the first step
  const key = ids.length === 1 && first.startsWith('pw:') ? 'pw@' + first.slice(first.lastIndexOf('@') + 1) : ids.join(' ');
  return (
    <div class="insp" key={key}>
      <div class="insp-head"><div class="insp-t"><div class="insp-title">{kind}</div><div class="insp-type">{title}</div></div></div>
      {module ? (
        <div class="insp-read">
          <div class="stat"><div class="stat-lab">Pins</div><div class="stat-fig">{(module.pins || []).length}</div></div>
          <div class="stat"><div class="stat-lab">Inputs</div><div class="stat-fig">{(module.pins || []).filter(p => p.dir === 'in').length}</div></div>
          <div class="stat"><div class="stat-lab">Outputs</div><div class="stat-fig">{(module.pins || []).filter(p => p.dir === 'out').length}</div></div>
        </div>
      ) : (
      <div class="insp-read">
        <div class="stat" title={isFinite(v) ? eng(v, unit, 6) : undefined}><div class="stat-lab">{what}</div><div class="stat-fig">{probe && probeBypass(probe, doc.value) ? 'bypassed' : isFinite(v) ? (probe?.kind === 'q' ? eng(v, unit) : eng(floored(v, unit), unit)) : '–'}</div></div>
        <div class="stat"><div class="stat-lab">Items</div><div class="stat-fig">{ids.length}</div></div>
        <div class="stat"><div class="stat-lab">Grid point</div><div class="stat-fig">{pt ? `${pt[0]}, ${pt[1]}` : '–'}</div></div>
      </div>
      )}
      {first.startsWith('pw:') && ids.length === 1 && <PowerFlagFields id={first} />}
      {module && (
        <div class="insp-note">
          <b>{module.name}</b> · {(module.pins || []).length} pin{(module.pins || []).length === 1 ? '' : 's'}: {(module.pins || []).filter(p => p.dir === 'in').length} in, {(module.pins || []).filter(p => p.dir === 'out').length} out.
          Wire it like a part: from a pin, or with matching net labels.
        </div>
      )}
      {module && (
        <div class="insp-actions">
          <button class="insp-btn" onClick={() => showModulePins(module.id)}>Module pins…</button>
          <button class="insp-btn ghost" onClick={() => { showModulePins(module.id); const t = moduleTarget.peek(); if (t) showToast(watchModule(t), 5000); }}>Put its inputs and outputs on a scope</button>
          <button class="insp-btn ghost" onClick={() => editSubcircuit(first)}>Open inside <kbd>Dbl-click</kbd></button>
        </div>
      )}
      {probe && (
        <label class="insp-check">
          <input type="checkbox" checked={probe.value === true}
            onChange={e => applyOps({ op: 'set', id: first, key: 'value', value: (e.currentTarget as HTMLInputElement).checked || undefined } as any, 'user', { summary: `${probe.label}: value ${(e.currentTarget as HTMLInputElement).checked ? 'shown' : 'hidden'} on the schematic` })} />
          Show value on the schematic
        </label>
      )}
      {probe && <ProbeNameField probe={probe} />}
      {probe && <ProbeQuantity probe={probe} />}
      {netLabel && (
        <label class="insp-check">
          <input type="checkbox" checked={netLabel.value === true}
            onChange={e => applyOps({ op: 'set', id: first, key: 'value', value: (e.currentTarget as HTMLInputElement).checked || undefined } as any, 'user', { summary: `${netLabel.name}: voltage ${(e.currentTarget as HTMLInputElement).checked ? 'shown' : 'hidden'}` })} />
          Show voltage on the schematic
        </label>
      )}
      {netLabel && (
        <div class="insp-check insp-side">
          <span class="sp-seg" role="group" aria-label="Side the label points to">
            <span class="sp-seg-l">Points</span>
            {([['l', '←', 'left'], ['u', '↑', 'up'], ['d', '↓', 'down'], ['r', '→', 'right']] as const).map(([d, a, w]) => (
              <button key={d} aria-pressed={labelSide(first) === d} aria-label={w} title={`Flag points ${w} (R turns it)`} onClick={() => applyOps({ op: 'set', id: first, key: 'dir', value: d } as any, 'user', { summary: `${netLabel.name}: points ${w}` })}>{a}</button>
            ))}
          </span>
        </div>
      )}
      <div class="insp-actions"><button class="insp-btn ghost" onClick={() => editor.deleteSelection()}>Delete <kbd>Del</kbd></button></div>
    </div>
  );
}
