// Pinned live values cards (O over a part, or "Pin live values" in its right-click menu): a part's live values as a
// card on the schematic, tied to the part by a thin leader line. The card is the part's own view setting part.card
// ({ dx, dy } the card's top-left corner from the centre of the part's body in grid units, fold true when it is one
// line; editor/sliderKeep.ts VIEW_KEYS): saved in the .bsc, copied with the part, carried by delete and Undo, and
// never an undo step of its own. Moving the part moves the card with it; pan and zoom move it with the schematic and
// the card stays at screen size. Drag the title row to move the card, the chevron folds it, the cross unpins it.
// The rows are the Inspector's Live values rows (panels/inspector/liveRows.ts), refreshed with the readouts.
import { effect } from '@preact/signals';
import * as C from '../state/circuit';
import * as S from '../state/sim';
import { eng } from '../shell/format';
import { toCss } from '../shell/uiZoom';
import { showToast } from '../state/ui';
import { CATALOG } from './symbols/catalog';
import { bypassOf } from './bypass';
import { cleanCard } from './docops';
import { G, valueText, type Geometry } from './geometry';
import { liveSet, showRow, showVI, type Row } from '../panels/inspector/liveRows';
import { genericLabel, genericOfPart, genericSeen } from '../panels/library/generic';
import { kindsForType } from '../panels/library/kinds';
import type { BscDoc, BscPart, Frame } from '../engine/types';

export interface CardPos { dx: number; dy: number; fold?: true }

/** The card a part has (null: not pinned). */
export const cardOf = (p: BscPart | undefined | null): CardPos | null => (p ? cleanCard((p as { card?: unknown }).card) : null);

/** Parts that can be pinned: any part with two or more pins (a ground, a flag or a text has no live values). */
export const canPin = (p: BscPart | undefined | null) => !!p && Array.isArray(p.pins) && p.pins.length >= 2 && !!CATALOG[p.type];

/** The parts of the current sheet a pin command acts on: the selected parts that can be pinned. */
export function pinTargets(ids = C.selection.peek()): BscPart[] {
  const doc = C.doc.peek(), set = new Set(ids);
  return doc.parts.filter(p => set.has(p.id) && canPin(p));
}

type WRect = [number, number, number, number];
const overlap = (a: WRect, b: WRect) => Math.max(0, Math.min(a[2], b[2]) - Math.max(a[0], b[0])) * Math.max(0, Math.min(a[3], b[3]) - Math.max(a[1], b[1]));

/**
 * Where a new card goes (grid units from the part's centre): right of the part's body, else left, above, below or right
 * and lower, the first place clear of the other cards and part bodies (`taken`, world px); with none clear, the one that
 * covers least. `size` is the card's expected size in world px.
 */
export function defaultCard(geo: Geometry | null, id: string, taken: WRect[] = [], size: [number, number] = [190, 160], view: WRect | null = null): CardPos {
  const g = geo?.byId.get(id);
  if (!g) return { dx: 2, dy: -2 };
  const b = g.box, cx = (b[0] + b[2]) / 2, cy = (b[1] + b[3]) / 2, hw = (b[2] - b[0]) / 2 / G, hh = (b[3] - b[1]) / 2 / G;
  const cw = size[0] / G, ch = size[1] / G;
  const cands: [number, number][] = [[hw + 2, -hh - 1], [-hw - 2 - cw, -hh - 1], [-cw / 2, -hh - 2 - ch], [-cw / 2, hh + 2], [hw + 2, hh + 1 - ch / 2], [-hw - 2 - cw, hh + 1 - ch / 2]];
  const bodies: WRect[] = (geo?.parts ?? []).filter(q => q.part.id !== id).map(q => q.box as WRect);
  let best: CardPos | null = null, bestCost = Infinity;
  for (const [dx0, dy0] of cands) {
    const dx = Math.round(dx0), dy = Math.round(dy0);
    const r: WRect = [cx + dx * G, cy + dy * G, cx + dx * G + size[0], cy + dy * G + size[1]];
    // another card in the way, or a part of the card outside the view, counts five times a part body
    const out = view ? size[0] * size[1] - overlap(r, view) : 0;
    const cost = 5 * out + taken.reduce((s, t) => s + 5 * overlap(r, t), 0) + bodies.reduce((s, t) => s + overlap(r, t), 0);
    if (cost < bestCost) { bestCost = cost; best = { dx, dy }; }
    if (cost === 0) break;
  }
  return best ?? { dx: Math.round(hw + 2), dy: Math.round(-hh - 1) };
}

