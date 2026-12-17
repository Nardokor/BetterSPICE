// The behavioural source of crates/bs-engine/src/devices/bsrc.rs, line for line: SPICE's B source and E / G VALUE / TABLE
// elements of the vendor networks `bspice models equiv` writes. Pins: + -, the control pins the expression reads, one
// s+ s- pair per sensed current (ns). out = "i": the expression flows from + through the source to -; out = "v": V(+) - V(-)
// = expression. The grammar, the precedence and ngspice's numbers (a / b by b +- 1e-32, a negative base only with an
// integer exponent, u(0) = 0.5, ln(0) = -1e99, pwl() continuing its end segments) are bsrc.rs's: see that file.
import type { BscPart } from '../../types';
import { Dev, nv, at, row, stI, type Ctx, type ParamSpec } from '../devices';
import type { DevCtor } from './index';

const MAX_OPS = 20000, MAX_VARS = 64, BIG = 1e300;
/** bsrc.rs DIV_SLOPE_FLOOR: the smallest divisor a division's slope is taken at. The value keeps ngspice's PTdivide
 *  (1 / 0 = 1e32), but a slope of 1e32 on a node row next to the circuit's ohms cancels in double precision and reads
 *  as a singular matrix (Vishay's voltage-driven NTC: G_G5 RP RN VALUE {V(RP,RN)/V(AOUT)} with AOUT = 0). */
const DIV_SLOPE_FLOOR = 1e-9;
/** bsrc.rs DIV_SLOPE_MAX: the largest slope at a divisor under the floor, bounds 1 / DIV_SLOPE_FLOOR (a little under 1e9) */
const DIV_SLOPE_MAX = 1 / DIV_SLOPE_FLOOR;
/** bsrc.rs div_slope_den: the divisor the slopes are taken at (b itself away from the floor) */
const divSlopeDen = (b: number) => (Math.abs(b) < DIV_SLOPE_FLOOR ? (b < 0 ? -DIV_SLOPE_FLOOR : DIV_SLOPE_FLOOR) : b);

type F1 = 'abs' | 'sqrt' | 'exp' | 'expl' | 'ln' | 'log10' | 'sin' | 'cos' | 'tan' | 'asin' | 'acos' | 'atan' | 'sinh' | 'cosh' | 'tanh' | 'asinh' | 'acosh' | 'atanh' | 'floor' | 'ceil' | 'int' | 'nint' | 'sgn' | 'u' | 'uramp' | 'neg' | 'not';
type F2 = '+' | '-' | '*' | '/' | '^' | 'min' | 'max' | '<' | '>' | '<=' | '>=' | '==' | '!=' | '&&' | '||';
type Node =
  | { k: 'num'; v: number }
  | { k: 'v'; a: number; b: number | null }
  | { k: 'i'; s: number }
  | { k: 'time' }
  | { k: 'f1'; f: F1; a: Node }
  | { k: 'f2'; f: F2; a: Node; b: Node }
  | { k: 'cond'; c: Node; a: Node; b: Node }
  | { k: 'pwl'; x: Node; pts: [number, number][] };
type Tok = { t: 'num'; v: number } | { t: 'id'; v: string } | { t: 'op'; v: string } | { t: '(' } | { t: ')' } | { t: ',' };

