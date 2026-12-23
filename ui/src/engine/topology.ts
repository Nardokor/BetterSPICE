// Geometric netlist shared by the JS engine and the renderer.
// Rules (docs/ARCHITECTURE.md): pins and wire endpoints on the same grid point are one net;
// labels with the same name join nets; gnd parts join net 0, except named (isolated) grounds, which join their
// domain's net by name. Wires join only at endpoints.
import type { BscDoc, Pt } from './types';
import { pkey, sheetPinAt, isGroundPower, isBusName, gndDomain } from './types';
import { powerFlagVoltage } from './powerSource';
import { auxPinPoints, useDocSymbols } from '../editor/symbols/index';
import { bypassOf } from '../editor/bypass';

export interface TreeEdge { child: string; parent: string; wire: number; aIsParent: boolean }

export interface Topology {
  /** grid point key -> net id (0 = ground when a gnd part exists). */
  netOf: Map<string, number>;
  nNets: number;
  hasGround: boolean;
  /** per part, per pin: net id */
  pinNets: number[][];
  /** per wire: net id */
  wireNet: number[];
  /** points where 3 or more connections meet */
  junctions: Pt[];
  /** pins touching nothing else */
  openPins: { part: string; pin: number; at: Pt }[];
  /** connection count per point (wire ends + pins + labels) */
  degree: Map<string, number>;
  /** spanning-forest edges in leaves-first order for the tree current method */
  tree: TreeEdge[];
  /** net id -> human description "C1 pin 2, R3 pin 1" */
  netMembers: string[][];
  /** net id -> label names */
  netNames: Map<number, string>;
}

