// logic: the 74xx / 4000 packages of crates/bs-engine/src/devices/ext/digital.rs Chip (and Unbuf for the 74HCU04), line
// for line, in package pin order. Inputs: the level from the pin voltage against the family threshold (mid snap, or Schmitt
// with 0.15 Vcc hysteresis) relative to the chip's own GND pin, 3.5 pF to GND, ESD clamps to VCC and GND unless the family
// is 5 V tolerant; a level change is located as an event. Outputs: push-pull from the chip's own VCC and GND pins (rout_h,
// rout_l, an edge of tr after tpd, inertial: a pulse shorter than tpd never reaches the output), so the output current is
// drawn from the supply pins; open drain has no high side, tri-state has both sides off. Supply: icc from VCC to GND;
// below the family minimum every output is released (W_SUPPLY). CD4000 parts scale their delay, edge and drive with the
// supply (x 5 / Vdd). The 74HC123's timing node: discharged below 0.5 % Vcc, charged past 0.362 Vcc, a 20 ohm discharge
// switch on REXT/CEXT, CEXT tied to GND.
import type { BscPart } from '../../types';
import { Dev, Edge, nv, stG, stI, fdStamp, sigmoid, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { num, has, family, FAM, CLed, Cap2, supplyWarn, type Family } from './common';

const Q2 = ['1A', '1B', '1Y', '2A', '2B', '2Y', 'GND', '3Y', '3A', '3B', '4Y', '4A', '4B', 'VCC'];
const Q2_IN = ['1A', '1B', '2A', '2B', '3A', '3B', '4A', '4B'];
const Q_OUT = ['1Y', '2Y', '3Y', '4Y'];
const Q02 = ['1Y', '1A', '1B', '2Y', '2A', '2B', 'GND', '3A', '3B', '3Y', '4A', '4B', '4Y', 'VCC'];
const HEX = ['1A', '1Y', '2A', '2Y', '3A', '3Y', 'GND', '4Y', '4A', '5Y', '5A', '6Y', '6A', 'VCC'];
const HEX_IN = ['1A', '2A', '3A', '4A', '5A', '6A'];
const HEX_OUT = ['1Y', '2Y', '3Y', '4Y', '5Y', '6Y'];
const P125 = ['1nOE', '1A', '1Y', '2nOE', '2A', '2Y', 'GND', '3Y', '3A', '3nOE', '4Y', '4A', '4nOE', 'VCC'];
const P125_IN = ['1nOE', '1A', '2nOE', '2A', '3nOE', '3A', '4nOE', '4A'];
const P74 = ['1nCLR', '1D', '1CLK', '1nPRE', '1Q', '1nQ', 'GND', '2nQ', '2Q', '2nPRE', '2CLK', '2D', '2nCLR', 'VCC'];
const P74_IN = ['1nCLR', '1D', '1CLK', '1nPRE', '2nCLR', '2D', '2CLK', '2nPRE'];
const P74_OUT = ['1Q', '1nQ', '2Q', '2nQ'];
const P138 = ['A', 'B', 'C', 'nG2A', 'nG2B', 'G1', 'nY7', 'GND', 'nY6', 'nY5', 'nY4', 'nY3', 'nY2', 'nY1', 'nY0', 'VCC'];
const P138_IN = ['A', 'B', 'C', 'nG2A', 'nG2B', 'G1'];
const P138_OUT = ['nY0', 'nY1', 'nY2', 'nY3', 'nY4', 'nY5', 'nY6', 'nY7'];
const P151 = ['D3', 'D2', 'D1', 'D0', 'Y', 'nW', 'nG', 'GND', 'C', 'B', 'A', 'D7', 'D6', 'D5', 'D4', 'VCC'];
const P151_IN = ['D0', 'D1', 'D2', 'D3', 'D4', 'D5', 'D6', 'D7', 'A', 'B', 'C', 'nG'];
const P151_OUT = ['Y', 'nW'];
const P157 = ['S', '1A', '1B', '1Y', '2A', '2B', '2Y', 'GND', '3Y', '3B', '3A', '4Y', '4B', '4A', 'nG', 'VCC'];
const P157_IN = ['S', '1A', '1B', '2A', '2B', '3A', '3B', '4A', '4B', 'nG'];
const P161 = ['nCLR', 'CLK', 'A', 'B', 'C', 'D', 'ENP', 'GND', 'nLOAD', 'ENT', 'QD', 'QC', 'QB', 'QA', 'RCO', 'VCC'];
const P161_IN = ['nCLR', 'CLK', 'A', 'B', 'C', 'D', 'ENP', 'nLOAD', 'ENT'];
const P161_OUT = ['QA', 'QB', 'QC', 'QD', 'RCO'];
const P164 = ['A', 'B', 'QA', 'QB', 'QC', 'QD', 'GND', 'CLK', 'nCLR', 'QE', 'QF', 'QG', 'QH', 'VCC'];
const P164_IN = ['A', 'B', 'CLK', 'nCLR'];
const QAH = ['QA', 'QB', 'QC', 'QD', 'QE', 'QF', 'QG', 'QH'];
const P165 = ['SH_nLD', 'CLK', 'E', 'F', 'G', 'H', 'nQH', 'GND', 'QH', 'SER', 'A', 'B', 'C', 'D', 'CLK_INH', 'VCC'];
const P165_IN = ['SH_nLD', 'CLK', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'SER', 'CLK_INH'];
const P165_OUT = ['QH', 'nQH'];
const P244 = ['1nOE', '1A1', '2Y4', '1A2', '2Y3', '1A3', '2Y2', '1A4', '2Y1', 'GND', '2A1', '1Y4', '2A2', '1Y3', '2A3', '1Y2', '2A4', '1Y1', '2nOE', 'VCC'];
const P244_IN = ['1nOE', '1A1', '1A2', '1A3', '1A4', '2nOE', '2A1', '2A2', '2A3', '2A4'];
const P244_OUT = ['1Y1', '1Y2', '1Y3', '1Y4', '2Y1', '2Y2', '2Y3', '2Y4'];
const P245 = ['DIR', 'A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7', 'A8', 'GND', 'B8', 'B7', 'B6', 'B5', 'B4', 'B3', 'B2', 'B1', 'nOE', 'VCC'];
const P245_IN = ['DIR', 'nOE', 'A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7', 'A8', 'B1', 'B2', 'B3', 'B4', 'B5', 'B6', 'B7', 'B8'];
const P245_OUT = ['A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7', 'A8', 'B1', 'B2', 'B3', 'B4', 'B5', 'B6', 'B7', 'B8'];
const P573 = ['nOE', 'D1', 'D2', 'D3', 'D4', 'D5', 'D6', 'D7', 'D8', 'GND', 'LE', 'Q8', 'Q7', 'Q6', 'Q5', 'Q4', 'Q3', 'Q2', 'Q1', 'VCC'];
const P573_IN = ['nOE', 'LE', 'D1', 'D2', 'D3', 'D4', 'D5', 'D6', 'D7', 'D8'];
const P574 = ['nOE', 'D1', 'D2', 'D3', 'D4', 'D5', 'D6', 'D7', 'D8', 'GND', 'CLK', 'Q8', 'Q7', 'Q6', 'Q5', 'Q4', 'Q3', 'Q2', 'Q1', 'VCC'];
const P574_IN = ['nOE', 'CLK', 'D1', 'D2', 'D3', 'D4', 'D5', 'D6', 'D7', 'D8'];
const Q18 = ['Q1', 'Q2', 'Q3', 'Q4', 'Q5', 'Q6', 'Q7', 'Q8'];
const P595 = ['QB', 'QC', 'QD', 'QE', 'QF', 'QG', 'QH', 'GND', "QH'", 'nSRCLR', 'SRCLK', 'RCLK', 'nOE', 'SER', 'QA', 'VCC'];
const P595_IN = ['SER', 'SRCLK', 'RCLK', 'nSRCLR', 'nOE'];
const P595_OUT = ['QA', 'QB', 'QC', 'QD', 'QE', 'QF', 'QG', 'QH', "QH'"];
const P4017 = ['Q5', 'Q1', 'Q0', 'Q2', 'Q6', 'Q7', 'Q3', 'VSS', 'Q8', 'Q4', 'Q9', 'CO', 'CLK_INH', 'CLK', 'RST', 'VDD'];
const P4017_IN = ['CLK', 'CLK_INH', 'RST'];
const P4017_OUT = ['Q0', 'Q1', 'Q2', 'Q3', 'Q4', 'Q5', 'Q6', 'Q7', 'Q8', 'Q9', 'CO'];
const P4040 = ['Q12', 'Q6', 'Q5', 'Q7', 'Q4', 'Q3', 'Q2', 'VSS', 'Q1', 'CLK', 'RST', 'Q9', 'Q8', 'Q10', 'Q11', 'VDD'];
const P4040_IN = ['CLK', 'RST'];
const P4040_OUT = ['Q1', 'Q2', 'Q3', 'Q4', 'Q5', 'Q6', 'Q7', 'Q8', 'Q9', 'Q10', 'Q11', 'Q12'];
const P4060 = ['Q12', 'Q13', 'Q14', 'Q6', 'Q5', 'Q7', 'Q4', 'VSS', 'PHO', 'PHOB', 'PHI', 'RST', 'Q9', 'Q8', 'Q10', 'VDD'];
const P4060_IN = ['PHI', 'RST'];
const P4060_OUT = ['PHOB', 'PHO', 'Q4', 'Q5', 'Q6', 'Q7', 'Q8', 'Q9', 'Q10', 'Q12', 'Q13', 'Q14'];
const P4511 = ['B', 'C', 'nLT', 'nBL', 'LE', 'D', 'A', 'VSS', 'e', 'd', 'c', 'b', 'a', 'g', 'f', 'VDD'];
const P4511_IN = ['A', 'B', 'C', 'D', 'nLT', 'nBL', 'LE'];
const P4511_OUT = ['a', 'b', 'c', 'd', 'e', 'f', 'g'];
const P123 = ['1nA', '1B', '1nCLR', '1nQ', '2Q', '2CEXT', '2REXT', 'GND', '2nA', '2B', '2nCLR', '2nQ', '1Q', '1CEXT', '1REXT', 'VCC'];
const P123_IN = ['1nA', '1B', '1nCLR', '2nA', '2B', '2nCLR'];
const P123_OUT = ['1Q', '1nQ', '2Q', '2nQ'];
const P1G2 = ['A', 'B', 'GND', 'Y', 'VCC'];
const P1G1 = ['NC', 'A', 'GND', 'Y', 'VCC'];
const P1G125 = ['nOE', 'A', 'GND', 'Y', 'VCC'];
/** digital.rs pkg: (pins, inputs, outputs) of each variant */
const PKG: Record<string, [string[], string[], string[]]> = {
  '00': [Q2, Q2_IN, Q_OUT],
  '08': [Q2, Q2_IN, Q_OUT],
  '32': [Q2, Q2_IN, Q_OUT],
  '86': [Q2, Q2_IN, Q_OUT],
  '02': [Q02, Q2_IN, Q_OUT],
  '04': [HEX, HEX_IN, HEX_OUT],
  '14': [HEX, HEX_IN, HEX_OUT],
  'u04': [HEX, HEX_IN, HEX_OUT],
  '125': [P125, P125_IN, Q_OUT],
  '74': [P74, P74_IN, P74_OUT],
  '138': [P138, P138_IN, P138_OUT],
  '151': [P151, P151_IN, P151_OUT],
  '157': [P157, P157_IN, Q_OUT],
  '161': [P161, P161_IN, P161_OUT],
  '164': [P164, P164_IN, QAH],
  '165': [P165, P165_IN, P165_OUT],
  '244': [P244, P244_IN, P244_OUT],
  '245': [P245, P245_IN, P245_OUT],
  '573': [P573, P573_IN, Q18],
  '574': [P574, P574_IN, Q18],
  '595': [P595, P595_IN, P595_OUT],
  '4017': [P4017, P4017_IN, P4017_OUT],
  '4040': [P4040, P4040_IN, P4040_OUT],
  '4060': [P4060, P4060_IN, P4060_OUT],
  '4511': [P4511, P4511_IN, P4511_OUT],
  '123': [P123, P123_IN, P123_OUT],
  '1g00': [P1G2, ['A', 'B'], ['Y']],
  '1g08': [P1G2, ['A', 'B'], ['Y']],
  '1g32': [P1G2, ['A', 'B'], ['Y']],
  '1g86': [P1G2, ['A', 'B'], ['Y']],
  '1g04': [P1G1, ['A'], ['Y']],
  '1g14': [P1G1, ['A'], ['Y']],
  '1g125': [P1G125, ['nOE', 'A'], ['Y']],
};

/** every output enabled (Rust u64::MAX; the packages have at most 16 outputs) */
const ALL = 0xffffffff;
const QN = 8;
/** digital.rs LS_VOH_DROP and ls_high: the 74LS output high side sources current down to 1.5 V below the supply and none
 *  above it: i = -gh s ln(1 + exp(d / s)), d = -1.5 V - v, softened over s = 10 mV; (current out -> supply, slope) */
function lsHigh(gh: number, v: number): [number, number] {
  const S = 0.01, z = (-1.5 - v) / S;
  let sp: number, sig: number;
  if (z > 30) { sp = z; sig = 1; } else if (z < -30) { sp = Math.exp(z); sig = Math.exp(z); } else { const e = Math.exp(z); sp = Math.log(1 + e); sig = e / (1 + e); }
  return [-gh * S * sp, gh * sig];
}
/** an Edge with these exact fields (device.rs Edge { from, target, t0: -1, tr }) */
const edgeAt = (v: number, tr: number) => { const e = new Edge(v, tr); e.tr = tr; return e; };

type Func = 'nand4x' | 'and4x' | 'or4x' | 'nor4x' | 'xor4x' | 'inv6x' | 'buf125' | 'dff74' | 'dec138' | 'mux151' | 'mux157' | 'cnt161' | 'sr164' | 'sr165' | 'buf244' | 'xcvr245' | 'latch573' | 'ff574' | 'sr595' | 'cnt4017' | 'cnt4040' | 'cnt4060' | 'dec4511' | 'mono123' | 'and' | 'or' | 'xor' | 'buf' | 'tri';
const FUNC: Record<string, [Func, number, boolean]> = {
  '00': ['nand4x', 0, false], '08': ['and4x', 0, false], '32': ['or4x', 0, false], '02': ['nor4x', 0, false], '86': ['xor4x', 0, false],
  '04': ['inv6x', 0, false], '14': ['inv6x', 0, false], '125': ['buf125', 0, false], '74': ['dff74', 0, false], '138': ['dec138', 0, false],
  '151': ['mux151', 0, false], '157': ['mux157', 0, false], '161': ['cnt161', 0, false], '164': ['sr164', 0, false], '165': ['sr165', 0, false],
  '244': ['buf244', 0, false], '245': ['xcvr245', 0, false], '573': ['latch573', 0, false], '574': ['ff574', 0, false], '595': ['sr595', 0, false],
  '4017': ['cnt4017', 0, false], '4040': ['cnt4040', 0, false], '4060': ['cnt4060', 0, false], '4511': ['dec4511', 0, false], '123': ['mono123', 0, false],
  '1g00': ['and', 2, true], '1g08': ['and', 2, false], '1g32': ['or', 2, false], '1g86': ['xor', 0, false], '1g04': ['buf', 0, true], '1g14': ['buf', 0, true], '1g125': ['tri', 0, false],
};
const SEG = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7c, 0x07, 0x7f, 0x67];

