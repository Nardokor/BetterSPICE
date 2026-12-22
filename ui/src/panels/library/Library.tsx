// Left library: search, vendor / dialect chips, taxonomy tree (families -> sub-groups, each an outlined block with its
// symbol tiles and the vendor models of that group), flat virtualized results for search, and "Show all": one group's
// models with a search of their own, maker pills and verified models first.
import './library.css';
import { Resizer } from '@/shell/Resizer';
import { signal, computed, effect } from '@preact/signals';
import { useEffect, useLayoutEffect, useRef } from 'preact/hooks';
import { showToast, rememberPref, showPane } from '@/state/ui';
import { Icon } from '@/shell/icons';
import { getCommand, commandsVersion, runCommand } from '@/shell/commands';
import { PartSym } from './symbols';
import { ModelHoverCard } from './KeyFiguresView';
import { mismatchOfModel, mismatchSentence, MARK_TEXT } from './datasheetMismatch';
import { CheckMark, CorrectedMark, UnverifiedFor } from './DatasheetCheck';
import { GenericFor } from './GenericTag';
import { checkOfModel, ensureChecks } from './dsCheckStore';
import { chips, CHIPS, toggleChip, filterModels, loadCatalog, ensureKinds, ensureAll, totalModels, catalogLoading, catalogErrors, whenIdle, statusText, replacedText, pspiceBadge, models, passesChips, makerName, squash, foldSearch, type Model } from './catalog';
import { pspiceAvailable } from '@/agent/desktop-shell';
import { families, loadTaxonomy, partInfo, tilesOf, LEVEL_LABEL, type Family, type Subcategory, type TaxPart, type Tile } from './taxonomy';
import { groupKey, groupKinds, groupModels, groupCount, familyCount, makersOf, tierOf, unloadedShared, isBigKind, askKinds, askedKinds } from './groups';
import { VirtualList } from './VirtualList';
import { examples, openExample, type ExampleEntry } from '@/panels/examples/data';
import { MyPartsBody, placeLibraryItem } from './MyParts';
import { placeModel, placementOf, placementTarget, pickPending, pickKey } from '@/panels/model/ModelDialog';
import { placeItem, recentItems, valueItem, itemLabel, DRAG_MIME, type PlaceItem } from './place';
import { onEngineCaps, probeSimulates } from '@/engine/wasm';
import { placePartPins, CATALOG } from '@/editor/symbols/index';
import { defaultVariant } from '@/editor/symbols/catalog';
import { tool, startPower } from '@/state/circuit';
import { IS_WEB_APP } from '@/web/mode';
import { newPartInWizard } from '@/panels/wizard/open';
import { userParts, userPartSvg, type UserPart } from '@/editor/userlib';
import { MyModelsBody, UserModelRow } from '@/web/UserModelsUi';
import { userEntries, searchEntries, userFiles, type ModelEntry } from '@/web/userModels';
import { placeEntry } from '@/web/userModelCards';
import { viewCss } from '@/shell/uiZoom';

const query = signal('');
/** Show the library with this search typed in (the calculators' "Find …" buttons: "op-amp 10 MHz", "100 Ω 0603"). */
export function searchLibrary(q: string) { showPane('lib'); query.value = q; }
// QA hooks (tools/qa/library-place.mjs, library-perf.mjs): placement and search over the real catalog
if (typeof location !== 'undefined' && new URLSearchParams(location.search).has('e2e'))
  (window as unknown as { __bsLib: unknown }).__bsLib = { placementOf, placementTarget, statusText, filterModels, models, ensureAll, loadCatalog, chips, query, mismatchOfModel };
/** Engine capability list (type -> variants with physics); null until the WASM engine loaded. */
const caps = signal<Record<string, string[]> | null>(null);
onEngineCaps(c => { caps.value = c; });
function symbolOnly(p: TaxPart): boolean {
  if (!caps.value || TOOL_ITEMS[p.type]) return false;
  let pins: [number, number][];
  try { pins = placePartPins({ type: p.type, variant: p.variant }, [0, 0]); } catch { return false; }
  return probeSimulates(p.type, p.variant, pins, { ...(CATALOG[p.type]?.params || {}) }) === false;
}
// open families, remembered per viewer; a first run opens the everyday ones (Passives, Sources)
const CATS_KEY = 'bs.libOpen';
function savedCats(): string[] { try { const v = JSON.parse(localStorage.getItem(CATS_KEY) || 'null'); return Array.isArray(v) ? v.map(String) : ['passives', 'sources']; } catch { return ['passives', 'sources']; } }
export const openCats = signal<Set<string>>(new Set(savedCats()));
effect(() => { const v = JSON.stringify([...openCats.value]); try { localStorage.setItem(CATS_KEY, v); } catch { /* session only */ } });
export function openAllCategories() { openCats.value = new Set(families.value.map(f => f.id)); }
/** What the editor is placing right now, as a tile's key: a tile is highlighted only while its part is being placed. */
const placingKey = computed(() => {
  const t = tool.value;
  return t.kind === 'place' ? (t.label ? '' : `${t.type}|${t.variant ?? ''}`) : t.kind === 'probe' || t.kind === 'label' ? `${t.kind}|` : '';
});
const tileKey = (p: TaxPart) => `${p.type}|${p.variant ?? defaultVariant(p.type) ?? ''}`;
/** "Show all": the models of one group (`group`, a groups.ts key), or of a set of catalog kinds (a list saved before) */
const showAll = signal<{ label: string; kinds: string[]; group?: string } | null>(null);
rememberPref('libShowAll', showAll, v => v === null || (typeof v === 'object' && Array.isArray((v as { kinds?: unknown }).kinds)));
/** scroll position of the tree, restored when it is shown again (search, Show all, a restart) */
const TREE_SCROLL = 'bs.libScroll';