export function buildTopology(doc: BscDoc): Topology {
  useDocSymbols(doc);
  const parent = new Map<string, string>();
  const add = (k: string) => { if (!parent.has(k)) parent.set(k, k); };
  const find = (k: string): string => {
    let r = k;
    while (parent.get(r) !== r) r = parent.get(r)!;
    let c = k;
    while (parent.get(c) !== r) { const n = parent.get(c)!; parent.set(c, r); c = n; }
    return r;
  };
  const uni = (a: string, b: string) => { add(a); add(b); const ra = find(a), rb = find(b); if (ra !== rb) parent.set(ra, rb); };
  const degree = new Map<string, number>();
  const inc = (k: string) => degree.set(k, (degree.get(k) || 0) + 1);

  const wk: [string, string][] = [];
  for (const w of doc.wires) {
    const a = pkey(w[0], w[1]), b = pkey(w[2], w[3]);
    wk.push([a, b]);
    uni(a, b); inc(a); inc(b);
  }
  let gk: string | null = null;
  for (const p of doc.parts) {
    for (const pin of p.pins) { const k = pkey(pin[0], pin[1]); add(k); inc(k); }
    if (p.type === 'gnd' && p.pins.length && !gndDomain(p.p)) {
      const k = pkey(p.pins[0][0], p.pins[0][1]);
      if (gk) uni(gk, k); else gk = k;
    }
  }
  // a part bypassed as a short is a wire from its first pin to its second (editor/bypass.ts, the engine's take_bypassed):
  // one net, and an edge of the spanning forest so the wire currents on both sides add up through it
  const shorts: [string, string][] = [];
  for (const p of doc.parts) {
    if (bypassOf(p) !== 'short' || p.pins.length !== 2 || p.type === 'gnd') continue;
    const a = pkey(p.pins[0][0], p.pins[0][1]), b = pkey(p.pins[1][0], p.pins[1][1]);
    uni(a, b); shorts.push([a, b]);
  }
  // custom symbols: extra package pins tied to a device pin (several GND pins, exposed pad) are the same net
  for (const p of doc.parts) {
    if (typeof (p as any).symbol !== 'string') continue;
    for (const [q, k] of auxPinPoints(p as any)) { const a = pkey(q[0], q[1]); add(a); inc(a); if (p.pins[k]) uni(a, pkey(p.pins[k][0], p.pins[k][1])); }
  }
  // names join nets: local labels, global labels, power flags and sheet ports share one namespace per sheet
  const byName = new Map<string, string>();
  const named = (name: string, at: Pt) => {
    const k = pkey(at[0], at[1]); add(k); inc(k);
    const prev = byName.get(name);
    if (prev) uni(prev, k); else byName.set(name, k);
    // a label, global or port named 0 or GND (any case) is the main ground, as in the engine (hier.rs label_keys,
    // SPICE's node 0 / gnd): the WASM engine grounded such a net while this one left it floating
    if (/^(gnd|0)$/i.test(name.trim())) { if (gk) uni(gk, k); else gk = k; }
    return k;
  };
  // vector labels (D[0..7]) name buses, not nets
  for (const l of doc.labels) if (!isBusName(l.name)) named(l.name, l.at);
  for (const g of doc.globals || []) named(g.name, g.at);
  for (const p of doc.ports || []) named(p.name, p.at);
  for (const pw of doc.power || []) {
    const k = named(pw.net, pw.at);
    if (isGroundPower(pw)) { if (gk) uni(gk, k); else gk = k; }
  }
  // isolated grounds: a named ground symbol joins the net of that name (its pin is already counted, so no degree)
  for (const p of doc.parts) {
    const d = p.type === 'gnd' && p.pins.length ? gndDomain(p.p) : '';
    if (!d) continue;
    const k = pkey(p.pins[0][0], p.pins[0][1]);
    const prev = byName.get(d);
    if (prev) uni(prev, k); else byName.set(d, k);
  }
  // sheet pins are connection points of the parent sheet (the engine joins them to the child ports when flattening)
  for (const sh of doc.sheets || []) for (const sp of sh.pins || []) { const at = sheetPinAt(sh, sp); const k = pkey(at[0], at[1]); add(k); inc(k); }

  const idx = new Map<string, number>();
  let n = 0;
  if (gk) idx.set(find(gk), n++);
  const netOf = new Map<string, number>();
  for (const k of parent.keys()) {
    const r = find(k);
    let id = idx.get(r);
    if (id === undefined) { id = n++; idx.set(r, id); }
    netOf.set(k, id);
  }
  if (!gk && n === 0) n = 1;

  const pinNets = doc.parts.map(p => p.pins.map(pin => netOf.get(pkey(pin[0], pin[1]))!));
  const wireNet = wk.map(([a]) => netOf.get(a)!);
  const netMembers: string[][] = Array.from({ length: n }, () => []);
  doc.parts.forEach((p, i) => p.pins.forEach((_, j) => {
    const nn = pinNets[i][j];
    if (p.type !== 'gnd' && netMembers[nn].length < 6) netMembers[nn].push(p.pins.length > 1 ? `${p.id} pin ${j + 1}` : p.id);
  }));
  const netNames = new Map<number, string>();
  for (const l of doc.labels) if (!isBusName(l.name)) netNames.set(netOf.get(pkey(l.at[0], l.at[1]))!, l.name);
  for (const g of doc.globals || []) netNames.set(netOf.get(pkey(g.at[0], g.at[1]))!, g.name);
  for (const p of doc.ports || []) netNames.set(netOf.get(pkey(p.at[0], p.at[1]))!, p.name);
  for (const pw of doc.power || []) netNames.set(netOf.get(pkey(pw.at[0], pw.at[1]))!, pw.net);
  for (const p of doc.parts) { const d = p.type === 'gnd' && p.pins.length ? gndDomain(p.p) : ''; if (d) netNames.set(netOf.get(pkey(p.pins[0][0], p.pins[0][1]))!, d); }

  const junctions: Pt[] = [];
  for (const [k, d] of degree) if (d >= 3) junctions.push(k.split(',').map(Number) as Pt);

  const openPins: Topology['openPins'] = [];
  doc.parts.forEach(p => {
    if (p.type === 'gnd') return;
    p.pins.forEach((pin, j) => {
      if ((degree.get(pkey(pin[0], pin[1])) || 0) <= 1) openPins.push({ part: p.id, pin: j, at: [pin[0], pin[1]] });
    });
  });

  // spanning forest over wires (BFS), stored leaves first
  const adj = new Map<string, { w: number; o: string }[]>();
  const link = (k: string, w: number, o: string) => { let l = adj.get(k); if (!l) adj.set(k, l = []); l.push({ w, o }); };
  wk.forEach(([a, b], i) => { if (a !== b) { link(a, i, b); link(b, i, a); } });
  // shorted parts: edges with no wire (-1), so the tree passes the current across them
  for (const [a, b] of shorts) if (a !== b) { link(a, -1, b); link(b, -1, a); }
  const seen = new Set<string>();
  const order: TreeEdge[] = [];
  for (const start of adj.keys()) {
    if (seen.has(start)) continue;
    seen.add(start);
    const q = [start];
    for (let qi = 0; qi < q.length; qi++) {
      const k = q[qi];
      for (const e of adj.get(k)!) {
        if (seen.has(e.o)) continue;
        seen.add(e.o);
        order.push({ child: e.o, parent: k, wire: e.w, aIsParent: e.w >= 0 && wk[e.w][0] === k });
        q.push(e.o);
      }
    }
  }
  order.reverse();

  return { netOf, nNets: n, hasGround: !!gk, pinNets, wireNet, junctions, openPins, degree, tree: order, netMembers, netNames };
}