interface DIn { net: number; pin: number; cin: Cap2; up: CLed | null; dn: CLed | null }
interface DOut { net: number; pin: number; lvl: Edge; oe: Edge; od: boolean }
type Wd = { code: string; message: string; fix: string; severity: 'warning'; time: number };

class Chip extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; perStep = true; rust = true;
  ok = true; fam: Family = 'hc'; func: Func = 'nand4x'; fnN = 0; inv = false;
  vcc = -1; gnd = -1; vfix = 5; ins: DIn[] = []; outs: DOut[] = [];
  rh = 50; rl = 40; tpd = 9e-9;
  /** the edge time given on the part (`tr`), else the family's */
  trFit: number | null = null;
  icc = 2e-6; schmitt = false;
  lv = 0; st = [0, 0, 0, 0]; outNow = 0; oeNow = ALL; q: [number, number, number][] = []; supOk = true; warned = false;
  diags: Wd[] = []; tAcc = 0;
  /** CD4000 with supply pins: the delay, edge and drive follow the supply, read at every accepted point (tpd given, rout given) */
  vddScaled: { tpd: number | null; rout: boolean } | null = null;
  /** 123: (REXT/CEXT pin, CEXT pin) per half */
  mono: [number, number][] = [];
  setup() {
    const p = this.part, v = p.variant ?? '00', k = PKG[v];
    this.ok = !!k && v !== 'u04' && this.n.length === k[0].length;
    if (!this.ok) {
      this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for logic variant ${v} with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }];
      this.open = true; return;
    }
    const [pins, ins, outs] = k, [func, fnN, inv] = FUNC[v];
    this.func = func; this.fnN = fnN; this.inv = inv;
    const famDef: Family = v.startsWith('4') && v.length === 4 ? 'cd4000' : 'hc';
    const fam = this.fam = family(p, famDef);
    const idx = (name: string) => pins.indexOf(name);
    const vcc = this.vcc = idx('VCC') >= 0 ? idx('VCC') : idx('VDD');
    this.gnd = idx('GND') >= 0 ? idx('GND') : idx('VSS');
    this.vfix = num(p, 'vcc', 5);
    const vNom = vcc >= 0 ? 5 : this.vfix;
    if (has(p, 'rout')) { const r = Math.max(num(p, 'rout', 50), 1e-3); this.rh = r; this.rl = r; } else [this.rh, this.rl] = FAM.rout(fam, vNom);
    this.schmitt = num(p, 'schmitt', 0) >= 0.5 || v === '14' || v === '1g14' || v.includes('_st');
    const gN = this.gnd >= 0 ? this.n[this.gnd] : 0, vN = vcc >= 0 ? this.n[vcc] : -1;
    const clamp = vcc >= 0 && !FAM.tolerant(fam);
    this.ins = ins.map(nm => {
      const pin = idx(nm), net = this.n[pin];
      return { net, pin, cin: new Cap2(net, gN), up: clamp ? new CLed(net, vN, 1e-14, 1) : null, dn: clamp ? new CLed(gN, net, 1e-14, 1) : null };
    });
    const od = num(p, 'od', 0) >= 0.5, tr = (this.trFit = has(p, 'tr') ? Math.min(Math.max(num(p, 'tr', 6e-9), 1e-12), 1e-3) : null) ?? FAM.tr(fam, vNom);
    this.outs = outs.map(nm => { const pin = idx(nm); return { net: this.n[pin], pin, lvl: new Edge(0, tr), oe: new Edge(1, tr), od }; });
    this.tpd = has(p, 'tpd') ? num(p, 'tpd', 9e-9) : FAM.tpd(fam, vNom);
    this.icc = has(p, 'icc') ? Math.max(num(p, 'icc', 0), 0) : FAM.icc(fam);
    this.lv = 0; this.st = [0, 0, 0, 0]; this.outNow = 0; this.oeNow = ALL; this.q = []; this.supOk = true; this.warned = false; this.tAcc = 0;
    this.vddScaled = vcc >= 0 && fam === 'cd4000' ? { tpd: has(p, 'tpd') ? num(p, 'tpd', 9e-9) : null, rout: has(p, 'rout') } : null;
    this.mono = func === 'mono123' ? [[14, 13], [6, 5]] : [];
  }
  vgnd(c: Ctx) { return this.gnd >= 0 ? nv(c, this.n[this.gnd]) : 0; }
  vsup(c: Ctx) { return this.vcc >= 0 ? nv(c, this.n[this.vcc]) - this.vgnd(c) : this.vfix; }
  /** the input levels at the solution (hysteretic for Schmitt inputs), the 123's timing node in bits 16 + h and 18 + h */
  read(c: Ctx) {
    const vcc = Math.max(this.vsup(c), 0), g = this.vgnd(c), th = FAM.vth(this.fam, vcc), h = this.schmitt ? 0.075 * vcc : 0;
    let b = 0;
    for (let k = 0; k < this.ins.length; k++) {
      const v = nv(c, this.ins[k].net) - g, was = ((this.lv >>> k) & 1) === 1;
      if (was ? v > th - h : v > th + h) b |= 1 << k;
    }
    this.mono.forEach(([r], hh) => {
      const v = nv(c, this.n[r]) - g;
      if (v < 0.005 * vcc) b |= 1 << (16 + hh);
      if (v > 0.362 * vcc) b |= 1 << (18 + hh);
    });
    return b >>> 0;
  }
  /** the next outputs and output enables for inputs i (previous p) */
  eval(i: number, p: number): [number, number] {
    const b = (k: number) => ((i >>> k) & 1) === 1, rise = (k: number) => b(k) && ((p >>> k) & 1) === 0, fall = (k: number) => !b(k) && ((p >>> k) & 1) === 1;
    const st = this.st;
    let o = 0, e = ALL;
    switch (this.func) {
      case 'nand4x': case 'and4x': case 'or4x': case 'nor4x': case 'xor4x':
        for (let g = 0; g < 4; g++) {
          const a = b(2 * g), cc = b(2 * g + 1);
          const y = this.func === 'nand4x' ? !(a && cc) : this.func === 'and4x' ? a && cc : this.func === 'or4x' ? a || cc : this.func === 'nor4x' ? !(a || cc) : a !== cc;
          if (y) o |= 1 << g;
        }
        break;
      case 'inv6x': o = ~i & 0x3f; break;
      case 'buf125':
        e = 0;
        for (let g = 0; g < 4; g++) { if (b(2 * g + 1)) o |= 1 << g; if (!b(2 * g)) e |= 1 << g; }
        break;
      case 'dff74':
        for (let f = 0; f < 2; f++) {
          const base = 4 * f, nclr = b(base), d = b(base + 1), ck = rise(base + 2), npre = b(base + 3);
          let q = ((st[0] >>> f) & 1) === 1;
          if (ck) q = d;
          let qo: boolean, qno: boolean;
          if (!npre && !nclr) { qo = true; qno = true; }
          else if (!npre && nclr) { q = true; qo = true; qno = false; }
          else if (npre && !nclr) { q = false; qo = false; qno = true; }
          else { qo = q; qno = !q; }
          st[0] = (st[0] & ~(1 << f)) | ((q ? 1 : 0) << f);
          o |= ((qo ? 1 : 0) << (2 * f)) | ((qno ? 1 : 0) << (2 * f + 1));
        }
        break;
      case 'dec138': { const en = b(5) && !b(3) && !b(4), code = i & 7; o = en ? 0xff & ~(1 << code) : 0xff; break; }
      case 'mux151': { const code = (i >>> 8) & 7, y = !b(11) && b(code); o = (y ? 1 : 0) | ((y ? 0 : 1) << 1); break; }
      case 'mux157': {
        const s = b(0), ng = b(9);
        for (let g = 0; g < 4; g++) { const y = !ng && (s ? b(2 + 2 * g) : b(1 + 2 * g)); if (y) o |= 1 << g; }
        break;
      }
      case 'cnt161': {
        // nCLR, CLK, A, B, C, D, ENP, nLOAD, ENT
        let q = st[0] & 15;
        if (!b(0)) q = 0;
        else if (rise(1)) { if (!b(7)) q = (i >>> 2) & 15; else if (b(6) && b(8)) q = (q + 1) & 15; }
        st[0] = q;
        o = q | ((b(8) && q === 15 ? 1 : 0) << 4);
        break;
      }
      case 'sr164': {
        // A, B, CLK, nCLR
        let s = st[0] & 0xff;
        if (!b(3)) s = 0; else if (rise(2)) s = ((s << 1) | (b(0) && b(1) ? 1 : 0)) & 0xff;
        st[0] = s; o = s;
        break;
      }
      case 'sr165': {
        // SH_nLD, CLK, A..H, SER, CLK_INH; stage 0 = A ... stage 7 = H = QH
        let s = st[0] & 0xff;
        if (!b(0)) s = (i >>> 2) & 0xff; else if (rise(1) && !b(11)) s = ((s << 1) | (b(10) ? 1 : 0)) & 0xff;
        st[0] = s;
        const qh = (s >>> 7) & 1;
        o = qh | ((qh ^ 1) << 1);
        break;
      }
      case 'buf244': o = ((i >>> 1) & 0xf) | (((i >>> 6) & 0xf) << 4); e = (b(0) ? 0 : 0xf) | (b(5) ? 0 : 0xf0); break;
      case 'xcvr245': {
        // DIR, nOE, A1..A8, B1..B8 -> outs A1..A8 (0..7), B1..B8 (8..15)
        const a = (i >>> 2) & 0xff, bb = (i >>> 10) & 0xff;
        if (b(1)) { o = 0; e = 0; } else if (b(0)) { o = a << 8; e = 0xff00; } else { o = bb; e = 0x00ff; }
        break;
      }
      case 'latch573': if (b(1)) st[0] = (i >>> 2) & 0xff; o = st[0]; e = b(0) ? 0 : ALL; break;
      case 'ff574': if (rise(1)) st[0] = (i >>> 2) & 0xff; o = st[0]; e = b(0) ? 0 : ALL; break;
      case 'sr595': {
        // SER, SRCLK, RCLK, nSRCLR, nOE; st0 = shift stage (bit 0 = QA), st1 = latch
        let s = st[0] & 0xff;
        if (rise(2)) st[1] = s; // the latch takes the stage before a simultaneous shift
        if (!b(3)) s = 0; else if (rise(1)) s = ((s << 1) | (b(0) ? 1 : 0)) & 0xff;
        st[0] = s;
        o = st[1] | (((s >>> 7) & 1) << 8); e = b(4) ? 1 << 8 : ALL;
        break;
      }
      case 'cnt4017': {
        // CLK, CLK_INH, RST: decade Johnson counter, advances on CLK rising when CLK_INH low
        let cnt = st[0] % 10;
        if (b(2)) cnt = 0; else if ((rise(0) && !b(1)) || (fall(1) && b(0))) cnt = (cnt + 1) % 10;
        st[0] = cnt;
        o = (1 << cnt) | ((cnt < 5 ? 1 : 0) << 10);
        break;
      }
      case 'cnt4040': { let cnt = st[0] & 0xfff; if (b(1)) cnt = 0; else if (fall(0)) cnt = (cnt + 1) & 0xfff; st[0] = cnt; o = cnt; break; }
      case 'cnt4060': {
        // PHI, RST -> PHOB = !PHI, PHO = PHI; counter on PHI falling; outputs Q4..Q10, Q12..Q14
        let cnt = st[0] & 0x3fff;
        if (b(1)) cnt = 0; else if (fall(0)) cnt = (cnt + 1) & 0x3fff;
        st[0] = cnt;
        const phi = b(0) ? 1 : 0;
        o = (phi ^ 1) | (phi << 1);
        [4, 5, 6, 7, 8, 9, 10, 12, 13, 14].forEach((qq, k) => { o |= ((cnt >>> (qq - 1)) & 1) << (k + 2); });
        break;
      }
      case 'mono123': {
        // st0 bit h: pulse active, st1 bit h: discharging the timing capacitor
        for (let h = 0; h < 2; h++) {
          const na = 3 * h, bb = 3 * h + 1, nclr = 3 * h + 2;
          const trig = b(nclr) && ((fall(na) && b(bb)) || (rise(bb) && !b(na)) || (rise(nclr) && !b(na) && b(bb)));
          let act = ((st[0] >>> h) & 1) === 1, dis = ((st[1] >>> h) & 1) === 1;
          if (!b(nclr)) { act = false; dis = false; }
          else if (trig) { act = true; dis = true; }
          else if (dis && b(16 + h)) dis = false;
          else if (act && !dis && b(18 + h)) act = false;
          st[0] = (st[0] & ~(1 << h)) | ((act ? 1 : 0) << h);
          st[1] = (st[1] & ~(1 << h)) | ((dis ? 1 : 0) << h);
        }
        const q = st[0];
        o = (q & 1) | (((q & 1) ^ 1) << 1) | (((q >>> 1) & 1) << 2) | ((((q >>> 1) & 1) ^ 1) << 3);
        break;
      }
      case 'dec4511': {
        // A, B, C, D, nLT, nBL, LE
        if (!b(6)) st[0] = i & 15;
        const code = st[0];
        o = !b(4) ? 0x7f : !b(5) || code > 9 ? 0 : SEG[code];
        break;
      }
      case 'and': { const m = (1 << this.fnN) - 1; o = ((i & m) === m) !== this.inv ? 1 : 0; break; }
      case 'or': { const m = (1 << this.fnN) - 1; o = ((i & m) !== 0) !== this.inv ? 1 : 0; break; }
      case 'xor': o = (b(0) !== b(1)) !== this.inv ? 1 : 0; break;
      case 'buf': o = b(0) !== this.inv ? 1 : 0; break;
      // ins: oe (nOE for 1g125), in; active low
      case 'tri': o = b(1) !== this.inv ? 1 : 0; e = !b(0) ? ALL : 0; break;
    }
    return [o >>> 0, e >>> 0];
  }
  push(t: number, o: number, e: number) { if (this.q.length === QN) this.q.shift(); this.q.push([t, o, e]); }
  apply(t: number, o: number, e: number, now: boolean) {
    let ch = false;
    this.outs.forEach((d, k) => {
      const v = ((o >>> k) & 1) === 1 ? 1 : 0, en = ((e >>> k) & 1) === 1 && this.supOk ? 1 : 0;
      if (now) {
        if (d.lvl.target !== v || d.oe.target !== en) ch = true;
        d.lvl = edgeAt(v, d.lvl.tr); d.oe = edgeAt(en, d.oe.tr);
      } else {
        if (d.lvl.target !== v) { d.lvl.go(t, v); ch = true; }
        if (d.oe.target !== en) { d.oe.go(t, en); ch = true; }
      }
    });
    this.outNow = o; this.oeNow = e;
    return ch;
  }
  /** DOut::g: (high-side g, low-side g) at time t */
  g(d: DOut, t: number): [number, number] {
    const s = d.lvl.value(t), e = d.oe.value(t);
    return [(d.od ? 0 : e * s / this.rh) + 1e-9, e * (1 - s) / this.rl + 1e-9];
  }
  vccN() { return this.vcc >= 0 ? this.n[this.vcc] : 0; }
  gndN() { return this.gnd >= 0 ? this.n[this.gnd] : 0; }
  stampA(c: Ctx) {
    if (!this.ok) return;
    for (const i of this.ins) i.cin.stampA(c, 3.5e-12);
    const ls = this.fam === 'ls', vN = this.vccN(), gN = this.gndN();
    for (const d of this.outs) {
      const [gh, gl] = this.g(d, c.t);
      if (!ls) stG(c, d.net, vN, gh);
      stG(c, d.net, gN, gl);
    }
    this.mono.forEach(([r, cc], h) => {
      const dis = ((this.st[1] >>> h) & 1) === 1;
      stG(c, this.n[r], gN, dis ? 1 / 20 : 1e-12);
      stG(c, this.n[cc], gN, 1);
    });
  }
  stampZ(c: Ctx) {
    if (!this.ok) return;
    for (const i of this.ins) i.cin.stampZ(c, 3.5e-12);
    if (this.fam !== 'ls' && this.vcc < 0) for (const d of this.outs) { const [gh] = this.g(d, c.t); stI(c, d.net, 0, -gh * this.vfix); }
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    for (const i of this.ins) if (i.up && i.dn) { i.up.stamp(c); i.dn.stamp(c); }
    const vN = this.vccN(), gN = this.gndN();
    if (this.fam === 'ls') {
      // one-way pull-up to Vcc - 1.5 V, linearised at the present iterate
      for (const d of this.outs) {
        const [gh] = this.g(d, c.t), vab = nv(c, d.net) - nv(c, vN);
        const [i, g] = lsHigh(gh, this.vcc < 0 ? vab - this.vfix : vab);
        stG(c, d.net, vN, g); stI(c, d.net, vN, i - g * vab);
      }
    }
    if (this.vcc >= 0) {
      const v = nv(c, vN) - nv(c, gN), th = Math.tanh(v / 0.2), g = this.icc * (1 - th * th) / 0.2;
      stG(c, vN, gN, g); stI(c, vN, gN, this.icc * th - g * v);
    }
  }
  limitLoad(c: Ctx, _pred: boolean) {
    let lim = false;
    for (const i of this.ins) if (i.up && i.dn) { if (i.up.limit(c)) lim = true; if (i.dn.limit(c)) lim = true; }
    return lim;
  }
  converged(c: Ctx) { return this.ins.every(i => !i.up || !i.dn || (i.up.converged(c) && i.dn.converged(c))); }
  event(c: Ctx) {
    if (!this.ok || c.dc) return false;
    const ok = this.vcc < 0 || this.vsup(c) >= FAM.vrange(this.fam)[0];
    return this.read(c) !== this.lv || ok !== this.supOk;
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const t = c.t, dc = !!c.dc;
    this.tAcc = t;
    let ch = false;
    const vs = this.vsup(c);
    if (this.vddScaled) {
      // CD4000: delay, edges and drive at the supply the chip sees (the families' laws take Vdd >= 1 V)
      this.tpd = this.vddScaled.tpd ?? FAM.tpd(this.fam, vs);
      const tr = this.trFit != null ? this.trFit * 5 / Math.max(vs, 0.2) : FAM.tr(this.fam, vs);
      for (const o of this.outs) { o.lvl.tr = tr; o.oe.tr = tr; }
      if (!this.vddScaled.rout) {
        const [rh, rl] = FAM.rout(this.fam, vs);
        if (dc && (rh !== this.rh || rl !== this.rl)) ch = true;
        this.rh = rh; this.rl = rl;
      }
    }
    const [lo, hi] = FAM.vrange(this.fam), ok = this.vcc < 0 || vs >= lo;
    if (this.vcc >= 0 && !this.warned && vs > 0.3 && (vs < lo || vs > hi * 1.2)) {
      this.warned = true;
      this.diags.push({ ...supplyWarn(this.id, vs, lo, hi), time: t });
    }
    const lv = this.read(c);
    if (lv !== this.lv || ok !== this.supOk || dc) {
      const prev = this.lv;
      this.lv = lv; this.supOk = ok;
      // DC: settle without edges (no clock events at the operating point)
      const [o, e] = this.eval(lv, dc ? lv : prev);
      if (dc) { this.q = []; if (this.apply(t, o, e, true)) ch = true; }
      else {
        // compare with the output state already scheduled, not just the present one (a glitch shorter than tpd)
        const last = this.q.length ? this.q[this.q.length - 1] : null, lo2 = last ? last[1] : this.outNow, le = last ? last[2] : this.oeNow;
        if (o === this.outNow && e === this.oeNow && this.q.length && ok) { this.q = []; ch = true; } // inertial delay
        else if (o !== lo2 || e !== le || !ok) { this.push(t + this.tpd, o, e); ch = true; }
      }
    }
    // due output changes
    const eps = 1e-15 + t * 1e-13;
    let k = 0;
    while (k < this.q.length && this.q[k][0] <= t + eps) { const [, o, e] = this.q[k]; if (this.apply(t, o, e, false)) ch = true; k++; }
    if (k > 0) this.q.splice(0, k);
    for (const i of this.ins) i.cin.accept(c, 3.5e-12);
    // digital.rs Chip::accept: every change this chip reports in a transient is smooth (an output transition is an Edge
    // ramp started by go, C1 continuous, and a pushed or cancelled delay-queue entry only says when the output will move
    // next): engine.rs keeps the integration order and step history across it instead of restarting as backward Euler
    if (ch) { this.changed = true; this.smooth = true; }
    this.pins(c);
  }
  lte(c: Ctx, o: LteRec) { if (this.ok) for (const i of this.ins) i.cin.rec(c, o, 3.5e-12); }
  nextBreakpoint(t: number) {
    let b = this.q.length && this.q[0][0] > t ? this.q[0][0] : Infinity;
    for (const o of this.outs) b = Math.min(b, o.lvl.nextBreakpoint(t), o.oe.nextBreakpoint(t));
    return b;
  }
  pins(c: Ctx) {
    const out = this.n.map(() => 0), gp = this.gnd, vp = this.vcc, vg = this.vgnd(c);
    for (const i of this.ins) {
      const ic = i.cin.current();
      out[i.pin] += ic; if (gp >= 0) out[gp] -= ic;
      if (i.up && i.dn) { const iu = i.up.current(c), id = i.dn.current(c); out[i.pin] += iu - id; if (vp >= 0) out[vp] -= iu; if (gp >= 0) out[gp] += id; }
    }
    const vh = vp >= 0 ? nv(c, this.n[vp]) : this.vfix;
    for (const o of this.outs) {
      const [gh, gl] = this.g(o, this.tAcc), vo = nv(c, o.net);
      const ih = this.fam === 'ls' ? lsHigh(gh, vo - vh)[0] : gh * (vo - vh), il = gl * (vo - vg);
      out[o.pin] += ih + il; if (vp >= 0) out[vp] -= ih; if (gp >= 0) out[gp] -= il;
    }
    if (vp >= 0 && gp >= 0) { const is = this.icc * Math.tanh((nv(c, this.n[vp]) - nv(c, this.n[gp])) / 0.2); out[vp] += is; out[gp] -= is; }
    this.mono.forEach(([r, cc], h) => {
      const dis = ((this.st[1] >>> h) & 1) === 1;
      const ir = (nv(c, this.n[r]) - vg) * (dis ? 1 / 20 : 1e-12), ic = nv(c, this.n[cc]) - vg;
      out[r] += ir; out[cc] += ic; if (gp >= 0) out[gp] -= ir + ic;
    });
    this.pinI = out;
  }
  extra() { return this.ok ? { out: this.outNow } : null; }
  // registers, the input levels last seen (a rebuilt chip must not see a fresh edge on every high input), the outputs and
  // the output changes still in flight (tpd)
  save() { return this.ok ? [...this.st, this.lv, this.outNow, this.oeNow, this.supOk ? 1 : 0, this.warned ? 1 : 0, ...this.q.flat()] : null; }
  restore(s: any) {
    if (!this.ok || !Array.isArray(s)) return;
    if (s.length >= 2) { this.st[0] = s[0]; this.st[1] = s[1]; }
    if (s.length >= 9) {
      this.st[2] = s[2]; this.st[3] = s[3]; this.lv = s[4]; this.supOk = s[7] !== 0; this.warned = s[8] !== 0;
      this.apply(0, s[5], s[6], true);
      this.q = [];
      for (let k = 9; k + 2 < s.length && this.q.length < QN; k += 3) this.q.push([s[k], s[k + 1], s[k + 2]]);
    }
  }
  /** a turned-down step goes back to the clamps' load points before it (the chip changes only at accept) */
  snap() { return this.ins.map(i => (i.up && i.dn ? [i.up.vd, i.dn.vd] : null)); }
  unsnap(s: any) { this.ins.forEach((i, k) => { if (i.up && i.dn && s[k]) { i.up.vd = s[k][0]; i.dn.vd = s[k][1]; } }); }
  takeDiags() { const d = this.diags; this.diags = []; return d; }
}