/** The expected size of a new card in world px: about 190 by 46 px, plus a row per value and the pin table. */
function cardSize(p: BscPart, scale: number): [number, number] {
  const n = p.pins.length, rows = n > 2 ? 3 + 2 + n : 5 + n;
  return [190 / scale, (46 + rows * 19) / scale];
}

/** The geometry the cards were last placed with (the sheet on screen), for a card pinned from a menu. */
let lastGeo: Geometry | null = null;
/** The card layer on screen (its zoom and its cards' boxes place new cards clear of the others). */
let active: PinCards | null = null;

/** Pin or unpin parts (all unpinned when every one has a card, else the ones without get one). One op list, no undo step. */
export function togglePins(ids: string[], geo: Geometry | null = lastGeo): void {
  const parts = pinTargets(ids);
  if (!parts.length) { showToast('Select a part or hold the mouse over one first: its live values open as a card on the schematic.', 3500); return; }
  const unpin = parts.every(p => cardOf(p));
  const taken = active ? active.worldRects() : [];
  const scale = active?.scale() ?? 1;
  const ops = parts.filter(p => unpin || !cardOf(p)).map(p => {
    if (unpin) return { op: 'set', id: p.id, key: 'card', value: null };
    const size = cardSize(p, scale), c = defaultCard(geo, p.id, taken, size, active?.viewRect() ?? null), g = geo?.byId.get(p.id);
    if (g) { const x = (g.box[0] + g.box[2]) / 2 + c.dx * G, y = (g.box[1] + g.box[3]) / 2 + c.dy * G; taken.push([x, y, x + size[0], y + size[1]]); }
    return { op: 'set', id: p.id, key: 'card', value: c };
  });
  C.applyOps(ops, 'user', { view: true, summary: `${unpin ? 'Unpin' : 'Pin'} live values: ${parts.map(p => p.id).join(', ')}` });
}

/** Write one part's card (moved or folded), as a view setting with no undo step. */
export function setCard(id: string, card: CardPos | null): void {
  C.applyOps({ op: 'set', id, key: 'card', value: card }, 'user', { view: true, summary: card ? `Live values card ${id}` : `Unpin live values: ${id}` });
}

const ICON = {
  fold: '<svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M2 3.5 5 6.5 8 3.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"/></svg>',
  open: '<svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M3.5 2 6.5 5 3.5 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"/></svg>',
  close: '<svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 2.5 7.5 7.5M7.5 2.5 2.5 7.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"/></svg>',
};

const esc = (s: string) => s.replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]!));

/** What a card shows, worked out once per frame for the DOM card and the export drawing alike. */
export interface CardModel {
  id: string;
  /** part name and value: "Resistor · 4.7 kΩ" */
  sub: string;
  /** value alone (the one-line card): "4.7 kΩ", or the part name when it has no value */
  short: string;
  /** "paused · 1.20 ms" when the simulation is paused, else '' */
  time: string;
  /** "Generic 1.2 %" for a part on our own model (panels/library/generic.ts), else '' */
  generic: string;
  /** a note instead of rows (bypassed, no reading yet) */
  note: string;
  rows: [string, string, string?][];
  /** pin table (parts with more than two pins) */
  pins: [string, string, string][];
  /** the one-line card's figures */
  figs: [string, string][];
}

const twoPinRows = (part: BscPart, d: Row[]) => (part.pins.length === 2 && !d.some(r => r.unit === 'V'));

