// Geometry, connectivity and parameter checks for one .bsc circuit.
// Returns { errors: string[], warnings: string[] }; every message names the part id, pin and grid point.
import { DEVICES, pinNames, geometry, ORIENT, tf } from './devices.mjs';

const K = (p) => p[0] + ',' + p[1];
const fmt = (p) => `(${p[0]}, ${p[1]})`;

// devices whose pins have an implicit ground reference (outputs driven against net 0)
const IMPLICIT_GND = new Set(['not', 'and', 'or', 'nand', 'nor', 'xor', 'dff', 'counter4', 'jkff', 'tff', 'dlatch', 'srlatch']);

/** Body shape of a part in world coordinates: {seg:[a,b]} for two-pin parts, {rect:[x0,y0,x1,y1]} otherwise. */
export function bodyOf(part) {
  const g = geometry(part);
  if (!g) return null;
  if (g.two) return { seg: [part.pins[0], part.pins[1]] };
  if (part.type === 'gnd') return null;
  const m = matchOrientation(part, g);
  if (!m) return null;
  const o = g.pins[0];
  const corners = [[g.body[0], g.body[1]], [g.body[2], g.body[3]]].map(c => {
    const d = tf(m, [c[0] - o[0], c[1] - o[1]]);
    return [part.pins[0][0] + d[0], part.pins[0][1] + d[1]];
  });
  return { rect: [Math.min(corners[0][0], corners[1][0]), Math.min(corners[0][1], corners[1][1]),
    Math.max(corners[0][0], corners[1][0]), Math.max(corners[0][1], corners[1][1])] };
}

/** Orientation matrix that maps the canonical offsets onto the part's pins, or null. */
export function matchOrientation(part, g) {
  g = g || geometry(part);
  // one pin says nothing about the turn, so the file stores it: mirror (x, y) -> (-x, y), then `rot` clockwise quarter turns
  if (g.pins.length === 1) {
    let m = part.mirror ? [-1, 0, 0, 1] : [1, 0, 0, 1];
    for (let r = (part.rot || 0) & 3; r > 0; r--) m = [-m[2], -m[3], m[0], m[1]];
    return m;
  }
  const o = g.pins[0];
  for (const m of ORIENT) {
    let ok = true;
    for (let i = 1; i < g.pins.length && ok; i++) {
      const d = tf(m, [g.pins[i][0] - o[0], g.pins[i][1] - o[1]]);
      ok = part.pins[i] && part.pins[i][0] === part.pins[0][0] + d[0] && part.pins[i][1] === part.pins[0][1] + d[1];
    }
    if (ok) return m;
  }
  return null;
}

const between = (v, a, b) => v > Math.min(a, b) && v < Math.max(a, b);
/** Point strictly inside an orthogonal segment. */
const onInterior = (p, [a, b]) =>
  (a[0] === b[0] && p[0] === a[0] && between(p[1], a[1], b[1])) ||
  (a[1] === b[1] && p[1] === a[1] && between(p[0], a[0], b[0]));
/** Positive-length overlap of two collinear orthogonal segments. */
function collinearOverlap([a, b], [c, d]) {
  if (a[0] === b[0] && c[0] === d[0] && a[0] === c[0]) {
    const lo = Math.max(Math.min(a[1], b[1]), Math.min(c[1], d[1])), hi = Math.min(Math.max(a[1], b[1]), Math.max(c[1], d[1]));
    return hi > lo;
  }
  if (a[1] === b[1] && c[1] === d[1] && a[1] === c[1]) {
    const lo = Math.max(Math.min(a[0], b[0]), Math.min(c[0], d[0])), hi = Math.min(Math.max(a[0], b[0]), Math.max(c[0], d[0]));
    return hi > lo;
  }
  return false;
}
/** Perpendicular crossing strictly inside both segments; returns the point or null. */
function crossing([a, b], [c, d]) {
  const h1 = a[1] === b[1], h2 = c[1] === d[1];
  if (h1 === h2) return null;
  const [H, V] = h1 ? [[a, b], [c, d]] : [[c, d], [a, b]];
  const p = [V[0][0], H[0][1]];
  return between(p[0], H[0][0], H[1][0]) && between(p[1], V[0][1], V[1][1]) ? p : null;
}
/** Segment passes through the open interior of a rect. */
function segInRect([a, b], r) {
  // body extents in docs/SYMBOLS.md include the stroke (e.g. opamp -2.1 with v+ at -2): ignore that sliver
  const t = 0.2;
  r = [r[0] + t, r[1] + t, r[2] - t, r[3] - t];
  if (r[2] - r[0] <= 0 || r[3] - r[1] <= 0) return false;
  if (a[1] === b[1]) { // horizontal
    if (!(a[1] > r[1] && a[1] < r[3])) return false;
    const lo = Math.max(Math.min(a[0], b[0]), r[0]), hi = Math.min(Math.max(a[0], b[0]), r[2]);
    return hi > lo;
  }
  if (!(a[0] > r[0] && a[0] < r[2])) return false;
  const lo = Math.max(Math.min(a[1], b[1]), r[1]), hi = Math.min(Math.max(a[1], b[1]), r[3]);
  return hi > lo;
}
const rectsOverlap = (r, s) => Math.min(r[2], s[2]) > Math.max(r[0], s[0]) && Math.min(r[3], s[3]) > Math.max(r[1], s[1]);