/** Wire currents (positive = flowing from wire end a to end b) from pin currents, tree method. */
/** Integer form of the tree method for one (doc, topology): built once per topology, so the per-frame pass
 *  allocates nothing and does no string / Map work (it runs every animation frame on the UI thread). */
/** One wire island the tree method runs on (points joined by wires, and the bypassed shorts, hence one engine net),
 *  with its anchor points: a power flag with a voltage is an ideal source the engines add while netlisting
 *  (engine/powerSource.ts) and a main-ground pin is where those sources' return enters, so neither current ever
 *  appears in a frame's pinI. The plain tree pass then leaves the wires between such an anchor and the parts it
 *  feeds at zero (the Energy view's flow bands and the flag-adjacent current dots vanish there). wireCurrents closes
 *  each island's Kirchhoff imbalance at its anchors before the pass. An island without anchors is fed through a name (a net
 *  label, a flag without a voltage, a global label, a port): joinIslands carries its current there.
 *  Islands never cross nets (the tree edges join only copper), so summing the island is summing one node. */
interface AnchorGroup { pts: number[]; anchors: number[] }
interface WirePlan { doc: BscDoc; nPts: number; ptIndex: Map<string, number>; pinPt: Int32Array; partStart: Int32Array; child: Int32Array; parent: Int32Array; wire: Int32Array; sign: Float64Array; inj: Float64Array; groups: AnchorGroup[] }
const plans = new WeakMap<Topology, WirePlan>();
/** The tree edges of every wire island plus one edge per join that no wire draws: two islands of one net meet at a name
 *  (a point of its own here) or at a tied pin of a custom symbol. Without these edges the wire from a net label to its part
 *  read 0 or the current, whichever way it was drawn. Leaves first, each net's tree hung on the point where its current
 *  enters or leaves the sheet: a source flag or a ground, else a port, a global label or a plain power flag. */