export function cardModel(part: BscPart, f: Frame | null, paused: boolean): CardModel {
  const info = CATALOG[part.type];
  let val = '';
  try { val = valueText(part); } catch { val = ''; }
  const name = info?.name ?? part.type;
  const m: CardModel = { id: part.id, sub: val ? `${name} · ${val}` : name, short: val || name, time: '', generic: '', note: '', rows: [], pins: [], figs: [] };
  const by = bypassOf(part);
  if (by) { m.note = `Not simulated · bypassed (${by})`; return m; }
  const ls = liveSet(part, f);
  const gen = genericOfPart(part, kindsForType(part.type));
  if (gen) m.generic = genericLabel(gen);
  if (!ls) { m.note = S.running.peek() ? 'No reading yet' : 'Start the simulation to see live values'; return m; }
  if (paused) m.time = `paused · ${eng(ls.t, 's')}`;
  const two = part.pins.length === 2;
  const vAcross = ls.pins[0].v - ls.pins[1].v, i0 = ls.pins[0].i;
  const power = ls.dev.find(r => r.label === 'Power');
  const dev = ls.dev.filter(r => r !== power);
  const cls = (r: Row) => (r.label === 'Output' ? (r.value === 'High' ? 'hi' : 'lo') : undefined);
  if (two && twoPinRows(part, dev)) m.rows.push(['V', showVI(vAcross, 'V')], ['I', showVI(i0, 'A')]);
  for (const r of dev) m.rows.push([r.label, showRow(r), cls(r)]);
  if (power) m.rows.push(['Power', showRow(power)]);
  for (const r of ls.extra) m.rows.push([r.label, showRow(r)]);
  if (two) ls.pins.forEach(p => m.rows.push([`V ${p.name}`, showVI(p.v, 'V')]));
  else m.pins = ls.pins.map(p => [p.name, showVI(p.v, 'V'), showVI(p.i, 'A')]);
  // the one-line card: V, I and P of a two-pin part; a 555 its OUT voltage; other parts their first own row; then P
  const pw = power ? showRow(power) : '–';
  if (two) m.figs = [['V', showVI(vAcross, 'V')], ['I', showVI(i0, 'A')], ['P', pw]];
  else if (part.type === 'timer555' && ls.pins.length >= 8) m.figs = [['OUT', showVI(ls.pins[2].v - ls.pins[0].v, 'V')], ['P', pw]];
  else m.figs = [...(dev[0] ? [[dev[0].label, showRow(dev[0])] as [string, string]] : []), ['P', pw]];
  return m;
}

/** The title line of a card drawn into an exported image. */
const headText = (m: CardModel, fold?: boolean) => (fold ? m.short : m.generic ? `${m.sub} · ${m.generic}` : m.sub);

function cardHtml(m: CardModel, fold: boolean): string {
  const close = `<button type="button" class="bs-pc-btn" data-act="close" title="Unpin (O)" aria-label="Unpin ${esc(m.id)}">${ICON.close}</button>`;
  if (fold) {
    const figs = m.note ? `<span class="bs-pc-sub">${esc(m.note)}</span>` : `<span class="bs-pc-figs">${m.figs.map(([l, v]) => `<span><i>${esc(l)}</i>${esc(v)}</span>`).join('')}</span>`;
    return `<div class="bs-pc-h"><b>${esc(m.id)}</b><span class="bs-pc-sub">${esc(m.short)}</span>${figs}<button type="button" class="bs-pc-btn" data-act="fold" title="Show every value" aria-label="Show every value">${ICON.open}</button>${close}</div>`;
  }
  let h = `<div class="bs-pc-h"><b>${esc(m.id)}</b><span class="bs-pc-sub">${esc(m.sub)}</span>${m.generic ? `<span class="bs-pc-gen" data-generic>${esc(m.generic)}</span>` : ''}${m.time ? `<span class="bs-pc-t">${esc(m.time)}</span>` : ''}<button type="button" class="bs-pc-btn" data-act="fold" title="Fold to one line" aria-label="Fold to one line">${ICON.fold}</button>${close}</div>`;
  if (m.note) return h + `<div class="bs-pc-note">${esc(m.note)}</div>`;
  h += '<div class="bs-pc-g">' + m.rows.map(([l, v, c]) => `<i>${esc(l)}</i><em${c ? ` class="${c}"` : ''}>${esc(v)}</em>`).join('') + '</div>';
  if (m.pins.length) h += '<div class="bs-pc-sec">PINS</div><table><tr><th>PIN</th><th>V</th><th>I IN</th></tr>' + m.pins.map(([n, v, i]) => `<tr><td>${esc(n)}</td><td>${esc(v)}</td><td>${esc(i)}</td></tr>`).join('') + '</table>';
  return h;
}