/** digital.rs Unbuf: the 74HCU04 unbuffered hex inverter (logic variant u04), each gate one CMOS stage, a high-gain
 *  inverting amplifier: the output sits at VGND + w (VCC - VGND) behind rout (300 ohm), w = 1 - sigmoid(4 A (V(A) - VCC / 2)
 *  / VCC), A = gain (20); VCC to GND draws icc tanh(v / 0.3) and 1 nS. */
function unbufI(gain: number, rout: number, v: ArrayLike<number>, i: { [k: number]: number }) {
  // nodes: A, Y, VCC, GND
  const va = v[0], vy = v[1], vc = v[2], vg = v[3], span = Math.max(vc - vg, 0.5);
  const w = 1 - sigmoid(4 * gain * (va - vg - 0.5 * span) / span);
  const iy = (vy - vg - w * (vc - vg)) / rout;
  i[0] = 1e-9 * (va - vg); i[1] = iy; i[2] = -w * iy; i[3] = -(1 - w) * iy - i[0];
}
const HEXI = (nm: string) => HEX.indexOf(nm);
class Unbuf extends Dev {
  spec: ParamSpec = {};
  nl = true; iter = true; rust = true;
  ok = true; gain = 20; rout = 300; icc = 2e-5;
  ch: [number, number][] = HEX_IN.map((a, k) => [HEXI(a), HEXI(HEX_OUT[k])]);
  vcc = HEXI('VCC'); gnd = HEXI('GND');
  w: number[] = [0, 0, 0, 0];
  setup() {
    const p = this.part;
    this.ok = this.n.length === HEX.length;
    if (!this.ok) { this.loadDiags = [{ code: 'E_MODEL', message: `The JS live engine has no model for logic variant u04 with ${this.n.length} pins (${this.id}), so it is left open.`, fix: 'Use the WASM engine or Simulate for this part type.', severity: 'warning' }]; this.open = true; return; }
    this.gain = num(p, 'gain', 20); this.rout = num(p, 'rout', 300); this.icc = num(p, 'icc', 2e-5);
  }
  stampNL(c: Ctx) {
    if (!this.ok) return;
    const n = this.n, g = this.gain, r = this.rout;
    for (const [a, y] of this.ch) {
      const nodes = [n[a], n[y], n[this.vcc], n[this.gnd]], w = this.w;
      for (let k = 0; k < 4; k++) w[k] = nv(c, nodes[k]);
      fdStamp(c, nodes, w, (v, i) => unbufI(g, r, v, i));
    }
    const vN = n[this.vcc], gN = n[this.gnd], v = nv(c, vN) - nv(c, gN), th = Math.tanh(v / 0.3), gq = this.icc * (1 - th * th) / 0.3;
    stG(c, vN, gN, gq + 1e-9); stI(c, vN, gN, this.icc * th - gq * v);
  }
  accept(c: Ctx) {
    if (!this.ok) return;
    const n = this.n, out = n.map(() => 0), i = [0, 0, 0, 0];
    for (const [a, y] of this.ch) {
      unbufI(this.gain, this.rout, [nv(c, n[a]), nv(c, n[y]), nv(c, n[this.vcc]), nv(c, n[this.gnd])], i);
      out[a] += i[0]; out[y] += i[1]; out[this.vcc] += i[2]; out[this.gnd] += i[3];
    }
    const vs = nv(c, n[this.vcc]) - nv(c, n[this.gnd]), iq = this.icc * Math.tanh(vs / 0.3) + 1e-9 * vs;
    out[this.vcc] += iq; out[this.gnd] -= iq;
    this.pinI = out;
  }
}
/** the variant's model: Unbuf for u04, else Chip */
function Logic(part: BscPart, n: number[]) { return part.variant === 'u04' ? new Unbuf(part, n) : new Chip(part, n); }

export const DEVICES: Record<string, DevCtor> = { logic: Logic as unknown as DevCtor };
export const DISCRETE = ['logic'];
/** digital.rs dc_info: with supply pins every pin but NC in one group */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'logic') return null;
  const names = (PKG[part.variant ?? '00'] ?? [Q2])[0], n = Math.min(part.pins.length, names.length);
  const g = Array.from({ length: n }, (_, k) => k).filter(k => names[k] !== 'NC');
  return names.some(x => x === 'VCC' || x === 'VDD') ? [g] : [[...g, -1]];
}
