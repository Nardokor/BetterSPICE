// The digital network of crates/bs-engine/src/devices/dnet.rs: the gates, latches and flip-flops of a vendor logic model as
// one event-driven part. The `net` grammar, the cell rules and the event order are dnet.rs's: see that file. Values are 0,
// 1 and 2 (unknown), strengths 0 released, 1 resistive, 2 strong.
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, stI, type Ctx, type ParamSpec } from '../devices';
import type { DevCtor } from './index';

const L0 = 0, L1 = 1, LU = 2, HIZ = 0, RESISTIVE = 1, STRONG = 2;
const ROUT = 1e-3, T_TOL = 1e-11, MAX_EVENTS = 20000;

/** inputs (-1: any number from 1), outputs, numbers after the outputs (dnet.rs Cell::shape) */
const SHAPE: Record<string, [number, number, number]> = {
  and: [-1, 1, 2], nand: [-1, 1, 2], or: [-1, 1, 2], nor: [-1, 1, 2], xor: [-1, 1, 2], xnor: [-1, 1, 2],
  buf: [1, 1, 2], inv: [1, 1, 2], oc: [1, 1, 2], oe: [1, 1, 2], tri: [2, 1, 1], pu: [0, 1, 0], pd: [0, 1, 0],
  dff: [4, 2, 6], tff: [4, 2, 6], jkff: [5, 2, 6], srff: [5, 2, 6], dlat: [4, 2, 7], srlat: [5, 2, 7],
};
const CLOCKED = new Set(['dff', 'jkff', 'tff', 'srff']);
const STORED = new Set([...CLOCKED, 'dlat', 'srlat']);

interface In { node: number; inv: boolean }
interface Gate { cell: string; ins: In[]; outs: number[]; t: number[] }
interface Adc { pin: number; node: number; lo: number; hi: number; rise: number; fall: number }
interface Dac { node: number; pin: number; lo: number; hi: number; un: number; rise: number; fall: number }
export interface DNetText { nodes: number; gates: Gate[]; adc: Adc[]; dac: Dac[] }

/** dnet.rs Net::parse, with its error words */
export function parseNet(src: string, npins: number): DNetText {
  const net: DNetText = { nodes: 0, gates: [], adc: [], dac: [] };
  const num = (s: string) => { const v = Number(s); if (!s || !isFinite(v)) throw new Error(`${s} is not a number`); return v; };
  const node = (s: string) => { if (!/^\d+$/.test(s) || +s >= 100000) throw new Error(`${s} is not a net`); net.nodes = Math.max(net.nodes, +s + 1); return +s; };
  const pin = (s: string) => { if (!/^\d+$/.test(s) || +s >= npins) throw new Error(`${s} is not a pin of the ${npins}`); return +s; };
  const time = (v: number | undefined) => { const t = v ?? 1e-9; if (t < 0) throw new Error(`the time ${t} is below 0`); return t; };
  const line = (l: string) => {
    const tok = l.split(/\s+/);
    if (tok[0] === 'adc') {
      if (tok.length < 5 || tok.length > 7) throw new Error('adc needs PIN NET low high rise fall');
      const v = tok.slice(3).map(num);
      net.adc.push({ pin: pin(tok[1]), node: node(tok[2]), lo: v[0], hi: v[1], rise: time(v[2]), fall: time(v[3]) });
      return;
    }
    if (tok[0] === 'dac') {
      if (tok.length < 6 || tok.length > 8) throw new Error('dac needs NET PIN low high unknown trise tfall');
      const v = tok.slice(3).map(num);
      net.dac.push({ node: node(tok[1]), pin: pin(tok[2]), lo: v[0], hi: v[1], un: v[2], rise: time(v[3]), fall: time(v[4]) });
      return;
    }
    const c = tok[0], sh = SHAPE[c];
    if (!sh) throw new Error(`${c} is not an element`);
    const k = tok.indexOf('>');
    if (k < 0) throw new Error('it has no >');
    const ins = tok.slice(1, k).map(s => { const inv = s.startsWith('~'), r = inv ? s.slice(1) : s; return { node: r === '-' ? -1 : node(r), inv }; });
    if (sh[0] < 0 ? !ins.length : ins.length !== sh[0]) throw new Error(`${c} has ${ins.length} inputs`);
    const rest = tok.slice(k + 1);
    if (rest.length < sh[1] || rest.length > sh[1] + sh[2]) throw new Error(`${c} needs ${sh[1]} outputs and up to ${sh[2]} numbers`);
    const outs = rest.slice(0, sh[1]).map(s => (s === '-' ? -1 : node(s)));
    const t = rest.slice(sh[1]).map(num);
    while (t.length < sh[2]) t.push(STORED.has(c) && t.length === sh[2] - 3 ? 0 : 1e-9);
    t.forEach(time);
    net.gates.push({ cell: c, ins, outs, t });
  };
  for (const l of src.split(/[;\n]/).map(s => s.trim()).filter(Boolean)) {
    try { line(l); } catch (e) { throw new Error(`\`${l}\`: ${(e as Error).message}`); }
  }
  if (!net.adc.length && !net.dac.length) throw new Error('it has no adc or dac line');
  return net;
}