export const PIN_CARD_STYLE = `
.bs-editor .bs-pc-layer { position: absolute; inset: 0; z-index: 4; pointer-events: none; overflow: hidden; }
.bs-editor .bs-pc-lead { position: absolute; left: 0; top: 0; width: 100%; height: 100%; pointer-events: none; overflow: visible; }
.bs-editor .bs-pc { position: absolute; left: 0; top: 0; pointer-events: auto; min-width: 168px; background: var(--surface); color: var(--text); border: 1px solid var(--rule);
  border-radius: 2px; font-family: var(--font-sans); font-size: 13px; white-space: nowrap; user-select: none; }
.bs-editor .bs-pc.sel { border-left: 2px solid var(--accent); z-index: 1; }
.bs-editor .bs-pc.drag { z-index: 2; }
.bs-editor .bs-pc-h { display: flex; align-items: baseline; gap: 8px; padding: 8px 6px 6px 12px; cursor: move; touch-action: none; }
.bs-editor .bs-pc-h b { font-weight: 700; font-size: 13px; }
.bs-editor .bs-pc-sub { color: var(--muted); font-size: 11px; }
.bs-editor .bs-pc-t { margin-left: auto; color: var(--muted); font-size: 11px; font-variant-numeric: tabular-nums; padding-left: 10px; }
.bs-editor .bs-pc-gen { color: var(--muted); font-size: 10px; font-weight: 500; border: 1px solid var(--rule); border-radius: 2px; padding: 0 5px; line-height: 14px; }
.bs-editor .bs-pc-btn { align-self: center; width: 18px; height: 18px; display: grid; place-content: center; padding: 0; background: none; border: 0; color: var(--muted); border-radius: 2px; cursor: pointer; }
.bs-editor .bs-pc-btn:hover { background: var(--raised); color: var(--text); }
.bs-editor .bs-pc-btn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
.bs-editor .bs-pc-t + .bs-pc-btn, .bs-editor .bs-pc-sub + .bs-pc-btn, .bs-editor .bs-pc-gen + .bs-pc-btn, .bs-editor .bs-pc-figs + .bs-pc-btn { margin-left: auto; }
.bs-editor .bs-pc-g { display: grid; grid-template-columns: auto auto; gap: 3px 14px; align-items: baseline; padding: 0 12px 10px; }
.bs-editor .bs-pc-g i { font-style: normal; color: var(--muted); font-size: 11px; font-weight: 500; letter-spacing: .08em; }
.bs-editor .bs-pc-g em { font-style: normal; font-weight: 600; font-variant-numeric: tabular-nums; text-align: right; }
.bs-editor .bs-pc-g em.hi { color: var(--ok); } .bs-editor .bs-pc-g em.lo { color: var(--muted); }
.bs-editor .bs-pc-sec { padding: 6px 12px 3px; border-top: 1px solid var(--rule); font-size: 11px; font-weight: 500; letter-spacing: .14em; color: var(--muted); }
.bs-editor .bs-pc table { border-collapse: collapse; margin: 0 12px 10px; width: calc(100% - 24px); font-size: 13px; }
.bs-editor .bs-pc th { font-size: 11px; font-weight: 500; letter-spacing: .08em; color: var(--muted); text-align: right; padding: 2px 0 3px 14px; border-bottom: 1px solid var(--rule); }
.bs-editor .bs-pc th:first-child, .bs-editor .bs-pc td:first-child { text-align: left; padding-left: 0; }
.bs-editor .bs-pc td { padding: 2px 0 2px 14px; text-align: right; font-weight: 600; font-variant-numeric: tabular-nums; border-bottom: 1px solid var(--rule); }
.bs-editor .bs-pc td:first-child { font-size: 11px; font-weight: 500; letter-spacing: .08em; color: var(--muted); }
.bs-editor .bs-pc tr:last-child td { border-bottom: 0; }
.bs-editor .bs-pc-note { padding: 0 12px 10px; color: var(--muted); font-size: 12px; }
.bs-editor .bs-pc.line .bs-pc-h { padding: 6px 6px 6px 10px; align-items: center; }
.bs-editor .bs-pc-figs { display: flex; gap: 12px; font-weight: 600; font-variant-numeric: tabular-nums; padding-left: 4px; }
.bs-editor .bs-pc-figs i { font-style: normal; color: var(--muted); font-size: 11px; font-weight: 500; letter-spacing: .08em; margin-right: 5px; }
`;

/** The view the cards are placed in: the editor's transform (screen px = o + world px · scale) and its host. */
export interface CardView {
  host: HTMLElement;
  canvas: HTMLCanvasElement;
  ox: number; oy: number; scale: number;
  markDirty(): void;
}

interface Live { el: HTMLDivElement; html: string; fold: boolean; w: number; h: number }

