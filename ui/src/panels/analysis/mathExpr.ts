// Waveform math: a typed expression over the run's signals, worked out in the browser from the
// run's real samples. Signals by name (V(OUT), I(RF), or a trace's own name), + - * / ^, numbers with SI suffixes, and the
// functions of the Templates menu. Every result carries its unit (V*A = W, d/dt of V = V/s). d/dt is the engine's own (engine/js/wavemath.ts).
// Pure functions, no DOM: the Math panel, the plot and the live scope all read them.
import { uniformGrid, spectrumOf, displayLevels } from '@/panels/scope/spectrum';
import { waveMathJson } from '@/engine/js/wavemath';
import type { BscMathRow } from '@/engine/types';

/** an operator of the engine (engine/js/wavemath.ts) on one series: ddt (second order on the run's uneven steps),
 *  avg and rms (running, from the first sample), db (20 log10 |x|, -400 dB floor) */
function engineOp(op: 'ddt' | 'avg' | 'rms' | 'db', t: ArrayLike<number>, v: ArrayLike<number>): Float64Array {
  if (t.length < 2) return op === 'db' ? Float64Array.from(v as ArrayLike<number>, x => (Math.abs(x) > 1e-20 ? 20 * Math.log10(Math.abs(x)) : -400)) : op === 'ddt' ? new Float64Array(t.length) : Float64Array.from(v as ArrayLike<number>, x => (op === 'rms' ? Math.abs(x) : x));
  const out = JSON.parse(waveMathJson(t, [{ name: 'V(MATHARG)', unit: 'V', values: v }], `${op}(V(MATHARG))`)) as { y: (number | null)[] };
  return Float64Array.from(out.y, y => (y === null ? NaN : y));
}

/* ------------------------------------------------------------ units */
export type Dim = Record<string, number>;
const BASE: Record<string, Dim> = { V: { V: 1 }, A: { A: 1 }, W: { V: 1, A: 1 }, 'Ω': { V: 1, A: -1 }, s: { s: 1 }, Hz: { s: -1 }, '': {} };
export const dimOf = (u: string): Dim => ({ ...(BASE[u] ?? { [u]: 1 }) });
const clean = (d: Dim): Dim => { const o: Dim = {}; for (const k of Object.keys(d)) if (Math.abs(d[k]) > 1e-9) o[k] = d[k]; return o; };
const mul = (a: Dim, b: Dim, sign = 1): Dim => { const o: Dim = { ...a }; for (const k of Object.keys(b)) o[k] = (o[k] ?? 0) + sign * b[k]; return clean(o); };
const same = (a: Dim, b: Dim) => { const x = clean(a), y = clean(b); const ks = new Set([...Object.keys(x), ...Object.keys(y)]); for (const k of ks) if (Math.abs((x[k] ?? 0) - (y[k] ?? 0)) > 1e-9) return false; return true; };
const pow = (a: Dim, p: number): Dim => { const o: Dim = {}; for (const k of Object.keys(a)) o[k] = a[k] * p; return clean(o); };
const SUP: Record<string, string> = { '2': '²', '3': '³', '-1': '⁻¹' };
/** the unit as text: W, Ω, V/s, A·s, V² ... */
export function unitText(d: Dim): string {
  const c = clean(d), ks = Object.keys(c);
  if (!ks.length) return '';
  if (same(c, BASE.W)) return 'W';
  if (same(c, BASE['Ω'])) return 'Ω';
  if (same(c, BASE.Hz)) return 'Hz';
  const f = (k: string, e: number) => k + (e === 1 ? '' : SUP[String(e)] ?? `^${e}`);
  const top = ks.filter(k => c[k] > 0).sort().map(k => f(k, c[k])), bot = ks.filter(k => c[k] < 0).sort().map(k => f(k, -c[k]));
  const t = top.length ? top.join('·') : '1';
  return bot.length ? `${t}/${bot.join('·')}` : t;
}

/* ------------------------------------------------------------ what a row can use */
export interface Sig { name: string; unit: string; values: ArrayLike<number>; /** the unit as dimensions, for a math trace (its text unit is only for show) */ dim?: Dim; /** the probe's own name (INP), when the user gave it one */ shown?: string }
export interface Env { t: ArrayLike<number>; sigs: Sig[]; /** the FFT pane's window and unit */ fft?: { window: string; unit: 'dBV' | 'Vrms' } }

/** the names a signal answers to: its own, and V(NAME) / I(NAME) (LTspice style), case does not matter. A probe the
 *  user named (INP) answers to that name first: INP, V(INP). Runs of spaces count as one. */