function joinIslands(doc: BscDoc, topo: Topology, idx: (k: string) => number) {
  const a: number[] = [], b: number[] = [], w: number[] = []; // an edge's points, `a` at the wire's end a
  const up: number[] = [];
  const find = (i: number): number => { while (up.length <= i) up.push(up.length); while (up[i] !== i) i = up[i] = up[up[i]]; return i; };
  const link = (p: number, q: number, wire: number) => { const x = find(p), y = find(q); if (x === y) return; up[x] = y; a.push(p); b.push(q); w.push(wire); };
  for (const e of topo.tree) { const c = idx(e.child), p = idx(e.parent); link(e.aIsParent ? p : c, e.aIsParent ? c : p, e.wire); }
  const at = (q: Pt) => idx(pkey(q[0], q[1]));
  // (no grid point's key holds a colon)
  const name = (n: string, q: Pt) => { const i = at(q); link(i, idx(/^(gnd|0)$/i.test(n.trim()) ? 'name:0' : 'name:' + n), -1); return i; };
  for (const l of doc.labels) if (!isBusName(l.name)) name(l.name, l.at);
  const globals = (doc.globals || []).map(g => name(g.name, g.at));
  const ports = (doc.ports || []).map(p => name(p.name, p.at));
  const flags: number[] = [], sources: number[] = [];
  for (const pw of doc.power || []) (isGroundPower(pw) || powerFlagVoltage(pw) !== null ? sources : flags).push(name(isGroundPower(pw) ? '0' : pw.net, pw.at));
  for (const p of doc.parts) {
    if (p.type === 'gnd' && p.pins.length) { const d = gndDomain(p.p), i = name(d || '0', p.pins[0]); if (!d) sources.push(i); }
    if (typeof (p as any).symbol === 'string') for (const [q, k] of auxPinPoints(p as any)) if (p.pins[k]) link(at(q), at(p.pins[k]), -1);
  }
  const n = up.length, m = a.length;
  const adj: number[][] = Array.from({ length: n }, () => []);
  for (let e = 0; e < m; e++) { adj[a[e]].push(e); adj[b[e]].push(e); }
  const seen = new Uint8Array(n), child = new Int32Array(m), parent = new Int32Array(m), wire = new Int32Array(m), sign = new Float64Array(m);
  let k = m; // filled from the back: leaves first
  const walk = (start: number) => {
    if (start >= n || seen[start]) return;
    seen[start] = 1;
    const q = [start];
    for (let i = 0; i < q.length; i++) for (const e of adj[q[i]]) {
      const o = a[e] === q[i] ? b[e] : a[e];
      if (seen[o]) continue;
      seen[o] = 1; q.push(o); k--;
      child[k] = o; parent[k] = q[i]; wire[k] = w[e]; sign[k] = a[e] === o ? 1 : -1;
    }
  };
  for (const r of [sources, ports, globals, flags]) r.forEach(walk);
  for (let i = 0; i < n; i++) walk(i);
  return { child, parent, wire, sign };
}
function wirePlan(doc: BscDoc, topo: Topology): WirePlan {
  const c = plans.get(topo);
  if (c && c.doc === doc) return c;
  const ptIndex = new Map<string, number>();
  const idx = (k: string) => { let i = ptIndex.get(k); if (i === undefined) { i = ptIndex.size; ptIndex.set(k, i); } return i; };
  const partStart = new Int32Array(doc.parts.length + 1);
  for (let i = 0; i < doc.parts.length; i++) partStart[i + 1] = partStart[i] + doc.parts[i].pins.length;
  const pinPt = new Int32Array(partStart[doc.parts.length]);
  doc.parts.forEach((p, i) => p.pins.forEach((pin, j) => { pinPt[partStart[i] + j] = idx(pkey(pin[0], pin[1])); }));
  const n = topo.tree.length;
  const child = new Int32Array(n), parent = new Int32Array(n);
  topo.tree.forEach((e, k) => { child[k] = idx(e.child); parent[k] = idx(e.parent); });
  // island id per point: the tree order is leaves first, so walking it backwards visits every edge's parent after
  // that parent took its component root (roots: points with no parent edge, the BFS starts).
  const nWired = ptIndex.size;
  const inTree = new Uint8Array(nWired), hasPar = new Uint8Array(nWired);
  for (let k = 0; k < n; k++) { inTree[child[k]] = 1; inTree[parent[k]] = 1; hasPar[child[k]] = 1; }
  const root = new Int32Array(nWired).fill(-1);
  for (let p = 0; p < nWired; p++) if (inTree[p] && !hasPar[p]) root[p] = p;
  for (let k = n - 1; k >= 0; k--) if (root[child[k]] < 0) root[child[k]] = root[parent[k]];
  const ptsOf = new Map<number, number[]>(), anchorsOf = new Map<number, number[]>();
  for (let p = 0; p < nWired; p++) {
    if (!inTree[p]) continue; // a point with no wire of its own carries no drawn current
    const r = root[p]; let l = ptsOf.get(r); if (!l) ptsOf.set(r, l = []);
    l.push(p);
  }
  const anchor = (x: number, y: number) => {
    const pi = ptIndex.get(pkey(x, y));
    if (pi === undefined || !inTree[pi]) return; // the flag sits on nothing wired: its rail is invisible here
    const r = root[pi], a = anchorsOf.get(r);
    if (a) { if (!a.includes(pi)) a.push(pi); } else anchorsOf.set(r, [pi]);
  };
  for (const pw of doc.power || []) { if (isGroundPower(pw) || powerFlagVoltage(pw) !== null) anchor(pw.at[0], pw.at[1]); }
  for (const p of doc.parts) if (p.type === 'gnd' && p.pins.length && !gndDomain(p.p)) anchor(p.pins[0][0], p.pins[0][1]);
  const groups: AnchorGroup[] = [];
  for (const [r, anchors] of anchorsOf) groups.push({ anchors, pts: ptsOf.get(r)! });
  const tree = joinIslands(doc, topo, idx);
  const nPts = ptIndex.size;
  const plan: WirePlan = { doc, nPts, ptIndex, pinPt, partStart, ...tree, inj: new Float64Array(nPts), groups };
  plans.set(topo, plan);
  return plan;
}