const SVGNS = 'http://www.w3.org/2000/svg';

/** The cards of one editor: DOM elements over the canvas, placed on every draw, their text refreshed with the readouts. */
export class PinCards {
  layer: HTMLDivElement;
  svg: SVGSVGElement;
  cards = new Map<string, Live>();
  /** the card being dragged: its part, the pointer's start and the card's start (screen px) */
  drag: { id: string; pid: number; x0: number; y0: number; cx: number; cy: number; x: number; y: number; moved: boolean } | null = null;
  private last: { doc: BscDoc; geo: Geometry } | null = null;
  private dispose: () => void;

  constructor(private view: CardView) {
    this.layer = document.createElement('div');
    this.layer.className = 'bs-pc-layer';
    this.svg = document.createElementNS(SVGNS, 'svg') as SVGSVGElement;
    this.svg.setAttribute('class', 'bs-pc-lead');
    this.svg.setAttribute('aria-hidden', 'true');
    this.layer.appendChild(this.svg);
    view.host.appendChild(this.layer);
    // text refresh: every readout frame (4 Hz live, the playhead's moment while paused), a pause, a selection change
    this.dispose = effect(() => {
      genericSeen.value; S.readoutFrame.value; S.running.value; S.halted.value; C.selection.value;
      if (this.last) this.place(this.last.doc, this.last.geo, true);
    });
    this.layer.addEventListener('pointerdown', e => this.onDown(e));
    this.layer.addEventListener('pointermove', e => this.onMove(e));
    this.layer.addEventListener('pointerup', e => this.onUp(e));
    this.layer.addEventListener('pointercancel', e => this.onUp(e, true));
    // the wheel over a card zooms the schematic, as it does anywhere else on it
    this.layer.addEventListener('wheel', e => {
      e.preventDefault();
      view.canvas.dispatchEvent(new WheelEvent('wheel', e));
    }, { passive: false });
    this.layer.addEventListener('contextmenu', e => e.preventDefault());
  }

  destroy() { this.dispose(); this.layer.remove(); this.cards.clear(); if (active === this) active = null; }

  /** The zoom of the view (screen px per world px). */
  scale() { return this.view.scale; }

  /** The schematic area on screen, world px. */
  viewRect(): WRect {
    const v = this.view, r = v.canvas.getBoundingClientRect();
    return [-v.ox / v.scale, -v.oy / v.scale, (r.width - v.ox) / v.scale, (r.height - v.oy) / v.scale];
  }

  /** The boxes of the cards on screen, world px. */
  worldRects(): WRect[] {
    const v = this.view, hr = this.view.canvas.getBoundingClientRect(), out: WRect[] = [];
    for (const L of this.cards.values()) {
      const r = L.el.getBoundingClientRect();
      if (!r.width) continue;
      const x0 = (r.left - hr.left - v.ox) / v.scale, y0 = (r.top - hr.top - v.oy) / v.scale;
      out.push([x0, y0, x0 + r.width / v.scale, y0 + r.height / v.scale]);
    }
    return out;
  }

  /** Anchor of a part (centre of its body), world px, or null when it is not on this sheet. */
  private anchor(geo: Geometry, id: string): [number, number] | null {
    const g = geo.byId.get(id);
    if (!g) return null;
    return [(g.box[0] + g.box[2]) / 2, (g.box[1] + g.box[3]) / 2];
  }