export function aliases(s: Sig): string[] {
  const one = (x: string) => x.trim().replace(/\s+/g, ' ');
  const n = one(s.name), up = n.toUpperCase();
  const own = s.shown ? one(s.shown).toUpperCase() : '';
  const named = own && own !== up ? [own, ...(s.unit === 'V' ? [`V(${own})`] : s.unit === 'A' ? [`I(${own})`] : [])] : [];
  const m = /^([VI])\((.+)\)$/i.exec(n);
  if (m) return [...new Set([...named, `${m[1].toUpperCase()}(${m[2].toUpperCase()})`])];
  const out = [...named, up];
  const q = /^(?:Q\s+)?(.+)$/.exec(up)?.[1] ?? up;
  const bare = q.replace(/^[VI]\s+/, '');
  if (s.unit === 'V') out.push(`V(${bare})`);
  else if (s.unit === 'A') out.push(`I(${bare})`);
  return [...new Set(out)];
}
/** every name the expression field offers for signal references */
export const signalNames = (sigs: Sig[]) => [...new Set(sigs.flatMap(s => aliases(s).filter(a => /^[VI]\(/.test(a))))];

/* ------------------------------------------------------------ the language */
export interface FnInfo { name: string; sig: string; unit: string; tip: string; later?: boolean; fft?: boolean }
/** the functions, in the order the autocomplete lists them (tier 1; tier 2 shown greyed with "later") */
export const FUNCTIONS: FnInfo[] = [
  { name: 'd/dt', sig: 'd/dt(x)', unit: 'x per s', tip: 'Derivative, per second' },
  { name: 'integ', sig: 'integ(x, start)', unit: 'x·s', tip: 'Integral from the start of the run, start value optional' },
  { name: 'abs', sig: 'abs(x)', unit: 'x', tip: 'Absolute value' },
  { name: 'sqrt', sig: 'sqrt(x)', unit: '√x', tip: 'Square root' },
  { name: 'square', sig: 'square(x)', unit: 'x²', tip: 'x times x' },
  { name: 'rms', sig: 'rms(x, window)', unit: 'x', tip: 'RMS from the start, or over a sliding window: rms(V(OUT), 1m)' },
  { name: 'avg', sig: 'avg(x)', unit: 'x', tip: 'Average from the start of the run' },
  { name: 'db', sig: 'dB(x)', unit: 'dB', tip: '20 log10 of the magnitude, in dB' },
  { name: 'lp', sig: 'lp(x, fc)', unit: 'x', tip: 'First-order low-pass at fc hertz' },
  { name: 'fft', sig: 'FFT(x)', unit: 'dBx', tip: 'Spectrum in dB: a pane of its own with a frequency axis', fft: true },
  { name: 'xy', sig: 'xy(a, b)', unit: 'b vs a', tip: 'b against a: a pane of its own with a on the x axis' },
  { name: 'min', sig: 'min(a, b)', unit: 'a', tip: 'The lower of two traces' },
  { name: 'max', sig: 'max(a, b)', unit: 'a', tip: 'The higher of two traces' },
  { name: 'exp', sig: 'exp(x)', unit: '', tip: 'e to the power x' },
  { name: 'ln', sig: 'ln(x)', unit: '', tip: 'Natural logarithm' },
  { name: 'log10', sig: 'log10(x)', unit: '', tip: 'Logarithm base 10' },
  { name: 'pow', sig: 'pow(x, n)', unit: 'xⁿ', tip: 'x to the power n' },
  { name: 'sin', sig: 'sin(x)', unit: '', tip: 'Sine, x in radians' },
  { name: 'cos', sig: 'cos(x)', unit: '', tip: 'Cosine, x in radians' },
  { name: 'hp', sig: 'hp(x, fc)', unit: 'x', tip: 'High-pass filter', later: true },
  { name: 'bp', sig: 'bp(x, f1, f2)', unit: 'x', tip: 'Band-pass filter', later: true },
  { name: 'env', sig: 'env(x)', unit: 'x', tip: 'Envelope', later: true },
];

export interface Template { id: string; label: string; expr: string; unit: string; tip: string }
/** the Templates menu: each fills a new row (A and B are replaced by the picked trace, or left to type) */
export const TEMPLATES: Template[] = [
  { id: 'sub', label: 'A − B', expr: 'V(OUT)-V(IN)', unit: 'V', tip: 'Difference of two traces' },
  { id: 'pow', label: 'A × B (power)', expr: 'V(OUT)*I(RF)', unit: 'W', tip: 'Voltage times current' },
  { id: 'ddt', label: 'd/dt', expr: 'd/dt(V(OUT))', unit: 'V/s', tip: 'Slope of a trace' },
  { id: 'int', label: 'Integral', expr: 'integ(I(RF))', unit: 'A·s', tip: 'Area under a trace, from the start of the run' },
  { id: 'fft', label: 'FFT', expr: 'FFT(V(OUT))', unit: 'dBV', tip: 'Spectrum of a trace, in a pane of its own' },
  { id: 'lp', label: 'Low-pass', expr: 'lp(V(OUT), 5k)', unit: 'V', tip: 'First-order low-pass at 5 kHz' },
  { id: 'abs', label: 'Absolute value', expr: 'abs(V(OUT))', unit: 'V', tip: 'Rectified trace' },
  { id: 'rms', label: 'RMS window', expr: 'rms(V(OUT), 1m)', unit: 'V', tip: 'RMS over a sliding 1 ms window' },
];

/* ------------------------------------------------------------ tokens and parse */
type Tok = { k: 'num' | 'id' | 'op' | 'end'; s: string; at: number; v?: number };
const SI: Record<string, number> = { f: 1e-15, p: 1e-12, n: 1e-9, u: 1e-6, 'µ': 1e-6, m: 1e-3, k: 1e3, meg: 1e6, M: 1e6, g: 1e9, G: 1e9, t: 1e12, T: 1e12 };
export class MathError extends Error { at: number; constructor(msg: string, at = 0) { super(msg); this.at = at; } }

function lex(src: string): Tok[] {
  const out: Tok[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (/\s/.test(c)) { i++; continue; }
    const rest = src.slice(i);
    let m = /^(\d+\.?\d*|\.\d+)(e[+-]?\d+)?(meg|[fpnuµmkMgGtT])?([a-zA-Z]*)/.exec(rest);
    if (m && /[0-9.]/.test(c)) {
      const base = parseFloat(m[1] + (m[2] ?? '')), mult = m[3] ? SI[m[3]] ?? 1 : 1;
      // a unit word after the number (1ms, 5kHz) is allowed and ignored; anything else glued to a number is an error
      if (m[4] && !/^(s|hz|v|a|ohm|f|h)$/i.test(m[4])) throw new MathError(`"${m[0]}" is not a number`, i);
      out.push({ k: 'num', s: m[0], at: i, v: base * mult }); i += m[0].length; continue;
    }
    if (rest.startsWith('d/dt')) { out.push({ k: 'id', s: 'd/dt', at: i }); i += 4; continue; }
    m = /^[A-Za-zµ_][A-Za-z0-9_.$#:]*/.exec(rest);
    if (m) { out.push({ k: 'id', s: m[0], at: i }); i += m[0].length; continue; }
    if ('+-*/^(),'.includes(c)) { out.push({ k: 'op', s: c, at: i }); i++; continue; }
    throw new MathError(`Unexpected "${c}"`, i);
  }
  out.push({ k: 'end', s: '', at: src.length });
  return out;
}

type Node =
  | { t: 'num'; v: number; at: number }
  | { t: 'sig'; fn: string; args: string[]; text: string; at: number }
  | { t: 'bin'; op: string; a: Node; b: Node; at: number }
  | { t: 'neg'; a: Node; at: number }
  | { t: 'call'; fn: string; args: Node[]; at: number };

function parse(toks: Tok[]): Node {
  let p = 0;
  const peek = () => toks[p], next = () => toks[p++];
  const isOp = (s: string) => peek().k === 'op' && peek().s === s;
  function expr(): Node {
    let a = term();
    while (isOp('+') || isOp('-')) { const o = next(); if (peek().k === 'end' || isOp(')')) throw new MathError(`A value is missing after ${o.s}`, o.at); a = { t: 'bin', op: o.s, a, b: term(), at: o.at }; }
    return a;
  }
  function term(): Node {
    let a = unary();
    while (isOp('*') || isOp('/')) { const o = next(); if (peek().k === 'end' || isOp(')')) throw new MathError(`A value is missing after ${o.s}`, o.at); a = { t: 'bin', op: o.s, a, b: unary(), at: o.at }; }
    return a;
  }
  function unary(): Node {
    if (isOp('-')) { const o = next(); return { t: 'neg', a: unary(), at: o.at }; }
    if (isOp('+')) { next(); return unary(); }
    const a = atom();
    if (isOp('^')) { const o = next(); return { t: 'bin', op: '^', a, b: unary(), at: o.at }; }
    return a;
  }
  function atom(): Node {
    const t = next();
    if (t.k === 'num') return { t: 'num', v: t.v!, at: t.at };
    if (t.k === 'end') throw new MathError('The expression ends too early', t.at);
    if (t.k === 'op' && t.s === '(') { const e = expr(); if (!isOp(')')) throw new MathError('A ) is missing', peek().at); next(); return e; }
    if (t.k === 'op') throw new MathError(`A value is missing before ${t.s}`, t.at);
    // an identifier: a call, a V()/I() reference, or a bare name
    if (isOp('(')) {
      next();
      const low = t.s.toLowerCase();
      if (low === 'v' || low === 'i') {
        // the words of a name keep one space between them: V(V3 PIN 1) is the probe "V V3 pin 1", not V(V3PIN1)
        const args: string[] = []; let text = '', end = -1;
        while (!isOp(')')) {
          const a = next();
          if (a.k === 'end') throw new MathError('A ) is missing', a.at);
          if (a.k === 'op' && a.s === ',') { args.push(text); text = ''; end = -1; continue; }
          if (text && a.at > end) text += ' ';
          text += a.s; end = a.at + a.s.length;
        }
        next(); args.push(text);
        if (!args[0]) throw new MathError(`${t.s.toUpperCase()}( ) needs a name: ${t.s.toUpperCase()}(OUT)`, t.at);
        return { t: 'sig', fn: low.toUpperCase(), args, text: `${low.toUpperCase()}(${args.join(',').toUpperCase()})`, at: t.at };
      }
      const args: Node[] = [];
      if (!isOp(')')) { args.push(expr()); while (isOp(',')) { next(); args.push(expr()); } }
      if (!isOp(')')) throw new MathError('A ) is missing', peek().at);
      next();
      return { t: 'call', fn: low, args, at: t.at };
    }
    return { t: 'sig', fn: '', args: [t.s], text: t.s.toUpperCase(), at: t.at };
  }
  const n = expr();
  if (peek().k !== 'end') throw new MathError(`Unexpected "${peek().s}"`, peek().at);
  return n;
}

/* ------------------------------------------------------------ evaluate */
/** an XY curve (the engine's xy): y against x at one sample index, in sample order */
export interface XyCurve { x: Float64Array; y: Float64Array; xUnit: string; yUnit: string; xName: string; yName: string }
export interface Val { u: Dim; v: Float64Array | number; /** a spectrum: the frequency axis of v */ f?: Float64Array; /** the unit of a spectrum, as text */ fu?: string; /** the levels of a spectrum */ y?: Float64Array; /** an XY curve: b against a, in sample order */ xy?: XyCurve }
const isArr = (v: Float64Array | number): v is Float64Array => typeof v !== 'number';
const lev = (n: number, a: Val, b: Val, f: (x: number, y: number) => number): Float64Array => {
  const o = new Float64Array(n), av = a.v, bv = b.v;
  for (let i = 0; i < n; i++) o[i] = f(isArr(av) ? av[i] : av, isArr(bv) ? bv[i] : bv);
  return o;
};

const lev1 = (a: Val, f: (x: number) => number): Float64Array | number => (isArr(a.v) ? Float64Array.from(a.v, f) : f(a.v));

function levenshtein(a: string, b: string) {
  const d: number[][] = Array.from({ length: a.length + 1 }, (_, i) => [i, ...Array(b.length).fill(0)]);
  for (let j = 1; j <= b.length; j++) d[0][j] = j;
  for (let i = 1; i <= a.length; i++) for (let j = 1; j <= b.length; j++) d[i][j] = Math.min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
  return d[a.length][b.length];
}
const nearest = (w: string, list: string[]) => { let best = '', bd = 1e9; for (const x of list) { const d = levenshtein(w.toUpperCase(), x.toUpperCase()); if (d < bd) { bd = d; best = x; } } return bd <= Math.max(2, Math.floor(w.length / 3)) ? best : ''; };

export interface Result {
  /** the unit as text ('' for a plain number) */ unit: string;
  /** samples on the run's time axis (a trace), unless fft is set */ values?: Float64Array;
  /** a spectrum: bins in Hz and levels */ fft?: { f: Float64Array; y: Float64Array; unit: string };
  /** an XY curve: a pane of its own with the first signal on the x axis */ xy?: XyCurve;
  /** the unit as dimensions */ dim?: Dim;
  /** the names of the signals it uses (the first decides its home pane in the live scope) */ uses: string[];
  /** a scalar answer (a constant expression) */ scalar?: number;
}

/** Work out one expression. Throws MathError with a message in plain words. */
export function evaluate(src: string, env: Env): Result {
  if (!src.trim()) throw new MathError('Type an expression: d/dt(V(OUT))');
  const ast = parse(lex(src));
  const n = env.t.length;
  const t = Float64Array.from(env.t as ArrayLike<number>);
  const uses: string[] = [];
  const names = signalNames(env.sigs), bare = env.sigs.flatMap(s => aliases(s));
  const find = (text: string): Sig | undefined => env.sigs.find(s => aliases(s).includes(text));
  const needArr = (x: Val, what: string, at: number): Float64Array => { if (!isArr(x.v)) throw new MathError(`${what} needs a signal, not a plain number`, at); return x.v; };
  const constNum = (x: Node, what: string): number => {
    if (x.t === 'num') return x.v;
    if (x.t === 'neg' && x.a.t === 'num') return -x.a.v;
    throw new MathError(`${what} must be a number: 1m or 5k`, x.at);
  };
  const dimless = (x: Val) => !Object.keys(clean(x.u)).length;

  function ev(nd: Node, top = false): Val {
    switch (nd.t) {
      case 'num': return { u: {}, v: nd.v };
      case 'neg': { const a = ev(nd.a); return { u: a.u, v: lev1(a, x => -x) }; }
      case 'sig': {
        // V(A,B): the difference of two nodes
        const get = (txt: string, kind: string): Sig => {
          const key = nd.fn ? `${kind}(${txt.toUpperCase()})` : txt.toUpperCase();
          const s = find(key);
          // a long run keeps its All signals on a coarser axis of their own (Waves.allT): never read them on the run's axis
          if (s && s.values.length !== n && s.values.length !== 1) throw new MathError(`${s.name} is not on this run's time axis`, nd.at);
          if (s) return s;
          if (!nd.fn) {
            if (key === 'TIME') return { name: 'time', unit: 's', values: t };
            if (key === 'PI') return { name: 'pi', unit: '', values: [Math.PI] };
            const sug = nearest(key, [...names, ...bare.filter(b => !/^[VI]\(/.test(b))]);
            throw new MathError(`Unknown signal ${txt}.${sug ? ` Did you mean ${sug}?` : ` Use V(name) or I(part): ${names[0] ?? 'V(OUT)'}.`}`, nd.at);
          }
          const sug = nearest(key, names);
          throw new MathError(`Unknown signal ${key}.${sug ? ` Did you mean ${sug}?` : ` This run has ${names.slice(0, 4).join(', ')}${names.length > 4 ? ' ...' : ''}.`}`, nd.at);
        };
        const kind = nd.fn;
        const a = get(nd.args[0], kind);
        uses.push(a.name);
        let vals = a.values;
        if (nd.args[1]) { const b = get(nd.args[1], kind); vals = Float64Array.from({ length: n }, (_, i) => Number(a.values[i]) - Number(b.values[i])); uses.push(b.name); }
        if (a.values.length === 1 && n > 1) return { u: a.dim ?? dimOf(a.unit), v: Number(a.values[0]) };
        return { u: a.dim ?? dimOf(a.unit), v: Float64Array.from({ length: n }, (_, i) => Number(vals[i])) };
      }
      case 'bin': {
        const a = ev(nd.a), b = ev(nd.b);
        if (a.f || b.f) throw new MathError('A spectrum cannot be used inside more math. Put FFT( ) around the whole expression.', nd.at);
        const sc = !isArr(a.v) && !isArr(b.v);
        if (nd.op === '+' || nd.op === '-') {
          // a plain number adds to anything, two traces need the same unit
          if (!dimless(a) && !dimless(b) && !same(a.u, b.u)) throw new MathError(`${nd.op === '+' ? 'Cannot add' : 'Cannot subtract'} ${unitText(a.u)} ${nd.op === '+' ? 'and' : 'and'} ${unitText(b.u)}: the units differ`, nd.at);
          const u = dimless(a) && !dimless(b) ? b.u : a.u, s = nd.op === '+' ? 1 : -1;
          return sc ? { u, v: (a.v as number) + s * (b.v as number) } : { u, v: lev(n, a, b, (x, y) => x + s * y) };
        }
        if (nd.op === '*') return sc ? { u: mul(a.u, b.u), v: (a.v as number) * (b.v as number) } : { u: mul(a.u, b.u), v: lev(n, a, b, (x, y) => x * y) };
        if (nd.op === '/') return sc ? { u: mul(a.u, b.u, -1), v: (a.v as number) / (b.v as number) } : { u: mul(a.u, b.u, -1), v: lev(n, a, b, (x, y) => (y === 0 ? NaN : x / y)) };
        // ^ : a constant power
        if (isArr(b.v)) throw new MathError('The power must be a number: ^2', nd.at);
        return { u: pow(a.u, b.v as number), v: lev1(a, x => Math.pow(x, b.v as number)) };
      }
      case 'call': {
        const fn = nd.fn === 'ddt' ? 'd/dt' : nd.fn === 'integral' ? 'integ' : nd.fn === 'log' ? 'log10' : nd.fn;
        const info = FUNCTIONS.find(f => f.name === fn);
        if (!info) {
          const sug = nearest(fn, FUNCTIONS.filter(f => !f.later).map(f => f.name));
          throw new MathError(`Unknown function ${nd.fn}.${sug ? ` Did you mean ${sug}?` : ''}`, nd.at);
        }
        if (info.later) throw new MathError(`${info.name}( ) comes in a later version`, nd.at);
        const want = (k: number, label?: string) => {
          if (nd.args.length < k) throw new MathError(`${fn === 'd/dt' ? 'd/dt' : fn}( ) needs ${label ?? (k === 1 ? 'one signal' : `${k} values`)}: ${info.sig}`, nd.at);
        };
        const arg = (k: number) => ev(nd.args[k]);
        switch (fn) {
          case 'd/dt': {
            want(1); if (nd.args.length > 1) throw new MathError('d/dt( ) takes one signal: d/dt(V(OUT))', nd.at);
            const a = arg(0), v = needArr(a, 'd/dt( )', nd.at);
            return { u: mul(a.u, { s: 1 }, -1), v: engineOp('ddt', t, v) };
          }
          case 'integ': {
            want(1);
            const a = arg(0), v = needArr(a, 'integ( )', nd.at), o = new Float64Array(n);
            o[0] = nd.args[1] ? constNum(nd.args[1], 'The start value') : 0;
            for (let i = 1; i < n; i++) o[i] = o[i - 1] + 0.5 * (v[i] + v[i - 1]) * (t[i] - t[i - 1]);
            return { u: mul(a.u, { s: 1 }), v: o };
          }
          case 'abs': { want(1); const a = arg(0); return { u: a.u, v: lev1(a, Math.abs) }; }
          case 'sqrt': { want(1); const a = arg(0); return { u: pow(a.u, 0.5), v: lev1(a, x => Math.sqrt(Math.max(0, x))) }; }
          case 'square': { want(1); const a = arg(0); return { u: pow(a.u, 2), v: lev1(a, x => x * x) }; }
          case 'exp': { want(1); const a = arg(0); return { u: {}, v: lev1(a, Math.exp) }; }
          case 'ln': { want(1); const a = arg(0); return { u: {}, v: lev1(a, x => (x > 0 ? Math.log(x) : NaN)) }; }
          case 'log10': { want(1); const a = arg(0); return { u: {}, v: lev1(a, x => (x > 0 ? Math.log10(x) : NaN)) }; }
          case 'sin': { want(1); const a = arg(0); return { u: {}, v: lev1(a, Math.sin) }; }
          case 'cos': { want(1); const a = arg(0); return { u: {}, v: lev1(a, Math.cos) }; }
          case 'pow': { want(2, 'a signal and a power'); const a = arg(0), p = constNum(nd.args[1], 'The power'); return { u: pow(a.u, p), v: lev1(a, x => Math.pow(x, p)) }; }
          case 'min': case 'max': {
            want(2, 'two traces');
            const a = arg(0), b = arg(1);
            if (!dimless(a) && !dimless(b) && !same(a.u, b.u)) throw new MathError(`${fn}( ) needs the same unit on both: ${unitText(a.u)} and ${unitText(b.u)}`, nd.at);
            return { u: dimless(a) ? b.u : a.u, v: lev(n, a, b, fn === 'min' ? Math.min : Math.max) };
          }
          case 'rms': {
            want(1, 'a signal, and a window for a sliding RMS, e.g. rms(V(OUT), 1m)');
            if (nd.args.length < 2) { const a = arg(0); return { u: a.u, v: engineOp('rms', t, needArr(a, 'rms( )', nd.at)) }; }
            const a = arg(0), v = needArr(a, 'rms( )', nd.at), win = constNum(nd.args[1], 'The window');
            if (!(win > 0)) throw new MathError('The window must be longer than 0 s.', nd.at);
            const o = new Float64Array(n), q = new Float64Array(n);
            let s = 0, j = 0;
            for (let i = 0; i < n; i++) {
              q[i] = i ? 0.5 * (v[i] * v[i] + v[i - 1] * v[i - 1]) * (t[i] - t[i - 1]) : 0; s += q[i]; // the trapezoid of v², as the engine's rms
              while (j < i && t[i] - t[j] > win) { j++; s -= q[j]; }
              const w = t[i] - t[j]; // the span the sum covers (a step longer than the window is not divided by the window)
              o[i] = w > 0 ? Math.sqrt(Math.max(0, s) / w) : Math.abs(v[i]);
            }
            return { u: a.u, v: o };
          }
          case 'avg': { want(1); const a = arg(0); return { u: a.u, v: engineOp('avg', t, needArr(a, 'avg( )', nd.at)) }; }
          case 'db': { want(1); const a = arg(0); return { u: { dB: 1 }, v: engineOp('db', t, needArr(a, 'dB( )', nd.at)) }; }
          case 'lp': {
            want(2, 'a signal and a corner frequency, e.g. lp(V(OUT), 5k)');
            const a = arg(0), v = needArr(a, 'lp( )', nd.at), fc = constNum(nd.args[1], 'The corner frequency');
            if (!(fc > 0)) throw new MathError('The corner frequency must be above 0 Hz', nd.at);
            const o = new Float64Array(n), tau = 1 / (2 * Math.PI * fc);
            o[0] = v[0];
            for (let i = 1; i < n; i++) { const al = 1 - Math.exp(-(t[i] - t[i - 1]) / tau); o[i] = o[i - 1] + al * (v[i] - o[i - 1]); }
            return { u: a.u, v: o };
          }
          case 'xy': {
            want(2, 'two signals: xy(V(IN), V(OUT))');
            if (!top) throw new MathError('xy must be the whole expression: xy(V(IN), V(OUT))', nd.at);
            const a = arg(0), b = arg(1), va = needArr(a, 'xy( )', nd.at), vb = needArr(b, 'xy( )', nd.at);
            const xs = (s: Node) => (s.t === 'sig' ? s.text : 'x'), ua = unitText(a.u), ub = unitText(b.u);
            const out = JSON.parse(waveMathJson(t, [{ name: 'V(MATHA)', unit: ua, values: va }, { name: 'V(MATHB)', unit: ub, values: vb }], 'xy(V(MATHA),V(MATHB))')) as { x: (number | null)[]; y: (number | null)[] };
            const f = (v: number | null) => (v === null ? NaN : v);
            return { u: {}, v: new Float64Array(0), xy: { x: Float64Array.from(out.x, f), y: Float64Array.from(out.y, f), xUnit: ua, yUnit: ub, xName: xs(nd.args[0]), yName: xs(nd.args[1]) } };
          }
          case 'fft': {
            want(1); if (nd.args.length > 1) throw new MathError('FFT( ) takes one signal: FFT(V(OUT))', nd.at);
            if (!top) throw new MathError('FFT must wrap the whole expression: FFT(V(OUT)*2)', nd.at);
            const a = arg(0), v = needArr(a, 'FFT( )', nd.at);
            if (n < 16) throw new MathError('The run is too short for an FFT', nd.at);
            const g = uniformGrid(t, v, 4096, 1 << 16), fo = env.fft ?? { window: 'hann', unit: 'dBV' }, sp = spectrumOf(g.u, g.dt, fo.window);
            const q = same(a.u, BASE.A) ? 'A' : 'V', lv = displayLevels(sp, fo.unit, 50, q);
            return { u: {}, v: new Float64Array(0), f: lv.f, y: lv.y, fu: fo.unit === 'Vrms' ? (q === 'A' ? 'A rms' : 'V rms') : q === 'A' ? 'dBA' : same(a.u, BASE.V) ? 'dBV' : 'dB' };
          }
        }
        throw new MathError(`Unknown function ${nd.fn}`, nd.at);
      }
    }
  }
  const val = ev(ast, true);
  if (val.f) return { unit: val.fu!, dim: {}, fft: { f: val.f, y: val.y!, unit: val.fu! }, uses };
  if (val.xy) return { unit: `${val.xy.yUnit || '1'} vs ${val.xy.xUnit || '1'}`, dim: {}, xy: val.xy, uses };
  if (!isArr(val.v)) return { unit: unitText(val.u), dim: val.u, scalar: val.v, uses, values: new Float64Array(n).fill(val.v) };
  return { unit: unitText(val.u), dim: val.u, values: val.v, uses };
}

/** just the unit and the error of an expression (the panel shows them while typing) */
export function check(src: string, env: Env): { unit?: string; error?: string; at?: number } {
  try { const r = evaluate(src, env); return { unit: r.unit }; } catch (e) { return e instanceof MathError ? { error: e.message, at: e.at } : { error: 'This expression cannot be worked out' }; }
}

/* ------------------------------------------------------------ autocomplete */
export interface Suggest { text: string; /** what replaces the typed word */ insert: string; detail: string; kind: 'signal' | 'function'; later?: boolean }
/** the word before the caret and what could complete it */
export function suggestions(src: string, caret: number, sigs: Sig[]): { from: number; list: Suggest[] } {
  const before = src.slice(0, caret);
  const m = /([A-Za-z_][A-Za-z0-9_.$#:()/]*|d\/?d?t?)$/.exec(before);
  const word = m ? m[1] : '';
  const from = caret - word.length;
  // inside V( or I( : offer the names themselves
  const inRef = /([VvIi])\(([A-Za-z0-9_.$#:]*)$/.exec(before);
  const list: Suggest[] = [];
  if (inRef) {
    const k = inRef[1].toUpperCase(), part = inRef[2].toUpperCase();
    const cand = signalNames(sigs).filter(s => s.startsWith(k + '(') && s.slice(2, -1).startsWith(part) && s.slice(2, -1) !== part);
    const rf = caret - inRef[0].length;
    for (const c of cand) { const sg = sigs.find(s => aliases(s).includes(c))!; list.push({ text: c, insert: c, detail: sg.unit, kind: 'signal' }); }
    return { from: rf, list };
  }
  const w = word.toUpperCase();
  if (!w) return { from, list };
  for (const c of signalNames(sigs)) if (c.startsWith(w)) { const sg = sigs.find(s => aliases(s).includes(c))!; list.push({ text: c, insert: c, detail: sg.unit, kind: 'signal' }); }
  for (const f of FUNCTIONS) if (f.name.toUpperCase().startsWith(w)) list.push({ text: f.sig, insert: f.name + '(', detail: f.later ? 'later' : f.unit || 'number', kind: 'function', later: f.later });
  return { from, list: list.slice(0, 9) };
}

/* ------------------------------------------------------------ rows */
export interface MathRow { id: number; n: number; expr: string; colour: string; on: boolean }
export interface RowResult { row: MathRow; name: string; label: string; unit?: string; error?: string; values?: Float64Array; fft?: Result['fft']; xy?: XyCurve; uses: string[] }
export const rowName = (r: MathRow) => `M${r.n}`;
/** the rows as the .bsc file keeps them (`math`), in order: M1 first. A row whose name is not its place (M1 deleted, M2
 *  left) keeps its number (`n`), so an expression that names it (M2*2) still finds it when the file is opened again. */
export const rowsToDoc = (rows: MathRow[]): BscMathRow[] => [...rows].sort((a, b) => a.n - b.n).map((r, k) => ({ expr: r.expr, colour: r.colour, ...(r.on ? {} : { on: false }), ...(r.n === k + 1 ? {} : { n: r.n }) }));
/** the rows of a .bsc file's `math` (absent or not a list: none); ids from `firstId` up */
export function rowsFromDoc(m: unknown, firstId = 1): MathRow[] {
  if (!Array.isArray(m)) return [];
  const taken = new Set<number>();
  return m.filter(x => x && typeof x.expr === 'string').map((x, k) => {
    let n = Number.isInteger(x.n) && x.n > 0 && !taken.has(x.n) ? (x.n as number) : k + 1;
    while (taken.has(n)) n++;
    taken.add(n);
    return { id: firstId + k, n, expr: x.expr as string, colour: typeof x.colour === 'string' ? x.colour : PALETTE[k % PALETTE.length], on: x.on !== false };
  });
}
/** the signals a Transient run gives the math: its traces, and its All signals when they share the run's time axis
 *  (a long run keeps them on a coarser axis of their own, allT: math on them would be read on the wrong axis) */
export function mathSigsOf(w: { t: ArrayLike<number>; series: Sig[]; all?: Sig[]; allT?: ArrayLike<number> }): Sig[] {
  const extra = (w.all ?? []).filter(a => !w.series.some(s => s.name === a.name) && a.values.length === w.t.length && (!w.allT || w.allT.length === w.t.length));
  return [...w.series, ...extra];
}
/** the y range of a math FFT pane: dB from 110 below the top bin (not below -160 unless the spectrum is), a linear unit from 0 */
export function fftPaneRange(hi: number, unit: string): [number, number] {
  if (!/^dB/.test(unit)) return [0, hi > 0 && isFinite(hi) ? hi * 1.1 : 1];
  const top = isFinite(hi) ? hi : -300;
  return [Math.min(Math.max(-160, top - 110), top - 10), top + 6];
}
export const rowLabel = (r: MathRow) => `M${r.n} = ${r.expr.trim()}`;
export const PALETTE = ['var(--tr3)', 'var(--tr4)', 'var(--tr5)', 'var(--tr6)', 'var(--tr1)', 'var(--tr2)'];

export function evalRows(rows: MathRow[], env: Env): RowResult[] {
  // math on math: a row can use the rows above it by name (M1, M2 ...)
  const sigs = [...env.sigs];
  return rows.map(row => {
    const base = { row, name: rowName(row), label: rowLabel(row), uses: [] as string[] };
    try {
      const r = evaluate(row.expr, { t: env.t, sigs, fft: env.fft });
      if (r.values && !r.fft) sigs.push({ name: base.name, unit: r.unit, values: r.values, dim: r.dim });
      return { ...base, unit: r.unit, values: r.values, fft: r.fft, xy: r.xy, uses: r.uses };
    } catch (e) {
      const msg = e instanceof MathError ? e.message : 'This expression cannot be worked out';
      return { ...base, error: msg };
    }
  });
}