/** Op-amps and comparators drawn with V+ below V- (pins 4 and 5 one above the other, V+ lower): a mirrored symbol that
 *  puts VCC at the bottom. One message per part. */
export function supplyFlips(c) {
  const out = [];
  for (const p of Array.isArray(c?.parts) ? c.parts : []) {
    if ((p.type !== 'opamp' && p.type !== 'comparator') || !Array.isArray(p.pins) || p.pins.length < 5) continue;
    const [vp, vn] = [p.pins[3], p.pins[4]];
    if (vp[0] === vn[0] && vp[1] > vn[1]) out.push(`part ${p.id} (${p.type}): V+ is drawn below V-. Draw it unmirrored, V+ on top`);
  }
  return out;
}

export function checkCircuit(c) {
  const errors = [], warnings = [];
  const E = (m) => errors.push(m), W = (m) => warnings.push(m);
  const parts = Array.isArray(c.parts) ? c.parts : [];
  const wires = Array.isArray(c.wires) ? c.wires : [];
  const labels = Array.isArray(c.labels) ? c.labels : [];
  for (const m of supplyFlips(c)) E(m);

  // ---- ids, types, pin counts, params
  const ids = new Map();
  const good = [];
  for (const p of parts) {
    if (ids.has(p.id)) E(`part ${p.id}: id is used twice`);
    ids.set(p.id, p);
    const d = DEVICES[p.type];
    if (!d) { E(`part ${p.id}: unknown type "${p.type}"`); continue; }
    const names = pinNames(p);
    if (!Array.isArray(p.pins) || p.pins.length !== names.length) {
      E(`part ${p.id} (${p.type}${p.variant ? ' ' + p.variant : ''}): has ${p.pins?.length ?? 0} pins, needs ${names.length} (${names.join(', ')})`);
      continue;
    }
    if (p.pins.some(q => !Number.isInteger(q[0]) || !Number.isInteger(q[1]))) { E(`part ${p.id}: pin coordinates must be integers`); continue; }
    if (p.variant !== undefined && !d.anyVariant && !(d.variants || []).includes(p.variant)) E(`part ${p.id} (${p.type}): unknown variant "${p.variant}"; allowed ${(d.variants || []).join(', ') || 'none'}`);
    for (const [k, v] of Object.entries(p.p || {})) {
      const spec = d.p[k];
      if (!spec) { W(`part ${p.id} (${p.type}): unknown parameter "${k}" is ignored by the engine`); continue; }
      const [ty] = spec;
      const okType = ty === 'any' ? true : ty === 'number' ? typeof v === 'number' && isFinite(v) : ty === 'string' ? typeof v === 'string'
        : ty === 'bool' ? (typeof v === 'boolean' || v === 0 || v === 1) : Array.isArray(v);
      if (!okType) E(`part ${p.id} (${p.type}): parameter ${k} = ${JSON.stringify(v)} must be a ${ty}`);
    }
    checkParamRanges(p, E);
    // geometry
    const g = geometry(p);
    if (g.two) {
      const [a, b] = p.pins;
      if (a[0] !== b[0] && a[1] !== b[1]) { E(`part ${p.id} (${p.type}): pins ${fmt(a)} and ${fmt(b)} are not on one horizontal or vertical line`); continue; }
      const len = Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]);
      if (len < 2) { E(`part ${p.id} (${p.type}): pins ${fmt(a)} and ${fmt(b)} are ${len} unit apart; two-pin parts need at least 2`); continue; }
    } else if (p.type !== 'gnd' && !matchOrientation(p, g)) {
      const exp = g.pins.map((o, i) => `${names[i]} ${fmt([p.pins[0][0] + o[0] - g.pins[0][0], p.pins[0][1] + o[1] - g.pins[0][1]])}`).join(', ');
      E(`part ${p.id} (${p.type}): pin positions do not match the ${p.type} symbol in any rotation; with ${names[0]} at ${fmt(p.pins[0])} the unrotated symbol has ${exp}`);
      continue;
    }
    good.push(p);
  }
  if (!parts.some(p => p.type === 'gnd')) E('circuit: no gnd part; add a ground (E_NO_GROUND)');

  // ---- wires
  const segs = [];
  wires.forEach((w, i) => {
    if (!Array.isArray(w) || w.length !== 4 || w.some(v => !Number.isInteger(v))) { E(`wire ${i}: must be [x1, y1, x2, y2] integers`); return; }
    const a = [w[0], w[1]], b = [w[2], w[3]];
    if (a[0] !== b[0] && a[1] !== b[1]) E(`wire ${i} ${fmt(a)}-${fmt(b)}: not horizontal or vertical`);
    else if (a[0] === b[0] && a[1] === b[1]) E(`wire ${i} at ${fmt(a)}: has zero length`);
    else segs.push({ i, s: [a, b] });
  });

  // ---- point table
  const pts = new Map(); // key -> {p, pins:[{id,pin,name}], wireEnds:[i], labels:[name]}
  const at = (q) => { const k = K(q); if (!pts.has(k)) pts.set(k, { p: q, pins: [], wireEnds: [], labels: [] }); return pts.get(k); };
  for (const p of good) pinNames(p).forEach((n, j) => at(p.pins[j]).pins.push({ id: p.id, j, name: n }));
  for (const { i, s } of segs) { at(s[0]).wireEnds.push(i); at(s[1]).wireEnds.push(i); }
  // sheet pins (hierarchy): a pin of the box on the sheet, wired like a part pin
  for (const sh of Array.isArray(c.sheets) ? c.sheets : []) for (const [j, sp] of (sh.pins || []).entries()) {
    const [x, y] = sh.at, [w, h] = sh.size;
    const q = sp.side === 'r' ? [x + w, y + sp.offset] : sp.side === 't' ? [x + sp.offset, y] : sp.side === 'b' ? [x + sp.offset, y + h] : [x, y + sp.offset];
    at(q).pins.push({ id: sh.id, j, name: sp.name });
  }
  for (const l of labels) {
    if (!l || !Array.isArray(l.at)) continue;
    const e = pts.get(K(l.at));
    if (!e || (e.pins.length === 0 && e.wireEnds.length === 0)) E(`label "${l.name}" at ${fmt(l.at)}: not on a pin or wire end`);
    at(l.at).labels.push(l.name);
  }
  const describe = (e) => [...e.pins.map(x => `${x.id} pin ${x.name}`), ...e.wireEnds.map(i => `wire ${i} end`)].join(', ');

  // points in the middle of wires (wires join only at endpoints)
  for (const { i, s } of segs) {
    for (const e of pts.values()) {
      if ((e.pins.length || e.wireEnds.length) && onInterior(e.p, s)) {
        E(`wire ${i} ${fmt(s[0])}-${fmt(s[1])}: passes through ${describe(e)} at ${fmt(e.p)} without ending there; wires join only at endpoints, split the wire at ${fmt(e.p)}`);
      }
    }
  }
  for (let x = 0; x < segs.length; x++) for (let y = x + 1; y < segs.length; y++) {
    if (collinearOverlap(segs[x].s, segs[y].s)) E(`wires ${segs[x].i} and ${segs[y].i}: overlap along ${fmt(segs[x].s[0])}-${fmt(segs[x].s[1])}`);
    const q = crossing(segs[x].s, segs[y].s);
    if (q) W(`wires ${segs[x].i} and ${segs[y].i}: cross at ${fmt(q)} without connecting (avoid crossings where possible)`);
  }

  // every pin touches something; dangling wire ends
  for (const e of pts.values()) {
    const touches = e.pins.length + e.wireEnds.length + e.labels.length;
    if (e.pins.length && touches < 2) {
      const x = e.pins[0];
      // unused outputs / optional pins of extended ICs (logic packages, muxes...) are fine left open, as in the engine
      const xp = ids.get(x.id), xd = xp && DEVICES[xp.type];
      if (xd && xd.ext && !xd.two) W(`part ${x.id} pin ${x.name} at ${fmt(e.p)}: left open (E_UNCONNECTED_PIN warning)`);
      else E(`part ${x.id} pin ${x.name} at ${fmt(e.p)}: touches nothing (E_UNCONNECTED_PIN)`);
    }
    if (!e.pins.length && e.wireEnds.length === 1 && !e.labels.length) E(`wire ${e.wireEnds[0]}: end at ${fmt(e.p)} is dangling (no pin, wire or label there)`);
  }

  // ---- bodies: overlaps, wires through bodies
  const bodies = good.map(p => ({ p, b: bodyOf(p) })).filter(x => x.b);
  for (let x = 0; x < bodies.length; x++) for (let y = x + 1; y < bodies.length; y++) {
    const A = bodies[x], B = bodies[y];
    let hit = false;
    if (A.b.seg && B.b.seg) {
      hit = collinearOverlap(A.b.seg, B.b.seg) || !!crossing(A.b.seg, B.b.seg);
      // parallel two-pin bodies one grid unit apart overlap on screen (bodies are about 1 unit wide)
      const [a, b] = A.b.seg, [p, q] = B.b.seg;
      const lenA = Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]), lenB = Math.abs(p[0] - q[0]) + Math.abs(p[1] - q[1]);
      const midA = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], midB = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
      if (!hit && a[0] === b[0] && p[0] === q[0] && Math.abs(a[0] - p[0]) === 1 && Math.abs(midA[1] - midB[1]) < 2) hit = lenA >= 2 && lenB >= 2;
      if (!hit && a[1] === b[1] && p[1] === q[1] && Math.abs(a[1] - p[1]) === 1 && Math.abs(midA[0] - midB[0]) < 2) hit = lenA >= 2 && lenB >= 2;
    }
    else if (A.b.rect && B.b.rect) hit = rectsOverlap(A.b.rect, B.b.rect);
    else hit = segInRect((A.b.seg || B.b.seg), (A.b.rect || B.b.rect));
    if (hit) E(`parts ${A.p.id} and ${B.p.id}: drawn on top of each other (${A.p.id} pins ${A.p.pins.map(fmt).join(' ')}, ${B.p.id} pins ${B.p.pins.map(fmt).join(' ')})`);
  }
  for (const { i, s } of segs) for (const { p, b } of bodies) {
    if (b.seg) {
      if (collinearOverlap(s, b.seg)) E(`wire ${i} ${fmt(s[0])}-${fmt(s[1])}: runs along the body of ${p.id} (shorts it visually)`);
      else { const q = crossing(s, b.seg); if (q) W(`wire ${i}: crosses the body of ${p.id} at ${fmt(q)}`); }
    } else if (segInRect(s, b.rect)) E(`wire ${i} ${fmt(s[0])}-${fmt(s[1])}: passes through the body of ${p.id} (${p.type})`);
  }

  // ---- nets (union-find over points) and ground reachability
  const parent = new Map();
  const find = (k) => { while (parent.get(k) !== k) { parent.set(k, parent.get(parent.get(k))); k = parent.get(k); } return k; };
  const add = (k) => { if (!parent.has(k)) parent.set(k, k); };
  const uni = (a, b) => { add(a); add(b); const ra = find(a), rb = find(b); if (ra !== rb) parent.set(ra, rb); };
  for (const k of pts.keys()) add(k);
  for (const { s } of segs) uni(K(s[0]), K(s[1]));
  const byLabel = new Map();
  for (const l of labels) { if (!l || !Array.isArray(l.at)) continue; if (byLabel.has(l.name)) uni(byLabel.get(l.name), K(l.at)); else byLabel.set(l.name, K(l.at)); }
  add('GND');
  // a named ground is an isolated ground domain: it joins the net of that name, not GND (SYMBOLS.md rule 3a)
  const isoName = (p) => { const n = String(p.p?.net ?? '').trim(); return !n || n === '0' || /^gnd$/i.test(n) ? '' : n; };
  for (const p of good) if (p.type === 'gnd') {
    const d = isoName(p), k = K(p.pins[0]);
    if (!d) uni('GND', k);
    else if (byLabel.has(d)) uni(byLabel.get(d), k); else byLabel.set(d, k);
  }
  { // two different net labels on one connected set of wires = two nets shorted together
    const names = new Map();
    for (const l of labels) { if (!l || !Array.isArray(l.at)) continue; const r = find(K(l.at)); if (!names.has(r)) names.set(r, new Set()); names.get(r).add(l.name); }
    for (const [r, set] of names) if (set.size > 1) W(`labels ${[...set].join(' and ')} sit on the same wire net near ${r} (shorted together)`);
  }
  // component reachability: each part joins all its pins
  const cp = new Map(parent);
  const cfind = (k) => { while (cp.get(k) !== k) k = cp.get(k); return k; };
  const cuni = (a, b) => { const ra = cfind(a), rb = cfind(b); if (ra !== rb) cp.set(ra, rb); };
  for (const p of good) {
    const ks = p.pins.map(K);
    for (const k of ks.slice(1)) cuni(ks[0], k);
    // an isolated ground reaches GND through its isolation barrier
    if (IMPLICIT_GND.has(p.type) || (p.type === 'opamp' && p.variant === '3pin') || (p.type === 'gnd' && isoName(p))) cuni(ks[0], 'GND');
  }
  const g0 = cfind(find('GND'));
  for (const p of good) {
    if (p.type === 'gnd') continue;
    if (cfind(find(K(p.pins[0]))) !== g0) E(`part ${p.id}: not connected to ground through any path (isolated sub-circuit)`);
  }
  // DC path to ground (warning-level; the engine reports E_FLOATING_NET)
  const dp = new Map(parent);
  const dfind = (k) => { while (dp.get(k) !== k) k = dp.get(k); return k; };
  const duni = (a, b) => { const ra = dfind(a), rb = dfind(b); if (ra !== rb) dp.set(ra, rb); };
  for (const p of good) {
    const ks = p.pins.map(K);
    const names = pinNames(p);
    let conducting = ks.map((_, j) => j);
    if (p.type === 'cap' || p.type === 'idc' || p.type === 'isin') conducting = [];
    else if (p.type === 'nmos' || p.type === 'pmos' || p.type === 'igbt') conducting = names.map((n, j) => j).filter(j => names[j] !== 'g');
    else if (p.type === 'opamp' || p.type === 'comparator') conducting = names.map((n, j) => j).filter(j => !names[j].startsWith('in'));
    else if (p.type === 'vcvs' || p.type === 'vccs' || p.type === 'vswitch') conducting = [0, 1];
    else if (p.type === 'ccvs' || p.type === 'cccs') { duni(ks[2], ks[3]); conducting = [0, 1]; } // the sense port is a 0 V branch
    if (IMPLICIT_GND.has(p.type) || p.type === 'pwmgen') { // outputs referenced to ground, inputs high impedance
      const outs = names.map((n, j) => j).filter(j => names[j].startsWith('out') || names[j] === 'q' || names[j] === 'qn' || /^q\d$/.test(names[j]) || names[j] === 'gnd');
      for (const j of outs) duni(ks[j], 'GND');
      conducting = [];
    }
    if (p.type === 'ctrl') { for (const k of ks) duni(k, 'GND'); conducting = []; }
    if (p.type === 'opamp' && p.variant === '3pin') duni(ks[2], 'GND');
    if (p.type === 'xfmr') { duni(ks[0], ks[1]); duni(ks[2], ks[3]); conducting = []; }
    if (p.type === 'gnd' && isoName(p)) duni(ks[0], 'GND'); // the isolation resistance
    for (let x = 1; x < conducting.length; x++) duni(ks[conducting[0]], ks[conducting[x]]);
  }
  const d0 = dfind(find('GND'));
  const warned = new Set();
  for (const p of good) {
    pinNames(p).forEach((n, j) => {
      const r = dfind(find(K(p.pins[j])));
      // the asynchronous set / reset of jkff and tff read low when open (the engine lists them as optional)
      const optional = (p.type === 'jkff' || p.type === 'tff') && ['set', 'rst', 's', 'r'].includes(n);
      if (r !== d0 && !warned.has(r) && !optional) {
        warned.add(r);
        W(`net at ${fmt(p.pins[j])} (${p.id} pin ${n}): no DC path to ground (only capacitors, current sources or high-impedance inputs); the engine may report E_FLOATING_NET`);
      }
    });
  }

  // ---- probes
  for (const [i, pr] of (c.probes || []).entries()) {
    if (pr.kind === 'i') {
      const p = ids.get(pr.part);
      if (!p) E(`probe ${i} "${pr.label}": part "${pr.part}" does not exist`);
    } else {
      for (const key of ['at', 'ref']) {
        if (!pr[key]) continue;
        const e = pts.get(K(pr[key]));
        const onWire = segs.some(({ s }) => onInterior(pr[key], s));
        if (!onWire && (!e || (!e.pins.length && !e.wireEnds.length))) E(`probe ${i} "${pr.label}": ${key} ${fmt(pr[key])} is not on a pin or wire`);
      }
    }
  }

  // ---- sim settings
  const sim = c.sim || {};
  if (!sim.dt || !sim.speed || !sim.vRange) W('sim: set dt, speed and vRange so the live view shows the circuit well');
  if (sim.dt && sim.speed && sim.dt > sim.speed / 10) W(`sim: dt ${sim.dt} is large compared with speed ${sim.speed}; fewer than 10 steps per wall second`);
  if (!(c.probes || []).length) W('probes: none; add probes for the key signals');
  if (!c.description) W('description: missing');
  return { errors, warnings };
}