  /** Place every card of the sheet shown (from the editor's draw, with the doc and geometry it drew) and, with `text`
   *  or for a new card, rebuild its text. */
  place(doc: BscDoc, geo: Geometry, text = false) {
    this.last = { doc, geo };
    lastGeo = geo; active = this;
    const v = this.view, f = S.readoutFrame.peek(), paused = !S.running.peek() || S.halted.peek();
    const sel = new Set(C.selection.peek());
    const seen = new Set<string>();
    let lead = '';
    for (const p of doc.parts) {
      const c = cardOf(p);
      if (!c || !canPin(p)) continue;
      const at = this.anchor(geo, p.id);
      if (!at) continue;
      seen.add(p.id);
      let L = this.cards.get(p.id);
      const fold = !!c.fold;
      if (!L) {
        const el = document.createElement('div');
        el.className = 'bs-pc';
        el.dataset.pc = p.id;
        this.layer.appendChild(el);
        L = { el, html: '', fold, w: 0, h: 0 };
        this.cards.set(p.id, L);
        text = true;
      }
      if (text || L.fold !== fold || !L.html) {
        const html = cardHtml(cardModel(p, f, paused), fold);
        if (html !== L.html) { L.el.innerHTML = html; L.html = html; L.w = 0; }
        L.fold = fold;
        L.el.classList.toggle('line', fold);
      }
      const isSel = sel.has(p.id);
      L.el.classList.toggle('sel', isSel);
      // screen px of the anchor and of the card's corner; a card being dragged follows the pointer
      const ax = v.ox + at[0] * v.scale, ay = v.oy + at[1] * v.scale;
      let x = v.ox + (at[0] + c.dx * G) * v.scale, y = v.oy + (at[1] + c.dy * G) * v.scale;
      if (this.drag?.id === p.id && this.drag.moved) { x = this.drag.x; y = this.drag.y; }
      L.el.style.transform = `translate(${Math.round(toCss(x))}px, ${Math.round(toCss(y))}px)`;
      if (!L.w) { L.w = L.el.offsetWidth; L.h = L.el.offsetHeight; }
      // the leader: from the card's edge point nearest the part to the part (CSS px)
      const X = toCss(x), Y = toCss(y), R = X + L.w, B = Y + L.h, AX = toCss(ax), AY = toCss(ay);
      const inside = AX >= X && AX <= R && AY >= Y && AY <= B;
      if (!inside) {
        const px = Math.max(X, Math.min(AX, R)), py = Math.max(Y, Math.min(AY, B));
        const col = isSel ? 'var(--accent)' : 'var(--muted)';
        lead += `<line x1="${px.toFixed(1)}" y1="${py.toFixed(1)}" x2="${AX.toFixed(1)}" y2="${AY.toFixed(1)}" stroke="${col}" stroke-width="1"/><circle cx="${AX.toFixed(1)}" cy="${AY.toFixed(1)}" r="2.5" fill="${col}"/>`;
      }
    }
    for (const [id, L] of this.cards) if (!seen.has(id)) { L.el.remove(); this.cards.delete(id); }
    if (this.svg.innerHTML !== lead) this.svg.innerHTML = lead;
  }

  private cardAt(e: Event): { id: string; el: HTMLElement } | null {
    const el = (e.target as Element | null)?.closest?.('.bs-pc') as HTMLElement | null;
    return el?.dataset.pc ? { id: el.dataset.pc, el } : null;
  }

  private onDown(e: PointerEvent) {
    const hit = this.cardAt(e);
    if (!hit) return;
    e.stopPropagation();
    const btn = (e.target as Element).closest('.bs-pc-btn') as HTMLElement | null;
    if (btn || e.button !== 0) return;
    if (!(e.target as Element).closest('.bs-pc-h')) return;
    e.preventDefault();
    const r = hit.el.getBoundingClientRect(), hr = this.view.canvas.getBoundingClientRect();
    this.drag = { id: hit.id, pid: e.pointerId, x0: e.clientX, y0: e.clientY, cx: r.left - hr.left, cy: r.top - hr.top, x: 0, y: 0, moved: false };
    try { hit.el.setPointerCapture(e.pointerId); } catch { /* the pointer is gone */ }
  }

  private onMove(e: PointerEvent) {
    const d = this.drag;
    if (!d || e.pointerId !== d.pid) return;
    const mx = e.clientX - d.x0, my = e.clientY - d.y0;
    if (!d.moved && Math.hypot(mx, my) < 3) return;
    d.moved = true;
    d.x = d.cx + mx; d.y = d.cy + my;
    this.cards.get(d.id)?.el.classList.add('drag');
    if (this.last) this.place(this.last.doc, this.last.geo);
  }

