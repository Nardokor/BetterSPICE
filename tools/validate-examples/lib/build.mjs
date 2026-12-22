// Tiny builder used by examples/_src/*.mjs to write clean .bsc files.
// Placement uses the canonical symbol geometry from devices.mjs, wires are polylines, and wires are split
// at every pin / wire end lying on them (the editor's T-junction rule), so geometry and connectivity agree.
import { DEVICES, pinNames, geometry, ORIENT, tf } from './devices.mjs';

const DIRS = { r: [1, 0], l: [-1, 0], u: [0, -1], d: [0, 1] };
const K = (p) => p[0] + ',' + p[1];

export const slugify = (s) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');

/**
 * Orientation `o`: 0..7 or a name saying where the symbol's +x axis points (screen y grows down):
 * 'r' unrotated, 'd' rotated 90 deg clockwise, 'l' 180 deg, 'u' 90 deg counter-clockwise;
 * mirrored: 'mx' flipped top-bottom (+x still right), 'ml' flipped left-right, 'md' (+x down, +y right), 'mu' (+x up, +y left).
 */
const ONAMES = { r: 0, d: 1, l: 2, u: 3, ml: 4, md: 5, mx: 6, mu: 7 };

export class Circuit {
  constructor(meta) {
    this.meta = meta;
    this.parts = [];
    this.wires = [];
    this.labels = [];
    this.probes = [];
    this.byId = new Map();
    this.gndN = 0;
  }
  add(id, type, pins, p, variant) {
    if (!DEVICES[type]) throw new Error(`${this.meta.slug}: unknown type ${type}`);
    if (this.byId.has(id)) throw new Error(`${this.meta.slug}: duplicate id ${id}`);
    const part = { id, type };
    if (variant) part.variant = variant;
    part.pins = pins.map(q => [q[0], q[1]]);
    if (p && Object.keys(p).length) part.p = p;
    this.parts.push(part);
    this.byId.set(id, part);
    return part;
  }
  /** Two-pin part from point `a`, `len` units in direction dir ('r','l','u','d'). Pin order: first pin at `a`. */
  two(id, type, a, dir, len, p, variant) {
    const d = DIRS[dir];
    return this.add(id, type, [a, [a[0] + d[0] * len, a[1] + d[1] * len]], p, variant);
  }
  /** Multi-pin symbol with its canonical origin (0,0) at `origin`, orientation `o`. */
  sym(id, type, origin, o, p, variant) {
    const proto = { type, variant, p: p || {} };
    const g = geometry(proto);
    const m = ORIENT[typeof o === 'number' ? o : ONAMES[o ?? 'r']];
    const pins = g.pins.map(off => { const d = tf(m, off); return [origin[0] + d[0], origin[1] + d[1]]; });
    return this.add(id, type, pins, p, variant);
  }
  pin(id, name) {
    const part = this.byId.get(id);
    if (!part) throw new Error(`${this.meta.slug}: no part ${id}`);
    const names = pinNames(part);
    const j = typeof name === 'number' ? name : names.indexOf(name);
    if (j < 0) throw new Error(`${this.meta.slug}: ${id} has no pin ${name} (pins ${names.join(', ')})`);
    return part.pins[j];
  }
  /** Orthogonal polyline through the given points (each segment must be horizontal or vertical). */
  wire(...pts) {
    for (let i = 0; i + 1 < pts.length; i++) {
      const a = pts[i], b = pts[i + 1];
      if (a[0] === b[0] && a[1] === b[1]) continue;
      if (a[0] !== b[0] && a[1] !== b[1]) throw new Error(`${this.meta.slug}: diagonal wire ${a}-${b}`);
      this.wires.push([a[0], a[1], b[0], b[1]]);
    }
    return this;
  }
  /** Wire from a to b with one bend: horizontal first ('h') or vertical first ('v'). */
  route(a, b, first = 'h') {
    const mid = first === 'h' ? [b[0], a[1]] : [a[0], b[1]];
    return this.wire(a, mid, b);
  }
  gnd(at) {
    this.gndN++;
    return this.add('GND' + this.gndN, 'gnd', [at]);
  }
  /** Free text note on the sheet (graphics array): `at` is the top-left corner in grid units. */
  text(at, text, size = 0.5, color, bold) {
    (this.graphics ||= []).push({ kind: 'text', at: [at[0], at[1]], text: Array.isArray(text) ? text.join('\n') : text, size, ...(color ? { color } : {}), ...(bold ? { bold: true } : {}) });
    return this;
  }
  label(name, at) { this.labels.push({ name, at: [at[0], at[1]] }); return this; }
  v(label, at) { this.probes.push({ label, kind: 'v', at: [at[0], at[1]] }); return this; }
  vd(label, at, ref) { this.probes.push({ label, kind: 'vd', at: [at[0], at[1]], ref: [ref[0], ref[1]] }); return this; }
  /** Current probe into `part`; `pin` (name or index) picks the pin for multi-pin parts (stored as the pin index). */
  i(label, part, pin) {
    const pr = { label, kind: 'i', part };
    if (pin !== undefined) {
      const names = pinNames(this.byId.get(part)) || [];
      pr.pin = typeof pin === 'number' ? pin : names.indexOf(pin);
      if (pr.pin < 0) throw new Error(`${this.meta.slug}: probe ${label}: ${part} has no pin ${pin}`);
    }
    this.probes.push(pr);
    return this;
  }

