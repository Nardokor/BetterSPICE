// Editor: Canvas2D schematic renderer + interaction. Every edit goes through circuit.applyOps (same path as AI edits).
// Redraws only when something changed; while simulating it animates at display rate.
import { isPrimary, tagMembers } from '../engine/probepair';
import { probePin, probeBypass, probeUnit, isQtyProbe } from '../engine/probe';
import { probeName } from '../engine/probeName';
import { effect, signal } from '@preact/signals';
import { cssZoom, toCss } from '../shell/uiZoom';
import type { BscDoc, BscPart, BscProbe, Diag, Pt } from '../engine/types';
import { pkey, sheetPinAt, gndDomain } from '../engine/types';
import { eng, engv, engineValue, TS } from '../engine/format';
import { eng as engUnit } from '../shell/format';
import { readoutLabel } from '../panels/inspector/ext-readouts';
import { buildTopology, type Topology } from '../engine/topology';
import { wheelDir, partWheelStep } from '../shell/wheelStep';
import { showWheelBadge, wheelBadgeOn } from '../shell/wheelNumbers';
import { MAIN_PARAM } from './menu';
import * as C from '../state/circuit';
import * as S from '../state/sim';
import { openFile, saveFile, isDesktop } from './file';
import { readSheetText } from '../agent/desktop';
import { previewMove, wireId, labelId, isWireId, parseWireId, elementIds, groundDomains, freeDomain, isBlankSubckt, graphicId } from './docops';
import { showToast } from '../state/ui';
import { layoutExtras, drawGraphics, drawConnectors, drawBuses, hitExtras, type ExtraTheme } from './extras';
import { pathPrefix, viewDiags } from './flatten';
import { CanvasPen, CATALOG, drawSymbol, ledRgb, placePartPins, useDocSymbols, type CanvasTheme } from './symbols/index';
import { defaultVariant } from './symbols/catalog';
import { partAnchor } from './centring';
import { drawnWireOp } from './wireJoin';
import { diagTag, isNoteCode, noteTagFill } from './diagtag';
import { DUTY_TYPES, DUTY_SIZE, dutyLabels } from './symbols/ic';
import { bypassOf, type BypassMode } from './bypass';
import { floatLabels } from './floatLabel';
import { buildGeometry, fuseValueKey, patchGeometry, partGeom, partGeomCached, obstacles, distSeg, partsInView, wiresNear, G, LABEL_LINE, type Geometry, type PartGeom, type Rect } from './geometry';

import { hotkeysEnabled, uiRequest, reducedMotion, currentSpeed, pickOnSchematic, energyView, energyAverage, energyPanel } from './signals';
import { meter as energyMeter } from '../state/energy';
import { bandWidth } from './energy';
import { latinKey, fieldOwnsKey } from './keymap';
import { eventToHotkey, findCommand, runCommand, allCommands } from '../shell/commands';
import { isRated, figures, overOf } from './rating';
import { Minimap } from './minimap';
import { SchematicGL } from './gl';
import { blitPlacement, canvas2dWhileMoving } from './blit';
import { DotLayer, fillDyn, type DotSegs } from './dotsgl';
import { FrameDamage } from './damage';
import { PinCards, PIN_CARD_STYLE, drawCardsCanvas, togglePins } from './pinCards';
import { FaultNotes, FAULT_NOTE_STYLE } from './faultNotes';
import { showProbeMenu, showPartMenu, pinCurrentProbe, showNetMenu, showCanvasMenu, showGraphicMenu, editGraphicText, closeMenu, openModelDialog, probeOnce, probeOnce as placeProbe, existingProbe, netProbe, toggleSwitch, editPartValue, renameProbeInline, MENU_STYLE, showSheetMenu, editSubcircuit, sheetOpener } from './menu';
import { showModulePins } from '../panels/modules/state';
import { fusePop } from './fuseState';
import { netName, netShortName, prettyNetText } from './netname';
import { inlineEdit, validName, nextName, setInlineHost } from './inline';
import { openNoteEditor, editingNote, setTextEditView } from './textedit';
import { voltPacked, packedCss, dotSpeed, DOT_CAP, dotBin, binLevel, dotShape, DOT_SPACING, DOT_BINS, DOT_INK_DARK, DOT_INK_LIGHT, I_MIN, zeroFor, setLightCanvas } from './looks';
import { liveLook } from '../state/ui';
import { VoltLegend, voltLegend } from './legend';
import { opOnSchematic, opNow, opLabels, startOpWatch, ARROW, type OpLabel, type OpValues } from './oplabels';
import { placeLabels } from './opPlace';

/** the unit a part's main value is shown in, by parameter (Alt+Wheel's tile) */
const WHEEL_UNIT: Record<string, string> = { r: 'Ω', c: 'F', l: 'H', v: 'V', vset: 'V', i: 'A', itrip: 'A', irated: 'A', t_open: '°C', freq: 'Hz', fs: 'Hz', gbw: 'Hz', gm: 'S', rt: 'Ω' };
export { hotkeysEnabled, uiRequest };

interface Theme {
  bg: string; grid: string; dot: string; sel: string; label: string; value: string; body: string;
  vpos: number[]; vneg: number[]; vzero: number[]; tr: string[]; surface: string; rule: string; text: string; muted: string;
  danger: string; warn: string; accent: string; ai: string; font: string; vzeroStr: string;
  /** View > Live look is New (absolute voltage scale, dots sized by current); light: the light theme */
  newLook: boolean; light: boolean;
}