function lex(s: string): Tok[] {
  const out: Tok[] = [];
  let i = 0;
  const digit = (ch: string | undefined) => ch !== undefined && ch >= '0' && ch <= '9';
  const alpha = (ch: string | undefined) => ch !== undefined && /[A-Za-z_]/.test(ch);
  while (i < s.length) {
    const ch = s[i];
    if (/\s/.test(ch)) { i++; continue; }
    if (digit(ch) || (ch === '.' && digit(s[i + 1]))) {
      const st = i;
      while (i < s.length && (digit(s[i]) || s[i] === '.')) i++;
      if (i < s.length && (s[i] === 'e' || s[i] === 'E')) {
        let j = i + 1;
        if (j < s.length && (s[j] === '+' || s[j] === '-')) j++;
        if (digit(s[j])) { i = j; while (digit(s[i])) i++; }
      }
      const t = s.slice(st, i);
      // Rust's f64 parse: digits with at most one point and an exponent
      if (!/^(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(t)) throw new Error(`the number \`${t}\` does not read`);
      out.push({ t: 'num', v: parseFloat(t) });
      if (alpha(s[i])) throw new Error(`a letter after the number \`${t}\` (the expression takes plain numbers)`);
      continue;
    }
    if (alpha(ch)) {
      const st = i;
      while (i < s.length && /[A-Za-z0-9_]/.test(s[i])) i++;
      out.push({ t: 'id', v: s.slice(st, i).toLowerCase() });
      continue;
    }
    const two = s.slice(i, i + 2);
    if (['**', '<=', '>=', '==', '!=', '&&', '||'].includes(two)) { out.push({ t: 'op', v: two === '**' ? '^' : two }); i += 2; continue; }
    if (ch === '(') out.push({ t: '(' });
    else if (ch === ')') out.push({ t: ')' });
    else if (ch === ',') out.push({ t: ',' });
    else if ('+-*/^<>!?:'.includes(ch)) out.push({ t: 'op', v: ch });
    else throw new Error(`the character \`${ch}\``);
    i++;
  }
  return out;
}

const F1_NAMES: Record<string, F1> = { abs: 'abs', sqrt: 'sqrt', exp: 'exp', expl: 'expl', ln: 'ln', log: 'ln', log10: 'log10', sin: 'sin', cos: 'cos', tan: 'tan', asin: 'asin', acos: 'acos', atan: 'atan', sinh: 'sinh', cosh: 'cosh', tanh: 'tanh', asinh: 'asinh', acosh: 'acosh', atanh: 'atanh', floor: 'floor', ceil: 'ceil', int: 'int', nint: 'nint', sgn: 'sgn', u: 'u', uramp: 'uramp' };

class Parser {
  k = 0; depth = 0;
  constructor(private t: Tok[]) {}
  peek(): Tok | undefined { return this.t[this.k]; }
  isOp(o: string) { const p = this.peek(); return p !== undefined && p.t === 'op' && p.v === o; }
  eat(o: string) { if (!this.isOp(o)) throw new Error(`\`${o}\` expected`); this.k++; }
  expr(): Node {
    if (++this.depth > 200) throw new Error('the expression is nested too deep');
    const c = this.or();
    let r = c;
    if (this.isOp('?')) { this.k++; const a = this.expr(); this.eat(':'); const b = this.expr(); r = { k: 'cond', c, a, b }; }
    this.depth--;
    return r;
  }
  bin(ops: string[], next: () => Node): Node {
    let l = next();
    for (;;) {
      const o = ops.find(x => this.isOp(x));
      if (o === undefined) return l;
      this.k++;
      l = { k: 'f2', f: o as F2, a: l, b: next() };
    }
  }
  or(): Node { return this.bin(['||'], () => this.and()); }
  and(): Node { return this.bin(['&&'], () => this.eq()); }
  eq(): Node { return this.bin(['==', '!='], () => this.rel()); }
  rel(): Node { return this.bin(['<=', '>=', '<', '>'], () => this.add()); }
  add(): Node { return this.bin(['+', '-'], () => this.mul()); }
  mul(): Node { return this.bin(['*', '/'], () => this.unary()); }
  unary(): Node {
    if (this.isOp('-')) { this.k++; return { k: 'f1', f: 'neg', a: this.unary() }; }
    if (this.isOp('+')) { this.k++; return this.unary(); }
    if (this.isOp('!')) { this.k++; return { k: 'f1', f: 'not', a: this.unary() }; }
    return this.pow();
  }
  pow(): Node {
    let l = this.atom();
    while (this.isOp('^')) {
      this.k++;
      const r = this.isOp('-') || this.isOp('+') || this.isOp('!') ? this.unaryAtom() : this.atom();
      l = { k: 'f2', f: '^', a: l, b: r };
    }
    return l;
  }
  unaryAtom(): Node {
    if (this.isOp('-')) { this.k++; return { k: 'f1', f: 'neg', a: this.unaryAtom() }; }
    if (this.isOp('+')) { this.k++; return this.unaryAtom(); }
    if (this.isOp('!')) { this.k++; return { k: 'f1', f: 'not', a: this.unaryAtom() }; }
    return this.atom();
  }
  args(): Node[] {
    if (this.peek()?.t !== '(') throw new Error('`(` expected');
    this.k++;
    const a: Node[] = [];
    if (this.peek()?.t === ')') { this.k++; return a; }
    for (;;) {
      a.push(this.expr());
      const p = this.peek();
      if (p?.t === ',') this.k++;
      else if (p?.t === ')') { this.k++; return a; }
      else throw new Error('`,` or `)` expected');
    }
  }
  static index(n: Node): number {
    if (n.k === 'num' && n.v >= 0 && Number.isInteger(n.v) && n.v < 1e6) return n.v;
    throw new Error('v() and i() take pin / branch numbers');
  }
  atom(): Node {
    const t = this.peek();
    if (t === undefined) throw new Error('the expression ends early');
    this.k++;
    if (t.t === 'num') return { k: 'num', v: t.v };
    if (t.t === '(') { const e = this.expr(); if (this.peek()?.t !== ')') throw new Error('`)` expected'); this.k++; return e; }
    if (t.t !== 'id') throw new Error(`\`${JSON.stringify(t)}\` where an operand belongs`);
    const id = t.v;
    if (id === 'time') return { k: 'time' };
    // the constants of ngspice-47's B source (checked on the dll: V=2*pi*e gives 17.0794684), as a name without `(`
    if (this.peek()?.t !== '(' && (id === 'pi' || id === 'e')) return { k: 'num', v: id === 'pi' ? Math.PI : Math.E };
    const a = this.args(), n = a.length;
    const one = (f: F1): Node => { if (n !== 1) throw new Error(`${id}() takes one argument`); return { k: 'f1', f, a: a[0] }; };
    const two = (f: F2): Node => { if (n !== 2) throw new Error(`${id}() takes two arguments`); return { k: 'f2', f, a: a[0], b: a[1] }; };
    if (id === 'v') {
      if (n === 1) return { k: 'v', a: Parser.index(a[0]), b: null };
      if (n === 2) return { k: 'v', a: Parser.index(a[0]), b: Parser.index(a[1]) };
      throw new Error('v() takes one or two pins');
    }
    if (id === 'i' && n === 1) return { k: 'i', s: Parser.index(a[0]) };
    if (id in F1_NAMES) return one(F1_NAMES[id]);
    if (id === 'min') return two('min');
    if (id === 'max') return two('max');
    if (id === 'pow' || id === 'pwr') return two('^');
    if (id === 'if' && n === 3) return { k: 'cond', c: a[0], a: a[1], b: a[2] };
    if (id === 'limit' && n === 3) {
      const [x, lo, hi] = a;
      return { k: 'f2', f: 'min', a: { k: 'f2', f: 'max', a: x, b: { k: 'f2', f: 'min', a: lo, b: hi } }, b: { k: 'f2', f: 'max', a: lo, b: hi } };
    }
    if (id === 'pwl' && n >= 3 && n % 2 === 1) {
      const pts: [number, number][] = [];
      for (let j = 1; j < n; j += 2) {
        const px = numOf(a[j]), py = numOf(a[j + 1]);
        if (px === null || py === null) throw new Error('pwl() takes number points');
        pts.push([px, py]);
      }
      for (let j = 1; j < pts.length; j++) if (!(pts[j - 1][0] < pts[j][0])) throw new Error('the pwl() points must be in ascending x');
      return { k: 'pwl', x: a[0], pts };
    }
    throw new Error(`the function \`${id}\` with ${n} argument${n === 1 ? '' : 's'}`);
  }
}

function numOf(n: Node): number | null {
  if (n.k === 'num') return n.v;
  if (n.k === 'f1' && n.f === 'neg') { const x = numOf(n.a); return x === null ? null : -x; }
  return null;
}

export function parseExpr(s: string): Node {
  const t = lex(s);
  if (!t.length) throw new Error('the expression is empty');
  const p = new Parser(t);
  const e = p.expr();
  if (p.k !== t.length) throw new Error(`text after the end of the expression (\`${JSON.stringify(t[p.k])}\`)`);
  return e;
}

type Op = { o: 'num'; v: number } | { o: 'var'; k: number } | { o: 'time' } | { o: 'f1'; f: F1 } | { o: 'f2'; f: F2 } | { o: 'cond' } | { o: 'pwl'; pts: [number, number][] };
export interface Prog { pins: number[]; senses: number; ops: Op[]; usesTime: boolean }

/** bsrc.rs Prog::compile */
export function compileExpr(src: string, npins: number, ns: number): Prog {
  const n = parseExpr(src);
  const pins: number[] = [], ops: Op[] = [], senses: number[] = [];
  let usesTime = false;
  const varPin = (p: number) => { let k = pins.indexOf(p); if (k < 0) { pins.push(p); k = pins.length - 1; } return k; };
  const emit = (e: Node): void => {
    switch (e.k) {
      case 'num': ops.push({ o: 'num', v: e.v }); break;
      case 'v': ops.push({ o: 'var', k: varPin(e.a) }); if (e.b !== null) { ops.push({ o: 'var', k: varPin(e.b) }); ops.push({ o: 'f2', f: '-' }); } break;
      case 'i': senses.push(e.s); ops.push({ o: 'var', k: -1 - e.s }); break;
      case 'time': usesTime = true; ops.push({ o: 'time' }); break;
      case 'f1': emit(e.a); ops.push({ o: 'f1', f: e.f }); break;
      case 'f2': emit(e.a); emit(e.b); ops.push({ o: 'f2', f: e.f }); break;
      case 'cond': emit(e.c); emit(e.a); emit(e.b); ops.push({ o: 'cond' }); break;
      case 'pwl': emit(e.x); ops.push({ o: 'pwl', pts: e.pts }); break;
    }
  };
  emit(n);
  const ctlEnd = npins - 2 * ns;
  if (ctlEnd < 0) throw new Error('more sense branches than pins');
  const over = pins.find(k => k >= ctlEnd);
  if (over !== undefined) throw new Error(`v(${over}) refers past the control pins (the part has ${npins} pins, ${ns} sense branch${ns === 1 ? '' : 'es'})`);
  const so = senses.find(s => s >= ns);
  if (so !== undefined) throw new Error(`i(${so}) refers past the ${ns} sense branch${ns === 1 ? '' : 'es'}`);
  const np = pins.length;
  for (const op of ops) if (op.o === 'var' && op.k < 0) op.k = np + (-1 - op.k);
  if (ops.length > MAX_OPS) throw new Error(`${ops.length} operations (${MAX_OPS} are handled)`);
  if (np + ns > MAX_VARS) throw new Error(`${np + ns} variables (${MAX_VARS} are handled)`);
  return { pins, senses: ns, ops, usesTime };
}

const fin = (x: number) => (Number.isNaN(x) ? 0 : Math.min(Math.max(x, -BIG), BIG));
const sgn = (a: number) => (a > 0 ? 1 : a < 0 ? -1 : 0);
/** round half to even (ngspice nint) */
function nint(x: number): number { const r = Math.round(x); return Math.abs(x - Math.trunc(x)) === 0.5 ? 2 * Math.round(x / 2) : r; }
function power(x: number, y: number): [number, number, number] {
  if (x > 0) { const v = Math.pow(x, y); return [v, y * Math.pow(x, y - 1), v * Math.log(x)]; }
  if (x === 0) { if (y > 0) return [0, y === 1 ? 1 : 0, 0]; return [y === 0 ? 1 : 0, 0, 0]; }
  const r = Math.round(y);
  // within 4.5e-11 of an integer (measured on the dll, bsrc.rs power)
  if (Math.abs(y - r) <= 4.5e-11) return [Math.pow(x, r), r * Math.pow(x, r - 1), 0];
  return [0, 0, 0];
}
function pwl(p: [number, number][], x: number): [number, number] {
  if (p.length === 1) return [p[0][1], 0];
  const n = p.length;
  let k: number;
  if (x <= p[0][0]) k = 0;
  else if (x >= p[n - 1][0]) k = n - 2;
  else { let lo = 0, hi = n - 1; while (hi - lo > 1) { const m = (lo + hi) >> 1; if (p[m][0] <= x) lo = m; else hi = m; } k = lo; }
  const [x0, y0] = p[k], [x1, y1] = p[k + 1];
  const s = (y1 - y0) / (x1 - x0);
  return [y0 + s * (x - x0), s];
}
function f1(f: F1, a: number): [number, number] {
  switch (f) {
    case 'neg': return [-a, -1];
    case 'not': return [a === 0 ? 1 : 0, 0];
    case 'abs': return [Math.abs(a), sgn(a)];
    case 'sqrt': if (a > 0) { const s = Math.sqrt(a); return [s, 0.5 / s]; } return [0, 0];
    case 'exp': { const v = Math.exp(Math.min(a, 700)); return [v, a > 700 ? 0 : v]; }
    // ngspice's exp in its LTspice compatibility (Simulate's mode): exp(14) (1 + x - 14) above 14
    case 'expl': { if (a > 14) { const e = Math.exp(14); return [e * (1 + a - 14), e]; } const v = Math.exp(a); return [v, v]; }
    case 'ln': return a > 0 ? [Math.log(a), 1 / a] : [-1e99, 0];
    case 'log10': return a > 0 ? [Math.log10(a), 1 / (a * Math.LN10)] : [-1e99, 0];
    case 'sin': return [Math.sin(a), Math.cos(a)];
    case 'cos': return [Math.cos(a), -Math.sin(a)];
    case 'tan': { const t = Math.tan(a); return [t, 1 + t * t]; }
    case 'asin': return Math.abs(a) < 1 ? [Math.asin(a), 1 / Math.sqrt(1 - a * a)] : [Math.asin(Math.min(Math.max(a, -1), 1)), 0];
    case 'acos': return Math.abs(a) < 1 ? [Math.acos(a), -1 / Math.sqrt(1 - a * a)] : [Math.acos(Math.min(Math.max(a, -1), 1)), 0];
    case 'atan': return [Math.atan(a), 1 / (1 + a * a)];
    case 'sinh': { const b = Math.min(Math.max(a, -700), 700); return [Math.sinh(b), Math.cosh(b)]; }
    case 'cosh': { const b = Math.min(Math.max(a, -700), 700); return [Math.cosh(b), Math.sinh(b)]; }
    case 'tanh': { const t = Math.tanh(a); return [t, 1 - t * t]; }
    case 'asinh': return [Math.asinh(a), 1 / Math.sqrt(a * a + 1)];
    case 'acosh': return a > 1 ? [Math.acosh(a), 1 / Math.sqrt(a * a - 1)] : [0, 0];
    case 'atanh': return Math.abs(a) < 1 ? [Math.atanh(a), 1 / (1 - a * a)] : [a > 0 ? BIG : -BIG, 0];
    case 'floor': return [Math.floor(a), 0];
    case 'ceil': return [Math.ceil(a), 0];
    case 'int': return [Math.trunc(a), 0];
    case 'nint': return [nint(a), 0];
    case 'sgn': return [sgn(a), 0];
    case 'u': return [a > 0 ? 1 : a < 0 ? 0 : 0.5, 0];
    case 'uramp': return a > 0 ? [a, 1] : [0, 0];
  }
}
function f2(f: F2, a: number, b: number): [number, number, number] {
  const B = (c: boolean): [number, number, number] => [c ? 1 : 0, 0, 0];
  switch (f) {
    case '+': return [a + b, 1, 1];
    case '-': return [a - b, 1, -1];
    case '*': return [a * b, b, a];
    case '/': {
      // bsrc.rs F2::Div: the value is ngspice's PTdivide (b +- 1e-32); the slopes are taken at the 1 nV floor and kept
      // within DIV_SLOPE_MAX when |b| is under it (a nonzero numerator over a zero divisor gives -a/1e-18 unclamped)
      const d = b >= 0 ? b + 1e-32 : b - 1e-32, q = a / d, ds = divSlopeDen(b), db = -a / (ds * ds);
      return [q, 1 / ds, Math.abs(b) < DIV_SLOPE_FLOOR ? Math.min(Math.max(db, -DIV_SLOPE_MAX), DIV_SLOPE_MAX) : db];
    }
    case '^': return power(a, b);
    case 'min': return a <= b ? [a, 1, 0] : [b, 0, 1];
    case 'max': return a >= b ? [a, 1, 0] : [b, 0, 1];
    case '<': return B(a < b);
    case '>': return B(a > b);
    case '<=': return B(a <= b);
    case '>=': return B(a >= b);
    case '==': return B(a === b);
    case '!=': return B(a !== b);
    case '&&': return B(a !== 0 && b !== 0);
    case '||': return B(a !== 0 || b !== 0);
  }
}

/** bsrc.rs eval: the value at the variables x and time t, the gradient into grad */
export function evalProg(p: Prog, x: ArrayLike<number>, t: number, grad: number[]): number {
  const nv = p.pins.length + p.senses;
  const st: number[] = [];
  const gs: number[] = [];
  for (const op of p.ops) {
    switch (op.o) {
      case 'num': st.push(op.v); for (let j = 0; j < nv; j++) gs.push(0); break;
      case 'var': { st.push(x[op.k]); const b = gs.length; for (let j = 0; j < nv; j++) gs.push(0); gs[b + op.k] = 1; break; }
      case 'time': st.push(t); for (let j = 0; j < nv; j++) gs.push(0); break;
      case 'f1': {
        const k = st.length - 1, [v, d] = f1(op.f, st[k]);
        st[k] = v;
        for (let j = k * nv; j < (k + 1) * nv; j++) gs[j] = fin(gs[j] * d);
        break;
      }
      case 'f2': {
        const k = st.length - 2, [v, da, db] = f2(op.f, st[k], st[k + 1]);
        st[k] = v; st.pop();
        for (let j = 0; j < nv; j++) gs[k * nv + j] = fin(da * gs[k * nv + j] + db * gs[(k + 1) * nv + j]);
        gs.length = (k + 1) * nv;
        break;
      }
      case 'cond': {
        const k = st.length - 3, pick = st[k] !== 0 ? k + 1 : k + 2;
        st[k] = st[pick]; st.length = k + 1;
        for (let j = 0; j < nv; j++) gs[k * nv + j] = gs[pick * nv + j];
        gs.length = (k + 1) * nv;
        break;
      }
      case 'pwl': {
        const k = st.length - 1, [v, d] = pwl(op.pts, st[k]);
        st[k] = v;
        for (let j = k * nv; j < (k + 1) * nv; j++) gs[j] = fin(gs[j] * d);
        break;
      }
    }
  }
  for (let j = 0; j < nv; j++) grad[j] = gs[j];
  return fin(st[0]);
}

/** bsrc.rs BSrc */
class BSrc extends Dev {
  spec: ParamSpec = { out: { def: 'i', str: true }, expr: { def: '', str: true }, ns: { def: 0 } };
  nl = true; iter = true;
  prog: Prog = { pins: [], senses: 0, ops: [{ o: 'num', v: 0 }], usesTime: false };
  volt = false; ns = 0;
  xl: number[] = []; g: number[] = []; tl = 0;
  setup() {
    const p = this.part.p ?? {};
    const out = String(p.out ?? 'i').trim().toLowerCase();
    this.ns = Math.min(64, Math.max(0, Math.round(Number(p.ns ?? 0)) || 0));
    const bad = (m: string) => { this.loadDiags = [{ code: 'E_PARAM', message: `${this.id} (bsrc): ${m}.`, fix: 'Write expr in the grammar of DEVICES.md (bsrc), out = "v" or "i".', severity: 'error' }]; this.fatal = { code: 'E_PARAM', message: `${this.id} (bsrc): ${m}.`, fix: 'Write expr in the grammar of DEVICES.md (bsrc), out = "v" or "i".' }; };
    if (out !== 'v' && out !== 'i') { bad('out must be "v" or "i"'); return; }
    this.volt = out === 'v';
    if (this.n.length < 2 + 2 * this.ns) { bad(`${this.n.length} pins for the output and ${this.ns} sense branches`); return; }
    if (typeof p.expr !== 'string') { bad('has no expr'); return; }
    try { this.prog = compileExpr(p.expr, this.n.length, this.ns); } catch (e) { bad(`the expression does not read: ${(e as Error).message}`); return; }
    const nvars = this.prog.pins.length + this.ns;
    this.xl = new Array(nvars).fill(0);
    this.g = new Array(nvars).fill(0);
    // the sense branches first, then the output branch (out = v)
    this.nBranch = this.ns + (this.volt ? 1 : 0);
  }
  private vars(c: Ctx, out: number[]) {
    const np = this.prog.pins.length;
    for (let k = 0; k < np; k++) out[k] = nv(c, this.n[this.prog.pins[k]]);
    for (let k = 0; k < this.ns; k++) out[np + k] = c.x[this.br + k];
  }
  private senseRows(k: number): [number, number] { const b = this.n.length - 2 * this.ns; return [row(this.n[b + 2 * k]), row(this.n[b + 2 * k + 1])]; }
  stampA(c: Ctx) {
    const [p, m] = [row(this.n[0]), row(this.n[1])];
    if (this.volt) { const ro = this.br + this.ns; at(c, p, ro, 1); at(c, m, ro, -1); at(c, ro, p, 1); at(c, ro, m, -1); }
    for (let k = 0; k < this.ns; k++) { const [sp, sm] = this.senseRows(k), rs = this.br + k; at(c, sp, rs, 1); at(c, sm, rs, -1); at(c, rs, sp, 1); at(c, rs, sm, -1); }
  }
  stampNL(c: Ctx) {
    const f = evalProg(this.prog, this.xl, this.tl = c.t, this.g);
    let c0 = f;
    for (let k = 0; k < this.g.length; k++) c0 -= this.g[k] * this.xl[k];
    const np = this.prog.pins.length;
    const col = (k: number) => (k < np ? row(this.n[this.prog.pins[k]]) : this.br + (k - np));
    if (this.volt) {
      const ro = this.br + this.ns;
      c.z[ro] += c0;
      for (let k = 0; k < this.g.length; k++) at(c, ro, col(k), -this.g[k]);
    } else {
      const [p, m] = [row(this.n[0]), row(this.n[1])];
      stI(c, this.n[0], this.n[1], c0);
      for (let k = 0; k < this.g.length; k++) { at(c, p, col(k), this.g[k]); at(c, m, col(k), -this.g[k]); }
    }
  }
  update(c: Ctx) {
    const x = new Array(this.xl.length).fill(0);
    this.vars(c, x);
    let d = 0;
    for (let k = 0; k < x.length; k++) { d = Math.max(d, Math.abs(x[k] - this.xl[k]) - 1e-9 - 1e-6 * Math.abs(x[k])); this.xl[k] = x[k]; }
    return d > 0 ? d : 0;
  }
  accept(c: Ctx) {
    const x = new Array(this.xl.length).fill(0);
    this.vars(c, x);
    const g = new Array(this.xl.length).fill(0);
    const i = this.volt ? c.x[this.br + this.ns] : evalProg(this.prog, x, c.t, g);
    this.pinI = this.n.map(() => 0);
    this.pinI[0] = i; this.pinI[1] = -i;
    const b = this.n.length - 2 * this.ns;
    for (let k = 0; k < this.ns; k++) { const s = c.x[this.br + k]; this.pinI[b + 2 * k] = s; this.pinI[b + 2 * k + 1] = -s; }
  }
}

export const DEVICES: Record<string, DevCtor> = { bsrc: BSrc as unknown as DevCtor };
export const DISCRETE: string[] = [];
/** checks.rs dc_info for bsrc: out = v joins + and -, every sense pair is a 0 V branch; the control pins draw nothing */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'bsrc') return null;
  const n = part.pins.length, ns = Math.min(Math.max(0, Math.round(Number(part.p?.ns ?? 0)) || 0), Math.floor(Math.max(0, n - 2) / 2));
  const g: number[][] = [];
  if (String(part.p?.out ?? 'i').trim().toLowerCase() === 'v') g.push([0, 1]);
  for (let k = 0; k < ns; k++) g.push([n - 2 * ns + 2 * k, n - 2 * ns + 2 * k + 1]);
  return g;
}