  build() {
    // layout helpers (examples/_src/_n.mjs) place parts and route wires lazily, once the whole circuit is known
    const fz = this.finalizers; this.finalizers = null;
    if (fz) for (const f of fz) f();
    // split wires at significant points lying on their interior
    const sig = new Set();
    for (const p of this.parts) for (const q of p.pins) sig.add(K(q));
    for (const w of this.wires) { sig.add(w[0] + ',' + w[1]); sig.add(w[2] + ',' + w[3]); }
    for (const l of this.labels) sig.add(K(l.at));
    for (const pr of this.probes) for (const q of [pr.at, pr.ref]) if (q) sig.add(K(q));
    // pins of multi-pin parts that a wire passes through (not at its end): almost always a drawing mistake
    const multiPin = new Map();
    for (const p of this.parts) { const g = geometry(p); if (g && !g.two && p.pins.length > 2) p.pins.forEach((q, j) => multiPin.set(K(q), `${p.id} pin ${pinNames(p)[j]}`)); }
    this.throughPins = [];
    for (const w of this.wires) {
      const horiz = w[1] === w[3];
      const lo = horiz ? Math.min(w[0], w[2]) : Math.min(w[1], w[3]);
      const hi = horiz ? Math.max(w[0], w[2]) : Math.max(w[1], w[3]);
      for (let t = lo + 1; t < hi; t++) {
        const k = horiz ? t + ',' + w[1] : w[0] + ',' + t;
        if (multiPin.has(k)) this.throughPins.push(`wire ${w.join(',')} passes through ${multiPin.get(k)} at (${k})`);
      }
    }
    const out = [];
    const seen = new Set();
    for (const w of this.wires) {
      const horiz = w[1] === w[3];
      const lo = horiz ? Math.min(w[0], w[2]) : Math.min(w[1], w[3]);
      const hi = horiz ? Math.max(w[0], w[2]) : Math.max(w[1], w[3]);
      const cuts = [lo];
      for (let t = lo + 1; t < hi; t++) if (sig.has(horiz ? t + ',' + w[1] : w[0] + ',' + t)) cuts.push(t);
      cuts.push(hi);
      for (let k = 0; k + 1 < cuts.length; k++) {
        const seg = horiz ? [cuts[k], w[1], cuts[k + 1], w[1]] : [w[0], cuts[k], w[0], cuts[k + 1]];
        const key = seg.join(',');
        if (!seen.has(key)) { seen.add(key); out.push(seg); }
      }
    }
    this.autoLabels(out);
    const m = this.meta;
    const doc = { bsc: 1, name: m.name, category: m.category, description: m.description, sim: m.sim, parts: this.parts, wires: out };
    if (this.labels.length) doc.labels = this.labels;
    doc.probes = this.probes;
    if (m.measurements?.length) doc.measurements = m.measurements;
    if (this.graphics?.length) doc.graphics = this.graphics;
    if (this.ports?.length) doc.ports = this.ports;
    if (this.sheets?.length) doc.sheets = this.sheets;
    return doc;
  }
}

/** Gives every net a voltage probe sits on a name (so analysis legends read V(VOUT), not V(N@x,y)): a net without a
 *  label gets one at the probe point, named after the probe ("V out" -> VOUT); ground nets are skipped. */
Circuit.prototype.autoLabels = function (segs) {
  const parent = new Map();
  const find = (k) => { if (!parent.has(k)) parent.set(k, k); while (parent.get(k) !== k) k = parent.get(k); return k; };
  const uni = (a, b) => { const ra = find(a), rb = find(b); if (ra !== rb) parent.set(ra, rb); };
  for (const w of segs) uni(w[0] + ',' + w[1], w[2] + ',' + w[3]);
  const byName = new Map();
  for (const l of this.labels) { const k = K(l.at); if (byName.has(l.name)) uni(byName.get(l.name), k); else byName.set(l.name, k); }
  const gnd = new Set(this.parts.filter(p => p.type === 'gnd').map(p => K(p.pins[0])));
  const named = () => new Set(this.labels.map(l => find(K(l.at))));
  const used = new Set(this.labels.map(l => l.name));
  for (const pr of this.probes) {
    if (pr.kind !== 'v') continue;
    for (const q of [pr.at]) {
      if (!q) continue;
      const r = find(K(q));
      if (named().has(r) || [...gnd].some(g => find(g) === r)) continue;
      let base = pr.label.replace(/^V\s+/i, '').replace(/[^A-Za-z0-9]+/g, '_').replace(/^_+|_+$/g, '').toUpperCase() || 'N';
      if (/^[0-9]/.test(base)) base = 'N' + base;
      let name = base, k = 2;
      while (used.has(name)) name = base + '_' + k++;
      used.add(name);
      this.labels.push({ name, at: [q[0], q[1]] });
    }
  }
};

/** Compact, diff-friendly JSON: one part / wire / label / probe per line. */
export function dumpBsc(doc) {
  const j = (v) => JSON.stringify(v);
  const lines = ['{'];
  const head = ['bsc', 'name', 'category', 'description', 'sim'];
  const rest = Object.keys(doc).filter(k => !head.includes(k));
  const entries = [];
  for (const k of head) if (doc[k] !== undefined) entries.push(`  ${j(k)}: ${j(doc[k])}`);
  for (const k of rest) {
    const v = doc[k];
    if (Array.isArray(v)) {
      if (!v.length) { entries.push(`  ${j(k)}: []`); continue; }
      if (k === 'wires') {
        const rows = [];
        for (let i = 0; i < v.length; i += 6) rows.push('    ' + v.slice(i, i + 6).map(j).join(', '));
        entries.push(`  ${j(k)}: [\n${rows.join(',\n')}\n  ]`);
      } else entries.push(`  ${j(k)}: [\n${v.map(x => '    ' + j(x)).join(',\n')}\n  ]`);
    } else entries.push(`  ${j(k)}: ${j(v)}`);
  }
  lines.push(entries.join(',\n'));
  lines.push('}');
  return lines.join('\n') + '\n';
}