const not = (v: number) => (v === L0 ? L1 : v === L1 ? L0 : LU);
type Drive = [number, number];

class DNet extends Dev {
  spec: ParamSpec = { net: { def: '', str: true } };
  net: DNetText = { nodes: 0, gates: [], adc: [], dac: [] };
  drivers: number[][] = []; readers: number[][] = []; dnode: number[] = []; first: number[] = [];
  node: number[] = []; drv: Drive[] = []; want: Drive[] = []; mem: number[] = []; seen: number[][] = []; raw: number[] = [];
  queue: [number, number, number, number][] = [];
  edges: Edge[] = [];
  started = false; ready = false;

  setup() {
    const src = this.part.p?.net;
    const bad = (m: string) => { this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (dnet): ${m}.`, fix: 'Write net in the grammar of DEVICES.md, dnet.', severity: 'error' }]; };
    if (this.ready) return;
    if (typeof src !== 'string') { bad('has no net'); return; }
    try { this.net = parseNet(src, this.n.length); } catch (e) { bad(`the net does not read: ${(e as Error).message}`); return; }
    this.ready = true;
    for (const g of this.net.gates) { this.first.push(this.dnode.length); this.dnode.push(...g.outs); }
    this.dnode.push(...this.net.adc.map(a => a.node));
    this.drivers = Array.from({ length: this.net.nodes }, () => []);
    this.dnode.forEach((n, d) => { if (n >= 0) this.drivers[n].push(d); });
    this.readers = Array.from({ length: this.net.nodes }, () => []);
    this.net.gates.forEach((g, k) => { for (const i of g.ins) if (i.node >= 0 && this.readers[i.node].at(-1) !== k) this.readers[i.node].push(k); });
    this.reset();
    this.raw = this.net.adc.map(() => L0);
    this.edges = this.net.dac.map(a => new Edge(a.lo, 1e-9));
  }
  private reset() {
    this.node = new Array(this.net.nodes).fill(L0);
    this.drv = this.dnode.map(() => [L0, STRONG]);
    this.want = this.dnode.map(() => [L0, STRONG]);
    this.mem = this.net.gates.map(g => { if (!STORED.has(g.cell)) return L0; const v = g.t[g.t.length - 3]; return v === 0 ? L0 : v === 1 ? L1 : LU; });
    this.seen = this.net.gates.map(g => g.ins.map(() => L0));
    this.queue = [];
    this.started = false;
  }
  stampA(c: Ctx) { for (const a of this.net.dac) stG(c, this.n[a.pin], 0, 1 / ROUT); }
  stampZ(c: Ctx) { this.net.dac.forEach((a, k) => { const v = this.edges[k].value(c.t); if (v) stI(c, 0, this.n[a.pin], v / ROUT); }); }

  private read(k: number): number[] {
    return this.net.gates[k].ins.map(i => { const v = i.node < 0 ? L0 : this.node[i.node]; return i.inv && i.node >= 0 ? not(v) : v; });
  }
  private resolve(n: number): number {
    let best = 0, v = L0;
    this.drivers[n].forEach((d, j) => {
      const [x, s] = this.drv[d];
      if (j === 0 || s > best) { best = s; v = x; } else if (s === best && x !== v) v = LU;
    });
    return v;
  }
  /** dnet.rs eval: [value, strength, delay] of each output, and the stored bit */
  private eval(k: number, i: number[], was: number[], dc: boolean): [[number, number, number][], number] {
    const g = this.net.gates[k], mem = this.mem[k], t = g.t;
    const dir = (v: number, o: number, rise: number, fall: number) => (v === L1 ? rise : v === L0 ? fall : this.want[this.first[k] + o][0] === L0 ? rise : fall);
    const one = (v: number): [[number, number, number][], number] => [[[v, STRONG, dir(v, 0, t[0], t[1])]], mem];
    const all = (zero: number) => (i.includes(zero) ? zero : i.includes(LU) ? LU : not(zero));
    const parity = () => (i.includes(LU) ? LU : i.reduce((a, b) => a ^ b, 0));
    switch (g.cell) {
      case 'and': return one(all(L0));
      case 'nand': return one(not(all(L0)));
      case 'or': return one(all(L1));
      case 'nor': return one(not(all(L1)));
      case 'xor': return one(parity());
      case 'xnor': return one(not(parity()));
      case 'buf': return one(i[0]);
      case 'inv': return one(not(i[0]));
      case 'tri': return [[i[1] === L1 ? [i[0], STRONG, t[0]] : i[1] === L0 ? [i[0], HIZ, t[0]] : [LU, STRONG, t[0]]], mem];
      case 'oc': return [[i[0] === L1 ? [L1, HIZ, t[0]] : [i[0], STRONG, t[1]]], mem];
      case 'oe': return [[i[0] === L0 ? [L0, HIZ, t[1]] : [i[0], STRONG, t[0]]], mem];
      case 'pu': return [[[L1, RESISTIVE, 0]], mem];
      case 'pd': return [[[L0, RESISTIVE, 0]], mem];
    }
    const kc = i.length - 3, ks = kc + 1, kr = kc + 2, b = t.length - 6, tr = t[t.length - 2], tf = t[t.length - 1];
    const data = (m: number): number => {
      if (g.cell === 'dff' || g.cell === 'dlat') return i[0];
      if (g.cell === 'tff') return i[0] === L0 ? m : i[0] === L1 ? not(m) : LU;
      const s = i[0], r = i[1];
      if (s === LU || r === LU) return LU;
      return !s && !r ? m : s && !r ? L1 : !s && r ? L0 : g.cell === 'jkff' ? not(m) : LU;
    };
    const take = CLOCKED.has(g.cell) ? !dc && i[kc] === L1 && was[kc] !== L1 : i[kc] === L1;
    const s = i[ks] === L1, r = i[kr] === L1;
    const m = s && r ? LU : s ? L1 : r ? L0 : take ? data(mem) : mem;
    const d = i[ks] !== was[ks] ? t[b + 1] : i[kr] !== was[kr] ? t[b + 2] : i[kc] !== was[kc] || CLOCKED.has(g.cell) ? t[b] : t[0];
    return [[[m, STRONG, d + dir(m, 0, tr, tf)], [not(m), STRONG, d + dir(not(m), 1, tr, tf)]], m];
  }
  private settle() {
    this.reset();
    const na = this.dnode.length - this.net.adc.length;
    this.raw.forEach((v, k) => { this.drv[na + k] = [v, STRONG]; this.want[na + k] = [v, STRONG]; });
    for (let n = 0; n < this.net.nodes; n++) this.node[n] = this.resolve(n);
    for (let pass = 0; pass < this.net.gates.length + 4; pass++) {
      let moved = false;
      for (let k = 0; k < this.net.gates.length; k++) {
        const i = this.read(k), [out, m] = this.eval(k, i, i, true);
        this.mem[k] = m;
        out.forEach(([v, s], o) => {
          const d = this.first[k] + o;
          if (this.drv[d][0] === v && this.drv[d][1] === s) return;
          this.drv[d] = [v, s]; this.want[d] = [v, s];
          const n = this.dnode[d];
          if (n >= 0) { const x = this.resolve(n); if (x !== this.node[n]) moved = true; this.node[n] = x; }
        });
        this.seen[k] = i;
      }
      if (!moved) break;
    }
  }
  private post(t: number, d: number, v: number, s: number) {
    if (this.want[d][0] === v && this.want[d][1] === s) return;
    this.want[d] = [v, s];
    this.queue = this.queue.filter(e => e[1] !== d || e[0] < t);
    this.queue.push([t, d, v, s]);
  }
  private touch(k: number, t: number) {
    const i = this.read(k), [out, m] = this.eval(k, i, this.seen[k], false);
    this.mem[k] = m; this.seen[k] = i;
    out.forEach(([v, s, d], o) => this.post(t + d, this.first[k] + o, v, s));
  }
  private run(t: number): boolean {
    let moved = false, count = 0;
    for (;;) {
      let te = Infinity;
      for (const e of this.queue) te = Math.min(te, e[0]);
      if (te > t + T_TOL) return moved;
      const hit = new Set<number>(), rest: typeof this.queue = [];
      for (const e of this.queue) {
        if (e[0] <= te + 1e-15) { this.drv[e[1]] = [e[2], e[3]]; if (this.dnode[e[1]] >= 0) hit.add(this.dnode[e[1]]); count++; } else rest.push(e);
      }
      this.queue = rest;
      const nodes = [...hit].sort((a, b) => a - b).filter(n => { const v = this.resolve(n), c = v !== this.node[n]; this.node[n] = v; return c; });
      const gates = [...new Set(nodes.flatMap(n => this.readers[n]))].sort((a, b) => a - b);
      for (const g of gates) this.touch(g, te);
      this.net.dac.forEach((a, k) => { if (nodes.includes(a.node) && this.ramp(k, Math.max(te, t))) moved = true; });
      if (count > MAX_EVENTS) {
        this.queue = [];
        this.fatal ??= { code: 'E_PARAM', message: `${this.id} has a digital loop without delay.`, fix: 'Give a gate in the loop a delay.' };
        return moved;
      }
    }
  }
  private level(k: number) { const a = this.net.dac[k], v = this.node[a.node]; return v === L0 ? a.lo : v === L1 ? a.hi : a.un; }
  private ramp(k: number, t: number): boolean {
    const to = this.level(k), a = this.net.dac[k], e = this.edges[k];
    if (to === e.target) return false;
    const from = e.value(t), swing = Math.abs(a.hi - a.lo);
    const n = new Edge(from, Math.max(1e-11, (to > from ? a.rise : a.fall) * (swing > 0 ? Math.abs(to - from) / swing : 1)));
    n.go(t, to);
    this.edges[k] = n;
    return true;
  }
  private value(k: number, c: Ctx) { const a = this.net.adc[k], v = nv(c, this.n[a.pin]); if (a.lo > a.hi) return v >= a.lo || (v > a.hi && this.raw[k] === L1) ? L1 : L0; return v <= a.lo ? L0 : v >= a.hi ? L1 : LU; }
  private crossing(k: number, now: number, c: Ctx): number {
    const b = this.net.adc[k], n = this.n[b.pin];
    if (!(n > 0) || !c.xp || c.tp === undefined) return c.t;
    const p = c.xp[n - 1], q = c.x[n - 1];
    if (q === p) return c.t;
    const vth = b.lo > b.hi ? (now === L1 ? b.lo : b.hi) : now === L0 ? b.lo : now === L1 ? b.hi : q > p ? b.lo : b.hi;
    return c.tp + (c.t - c.tp) * Math.min(1, Math.max(0, (vth - p) / (q - p)));
  }
  event(c: Ctx) { return this.net.adc.some((_, k) => this.value(k, c) !== this.raw[k]); }
  nextBreakpoint(t: number) {
    let b = Infinity;
    for (const e of this.queue) if (e[0] > t && e[0] < b) b = e[0];
    for (const e of this.edges) b = Math.min(b, e.nextBreakpoint(t));
    return b;
  }
  private currents(c: Ctx) {
    this.pinI = this.n.map(() => 0);
    this.net.dac.forEach((a, k) => { this.pinI[a.pin] += (nv(c, this.n[a.pin]) - this.edges[k].value(c.t)) / ROUT; });
  }
  dcAccept(c: Ctx) {
    this.currents(c);
    this.raw = this.net.adc.map((_, k) => this.value(k, c));
    this.settle();
    this.net.dac.forEach((_, k) => { const v = this.level(k); if (v !== this.edges[k].target) this.changed = true; this.edges[k] = new Edge(v, 1e-9); });
  }
  accept(c: Ctx) {
    this.currents(c);
    if (c.dc) return;
    const tp = c.tp ?? c.t;
    if (!this.started) { this.started = true; for (let k = 0; k < this.net.gates.length; k++) this.touch(k, tp); }
    const na = this.dnode.length - this.net.adc.length;
    this.net.adc.forEach((a, k) => {
      const v = this.value(k, c), old = this.raw[k];
      if (v === old) return;
      const up = v === L1 || (v === LU && old === L0);
      this.raw[k] = v;
      this.post(this.crossing(k, v, c) + (up ? a.rise : a.fall), na + k, v, STRONG);
    });
    if (this.run(c.t)) { this.changed = true; this.smooth = true; }
  }
  save() {
    return { net: this.part.p?.net, node: this.node.slice(), drv: this.drv.map(d => [...d]), want: this.want.map(d => [...d]), mem: this.mem.slice(), seen: this.seen.map(s => s.slice()),
      raw: this.raw.slice(), queue: this.queue.map(e => [...e]), started: this.started, edges: this.edges.map(e => [e.from, e.target, e.t0, e.tr]) };
  }
  restore(s: any) {
    if (!s || s.net !== this.part.p?.net || !Array.isArray(s.node)) return;
    this.node = s.node.slice(); this.drv = s.drv.map((d: Drive) => [...d]); this.want = s.want.map((d: Drive) => [...d]); this.mem = s.mem.slice();
    this.seen = s.seen.map((x: number[]) => x.slice()); this.raw = s.raw.slice(); this.queue = s.queue.map((e: number[]) => [...e]); this.started = s.started;
    this.edges = s.edges.map((e: number[]) => { const n = new Edge(e[0], e[3]); n.target = e[1]; n.t0 = e[2]; return n; });
  }
  snap() { return this.save(); }
  unsnap(s: any) { this.restore(s); }
}

export const DEVICES: Record<string, DevCtor> = { dnet: DNet as unknown as DevCtor };
export const DISCRETE: string[] = ['dnet'];
/** the DC groups: a source to ground at every output pin (checks.rs) */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'dnet') return null;
  try { return [...new Set(parseNet(String(part.p?.net ?? ''), part.pins.length).dac.map(a => a.pin))].map(k => [k, -1]); } catch { return []; }
}