function rgb(h: string): number[] {
  h = (h || '').trim();
  if (h.startsWith('rgb')) return (h.match(/[\d.]+/g) || ['136', '136', '136']).slice(0, 3).map(Number);
  if (h[0] === '#') h = h.slice(1);
  if (h.length === 3) h = h.split('').map(c => c + c).join('');
  const n = parseInt(h || '888888', 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** Opacity of a bypassed part's symbol: the hatching and the mark on top of it say why it is faint. */
const BYPASS_DIM = 0.45;
/** A bypassed part's look (editor/bypass.ts): its body box hatched and outlined dashed, a wire across a shorted two-pin
 *  part in the colour of its net, and a small OPEN / SHORT tag with white text on the note-tag fill (4.5:1 or more in
 *  every theme, diagtag.ts noteTagFill). Drawn with the part, so exported images show it too. */
function drawBypassMark(ctx: CanvasRenderingContext2D, box: Rect, by: BypassMode, pins: Pt[], wireCol: string, T: Theme) {
  const x0 = box[0] - 3, y0 = box[1] - 3, x1 = box[2] + 3, y1 = box[3] + 3, h = y1 - y0;
  ctx.save();
  ctx.lineWidth = 1; ctx.strokeStyle = T.muted; ctx.globalAlpha = 0.6;
  // 45-degree hatch inside the box (cut to the box by hand: the SVG export has no clip)
  ctx.beginPath();
  for (let c = x0 - h; c < x1; c += 6) {
    const ya = Math.max(y0, c + y1 - x1), yb = Math.min(y1, c + y1 - x0);
    if (ya < yb) { ctx.moveTo(c + y1 - ya, ya); ctx.lineTo(c + y1 - yb, yb); }
  }
  ctx.stroke();
  ctx.setLineDash([4, 3]);
  ctx.strokeRect(x0, y0, x1 - x0, y1 - y0);
  ctx.setLineDash([]);
  ctx.globalAlpha = 1;
  if (by === 'short' && pins.length === 2) {
    ctx.strokeStyle = wireCol; ctx.lineWidth = 2.5; ctx.lineCap = 'round';
    ctx.beginPath(); ctx.moveTo(pins[0][0] * G, pins[0][1] * G); ctx.lineTo(pins[1][0] * G, pins[1][1] * G); ctx.stroke();
  }
  const word = by === 'short' ? 'SHORT' : 'OPEN';
  ctx.font = `700 9px ${T.font}`;
  const tw = Math.ceil(ctx.measureText(word).width) + 8, th = 13;
  const tx = x1 - tw, ty = y0 - th - 2;
  ctx.fillStyle = noteTagFill(T.muted); ctx.fillRect(tx, ty, tw, th);
  ctx.fillStyle = '#FFFFFF'; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
  ctx.fillText(word, tx + 4, ty + 7);
  ctx.restore();
}

function readTheme(el: Element): Theme {
  const cs = getComputedStyle(el);
  const g = (n: string, d: string) => cs.getPropertyValue(n).trim() || d;
  if (document.documentElement.dataset.ground === 'light') setLightCanvas(rgb(g('--sch-bg', '#FAFAFA')));
  return {
    bg: g('--sch-bg', '#0D0D0D'), grid: g('--sch-grid', '#242424'), dot: g('--dot', '#FFE14D'), sel: g('--sel', '#FF8800'),
    label: g('--label', '#888888'), value: g('--label-value', '#FFFFFF'), body: g('--sch-body', '#D0D0D0'),
    vpos: rgb(g('--v-pos', '#22C55E')), vneg: rgb(g('--v-neg', '#EF4444')), vzero: rgb(g('--v-zero', '#7A7A7A')), vzeroStr: g('--v-zero', '#7A7A7A'),
    tr: ['--tr1', '--tr2', '--tr3', '--tr4', '--tr5', '--tr6'].map((n, i) => g(n, ['#FFE14D', '#22C55E', '#FF6B00', '#3B82F6', '#8B5CF6', '#EF4444'][i])),
    surface: g('--surface', '#1A1A1A'), rule: g('--rule', '#2A2A2A'), text: g('--text', '#FFFFFF'), muted: g('--muted', '#888888'),
    danger: g('--danger', '#EF4444'), warn: g('--warn', '#F59E0B'), accent: g('--accent', '#FF6B00'), ai: g('--ai', '#8B5CF6'),
    font: g('--font-sans', 'Barlow, sans-serif'),
    newLook: liveLook.peek() === 'new', light: document.documentElement.dataset.ground === 'light',
  };
}

/** grid point -> engine net, cached per netOfPoint map with numeric keys (no string building per lookup per frame) */
const netCache = new WeakMap<Map<string, number>, Map<number, number>>();
function netAt(nop: Map<string, number>, x: number, y: number): number {
  let c = netCache.get(nop);
  if (!c) { c = new Map(); netCache.set(nop, c); }
  const k = x * 2097152 + y;
  let n = c.get(k);
  if (n === undefined) { n = nop.get(pkey(x, y)) ?? -1; c.set(k, n); }
  return n;
}

const STYLE = `
.bs-editor .bs-crumbs { position: absolute; left: 10px; top: 10px; z-index: 6; display: flex; align-items: center; gap: 6px; padding: 4px 8px;
  background: var(--surface); border: 1px solid var(--rule); border-radius: 2px; font: 500 12px var(--font-sans); color: var(--muted); white-space: nowrap; }
.bs-editor .bs-crumbs b { color: var(--text); font-weight: 600; }
.bs-editor .bs-crumbs button { background: none; border: 0; padding: 0; color: var(--muted); font: inherit; cursor: pointer; }
.bs-editor .bs-crumbs button:hover { color: var(--text); }
.bs-editor .bs-crumbs button.up { margin-left: 6px; padding: 1px 8px; border: 1px solid var(--rule); border-radius: 999px; }
.bs-editor canvas { position: absolute; inset: 0; display: block; outline: none; }
.bs-editor .bs-tip { position: absolute; left: 0; top: 0; z-index: 5; pointer-events: none; opacity: 0; transition: opacity var(--motion-micro, 150ms) linear;
  display: grid; grid-template-columns: auto auto; gap: 3px 14px; align-items: baseline; padding: 10px 12px; min-width: 150px;
  background: var(--surface); color: var(--text); border: 1px solid var(--rule); border-radius: 2px; font-family: var(--font-sans); white-space: nowrap; }
.bs-editor .bs-tip.on { opacity: 1; }
.bs-editor .bs-tip b { grid-column: 1 / -1; font-weight: 700; font-size: 13px; }
.bs-editor .bs-tip span { grid-column: 1 / -1; color: var(--muted); font-size: 11px; margin-bottom: 4px; }
.bs-editor .bs-tip i { font-style: normal; color: var(--muted); font-size: 11px; font-weight: 500; letter-spacing: .08em; }
.bs-editor .bs-tip em { font-style: normal; font-weight: 600; font-variant-numeric: tabular-nums; text-align: right; }
`;

type Drag =
  | { kind: 'pan'; sx: number; sy: number; ox: number; oy: number; moved: boolean; button: number }
  | { kind: 'move'; sx: number; sy: number; start: Pt; ids: string[]; dx: number; dy: number; moved: boolean; clickId: string | null; additive: boolean }
  | { kind: 'box'; sx: number; sy: number; x2: number; y2: number; additive: boolean }
  | { kind: 'wire'; sx: number; sy: number; start: Pt; moved: boolean }
  /** dragging one end of an existing wire (shorter or longer); `fixed` is the other end */
  | { kind: 'end'; sx: number; sy: number; wire: [number, number, number, number]; fixed: Pt; start: Pt; moved: boolean }
  | { kind: 'gfx'; g: 'line' | 'rect' | 'circle'; start: Pt }
  /** dragging a probe's value tag to where it should sit (saved as probe.tag, grid units from the probed point) */
  | { kind: 'tag'; label: string; sx: number; sy: number; anchor: Pt; r0: Rect; moved: boolean };

/** Draft-part hotkeys (docs/ARCHITECTURE.md "Draft parts"): key -> [type, type with Shift]. */
/** Static-layer overscan in css px (pan without re-rendering), lowest zoom (whole 5,000-part sheets fit),
 *  and the level-of-detail thresholds in screen px per grid unit. */
const OVERSCAN = 256;
/** the current dots tick every this many ms of real time (60 Hz on a 120 Hz display: every second animation frame) */
const DOT_TICK_MS = 12;
export const MIN_ZOOM = 0.02;
/** largest zoom of a fit (F, opening a circuit) */
const FIT_MAX_ZOOM = 1.3;
/** below: parts are drawn as plain boxes, junction dots and pin colours are skipped */
const LOD_BOX_PX = 5;
/** below: net label text is skipped (the tag outline stays) */
const LOD_TEXT_PX = 7;

const KEY_TYPES: Record<string, [string, string?]> = {
  r: ['res'], c: ['cap'], l: ['ind'], d: ['diode', 'led'], q: ['npn', 'pnp'], m: ['nmos', 'pmos'], j: ['njf'], u: ['opamp'],
  k: ['relay', 'relay_latch'], s: ['switch'], v: ['vdc'], a: ['vsin'], i: ['idc'], b: ['reg'], x: ['subckt'], g: ['gnd'],
};

/** The shared view (C.view) was set by an earlier canvas, and the fit request it answered. */
let viewKept = false, fitSeen = -1;

export class Editor {
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  tip: HTMLDivElement;
  w = 0; h = 0; dpr = 1;
  scale = 1; ox = 0; oy = 0;
  theme: Theme;
  pen: CanvasPen;
  penTheme: CanvasTheme;
  geo: Geometry | null = null;
  geoDoc: BscDoc | null = null;
  geoRefine: ReturnType<typeof setTimeout> | undefined = undefined;
  preview: { doc: BscDoc; geo: Geometry; topo: Topology; dx: number; dy: number; ids: Set<string> } | null = null;
  /** drag offset waiting for the next frame: the preview (a whole move op + topology) is built once per frame, not per mousemove */
  pendingPreview: { ids: string[]; dx: number; dy: number } | null = null;
  mouse: [number, number] | null = null;
  hover: string | null = null;
  drag: Drag | null = null;
  wireStart: Pt | null = null;
  wireVia: 'hv' | 'vh' | null = null;
  spaceDown = false; spaceUsed = false; spaceShift = false;
  needDraw = true;
  raf = 0;
  last = performance.now();
  fpsN = 0; fpsT = 0;
  wirePos = new Float64Array(0);
  lastSeq = -1;
  disposers: (() => void)[] = [];
  anim: { from: { zoom: number; cx: number; cy: number }; to: { zoom: number; cx: number; cy: number }; t0: number; dur: number } | null = null;
  lastView: any = null;
  fitted = false;
  aiPos: [number, number] | null = null;
  colorCache: string[] = [];
  /** New look: packed 0xRRGGBB -> CSS colour (a pure mapping, never cleared) */
  newColCache = new Map<number, string>();
  drawMs = 0;
  tipHtml = '';
  wireIndex = new Map<string, number>();
  notes: { id: number; x: number; y: number; w: number; h: number; lines: string[]; ax: number; ay: number; ai: boolean; multi: boolean; open: boolean }[] = [];
  notesKey: [Geometry | null, unknown, unknown] = [null, null, null];
  /** pinned notes longer than a line show as one line until clicked open (the owner's rule: nothing longer than a line sits open over the canvas) */
  openNotes: ReadonlySet<number> = new Set();
  diagHits: { r: Rect; d: Diag }[] = [];
  /** time of the last edit and the redraw after it that shows the open-pin markers */
  lastEdit = 0;
  openPinTimer: ReturnType<typeof setTimeout> | undefined = undefined;
  base: HTMLCanvasElement = document.createElement('canvas');
  baseCtx: CanvasRenderingContext2D = this.base.getContext('2d')!;
  baseDirty = true;
  baseAt = 0;
  /** parts with a rating (editor/rating.ts) in the document last looked at (indices into doc.parts), and those of them over it at
   *  the readout frame last looked at: drawn pulsing red in the dynamic layer (overPower) */
  ratedDoc: BscDoc | null = null;
  rated: number[] = [];
  overRf: unknown = null;
  over: number[] = [];
  /** Parts the standing overstress warnings (state/overstress.ts) are about, and what they were computed from. */
  stressIdx: number[] = [];
  stressSeen: unknown = null;
  stressDoc: BscDoc | null = null;
  pulseAt = 0;
  /** view the cached static layer was rendered for */
  baseView = { ox: NaN, oy: NaN, scale: NaN };
  /** the origin the last full frame drew at (rounded to the device pixel with the blit) and the view it was for */
  shown = { ox: NaN, oy: NaN, viewOx: NaN, viewOy: NaN, scale: NaN };
  /** time of the last pan / zoom input (idle detection for the crisp re-render) */
  lastPan = 0;
  /** the view is moving (pan, zoom): everything is drawn on the Canvas2D layer until it rests (blit.ts canvas2dWhileMoving) */
  moving = false;
  minimap: Minimap | null = null;
  /** New look: the voltage colour legend in the canvas corner (editor/legend.ts) */
  legend: VoltLegend | null = null;
  baseMs = 0;
  pressed: string | null = null;
  hoverDiag: Diag | null = null;
  /** WebGL2 layer under this canvas (background, grid, voltage-coloured wires, junctions); null = Canvas2D only */
  gl: SchematicGL | null = null;
  glVals = new Float32Array(0);
  /** New look: packed colour per net for this frame */
  glNetVals = new Float32Array(0);
  glNetKey: { nv: unknown; seq: number; light: boolean; bg: string } = { nv: null, seq: -1, light: false, bg: '' };
  glJVals = new Float32Array(0);
  glNets: { wires: unknown; nop: unknown; a: Int32Array; b: Int32Array } = { wires: null, nop: null, a: new Int32Array(0), b: new Int32Array(0) };
  glJ: { key: unknown; nop: unknown; nets: Int32Array } = { key: null, nop: null, nets: new Int32Array(0) };
  /** True when the GPU layer draws background, grid, wires and junctions (not for exports). */
  get glOn() { return !!this.gl && !this.gl.lost && !this.exportOpts && !this.moving; }
  /* ---- draw only what changed (u1-live-draw) ----
   * Running, the window used to redraw everything on every animation frame (120 times a second) to move the current dots.
   * Now: the dots tick at DOT_TICK_MS (60 Hz; the display rate when a dot is so fast that 60 Hz would hold it back at the
   * per-frame cap), a new engine frame is drawn only when it differs visibly from the one on screen (damage.ts), a dot
   * tick or a wire colour change redraws only the small GPU layers (dots above, wires below) and the Canvas2D layer is
   * redrawn only when something it shows changed (the 25 Hz refresh of pin colours and symbol states, edits, hover...). */
  /** WebGL2 layer ABOVE this canvas holding only the current dots (editor/dotsgl.ts); null = dots on Canvas2D */
  dotsGL: DotLayer | null = null;
  dmg = new FrameDamage();
  /** a frame that differs visibly from the drawn one arrived and is not drawn yet */
  liveDirty = false;
  /** the cached layer (pin colours, symbol states) is older than the last visible frame change */
  liveBase = false;
  /** real time not yet applied to the dots (s) */
  dotAcc = 0;
  /** a dot is too fast for 60 Hz: tick at the display rate (as before) */
  dotFast = false;
  /** a tick moved the dots / a frame changed the wire colours: the small GPU layers need a pass */
  dotsDue = false;
  wiresDue = false;
  /** the last full draw left the dots to the GPU layer, which a tick can redraw alone */
  dotsOk = false;
  dotSegs: DotSegs | null = null;
  dotDyn = new Float32Array(0);
  dotBins = new Float32Array(0);
  dotBinSeq = -1;
  lastDrawAt = 0;
  /** test switch (tools/qa/live-draw-exe.mjs): redraw everything on every animation frame while running, Canvas2D dots, as before 0.5.0 */
  legacyDraw = false;
  /** draws by kind since the page started (tools/qa/live-draw.mjs reads them) */
  drawStats = { full: 0, dots: 0, wires: 0 };

  /** offscreen: a hidden editor that only renders an export; it never writes the shared view, viewport or inline host */
  constructor(public host: HTMLElement, public offscreen = false) {
    if (!document.getElementById('bs-editor-style')) {
      const st = document.createElement('style'); st.id = 'bs-editor-style'; st.textContent = STYLE + MENU_STYLE + PIN_CARD_STYLE + FAULT_NOTE_STYLE; document.head.appendChild(st);
    }
    host.classList.add('bs-editor');
    if (!offscreen) setInlineHost(host);
    this.canvas = document.createElement('canvas');
    this.canvas.tabIndex = 0;
    this.canvas.setAttribute('aria-label', 'Schematic');
    host.appendChild(this.canvas);
    if (!offscreen) setTextEditView(this);
    this.tip = document.createElement('div');
    this.tip.className = 'bs-tip';
    host.appendChild(this.tip);
    // pinned live values cards over the canvas (not in an offscreen export editor)
    if (!offscreen) this.pinCards = new PinCards(this);
    // failed parts of the live view (state/liveFault.ts): hatched, with a note to put them back
    if (!offscreen) this.faultNotes = new FaultNotes(this);
    this.ctx = this.canvas.getContext('2d')!;
    this.gl = SchematicGL.create(host, this.canvas, () => { this.baseDirty = true; this.needDraw = true; });
    // the dot layer only on a real GPU: a software rasteriser (SwiftShader, llvmpipe, WARP) draws the Canvas2D dots faster
    if (this.gl && !offscreen && !/swiftshader|llvmpipe|softpipe|software|warp|basic render/i.test(this.gl.renderer)) this.dotsGL = DotLayer.create(host, this.canvas, () => { this.needDraw = true; });
    this.theme = readTheme(host);
    this.penTheme = { pin: () => '#888', body: '', label: '', value: '', accent: '', font: '', led: ledRgb };
    this.pen = new CanvasPen(this.ctx, this.penTheme);
    this.applyThemeToPen();

    const ro = new ResizeObserver(() => this.resize());
    ro.observe(host);
    this.disposers.push(() => ro.disconnect());
    // View > Interface size on the web (CSS zoom): the host's box in screen px changes even when its CSS size does not
    let zoomSeen = cssZoom.peek();
    this.disposers.push(effect(() => { const z = cssZoom.value; if (z !== zoomSeen) { zoomSeen = z; this.resize(); } }));
    const mo = new MutationObserver(() => { this.theme = readTheme(host); this.applyThemeToPen(); this.colorCache = []; this.markDirty(); });
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-ground', 'data-theme', 'data-vcolor', 'style', 'class'] });
    this.disposers.push(() => mo.disconnect());
    this.bind();
    if (!offscreen) this.disposers.push(C.setLabelDirs(() => new Map(this.ensureGeo().netLabels.map(n => [n.id, n.dir]))));
    // react to state
    this.disposers.push(effect(() => { C.annotations.value; C.netHighlight.value; reducedMotion.value; this.markDirty(); }));
    // View > Live look: re-read the theme (colours of the wires and the GPU layer)
    this.disposers.push(effect(() => { if ((liveLook.value === 'new') !== this.theme.newLook) { this.theme = readTheme(host); this.applyThemeToPen(); this.colorCache = []; this.markDirty(); } }));
    // the values on the probe tags (4 Hz live, or the scope's playhead while paused)
    this.disposers.push(effect(() => { S.readoutFrame.value; this.markDirty(); }));
    // open-pin markers wait for a pause in the edits (drawDiags): redraw once it has passed
    this.disposers.push(C.onChange(e => {
      if (e.kind === 'meta') return;
      this.lastEdit = performance.now();
      clearTimeout(this.openPinTimer);
      this.openPinTimer = setTimeout(() => this.markDirty(), 1600);
    }));
    this.disposers.push(() => clearTimeout(this.openPinTimer));
    // another document (open, tab switch) or sheet ends a wire or drag in progress: a wire started in one tab was
    // finished in the next one, from the first tab's coordinates
    let shown = C.sheetPath.peek().map(r => r.id).join('/');
    this.disposers.push(C.onChange(e => {
      const p = e.path.map(r => r.id).join('/');
      if (e.kind !== 'load' && p === shown) return;
      shown = p;
      this.wireStart = null; this.wireVia = null; this.drag = null; this.tagDrag = null; this.preview = null; this.pendingPreview = null;
      this.markDirty();
    }));
    this.disposers.push(effect(() => { if (C.crossProbe.value) this.canvas.title = pickOnSchematic.value ? 'Click a net or part to pick it' : 'Alt+click a net or part to add its trace'; else this.canvas.removeAttribute('title'); }));
    this.crumbs = document.createElement('div');
    this.crumbs.className = 'bs-crumbs';
    host.appendChild(this.crumbs);
    this.disposers.push(effect(() => this.renderCrumbs(C.sheetPath.value, C.root.value.name)));
    this.disposers.push(effect(() => { C.doc.value; C.selection.value; C.highlights.value; C.tool.value; S.diags.value; C.flash.value; this.markDirty(); }));
    // standing overstress warnings (found in the dynamic layer): a change shows with the next frame even when no dot moves
    this.disposers.push(effect(() => { S.stressDiags.value; this.needDraw = true; }));
    this.disposers.push(effect(() => { const v = C.view.value; if (v !== this.lastView) this.onViewSignal(v); }));
    this.disposers.push(effect(() => { C.fitRequest.value; if (this.w) { this.fit(true); fitSeen = C.fitRequest.peek(); } }));
    this.disposers.push(effect(() => {
      const ai = C.aiCursor.value;
      this.markDirty();
      if (!ai || !C.followAi.peek() || !this.w) return;
      // follow the AI: pan (keep zoom) when its pointer leaves the visible area
      const sx = this.ox + ai.at[0] * G * this.scale, sy = this.oy + ai.at[1] * G * this.scale, m = 60;
      if (sx < m || sy < m || sx > this.w - m || sy > this.h - m) C.view.value = { zoom: this.scale, cx: ai.at[0], cy: ai.at[1], animate: true };
    }));
    this.disposers.push(effect(() => { const t = C.tool.value; this.canvas.style.cursor = t.kind === 'select' ? 'default' : 'crosshair'; if (t.kind !== 'wire' && t.kind !== 'bus') this.wireStart = null; }));
    if ((document as any).fonts?.ready) (document as any).fonts.ready.then(() => { this.geoDoc = null; this.markDirty(); });
    this.minimap = new Minimap(this);
    if (!offscreen) {
      this.legend = new VoltLegend(this);
      // the legend shows, hides or moves with the next frame drawn (also while paused)
      this.disposers.push(effect(() => { liveLook.value; voltLegend.value; energyView.value; this.needDraw = true; }));
      // operating point on the schematic: the switch, and a new run or an edit (which makes the run another circuit's)
      startOpWatch();
      this.disposers.push(effect(() => { opOnSchematic.value; opNow.value; this.markDirty(); }));
    }
    this.resize();
    this.raf = requestAnimationFrame(t => this.loop(t));
  }

  crumbs!: HTMLDivElement;
  renderCrumbs(path: { id: string; name: string }[], rootName: string) {
    const el = this.crumbs;
    if (!path.length) { el.style.display = 'none'; el.innerHTML = ''; return; }
    el.style.display = '';
    const esc = (x: string) => x.replace(/&/g, '&amp;').replace(/</g, '&lt;');
    const items = [{ name: rootName || 'Top' }, ...path];
    el.innerHTML = items.map((p, i) => i < items.length - 1 ? `<button data-l="${i}">${esc(p.name)}</button><span>›</span>` : `<b>${esc(p.name)}</b>`).join('') + `<button class="up" data-l="${path.length - 1}" title="Up one level (Backspace with nothing selected)">Up</button>`;
    el.querySelectorAll('button').forEach(b => b.addEventListener('click', () => C.gotoSheetLevel(+(b as HTMLElement).dataset.l!)));
  }

  destroy() {
    closeMenu();
    cancelAnimationFrame(this.raf);
    this.disposers.forEach(d => d());
    this.minimap?.destroy();
    this.legend?.destroy();
    this.gl?.destroy();
    this.dotsGL?.destroy();
    this.canvas.remove(); this.tip.remove(); this.pinCards?.destroy(); this.faultNotes?.destroy();
  }

  /** Something in the static layer changed: redraw it on the next frame. */
  markDirty() { this.needDraw = true; this.baseDirty = true; this.minimap?.mark(); }
  /** Pan / zoom only: the frame decides whether the cached static layer can be shifted or must be re-rendered. */
  viewChanged() { this.needDraw = true; this.lastPan = performance.now(); this.minimap?.mark(); }

  applyThemeToPen() {
    const T = this.theme;
    Object.assign(this.penTheme, { body: T.body, label: T.label, value: T.value, accent: T.accent, font: T.font });
    this.gl?.setColors({ bg: rgb(T.bg), grid: rgb(T.grid), vneg: T.vneg, vzero: T.vzero, vpos: T.vpos, packed: T.newLook });
  }

  /* ------------------------------------------------------------ view */
  /** The canvases in the host's box. `w` and `h` are screen px (getBoundingClientRect, like the pointer's clientX), the
   *  backing stores screen px * devicePixelRatio (sharp), and the boxes CSS px: the same under the desktop's webview zoom,
   *  smaller by the web app's CSS zoom (View > Interface size), which would otherwise draw them that much too large. */
  resize() {
    const r = this.host.getBoundingClientRect(), d = window.devicePixelRatio || 1;
    const cx = this.w ? (this.w / 2 - this.ox) / this.scale : 0, cy = this.h ? (this.h / 2 - this.oy) / this.scale : 0;
    const had = this.w > 0;
    this.w = Math.max(1, r.width); this.h = Math.max(1, r.height); this.dpr = d;
    this.canvas.width = Math.round(this.w * d); this.canvas.height = Math.round(this.h * d);
    const cw = toCss(this.w) + 'px', ch = toCss(this.h) + 'px';
    this.canvas.style.width = cw; this.canvas.style.height = ch;
    if (this.gl) { this.gl.resize(this.canvas.width, this.canvas.height); this.gl.canvas.style.width = cw; this.gl.canvas.style.height = ch; }
    if (this.dotsGL) { this.dotsGL.resize(this.canvas.width, this.canvas.height); this.dotsGL.canvas.style.width = cw; this.dotsGL.canvas.style.height = ch; }
    if (!this.offscreen) C.viewport.value = { w: this.w, h: this.h };
    if (had) { this.ox = this.w / 2 - cx * this.scale; this.oy = this.h / 2 - cy * this.scale; }
    if (!this.fitted && r.width > 10 && r.height > 10 && !this.offscreen) {
      // a canvas mounted again (Analysis view and back) keeps the view the last one had, unless a document was opened since
      if (viewKept && C.fitRequest.peek() === fitSeen) { const v = C.view.peek(); this.setView(v.zoom, v.cx, v.cy); this.lastView = v; }
      else this.fit(false);
      this.fitted = true; viewKept = true; fitSeen = C.fitRequest.peek();
    }
    this.markDirty();
    // Setting canvas.width above cleared the canvas, and a ResizeObserver runs after this frame's
    // requestAnimationFrame draw and before the paint: without a draw here every frame of a window or pane resize
    // painted an empty schematic. Draw now, once the frame loop runs (tools/qa/resize-blank.mjs).
    if (this.raf && this.fitted) {
      try { this.needDraw = false; this.draw(performance.now()); } catch (e) { this.needDraw = true; console.error(e); }
    }
  }
  /** Ink of text notes (plain / explanatory) for the in-place note editor, as drawBase draws them. */
  textInk() { const T = this.theme; return { text: T.label, explain: T.value, font: T.font, accent: T.accent }; }
  toWorld(sx: number, sy: number): [number, number] { return [(sx - this.ox) / this.scale, (sy - this.oy) / this.scale]; }
/** A wire the user drew by hand: exactly where drawn (straight or the L they chose), joined to every pin and wire it
   *  lies on. Shorting a part or joining two named nets is allowed (the engine reports a shorted part, joined names are
   *  reported here). Re-routes of moved parts and dragged wire ends keep avoiding other pins. */
  drawWire(a: Pt, b: Pt) {
    const before = C.doc.peek();
    C.applyOps(drawnWireOp(a, b, this.wireVia));
    C.noteJoinedNames(before, C.doc.peek());
  }
  /** Anchor of a part being placed so that the middle of its pins lands on the pointer's grid point `mouse`. */
  placeAnchor(t: { rot: number; mirror: boolean }, proto: any, mouse: Pt): Pt {
    try { return partAnchor(placePartPins(proto, [0, 0], { r: t.rot, m: t.mirror }), mouse); } catch { return mouse; }
  }
    snap(sx: number, sy: number): Pt { const [x, y] = this.toWorld(sx, sy); return [Math.round(x / G), Math.round(y / G)]; }
  writeView() {
    const v = { zoom: this.scale, cx: (this.w / 2 - this.ox) / this.scale / G, cy: (this.h / 2 - this.oy) / this.scale / G };
    this.lastView = v;
    if (!this.offscreen) C.view.value = v;
  }
  onViewSignal(v: { zoom: number; cx: number; cy: number; animate?: boolean }) {
    this.lastView = v;
    if (!this.w) return;
    const cur = { zoom: this.scale, cx: (this.w / 2 - this.ox) / this.scale / G, cy: (this.h / 2 - this.oy) / this.scale / G };
    if (v.animate) this.anim = { from: cur, to: { zoom: v.zoom, cx: v.cx, cy: v.cy }, t0: performance.now(), dur: 350 };
    else this.setView(v.zoom, v.cx, v.cy);
    this.fitted = true;
    this.markDirty();
  }
  setView(zoom: number, cx: number, cy: number) {
    this.scale = zoom;
    this.ox = this.w / 2 - cx * G * zoom;
    this.oy = this.h / 2 - cy * G * zoom;
  }
  fit(animate: boolean) {
    const geo = this.ensureGeo();
    const b = geo.bounds;
    if (!b || !this.w) { this.setView(1, 20, 10); this.writeView(); return; }
    const pad = 40;
    // the voltage legend's strip at the right edge stays clear of the fitted circuit
    const rr = this.legend?.reserve() ?? 0;
    // capped where 11 px label text reaches about 14 px: a tiny circuit used to fill the window at 2.4x
    const zoom = Math.max(MIN_ZOOM, Math.min(FIT_MAX_ZOOM, (this.w - pad * 2 - rr) / Math.max(40, b[2] - b[0]), (this.h - pad * 2) / Math.max(40, b[3] - b[1])));
    const cx = (b[0] + b[2]) / 2 / G + rr / 2 / (G * zoom), cy = (b[1] + b[3]) / 2 / G;
    if (animate) { C.view.value = { zoom, cx, cy, animate: true }; }
    else { this.setView(zoom, cx, cy); this.writeView(); }
    this.markDirty();
  }

  /* ------------------------------------------------------------ geometry */
  measure = (t: string, weight: number, size: number) => {
    const c = this.ctx;
    c.font = `${weight} ${size}px ${this.theme.font}`;
    return c.measureText(t).width;
  };
  ensureGeo(): Geometry {
    const d = C.doc.peek();
    // a floating input gets a warning line in its part's label (W_FLOATING_INPUT): room for it is part of the layout
    const warn = floatLabels(viewDiags(S.diags.peek(), C.root.peek(), C.sheetPath.peek()));
    if (this.geoDoc !== d || !this.geo || this.geo.warn !== warn) {
      this.ctx.save(); this.ctx.setTransform(1, 0, 0, 1, 0, 0);
      // parameter-only edits (slider drags) patch the changed parts instead of re-placing every label of the sheet
      const patched = this.geo && this.geoDoc ? patchGeometry(this.geo, this.geoDoc, d, this.measure, warn) : null;
      this.geo = patched || buildGeometry(d, this.measure, this.geo, warn);
      // after the last patch (the slider stopped) one full build re-places the labels the patches only stretched
      clearTimeout(this.geoRefine);
      if (patched) this.geoRefine = setTimeout(() => { if (this.geoDoc === C.doc.peek()) { this.geoDoc = null; this.markDirty(); } }, 300);
      this.ctx.restore();
      this.geoDoc = d;
      if (this.wirePos.length !== d.wires.length) this.wirePos = new Float64Array(d.wires.length);
      this.wireIndex = new Map(d.wires.map((w, i) => [wireId(w), i]));
    }
    return this.geo;
  }

  /* ------------------------------------------------------------ loop */
  loop(now: number) {
    this.raf = requestAnimationFrame(t => this.loop(t));
    const dtw = Math.min(0.05, Math.max(0, (now - this.last) / 1000));
    this.last = now;
    const f = S.frame.peek();
    const running = S.running.peek();
    const halted = S.halted.peek();
    const live = running && !halted;
    if (f && f.seq !== this.lastSeq) {
      this.lastSeq = f.seq;
      // paused (a scrub, a step) or halted: every frame is drawn, as always. Running: only a frame that differs visibly from the drawn one
      if (!live) { this.needDraw = true; if (!running) this.baseDirty = true; }
      else if (!this.liveDirty && this.dmg.changed(f)) { this.liveDirty = true; this.liveBase = true; }
    }
    if (!running && this.liveBase) { this.liveBase = false; this.baseDirty = true; this.needDraw = true; }
    if (live && f && !reducedMotion.peek()) {
      // the dot animation ticks at DOT_TICK_MS of real time (display rate when a dot needs it): position follows real time as before
      this.dotAcc = Math.min(0.05, this.dotAcc + dtw);
      if (this.dotAcc * 1000 >= DOT_TICK_MS || this.dotFast || this.legacyDraw) {
        const dt = this.dotAcc; this.dotAcc = 0;
        let moved: boolean;
        if (energyView.peek()) { this.energyPhase += dt * 46; moved = true; } else moved = this.advanceDots(dt);
        if (moved) { if (this.dotsOk && !energyView.peek()) this.dotsDue = true; else this.needDraw = true; }
      }
    } else this.dotAcc = 0;
    if (live && this.legacyDraw) { this.needDraw = true; this.liveBase = true; }
    if (live && this.liveDirty) {
      // the wire colours (GPU) at the tick rate; the cached layer (pin colours, symbol states) at its own 25 / 10 Hz
      if (now - this.lastDrawAt >= DOT_TICK_MS) { if (this.glOn) this.wiresDue = true; else this.needDraw = true; }
    }
    if (live && this.liveBase && now - this.baseAt > (this.glOn && this.baseMs > 4 ? 100 : 40)) this.needDraw = true;
    // a part over its power rating pulses, at 30 fps at most (the dynamic layer only: the cached static layer is not redrawn for it)
    if (energyView.peek() && now - this.epAt > 300) { this.epAt = now; this.placeEnergyPanel(); }
    if ((this.over.length || this.stressIdx.length) && !reducedMotion.peek() && now - this.pulseAt >= 30) { this.pulseAt = now; this.needDraw = true; }
    if (this.anim) {
      const k = Math.min(1, (now - this.anim.t0) / this.anim.dur), e = 1 - Math.pow(1 - k, 3);
      const a = this.anim.from, b = this.anim.to;
      this.setView(a.zoom * Math.pow(b.zoom / a.zoom, e), a.cx + (b.cx - a.cx) * e, a.cy + (b.cy - a.cy) * e);
      if (k >= 1) { this.anim = null; this.writeView(); }
      this.viewChanged();
    }
    const fl = C.flash.peek();
    if (fl) { if (now > fl.until) C.flash.value = null; this.markDirty(); }
    const ai = C.aiCursor.peek();
    if (ai) {
      const tx = ai.at[0] * G, ty = ai.at[1] * G;
      if (!this.aiPos) this.aiPos = [tx, ty];
      const dx = tx - this.aiPos[0], dy = ty - this.aiPos[1];
      if (Math.abs(dx) + Math.abs(dy) > 0.3) { const k = 1 - Math.exp(-dtw * 10); this.aiPos[0] += dx * k; this.aiPos[1] += dy * k; this.needDraw = true; }
    } else this.aiPos = null;
    // a pan / zoom just paused: one more frame re-renders the cached layer crisp at the final view
    if (this.lastPan && now - this.lastPan > 160 && (this.baseView.scale !== this.scale || this.baseView.ox !== this.ox || this.baseView.oy !== this.oy)) { this.lastPan = 0; this.needDraw = true; this.baseDirty = true; }
    // moving or resting again: the frame switches between one Canvas2D layer and the GPU layers, so the cached layer is re-rendered
    const moving = canvas2dWhileMoving(!!this.gl, this.lastPan, now);
    if (moving !== this.moving) { this.moving = moving; this.baseDirty = true; this.needDraw = true; }
    if (C.highlights.peek()) this.needDraw = true; // pulsing (the base layer redraws while a highlight exists)
    if (this.pendingPreview) {
      const pp = this.pendingPreview;
      this.pendingPreview = null;
      if (this.drag?.kind === 'move') { this.updatePreview(pp.ids, pp.dx, pp.dy); this.needDraw = true; }
    }
    if (this.needDraw) {
      this.needDraw = false;
      const t0 = performance.now();
      this.draw(now);
      this.drawMs = this.drawMs * 0.9 + 0.1 * (performance.now() - t0);
      this.fpsN++;
    } else if (this.dotsDue || this.wiresDue) {
      const t0 = performance.now();
      this.drawLive(now);
      this.drawMs = this.drawMs * 0.9 + 0.1 * (performance.now() - t0);
      this.fpsN++;
    }
    this.fpsT += dtw;
    if (this.fpsT >= 0.5) { S.reportFps(Math.round(this.fpsN / this.fpsT)); this.fpsN = 0; this.fpsT = 0; }
  }

  /** Move the dots of what is in view by `dtw` s of real time. Returns true when a dot that is drawn (|I| above I_MIN) moved.
   *  Sets dotFast when a dot is so fast that one 60 Hz tick would hit the per-frame cap (looks.ts DOT_CAP): the ticks then
   *  follow the display rate, as they always did, so a fast current looks exactly as before. */
  advanceDots(dtw: number): boolean {
    const f = S.frame.peek();
    if (!f) return false;
    // dots are drawn above 0.3 zoom and only in view: only those move (a dot out of view needs no continuity)
    if (this.scale <= 0.3) { this.dotFast = false; return false; }
    const geo = this.ensureGeo();
    const m = currentSpeed.peek(), k = 260 * m;
    // New look: nearly even speed, faster from about 1 A, at most 0.4 of the dot spacing per frame (looks.ts)
    const nl = this.theme.newLook, cap = nl ? DOT_CAP : 11;
    let fastest = 0, moved = false;
    const mv = (i: number) => {
      if (!i || !isFinite(i)) return 0;
      const a = Math.abs(i), sp = nl ? dotSpeed(i) * m : Math.sqrt(a) * k;
      if (sp > fastest) fastest = sp;
      if (a > I_MIN) moved = true;
      return Math.sign(i) * Math.min(cap, sp * dtw);
    };
    const wi = f.wireI, wires = C.doc.peek().wires;
    const [gx0, gy0] = this.toWorld(0, 0), [gx1, gy1] = this.toWorld(this.w, this.h);
    const vx0 = gx0 - 40, vy0 = gy0 - 40, vx1 = gx1 + 40, vy1 = gy1 + 40;
    const n = Math.min(this.wirePos.length, wi.length, wires.length);
    for (let i = 0; i < n; i++) {
      const w = wires[i];
      if (Math.max(w[0], w[2]) * G < vx0 || Math.min(w[0], w[2]) * G > vx1 || Math.max(w[1], w[3]) * G < vy0 || Math.min(w[1], w[3]) * G > vy1) continue;
      this.wirePos[i] += mv(wi[i]);
    }
    for (const g of partsInView(geo, [vx0, vy0, vx1, vy1])) {
      const pi = f.pinI[g.idx];
      if (!pi) continue;
      for (const d of g.dots) d.pos += mv(pi[d.pin]);
    }
    // a tick of up to 20 ms (60 Hz with a margin) must stay under the cap
    this.dotFast = fastest * 0.02 > cap;
    return moved;
  }

  /* ------------------------------------------------------------ colours */
  vcol(v: number): string {
    if (!isFinite(v)) return this.theme.vzeroStr;
    if (this.theme.newLook) {
      const p = voltPacked(v, this.theme.light, zeroFor(this.theme.light));
      let c = this.newColCache.get(p);
      if (c === undefined) { c = packedCss(p); this.newColCache.set(p, c); }
      return c;
    }
    const vr = C.doc.peek().sim.vRange || 10;
    const r = Math.max(-1, Math.min(1, v / vr));
    const q = Math.round((r + 1) * 64);
    let c = this.colorCache[q];
    if (!c) {
      const T = this.theme, rr = q / 64 - 1, to = rr >= 0 ? T.vpos : T.vneg, k = Math.abs(rr);
      c = this.colorCache[q] = 'rgb(' + [0, 1, 2].map(i => Math.round(T.vzero[i] + (to[i] - T.vzero[i]) * k)).join(',') + ')';
    }
    return c;
  }

  /* ------------------------------------------------------------ draw */
  /** Frame: blit the cached static layer, then current dots, placement overlays, the AI pointer and the tooltip. */
  draw(now: number) {
    const T = this.theme, d = this.dpr, s = this.scale;
    const running = S.running.peek() && !S.halted.peek();
    // the static layer is rendered with an overscan margin (OVERSCAN css px on every side): panning inside the
    // margin only shifts the cached bitmap; a zoom, an edit or leaving the margin re-renders it
    const M = OVERSCAN;
    const W = this.canvas.width + Math.round(2 * M * d), H = this.canvas.height + Math.round(2 * M * d);
    if (this.base.width !== W || this.base.height !== H) { this.base.width = W; this.base.height = H; this.baseDirty = true; }
    const bv = this.baseView;
    const shiftX = this.ox - bv.ox, shiftY = this.oy - bv.oy;
    const k = this.scale / bv.scale;
    // during a zoom gesture the cached layer is drawn scaled while it stays within 0.8x to 1.25x of its zoom
    // (re-rendered when the gesture leaves that range or pauses), so wheel / pinch zoom stays smooth on big sheets
    const zooming = k !== 1 && now - this.lastPan < 150 && k > 0.8 && k < 1.25 && !this.baseDirty && this.preview === null;
    const viewMoved = (bv.scale !== this.scale && !zooming) || Math.abs(shiftX) > M - 2 || Math.abs(shiftY) > M - 2;
    // a pan that stopped on a fractional device pixel gets a crisp re-render once it is idle
    const blurry = (bv.scale !== this.scale || Math.abs(shiftX * d - Math.round(shiftX * d)) > 0.01 || Math.abs(shiftY * d - Math.round(shiftY * d)) > 0.01) && now - this.lastPan > 150;
    // while running, the cached layer re-renders for pin colours and live symbol states: 25 Hz, or 10 Hz when the
    // GPU draws the wires and one re-render is expensive (big sheets)
    const liveEvery = this.glOn && this.baseMs > 4 ? 100 : 40;
    if (this.baseDirty || viewMoved || blurry || (running && this.liveBase && now - this.baseAt > liveEvery) || C.highlights.peek() || C.flash.peek()) {
      const keep = { ctx: this.ctx, w: this.w, h: this.h, ox: this.ox, oy: this.oy };
      this.ctx = this.baseCtx; this.pen.ctx = this.baseCtx;
      this.w += 2 * M; this.h += 2 * M; this.ox += M; this.oy += M;
      const tb = performance.now();
      try { this.drawBase(now); } finally { Object.assign(this, keep); this.pen.ctx = keep.ctx; }
      this.baseMs = this.baseMs * 0.9 + 0.1 * (performance.now() - tb);
      this.baseDirty = false; this.baseAt = now; this.liveBase = false;
      this.baseView = { ox: this.ox, oy: this.oy, scale: this.scale };
    }
    const ctx = this.ctx;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    // copy only the visible window of the overscanned layer (same pixel count as the canvas)
    const at = blitPlacement(this.ox, this.oy, this.scale, this.baseView, M, d);
    const cw = this.canvas.width, chh = this.canvas.height;
    // (the base layer is never 0-sized: it has the overscan margin on every side, so its drawImage cannot throw)
    const glOn = this.glOn;
    if (glOn) ctx.clearRect(0, 0, cw, chh);
    if (at.scaled) {
      const kk = this.scale / this.baseView.scale;
      if (!glOn) { ctx.fillStyle = T.bg; ctx.fillRect(0, 0, cw, chh); }
      ctx.setTransform(kk, 0, 0, kk, d * this.ox - d * (this.baseView.ox + M) * kk, d * this.oy - d * (this.baseView.oy + M) * kk);
      ctx.drawImage(this.base, 0, 0);
      ctx.setTransform(1, 0, 0, 1, 0, 0);
    } else ctx.drawImage(this.base, at.sx, at.sy, cw, chh, 0, 0, cw, chh);
    // the rest of the frame (GPU wires and dots, Canvas2D overlays) at the origin the blitted symbols show, rounded to
    // the device pixel like them (blit.ts): at the exact view the wires slid against the pins while panning
    const view = { ox: this.ox, oy: this.oy };
    this.shown = { ox: at.ox, oy: at.oy, viewOx: view.ox, viewOy: view.oy, scale: s };
    this.ox = at.ox; this.oy = at.oy;
    try { this.drawTop(now, glOn); } finally { this.ox = view.ox; this.oy = view.oy; }
  }

  /** The frame above the blitted static layer; this.ox / oy are the origin the layer shows (draw). */
  drawTop(now: number, glOn: boolean) {
    const T = this.theme, d = this.dpr, s = this.scale, ctx = this.ctx;
    const main = C.doc.peek();
    const mainGeo = this.ensureGeo();
    const pv = this.preview;
    const doc = pv ? pv.doc : main;
    const geo = pv ? pv.geo : mainGeo;
    const f = S.frame.peek();
    // while the view moves the Canvas2D layer is opaque and draws the wires itself; the GPU layer under it keeps drawing
    // them anyway, so it is current (not the view before the pan) when the view rests and it shows again
    if (glOn || (this.moving && this.gl && !this.gl.lost && !this.exportOpts)) this.drawGL(doc, pv ? pv.topo : C.topology.peek(), f);
    const [gx0, gy0] = this.toWorld(0, 0), [gx1, gy1] = this.toWorld(this.w, this.h);
    const vx0 = gx0 - 40, vy0 = gy0 - 40, vx1 = gx1 + 40, vy1 = gy1 + 40;
    const visible = (r: Rect) => r[2] >= vx0 && r[0] <= vx1 && r[3] >= vy0 && r[1] <= vy1;
    ctx.setTransform(d * s, 0, 0, d * s, d * this.ox, d * this.oy);
    ctx.lineCap = 'square'; ctx.lineJoin = 'miter';
    // New look current dots on the GPU layer above (dotsgl.ts) when it works; else Canvas2D, as before
    const energy = !!f && !pv && energyView.peek();
    const gpuDots = !!(f && !this.legacyDraw && this.dotsGL && !this.dotsGL.lost && glOn && !energy && s > 0.3 && !pv && T.newLook && !reducedMotion.peek());
    if (gpuDots) this.drawDotsGL(f!, d); else this.dotsGL?.clear();
    this.dotsOk = gpuDots;
    if (energy) this.drawEnergy(ctx, doc, geo, visible, vx0, vx1, vy0, vy1);
    else if (f && s > 0.3 && !pv && reducedMotion.peek()) this.drawArrows(ctx, doc, geo, f, visible, vx0, vx1, vy0, vy1);
    else if (f && s > 0.3 && !pv && T.newLook) { if (!gpuDots) this.drawNewDots(ctx, doc, geo, f, visible, vx0, vx1, vy0, vy1); }
    else if (f && s > 0.3 && !pv) {
      ctx.fillStyle = T.dot; ctx.beginPath();
      const S2 = 16;
      const IMIN = 1e-9;
      doc.wires.forEach((w, i) => {
        if (!(Math.abs(f.wireI[i]) > IMIN)) return;
        const ax = w[0] * G, ay = w[1] * G, bx = w[2] * G, by = w[3] * G;
        if (Math.max(ax, bx) < vx0 || Math.min(ax, bx) > vx1 || Math.max(ay, by) < vy0 || Math.min(ay, by) > vy1) return;
        const len = Math.hypot(bx - ax, by - ay); if (len < 1) return;
        const ux = (bx - ax) / len, uy = (by - ay) / len;
        for (let t = ((this.wirePos[i] % S2) + S2) % S2; t < len; t += S2) ctx.rect(ax + ux * t - 2, ay + uy * t - 2, 4, 4);
      });
      for (const g of geo.parts) {
        if (!visible(g.hit)) continue;
        const pi = f.pinI[g.idx];
        for (const dp of g.dots) {
          if (!pi || !(Math.abs(pi[dp.pin]) > IMIN)) continue;
          const pts = dp.pts;
          let t = ((dp.pos % S2) + S2) % S2, seg = 0, segStart = 0;
          let segLen = Math.hypot(pts[2] - pts[0], pts[3] - pts[1]);
          for (; t < dp.len; t += S2) {
            if (dp.skip && t > dp.skip[0] && t < dp.skip[1]) continue;
            while (t > segStart + segLen && seg < pts.length / 2 - 2) { segStart += segLen; seg++; segLen = Math.hypot(pts[seg * 2 + 2] - pts[seg * 2], pts[seg * 2 + 3] - pts[seg * 2 + 1]); }
            const u = segLen ? (t - segStart) / segLen : 0;
            const x = pts[seg * 2] + (pts[seg * 2 + 2] - pts[seg * 2]) * u, y = pts[seg * 2 + 1] + (pts[seg * 2 + 3] - pts[seg * 2 + 1]) * u;
            ctx.rect(x - 2, y - 2, 4, 4);
          }
        }
      }
      ctx.fill();
    }

    if (!pv) this.drawOverPower(ctx, doc, geo, now, visible);
    // overlays
    this.drawOverlays(doc, geo);

    // AI cursor (screen space)
    const ai = C.aiCursor.peek();
    if (ai && this.aiPos) {
      ctx.setTransform(d, 0, 0, d, 0, 0);
      const x = this.ox + this.aiPos[0] * s, y = this.oy + this.aiPos[1] * s;
      ctx.fillStyle = T.ai; ctx.strokeStyle = T.bg; ctx.lineWidth = 1.5;
      ctx.beginPath(); ctx.moveTo(x, y); ctx.lineTo(x, y + 17); ctx.lineTo(x + 4.5, y + 13); ctx.lineTo(x + 8, y + 20); ctx.lineTo(x + 10.5, y + 19); ctx.lineTo(x + 7, y + 12); ctx.lineTo(x + 12.5, y + 12); ctx.closePath();
      ctx.fill(); ctx.stroke();
      const text = ai.action ? `${ai.name} · ${ai.action}` : ai.name;
      ctx.font = `600 11px ${T.font}`;
      const tw = ctx.measureText(text).width;
      ctx.fillStyle = T.ai;
      const bx = x + 14, by = y + 18;
      ctx.beginPath(); (ctx as any).roundRect ? (ctx as any).roundRect(bx, by, tw + 14, 18, 9) : ctx.rect(bx, by, tw + 14, 18); ctx.fill();
      ctx.fillStyle = '#FFFFFF'; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
      ctx.fillText(text, bx + 7, by + 9.5);
    }
    this.legend?.mark(this.updateTip(doc, geo));
    this.pinCards?.place(doc, geo);
    this.faultNotes?.place(doc, geo);
    this.minimap?.draw(mainGeo);
    this.legend?.sync();
    // the frame on screen is this one: the next visible change is measured from it
    if (f) this.dmg.capture(f);
    this.liveDirty = false; this.dotsDue = false; this.wiresDue = false; this.lastDrawAt = now; this.drawStats.full++;
  }

  /** The current dots of this frame on the GPU layer above the canvas. */
  drawDotsGL(f: S.LiveFrame, dpr: number) {
    const L = this.dotsGL!;
    const segs = L.setSegs(C.doc.peek(), this.ensureGeo(), G);
    if (this.dotDyn.length < segs.n * 2) { this.dotDyn = new Float32Array(segs.n * 2); this.dotBins = new Float32Array(segs.n); this.dotBinSeq = -1; }
    const fresh = this.dotBinSeq !== f.seq || this.dotSegs !== segs;
    this.dotBinSeq = f.seq; this.dotSegs = segs;
    const any = fillDyn(segs, f, this.wirePos, this.dotDyn, this.dotBins, fresh);
    const [core, edge] = this.theme.light ? DOT_INK_LIGHT : DOT_INK_DARK;
    L.draw({ scale: this.scale, ox: this.ox, oy: this.oy, dpr }, this.dotDyn, any, core, edge);
  }

  /** A dot tick and / or a visible change of the wire colours, with nothing else to draw: only the GPU layers are redrawn
   *  (the dots above the canvas, the wires, grid and junctions below it). The Canvas2D layer in between is untouched. */
  drawLive(now: number) {
    const f = S.frame.peek();
    // the Canvas2D layer is the last full frame's: the GPU layers keep the origin it was drawn at (draw, blit.ts)
    const sh = this.shown, view = { ox: this.ox, oy: this.oy };
    if (sh.viewOx === view.ox && sh.viewOy === view.oy && sh.scale === this.scale) { this.ox = sh.ox; this.oy = sh.oy; }
    try { this.drawLiveLayers(now, f); } finally { this.ox = view.ox; this.oy = view.oy; }
  }
  drawLiveLayers(now: number, f: S.LiveFrame | null) {
    if (this.wiresDue && f && this.glOn) {
      const pv = this.preview;
      this.drawGL(pv ? pv.doc : C.doc.peek(), pv ? pv.topo : C.topology.peek(), f);
      this.dmg.capture(f); this.liveDirty = false; this.drawStats.wires++;
    }
    if (this.dotsDue && f && this.dotsOk && this.dotsGL && !this.dotsGL.lost) { this.drawDotsGL(f, this.dpr); this.drawStats.dots++; }
    this.dotsDue = false; this.wiresDue = false; this.lastDrawAt = now;
  }

  /** GPU layer: background, grid, wires coloured by the voltage of their net, junction dots (same colours and LOD as drawBase). */
  drawGL(doc: BscDoc, topo: Topology, f: S.LiveFrame | null) {
    const gl = this.gl!;
    const wires = doc.wires;
    gl.setWires(wires, () => { const a = new Float32Array(wires.length * 4); wires.forEach((w, i) => { a.set([w[0] * G, w[1] * G, w[2] * G, w[3] * G], i * 4); }); return a; });
    if (this.glVals.length < wires.length) this.glVals = new Float32Array(wires.length);
    const vals = this.glVals, vr = C.doc.peek().sim.vRange || 10;
    const UNKNOWN = 1e9;
    const nv = f ? f.nodeV : null, nop = f ? f.netOfPoint : null;
    // New look: the value sent is the colour itself (packed 0xRRGGBB), one table look-up per net per frame
    let pv: Float32Array | null = null;
    if (this.theme.newLook && nv) {
      const light = this.theme.light, zero = zeroFor(light);
      if (this.glNetVals.length < nv.length) this.glNetVals = new Float32Array(nv.length);
      pv = this.glNetVals;
      // the engine's node array can be refilled in place: the frame's seq tells a new frame
      if (this.glNetKey.nv !== nv || this.glNetKey.seq !== f!.seq || this.glNetKey.light !== light || this.glNetKey.bg !== this.theme.bg) {
        this.glNetKey = { nv, seq: f!.seq, light, bg: this.theme.bg };
        for (let n = 0; n < nv.length; n++) { const v = nv[n]; pv[n] = isFinite(v) ? voltPacked(v, light, zero) : UNKNOWN; }
      }
    }
    if (nop && (this.glNets.wires !== wires || this.glNets.nop !== nop)) {
      const a = new Int32Array(wires.length), b = new Int32Array(wires.length);
      wires.forEach((w, i) => { a[i] = netAt(nop, w[0], w[1]); b[i] = netAt(nop, w[2], w[3]); });
      this.glNets = { wires, nop, a, b };
    }
    for (let i = 0; i < wires.length; i++) {
      let v = NaN, n = -1;
      if (nv && nop) { const na = this.glNets.a[i], nb = this.glNets.b[i]; if (na >= 0) { v = nv[na]; n = na; } if (!isFinite(v) && nb >= 0) { v = nv[nb]; n = nb; } }
      vals[i] = !isFinite(v) ? UNKNOWN : pv ? pv[n] : v / vr;
    }
    // junctions (skipped at the box level of detail, like drawBase)
    const px = G * this.scale;
    const js = px < LOD_BOX_PX ? [] : topo.junctions;
    gl.setJunctions(js, () => { const a = new Float32Array(js.length * 2); js.forEach((j, i) => { a[2 * i] = j[0] * G; a[2 * i + 1] = j[1] * G; }); return a; });
    if (this.glJVals.length < js.length) this.glJVals = new Float32Array(js.length);
    if (nop && (this.glJ.key !== js || this.glJ.nop !== nop)) this.glJ = { key: js, nop, nets: Int32Array.from(js, j => netAt(nop, j[0], j[1])) };
    for (let i = 0; i < js.length; i++) { const n = nv && nop ? this.glJ.nets[i] : -1; const v = n >= 0 ? nv![n] : NaN; this.glJVals[i] = !isFinite(v) ? UNKNOWN : pv ? pv[n] : v / vr; }
    const step = px >= 9 ? 1 : px >= 2.5 ? 5 : 25;
    gl.draw({ scale: this.scale, ox: this.ox, oy: this.oy, dpr: this.dpr }, vals, this.glJVals, { pitch: px * step, size: px >= 9 ? 1.5 : 1.2 });
  }

  /** The user's view as one canvas (GPU layer under the Canvas2D layer), for screenshots. */
  viewCanvas(): HTMLCanvasElement {
    if (!this.glOn) return this.canvas;
    // redraw now: the WebGL drawing buffer is only readable in the task that drew it
    this.draw(performance.now());
    const c = document.createElement('canvas');
    c.width = this.canvas.width; c.height = this.canvas.height;
    const x = c.getContext('2d')!;
    // drawImage of a canvas with no width or height throws (InvalidStateError): a collapsed editor has nothing to copy
    const has = (v: { width: number; height: number }) => v.width > 0 && v.height > 0;
    if (!has(c)) return c;
    if (has(this.gl!.canvas)) x.drawImage(this.gl!.canvas, 0, 0);
    x.drawImage(this.canvas, 0, 0);
    if (this.dotsGL && !this.dotsGL.lost && this.dotsGL.visible && has(this.dotsGL.canvas)) x.drawImage(this.dotsGL.canvas, 0, 0);
    return c;
  }

  exportOpts: { live: boolean; background?: string; diagnostics?: boolean; pinCards?: boolean } | null = null;
  /** pinned live values cards (editor/pinCards.ts); none in an offscreen editor */
  pinCards: PinCards | null = null;
  /** notes on failed parts of the live view; none in an offscreen editor */
  faultNotes: FaultNotes | null = null;
  /** Pinned live values cards drawn on the export (world px), or with `draw` false only their box. */
  exportCards(ctx: CanvasRenderingContext2D, geo: Geometry, f: S.LiveFrame | null, draw: boolean) {
    const T = this.theme;
    return drawCardsCanvas(ctx, C.doc.peek(), geo, f, 1, { surface: T.surface, rule: T.rule, text: T.text, muted: T.muted, ok: `rgb(${T.vpos.join(',')})`, font: T.font }, draw);
  }
  /** Render the whole open sheet into a target context (canvas or SvgContext) for export. Returns the size used. */
  renderExport(target: any, opts: { scale?: number; margin?: number; live?: boolean; background?: string; diagnostics?: boolean; pinCards?: boolean; theme?: 'current' | 'light' | 'dark' } = {}, measureOnly = false): { w: number; h: number } {
    const geo = this.ensureGeo();
    let b = geo.bounds || [0, 0, 400, 300];
    if (opts.pinCards) {
      // the cards stretch the picture: their boxes measured on a scratch canvas
      const cb = this.exportCards(document.createElement('canvas').getContext('2d')!, geo, S.readoutFrame.peek(), false);
      if (cb) b = [Math.min(b[0], cb[0]), Math.min(b[1], cb[1]), Math.max(b[2], cb[2]), Math.max(b[3], cb[3])];
    }
    const sc = opts.scale ?? 1, m = (opts.margin ?? 20) * sc;
    const w = Math.ceil((b[2] - b[0]) * sc + 2 * m), h = Math.ceil((b[3] - b[1]) * sc + 2 * m);
    if (measureOnly) return { w, h };
    const keep = { ctx: this.ctx, w: this.w, h: this.h, ox: this.ox, oy: this.oy, scale: this.scale, dpr: this.dpr, theme: this.theme, cache: this.colorCache };
    if (opts.theme && opts.theme !== 'current') {
      // an export in Dark or Light uses that base's own colours, not a Graphite, Slate or Gray variant (data-theme off meanwhile)
      const el = document.documentElement, prev = el.getAttribute('data-ground'), prevTheme = el.getAttribute('data-theme');
      el.setAttribute('data-ground', opts.theme); el.removeAttribute('data-theme');
      this.theme = readTheme(this.host);
      if (prev === null) el.removeAttribute('data-ground'); else el.setAttribute('data-ground', prev);
      if (prevTheme !== null) el.setAttribute('data-theme', prevTheme);
      this.applyThemeToPen(); this.colorCache = [];
    }
    this.ctx = target; this.pen.ctx = target;
    this.w = w; this.h = h; this.scale = sc; this.dpr = 1;
    this.ox = m - b[0] * sc; this.oy = m - b[1] * sc;
    this.exportOpts = { live: opts.live ?? true, background: opts.background, diagnostics: opts.diagnostics, pinCards: opts.pinCards };
    try { this.drawBase(performance.now()); }
    finally {
      this.exportOpts = null;
      Object.assign(this, { ctx: keep.ctx, w: keep.w, h: keep.h, ox: keep.ox, oy: keep.oy, scale: keep.scale, dpr: keep.dpr, theme: keep.theme, colorCache: keep.cache });
      // a Light export retuned the light live-look colours to #FAFAFA: back to the canvas on screen (Gray's #E6E6E6)
      if (opts.theme && opts.theme !== 'current' && document.documentElement.dataset.ground === 'light') setLightCanvas(rgb(keep.theme.bg));
      this.pen.ctx = keep.ctx; this.applyThemeToPen(); this.markDirty();
    }
    return { w, h };
  }

  /** New look current dots: round dots that stretch into dashes and brighten with the current (looks.ts), constant
   *  spacing. Batched in DOT_BINS size bins: per bin one outline stroke and one core stroke. */
  dotBuf: number[][] = Array.from({ length: DOT_BINS }, () => []);
  drawNewDots(ctx: CanvasRenderingContext2D, doc: BscDoc, geo: Geometry, f: any, visible: (r: Rect) => boolean, vx0: number, vx1: number, vy0: number, vy1: number) {
    const buf = this.dotBuf, S2 = DOT_SPACING;
    for (const b of buf) b.length = 0;
    doc.wires.forEach((w, i) => {
      const cur = f.wireI[i];
      if (!(Math.abs(cur) > I_MIN)) return;
      const ax = w[0] * G, ay = w[1] * G, bx = w[2] * G, by = w[3] * G;
      if (Math.max(ax, bx) < vx0 || Math.min(ax, bx) > vx1 || Math.max(ay, by) < vy0 || Math.min(ay, by) > vy1) return;
      const len = Math.hypot(bx - ax, by - ay); if (len < 1) return;
      const ux = (bx - ax) / len, uy = (by - ay) / len, a = buf[dotBin(cur)];
      for (let t = ((this.wirePos[i] % S2) + S2) % S2; t < len; t += S2) a.push(ax + ux * t, ay + uy * t, ux, uy);
    });
    for (const g of geo.parts) {
      if (!visible(g.hit)) continue;
      const pi = f.pinI[g.idx];
      for (const dp of g.dots) {
        const cur = pi ? pi[dp.pin] : 0;
        if (!(Math.abs(cur) > I_MIN)) continue;
        const pts = dp.pts, a = buf[dotBin(cur)];
        let t = ((dp.pos % S2) + S2) % S2, seg = 0, segStart = 0;
        let segLen = Math.hypot(pts[2] - pts[0], pts[3] - pts[1]);
        for (; t < dp.len; t += S2) {
          if (dp.skip && t > dp.skip[0] && t < dp.skip[1]) continue;
          while (t > segStart + segLen && seg < pts.length / 2 - 2) { segStart += segLen; seg++; segLen = Math.hypot(pts[seg * 2 + 2] - pts[seg * 2], pts[seg * 2 + 3] - pts[seg * 2 + 1]); }
          const u = segLen ? (t - segStart) / segLen : 0;
          const dx = pts[seg * 2 + 2] - pts[seg * 2], dy = pts[seg * 2 + 3] - pts[seg * 2 + 1];
          a.push(pts[seg * 2] + dx * u, pts[seg * 2 + 1] + dy * u, segLen ? dx / segLen : 1, segLen ? dy / segLen : 0);
        }
      }
    }
    const [core, edge] = this.theme.light ? DOT_INK_LIGHT : DOT_INK_DARK;
    ctx.lineCap = 'round';
    for (let b = 0; b < DOT_BINS; b++) {
      const a = buf[b]; if (!a.length) continue;
      const p = dotShape(binLevel(b));
      const half = Math.max(0, (p.length - p.width) / 2) + 0.01;
      ctx.beginPath();
      for (let k = 0; k < a.length; k += 4) { ctx.moveTo(a[k] - a[k + 2] * half, a[k + 1] - a[k + 3] * half); ctx.lineTo(a[k] + a[k + 2] * half, a[k + 1] + a[k + 3] * half); }
      ctx.globalAlpha = Math.min(1, p.alpha + 0.3); ctx.strokeStyle = edge; ctx.lineWidth = p.width + 1.8; ctx.stroke();
      ctx.globalAlpha = p.alpha; ctx.strokeStyle = core; ctx.lineWidth = p.width; ctx.stroke();
    }
    ctx.globalAlpha = 1; ctx.lineCap = 'square';
  }

  /** Reduced motion: one static arrowhead per wire / lead pointing along the current. */
  drawArrows(ctx: CanvasRenderingContext2D, doc: BscDoc, geo: Geometry, f: any, visible: (r: Rect) => boolean, vx0: number, vx1: number, vy0: number, vy1: number) {
    const IMIN = 1e-6;
    ctx.fillStyle = this.theme.dot;
    ctx.beginPath();
    const arrow = (ax: number, ay: number, bx: number, by: number, i: number) => {
      const len = Math.hypot(bx - ax, by - ay);
      if (len < 24 || !(Math.abs(i) > IMIN)) return;
      let ux = (bx - ax) / len, uy = (by - ay) / len;
      if (i < 0) { ux = -ux; uy = -uy; }
      const mx = (ax + bx) / 2, my = (ay + by) / 2, sz = 5;
      ctx.moveTo(mx + ux * sz, my + uy * sz);
      ctx.lineTo(mx - ux * sz - uy * sz * 0.8, my - uy * sz + ux * sz * 0.8);
      ctx.lineTo(mx - ux * sz + uy * sz * 0.8, my - uy * sz - ux * sz * 0.8);
      ctx.closePath();
    };
    doc.wires.forEach((w, i) => {
      const ax = w[0] * G, ay = w[1] * G, bx = w[2] * G, by = w[3] * G;
      if (Math.max(ax, bx) < vx0 || Math.min(ax, bx) > vx1 || Math.max(ay, by) < vy0 || Math.min(ay, by) > vy1) return;
      arrow(ax, ay, bx, by, f.wireI[i]);
    });
    for (const g of geo.parts) {
      if (!visible(g.hit)) continue;
      const pi = f.pinI[g.idx];
      if (!pi) continue;
      for (const dp of g.dots) {
        // the longest segment of the lead gets the arrow
        let best = 0, bl = -1;
        for (let k = 0; k + 3 < dp.pts.length; k += 2) { const l = Math.hypot(dp.pts[k + 2] - dp.pts[k], dp.pts[k + 3] - dp.pts[k + 1]); if (l > bl) { bl = l; best = k; } }
        if (g.twoPin) {
          // arrow on the first lead (between pin 1 and the body)
          const lead = (dp.len - Math.min(g.def.body ?? 20, dp.len)) / 2;
          if (lead < 16) continue;
          const ux = (dp.pts[2] - dp.pts[0]) / dp.len, uy = (dp.pts[3] - dp.pts[1]) / dp.len;
          const c0x = dp.pts[0] + ux * (lead / 2 - 12), c0y = dp.pts[1] + uy * (lead / 2 - 12);
          arrow(c0x, c0y, c0x + ux * 24, c0y + uy * 24, pi[dp.pin]);
          continue;
        }
        arrow(dp.pts[best], dp.pts[best + 1], dp.pts[best + 2], dp.pts[best + 3], pi[dp.pin]);
      }
    }
    ctx.fill();
  }

  /** Static layer: grid, wires, symbols, labels, probes, diagnostics, notes. Cached while only dots move. */
  drawBase(now: number) {
    const ctx = this.ctx, T = this.theme, d = this.dpr, s = this.scale;
    const main = C.doc.peek();
    const mainGeo = this.ensureGeo();
    const pv = this.preview;
    const doc = pv ? pv.doc : main;
    const geo = pv ? pv.geo : mainGeo;
    const topo = pv ? pv.topo : C.topology.peek();
    const ex = this.exportOpts; const f = ex && !ex.live ? null : S.frame.peek();
    const vAt = (k: string) => { if (!f) return NaN; const n = f.netOfPoint.get(k); return n === undefined ? NaN : f.nodeV[n]; };
    const vXY = (x: number, y: number) => { if (!f) return NaN; const n = netAt(f.netOfPoint, x, y); return n < 0 ? NaN : f.nodeV[n]; };
    // background, grid, wires and junctions are on the GPU layer below (live view only; exports draw everything)
    const gpu = this.glOn;

    ctx.setTransform(d, 0, 0, d, 0, 0);
    if (gpu) ctx.clearRect(0, 0, this.w, this.h);
    else if (!ex || ex.background !== 'transparent') { ctx.fillStyle = ex && ex.background && ex.background !== 'theme' ? ex.background : T.bg; ctx.fillRect(0, 0, this.w, this.h); }
    // grid (not exported)
    const px = G * s;
    const step = px >= 9 ? 1 : px >= 2.5 ? 5 : 25;
    const [gx0, gy0] = this.toWorld(0, 0), [gx1, gy1] = this.toWorld(this.w, this.h);
    // exports draw no grid at all: they used to emit one empty rect per grid point (a 23 MB SVG path on a big sheet)
    if (!gpu && !ex) {
      ctx.fillStyle = T.grid; ctx.beginPath();
      const sz = px >= 9 ? 1.5 : 1.2;
      for (let gx = Math.floor(gx0 / G / step) * step; gx * G <= gx1; gx += step)
        for (let gy = Math.floor(gy0 / G / step) * step; gy * G <= gy1; gy += step)
          ctx.rect(this.ox + gx * px - sz / 2, this.oy + gy * px - sz / 2, sz, sz);
      ctx.fill();
    }

    ctx.setTransform(d * s, 0, 0, d * s, d * this.ox, d * this.oy);
    ctx.lineCap = 'square'; ctx.lineJoin = 'miter';
    const vx0 = gx0 - 40, vy0 = gy0 - 40, vx1 = gx1 + 40, vy1 = gy1 + 40;
    const visible = (r: Rect) => r[2] >= vx0 && r[0] <= vx1 && r[3] >= vy0 && r[1] <= vy1;
    const sel = new Set(ex ? [] : C.selection.peek());
    const lw = 1 / s;

    // graphics (decorations, imported frames and notes) under everything
    const xth: ExtraTheme = { line: T.label, text: T.label, value: T.value, label: T.label, bg: T.bg, accent: T.accent, sel: T.sel, font: T.font, body: T.body };
    if (doc.graphics && doc.graphics.length) drawGraphics(ctx, doc, xth, sel, ex || pv ? -1 : editingNote());

    // selection / hover marks (behind)
    const markRect = (r: Rect, solid: boolean) => {
      ctx.strokeStyle = T.sel; ctx.lineWidth = lw * (solid ? 1.5 : 1); ctx.globalAlpha = solid ? 1 : 0.5;
      ctx.setLineDash(solid ? [] : [4 * lw, 3 * lw]);
      ctx.strokeRect(r[0] - 6, r[1] - 6, r[2] - r[0] + 12, r[3] - r[1] + 12);
      ctx.setLineDash([]); ctx.globalAlpha = 1;
    };
    const markWire = (wid: string, solid: boolean) => {
      const w = parseWireId(wid); if (!w) return;
      ctx.strokeStyle = T.sel; ctx.globalAlpha = solid ? 0.45 : 0.32; ctx.lineWidth = 8; ctx.lineCap = 'round';
      ctx.beginPath(); ctx.moveTo(w[0] * G, w[1] * G); ctx.lineTo(w[2] * G, w[3] * G); ctx.stroke();
      ctx.globalAlpha = 1; ctx.lineCap = 'square';
    };
    const marked = new Set<string>();
    const mark = (id: string, solid: boolean) => {
      if (isWireId(id)) { if (!pv) markWire(id, solid); return; }
      const g = geo.byId.get(id);
      if (g) { markRect(g.hit, solid); return; }
      const nl = geo.netLabels.find(n => n.id === id);
      if (nl) { markRect([nl.x - 2, nl.y - 2, nl.x + nl.w + 2, nl.y + nl.h + 2], solid); return; }
      const ex = geo.extras.find(x => x.id === id);
      // the note under the in-place editor: the editor draws its own frame
      if (ex && !(pv === null && id === graphicId(editingNote()))) markRect(ex.box, solid);
    };
    for (const id of sel) { mark(id, true); marked.add(id); }
    if (!ex && this.hover && !marked.has(this.hover) && !this.drag && !wheelBadgeOn()) mark(this.hover, false);

    // net / part emphasised from the waveform viewer (trace hover)
    const nh = ex ? null : C.netHighlight.peek();
    if (nh) {
      let net: number | undefined;
      if (nh.at) net = topo.netOf.get(pkey(nh.at[0], nh.at[1]));
      if (net === undefined && nh.net) {
        const prefix = pathPrefix(C.sheetPath.peek());
        const local = nh.net.startsWith(prefix) ? nh.net.slice(prefix.length) : nh.net;
        const pm = /^N@(-?\d+),(-?\d+)$/.exec(local);
        if (pm) net = topo.netOf.get(pkey(+pm[1], +pm[2]));
        else if (local === '0') net = 0;
        else for (const [n, name] of topo.netNames) if (name === local) { net = n; break; }
      }
      ctx.strokeStyle = T.accent; ctx.globalAlpha = 0.45; ctx.lineWidth = 9; ctx.lineCap = 'round';
      if (net !== undefined) {
        ctx.beginPath();
        doc.wires.forEach((w, i) => { if (topo.wireNet[i] === net) { ctx.moveTo(w[0] * G, w[1] * G); ctx.lineTo(w[2] * G, w[3] * G); } });
        ctx.stroke();
        for (const [k, n] of topo.netOf) if (n === net) { const [x, y] = k.split(',').map(Number); ctx.beginPath(); ctx.arc(x * G, y * G, 6, 0, 6.2832); ctx.fillStyle = T.accent; ctx.fill(); }
      }
      if (nh.part) {
        const prefix = pathPrefix(C.sheetPath.peek());
        const g = geo.byId.get(nh.part.startsWith(prefix) ? nh.part.slice(prefix.length) : nh.part);
        if (g) { ctx.lineWidth = 3; ctx.strokeRect(g.hit[0] - 8, g.hit[1] - 8, g.hit[2] - g.hit[0] + 16, g.hit[3] - g.hit[1] + 16); }
      }
      ctx.globalAlpha = 1; ctx.lineCap = 'square';
    }

    // buses under the wires
    if ((doc.buses && doc.buses.length) || (doc.busEntries && doc.busEntries.length)) drawBuses(ctx, doc, getComputedStyle(this.host).getPropertyValue('--info').trim() || '#3B82F6', sel, T.sel);

    // wires, batched by colour (on the GPU layer in the live view)
    const groups = new Map<string, number[]>();
    if (!gpu) doc.wires.forEach((w, i) => {
      if (Math.max(w[0], w[2]) * G < vx0 || Math.min(w[0], w[2]) * G > vx1 || Math.max(w[1], w[3]) * G < vy0 || Math.min(w[1], w[3]) * G > vy1) return;
      let v = vXY(w[0], w[1]); if (!isFinite(v)) v = vXY(w[2], w[3]);
      const c = this.vcol(v);
      let l = groups.get(c); if (!l) groups.set(c, l = []); l.push(i);
    });
    ctx.lineWidth = 2.5;
    for (const [c, idx] of groups) {
      ctx.strokeStyle = c; ctx.beginPath();
      for (const i of idx) { const w = doc.wires[i]; ctx.moveTo(w[0] * G, w[1] * G); ctx.lineTo(w[2] * G, w[3] * G); }
      ctx.stroke();
    }

    // parts
    const pinCols: string[] = [];
    this.penTheme.pin = k => pinCols[k] || T.vzeroStr;
    this.penTheme.ghost = undefined;
    const lodBox = px < LOD_BOX_PX && !ex;
    const visParts = partsInView(geo, [vx0, vy0, vx1, vy1]);
    if (lodBox) {
      // level of detail: every visible part is one outline in a single path (symbols are a few px wide here)
      ctx.strokeStyle = T.body; ctx.lineWidth = 1.2 / s; ctx.beginPath();
      for (const g of visParts) { const b = g.box; ctx.rect(b[0], b[1], Math.max(b[2] - b[0], 2 / s), Math.max(b[3] - b[1], 2 / s)); }
      ctx.stroke();
    }
    for (const g of lodBox ? [] : visParts) {
      const src = main.parts[g.idx];
      const pins = src && src.id === g.part.id ? src.pins : g.part.pins;
      pinCols.length = 0;
      for (let k = 0; k < pins.length; k++) pinCols.push(this.vcol(vXY(pins[k][0], pins[k][1])));
      if (f && g.idx < f.pinI.length) g.s.live = { i: f.pinI[g.idx]?.[0], pinI: f.pinI[g.idx], pinV: g.s.type === 'mcu' ? pins.map((q: [number, number]) => vXY(q[0], q[1])) : undefined, extra: f.extra?.[g.part.id], t: f.t };
      // a blown fuse / tripped breaker or PPTC draws open (editor/fuseState.ts)
      if (g.part.type === 'fuse' || g.part.type === 'pptc') g.s.pop = fusePop(g.part, f && g.idx < f.pinI.length ? f.extra?.[g.part.id] as Record<string, number> | undefined : undefined);
      // a bypassed part is drawn dimmed, hatched and marked (editor/bypass.ts): it stays in the drawing, not in the simulation
      const by = bypassOf(g.part);
      if (by) ctx.globalAlpha = BYPASS_DIM;
      ctx.save();
      ctx.transform(g.m[0], g.m[1], g.m[2], g.m[3], g.m[4], g.m[5]);
      drawSymbol(this.pen, g.def, g.s);
      ctx.restore();
      if (by) { ctx.globalAlpha = 1; drawBypassMark(ctx, g.box, by, pins, pinCols[0] || T.vzeroStr, T); }
    }

    // power flags, global labels, ports, sheets
    if (doc.power || doc.globals || doc.ports || doc.sheets) drawConnectors(ctx, doc, geo.extras, xth, k => this.vcol(vAt(k)), sel, lw);

    // junctions
    for (const j of (px < LOD_BOX_PX && !ex) || gpu ? [] : topo.junctions) {
      const x = j[0] * G, y = j[1] * G;
      if (x < vx0 || x > vx1 || y < vy0 || y > vy1) continue;
      ctx.fillStyle = this.vcol(vXY(j[0], j[1]));
      ctx.beginPath(); ctx.arc(x, y, 3.5, 0, 6.2832); ctx.fill();
    }

    // part labels (id + value), placed without overlap by geometry
    if (s >= 0.35 || ex) { // exports keep every label, however small the scale
      ctx.textBaseline = 'middle';
      const lab = mainGeo.labels;
      for (const [id, lb] of lab) {
        let x = lb.x, y = lb.y;
        if (pv && pv.ids.has(id)) { x += pv.dx * G; y += pv.dy * G; }
        if (x > vx1 || x + lb.w < vx0 || y > vy1 || y + lb.h < vy0) continue;
        if (pv && !pv.geo.byId.has(id)) continue;
        const tx = lb.align === 'left' ? x : lb.align === 'right' ? x + lb.w : x + lb.w / 2;
        ctx.textAlign = lb.align;
        ctx.font = `500 11px ${T.font}`; ctx.fillStyle = T.label;
        ctx.fillText(lb.id, tx, y + LABEL_LINE / 2);
        if (lb.value) {
          let text = lb.value;
          const g = mainGeo.byId.get(id);
          if (g && g.part.type === 'reg' && f) {
            const pv = g.part.pins.map(q => vAt(pkey(q[0], q[1])));
            // the output against its own return (GND2 on the isolated DC/DC)
            const r = pv.length > 3 ? pv[3] : pv[2];
            if (isFinite(pv[1]) && isFinite(r)) text += ' · out ' + eng(pv[1] - r, 'V');
          }
          // an open fuse / breaker / PPTC says so under its value, in the accent colour (editor/fuseState.ts)
          const pop = g?.s.pop;
          if (pop) text += ' · ' + (pop.open ? pop.word : `blew at ${eng(pop.runAt ?? NaN, 's')}`);
          // a bypassed part says so under its name, in the plain value colour (its symbol is faint)
          if (g && bypassOf(g.part)) text += ' · bypassed';
          ctx.font = `600 11px ${T.font}`; ctx.fillStyle = pop ? T.accent : T.value; ctx.fillText(text, tx, y + LABEL_LINE * 1.5);
        } else {
          // a part without a value line (a PPTC) says it under its name
          const pop = mainGeo.byId.get(id)?.s.pop;
          if (pop) { ctx.font = `600 11px ${T.font}`; ctx.fillStyle = T.accent; ctx.fillText(pop.open ? pop.word : `blew at ${eng(pop.runAt ?? NaN, 's')}`, tx, y + LABEL_LINE * 1.5); }
        }
        // a floating input says so on its own line, in the warning colour (an exported picture only with its diagnostics)
        if (lb.warn && (!ex || ex.diagnostics)) { ctx.font = `600 11px ${T.font}`; ctx.fillStyle = T.warn; ctx.fillText(lb.warn, tx, y + LABEL_LINE * (lb.value ? 2.5 : 1.5)); }
      }
    }

    // net labels
    for (const nl of geo.netLabels) {
      const x = nl.at[0] * G, y = nl.at[1] * G;
      if (nl.x > vx1 || nl.x + nl.w < vx0 || nl.y > vy1 || nl.y + nl.h < vy0) continue;
      const c = this.vcol(vXY(nl.at[0], nl.at[1]));
      // flag drawn along +x in a local frame: right as is, left mirrored (text stays upright), up / down rotated
      const L = nl.len, dir = nl.dir || 'r';
      ctx.save(); ctx.translate(x, y);
      // vertical flags both read bottom-to-top: down = rotated like up, mirrored
      if (dir === 'u' || dir === 'd') ctx.rotate(-Math.PI / 2);
      const sx = dir === 'l' || dir === 'd' ? -1 : 1;
      ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(6 * sx, -9); ctx.lineTo(L * sx, -9); ctx.lineTo(L * sx, 9); ctx.lineTo(6 * sx, 9); ctx.closePath();
      ctx.fillStyle = T.bg; ctx.fill(); ctx.strokeStyle = c; ctx.lineWidth = 1.5; ctx.stroke();
      if (px >= LOD_TEXT_PX || ex) {
        ctx.font = `600 11px ${T.font}`; ctx.fillStyle = T.value; ctx.textAlign = sx < 0 ? 'right' : 'left'; ctx.textBaseline = 'middle';
        ctx.fillText(nl.name, 10 * sx, 0.5);
        if (nl.valueW) {
          // the net's voltage, read like a probe's value (an isolated side against its own ground)
          const rf = S.readoutFrame.peek(), v = rf ? S.probeValue(netProbe(nl.at), rf, doc) : NaN;
          ctx.strokeStyle = c; ctx.lineWidth = 1; ctx.beginPath(); ctx.moveTo((L - nl.valueW) * sx, -9); ctx.lineTo((L - nl.valueW) * sx, 9); ctx.stroke();
          ctx.fillStyle = T.text; ctx.textAlign = sx < 0 ? 'left' : 'right';
          ctx.fillText(isFinite(v) ? eng(S.floored(v, 'V'), 'V') : '–', (L - 5) * sx, 0.5);
        }
      }
      ctx.restore();
      ctx.fillStyle = c; ctx.beginPath(); ctx.arc(x, y, 3, 0, 6.2832); ctx.fill();
    }

    // probes: ring at the probed point + a small tag in the trace colour, placed clear of symbols and labels
    this.drawProbes(doc, geo, mainGeo, sel);

    // operating point values (View > Operating point on the schematic), clear of everything above
    if (!ex && !pv && !this.offscreen && opOnSchematic.peek()) this.drawOp(doc, geo, topo, px);
    else this.opDrawn = [];

    // diagnostics, highlights, flash
    // the engines name the flattened hierarchy's parts ("S1/R1"): mapped onto the sheet being viewed
    if (!ex || ex.diagnostics) this.drawDiags(viewDiags(S.diags.peek(), C.root.peek(), C.sheetPath.peek()), geo, now);

    // pinned notes
    this.drawNotes(mainGeo);

    // pinned live values cards: DOM cards on screen (pinCards.ts), drawn into an export only when asked for, with their
    // values whether or not the export keeps the live voltage colours
    if (ex?.pinCards) { ctx.setTransform(d * s, 0, 0, d * s, d * this.ox, d * this.oy); this.exportCards(ctx, geo, S.readoutFrame.peek(), true); }

  }

  /** Where the live duty readouts over IC output leads are drawn (symbols/ic.ts dutyLabels), in world px: the probe and
   *  note tags keep off them (only parts that report a duty, from the frame the parts were last drawn with). */
  dutyRects(geo: Geometry): Rect[] {
    const out: Rect[] = [];
    const ctx = this.ctx;
    let font = false;
    for (const g of geo.parts) {
      if (!DUTY_TYPES.has(g.s.type) || !g.s.live?.extra) continue;
      for (const d of dutyLabels(g.s)) {
        if (!font) { ctx.save(); ctx.font = `600 ${DUTY_SIZE}px ${this.theme.font}`; font = true; }
        const w = ctx.measureText(d.text).width + 2, h = DUTY_SIZE / 2 + 2;
        const xs = [d.x, d.x + d.dir * w], ys = [d.y - h, d.y + h];
        let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        for (const x of xs) for (const y of ys) {
          const wx = g.m[0] * x + g.m[2] * y + g.m[4], wy = g.m[1] * x + g.m[3] * y + g.m[5];
          x0 = Math.min(x0, wx); y0 = Math.min(y0, wy); x1 = Math.max(x1, wx); y1 = Math.max(y1, wy);
        }
        out.push([x0, y0, x1, y1]);
      }
    }
    if (font) ctx.restore();
    return out;
  }

  probeHits: { r: Rect; id: string; label: string; tag?: { anchor: Pt } }[] = [];
  /** what each probe tag read in the last frame (the headless checks read it) */
  tagTexts = new Map<string, string>();
  /** a tag being dragged: its top-left in world px */
  tagDrag: { label: string; x: number; y: number } | null = null;
  drawProbes(doc: BscDoc, geo: Geometry, mainGeo: Geometry, sel: Set<string>) {
    const ctx = this.ctx, T = this.theme;
    this.probeHits = [];
    if (!doc.probes.length) return;
    // fixed obstacles come from a cached spatial hash; tags placed in this pass are few and checked directly
    const fixedObst = obstacles(geo === mainGeo ? mainGeo : geo);
    // the tags placed in this pass, and the live duty readouts over IC leads outside the part boxes
    const obst: Rect[] = this.dutyRects(geo);
    const free = (r: Rect) => !fixedObst.hits(r) && !obst.some(o => o[0] < r[2] && o[2] > r[0] && o[1] < r[3] && o[3] > r[1]);
    ctx.font = `600 10px ${T.font}`;
    // every tag carries its probe's value, always visible (not only on hover): a fixed-width box beside the name, so
    // the tag keeps its place while the number changes
    const rf = S.readoutFrame.peek();
    // the value shows only on probes set to (a meter probe, or Show value on the schematic in the inspector)
    const valW = Math.ceil(ctx.measureText('-000.0 mV').width) + 10;
    // the trace's colour, by the scope's rule (shell/adapters probeColour): the probe's own (scope menu > Colour), else
    // its place in the engine's probe list (the whole design, root first: a sub-sheet's first probe is not the first)
    const pre = pathPrefix(C.sheetPath.peek());
    const order = new Map(S.traces.peek().probes.map((q, k) => [q.label, k]));
    const colour = (p: BscProbe, j: number): string => {
      const c = typeof p.color === 'string' ? p.color.trim() : '';
      const m = /^var\(--tr(\d+)\)$/.exec(c);
      if (m) return T.tr[(Math.max(1, +m[1]) - 1) % T.tr.length];
      if (c.startsWith('var(')) { const v = getComputedStyle(this.host).getPropertyValue(c.slice(4, -1).split(',')[0].trim()).trim(); if (v) return v; }
      else if (c) return c;
      return T.tr[(order.get(pre + p.label) ?? j) % T.tr.length];
    };
    doc.probes.forEach((p, j) => {
      const col = colour(p, j);
      const unit = probeUnit(p, doc);
      // a voltage and a current probe that share a pair are one probe: the first carries the tag, which reads what its tag choice says
      const prim = isPrimary(doc.probes, p);
      const showV = p.value === true && prim;
      const reads = prim ? tagMembers(doc.probes, p) : [p];
      // a voltage and current pair reads as one probe: its tag shows the shared name ("R1"), not the first member's "I R1"
      // (the probe's own name when it has one: engine/probeName.ts)
      const tagName = reads.length > 1 ? probeName(p).replace(/^[VI] (?=\S)/, '') : probeName(p);
      // the current of a bypassed part reads "bypassed", not a number (engine/probe.ts probeBypass)
      // (a physical quantity in its own unit, without an SI prefix where none reads well: "2987 rpm", "41.2 °C")
      const valText = showV ? reads.map(m => { const u = probeUnit(m, doc), x = rf ? S.probeValue(m, rf, doc) : NaN; return probeBypass(m, doc) ? 'bypassed' : !isFinite(x) ? '–' : m.kind === 'q' ? engUnit(x, u) : eng(S.floored(x, u), u); }).join('  ') : '–';
      const vw = showV ? Math.max(valW, Math.ceil(ctx.measureText(valText).width) + 10) : 0;
      const id = 'p:' + p.label;
      const selected = sel.has(id);
      let anchor: Pt | undefined;
      const ring = (pt: Pt | undefined, dashed: boolean) => {
        if (!pt) return;
        ctx.strokeStyle = col; ctx.lineWidth = selected ? 3 : 2; if (dashed) ctx.setLineDash([3, 2]);
        ctx.beginPath(); ctx.arc(pt[0] * G, pt[1] * G, 7, 0, 6.2832); ctx.stroke(); ctx.setLineDash([]);
      };
      if (p.kind === 'i') { const g = geo.byId.get(p.part || ''); if (g) { anchor = g.part.pins[probePin(p)] ?? g.part.pins[0]; ring(anchor, true); } }
      else if (p.kind === 'q') {
        // a physical quantity sits on its part: a small square at the body's top right corner, the tag outside the body
        const g = isQtyProbe(p) ? geo.byId.get(p.part!) : undefined;
        if (g) {
          anchor = [g.box[2] / G, g.box[1] / G];
          const qx = g.box[2], qy = g.box[1];
          ctx.strokeStyle = col; ctx.lineWidth = selected ? 3 : 2;
          ctx.strokeRect(qx - 4, qy - 4, 8, 8);
        }
      }
      else { anchor = p.at; ring(p.at, false); if (p.kind === 'vd') ring(p.ref, true); }
      if (!anchor) return;
      const ax = anchor[0] * G, ay = anchor[1] * G;
      // the second probe of a pair has its ring but no tag of its own
      if (!prim) { this.probeHits.push({ r: [ax - 9, ay - 9, ax + 9, ay + 9], id, label: p.label }); return; }
      // a tag the user placed (dragged): there, joined to its probe by a thin line when it is not beside it
      const own = this.tagDrag && this.drag?.kind === 'tag' && this.tagDrag.label === p.label ? [this.tagDrag.x - ax, this.tagDrag.y - ay]
        : Array.isArray(p.tag) && p.tag.length === 2 && p.tag.every(v => typeof v === 'number' && isFinite(v)) ? [(p.tag as number[])[0] * G, (p.tag as number[])[1] * G] : null;
      this.tagTexts.set(p.label, showV ? valText : '');
      const lw = Math.ceil(ctx.measureText(tagName).width) + 10, tw = lw + vw, th = 14;
      let best: Rect | null = own ? [ax + own[0], ay + own[1], ax + own[0] + tw, ay + own[1] + th] : null;
      // nearest free spot: diagonals first, then straight out, stepping away from the ring
      const cands: Rect[] = [];
      for (const k of [1, 2, 3, 4, 5, 6, 8, 10, 12]) {
        for (const [dx, dy] of [[1, -1], [-1, -1], [1, 1], [-1, 1]]) {
          const x = dx > 0 ? ax + 8 * k : ax - 8 * k - tw, y = dy > 0 ? ay + 8 * k : ay - 8 * k - th;
          cands.push([x, y, x + tw, y + th]);
        }
        cands.push([ax + 8 * k + 2, ay - th / 2, ax + 8 * k + 2 + tw, ay + th / 2], [ax - 8 * k - 2 - tw, ay - th / 2, ax - 8 * k - 2, ay + th / 2],
          [ax - tw / 2, ay - 8 * k - 2 - th, ax + tw / 2, ay - 8 * k - 2], [ax - tw / 2, ay + 8 * k + 2, ax + tw / 2, ay + 8 * k + 2 + th]);
      }
      if (!own) for (const r of cands) if (free(r)) { best = r; break; }
      if (!best) { // nothing free: the spot covering the least of other things
        let bestA = Infinity;
        for (const r of cands) {
          const a = fixedObst.area(r) + obst.reduce((s, o) => s + Math.max(0, Math.min(o[2], r[2]) - Math.max(o[0], r[0])) * Math.max(0, Math.min(o[3], r[3]) - Math.max(o[1], r[1])), 0);
          if (a < bestA) { bestA = a; best = r; }
        }
      }
      if (!best) best = [ax + 9, ay - 9 - th, ax + 9 + tw, ay - 9];
      obst.push(best);
      if (own) {
        // leader from the ring to the nearest point of the tag, when the tag is away from the ring
        const nx = Math.max(best[0], Math.min(ax, best[2])), ny = Math.max(best[1], Math.min(ay, best[3]));
        const d = Math.hypot(nx - ax, ny - ay);
        if (d > 9) { ctx.strokeStyle = col; ctx.lineWidth = 1; ctx.setLineDash([3, 2]); ctx.beginPath(); ctx.moveTo(ax + ((nx - ax) / d) * 7, ay + ((ny - ay) / d) * 7); ctx.lineTo(nx, ny); ctx.stroke(); ctx.setLineDash([]); }
      }
      ctx.fillStyle = col; ctx.fillRect(best[0], best[1], lw, th);
      if (showV) { ctx.fillStyle = T.bg; ctx.fillRect(best[0] + lw, best[1], vw, th); ctx.strokeStyle = col; ctx.lineWidth = 1; ctx.strokeRect(best[0] + lw + 0.5, best[1] + 0.5, vw - 1, th - 1); }
      if (selected) { ctx.strokeStyle = T.sel; ctx.lineWidth = 1.5 / this.scale; ctx.strokeRect(best[0] - 1, best[1] - 1, tw + 2, th + 2); }
      ctx.fillStyle = T.bg; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
      ctx.fillText(tagName, best[0] + 5, best[1] + th / 2 + 0.5);
      if (showV) { ctx.fillStyle = T.text; ctx.textAlign = 'right'; ctx.fillText(valText, best[0] + tw - 5, best[1] + th / 2 + 0.5); }
      ctx.textAlign = 'left';
      this.probeHits.push({ r: best, id, label: p.label, tag: { anchor: [ax, ay] } });
      this.probeHits.push({ r: [ax - 9, ay - 9, ax + 9, ay + 9], id, label: p.label });
    });
  }

  /** what the operating point overlay wrote (the checks read it): net or part, value, text and where */
  opDrawn: { kind: 'v' | 'i'; name: string; row: string; value: number; text: string; r: Rect }[] = [];
  opKey: unknown[] = [];
  /** values with no free spot (left out) in the last layout */
  opLeft: string[] = [];
  opLayout: { lab: OpLabel; r: Rect }[] = [];
  /** Operating point on the schematic (editor/oplabels.ts): the last F9 run's net voltages and two-pin currents in small
   *  muted text, each clear of parts, labels, probe tags, wires where it can and the other values. Laid out once per
   *  run, circuit, sheet and probe tag places; the layer redraws only draw it. */
  drawOp(doc: BscDoc, geo: Geometry, topo: Topology, px: number) {
    const o: OpValues | null = opNow.peek();
    if (!o) { this.opDrawn = []; this.opLayout = []; this.opKey = []; return; }
    const ctx = this.ctx, T = this.theme, FONT = `500 10px ${T.font}`, H = 13;
    const pre = pathPrefix(C.sheetPath.peek());
    const tagRects = this.probeHits.filter(t => t.tag).map(t => t.r);
    const key = [o, geo, topo, doc, pre, tagRects.map(r => r.map(Math.round).join(',')).join(';'), T.font];
    if (key.length !== this.opKey.length || key.some((k, i) => k !== this.opKey[i])) {
      this.opKey = key;
      ctx.font = FONT;
      const labs = opLabels(o, doc, topo, geo, pre, C.root.peek(), t => ctx.measureText(t).width, H);
      const fixed = obstacles(geo);
      // another net's flag keeps a margin: a value right beside a flag reads as that net's
      const flags = geo.netLabels.map(nl => ({ id: 'v:' + topo.netOf.get(nl.at[0] + ',' + nl.at[1]), r: [nl.x - 8, nl.y - 8, nl.x + nl.w + 8, nl.y + nl.h + 8] as Rect }));
      const ov = (q: Rect, r: Rect) => q[0] < r[2] && q[2] > r[0] && q[1] < r[3] && q[3] > r[1];
      const hard = (r: Rect, id: string) => fixed.hits(r) || tagRects.some(q => ov(q, r)) || flags.some(f => f.id !== id && ov(f.r, r));
      // a wire that only touches the edge of a spot does not count (a value beside a flag ends where a wire runs by)
      const { placed, left } = placeLabels(labs, hard, r => wiresNear(geo, doc, [r[0] + 1, r[1] + 1, r[2] - 1, r[3] - 1]).length > 0);
      this.opLeft = left;
      const by = new Map(labs.map(l => [l.id, l]));
      this.opLayout = placed.map(q => ({ lab: by.get(q.id)!, r: q.r }));
      this.opDrawn = this.opLayout.map(({ lab, r }) => ({ kind: lab.kind, name: lab.name, row: lab.row, value: lab.value, text: lab.text, r }));
    }
    if (px < LOD_TEXT_PX) return;
    ctx.font = FONT; ctx.textBaseline = 'middle'; ctx.textAlign = 'left';
    for (const { lab, r } of this.opLayout) {
      const cy = (r[1] + r[3]) / 2;
      ctx.fillStyle = T.bg; ctx.fillRect(r[0], r[1], r[2] - r[0], r[3] - r[1]);
      ctx.fillStyle = T.muted;
      let x = r[0] + 2;
      if (lab.kind === 'i' && lab.dir) {
        // the conventional current's direction through the part
        const [ux, uy] = lab.dir, cx = x + 3.5;
        ctx.beginPath(); ctx.moveTo(cx + ux * 3.5, cy + uy * 3.5); ctx.lineTo(cx - ux * 3 - uy * 3, cy - uy * 3 + ux * 3); ctx.lineTo(cx - ux * 3 + uy * 3, cy - uy * 3 - ux * 3); ctx.closePath(); ctx.fill();
        x += ARROW;
      }
      ctx.fillText(lab.text, x, cy + 0.5);
    }
  }

  drawDiags(diags: Diag[], geo: Geometry, now: number) {
    const ctx = this.ctx, T = this.theme, s = this.scale;
    this.diagHits = [];
    // obstacles for code tags: part bodies (their box holds the duty readouts over the pins), labels, net labels, earlier
    // tags, and what the layers drawn before put on top of the circuit: the probe tags with their values and rings, and
    // the operating point values (a note on a motor covered its "rpm M1" tag, F1)
    const obst: Rect[] = [];
    const fixedObst = diags.length || C.highlights.peek() ? obstacles(geo) : null;
    const drawn: Rect[] = fixedObst ? [...this.probeHits.map(h => h.r), ...this.opDrawn.map(o => o.r), ...this.dutyRects(geo)] : [];
    const meet = (o: Rect, r: Rect) => Math.max(0, Math.min(o[2], r[2]) - Math.max(o[0], r[0])) * Math.max(0, Math.min(o[3], r[3]) - Math.max(o[1], r[1]));
    const free = (r: Rect) => !(fixedObst && fixedObst.hits(r)) && !drawn.some(o => meet(o, r) > 0) && !obst.some(o => meet(o, r) > 0);
    const tag = (u: Rect, code: string, col: string, dg: Diag | null) => {
      ctx.font = `700 9px ${T.font}`;
      const tw = Math.ceil(ctx.measureText(code).width) + 8, th = 13;
      const cands: [number, number][] = [];
      for (let k = 0; k < 6; k++) {
        const d = 7 + k * 15;
        cands.push([u[0] - 6, u[1] - d - th], [u[2] + 6 - tw, u[1] - d - th], [u[0] - 6, u[3] + d], [u[2] + 6 + k * 10, u[1] - th / 2], [u[0] - 6 - tw - k * 10, u[1] - th / 2]);
      }
      let pos: [number, number] | null = null;
      for (const c of cands) { if (free([c[0], c[1], c[0] + tw, c[1] + th])) { pos = c; break; } }
      if (!pos) {
        // nothing free: the spot that covers the least, a probe tag, value or other tag counting far more than a body
        let best = Infinity;
        for (const c of cands) {
          const r: Rect = [c[0], c[1], c[0] + tw, c[1] + th];
          const a = (fixedObst ? fixedObst.area(r) : 0) + 100 * [...drawn, ...obst].reduce((s, o) => s + meet(o, r), 0);
          if (a < best) { best = a; pos = c; }
        }
      }
      pos ??= cands[0];
      const r: Rect = [pos[0], pos[1], pos[0] + tw, pos[1] + th];
      obst.push(r);
      ctx.fillStyle = col; ctx.fillRect(r[0], r[1], tw, th);
      ctx.fillStyle = '#FFFFFF'; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
      ctx.fillText(code, r[0] + 4, r[1] + 7);
      if (dg) this.diagHits.push({ r, d: dg });
    };
    // a pin left open while drawing is normal: shown only once the edits pause, as a small open dot, not a red ring
    const settled = performance.now() - this.lastEdit > 1500;
    for (const dg of diags) {
      // a bypassed part carries its own mark, drawn with the part (drawBypassMark), also in exported images
      if (dg.code === 'W_BYPASSED') continue;
      // a floating input says so in its part's label (the warning line), not with a ring and a tag
      if (dg.code === 'W_FLOATING_INPUT') continue;
      // notes about how a part runs (converted vendor card, generic stand-in in the live view, a Gear re-run): a small
      // muted tag, not the dashed warning box that says something is wrong
      if (isNoteCode(dg.code)) {
        let u: Rect | null = null;
        for (const id of dg.parts) { const g = geo.byId.get(id); if (g) { const r = g.box; u = u ? [Math.min(u[0], r[0]), Math.min(u[1], r[1]), Math.max(u[2], r[2]), Math.max(u[3], r[3])] : [r[0], r[1], r[2], r[3]]; } }
        if (u) tag(u, diagTag(dg), noteTagFill(T.muted), dg);
        continue;
      }
      const col = dg.severity === 'error' ? T.danger : T.warn;
      const ringOnly = dg.code === 'E_UNCONNECTED_PIN';
      if (ringOnly) {
        if (!settled) continue;
        ctx.strokeStyle = col; ctx.globalAlpha = 0.75; ctx.lineWidth = 1.25;
        for (const pt of dg.at) {
          ctx.beginPath(); ctx.arc(pt[0] * G, pt[1] * G, 3.5, 0, 6.2832); ctx.stroke();
          this.diagHits.push({ r: [pt[0] * G - 6, pt[1] * G - 6, pt[0] * G + 6, pt[1] * G + 6], d: dg });
        }
        ctx.globalAlpha = 1;
        continue;
      }
      ctx.strokeStyle = col; ctx.lineWidth = Math.max(1.5, 1.5 / s);
      const rr = 9;
      for (const pt of dg.at) {
        ctx.beginPath(); ctx.arc(pt[0] * G, pt[1] * G, rr, 0, 6.2832); ctx.stroke();
        this.diagHits.push({ r: [pt[0] * G - rr - 2, pt[1] * G - rr - 2, pt[0] * G + rr + 2, pt[1] * G + rr + 2], d: dg });
      }
      let u: Rect | null = null;
      for (const id of dg.parts) {
        const g = geo.byId.get(id); if (!g) continue;
        const r = g.box;
        ctx.setLineDash([5, 3]); ctx.strokeStyle = col; ctx.lineWidth = 1.5;
        ctx.strokeRect(r[0] - 5, r[1] - 5, r[2] - r[0] + 10, r[3] - r[1] + 10); ctx.setLineDash([]);
        u = u ? [Math.min(u[0], r[0]), Math.min(u[1], r[1]), Math.max(u[2], r[2]), Math.max(u[3], r[3])] : [r[0], r[1], r[2], r[3]];
      }
      if (!u && dg.at.length) { const p = dg.at[0]; u = [p[0] * G - 6, p[1] * G - 6, p[0] * G + 6, p[1] * G + 6]; }
      if (u) tag(u, diagTag(dg), col, dg); // one tag per diagnostic, in words, placed clear of symbols and labels
    }
    const hl = C.highlights.peek();
    if (hl) {
      const a = 0.6 + 0.4 * Math.sin(now / 160);
      ctx.globalAlpha = a; ctx.strokeStyle = T.accent; ctx.lineWidth = 3;
      for (const id of hl.parts) { const g = geo.byId.get(id); if (g) { const r = g.hit; ctx.strokeRect(r[0] - 9, r[1] - 9, r[2] - r[0] + 18, r[3] - r[1] + 18); } }
      for (const pt of hl.points) { ctx.beginPath(); ctx.arc(pt[0] * G, pt[1] * G, 12, 0, 6.2832); ctx.stroke(); }
      ctx.globalAlpha = 1;
      if (hl.code) { const g = hl.parts.map(id => geo.byId.get(id)).find(Boolean); if (g) tag(g.box, hl.code, T.accent, null); }
    }
    const fl = C.flash.peek();
    if (fl) {
      const k = Math.max(0, Math.min(1, (fl.until - now) / 1600));
      ctx.globalAlpha = k; ctx.strokeStyle = T.accent; ctx.lineWidth = 2.5;
      for (const id of fl.ids) { const g = geo.byId.get(id); if (g) { const r = g.hit; ctx.strokeRect(r[0] - 8, r[1] - 8, r[2] - r[0] + 16, r[3] - r[1] + 16); } }
      ctx.globalAlpha = 1;
    }
  }

  layoutNotes(geo: Geometry) {
    const anns = C.annotations.peek();
    if (this.notesKey[0] === geo && this.notesKey[1] === anns && this.notesKey[2] === this.openNotes) return;
    this.notesKey = [geo, anns, this.openNotes];
    const ctx = this.ctx;
    ctx.save(); ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.font = `500 11px ${this.theme.font}`;
    const fixedObst = obstacles(geo, 'hit');
    const placed: Rect[] = [];
    const hits = (r: Rect) => fixedObst.hits([r[0] - 4, r[1] - 4, r[2] + 4, r[3] + 4]) || placed.some(o => o[0] < r[2] + 4 && o[2] > r[0] - 4 && o[1] < r[3] + 4 && o[3] > r[1] - 4);
    this.notes = anns.map(a => {
      // wrap to 200 px
      const words = a.text.split(/\s+/), lines: string[] = [];
      let cur = '';
      for (const w of words) { const t = cur ? cur + ' ' + w : w; if (cur && ctx.measureText(t).width > 200) { lines.push(cur); cur = w; } else cur = t; }
      if (cur) lines.push(cur);
      const multi = lines.length > 1, open = multi && this.openNotes.has(a.id);
      if (multi && !open) {
        // collapsed: the start of the first line, cut to the width of a line with an ellipsis (click opens the rest)
        let t = a.text.replace(/\s+/g, ' ').trim();
        if (ctx.measureText(t).width > 200) { while (t.length > 1 && ctx.measureText(t + '…').width > 200) t = t.slice(0, -1); t = t.trimEnd() + '…'; }
        lines.splice(0, lines.length, t);
      }
      const w = Math.ceil(Math.max(...lines.map(l => ctx.measureText(l).width), 20)) + 16 + (open ? 14 : 0), h = lines.length * 14 + 10;
      const ax = a.at[0] * G, ay = a.at[1] * G;
      let best: Rect | null = null;
      outer: for (const k of [1, 2, 3, 4, 6]) {
        for (const [dx, dy] of [[1, -1], [1, 1], [-1, -1], [-1, 1]]) {
          const x = dx > 0 ? ax + 14 * k : ax - 14 * k - w, y = dy > 0 ? ay + 14 * k : ay - 14 * k - h;
          const r: Rect = [x, y, x + w, y + h];
          if (!hits(r)) { best = r; break outer; }
        }
      }
      if (!best) { let y = ay - 20 - h; let r: Rect = [ax + 14, y, ax + 14 + w, y + h]; for (let i = 0; i < 40 && hits(r); i++) { y -= 12; r = [ax + 14, y, ax + 14 + w, y + h]; } best = r; }
      placed.push(best);
      return { id: a.id, x: best[0], y: best[1], w, h, lines, ax, ay, ai: a.author.startsWith('ai:'), multi, open };
    });
    ctx.restore();
  }

  drawNotes(geo: Geometry) {
    if (!C.annotations.peek().length) { this.notes = []; return; }
    this.layoutNotes(geo);
    const ctx = this.ctx, T = this.theme, lw = 1 / this.scale;
    for (const n of this.notes) {
      const cx = Math.max(n.x, Math.min(n.x + n.w, n.ax)), cy = Math.max(n.y, Math.min(n.y + n.h, n.ay));
      ctx.strokeStyle = n.ai ? T.ai : T.muted; ctx.lineWidth = lw;
      ctx.beginPath(); ctx.moveTo(n.ax, n.ay); ctx.lineTo(cx, cy); ctx.stroke();
      ctx.fillStyle = n.ai ? T.ai : T.muted; ctx.beginPath(); ctx.arc(n.ax, n.ay, 3, 0, 6.2832); ctx.fill();
      ctx.fillStyle = T.surface; ctx.fillRect(n.x, n.y, n.w, n.h);
      ctx.strokeStyle = T.rule; ctx.strokeRect(n.x, n.y, n.w, n.h);
      ctx.fillStyle = n.ai ? T.ai : T.accent; ctx.fillRect(n.x, n.y, 2, n.h);
      ctx.font = `500 11px ${T.font}`; ctx.fillStyle = T.text; ctx.textAlign = 'left'; ctx.textBaseline = 'middle';
      n.lines.forEach((l, i) => ctx.fillText(l, n.x + 9, n.y + 12 + i * 14));
      // an open long note has an x that dismisses it; clicking elsewhere on it folds it back to a line
      if (n.open) { ctx.textAlign = 'center'; ctx.fillStyle = T.muted; ctx.fillText('×', n.x + n.w - 9, n.y + 12); }
    }
  }

  noteAt(sx: number, sy: number): number | null {
    const [wx, wy] = this.toWorld(sx, sy);
    for (const n of this.notes) if (wx >= n.x && wx <= n.x + n.w && wy >= n.y && wy <= n.y + n.h) return n.id;
    return null;
  }
  /** A click on a pinned note: a one line note is dismissed; a long one opens, and when open folds up again (its x dismisses it). */
  clickNote(sx: number, sy: number): boolean {
    const id = this.noteAt(sx, sy);
    if (id === null) return false;
    const n = this.notes.find(q => q.id === id)!;
    if (!n.multi) { C.removeAnnotation(id); return true; }
    const [wx] = this.toWorld(sx, sy);
    if (n.open && wx >= n.x + n.w - 18) { C.removeAnnotation(id); return true; }
    const o = new Set(this.openNotes);
    if (n.open) o.delete(id); else o.add(id);
    this.openNotes = o; this.needDraw = true;
    return true;
  }

  /** Parts whose reading (the instantaneous reading of the readout frame: live, or the scope's playhead while paused) is
   *  over a rating (power, voltage or current, whichever the part carries) pulse red: a halo on the body in the dynamic
   *  layer. Only rated parts are looked at,
   *  once per new document and readout frame, so a circuit with none costs a comparison per frame. */
  /** Screen px the flow dashes have moved (Energy view). */
  energyPhase = 0;

  private energyLay: { geo: Geometry; plan: object; map: Map<number, Rect> } | null = null;
  /** Where each part's text goes: the nearest spot around its body that no part body, label, net label or note covers and no other
   *  energy text takes (the probe tags' rule). Room for the longest text it can show, so a place holds while the numbers change. */
  energyLayout(geo: Geometry, plan: { info: { role: string }[] }): Map<number, Rect> {
    if (this.energyLay && this.energyLay.geo === geo && this.energyLay.plan === plan) return this.energyLay.map;
    const ctx = this.ctx;
    ctx.font = `600 10px ${this.theme.font}`;
    const fixed0 = obstacles(geo);
    // the probe tags are in the way too (they are drawn by the base layer, whose rectangles are in probeHits)
    const tags = this.probeHits.map(h => h.r);
    const fixed = { hits: (r: Rect) => fixed0.hits(r) || tags.some(o => o[0] < r[2] && o[2] > r[0] && o[1] < r[3] && o[3] > r[1]), area: (r: Rect) => fixed0.area(r) };
    const placed: Rect[] = [], map = new Map<number, Rect>();
    const W = ctx.measureText('takes 000 mW · holds 000 mJ').width + 8, H = 13;
    const hitsPlaced = (r: Rect) => placed.some(o => o[0] < r[2] && o[2] > r[0] && o[1] < r[3] && o[3] > r[1]);
    for (const g of geo.parts) {
      const info = plan.info[g.idx];
      if (!info || info.role === 'skip') continue;
      const [x0, y0, x1, y1] = g.box, cx = (x0 + x1) / 2, cy = (y0 + y1) / 2;
      const cands: Rect[] = [];
      for (const d of [3, 12, 22, 34, 48]) {
        cands.push([cx - W / 2, y1 + d, cx + W / 2, y1 + d + H], [cx - W / 2, y0 - d - H, cx + W / 2, y0 - d],
          [x1 + d, cy - H / 2, x1 + d + W, cy + H / 2], [x0 - d - W, cy - H / 2, x0 - d, cy + H / 2],
          [x1 + d, y1 + d / 2, x1 + d + W, y1 + d / 2 + H], [x0 - d - W, y1 + d / 2, x0 - d, y1 + d / 2 + H]);
      }
      let best: Rect | null = null, bestA = Infinity;
      for (const r of cands) {
        if (!fixed.hits(r) && !hitsPlaced(r)) { best = r; break; }
        const a = fixed.area(r) + placed.reduce((sum, o) => sum + Math.max(0, Math.min(o[2], r[2]) - Math.max(o[0], r[0])) * Math.max(0, Math.min(o[3], r[3]) - Math.max(o[1], r[1])), 0);
        if (a < bestA) { bestA = a; best = r; }
      }
      if (best) { placed.push(best); map.set(g.idx, best); }
    }
    this.energyLay = { geo, plan, map };
    return map;
  }

  /** Where the ledger panel can stand without covering the circuit: a corner whose rectangle holds no part, label or note; if none is
   *  free for the whole panel, the folded header in a free corner. Written to `energyPanel` when it changes. */
  placeEnergyPanel() {
    if (!this.w || !this.h) return;
    const geo = this.ensureGeo(), ob = obstacles(geo), doc = C.doc.peek();
    const FULL_W = 306, FULL_H = 470, HEAD_H = 36, M = 8;
    type Corner = 'tr' | 'tl' | 'bl' | 'br' | 'tc';
    const free = (corner: Corner, h: number) => {
      const x0 = corner === 'tr' || corner === 'br' ? this.w - 14 - FULL_W : corner === 'tc' ? (this.w - FULL_W) / 2 : 14, y0 = corner === 'bl' || corner === 'br' ? this.h - 48 - h : 12;
      const [a, b] = this.toWorld(x0 - M, y0 - M), [c, d] = this.toWorld(x0 + FULL_W + M, y0 + h + M);
      const r: Rect = [a, b, c, d];
      // the whole panel keeps off the wires too, the folded header only off parts, labels and notes
      return !ob.hits(r) && (h <= HEAD_H || wiresNear(geo, doc, r).length === 0);
    };
    const order: Corner[] = ['tr', 'tl', 'bl', 'br', 'tc'];
    let corner: Corner = 'tr', folded = true;
    const full = order.find(c => free(c, FULL_H));
    if (full) { corner = full; folded = false; } else { corner = order.find(c => free(c, HEAD_H)) ?? 'tr'; }
    const cur = energyPanel.peek();
    if (cur.corner !== corner || cur.folded !== folded) energyPanel.value = { corner, folded };
  }
  epAt = 0;

  /** Energy view: flow bands on the wires (width on a log scale of the power they carry, dashes moving the way the power
   *  goes), and per part the power it gives or takes, a heat wash on what dissipates and a fill level on capacitors and
   *  inductors. Reads the meter (state/energy.ts), which runs on the live frame. */
  drawEnergy(ctx: CanvasRenderingContext2D, doc: BscDoc, geo: Geometry, visible: (r: Rect) => boolean, vx0: number, vx1: number, vy0: number, vy1: number) {
    const m = energyMeter, plan = m.plan;
    if (!plan || plan.doc !== doc || m.frames === 0) return;
    const T = this.theme, s = this.scale, avg = energyAverage.peek(), still = reducedMotion.peek();
    const trusted = m.ledger(avg)?.measurable !== false;
    const wp = m.wirePower(avg), wref = m.wireRef;
    // the accent, unless the wires are already that colour (orange and blue voltage colours): then the dot colour, which is chosen to show on them
    const ar = rgb(T.accent), near = T.vpos.reduce((a, c, i) => a + Math.abs(c - ar[i]), 0) < 90 || T.vneg.reduce((a, c, i) => a + Math.abs(c - ar[i]), 0) < 90;
    const band = near ? T.dot : T.accent;
    ctx.save();
    ctx.lineCap = 'butt';
    ctx.strokeStyle = band;
    const wires = doc.wires;
    for (let i = 0; i < wires.length; i++) {
      const w = wires[i];
      const ax = w[0] * G, ay = w[1] * G, bx = w[2] * G, by = w[3] * G;
      if (Math.max(ax, bx) < vx0 || Math.min(ax, bx) > vx1 || Math.max(ay, by) < vy0 || Math.min(ay, by) > vy1) continue;
      const pw = wp[i], px = bandWidth(pw, wref);
      if (!px) continue;
      const lw = Math.max(px, 1.2) / s, len = Math.hypot(bx - ax, by - ay);
      if (len < 1) continue;
      ctx.lineWidth = lw;
      // the band: how much power the wire carries
      ctx.setLineDash([]);
      ctx.globalAlpha = 0.28;
      ctx.beginPath(); ctx.moveTo(ax, ay); ctx.lineTo(bx, by); ctx.stroke();
      // the flow: dashes that move from the end the power comes from to the end it goes to
      ctx.globalAlpha = 0.9;
      if (still) {
        // reduced motion: an arrowhead at the middle instead of moving dashes
        const dir = pw >= 0 ? 1 : -1, ux = (bx - ax) / len * dir, uy = (by - ay) / len * dir, mx = (ax + bx) / 2, my = (ay + by) / 2, h = (px * 1.3 + 3) / s;
        ctx.fillStyle = band;
        ctx.beginPath(); ctx.moveTo(mx + ux * h, my + uy * h); ctx.lineTo(mx - ux * h * 0.6 - uy * h * 0.8, my - uy * h * 0.6 + ux * h * 0.8); ctx.lineTo(mx - ux * h * 0.6 + uy * h * 0.8, my - uy * h * 0.6 - ux * h * 0.8); ctx.closePath(); ctx.fill();
      } else {
        const dash = Math.max(7, px * 2.2) / s, gap = Math.max(9, px * 2.6) / s;
        ctx.setLineDash([dash, gap]);
        ctx.lineDashOffset = -(pw >= 0 ? 1 : -1) * this.energyPhase / s;
        ctx.beginPath(); ctx.moveTo(ax, ay); ctx.lineTo(bx, by); ctx.stroke();
      }
    }
    ctx.setLineDash([]); ctx.lineDashOffset = 0;
    // parts
    const P = m.partPower(avg), L = m.partLoss(avg), pref = m.partRef, lref = m.lossRef;
    const detail = s >= 0.5;
    ctx.font = `600 10px ${T.font}`;
    ctx.textAlign = 'center'; ctx.textBaseline = 'top';
    const lay = this.energyLayout(geo, plan);
    // a text on the ground colour, in the spot the layout found for it
    const badge = (k: number, txt: string, col: string, box: Rect) => {
      const r = lay.get(k);
      if (!r) return;
      // a text that had to go some way from its part is joined to it by a thin line
      const nx = Math.max(r[0], Math.min((box[0] + box[2]) / 2, r[2])), ny = Math.max(r[1], Math.min((box[1] + box[3]) / 2, r[3]));
      const px = Math.max(box[0], Math.min(nx, box[2])), py = Math.max(box[1], Math.min(ny, box[3]));
      if (Math.hypot(nx - px, ny - py) > 10) { ctx.globalAlpha = 0.5; ctx.strokeStyle = col; ctx.lineWidth = 1 / s; ctx.beginPath(); ctx.moveTo(px, py); ctx.lineTo(nx, ny); ctx.stroke(); }
      ctx.globalAlpha = 0.88; ctx.fillStyle = T.bg; ctx.fillRect(r[0], r[1], r[2] - r[0], r[3] - r[1]);
      ctx.globalAlpha = 1; ctx.fillStyle = col; ctx.fillText(txt, (r[0] + r[2]) / 2, r[1] + 2);
    };
    for (const g of partsInView(geo, [vx0, vy0, vx1, vy1])) {
      const k = g.idx, info = plan.info[k];
      if (!info || info.role === 'skip' || k >= P.length) continue;
      const [x0, y0, x1, y1] = g.box, p = P[k] + m.switching(plan.ids[k]);
      const rr = (x: number, y: number, w: number, h: number) => { ctx.beginPath(); (ctx as any).roundRect ? (ctx as any).roundRect(x, y, w, h, 3) : ctx.rect(x, y, w, h); };
      const fill = m.fill(k, avg);
      if (Number.isFinite(fill)) {
        // stored energy: a level rising in the symbol box, 0 at the bottom, its own 30 s peak at the top
        const mg = 3, bx = x0 - mg, by = y0 - mg, bw = x1 - x0 + 2 * mg, bh = y1 - y0 + 2 * mg;
        ctx.globalAlpha = 0.55; rr(bx, by, bw, bh); ctx.lineWidth = 1 / s; ctx.strokeStyle = T.accent; ctx.stroke();
        if (fill > 0) { ctx.globalAlpha = 0.5; ctx.fillStyle = T.accent; ctx.fillRect(bx, by + bh * (1 - fill), bw, bh * fill); }
      }
      // a part that only dissipates cannot give power: a negative figure there is the sampling, shown as nothing
      const dissipates = info.role === 'loss' || info.role === 'load';
      const heat = info.role === 'cap' || info.role === 'ind' ? L[k] : dissipates ? p : 0;
      if (heat > 0 && lref > 0 && heat > lref * 1e-2) {
        // heat: a wash that grows with the log of the loss against the hottest part
        const a = 0.08 + 0.32 * Math.min(1, Math.log10(heat / lref) / 2 + 1);
        ctx.globalAlpha = a; ctx.fillStyle = T.accent; rr(x0 - 3, y0 - 3, x1 - x0 + 6, y1 - y0 + 6); ctx.fill();
      }
      const big = Math.abs(p) > pref * 1e-3 && Math.abs(p) > 1e-12 && !(dissipates && p < 0);
      if (p < 0 && big) {
        // gives power: a solid outline
        ctx.globalAlpha = 0.95; ctx.strokeStyle = T.accent; ctx.lineWidth = 2 / s; rr(x0 - 4, y0 - 4, x1 - x0 + 8, y1 - y0 + 8); ctx.stroke();
      }
      // when the ledger says its averages cannot be trusted at this timebase (the panel shows "not measurable"), the
      // canvas shows no per-part numbers either: the same untrusted split must not appear on the parts
      if (!trusted) continue;
      if (detail && big) {
        const txt = (p < 0 ? 'gives ' : 'takes ') + eng(Math.abs(p), 'W', 3) + (Number.isFinite(fill) ? ' · holds ' + eng(avg ? m.eA[k] : m.eI[k], 'J', 3) : '');
        badge(k, txt, p < 0 ? T.accent : T.text, g.box);
      } else if (detail && Number.isFinite(fill)) {
        badge(k, 'holds ' + eng(avg ? m.eA[k] : m.eI[k], 'J', 3), T.text, g.box);
      }
    }
    ctx.restore();
  }

  drawOverPower(ctx: CanvasRenderingContext2D, doc: BscDoc, geo: Geometry, now: number, visible: (r: Rect) => boolean) {
    if (this.ratedDoc !== doc) {
      this.ratedDoc = doc; this.overRf = null;
      this.rated = [];
      doc.parts.forEach((p, i) => { if (isRated(p)) this.rated.push(i); });
    }
    const sd = S.stressDiags.peek();
    if (this.stressSeen !== sd || this.stressDoc !== doc) {
      this.stressSeen = sd; this.stressDoc = doc;
      const ids = new Set(sd.map(d => d.parts[0]));
      this.stressIdx = [];
      doc.parts.forEach((p, i) => { if (ids.has(p.id)) this.stressIdx.push(i); });
    }
    if (!this.rated.length && !this.stressIdx.length) { if (this.over.length) this.over = []; return; }
    const rf = S.readoutFrame.peek();
    if (this.overRf !== rf) {
      this.overRf = rf;
      this.over = [];
      if (rf) for (const i of this.rated) {
        const p = doc.parts[i], f = figures(p.pins.map(q => S.pointV(q, rf)), rf.pinI[i]);
        if (f && overOf(p, f)) this.over.push(i);
      }
    }
    const shown = this.over.concat(this.stressIdx.filter(i => !this.over.includes(i)));
    if (!shown.length) return;
    // 1.4 Hz between a faint and a strong red; reduced motion: steady
    const a = reducedMotion.peek() ? 0.7 : 0.55 + 0.3 * Math.sin(now / 1000 * 2 * Math.PI * 1.4);
    const T = this.theme;
    ctx.save();
    ctx.lineWidth = 2;
    for (const i of shown) {
      const g = geo.parts[i]?.idx === i ? geo.parts[i] : geo.parts.find(q => q.idx === i);
      if (!g || !visible(g.hit)) continue;
      const [x0, y0, x1, y1] = g.box, m = 5;
      ctx.beginPath();
      (ctx as any).roundRect ? (ctx as any).roundRect(x0 - m, y0 - m, x1 - x0 + 2 * m, y1 - y0 + 2 * m, 4) : ctx.rect(x0 - m, y0 - m, x1 - x0 + 2 * m, y1 - y0 + 2 * m);
      ctx.globalAlpha = a * 0.3; ctx.fillStyle = T.danger; ctx.fill();
      ctx.globalAlpha = a; ctx.strokeStyle = T.danger; ctx.stroke();
    }
    ctx.restore();
  }

  drawOverlays(doc: BscDoc, _geo: Geometry) {
    const ctx = this.ctx, T = this.theme, s = this.scale, lw = 1 / s;
    const t = C.tool.peek();
    const m = this.mouse;
    if (m && t.kind === 'place' && !this.drag) {
      const mouseAt = this.snap(m[0], m[1]);
      const cat = CATALOG[t.type];
      const proto = { type: t.type, variant: t.variant, p: { ...(cat?.params || {}), ...(t.variant && cat?.variantParams?.[t.variant] || {}), ...(t.params || {}) }, ...(t.extra || {}) };
      // a new isolated ground joins the domain placed last (docops add): the ghost names that domain, not the ISO1 default
      if (t.type === 'gnd' && t.variant === 'iso' && !gndDomain(t.params)) proto.p.net = [...doc.parts].reverse().map(q => (q.type === 'gnd' ? gndDomain(q.p) : '')).find(Boolean) || 'ISO1';
      // the part's body is centred on the pointer (the same anchor the click places it at)
      const at = this.placeAnchor(t, proto, mouseAt);
      let pins: Pt[] = [];
      try { pins = placePartPins(proto, at, { r: t.rot, m: t.mirror }); } catch { /* unusable symbol: the click reports the reason */ }
      const part: BscPart = { id: '', ...proto, pins, ...(pins.length === 1 ? { ...(t.rot ? { rot: t.rot } : {}), ...(t.mirror ? { mirror: true } : {}) } : {}) };
      const g = partGeom(part, -1);
      ctx.globalAlpha = 0.65;
      this.penTheme.ghost = T.sel;
      ctx.save(); ctx.transform(g.m[0], g.m[1], g.m[2], g.m[3], g.m[4], g.m[5]); drawSymbol(this.pen, g.def, g.s); ctx.restore();
      this.penTheme.ghost = undefined;
      ctx.globalAlpha = 1;
      ctx.fillStyle = T.sel;
      for (const q of part.pins) ctx.fillRect(q[0] * G - 2.5, q[1] * G - 2.5, 5, 5);
    } else if (m && t.kind === 'power' && !this.drag) {
      const at = this.snap(m[0], m[1]);
      ctx.globalAlpha = 0.65;
      const xth: ExtraTheme = { line: T.sel, text: T.sel, value: T.sel, label: T.sel, bg: T.bg, accent: T.sel, sel: T.sel, font: T.font, body: T.sel };
      drawConnectors(ctx, { ...C.doc.peek(), power: [{ net: t.net, at, style: t.style, ...(t.v !== undefined ? { v: t.v } : {}) }], globals: [], ports: [], sheets: [] }, [], xth, () => T.sel, new Set(), lw);
      ctx.globalAlpha = 1;
    } else if (m && t.kind !== 'select' && !this.drag) {
      const p = this.snap(m[0], m[1]);
      ctx.strokeStyle = T.sel; ctx.lineWidth = lw;
      ctx.strokeRect(p[0] * G - 5, p[1] * G - 5, 10, 10);
    }
    if (t.kind === 'wire' && m && !this.drag) {
      const p = this.snap(m[0], m[1]);
      if (this.isConnection(p)) { ctx.strokeStyle = T.sel; ctx.lineWidth = 2 * lw; ctx.beginPath(); ctx.arc(p[0] * G, p[1] * G, 7, 0, 6.2832); ctx.stroke(); }
    }
    if (this.drag && this.drag.kind === 'end' && this.drag.moved && m) {
      const f = this.drag.fixed, w = this.drag.wire, b = this.snap(m[0], m[1]);
      const c: Pt = w[1] === w[3] ? [b[0], f[1]] : [f[0], b[1]];
      // the old wire dimmed, the new one dashed
      ctx.strokeStyle = T.bg; ctx.lineWidth = 3 * lw; ctx.beginPath(); ctx.moveTo(w[0] * G, w[1] * G); ctx.lineTo(w[2] * G, w[3] * G); ctx.stroke();
      ctx.strokeStyle = T.sel; ctx.lineWidth = 2; ctx.setLineDash([6, 4]);
      ctx.beginPath(); ctx.moveTo(f[0] * G, f[1] * G); ctx.lineTo(c[0] * G, c[1] * G); ctx.lineTo(b[0] * G, b[1] * G); ctx.stroke();
      ctx.setLineDash([]);
      if (this.isConnection(b)) { ctx.lineWidth = 2 * lw; ctx.beginPath(); ctx.arc(b[0] * G, b[1] * G, 7, 0, 6.2832); ctx.stroke(); }
    }
    if (this.drag && this.drag.kind === 'wire' && this.drag.moved && m) {
      const a = this.drag.start, b = this.snap(m[0], m[1]);
      const c: Pt = this.wireVia === 'vh' ? [a[0], b[1]] : [b[0], a[1]];
      ctx.strokeStyle = T.sel; ctx.lineWidth = 2; ctx.setLineDash([6, 4]);
      ctx.beginPath(); ctx.moveTo(a[0] * G, a[1] * G); ctx.lineTo(c[0] * G, c[1] * G); ctx.lineTo(b[0] * G, b[1] * G); ctx.stroke();
      ctx.setLineDash([]);
      if (this.isConnection(b)) { ctx.lineWidth = 2 * lw; ctx.beginPath(); ctx.arc(b[0] * G, b[1] * G, 7, 0, 6.2832); ctx.stroke(); }
    }
    if ((t.kind === 'wire' || t.kind === 'bus') && this.wireStart && m) {
      const a = this.wireStart, b = this.snap(m[0], m[1]);
      const c: Pt = this.wireVia === 'vh' ? [a[0], b[1]] : [b[0], a[1]];
      ctx.strokeStyle = T.sel; ctx.lineWidth = 2; ctx.setLineDash([6, 4]);
      ctx.beginPath(); ctx.moveTo(a[0] * G, a[1] * G); ctx.lineTo(c[0] * G, c[1] * G); ctx.lineTo(b[0] * G, b[1] * G); ctx.stroke();
      ctx.setLineDash([]);
    }
    if (this.drag && this.drag.kind === 'gfx' && m) {
      const a = this.drag.start, b = this.snap(m[0], m[1]);
      ctx.strokeStyle = T.sel; ctx.lineWidth = 1.5 * lw; ctx.setLineDash([4 * lw, 3 * lw]);
      ctx.beginPath();
      if (this.drag.g === 'line') { ctx.moveTo(a[0] * G, a[1] * G); ctx.lineTo(b[0] * G, b[1] * G); }
      else if (this.drag.g === 'rect') ctx.rect(Math.min(a[0], b[0]) * G, Math.min(a[1], b[1]) * G, Math.abs(b[0] - a[0]) * G, Math.abs(b[1] - a[1]) * G);
      else ctx.arc(a[0] * G, a[1] * G, Math.hypot(b[0] - a[0], b[1] - a[1]) * G, 0, 6.2832);
      ctx.stroke(); ctx.setLineDash([]);
    }
    if (this.drag && this.drag.kind === 'box') {
      const [x0, y0] = this.toWorld(this.drag.sx, this.drag.sy), [x1, y1] = this.toWorld(this.drag.x2, this.drag.y2);
      ctx.strokeStyle = T.sel; ctx.lineWidth = lw; ctx.setLineDash(this.drag.x2 < this.drag.sx ? [4 * lw, 3 * lw] : []);
      ctx.strokeRect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0));
      ctx.setLineDash([]);
      ctx.globalAlpha = 0.06; ctx.fillStyle = T.sel; ctx.fillRect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0)); ctx.globalAlpha = 1;
    }
    void doc;
  }

  /* ------------------------------------------------------------ tooltip */
  /** The hover card; returns the voltage of the wire, pin or net label under the pointer (the legend marks it), else null.
   *  Values come from the frame the readouts show (the inspector's, at its update rate; paused, the paused moment). */
  updateTip(doc: BscDoc, geo: Geometry): number | null {
    const h = this.hover, tip = this.tip, m = this.mouse;
    const f = S.readoutFrame.peek() ?? S.frame.peek();
    // names come from the document (imports, AI): never markup
    const esc = (x: string) => String(x).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    // the live readouts' display floor (QL-05): solver residue reads 0, as in the inspector and measurements
    const ev = (x: number, unit: 'V' | 'A' | 'W') => eng(S.floored(x, unit), unit);
    if (this.pinHover && m && !this.drag) {
      // a pin: its voltage, the current into it and its part's power; a wire end: its net's voltage
      const p = f ? this.pinNear(m[0], m[1]) : null;
      let html = '', mv: number | null = null;
      if (p && f) {
        const n = f.netOfPoint.get(pkey(p[0], p[1]));
        mv = n === undefined ? NaN : f.nodeV[n];
        const pin = this.partPinAt(geo, p);
        const r = pin && pin.g.part.type !== 'gnd' ? S.partReading(pin.g.part.id, f) : null;
        if (pin && r) {
          const part = pin.g.part, nm = CATALOG[part.type]?.pinNames(part.variant, part.p)?.[pin.k];
          html = `<b>${esc(part.id)} pin ${pin.k + 1}${nm && nm !== String(pin.k + 1) ? ' · ' + esc(nm.toUpperCase()) : ''}</b><span>${esc(CATALOG[part.type]?.name || part.type)}</span>`
            + `<i>V</i><em>${ev(r.pinV[pin.k], 'V')}</em><i>I IN</i><em>${ev(r.pinI[pin.k] ?? NaN, 'A')}</em><i>P ${esc(part.id)}</i><em>${ev(r.p, 'W')}</em>`;
        } else {
          const name = netName(C.topology.peek(), C.topology.peek().netOf.get(pkey(p[0], p[1])), pathPrefix(C.sheetPath.peek()));
          html = `<b>${esc(name.startsWith('net at ') ? 'Net at ' + name.slice(7) : 'Net ' + name)}</b><i>V</i><em>${ev(mv, 'V')}</em>`;
        }
      }
      html += `<span style="margin:${html ? '4px 0 0' : '0'}">Drag to draw a wire</span>`;
      if (html !== this.tipHtml) { tip.innerHTML = html; this.tipHtml = html; }
      this.placeTip(m);
      return mv;
    }
    if (this.hoverDiag && m && !this.drag) {
      const d = this.hoverDiag;
      const html = `<b style="color:var(${d.severity === 'error' ? '--danger' : '--warn'})">${esc(d.code)}</b><span style="white-space:normal;max-width:320px;color:var(--text)">${esc(prettyNetText(d.message, C.root.peek()))}</span>${d.fix ? `<span style="white-space:normal;max-width:320px">${esc(prettyNetText(d.fix, C.root.peek()))}</span>` : ''}`;
      if (html !== this.tipHtml) { tip.innerHTML = html; this.tipHtml = html; }
      this.placeTip(m);
      return null;
    }
    if (!h || !m || this.drag || !f || this.preview || wheelBadgeOn()) { if (tip.classList.contains('on')) tip.classList.remove('on'); return null; }
    let html = '', mv: number | null = null;
    if (/^(pw|g|po):/.test(h)) {
      const m = /^(pw|g|po):(.*)@(-?\d+),(-?\d+)$/.exec(h);
      const n = m ? f.netOfPoint.get(pkey(+m[3], +m[4])) : undefined;
      const kind = m?.[1] === 'pw' ? 'Power flag' : m?.[1] === 'g' ? 'Global label' : 'Sheet port';
      mv = n === undefined ? NaN : f.nodeV[n];
      html = `<b>Net ${m ? esc(m[2]) : ''}</b><span>${kind}</span><i>V</i><em>${ev(mv, 'V')}</em>`;
    } else if (h.startsWith('sh:')) {
      const sh = (doc.sheets || []).find(x => 'sh:' + x.id === h);
      // (a box that is not on this sheet: the hover is left over from before the module was opened)
      if (!sh) { if (tip.classList.contains('on')) tip.classList.remove('on'); return null; }
      html = `<b>${esc(sh ? sh.name : h.slice(3))}</b><span>Module ${esc(h.slice(3))}${sh?.file ? ' · ' + esc(sh.file) : ''} · double-click to open · double-click a pin for its pin window</span>`;
      for (const sp of sh?.pins || []) { const q = sheetPinAt(sh!, sp); const n = f.netOfPoint.get(pkey(q[0], q[1])); const mark = sp.dir === 'in' ? ' (in)' : sp.dir === 'out' ? ' (out)' : ''; html += `<i>${esc(sp.name)}${mark}</i><em>${ev(n === undefined ? NaN : f.nodeV[n], 'V')}</em>`; }
    } else if (h.startsWith('gr:')) {
      if (tip.classList.contains('on')) tip.classList.remove('on');
      return null;
    } else if (h.startsWith('p:')) {
      const pr = doc.probes.find(q => 'p:' + q.label === h);
      const v = pr ? S.probeValue(pr, f, doc) : NaN;
      if (pr?.kind === 'v') mv = v;
      if (pr?.kind === 'q') {
        // a part's physical quantity: what it is, in its own unit
        const part = doc.parts.find(q => q.id === pr.part), what = readoutLabel(part?.type ?? '', pr.q ?? '')?.label ?? String(pr.q);
        const u = probeUnit(pr, doc);
        html = `<b>${esc(h.slice(2))}</b><span>Probe · ${esc(what)} of ${esc(String(pr.part))} · Del removes</span><i>${esc(String(pr.q))}</i><em>${isFinite(v) ? esc(engUnit(v, u)) : '–'}</em>`;
      } else
      html = `<b>${esc(h.slice(2))}</b><span>Probe · ${pr?.kind === 'i' ? 'current into ' + esc(String(pr.part)) : pr?.kind === 'vd' ? 'differential voltage' : 'node voltage'} · Del removes</span><i>${pr?.kind === 'i' ? 'I' : 'V'}</i><em>${ev(v, pr?.kind === 'i' ? 'A' : 'V')}</em>`;
    } else if (h.startsWith('l:')) {
      const m = /^l:(.*)@(-?\d+),(-?\d+)$/.exec(h);
      const n = m ? f.netOfPoint.get(pkey(+m[2], +m[3])) : undefined;
      mv = n === undefined ? NaN : f.nodeV[n];
      html = `<b>Net ${m ? esc(m[1]) : ''}</b><span>Net label</span><i>V</i><em>${ev(mv, 'V')}</em>`;
    } else if (isWireId(h)) {
      const i = this.wireIndex.get(h);
      const w = parseWireId(h)!;
      const n = f.netOfPoint.get(pkey(w[0], w[1]));
      // the name from the sheet's own topology (the frame's net ids are the engine's), same rule as probes and diagnostics
      const name = netName(C.topology.peek(), C.topology.peek().netOf.get(pkey(w[0], w[1])), pathPrefix(C.sheetPath.peek()));
      mv = n === undefined ? NaN : f.nodeV[n];
      html = `<b>${esc(name.startsWith('net at ') ? 'Net at ' + name.slice(7) : 'Net ' + name)}</b><span>Wire</span><i>V</i><em>${ev(mv, 'V')}</em><i>I</i><em>${ev(i !== undefined ? f.wireI[i] : NaN, 'A')}</em>`;
    } else {
      const g = geo.byId.get(h);
      if (!g) { tip.classList.remove('on'); return null; }
      const r = S.partReading(h, f);
      // a bypassed part has no numbers: the card says why
      const by = bypassOf(g.part);
      if (!r && by) html = `<b>${esc(h)}</b><span>${esc(CATALOG[g.part.type]?.name || g.part.type)}${g.value ? ' · ' + esc(g.value) : ''}</span><i>SIM</i><em>${by === 'short' ? 'Bypassed: short, a wire in the simulation' : 'Bypassed: open, left out of the simulation'}</em>`;
      else if (!r) { tip.classList.remove('on'); return null; }
      else {
        // a ground says which one it is: the main ground, or the isolated domain (its V is the float across the barrier)
        const dom = g.part.type === 'gnd' ? gndDomain(g.part.p) : '';
        const name = g.part.type === 'gnd' ? (dom ? `Isolated ground · ${dom}` : 'Main ground') : CATALOG[g.part.type]?.name || g.part.type;
        html = `<b>${esc(h)}</b><span>${esc(name)}${g.value ? ' · ' + esc(g.value) : ''}</span>`;
        if (g.part.type === 'gnd') html += dom ? `<i>V vs GND</i><em>${ev(r.pinV[0], 'V')}</em><i>I barrier</i><em>${ev(-r.pinI[0], 'A')}</em>` : `<i>I</i><em>${ev(-r.pinI[0], 'A')}</em>`;
        else html += `<i>V</i><em>${ev(r.v, 'V')}</em><i>I</i><em>${ev(r.i, 'A')}</em><i>P</i><em>${ev(r.p, 'W')}</em>`;
        const ex = f.extra?.[h];
        if (ex && typeof ex.duty === 'number') html += `<i>DUTY</i><em>${(ex.duty * 100).toFixed(1)}${TS}%</em>`;
        if (g.part.pins.length > 2 && g.part.pins.length <= 10) {
          const names = CATALOG[g.part.type]?.pinNames(g.part.variant, g.part.p) || [];
          g.part.pins.forEach((_, k) => { html += `<i>${esc((names[k] || String(k + 1)).toUpperCase())}</i><em>${ev(r.pinV[k], 'V')} · ${ev(r.pinI[k] ?? NaN, 'A')}</em>`; });
        }
      }
    }
    if (html !== this.tipHtml) { tip.innerHTML = html; this.tipHtml = html; }
    this.placeTip(m);
    void doc;
    return mv;
  }

  /** The part pin at grid point p (the first part with a pin there), or null. */
  partPinAt(geo: Geometry, p: Pt): { g: PartGeom; k: number } | null {
    for (const g of partsInView(geo, [p[0] * G - 1, p[1] * G - 1, p[0] * G + 1, p[1] * G + 1])) {
      const k = g.part.pins.findIndex(q => q[0] === p[0] && q[1] === p[1]);
      if (k >= 0) return { g, k };
    }
    return null;
  }

  placeTip(m: [number, number]) {
    const tip = this.tip;
    // m and w / h are screen px, the tip's size and its translate CSS px (they differ under the web app's CSS zoom)
    const tw = tip.offsetWidth || 160, th = tip.offsetHeight || 80;
    const mx = toCss(m[0]), my = toCss(m[1]), W = toCss(this.w), H = toCss(this.h);
    let x = mx + 16, y = my + 16;
    if (x + tw > W - 4) x = mx - tw - 12;
    if (y + th > H - 4) y = my - th - 12;
    tip.style.transform = `translate(${Math.round(Math.max(4, x))}px, ${Math.round(Math.max(4, y))}px)`;
    if (!tip.classList.contains('on')) tip.classList.add('on');
  }

  /* ------------------------------------------------------------ hit testing */
  hitTest(sx: number, sy: number, skipProbes = false): string | null {
    const [wx, wy] = this.toWorld(sx, sy);
    const geo = this.ensureGeo();
    const tol = Math.max(4, 7 / this.scale);
    const flagHit = hitExtras(geo.extras.filter(x => x.kind === 'power' || x.kind === 'global' || x.kind === 'port'), C.doc.peek(), wx, wy, tol);
    if (flagHit) return flagHit;
    if (!skipProbes) for (const ph of this.probeHits) if (wx >= ph.r[0] && wx <= ph.r[2] && wy >= ph.r[1] && wy <= ph.r[3]) return ph.id;
    for (const nl of geo.netLabels) if ((wx >= nl.x - 3 && wx <= nl.x + nl.w + 3 && wy >= nl.y - 3 && wy <= nl.y + nl.h + 3) || Math.hypot(wx - nl.at[0] * G, wy - nl.at[1] * G) <= 7) return nl.id;
    let best: string | null = null, bestArea = Infinity;
    for (const g of partsInView(geo, [wx - tol - 1, wy - tol - 1, wx + tol + 1, wy + tol + 1])) {
      const r = g.hit;
      if (wx < r[0] - tol || wx > r[2] + tol || wy < r[1] - tol || wy > r[3] + tol) continue;
      let ok = false;
      if (g.twoPin) {
        const a = g.part.pins[0], b = g.part.pins[1];
        ok = distSeg(wx, wy, a[0] * G, a[1] * G, b[0] * G, b[1] * G) <= Math.max(tol, (g.def.half ?? 8) * 0.9);
      } else {
        const bx = g.box;
        ok = (wx >= bx[0] - tol && wx <= bx[2] + tol && wy >= bx[1] - tol && wy <= bx[3] + tol) || g.part.pins.some(q => Math.hypot(wx - q[0] * G, wy - q[1] * G) <= tol);
      }
      if (!ok) continue;
      const area = (r[2] - r[0] + 1) * (r[3] - r[1] + 1);
      if (area < bestArea) { bestArea = area; best = g.part.id; }
    }
    if (best) return best;
    const doc = C.doc.peek();
    // wires: at least a quarter grid either side (at the default zoom a click a few px off a visible wire missed it)
    let bw: string | null = null, bd = Math.max(tol, 0.25 * G);
    for (const w of wiresNear(geo, doc, [wx - bd, wy - bd, wx + bd, wy + bd])) {
      const dd = distSeg(wx, wy, w[0] * G, w[1] * G, w[2] * G, w[3] * G);
      if (dd <= bd) { bd = dd; bw = wireId(w); }
    }
    if (bw) return bw;
    return hitExtras(geo.extras.filter(x => x.kind === 'bus' || x.kind === 'entry'), C.doc.peek(), wx, wy, tol)
      || hitExtras(geo.extras.filter(x => x.kind === 'sheet' || x.kind === 'graphic'), C.doc.peek(), wx, wy, tol);
  }

  /** pointer over a pin / wire end in the select tool (crosshair, "drag to draw a wire") */
  pinHover = false;
  /** The pin or wire end under screen point (sx, sy), or null: within max(8 px, 0.4 grid), not at box-level zoom. */
  pinNear(sx: number, sy: number): Pt | null {
    if (this.scale * G < 10) return null;
    const p = this.snap(sx, sy);
    const d = Math.hypot(this.ox + p[0] * G * this.scale - sx, this.oy + p[1] * G * this.scale - sy);
    return d <= Math.max(8, 0.4 * G * this.scale) && C.topology.peek().degree.has(pkey(p[0], p[1])) ? p : null;
  }

  /** True when grid point p is an existing connection (pin, wire end or on a wire). */
  isConnection(p: Pt): boolean {
    const topo = C.topology.peek();
    if (topo.degree.has(pkey(p[0], p[1]))) return true;
    for (const w of C.doc.peek().wires) {
      if (w[0] === w[2] && p[0] === w[0] && p[1] > Math.min(w[1], w[3]) && p[1] < Math.max(w[1], w[3])) return true;
      if (w[1] === w[3] && p[1] === w[1] && p[0] > Math.min(w[0], w[2]) && p[0] < Math.max(w[0], w[2])) return true;
    }
    return false;
  }

  /* ------------------------------------------------------------ input */
  bind() {
    const c = this.canvas;
    const pos = (e: MouseEvent): [number, number] => { const r = c.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    const on = <K extends keyof HTMLElementEventMap>(el: HTMLElement | Window | Document, ev: K, fn: (e: HTMLElementEventMap[K]) => void, opts?: AddEventListenerOptions) => {
      el.addEventListener(ev, fn as EventListener, opts);
      this.disposers.push(() => el.removeEventListener(ev, fn as EventListener, opts));
    };
    on(c, 'contextmenu', e => e.preventDefault());
    on(c, 'mousedown', e => this.onDown(e, pos(e)));
    on(window, 'mousemove', e => this.onMove(e, pos(e)));
    on(window, 'mouseup', e => this.onUp(e, pos(e)));
    on(c, 'mouseleave', () => { this.mouse = null; this.hover = null; this.markDirty(); });
    on(c, 'dblclick', e => this.onDbl(e, pos(e)));
    on(c, 'wheel', e => {
      e.preventDefault();
      // Alt+Wheel over a part steps its value (standard values); anywhere else Alt+Wheel zooms as before
      if (e.altKey && !e.ctrlKey && this.wheelPart(e)) return;
      // trackpad two-finger scroll pans; mouse wheel and pinch (ctrlKey) zoom around the cursor
      const trackpadPan = !e.ctrlKey && e.deltaMode === 0 && (e.deltaX !== 0 || (Math.abs(e.deltaY) < 40 && !Number.isInteger(e.deltaY)));
      if (trackpadPan) {
        this.ox -= e.deltaX; this.oy -= e.deltaY; this.anim = null;
        this.writeView(); this.viewChanged();
        return;
      }
      const [sx, sy] = pos(e), f = Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015));
      const ns = Math.max(MIN_ZOOM, Math.min(5, this.scale * f));
      this.ox = sx - (sx - this.ox) * ns / this.scale; this.oy = sy - (sy - this.oy) * ns / this.scale;
      this.scale = ns; this.anim = null;
      this.writeView(); this.viewChanged();
    }, { passive: false });
    // the window lost focus (Alt+Tab, a dialog of the OS): a held Space or a drag would never see its key / mouse release
    on(window, 'blur', () => {
      this.spaceDown = false;
      if (this.pressed) { const id = this.pressed; this.pressed = null; S.pressParam(id, 'state', 0); }
      if (this.drag) { this.drag = null; this.tagDrag = null; this.preview = null; this.markDirty(); }
    });
    // keys on the document, not the window: a document listener always runs before the window's bubble listeners, so
    // the editor's keys (R turns the part being placed, ...) come before the shell's commands however often the canvas
    // was mounted again (a window listener added later ran after the shell's). The shell's capture-phase keys, menus
    // and text fields still come first.
    on(document, 'keydown', e => this.onKey(e));
    on(document, 'keyup', e => {
      if (e.key === ' ' && this.spaceDown) {
        this.spaceDown = false;
        // a tap (no pan) runs what Space is bound to: Rotate (Shift: counter-clockwise) in the editor, run / pause in the
        // read-only viewer, which has no commands of its own
        if (!this.spaceUsed && !isTyping(e) && hotkeysEnabled.peek()) this.tapSpace(this.spaceShift);
      }
    });
  }

  /** Alt+Wheel over a part steps its main value: a resistor, capacitor or inductor through standard values (E12, or E24 /
   *  E96 when its tolerance is 5 % / 1 % or better), any other part's main value 1-2-5. The whole gesture is one undo
   *  step (a pause of 0.8 s starts the next). A small tile above the part shows the new value and its series. */
  private wheelGest: { id: string; t: number; n: number } | null = null;
  wheelPart(e: WheelEvent): boolean {
    const id = this.hover;
    if (!id || !allCommands().length) return false;
    const parts = C.doc.peek().parts, idx = parts.findIndex(p => p.id === id), part = parts[idx];
    const key = part ? (part.type === 'fuse' ? fuseValueKey(part) : MAIN_PARAM[part.type]) : undefined;
    if (!part || !key) return false;
    const dir = wheelDir(e);
    if (!dir) return true;
    const raw = part.p?.[key] ?? CATALOG[part.type]?.params[key];
    const cur = typeof raw === 'number' ? raw : typeof raw === 'string' ? engineValue(raw, part.type, key) : NaN;
    if (!isFinite(cur)) return false;
    const { value: nv, series } = partWheelStep(part.type, cur, dir, part.p?.tol);
    if (nv === cur) return true;
    const now = performance.now(), g = this.wheelGest;
    if (!g || g.id !== id || now - g.t > 800) this.wheelGest = { id, t: now, n: (g?.n ?? 0) + 1 }; else g.t = now;
    const unit = WHEEL_UNIT[key] ?? (key === 'amp' ? (part.type === 'isin' ? 'A' : 'V') : '');
    const text = engv(nv, unit);
    C.applyOps({ op: 'set', id, key, value: nv }, 'user', { merge: `wheel|${this.wheelGest!.n}|${id}.${key}`, mergeAny: true, summary: `${id}: ${text}` });
    // the ring takes in the part's body and its value label (the label beside a resistor, as on the approved screen)
    const pg = partGeom(parts[idx], idx), lb = this.ensureGeo().labels.get(id), r = this.canvas.getBoundingClientRect(), s = this.scale;
    const w = lb ? [Math.min(pg.box[0], lb.x), Math.min(pg.box[1], lb.y), Math.max(pg.box[2], lb.x + lb.w), Math.max(pg.box[3], lb.y + lb.h)] : pg.box;
    showWheelBadge({ left: r.left + w[0] * s + this.ox, top: r.top + w[1] * s + this.oy, right: r.left + w[2] * s + this.ox, bottom: r.top + w[3] * s + this.oy }, text, series);
    return true;
  }

  onDown(e: MouseEvent, [sx, sy]: [number, number]) {
    this.canvas.focus({ preventScroll: true });
    if (e.button === 1 || e.button === 2 || (e.button === 0 && this.spaceDown)) {
      if (this.spaceDown) this.spaceUsed = true;
      this.drag = { kind: 'pan', sx, sy, ox: this.ox, oy: this.oy, moved: false, button: e.button };
      return;
    }
    if (e.button !== 0) return;
    // a mark from the Diagnostics list, the Activity list or a diagnostic marker ends with the next click on the canvas
    if (C.highlights.peek() && !this.hoverDiag) C.highlight([]);
    const t = C.tool.peek();
    if (t.kind === 'place') {
      // a double-click drops one part, not two
      if (e.detail > 1) return;
      const cat = CATALOG[t.type];
      const proto = { type: t.type, variant: t.variant, p: { ...(cat?.params || {}), ...(t.variant && cat?.variantParams?.[t.variant] || {}), ...(t.params || {}) }, ...(t.extra || {}) };
      const at = this.placeAnchor(t, proto, this.snap(sx, sy));
      const before = new Set(C.doc.peek().parts.map(p => p.id));
      C.applyOps({ op: 'add', part: { type: t.type, variant: t.variant, p: { ...(t.params || {}) }, ...(t.extra || {}), at, rot: t.rot, mirror: t.mirror } }); // the add op merges the catalog and variant defaults
      const added = C.doc.peek().parts.filter(p => !before.has(p.id)).map(p => p.id);
      if (added.length) C.select(added);
      return;
    }
    if (t.kind === 'wire') {
      const p = this.snap(sx, sy);
      if (!this.wireStart) { this.wireStart = p; this.wireVia = null; this.markDirty(); return; }
      const a = this.wireStart;
      if (a[0] === p[0] && a[1] === p[1]) { this.wireStart = null; this.markDirty(); return; }
      const endsOnConnection = this.isConnection(p);
      this.drawWire(a, p);
      this.wireStart = endsOnConnection ? null : p;
      this.wireVia = null;
      return;
    }
    if (t.kind === 'probe') { this.probeAt(sx, sy, e.shiftKey); return; }
    if (t.kind === 'pick') { if (e.detail > 1) return; const p = this.snap(sx, sy); let done = false; try { done = t.onPick(p); } finally { if (done) C.setTool('select'); } return; }
    if (t.kind === 'power') { C.applyOps({ op: 'power', net: t.net, at: this.snap(sx, sy), style: t.style, ...(t.v !== undefined ? { v: t.v } : {}) }); return; }
    if (t.kind === 'busEntry') {
      const at = this.snap(sx, sy), dx = t.dir.includes('e') ? 1 : -1, dy = t.dir.includes('n') ? -1 : 1;
      C.applyOps({ op: 'busEntry', at, to: [at[0] + dx, at[1] + dy] });
      return;
    }
    if (t.kind === 'bus') {
      const p = this.snap(sx, sy);
      if (!this.wireStart) { this.wireStart = p; this.wireVia = null; this.markDirty(); return; }
      const a = this.wireStart;
      if (a[0] === p[0] && a[1] === p[1]) { this.wireStart = null; this.markDirty(); return; }
      C.applyOps({ op: 'bus', a, b: p, via: this.wireVia || 'hv' });
      this.wireStart = p; this.wireVia = null;
      return;
    }
    if (t.kind === 'global' || t.kind === 'port') {
      const at = this.snap(sx, sy), kind = t.kind;
      const put = (name: string) => C.applyOps(kind === 'global' ? { op: 'global', name, at } : { op: 'port', name, at });
      if (t.name) { put(t.name); return; }
      inlineEdit(this.host, sx, sy, { label: kind === 'global' ? 'Global label name' : 'Sheet port name', value: kind === 'global' ? 'SDA' : 'IN', validate: validName, hint: 'Enter to place · Esc to cancel', onCommit: put });
      return;
    }
    if (t.kind === 'graphic') {
      if (t.g === 'text') {
        // type the note right where it goes, as it will look (Ctrl+Enter or a click elsewhere places it)
        openNoteEditor({ at: this.snap(sx, sy) });
        return;
      }
      this.drag = { kind: 'gfx', g: t.g, start: this.snap(sx, sy) };
      return;
    }
    if (t.kind === 'label') {
      const at = this.snap(sx, sy);
      if (t.name) { C.applyOps({ op: 'label', name: t.name, at }); return; }
      inlineEdit(this.host, sx, sy, {
        label: 'Net label name', value: suggestLabel(), validate: validName, hint: 'Enter to place · Esc to cancel',
        onCommit: name => { C.applyOps({ op: 'label', name, at }); lastLabel = name; },
      });
      return;
    }
    // Analysis view: clicks request traces (cross-probing) instead of selecting
    // Split view: Alt+click adds a trace and a plain click edits (a click to focus the canvas added "V N(20,6)" to the
    // plot); "Pick on schematic" from the setup takes plain clicks
    const xprobe = C.crossProbe.peek() && (e.altKey || pickOnSchematic.peek());
    if (xprobe) { this.crossProbeAt(sx, sy); return; }
    const additive = e.shiftKey || e.ctrlKey || e.metaKey;
    // press on a pin / wire end and drag: draw a wire from it. Tested before the diagnostic markers: an unconnected
    // pin's marker sits right on the pin, and the press used to select the diagnostic instead of starting the wire
    const p = additive ? null : this.pinNear(sx, sy);
    if (p) {
      // a free wire end, or an end of a selected wire: move that end (shorten / lengthen); otherwise draw a new wire
      const ends = C.doc.peek().wires.filter(w => (w[0] === p[0] && w[1] === p[1]) || (w[2] === p[0] && w[3] === p[1]));
      const sel = C.selection.peek();
      const free = ends.length === 1 && (C.topology.peek().degree.get(pkey(p[0], p[1])) || 0) <= 1;
      const w = free ? ends[0] : ends.find(x => sel.includes(`w:${x[0]},${x[1]},${x[2]},${x[3]}`));
      if (w) {
        const fixed: Pt = w[0] === p[0] && w[1] === p[1] ? [w[2], w[3]] : [w[0], w[1]];
        this.drag = { kind: 'end', sx, sy, wire: [w[0], w[1], w[2], w[3]], fixed, start: p, moved: false };
        return;
      }
      this.drag = { kind: 'wire', sx, sy, start: p, moved: false };
      return;
    }
    // select tool: clicking a diagnostic marker highlights what it names
    if (this.hoverDiag) { const d = this.hoverDiag; C.highlight(d.parts, d.at, d.code); C.select(d.parts.filter(id => C.doc.peek().parts.some(p => p.id === id))); return; }
    // clicking a pinned note dismisses it
    if (this.clickNote(sx, sy)) return;
    {
      // a probe's value tag: drag it anywhere (double-click puts it back in its automatic place)
      const [wx, wy] = this.toWorld(sx, sy);
      const th = this.probeHits.find(ph => ph.tag && wx >= ph.r[0] && wx <= ph.r[2] && wy >= ph.r[1] && wy <= ph.r[3]);
      if (th && th.tag && !additive) {
        C.select([th.id]);
        this.drag = { kind: 'tag', label: th.label, sx, sy, anchor: th.tag.anchor, r0: th.r, moved: false };
        return;
      }
    }
    const hit = this.hitTest(sx, sy);
    const hp = hit ? C.doc.peek().parts.find(p => p.id === hit) : undefined;
    if (hp && hp.type === 'sw' && /^push_/.test(hp.variant || '')) {
      // momentary: pressed while the mouse is down (engine only, not an edit)
      S.pressParam(hp.id, 'state', 1);
      this.pressed = hp.id;
    }
    if (hit) {
      let ids = C.selection.peek();
      if (additive) {
        ids = ids.includes(hit) ? ids.filter(i => i !== hit) : [...ids, hit];
        C.select(ids);
      } else if (!ids.includes(hit)) { ids = [hit]; C.select(ids); }
      this.drag = { kind: 'move', sx, sy, start: this.snap(sx, sy), ids: C.selection.peek(), dx: 0, dy: 0, moved: false, clickId: hit, additive };
    } else {
      if (!additive) C.select([]);
      this.drag = { kind: 'box', sx, sy, x2: sx, y2: sy, additive };
    }
  }

  onMove(_e: MouseEvent, [sx, sy]: [number, number]) {
    const inside = sx >= 0 && sy >= 0 && sx <= this.w && sy <= this.h;
    const dr = this.drag;
    if (dr) {
      if (dr.kind === 'pan') {
        if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 3) dr.moved = true;
        this.ox = dr.ox + sx - dr.sx; this.oy = dr.oy + sy - dr.sy; this.anim = null;
        this.writeView();
      } else if (dr.kind === 'move') {
        if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 3) dr.moved = true;
        if (dr.moved) {
          const p = this.snap(sx, sy);
          const dx = p[0] - dr.start[0], dy = p[1] - dr.start[1];
          if (dx !== dr.dx || dy !== dr.dy) {
            dr.dx = dx; dr.dy = dy;
            this.pendingPreview = { ids: dr.ids, dx, dy };
          }
        }
      } else if (dr.kind === 'box') { dr.x2 = sx; dr.y2 = sy; }
      else if (dr.kind === 'tag') {
        if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 3) dr.moved = true;
        if (dr.moved) { this.tagDrag = { label: dr.label, x: dr.r0[0] + (sx - dr.sx) / this.scale, y: dr.r0[1] + (sy - dr.sy) / this.scale }; this.markDirty(); }
      }
      else if (dr.kind === 'end') { if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 3) dr.moved = true; this.markDirty(); }
      else if (dr.kind === 'wire') {
        if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 3) dr.moved = true;
        const p = this.snap(sx, sy), a = dr.start;
        if (p[0] === a[0] && p[1] === a[1]) this.wireVia = null;
        else if (!this.wireVia) this.wireVia = Math.abs(p[0] - a[0]) >= Math.abs(p[1] - a[1]) ? 'hv' : 'vh';
      }
      this.mouse = [sx, sy];
      if (dr.kind === 'pan') this.viewChanged(); else if (dr.kind === 'move') this.markDirty(); else this.needDraw = true;
      return;
    }
    if (!inside) { if (this.mouse) { this.mouse = null; this.hover = null; this.markDirty(); } return; }
    this.mouse = [sx, sy];
    const t = C.tool.peek();
    if ((t.kind === 'wire' || t.kind === 'bus') && this.wireStart) {
      const p = this.snap(sx, sy), a = this.wireStart;
      if (p[0] === a[0] && p[1] === a[1]) this.wireVia = null;
      else if (!this.wireVia) this.wireVia = Math.abs(p[0] - a[0]) >= Math.abs(p[1] - a[1]) ? 'hv' : 'vh';
    }
    const [wx, wy] = this.toWorld(sx, sy);
    // over a pin the press draws a wire: its diagnostic marker neither takes the hover nor shows its card
    this.pinHover = t.kind === 'select' && !pickOnSchematic.peek() && !_e.altKey && !!this.pinNear(sx, sy);
    const dh = t.kind === 'select' && !this.pinHover ? this.diagHits.find(x => wx >= x.r[0] && wx <= x.r[2] && wy >= x.r[1] && wy <= x.r[3]) : undefined;
    this.hoverDiag = dh ? dh.d : null;
    const h = !dh && (t.kind === 'select' || t.kind === 'probe') ? this.hitTest(sx, sy) : null;
    if (h !== this.hover) { this.hover = h; this.baseDirty = true; }
    if (t.kind === 'select') {
      const cur = this.pinHover ? 'crosshair' : h ? 'pointer' : 'default';
      if (this.canvas.style.cursor !== cur) this.canvas.style.cursor = cur;
    }
    this.needDraw = true;
  }

  updatePreview(ids: string[], dx: number, dy: number) {
    if (!dx && !dy) { this.preview = null; return; }
    try {
      const r = { doc: previewMove(C.doc.peek(), ids, dx, dy) };
      this.ctx.save(); this.ctx.setTransform(1, 0, 0, 1, 0, 0);
      const geo = buildGeometryLite(r.doc, this.ensureGeo());
      this.ctx.restore();
      this.preview = { doc: r.doc, geo, topo: buildTopology(r.doc), dx, dy, ids: new Set(ids) };
    } catch { this.preview = null; }
  }

  onUp(e: MouseEvent, [sx, sy]: [number, number]) {
    if (this.pressed) { const id = this.pressed; this.pressed = null; S.pressParam(id, 'state', 0); }
    const dr = this.drag;
    if (!dr) return;
    this.drag = null;
    if (dr.kind === 'pan') {
      if (!dr.moved && dr.button === 2) {
        // right click without drag: finish wire chain / leave placing / part context menu
        if (this.wireStart) this.wireStart = null;
        else if (C.tool.peek().kind !== 'select') C.setTool('select');
        else {
          const hit = this.hitTest(sx, sy);
          if (hit && isWireId(hit)) { const w = parseWireId(hit)!; showNetMenu(this.host, sx, sy, [w[0], w[1]], this.netDisplayAt([w[0], w[1]])); }
          else if (hit && /^(l|pw|g|po):/.test(hit)) { const m = /@(-?\d+),(-?\d+)$/.exec(hit)!; const at: Pt = [+m[1], +m[2]]; showNetMenu(this.host, sx, sy, at, this.netDisplayAt(at)); }
          else if (hit && C.doc.peek().parts.some(p => p.id === hit)) showPartMenu(this.host, sx, sy, hit, this.pinsNear(sx, sy));
          else if (hit && hit.startsWith('sh:')) showSheetMenu(this.host, sx, sy, hit.slice(3));
          else if (hit && hit.startsWith('gr:')) showGraphicMenu(this.host, sx, sy, hit);
          else if (hit && hit.startsWith('p:')) showProbeMenu(this.host, sx, sy, hit.slice(2));
          // a pin's lead (outside the part's body) of a part with three or more pins: that part, with the pin current
          else if (!hit && this.pinsNear(sx, sy).length) { const pins = this.pinsNear(sx, sy); showPartMenu(this.host, sx, sy, pins[0].id, pins); }
          else if (!hit) showCanvasMenu(this.host, sx, sy, this.snap(sx, sy));
        }
      }
    } else if (dr.kind === 'move') {
      this.preview = null; this.pendingPreview = null;
      if (dr.moved && (dr.dx || dr.dy)) {
        // moved wires, labels and flags stay selected under their new ids
        C.moveElements(dr.ids, dr.dx, dr.dy);
      } else if (!dr.moved && dr.clickId && !dr.additive) {
        // click toggles / cycles a switch
        toggleSwitch(dr.clickId, dr.start);
        C.select([dr.clickId]);
      }
    } else if (dr.kind === 'tag') {
      const td = this.tagDrag;
      this.tagDrag = null;
      if (dr.moved && td) {
        // grid units from the probed point, to a quarter unit
        const q = (v: number) => Math.round((v / G) * 4) / 4;
        C.applyOps({ op: 'set', id: 'p:' + dr.label, key: 'tag', value: [q(td.x - dr.anchor[0]), q(td.y - dr.anchor[1])] } as any, 'user', { summary: `Moved the ${dr.label} tag` });
      }
    } else if (dr.kind === 'gfx') {
      const b = this.snap(sx, sy), a = dr.start;
      if (a[0] !== b[0] || a[1] !== b[1]) C.applyOps({ op: 'graphic', g: { kind: dr.g, at: a, to: b } });
    } else if (dr.kind === 'end') {
      const b = this.snap(sx, sy), f = dr.fixed, w = dr.wire;
      if (dr.moved && (b[0] !== dr.start[0] || b[1] !== dr.start[1])) {
        const ops: any[] = [{ op: 'del', ids: [`w:${w[0]},${w[1]},${w[2]},${w[3]}`] }];
        if (b[0] !== f[0] || b[1] !== f[1]) ops.push({ op: 'wire', a: f, b, via: w[1] === w[3] ? 'hv' : 'vh', avoid: true });
        C.applyOps(ops);
      } else { const hit = this.hitTest(sx, sy); C.select(hit ? [hit] : []); }
    } else if (dr.kind === 'wire') {
      const b = this.snap(sx, sy), a = dr.start;
      if (dr.moved && (a[0] !== b[0] || a[1] !== b[1])) this.drawWire(a, b);
      else { const hit = this.hitTest(sx, sy); C.select(hit ? [hit] : []); }
      this.wireVia = null;
    } else if (dr.kind === 'box') {
      const [x0, y0] = this.toWorld(Math.min(dr.sx, sx), Math.min(dr.sy, sy)), [x1, y1] = this.toWorld(Math.max(dr.sx, sx), Math.max(dr.sy, sy));
      if (Math.abs(sx - dr.sx) + Math.abs(sy - dr.sy) > 4) {
        const geo = this.ensureGeo(), doc = C.doc.peek();
        // left-to-right selects what is fully inside, right-to-left also what the box touches (CAD convention)
        const crossing = sx < dr.sx;
        const inR = (x: number, y: number) => x >= x0 && x <= x1 && y >= y0 && y <= y1;
        const touches = (r: Rect) => r[0] <= x1 && r[2] >= x0 && r[1] <= y1 && r[3] >= y0;
        const ids: string[] = [];
        for (const g of geo.parts) if (crossing ? touches(g.box) : inR(g.box[0], g.box[1]) && inR(g.box[2], g.box[3])) ids.push(g.part.id);
        for (const w of doc.wires) {
          const r: Rect = [Math.min(w[0], w[2]) * G, Math.min(w[1], w[3]) * G, Math.max(w[0], w[2]) * G, Math.max(w[1], w[3]) * G];
          if (crossing ? touches(r) : inR(w[0] * G, w[1] * G) && inR(w[2] * G, w[3] * G)) ids.push(wireId(w));
        }
        for (const l of doc.labels) if (inR(l.at[0] * G, l.at[1] * G)) ids.push(labelId(l));
        // power flags, global labels, ports, sheets, graphics and buses: a block box-selected and moved takes them along
        // (left behind, they would only stay connected through stretched wires)
        for (const x of geo.extras) if (crossing ? touches(x.box) : inR(x.box[0], x.box[1]) && inR(x.box[2], x.box[3])) ids.push(x.id);
        C.select(dr.additive ? [...C.selection.peek(), ...ids] : ids);
      }
    }
    this.markDirty();
    void e;
  }

  onDbl(_e: MouseEvent, [sx, sy]: [number, number]) {
    const t = C.tool.peek();
    if (t.kind === 'wire') { this.wireStart = null; this.markDirty(); return; }
    // placing: the double-click only dropped a part (it must not open the model dialog of the new part)
    if (t.kind === 'place') return;
    // double-click a probe tag: name the probe (a tag the user placed goes back beside its probe from the probe's menu)
    {
      const [wx, wy] = this.toWorld(sx, sy);
      const th = this.probeHits.find(ph => ph.tag && wx >= ph.r[0] && wx <= ph.r[2] && wy >= ph.r[1] && wy <= ph.r[3]);
      const pr = th ? C.doc.peek().probes.find(q => q.label === th.label) : undefined;
      if (pr && th) { renameProbeInline(this.host, th.r[0] * this.scale + this.ox - 8, th.r[3] * this.scale + this.oy + 4, pr.label); return; }
    }
    // double-click a part's value label: edit its main value in place ("4k7", "10u", ...)
    {
      const [wx, wy] = this.toWorld(sx, sy);
      for (const lb of this.ensureGeo().labels.values()) {
        if (wx < lb.x || wx > lb.x + lb.w || wy < lb.y || wy > lb.y + lb.h) continue;
        if (!editPartValue(this.host, lb.x * this.scale + this.ox - 8, (lb.y + lb.h) * this.scale + this.oy - 4, lb.owner)) break;
        return;
      }
    }
    const hit = this.hitTest(sx, sy);
    // a double-click on a pin of a module opens that module's pin window (the wire or the box under it does not matter;
    // a label, flag or probe on the pin keeps its own double-click)
    if (!(hit && /^(l|pw|g|po|p|gr):/.test(hit))) {
      const hs = (C.doc.peek().sheets || []).find(sh => (sh.pins || []).some(sp => { const q = sheetPinAt(sh, sp); return Math.hypot(q[0] * G * this.scale + this.ox - sx, q[1] * G * this.scale + this.oy - sy) <= 9; }));
      if (hs) { showModulePins(hs.id); return; }
    }
    if (hit && hit.startsWith('l:')) {
      // rename a net label
      const m = /^l:(.*)@(-?\d+),(-?\d+)$/.exec(hit);
      if (!m) return;
      const at: Pt = [+m[2], +m[3]];
      inlineEdit(this.host, at[0] * G * this.scale + this.ox, at[1] * G * this.scale + this.oy, {
        label: `Rename net ${m[1]}`, value: m[1], validate: validName,
        onCommit: name => { if (name !== m[1]) C.applyOps([{ op: 'del', ids: [hit] }, (() => { const o = C.doc.peek().labels.find(l => labelId(l) === hit); return { op: 'label' as const, name, at, value: o?.value, dir: o?.dir, dirHand: o?.dirHand }; })()], 'user', { summary: `Renamed net ${m[1]} to ${name}` }); },
      });
      return;
    }
    // a power flag, global label or sheet port takes a new name in place (only net labels did; the others had to be
    // deleted and placed again)
    const fl = hit ? /^(pw|g|po):(.*)@(-?\d+),(-?\d+)$/.exec(hit) : null;
    if (fl) {
      const at: Pt = [+fl[3], +fl[4]], kind = fl[1], was = fl[2];
      inlineEdit(this.host, at[0] * G * this.scale + this.ox, at[1] * G * this.scale + this.oy, {
        label: `Rename ${kind === 'pw' ? 'power flag' : kind === 'g' ? 'global label' : 'sheet port'} ${was}`, value: was, validate: validName,
        onCommit: name => { if (name !== was && C.applyOps({ op: 'set', id: hit!, key: kind === 'pw' ? 'net' : 'name', value: name }, 'user', { summary: `Renamed ${was} to ${name}` })) C.select([`${kind}:${name}@${at[0]},${at[1]}`]); },
      });
      return;
    }
    // a text note: edit its text (the same as its context menu's Edit text)
    if (hit && hit.startsWith('gr:')) { if (!openNoteEditor({ index: +hit.slice(3) })) editGraphicText(this.host, sx, sy, hit); return; }
    if (hit && hit.startsWith('sh:')) { openSheetById(hit.slice(3)); return; }
    // a Subcircuit / IC without a vendor model: its inside is drawn as a sheet (with a model: the model dialog, below)
    if (hit && isBlankSubckt(C.doc.peek().parts.find(p => p.id === hit))) { editSubcircuit(hit); return; }
    if (hit && !isWireId(hit) && !hit.startsWith('p:') && !hit.startsWith('gr:') && !/^(pw|g|po):/.test(hit)) openModelDialog(hit, 'library');
  }

  /** User-facing short name of the net at grid point p (probe labels, menu heads; see netname.ts). */
  netDisplayAt(p: Pt): string { const t = C.topology.peek(); return netShortName(t, t.netOf.get(pkey(p[0], p[1])), pathPrefix(C.sheetPath.peek())); }
  /** Flat net name of grid point p in the open sheet (see probeRequest). */
  netNameAt(p: Pt): string {
    const topo = C.topology.peek(), d = C.doc.peek();
    const n = topo.netOf.get(pkey(p[0], p[1]));
    const prefix = pathPrefix(C.sheetPath.peek());
    const nm = n !== undefined ? topo.netNames.get(n) : undefined;
    // global names stay bare: power flags, global labels and isolated ground domains (the engines name a domain's net
    // after the domain in every sheet; "S1/ISO1" found no trace)
    if (nm) return (d.power || []).some(x => x.net === nm) || (d.globals || []).some(x => x.name === nm) || d.parts.some(p => p.type === 'gnd' && gndDomain(p.p) === nm) ? nm : prefix + nm;
    if (n === 0 && topo.hasGround) return '0';
    // unnamed net: its lexicographically smallest grid point (x, then y) in this sheet (same rule as the Rust netlister)
    let bx = p[0], by = p[1];
    if (n !== undefined) for (const [k, nn] of topo.netOf) {
      if (nn !== n) continue;
      const [x, y] = k.split(',').map(Number);
      if (x < bx || (x === bx && y < by)) { bx = x; by = y; }
    }
    return `${prefix}N@${bx},${by}`;
  }
  crossProbeAt(sx: number, sy: number) {
    const hit = this.hitTest(sx, sy, true);
    if (!hit) return;
    const [wx, wy] = this.toWorld(sx, sy);
    const prefix = pathPrefix(C.sheetPath.peek());
    // the trace is named like the hover card ("V OUT", "V R1 pin 2"), never by the netlister's grid name ("V N(20,6)")
    const reqV = (at: Pt) => { const net = this.netNameAt(at); C.probeRequest.value = { kind: 'v', net, at, label: 'V ' + this.netDisplayAt(at), t: Date.now() }; };
    if (isWireId(hit)) {
      // name the net by a wire endpoint (a real connection point of the netlist)
      const w = parseWireId(hit)!;
      reqV([w[0], w[1]]);
      return;
    }
    const m = /^(l|pw|g|po):.*@(-?\d+),(-?\d+)$/.exec(hit);
    if (m) { reqV([+m[2], +m[3]]); return; }
    const part = C.doc.peek().parts.find(p => p.id === hit);
    if (!part) return;
    const near = part.pins.findIndex(q => Math.hypot(wx - q[0] * G, wy - q[1] * G) < 10);
    if (near >= 0 || part.pins.length !== 2) { reqV(part.pins[Math.max(0, near)]); return; }
    C.probeRequest.value = { kind: 'i', part: prefix + part.id, label: 'I ' + prefix + part.id, t: Date.now() };
  }

  /** The pin whose lead world point (wx, wy) is on: the one nearest pin within 1.2 grid units of the click, when no
   *  other pin is about as near (a click between two pins picks neither). */
  leadNear(part: BscPart, wx: number, wy: number): number {
    const ds = part.pins.map(q => Math.hypot(wx - q[0] * G, wy - q[1] * G));
    const k = ds.indexOf(Math.min(...ds));
    if (k < 0 || ds[k] > 1.2 * G) return -1;
    return ds.every((d, j) => j === k || d > ds[k] + 0.4 * G) ? k : -1;
  }
  /** The pins of parts with three or more pins that a click at screen point (sx, sy) is on or next to (within 0.8 grid
   *  unit of the pin's point; the nearest pin of each part): a transistor's base shares its point with the resistor
   *  that drives it, so the resistor's menu offers the base current too. Nearest first. */
  pinsNear(sx: number, sy: number): { id: string; k: number }[] {
    const [wx, wy] = this.toWorld(sx, sy), out: { id: string; k: number; d: number }[] = [];
    for (const part of C.doc.peek().parts) {
      if (part.pins.length < 3 || part.type === 'gnd') continue;
      let k = -1, bd = 0.8 * G;
      part.pins.forEach((q, j) => { const d = Math.hypot(wx - q[0] * G, wy - q[1] * G); if (d <= bd) { bd = d; k = j; } });
      if (k >= 0) out.push({ id: part.id, k, d: bd });
    }
    return out.sort((a, b) => a.d - b.d).map(({ id, k }) => ({ id, k }));
  }

  /** Probe tool click; `singleEnded` (Shift) reads against GND even on an isolated side (see netProbe). */
  probeAt(sx: number, sy: number, singleEnded = false) {
    const hit = this.hitTest(sx, sy, true);
    const [wx, wy] = this.toWorld(sx, sy);
    const doc = C.doc.peek();
    if (!hit) return;
    // the value tag goes where you clicked (along a wire, on a part's body); a click on the point itself keeps the
    // automatic place beside the ring
    const probeOnce = (pr: BscProbe) => {
      const anc = pr.kind === 'i' ? (q => q && (q.pins[probePin(pr)] ?? q.pins[0]))(doc.parts.find(q => q.id === pr.part)) : pr.at;
      if (!anc) return placeProbe(pr);
      const dx = wx / G - anc[0], dy = wy / G - anc[1];
      const q4 = (v: number) => Math.round(v * 4) / 4;
      const m = C.probeMeter.peek() ? { value: true } : {};
      // the Meter probe on a net or part that already has a probe: that probe shows its value (it only said it exists)
      const have = C.probeMeter.peek() ? existingProbe(pr) : undefined;
      if (have && have.value !== true) {
        C.applyOps({ op: 'set', id: 'p:' + have.label, key: 'value', value: true } as any, 'user', { summary: `${have.label}: value shown on the schematic` });
        C.select(['p:' + have.label]);
        showToast(`${have.label} now shows its value on the schematic`, 3000);
        return true;
      }
      return placeProbe(Math.hypot(dx, dy) < 0.6 ? { ...pr, ...m } : { ...pr, ...m, tag: [q4(dx), q4(dy - 0.35)] });
    };
    if (isWireId(hit)) {
      const w = parseWireId(hit)!;
      const p = this.snap(sx, sy);
      // the wire end nearer the click: only connection points carry a net (a point inside a wire reads nothing)
      const at: Pt = Math.abs(p[0] - w[0]) + Math.abs(p[1] - w[1]) <= Math.abs(p[0] - w[2]) + Math.abs(p[1] - w[3]) ? [w[0], w[1]] : [w[2], w[3]];
      probeOnce(netProbe(at, singleEnded));
      return;
    }
    // a net label, power flag, global label or port probes its net; a sheet the pin clicked (these clicks did nothing)
    const fm = /^(l|pw|g|po):.*@(-?\d+),(-?\d+)$/.exec(hit);
    const sh = hit.startsWith('sh:') ? (doc.sheets || []).find(s => 'sh:' + s.id === hit) : undefined;
    const fat: Pt | undefined = fm ? [+fm[2], +fm[3]] : sh?.pins.map(sp => sheetPinAt(sh, sp)).find(q => Math.hypot(wx - q[0] * G, wy - q[1] * G) < 10);
    if (fat) { probeOnce(netProbe(fat, singleEnded)); return; }
    const part = doc.parts.find(p => p.id === hit);
    if (!part) return;
    const near = part.pins.findIndex(q => Math.hypot(wx - q[0] * G, wy - q[1] * G) < 10);
    // a pin probes its net, named like the hover card ("V OUT", "V R1 pin 2"; "R1.b" was a notation used nowhere else)
    if (near >= 0 && part.type !== 'gnd') probeOnce(netProbe(part.pins[near], singleEnded));
    // on a part with three or more pins, a click on a pin's lead (next to its end, not on it) probes the current into
    // that pin; the body's middle probes a voltage as before
    else if (part.pins.length >= 3 && part.type !== 'gnd' && this.leadNear(part, wx, wy) >= 0) probeOnce(pinCurrentProbe(part.id, this.leadNear(part, wx, wy))!);
    else if (part.pins.length === 2 && part.type !== 'gnd') probeOnce({ label: `I ${part.id}`, kind: 'i', part: part.id });
    else if (part.pins.length) probeOnce(netProbe(part.pins[part.pins.length > 1 ? 1 : 0], singleEnded));
  }

  /** A tap of Space (pressed and released without a pan): the command bound to Space or Shift+Space. */
  tapSpace(shift: boolean) {
    const c = findCommand(shift ? 'Shift+Space' : 'Space');
    if (c) {
      if (c.id === 'edit.rotate' || c.id === 'edit.rotateCcw') { if (!c.enabled || c.enabled()) this.turn(c.id === 'edit.rotateCcw' ? -1 : 1); }
      else runCommand(c.id);
    } else if (!allCommands().length && !shift) S.toggle();   // the viewer registers no commands: Space runs / pauses
    this.markDirty();
  }

  /** Turn the part being placed (the ghost), or the selection, a quarter turn. While a part is being dragged it turns in
   *  place under the mouse: the drag goes on with the turned parts (their wires and labels may take new ids). */
  turn(dir: 1 | -1) {
    const t = C.tool.peek();
    if (t.kind === 'place') { C.tool.value = { ...t, rot: (t.rot + (dir < 0 ? 3 : 1)) & 3 }; return; }
    C.rotateSelection('user', dir);
    const dr = this.drag;
    if (dr && dr.kind === 'move') {
      dr.ids = C.selection.peek();
      if (dr.moved && (dr.dx || dr.dy)) this.pendingPreview = { ids: dr.ids, dx: dr.dx, dy: dr.dy };
    }
  }

  onKey(e: KeyboardEvent) {
    if (isTyping(e) || !hotkeysEnabled.peek() || e.defaultPrevented) return;
    const lk = latinKey(e), k = lk.length === 1 ? lk.toLowerCase() : lk;
    const mod = e.ctrlKey || e.metaKey;
    const t = C.tool.peek();
    const handled = () => { e.preventDefault(); this.markDirty(); };
    // Space: a tap runs its command on release, held with a mouse drag it pans (keyup, onDown)
    if (k === ' ' && !mod && !e.altKey) { if (!this.spaceDown) { this.spaceDown = true; this.spaceUsed = false; this.spaceShift = e.shiftKey; } return handled(); }
    // keys the app keeps fixed (listed so in Keyboard shortcuts): Esc, Backspace closing a sheet, the arrows, Tab on a ground
    if (!mod && !e.altKey) {
      if (k === 'Escape') {
        if (this.drag) { this.drag = null; this.tagDrag = null; this.preview = null; }
        else if (this.wireStart) this.wireStart = null;
        else if (t.kind !== 'select') C.setTool('select');
        else { C.select([]); C.highlight([]); }
        return handled();
      }
      if (k === 'Backspace' && !C.selection.peek().length && C.sheetPath.peek().length) { C.closeSheet(); return handled(); }
      // placing a ground: Tab steps main ground → each isolated domain of the sheet → a new domain (starting ISO2 meant
      // typing its name in the inspector)
      if (k === 'Tab' && !e.shiftKey && t.kind === 'place' && t.type === 'gnd') {
        const d = C.doc.peek(), doms = groundDomains(d), order = ['', ...doms, freeDomain(d)];
        const next = order[(order.indexOf(gndDomain(t.params)) + 1) % order.length];
        C.tool.value = { ...t, variant: next ? 'iso' : undefined, params: { ...(t.params || {}), net: next || undefined } };
        showToast(!next ? 'Main ground · Tab: isolated ground' : `Isolated ground ${next}${doms.includes(next) ? '' : ' (new domain)'} · Tab: next`, 2500);
        return handled();
      }
      if ((k === 'ArrowLeft' || k === 'ArrowRight' || k === 'ArrowUp' || k === 'ArrowDown') && C.selection.peek().length && t.kind === 'select') {
        const step = e.shiftKey ? 5 : 1;
        const dx = k === 'ArrowLeft' ? -step : k === 'ArrowRight' ? step : 0, dy = k === 'ArrowUp' ? -step : k === 'ArrowDown' ? step : 0;
        C.nudgeSelection(dx, dy);
        return handled();
      }
    }
    // every other key is whatever command the user's bindings (Keyboard shortcuts) give it: the ones below need the canvas
    // (the mouse position, the tool being used, a drag), the rest are run by the shell from the same registry
    const hk = eventToHotkey(e);
    const c = hk ? findCommand(hk) : undefined;
    if (!c) return;
    switch (c.id) {
      case 'edit.undo': C.undo(); return handled();
      case 'edit.redo': C.redo(); return handled();
      case 'edit.copy': C.copySelection(); return handled();
      case 'edit.cut': C.cutSelection(); return handled();
      case 'edit.paste': {
        const at = this.mouse ? this.snap(this.mouse[0], this.mouse[1]) : undefined;
        if (!C.paste(at).length) C.pasteFromSystem(at);
        return handled();
      }
      case 'edit.duplicate': C.duplicateSelection('user', this.mouse ? this.snap(this.mouse[0], this.mouse[1]) : undefined); return handled();
      case 'file.save': saveFile(false); return handled();
      case 'file.saveAs': saveFile(true); return handled();
      case 'file.open': openFile(); return handled();
      case 'edit.selectAll': C.select(elementIds(C.doc.peek(), false)); return handled();
      case 'edit.rotate': case 'edit.rotateCcw': this.turn(c.id === 'edit.rotateCcw' ? -1 : 1); return handled();
      case 'edit.mirror':
        if (t.kind === 'place') C.tool.value = { ...t, mirror: !t.mirror };
        else C.mirrorSelection();
        return handled();
      case 'edit.delete': C.deleteSelection(); return handled();
      case 'view.fit': this.fit(true); return handled();
      // O: pin (or unpin) the live values of the part under the mouse, else of the selected parts
      case 'part.pin': {
        const h = this.hover && C.doc.peek().parts.some(p => p.id === this.hover) ? this.hover : null;
        togglePins(h ? [h] : C.selection.peek(), this.ensureGeo());
        return handled();
      }
      // one timestep, like Simulate > Step (adapters sim.step) and docs/HOTKEYS.md; S.step() defaults to 50
      case 'sim.step': S.step(1); return handled();
      case 'place.res': {
        // net labels alone selected: the resistor key turns them (with nothing selected it starts a resistor), and in the bus entry tool it turns the entry
        if (t.kind === 'select') { const s = C.selection.peek(); if (s.length && s.every(id => id.startsWith('l:'))) { C.rotateLabels(s, 'user', 1); return handled(); } }
        if (t.kind === 'busEntry') { const order = ['ne', 'se', 'sw', 'nw'] as const; C.tool.value = { kind: 'busEntry', dir: order[(order.indexOf(t.dir) + 1) % 4] }; return handled(); }
        return;
      }
      case 'place.reg':
        // the power block opens its chooser; the key of the block being placed turns it
        if (t.kind === 'place' && t.type === 'reg' && (t.label || t.variant === defaultVariant('reg'))) { C.tool.value = { ...t, rot: (t.rot + 1) & 3 }; return handled(); }
        if (!CATALOG.reg) { console.warn('No part type "reg" in the catalog yet.'); return handled(); }
        C.startPlacing('reg');
        uiRequest.value = { kind: 'power-blocks', t: Date.now() };
        return handled();
    }
  }
}