export function wireCurrents(doc: BscDoc, topo: Topology, pinI: ArrayLike<number>[], out?: Float64Array, extra?: Map<string, number>): Float64Array {
  const res = out && out.length === doc.wires.length ? out : new Float64Array(doc.wires.length);
  res.fill(0);
  const P = wirePlan(doc, topo);
  const inj = P.inj;
  inj.fill(0);
  const np = Math.min(doc.parts.length, pinI.length);
  for (let i = 0; i < np; i++) {
    const pi = pinI[i];
    if (!pi) continue;
    const a = P.partStart[i], m = P.partStart[i + 1] - a;
    for (let j = 0; j < m; j++) { const c = pi[j]; if (c) inj[P.pinPt[a + j]] -= c; }
  }
  // extra: current INTO something else at a point (sheet pins), like a pin current
  if (extra) for (const [k, c] of extra) { const i = P.ptIndex.get(k); if (i !== undefined) inj[i] -= c; }
  // the flags' implicit sources: what an anchor island's known currents do not balance, its source(s) carry, split
  // equally between the anchors of the island (several flags of one net wired at different places feed it together)
  for (const g of P.groups) {
    let r = 0;
    for (const p of g.pts) r += inj[p];
    if (!Number.isFinite(r) || r === 0) continue; // nothing to close (or a frame without these pin currents)
    const q = -r / g.anchors.length; // the source adds what the island's parts do not balance
    for (const a of g.anchors) inj[a] += q;
  }
  const n = P.child.length;
  for (let k = 0; k < n; k++) {
    const s = inj[P.child[k]];
    if (P.wire[k] >= 0) res[P.wire[k]] = P.sign[k] * s;
    inj[P.parent[k]] += s;
  }
  return res;
}

export function describeNet(topo: Topology, net: number): string {
  const name = topo.netNames.get(net);
  const mem = topo.netMembers[net] || [];
  return `Net ${name ? name : 'N' + net}${mem.length ? ' (' + mem.join(', ') + ')' : ''}`;
}