function checkParamRanges(p, E) {
  const v = p.p || {};
  const pos = (k) => { if (k in v && !(v[k] > 0)) E(`part ${p.id} (${p.type}): ${k} = ${v[k]} must be greater than 0`); };
  const nonneg = (k) => { if (k in v && !(v[k] >= 0)) E(`part ${p.id} (${p.type}): ${k} = ${v[k]} must be 0 or more`); };
  switch (p.type) {
    case 'res': pos('r'); break;
    case 'cap': pos('c'); nonneg('esr'); break;
    case 'ind': pos('l'); nonneg('dcr'); break;
    case 'xfmr': pos('lp'); pos('ratio'); if ('k' in v && !(v.k > 0 && v.k <= 1)) E(`part ${p.id} (xfmr): k = ${v.k} must be in (0, 1]`); break;
    case 'pot': pos('r'); if ('pos' in v && !(v.pos >= 0 && v.pos <= 1)) E(`part ${p.id} (pot): pos = ${v.pos} must be in [0, 1]`); break;
    case 'vsin': pos('freq'); break;
    case 'vpulse': pos('period'); nonneg('width'); if (v.width > (v.period ?? 1e-5)) E(`part ${p.id} (vpulse): width ${v.width} is longer than period ${v.period ?? 1e-5}`); break;
    case 'diode': case 'led': pos('is'); pos('n'); nonneg('rs'); break;
    case 'npn': case 'pnp': pos('bf'); break;
    case 'nmos': case 'pmos': pos('kp'); break;
    case 'opamp': pos('gain'); pos('gbw'); pos('slew'); break;
    case 'reg': if ('eff' in v && !(v.eff > 0 && v.eff <= 1)) E(`part ${p.id} (reg): eff = ${v.eff} must be in (0, 1]`); pos('fsw'); break;
    case 'pwmgen': pos('freq'); if ('vramp_hi' in v && v.vramp_hi <= (v.vramp_lo ?? 0)) E(`part ${p.id} (pwmgen): vramp_hi must be above vramp_lo`); break;
    case 'ctrl': pos('fs'); if (!v.code) E(`part ${p.id} (ctrl): code is empty; write init(s) and step(s, t, ain)`);
      else if (!/fn\s+step\s*\(/.test(v.code)) E(`part ${p.id} (ctrl): code has no fn step(s, t, ain)`); break;
  }
}