/** Schematic-only items start their tool (same as the P / N hotkeys) instead of placing a part. */
const TOOL_ITEMS: Record<string, string> = { probe: 'tool.probe', label: 'tool.label', power: 'tool.power' };
/** The power flag tiles: the name the flag starts with and its voltage (none: only a net name, as Shift+G). */
export const POWER_TILES: Record<string, { net: string; v?: number }> = {
  name: { net: 'VCC' }, v5: { net: '+5V', v: 5 }, v3v3: { net: '+3.3V', v: 3.3 }, v12: { net: '+12V', v: 12 }, vm12: { net: '-12V', v: -12 }, vm5: { net: '-5V', v: -5 },
};
/** Words a part is also found by in the library search (the tile's own name and its group's are searched too). */
const SEARCH_WORDS: Record<string, string> = {
  power: 'power rail supply voltage source vcc vdd vss vee 5v 3.3v 12v flag',
  gnd: 'ground gnd 0v reference return common',
  vdc: 'voltage source supply dc battery',
};
function placePart(p: TaxPart) {
  if (p.type === 'power') { const t = POWER_TILES[p.variant ?? 'name'] ?? POWER_TILES.name; startPower(t.net, 'bar', t.v); return; }
  const cmd = TOOL_ITEMS[p.type];
  if (cmd) { runCommand(cmd); return; }
  void placeItem(partItem(p));
}
const partItem = (p: TaxPart): PlaceItem => ({ k: 'part', type: p.type, variant: p.variant, label: partInfo(p).label });
const modelItem = (m: Model): PlaceItem | null => (m.id ? { k: 'model', id: m.id, mpn: m.mpn, kind: m.kind } : null);
/** drag a tile or row onto the canvas: it is placed where it is dropped (CanvasSlot) */
const dragFrom = (it: PlaceItem | null) => it ? { draggable: true, onDragStart: (e: DragEvent) => { e.dataTransfer?.setData(DRAG_MIME, JSON.stringify(it)); if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'; } } : {};
const placeModelRow = (m: Model) => { const it = modelItem(m); if (it) void placeItem(it); else void placeModel(m); };
// the part gets what Assign model would give it (library file for Simulate, fitted values, pin map), not just a name
// one formatter: toLocaleString builds a new one per call (~10 ms of the library's first render at startup)
const COUNT_FMT = new Intl.NumberFormat('en-US');
const fmtCount = (n: number) => COUNT_FMT.format(n);

/** Active hotkey of a part type (from the command registry), so the tree only shows keys that really work. */
function activeKey(type: string): string | undefined {
  commandsVersion.value;
  const id = { res: 'place.res', cap: 'place.cap', ind: 'place.ind', diode: 'place.diode', led: 'place.led', npn: 'place.npn', pnp: 'place.pnp', nmos: 'place.nmos', pmos: 'place.pmos',
    njf: 'place.njf', opamp: 'place.opamp', subckt: 'place.subckt', reg: 'place.reg', relay: 'place.relay', switch: 'place.switch', vdc: 'place.vdc', vsin: 'place.vsin',
    vpulse: 'place.vpulse', idc: 'place.idc', gnd: 'tool.gnd', probe: 'tool.probe', label: 'tool.label' }[type];
  return id ? getCommand(id)?.hotkey?.split(' / ')[0] : undefined;
}

/** One placeable part on a tile, or a pill of a merged tile: its title, classes and handlers. */
function partProps(p: TaxPart, label: string) {
  const info = partInfo(p);
  const tool = !!TOOL_ITEMS[p.type];
  const so = info.known && symbolOnly(p);
  const title = so ? `${label}: symbol only. The engine has no simulation model for it yet. It is drawn and exported but left out of the live simulation.`
    : tool ? (p.type === 'probe' ? `${label}: starts the probe tool (P). Click a net for its voltage or a two-pin part for its current.` : p.type === 'power' ? (p.variant && p.variant !== 'name' ? `${label}: a power flag that is a voltage source to the main ground. Click to place, then type a name.` : 'Power flag (Shift+G): names a net. Give it a voltage in the Inspector to make it a source.') : 'Starts the net label tool (N)')
    : info.known ? `Place ${label}` : `${label}: planned, not in the editor yet`;
  return { info, so, title, cls: (info.known || tool ? '' : ' planned') + (so ? ' symonly' : ''), handlers: { onClick: () => placePart(p), ...(tool ? {} : dragFrom(partItem(p))) } };
}

function VariantGrid({ tiles }: { tiles: Tile[] }) {
  const placing = placingKey.value;
  return (
    <div class="variants">
      {tiles.map((t, i) => {
        const p = t.p;
        const label = t.label ?? partInfo(p).label;
        const pp = partProps(p, label);
        const on = tileKey(p) === placing || !!t.alts?.some(a => tileKey(a.p) === placing);
        const tile = (
          <button key={p.type + (p.variant ?? '') + i} class={'var' + (on ? ' on' : '') + pp.cls} title={pp.title} {...pp.handlers}>
            <PartSym type={p.type} variant={p.variant} fallback={pp.info.sym} /><span>{label}</span>{pp.so && <em class="so">symbol only</em>}
          </button>
        );
        if (!t.alts) return tile;
        // a merged tile: the part, and its named variants as pills that place (or drag) each one
        return (
          <div key={'m' + p.type + i} class={'var-m' + (on ? ' on' : '')} role="group" aria-label={`${label} and its variants`}>
            {tile}
            <span class="alts">{t.alts.map(a => {
              const ap = partProps(a.p, `${label}, ${a.label}`);
              return <button key={a.label} class={'alt' + (tileKey(a.p) === placing ? ' on' : '') + ap.cls} title={ap.title} {...ap.handlers}>{a.label}</button>;
            })}</span>
          </div>
        );
      })}
    </div>
  );
}

function EmptyModels({ r }: { r: Extract<Row, { k: 'z' }> }) {
  const set = (t: string) => { query.value = t; };
  return (
    <div class="lib-empty" role="status">
      <b>No model matches “{r.q}”{r.filtered ? ` with the ${chips.value.join(' + ')} filter${chips.value.length > 1 ? 's' : ''}` : ''}.</b>
      {r.filtered && r.withoutFilters > 0 && <span>{r.withoutFilters.toLocaleString('en-US')} match without filters{r.near.length ? `: ${r.near.join(', ')}` : ''}. <button class="more" onClick={() => toggleChip('All')}>Clear filters</button></span>}
      {r.shorter && <span>Nearest search with results: <button class="more" onClick={() => set(r.shorter!)}>{r.shorter}</button></span>}
      {!r.withoutFilters && !r.shorter && <span>Nothing close either. Check the part number, search by function ("ldo 3.3", "opamp rail") or by maker, or build a Quick model from datasheet values (Assign model &gt; Quick model).</span>}
      {IS_WEB_APP && <span data-web-vendor-note>The web app lists only the open-licensed part of the model library: the makers' own models (TI, Murata, Infineon and others) are not included. Make the part from its datasheet or from the model file you have with the Part Wizard, or use the desktop app, which has the full library. <button class="more" data-web-wizard onClick={() => newPartInWizard()}>Open the Part Wizard</button></span>}
      <button class="more" onClick={() => set('')}>Clear search</button>
    </div>
  );
}

/** Part numbers whose other models are listed (search results). */
const expanded = signal<Set<string>>(new Set());
function toggleMore(mpn: string) { const s = new Set(expanded.peek()); const k = mpn.toLowerCase(); s.has(k) ? s.delete(k) : s.add(k); expanded.value = s; }

/** The model whose key figures card is up, and where. The pointer rests 450 ms on a row before the card opens. */
const hoverCard = signal<{ m: Model; x: number; y: number } | null>(null);
let hoverTimer: ReturnType<typeof setTimeout> | undefined;
const hoverOn = (m: Model, el: HTMLElement) => {
  clearTimeout(hoverTimer);
  if (!m.id || m.dialect === 'BSPART') return;
  hoverTimer = setTimeout(() => { const r = el.getBoundingClientRect(); hoverCard.value = { m, x: r.right + 8, y: r.top - 4 }; }, 450);
};
const hoverOff = () => { clearTimeout(hoverTimer); if (hoverCard.peek()) hoverCard.value = null; };

function ModelRow({ m, hl, more }: { m: Model; hl?: boolean; more?: number }) {
  const st = statusText(m);
  const bad = !!m.issue || m.status === 'bad' || m.status === 'enc';
  const rep = replacedText(m);
  const ds = mismatchOfModel(m);
  const dsc = checkOfModel(m);
  // the row clicked while its model is read: an honest "reading" line until the part is on the pointer
  const busy = pickPending.value === pickKey(m);
  return (
    <button class={'mrow' + (m.issue ? ' issue' : '') + (hl ? ' hl' : '') + (busy ? ' busy' : '')} aria-busy={busy || undefined} title={`Place ${rep ? m.replacedBy!.mpn : m.mpn}${bad ? `. ${st}` : ''}${ds ? `. ${mismatchSentence(ds)}` : ''}`} onClick={() => { hoverOff(); placeModelRow(m); }} onMouseEnter={e => hoverOn(m, e.currentTarget as HTMLElement)} onMouseLeave={hoverOff} {...dragFrom(modelItem(m))}>
      <b>{m.mpn}{ds && <span class="dsm" data-ds-mark>{MARK_TEXT}</span>}{dsc ? <CheckMark c={dsc} /> : <UnverifiedFor m={m} />}<CorrectedMark m={m} /><GenericFor m={m} /></b><span class="d">{busy ? <span class="mrow-busy" role="status">Reading the model…</span> : rep ? <>{m.origin ? m.origin + ' · ' : ''}{rep}</> : m.issue ? m.issue : <>{m.desc}{m.mfr ? ' · ' + m.mfr : ''}{m.origin ? ' · ' + m.origin : ''}</>}</span>
      {m.pspice && !m.issue ? <em class={'tag psp' + (pspiceAvailable() === true ? '' : ' off')} title={st}>{pspiceBadge()}</em> : <em class="tag">{m.dialect}</em>}<i class={'st ' + (m.issue ? 'bad' : m.status)} title={st} aria-label={st} />
      {more ? <span class="more mrow-more" role="button" tabIndex={0} title={`Show the other ${more} model${more > 1 ? 's' : ''} named ${m.mpn}`}
        onClick={e => { e.stopPropagation(); toggleMore(m.mpn); }} onKeyDown={e => { if (e.key === 'Enter') { e.stopPropagation(); e.preventDefault(); toggleMore(m.mpn); } }}>{expanded.value.has(m.mpn.toLowerCase()) ? '− fewer' : `+${more} other model${more > 1 ? 's' : ''}`}</span> : null}
    </button>
  );
}

/** Fidelity of a group: badged only when it is not exact (every group carried a green "Exact" badge). */
const LEVEL_TIP = 'How closely the live view models this group. Unmarked: exact (the device equations). Behavioural: a model of the function, not the transistors. Pass-through: drawn and exported, simplified in the live view. Placeholder: drawn only.';
/** "Op-amps" -> "op-amps", "Linear regulators (LDO)" -> "linear regulators (LDO)", "DC/DC converters" stays */
const inText = (l: string) => /^[A-Z][a-z]/.test(l) ? l[0].toLowerCase() + l.slice(1) : l;
const plural = (n: number, one: string) => `${fmtCount(n)} ${one}${n === 1 ? '' : 's'}`;

function SubBody({ fam, sub }: { fam: Family; sub: Subcategory }) {
  const kinds = groupKinds(fam, sub);
  const g = groupKey(fam, sub);
  const tiles = tilesOf(sub);
  const placing = placingKey.value;
  const v = sub.parts.find(p => tileKey(p) === placing);
  const act = chips.value;
  const all = kinds.length ? groupModels(g) : [];
  const filtered = act.includes('All') ? all : all.filter(m => passesChips(m, act));
  const byType = v ? filtered.filter(m => m.type === v.type && (!v.variant || !m.variant || m.variant === v.variant)) : filtered;
  const list = byType.length ? byType : filtered;
  // with every source shown, the catalog's count (known before the models load); with a filter, what passes it
  const total = act.includes('All') ? groupCount(fam, sub) : filtered.length;
  // kinds this group shares with others count once loaded; the big "other" kind loads when asked for (Load, below)
  const missing = unloadedShared(fam, sub);
  const asked = askedKinds.value;
  const waiting = missing.some(k => isBigKind(k) && !asked.has(k));
  const pending = missing.length > 0 || (total > 0 && !all.length);
  const key = sub.parts[0] ? activeKey(sub.parts[0].type) : undefined;
  const hasModels = kinds.length > 0 && (total > 0 || missing.length > 0);
  return (
    <section class="subc" aria-label={sub.label}>
      <h5>
        <span>{sub.label}</span>{key && <kbd>{key}</kbd>}{sub.level !== 'exact' && <em class={'lvl ' + sub.level} title={LEVEL_TIP}>{LEVEL_LABEL[sub.level] ?? sub.level}</em>}
        <small class="sn">{plural(tiles.length, 'symbol')}{total > 0 && !missing.length ? ` · ${plural(total, 'model')}` : hasModels ? ' · vendor models' : ''}</small>
      </h5>
      {tiles.length > 0 && <><div class="zone">Symbols</div><VariantGrid tiles={tiles} /></>}
      {hasModels && <>
        <div class="zone">Models</div>
        {list.slice(0, 3).map((m, i) => <ModelRow key={m.mpn + '|' + m.dialect + '|' + i} m={m} />)}
        {waiting ? <button class="more sall" title="Loads the catalog's capacitors, inductors, beads and other vendor subcircuits (about 95,000 models) once" onClick={() => { void askKinds(kinds); }}>Load the vendor models of this group</button>
          : !list.length && <div class="znote">{pending ? 'Loading the models of this group' : 'No model of this group passes the filters'}</div>}
        {total > 0 && !missing.length && <button class="more sall" onClick={() => { showAll.value = { label: sub.label, kinds, group: g }; }}>Show all <b>{fmtCount(total)}</b> {total === 1 ? 'model' : 'models'} in {inText(sub.label)} →</button>}
      </>}
    </section>
  );
}

/** Families the user opened in this session (their big catalog kinds load at once). */
const openedNow = new Set<string>();
/** The group picked with a family's chips ('' or absent: every group). */
const famPick = signal<Record<string, string>>({});
/** Chip text of a group: "Instrumentation and difference amps" -> "Instrumentation", "Thyristors (SCR, ...)" -> "Thyristors" */
const chipName = (l: string) => l.replace(/ and .*$/, '').split(/[,(]/)[0].trim();
/** A row of chips that does not wrap scrolls sideways with the mouse wheel too. */
const wheelX = (e: WheelEvent) => {
  const el = e.currentTarget as HTMLElement, max = el.scrollWidth - el.clientWidth;
  // at either end the wheel scrolls the library again
  if (e.deltaX || !e.deltaY || max <= 0 || (e.deltaY > 0 ? el.scrollLeft >= max - 1 : el.scrollLeft <= 0)) return;
  el.scrollLeft += e.deltaY; e.preventDefault();
};

function FamilyBody({ fam }: { fam: Family }) {
  // idle: the open family's catalog shards (MB of JSON) used to load in the same burst as the WASM engine at startup.
  // After the catalog index, and again when the taxonomy file replaces the built-in families (a family open at startup
  // asked before either was in, and its models never loaded). The big "other" kind (30 MB) only for a family the user
  // opened in this session, not for one left open since the last.
  const kinds = [...new Set(fam.subcategories.flatMap(s => groupKinds(fam, s)))].join(' ');
  useEffect(() => whenIdle(() => {
    if (kinds) void loadCatalog().then(() => { const ks = kinds.split(' '); return openedNow.has(fam.id) ? askKinds(ks) : ensureKinds(ks.filter(k => !isBigKind(k))); });
  }, 1500), [kinds]);
  const pick = famPick.value[fam.id] ?? '';
  const subs = pick ? fam.subcategories.filter(s => s.id === pick) : fam.subcategories;
  const setPick = (id: string) => { famPick.value = { ...famPick.peek(), [fam.id]: id }; };
  return (
    <>
      {fam.subcategories.length > 1 && (
        <div class="fchips" role="group" aria-label={`${fam.label}: show one group`} onWheel={wheelX}>
          <button class={'fchip' + (pick ? '' : ' on')} aria-pressed={!pick} onClick={() => setPick('')}>All</button>
          {fam.subcategories.map(s => <button key={s.id} class={'fchip' + (pick === s.id ? ' on' : '')} aria-pressed={pick === s.id} title={s.label} onClick={() => setPick(pick === s.id ? '' : s.id)}>{chipName(s.label)}</button>)}
        </div>
      )}
      <div class="sub">{(subs.length ? subs : fam.subcategories).map(s => <SubBody key={s.id} fam={fam} sub={s} />)}</div>
    </>
  );
}

const FAMILY_SYM: Record<string, [string, string?]> = {
  passives: ['res'], sources: ['vsin'], diodes: ['diode'], transistors: ['nmos', 'enh'], analog: ['opamp', '3pin'], power: ['reg', 'ldo'], electromech: ['switch'],
  protection: ['fuse'], opto: ['led'], sensors: ['ntc'], logic: ['nand'], interface: ['amux'], timing: ['timer555'], mixed: ['adc'], mcu: ['ctrl'],
  connectors: ['header'], rf: ['antenna'], audio: ['speaker'], motors: ['motor_dc'], displays: ['seg7'], measure: ['probe'],
};

function Tree() {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { try { const y = Number(localStorage.getItem(TREE_SCROLL)); if (ref.current && y > 0) ref.current.scrollTop = y; } catch { /* no storage */ } }, []);
  const saveScroll = (e: Event) => { try { localStorage.setItem(TREE_SCROLL, String(Math.round((e.currentTarget as HTMLElement).scrollTop))); } catch { /* no storage */ } };
  const mineOpen = openCats.value.has('myparts');
  const nMine = userParts.value.filter(i => i.source === 'user').length;
  const nLib = userParts.value.length - nMine;
  return (
    <div class="tree" ref={ref} onScroll={saveScroll}>
      <RecentFamily />
      <div class={'fam' + (mineOpen ? ' open' : '')}>
        <button class={'cat' + (mineOpen ? ' open' : '')} aria-expanded={mineOpen} title="Parts and symbols you or an AI saved, and the shared part library" onClick={() => {
          const s = new Set(openCats.value); mineOpen ? s.delete('myparts') : s.add('myparts'); openCats.value = s;
        }}>
          <span class="car">{mineOpen ? '▾' : '▸'}</span><PartSym type="subckt" fallback="ic" w={22} h={16} /><span class="cl">My parts</span><em>{nMine ? fmtCount(nMine) : nLib ? `${fmtCount(nLib)} in the part library` : 'empty'}</em>
        </button>
        {mineOpen && <MyPartsBody />}
      </div>
      {IS_WEB_APP && (() => {
        const open = openCats.value.has('mymodels');
        const n = userEntries.value.length;
        return (
          <div class={'fam' + (open ? ' open' : '')} data-my-models-family>
            <button class={'cat' + (open ? ' open' : '')} aria-expanded={open} title="SPICE model files you brought. They stay in this browser." onClick={() => {
              const s = new Set(openCats.value); open ? s.delete('mymodels') : s.add('mymodels'); openCats.value = s;
            }}>
              <span class="car">{open ? '▾' : '▸'}</span><PartSym type="subckt" fallback="ic" w={22} h={16} /><span class="cl">My models</span><em>{n ? fmtCount(n) : userFiles.value.length ? '0 listed' : 'empty'}</em>
            </button>
            {open && <MyModelsBody />}
          </div>
        );
      })()}
      {families.value.map(f => {
        const open = openCats.value.has(f.id);
        const n = familyCount(f);
        const groups = plural(f.subcategories.length, 'group');
        const meta = n ? (open ? `${groups} · ${plural(n, 'model')}` : fmtCount(n)) : groups;
        const [st, sv] = FAMILY_SYM[f.id] ?? [f.subcategories[0]?.parts[0]?.type ?? 'subckt'];
        return (
          <div key={f.id} class={'fam' + (open ? ' open' : '')}>
            <button class={'cat' + (open ? ' open' : '')} aria-expanded={open} title={f.summary} onClick={() => {
              const s = new Set(openCats.value); open ? s.delete(f.id) : (s.add(f.id), openedNow.add(f.id)); openCats.value = s;
            }}>
              <span class="car">{open ? '▾' : '▸'}</span><PartSym type={st} variant={sv} fallback={partInfo({ type: st, variant: sv }).sym} w={22} h={16} /><span class="cl">{f.label}</span><em>{meta}</em>
            </button>
            {open && <FamilyBody fam={f} />}
          </div>
        );
      })}
    </div>
  );
}

/** The last placed parts and models, at the top of the tree. */
function RecentFamily() {
  const list = recentItems.value;
  if (!list.length) return null;
  const open = openCats.value.has('recent');
  return (
    <div class={'fam' + (open ? ' open' : '')}>
      <button class={'cat' + (open ? ' open' : '')} aria-expanded={open} title="Parts and models you placed last" onClick={() => {
        const s = new Set(openCats.value); open ? s.delete('recent') : s.add('recent'); openCats.value = s;
      }}>
        <span class="car">{open ? '▾' : '▸'}</span><PartSym type="res" fallback="res" w={22} h={16} /><span class="cl">Recent</span><em>{list.length}</em>
      </button>
      {open && <div class="sub">{list.map((it, i) => (
        <button key={i} class="mrow vres" title={`Place ${itemLabel(it)}`} onClick={() => { void placeItem(it).then(ok => { if (!ok) showToast(`${itemLabel(it)} is no longer in the catalog`); }); }} {...dragFrom(it)}>
          {it.k === 'part' ? <PartSym type={it.type} variant={it.variant} fallback="ic" w={40} h={28} /> : <span class="exi">IC</span>}<b>{itemLabel(it)}</b><span class="d">{it.k === 'part' ? 'Part' : 'Model'}</span>
        </button>
      ))}</div>}
    </div>
  );
}

type Row =
  | { k: 'h'; text: string }
  | { k: 'q'; it: PlaceItem }
  | { k: 'v'; p: TaxPart; label: string; cat: string; sym: string }
  | { k: 'm'; m: Model; more?: number }
  | { k: 'e'; e: ExampleEntry }
  | { k: 'u'; u: UserPart }
  | { k: 'um'; e: ModelEntry }
  | { k: 'z'; q: string; filtered: boolean; withoutFilters: number; near: string[]; shorter?: string };

/** What to offer when a search finds no model: how many match without the filters, part numbers one or two edits
 *  away, or the longest shorter query that matches ("lm317xyz" -> "lm317"). */
function emptyState(q: string, active: string[]): Row {
  const filtered = !active.includes('All');
  const all = filtered ? filterModels(q, null, ['All']) : [];
  const near = [...new Set((all.length ? all : []).map(m => m.mpn))].slice(0, 5);
  let shorter: string | undefined;
  // A typo is a few characters at the end of a part number: look back at most 8 characters, and not at all for a long text
  // (a pasted page tried ~1500 prefixes of 170 k models each and the window stopped answering for 27 s).
  if (!all.length && q.length <= 64) {
    for (let n = q.length - 1; n >= Math.max(3, q.length - 8) && !shorter; n--) {
      const t = q.slice(0, n).trim();
      if (t && filterModels(t, null, active).length) shorter = t;
    }
  }
  return { k: 'z', q, filtered, withoutFilters: all.length, near, shorter };
}

/** Most search results grouped by part number (see results). */
const GROUP_MAX = 50000;
/** One row per part number (the first, best-ranked model first), the other models of it behind "+N" (expanded). */
function pushGrouped(rows: Row[], ms: Model[]) {
  const groups = new Map<string, Model[]>();
  for (const m of ms) { const k = m.mpn.toLowerCase(); const g = groups.get(k); if (g) g.push(m); else groups.set(k, [m]); }
  const open = expanded.value;
  for (const [k, g] of groups) {
    rows.push({ k: 'm', m: g[0], more: g.length - 1 });
    if (open.has(k)) for (const m of g.slice(1)) rows.push({ k: 'm', m });
  }
  return groups.size;
}
const results = computed<Row[]>(() => {
  const q = query.value.trim();
  const sa = showAll.value;
  // a group's own list (groupRows) answers Show all
  if (!q && sa?.group) return [];
  const rows: Row[] = [];
  const ms = filterModels(q, q ? null : sa?.kinds ?? null, chips.value);
  if (q) {
    const ql = q.toLowerCase();
    const vi = valueItem(q);
    if (vi) rows.push({ k: 'h', text: 'Part with this value' }, { k: 'q', it: vi });
    const vs: Row[] = [];
    const seen = new Set<string>();
    // the tiles' names: one Switch and one Relay, their variants as "Switch, toggle"
    const consider = (p: TaxPart, label: string, s: Subcategory, f: Family) => {
      const k = p.type + '|' + (p.variant ?? '');
      if (seen.has(k)) return;
      if (`${label} ${s.label} ${f.label} ${p.type} ${SEARCH_WORDS[p.type] ?? ''}`.toLowerCase().includes(ql)) { seen.add(k); vs.push({ k: 'v', p, label, cat: s.label, sym: partInfo(p).sym }); }
    };
    for (const f of families.value) for (const s of f.subcategories) for (const t of tilesOf(s)) {
      const label = t.label ?? partInfo(t.p).label;
      consider(t.p, label, s, f);
      for (const a of t.alts ?? []) consider(a.p, `${label}, ${a.label}`, s, f);
    }
    // the part's own name first: exact, then starting with the query, then a word of it, then anywhere; a match in the group
    // name only ("isolated" in "Resistor arrays · 4 isolated") comes last
    const rankV = (r: Row) => { if (r.k !== 'v') return 9; const l = r.label.toLowerCase(); return l === ql ? 0 : l.startsWith(ql) ? 1 : l.split(/[^a-z0-9µ]+/).some(w => w.startsWith(ql)) ? 2 : l.includes(ql) ? 3 : 4; };
    vs.sort((a, b) => rankV(a) - rankV(b));
    const us = userParts.value.filter(u => `${u.name} ${u.description ?? ''} ${u.file} ${u.type ?? ''}`.toLowerCase().includes(ql));
    // the same names as the My parts family: the user's own parts, then the shared part library
    for (const [src, title] of [['user', 'My parts'], ['library', 'Part library']] as const) {
      const g = us.filter(u => u.source === src);
      if (g.length) rows.push({ k: 'h', text: `${title} · ${g.length}` }, ...g.slice(0, 12).map(u => ({ k: 'u' as const, u })));
    }
    // web app: the user's own model files (web/userModels.ts)
    const um = IS_WEB_APP ? searchEntries(q, userEntries.value) : [];
    if (um.length) rows.push({ k: 'h', text: `My models · ${um.length}` }, ...um.slice(0, 12).map(e => ({ k: 'um' as const, e })));
    if (vs.length) rows.push({ k: 'h', text: `Symbols · ${vs.length}` }, ...vs.slice(0, 12));
    const ex = examples.value.filter(e => `${e.name} ${e.description} ${e.category}`.toLowerCase().includes(ql));
    // a part number search ("lm317") is mostly after the model: two examples then, not six that pushed every model row
    // below the fold at 1280 x 800; the Examples browser (E) has them all
    const exMax = ms.length ? 2 : 6;
    if (ex.length) rows.push({ k: 'h', text: ex.length > exMax ? `Examples · ${exMax} of ${ex.length} · E opens all` : `Examples · ${ex.length}` }, ...ex.slice(0, exMax).map(e => ({ k: 'e' as const, e })));
  }
  const ld = catalogLoading.value;
  const ce = catalogErrors.value;
  if (ce.length) rows.push({ k: 'h', text: `${ce.length} catalog file${ce.length > 1 ? 's' : ''} did not load, so some models are missing: ${ce.slice(0, 2).join('; ')}` });
  // one row per part number (the best-ranked source first, filterModels' order), the other models of it behind "+N".
  // Not for a huge list (a one-letter query hits ~200 k models): grouping it added ~80 ms to every such keystroke,
  // for rows nobody scrolls to; it is listed model by model as before.
  const loading = ld ? ` · loading catalog ${ld.done} of ${ld.total}` : '';
  if (ms.length > GROUP_MAX) {
    rows.push({ k: 'h', text: `Models · ${fmtCount(ms.length)}${loading}` });
    for (const m of ms) rows.push({ k: 'm', m });
  } else {
    const at = rows.length;
    rows.push({ k: 'h', text: '' });
    const parts = pushGrouped(rows, ms);
    rows[at] = { k: 'h', text: `Models · ${fmtCount(parts)}${parts !== ms.length ? ` parts, ${fmtCount(ms.length)} models` : ''}${loading}` };
  }
  // no model, but a part, symbol or example matched: one quiet line, not the "nothing close either" block
  // the web app always gives the empty state: it says where the vendor models went and offers the Part Wizard
  if (q && !ms.length && !ld) rows.push(rows.some(pickable) && !IS_WEB_APP ? { k: 'h', text: `No model matches “${q}”` } : emptyState(q, chips.value));
  return rows;
});

// ---------- Show all: one group's models ----------
/** search within the group, and the maker picked ('' all makers) */
const gq = signal('');
const gMaker = signal('');
const gMakersAll = signal(false);
const groupAll = computed(() => { const g = showAll.value?.group; return g ? groupModels(g) : []; });
const groupMakers = computed(() => makersOf(groupAll.value));
/** Part-number matches first (exact, then starting with the query), then the rest in group order. */
function matchGroup(list: Model[], q: string): Model[] {
  const ql = foldSearch(q).trim();
  if (!ql) return list;
  const terms = ql.split(/\s+/).filter(Boolean), cq = squash(ql);
  const hit = list.filter(m => terms.every(t => m.hay.includes(t)) || (cq.length >= 3 && squash(m.mpn).includes(cq)));
  const r = (m: Model) => { const n = squash(m.mpn); return n === cq ? 0 : n.startsWith(cq) ? 1 : n.includes(cq) ? 2 : 3; };
  return hit.map((m, i) => [r(m), i, m] as const).sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(x => x[2]);
}
/** The open group's models after its search, the maker and the source filters. */
const groupList = computed(() => {
  if (!showAll.value?.group) return [];
  const act = chips.value, mk = gMaker.value;
  return matchGroup(groupAll.value.filter(m => passesChips(m, act) && (!mk || makerName(m.mfr) === mk)), gq.value);
});
const groupRows = computed<Row[]>(() => {
  const sa = showAll.value;
  if (!sa?.group) return [];
  const list = groupList.value;
  const rows: Row[] = [];
  const good = list.filter(m => tierOf(m) <= 2), rest = list.filter(m => tierOf(m) > 2);
  const built = good.filter(m => m.dialect === 'BSPART').length;
  if (good.length) {
    rows.push({ k: 'h', text: `Verified · ${built ? `${fmtCount(built)} built-in, ` : ''}${fmtCount(good.length - built)} run in ngspice` });
    pushGrouped(rows, good);
  }
  if (rest.length) {
    rows.push({ k: 'h', text: `Needs PSpice, encrypted or failing · ${fmtCount(rest.length)}` });
    pushGrouped(rows, rest);
  }
  if (!list.length) rows.push({ k: 'h', text: groupAll.value.length ? `No model in ${inText(sa.label)} matches` : `Loading the models of ${inText(sa.label)}` });
  return rows;
});
/** The rows on screen: search results, or the open group's list. */
const shownRows = computed(() => (!query.value.trim() && showAll.value?.group ? groupRows.value : results.value));

/** Rows the keyboard can pick (headings and the empty state are skipped). */
const pickable = (r: Row) => r.k !== 'h' && r.k !== 'z';
/** Keyboard selection in the search results (↑ / ↓ from the search box, Enter places), held by the row it is on: an
 *  index went to whatever row moved there when a chip, a "+N other models" or a loading catalog shard changed the list. */
const rowKey = (r: Row): string => r.k === 'm' ? `m:${r.m.id ?? r.m.mpn + '|' + r.m.dialect + '|' + (r.m.file ?? '')}` : r.k === 'q' ? `q:${itemLabel(r.it)}`
  : r.k === 'u' ? `u:${r.u.id}` : r.k === 'um' ? `um:${r.e.key}` : r.k === 'v' ? `v:${r.p.type}|${r.p.variant ?? ''}` : r.k === 'e' ? `e:${r.e.path}` : '';
const hlKey = signal<string | null>(null);
const hl = computed(() => { const k = hlKey.value; return k ? shownRows.value.findIndex(r => rowKey(r) === k) : -1; });
function activate(r: Row) {
  if (r.k === 'q') void placeItem(r.it);
  else if (r.k === 'm') placeModelRow(r.m);
  else if (r.k === 'u') placeLibraryItem(r.u);
  else if (r.k === 'um') placeEntry(r.e);
  else if (r.k === 'v') placePart(r.p);
  else if (r.k === 'e') void openExample(r.e, false);
}
function moveHl(d: number) {
  const rows = shownRows.peek();
  for (let i = hl.peek() + d; i >= 0 && i < rows.length; i += d) if (pickable(rows[i])) { hlKey.value = rowKey(rows[i]); return; }
}
/** ↑ / ↓ move the selection, Enter places the selected (or first) row: the library search and the group search. */
function listKeys(e: KeyboardEvent): boolean {
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); moveHl(e.key === 'ArrowDown' ? 1 : -1); return true; }
  if (e.key === 'Enter') {
    // the highlighted row, else the first one that can be placed ("/ lm358 Enter")
    const rows = shownRows.peek(), r = rows[hl.peek()] ?? rows.find(pickable);
    if (r && pickable(r)) { e.preventDefault(); activate(r); (e.currentTarget as HTMLInputElement).blur(); return true; }
  }
  return false;
}

/** Sources offered in a group's list: the same filters as the chips under the library search. */
const SOURCE_PILLS: [string, string][] = [['Verified only', 'Verified'], ['Datasheet checked', 'Checked against datasheet'], ['BSPART', 'Built-in parts'], ['LTspice', 'LTspice'], ['PSpice', 'PSpice']];
const MAKERS_SHOWN = 5;

function GroupTools({ label }: { label: string }) {
  const makers = groupMakers.value;
  const pick = gMaker.value;
  const shown = gMakersAll.value ? makers : makers.slice(0, MAKERS_SHOWN);
  // the picked maker stays visible when the list is short
  const extra = pick && !shown.some(([m]) => m === pick) ? makers.filter(([m]) => m === pick) : [];
  const act = chips.value;
  const n = groupList.value.length;
  const all = groupAll.value.length;
  return (
    <div class="gtools">
      <label class="srch gsrch">
        <Icon name="search" size={16} />
        <input value={gq.value} placeholder={`Search ${inText(label)}: part number, maker or words`} aria-label={`Search the models in ${inText(label)}`}
          onInput={e => { gq.value = (e.currentTarget as HTMLInputElement).value; hlKey.value = null; }}
          onKeyDown={e => {
            if (e.key === 'Escape') { if (gq.value) gq.value = ''; else (e.currentTarget as HTMLInputElement).blur(); hlKey.value = null; e.stopPropagation(); return; }
            listKeys(e);
          }} />
      </label>
      {makers.length > 1 && (
        <div class="pills" role="group" aria-label="Maker" onWheel={wheelX}>
          <button class={'pill' + (pick ? '' : ' on')} aria-pressed={!pick} onClick={() => { gMaker.value = ''; }}>All makers</button>
          {[...shown, ...extra].map(([m, c]) => <button key={m} class={'pill' + (pick === m ? ' on' : '')} aria-pressed={pick === m} title={`${m}: ${plural(c, 'model')}`} onClick={() => { gMaker.value = pick === m ? '' : m; hlKey.value = null; }}>{m}</button>)}
          {makers.length > MAKERS_SHOWN && <button class="pill more-p" aria-expanded={gMakersAll.value} onClick={() => { gMakersAll.value = !gMakersAll.value; }}>{gMakersAll.value ? 'Fewer' : `+${makers.length - MAKERS_SHOWN}`}</button>}
        </div>
      )}
      <div class="pills" role="group" aria-label="Source">
        {SOURCE_PILLS.map(([c, t]) => <button key={c} class={'pill' + (act.includes(c) ? ' on' : '')} aria-pressed={act.includes(c)} onClick={() => { toggleChip(c); hlKey.value = null; }}>{t}</button>)}
      </div>
      <div class="gsort"><span>Sort <b>verified, then most common</b></span><span class="gn">{n === all ? plural(all, 'model') : `${fmtCount(n)} of ${fmtCount(all)}`}</span></div>
    </div>
  );
}

function Results() {
  const sa = showAll.value;
  const q = query.value.trim();
  useEffect(() => { if (sa) void askKinds(sa.kinds); }, [sa]);
  // a new group starts with its search and maker cleared
  useEffect(() => { gq.value = ''; gMaker.value = ''; gMakersAll.value = false; }, [sa?.group]);
  const h = hl.value;
  const scoped = !q && !!sa?.group;
  return (
    <div class="results">
      {sa && !q && <button class="back" onClick={() => { showAll.value = null; }}>← {sa.label}</button>}
      {scoped && <GroupTools label={sa!.label} />}
      <VirtualList items={shownRows.value} resetOn={scoped ? `g|${sa!.group}|${gq.value}|${gMaker.value}` : sa ?? query.value} focusIndex={h} rowHeight={44} label={scoped ? `Models in ${inText(sa!.label)}` : 'Search results'} class="tree-v" render={(r, i) => {
        const on = i === h ? ' hl' : '';
        if (r.k === 'h') return <div class="rh">{r.text}</div>;
        if (r.k === 'm') return <ModelRow m={r.m} hl={!!on} more={r.more} />;
        if (r.k === 'z') return <EmptyModels r={r} />;
        if (r.k === 'q') return <button class={'mrow vres' + on} title={`Place ${itemLabel(r.it)}`} onClick={() => activate(r)} {...dragFrom(r.it)}>{r.it.k === 'part' && <PartSym type={r.it.type} fallback="res" w={40} h={28} />}<b>{itemLabel(r.it)}</b><span class="d">Enter or click to place</span></button>;
        if (r.k === 'um') return <UserModelRow e={r.e} hl={!!on} />;
        if (r.k === 'u') return <button class={'mrow vres' + on} title={r.u.error ?? `Place ${r.u.name}`} onClick={() => placeLibraryItem(r.u)}><span class="usym" aria-hidden="true" dangerouslySetInnerHTML={{ __html: userPartSvg(r.u.id, { width: 40, height: 28 }) }} /><b>{r.u.name}</b><span class="d">{r.u.source === 'user' ? 'My parts' : 'Part library'}{r.u.description ? ' · ' + r.u.description : ''}</span></button>;
        if (r.k === 'v') return <button class={'mrow vres' + on} onClick={() => placePart(r.p)} {...(TOOL_ITEMS[r.p.type] ? {} : dragFrom(partItem(r.p)))}><PartSym type={r.p.type} variant={r.p.variant} fallback={r.sym} w={40} h={28} /><b>{r.label}</b><span class="d">{r.cat}</span></button>;
        return <button class={'mrow vres' + on} onClick={() => openExample(r.e, false)}><span class="exi">EX</span><b>{r.e.name}</b><span class="d">{r.e.category}</span></button>;
      }} />
    </div>
  );
}

export function Library() {
  useEffect(() => { loadCatalog(); loadTaxonomy(); void ensureChecks(); }, []);
  useEffect(() => { if (query.value.trim()) ensureAll(); }, [query.value.trim() !== '']);
  const flat = query.value.trim() !== '' || showAll.value !== null;
  const total = totalModels.value;
  return (
    <aside class="lib" aria-label="Library">
      <Resizer v="--lib-w" edge="right" min={200} max={() => viewCss().w * 0.45} label="the library" />
      <div class="lib-h">
        <label class="srch">
          <Icon name="search" size={18} />
          <input id="lib-search" placeholder={`Search ${fmtCount(total)} models, parts`} value={query.value}
            aria-label="Search models, parts and examples"
            onInput={e => { query.value = (e.currentTarget as HTMLInputElement).value; hlKey.value = null; }}
            onKeyDown={e => {
              if (e.key === 'Escape') { query.value = ''; hlKey.value = null; (e.currentTarget as HTMLInputElement).blur(); e.stopPropagation(); }
              else if (query.value.trim() || showAll.value) listKeys(e);
            }} />
          <kbd>/</kbd>
        </label>
        <div class="chips" role="group" aria-label="Filter by vendor or dialect">
          {CHIPS.map(c => <button key={c} class={'chip' + (chips.value.includes(c) ? ' on' : '')} aria-pressed={chips.value.includes(c)} onClick={() => toggleChip(c)}>{c}</button>)}
        </div>
      </div>
      {flat ? <Results /> : <Tree />}
      {hoverCard.value && <ModelHoverCard m={hoverCard.value.m} x={hoverCard.value.x} y={hoverCard.value.y} />}
    </aside>
  );
}