/** Net label tool: the name suggested for the next label (NET1, then one past the last placed name). */
let lastLabel = '';
function suggestLabel(): string {
  const used = new Set(C.doc.peek().labels.map(l => l.name));
  let n = lastLabel ? nextName(lastLabel) : 'NET1';
  for (let k = 0; used.has(n) && k < 999; k++) n = nextName(n);
  return n;
}

function isTyping(e: Event): boolean {
  return fieldOwnsKey(e.target, (e as KeyboardEvent).key ?? '');
}

/** Geometry without label placement (fast, for drag previews). */
function buildGeometryLite(doc: BscDoc, base: Geometry): Geometry {
  useDocSymbols(doc);
  const parts = doc.parts.map((p, i) => partGeomCached(p, i));
  return { parts, byId: new Map(parts.map(g => [g.part.id, g])), labels: new Map(), netLabels: doc.labels.map((l, i) => {
    // each flag as the sheet shows it, the dragged one carried along (they all pointed right during a drag)
    const b = base.netLabels[i];
    if (b && b.name === l.name) return { ...b, id: labelId(l), at: l.at, x: b.x + (l.at[0] - b.at[0]) * G, y: b.y + (l.at[1] - b.at[1]) * G };
    return { id: labelId(l), name: l.name, at: l.at, x: l.at[0] * G + 2, y: l.at[1] * G - 9, w: l.name.length * 7 + 20, h: 18, dir: 'r' as const, len: l.name.length * 7 + 22, valueW: 0 };
  }), extras: layoutExtras(doc, (t, _w, sz) => t.length * sz * 0.6), bounds: null };
}

export type { PartGeom };

/** Open a sheet of the current view; file-based sheets are read next to the open file (desktop). */
// the menu's "Edit subcircuit" opens sheets the same way (file-backed ones are read next to the open file)
sheetOpener.open = id => openSheetById(id);
// the module files of a circuit are read as it opens, and by every "Open inside" (the module pins window too)
C.setSheetReader(isDesktop() ? (file: string) => readSheetFile(C.filePath.peek(), file) : null);
/** Read a module file of the circuit at `fp`, relative to its folder: a path with a drive, share or root is refused
 *  before any read (C.sheetFilePath), as in the engine. */
function readSheetFile(fp: string | null, file: string): Promise<string> {
  const at = C.sheetFilePath(fp, file);
  return at === null || !fp ? Promise.reject(new Error(`${file} is not inside the circuit's folder`)) : readSheetText(fp, file);
}
async function openSheetById(id: string) {
  const fp = C.filePath.peek();
  const loader = isDesktop() ? (file: string) => readSheetFile(fp, file) : undefined;
  await C.openSheet(id, loader);
}