  private onUp(e: PointerEvent, cancel = false) {
    const d = this.drag;
    if (d && e.pointerId === d.pid) {
      this.drag = null;
      const L = this.cards.get(d.id);
      L?.el.classList.remove('drag');
      if (d.moved && !cancel && this.last) {
        // the new offset, grid units from the part's centre: kept as the part's card (no undo step)
        const at = this.anchor(this.last.geo, d.id), part = this.last.doc.parts.find(p => p.id === d.id), v = this.view;
        if (at && part) {
          const c = cardOf(part);
          const dx = ((d.x - v.ox) / v.scale - at[0]) / G, dy = ((d.y - v.oy) / v.scale - at[1]) / G;
          setCard(d.id, { dx, dy, ...(c?.fold ? { fold: true as const } : {}) });
        }
      } else if (!d.moved && !cancel) C.select([d.id]);
      this.view.markDirty();
      return;
    }
    if (cancel) return;
    const hit = this.cardAt(e);
    const btn = (e.target as Element | null)?.closest?.('.bs-pc-btn') as HTMLElement | null;
    if (!hit || !btn || e.button !== 0) return;
    const part = C.doc.peek().parts.find(p => p.id === hit.id), c = cardOf(part);
    if (!part || !c) return;
    if (btn.dataset.act === 'close') setCard(hit.id, null);
    else if (btn.dataset.act === 'fold') setCard(hit.id, c.fold ? { dx: c.dx, dy: c.dy } : { ...c, fold: true });
  }
}

/** Cards drawn on a canvas (Export image, with "Pinned live values" on): the same model, box, rows and leader as
 *  the DOM card, in world px (ctx carries the export transform). `ink` gives the theme colours. */
export function drawCardsCanvas(ctx: CanvasRenderingContext2D, doc: BscDoc, geo: Geometry, f: Frame | null, scale: number,
  ink: { surface: string; rule: string; text: string; muted: string; ok: string; font: string }, draw = true): [number, number, number, number] | null {
  const k = 1 / scale; // card sizes are screen px: one screen px is 1 / scale world px
  let box: [number, number, number, number] | null = null;
  // every leader line first, then every card: a line never crosses another card
  for (const phase of draw ? ['lead', 'box'] : ['size']) for (const p of doc.parts) {
    const c = cardOf(p);
    const g = geo.byId.get(p.id);
    if (!c || !g || !canPin(p)) continue;
    const ax = (g.box[0] + g.box[2]) / 2, ay = (g.box[1] + g.box[3]) / 2;
    const x = ax + c.dx * G, y = ay + c.dy * G;
    const m = cardModel(p, f, false);
    const font = (w: number, s: number) => `${w} ${s * k}px ${ink.font}`;
    const lines: { l: string; v: string; cls?: string }[] = m.note ? [] : m.rows.map(([l, v, cls]) => ({ l, v, cls }));
    // size: header, rows, pins
    ctx.save();
    ctx.font = font(700, 13);
    const head = ctx.measureText(p.id).width;
    ctx.font = font(400, 11);
    const sub = ctx.measureText(headText(m, c.fold)).width;
    let wl = 0, wv = 0;
    ctx.font = font(500, 11); for (const r of lines) wl = Math.max(wl, ctx.measureText(r.l).width);
    ctx.font = font(600, 13); for (const r of lines) wv = Math.max(wv, ctx.measureText(r.v).width);
    let figsW = 0;
    if (c.fold && !m.note) { for (const [l, v] of m.figs) { ctx.font = font(500, 11); figsW += ctx.measureText(l).width + 5 * k; ctx.font = font(600, 13); figsW += ctx.measureText(v).width + 12 * k; } }
    const pinCols = m.pins.length && !c.fold ? (() => {
      let a = 0, b = 0, cc = 0;
      ctx.font = font(500, 11); for (const r of m.pins) a = Math.max(a, ctx.measureText(r[0]).width);
      ctx.font = font(600, 13); for (const r of m.pins) { b = Math.max(b, ctx.measureText(r[1]).width); cc = Math.max(cc, ctx.measureText(r[2]).width); }
      return [a, b, cc];
    })() : null;
    const padX = 12 * k, headH = 26 * k, rowH = 18 * k;
    let w = Math.max(168 * k, padX + head + 8 * k + sub + (c.fold ? 4 * k + figsW : 0) + 12 * k);
    if (!c.fold) w = Math.max(w, padX * 2 + wl + 14 * k + wv);
    if (pinCols) w = Math.max(w, padX * 2 + pinCols[0] + 14 * k + Math.max(pinCols[1], 10 * k) + 14 * k + Math.max(pinCols[2], 30 * k));
    let h = headH;
    if (!c.fold) {
      if (m.note) h += 20 * k;
      else { h += lines.length * rowH + 8 * k; if (pinCols) h += 22 * k + (m.pins.length + 1) * rowH + 8 * k; }
    } else h = 28 * k;
    box = box ? [Math.min(box[0], x), Math.min(box[1], y), Math.max(box[2], x + w), Math.max(box[3], y + h)] : [x, y, x + w, y + h];
    if (phase === 'size') { ctx.restore(); continue; }
    if (phase === 'lead') {
      const px = Math.max(x, Math.min(ax, x + w)), py = Math.max(y, Math.min(ay, y + h));
      if (!(ax >= x && ax <= x + w && ay >= y && ay <= y + h)) {
        ctx.strokeStyle = ink.muted; ctx.fillStyle = ink.muted; ctx.lineWidth = k;
        ctx.beginPath(); ctx.moveTo(px, py); ctx.lineTo(ax, ay); ctx.stroke();
        ctx.beginPath(); ctx.arc(ax, ay, 2.5 * k, 0, Math.PI * 2); ctx.fill();
      }
      ctx.restore();
      continue;
    }
    // box
    ctx.fillStyle = ink.surface; ctx.strokeStyle = ink.rule; ctx.lineWidth = k;
    ctx.fillRect(x, y, w, h); ctx.strokeRect(x + k / 2, y + k / 2, w - k, h - k);
    ctx.textBaseline = 'alphabetic'; ctx.textAlign = 'left';
    const base = y + (c.fold ? 18 : 19) * k;
    ctx.fillStyle = ink.text; ctx.font = font(700, 13); ctx.fillText(p.id, x + padX, base);
    ctx.fillStyle = ink.muted; ctx.font = font(400, 11); ctx.fillText(headText(m, c.fold), x + padX + head + 8 * k, base);
    if (c.fold) {
      let fx = x + padX + head + 8 * k + sub + 12 * k;
      if (m.note) { ctx.fillText(m.note, fx, base); }
      else for (const [l, v] of m.figs) {
        ctx.fillStyle = ink.muted; ctx.font = font(500, 11); ctx.fillText(l, fx, base); fx += ctx.measureText(l).width + 5 * k;
        ctx.fillStyle = ink.text; ctx.font = font(600, 13); ctx.fillText(v, fx, base); fx += ctx.measureText(v).width + 12 * k;
      }
      ctx.restore();
      continue;
    }
    let ry = y + headH + 13 * k;
    if (m.note) { ctx.fillStyle = ink.muted; ctx.font = font(400, 12); ctx.fillText(m.note, x + padX, ry); ctx.restore(); continue; }
    for (const r of lines) {
      ctx.fillStyle = ink.muted; ctx.font = font(500, 11); ctx.textAlign = 'left'; ctx.fillText(r.l, x + padX, ry);
      ctx.fillStyle = r.cls === 'hi' ? ink.ok : r.cls === 'lo' ? ink.muted : ink.text; ctx.font = font(600, 13); ctx.textAlign = 'right'; ctx.fillText(r.v, x + w - padX, ry);
      ry += rowH;
    }
    if (pinCols) {
      const top = ry - 13 * k + 4 * k;
      ctx.strokeStyle = ink.rule; ctx.beginPath(); ctx.moveTo(x, top); ctx.lineTo(x + w, top); ctx.stroke();
      ry = top + 15 * k;
      ctx.fillStyle = ink.muted; ctx.font = font(500, 11); ctx.textAlign = 'left'; ctx.fillText('PINS', x + padX, ry);
      ry += rowH + 4 * k;
      const cV = x + w - padX - Math.max(pinCols[2], 30 * k) - 14 * k, cI = x + w - padX;
      const row = (a: string, b: string, cc: string, hd: boolean, rule: boolean) => {
        ctx.fillStyle = ink.muted; ctx.font = font(500, 11); ctx.textAlign = 'left'; ctx.fillText(a, x + padX, ry);
        ctx.fillStyle = hd ? ink.muted : ink.text; ctx.font = hd ? font(500, 11) : font(600, 13); ctx.textAlign = 'right';
        ctx.fillText(b, cV, ry); ctx.fillText(cc, cI, ry);
        if (rule) { ctx.strokeStyle = ink.rule; ctx.beginPath(); ctx.moveTo(x + padX, ry + 5 * k); ctx.lineTo(x + w - padX, ry + 5 * k); ctx.stroke(); }
        ry += rowH;
      };
      row('PIN', 'V', 'I IN', true, true);
      m.pins.forEach(([a, b, cc], j) => row(a, b, cc, false, j < m.pins.length - 1));
    }
    ctx.restore();
  }
  return box;
}
