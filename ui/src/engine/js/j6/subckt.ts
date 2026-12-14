// subckt: the generic subcircuit / IC box, crates/bs-engine/src/devices/subckt.rs line for line, as the WASM live engine runs
// it (devices/mod.rs build_plain "subckt"):
// - with a behavioural equivalent (p.equiv {type, variant?, p, pins?}, or {type: "multi", units: [...]} for a package of
//   several parts; attached from the catalog's model-equiv records, or written by a person), the engine part(s) of that
//   type run in its place (Equiv), each on the subckt pins its pin map names, the pin currents summed onto the subckt pins;
// - with a vendor model whose pin names fit a family the engine knows (half-bridge, high-side and low-side gate drivers,
//   phototransistor optocouplers, triacs, SCRs, fixed three-terminal regulators), that family's part with its default
//   parameters (auto_equiv);
// - else the pins are open (OpenPins): 1 GOhm from every pin to the box's GND pin (else to circuit ground), the GND pin
//   1 GOhm to circuit ground, plus the branches of a generic N-port equivalent (equiv type "nport": g<a>_<b> siemens).
// The load-time notices are subckt.rs diags (W_LIVE_GENERIC, W_NO_MODEL, E_MODEL accurate-only), the DC groups checks.rs
// dc_info (the inner parts' groups through the pin maps).
import type { BscPart } from '../../types';
import { Dev, DEVICES as CORE, dcGroups as coreDcGroups, stG, nv, type Ctx, type LteRec, type ParamSpec } from '../devices';
import type { DevCtor } from './index';
import { J2_DEVICES, J2_OVERRIDE, j2DcGroups } from '../j2';
import { J1_DEVICES, j1DcGroups } from '../j1';
import { J4_DEVICES, j4DcGroups } from '../j4';
import { J6_DEVICES, J6_OVERRIDE, j6DcGroups } from './index';

type Json = Record<string, any>;
/** the engine part type of the JS engine, looked up as JsEngine does */
const ctorOf = (type: string): DevCtor | undefined => J2_OVERRIDE[type] ?? J6_OVERRIDE[type] ?? CORE[type] ?? J2_DEVICES[type] ?? J1_DEVICES[type] ?? J4_DEVICES[type] ?? J6_DEVICES[type];
const groupsOf = (p: BscPart): number[][] => j2DcGroups(p) ?? j1DcGroups(p) ?? j4DcGroups(p) ?? j6DcGroups(p) ?? coreDcGroups(p);

/** subckt.rs NPORT, MULTI: the equiv types of a generic N-port loading model and of a package of several parts */
const NPORT = 'nport';
const MULTI = 'multi';
/** Leak of an open pin (1 GOhm) */
const OPEN_PIN_G = 1e-9;

const str = (p: BscPart, k: string): string | undefined => (typeof p.p?.[k] === 'string' ? p.p[k] : undefined);
/** circuit.rs Part::has: set, not null, not an empty or blank text */
const has = (p: BscPart, k: string) => { const v = p.p?.[k]; return v !== undefined && v !== null && (typeof v !== 'string' || v.trim() !== ''); };
const up = (s: string) => s.replace(/[a-z]/g, ch => ch.toUpperCase());
const isDigit = (c: string | undefined) => c !== undefined && c >= '0' && c <= '9';
const isAlpha = (c: string | undefined) => c !== undefined && ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z'));

/** Pin-name aliases of each role a family maps (subckt.rs GD_ALIASES) */
const GD_ALIASES: [string, string[]][] = [
  ['HIN', ['HIN', 'HI', 'INH', 'IN_H', 'HIN+', 'PWMH']],
  ['LIN', ['LIN', 'LI', 'INL', 'IN_L', 'LIN+', 'PWML']],
  ['IN', ['IN', 'IN+', 'INA', 'INPUT', 'PWM']],
  ['VDD', ['VDD', 'VCC', 'VDDA']],
  ['GND', ['GND', 'VSS', 'COM', 'PGND', 'AGND', '0']],
  ['HO', ['HO', 'HG', 'HDRV', 'DH', 'GH', 'UG', 'TG']],
  ['HS', ['HS', 'VS', 'SW', 'PH', 'LX']],
  ['LO', ['LO', 'LG', 'LDRV', 'DL', 'GL', 'BG']],
  ['VB', ['VB', 'HB', 'BST', 'BOOT', 'BOOST', 'CB']],
  ['OUT', ['OUT', 'OUTA', 'OUTPUT', 'DRV', 'GATE']],
  ['ANODE', ['A', 'ANODE', 'AN', 'LED+', 'LEDA']],
  ['CATHODE', ['K', 'CATHODE', 'KATHODE', 'LED-', 'LEDK']],
  ['TGATE', ['G', 'GATE', 'GT']],
  ['MT1', ['MT1', 'A1', 'T1', 'MT_1']],
  ['MT2', ['MT2', 'A2', 'T2', 'MT_2']],
  ['COLL', ['C', 'COL', 'COLL', 'COLLECTOR']],
  ['EMIT', ['E', 'EMIT', 'EMTR', 'EMITTER']],
  ['BASE', ['B', 'BASE']],
  ['RIN', ['IN', 'VIN', 'VI', 'INPUT', 'VDD']],
  ['ROUT', ['OUT', 'VOUT', 'VO', 'OUTPUT']],
  ['RGND', ['GND', 'COM', 'VSS', '0']],
  ['CSP', ['INP', 'IN+', 'VIN+', '+IN']],
  ['CSN', ['INN', 'IN-', 'INM', 'VIN-', '-IN']],
  ['CSOUT', ['OUT', 'VO', 'VOUT']],
  ['CSVS', ['VS', 'VCC', 'V+', 'VDD']],
  ['CSGND', ['GND', 'VSS']],
  ['CSREF', ['REF']],
  ['CSREF1', ['REF1']],
  ['CSREF2', ['REF2']],
];
/** The families auto_equiv knows, tried in order: engine type, variant, the roles in the part's pin order, the note */
const FAMILIES: [string, string, string[], string][] = [
  ['gatedrv', 'half_bridge', ['HIN', 'LIN', 'VDD', 'GND', 'HO', 'HS', 'LO', 'VB'], 'half-bridge gate driver'],
  ['gatedrv', 'high_boot', ['IN', 'VDD', 'GND', 'HO', 'HS', 'VB'], 'high-side gate driver'],
  ['gatedrv', 'low', ['IN', 'VDD', 'GND', 'OUT'], 'low-side gate driver'],
  ['opto', 'transistor_b', ['ANODE', 'CATHODE', 'COLL', 'EMIT', 'BASE'], 'phototransistor optocoupler'],
  ['opto', 'transistor', ['ANODE', 'CATHODE', 'COLL', 'EMIT'], 'phototransistor optocoupler'],
  ['triac', '', ['MT1', 'MT2', 'TGATE'], 'triac'],
  ['scr', '', ['ANODE', 'CATHODE', 'TGATE'], 'thyristor (SCR)'],
  ['reg', '', ['RIN', 'ROUT', 'RGND'], 'fixed linear regulator'],
  ['csa', 'hs', ['CSP', 'CSN', 'CSOUT', 'CSVS', 'CSGND', 'CSREF1', 'CSREF2'], 'current-sense amplifier'],
  ['csa', 'bidir', ['CSP', 'CSN', 'CSOUT', 'CSVS', 'CSGND', 'CSREF'], 'current-sense amplifier'],
  ['csa', 'uni', ['CSP', 'CSN', 'CSOUT', 'CSVS', 'CSGND'], 'current-sense amplifier'],
];

/** subckt.rs csa_gain: the fixed gain of a TI current-sense amplifier from its part name, null for any other name */
export function csaGain(mpn: string): number | null {
  const u = [...up(mpn)].filter(c => isDigit(c) || isAlpha(c)).join('');
  if (!u.startsWith('INA')) return null;
  const s = u.slice(3), ends = (r: string) => r === '' || !isDigit(r[0]);
  for (const [n, g] of [['210', 200], ['211', 500], ['212', 1000], ['213', 50], ['214', 100], ['215', 75]] as [string, number][]) {
    if (s.startsWith(n) && ends(s.slice(n.length))) return g;
  }
  const G4 = [20, 50, 100, 200], G5 = [10, 20, 50, 100, 200];
  const series: [string, number[]][] = [['180A', G4], ['181A', G4], ['185A', G4], ['240A', G4], ['216A', [25, 50, 100, 200]], ['199A', [50, 100, 200]],
    ['241A', G5], ['241B', G5], ['280A', [20, 50, 100, 200, 500]]];
  for (const [pre, gains] of series) {
    if (!s.startsWith(pre)) continue;
    const r = s.slice(pre.length);
    if (r.length > 0 && r[0] >= '1' && r[0] <= '9' && ends(r.slice(1))) return gains[r.charCodeAt(0) - 49] ?? null;
  }
  return null;
}

/** subckt.rs tube_like: a vacuum-tube part name (12AX7, 6L6GC, ECC83, EL34, KT88, 300B) */
export function tubeLike(mpn: string): boolean {
  const u = [...up(mpn.trim())].filter(c => isDigit(c) || isAlpha(c)).join('');
  const run = (i: number, digit: boolean) => { let k = 0; while (i + k < u.length && isDigit(u[i + k]) === digit) k++; return k; };
  const d1 = run(0, true), l1 = u.length === 0 ? 0 : run(run(0, true), false);
  if (d1 >= 1 && d1 <= 2 && l1 >= 1 && l1 <= 3) {
    const d2 = run(d1 + l1, true), tail = u.length - (d1 + l1 + d2);
    if (d2 >= 1 && d2 <= 3 && tail <= 2 && [...u.slice(d1 + l1 + d2)].every(isAlpha)) return true;
  }
  return ['ECC', 'ECL', 'ECF', 'EL', 'EF', 'EC', 'EZ', 'GZ', 'PCL', 'PCC', 'PL', 'KT'].some(p => u.startsWith(p) && u.length > p.length && [...u.slice(p.length)].every(isDigit))
    || (u.length === 4 && [...u.slice(0, 3)].every(isDigit) && isAlpha(u[3]));
}
/** subckt.rs is_nc: a pin a vendor part may have beside the ones a family maps */
const isNc = (n: string) => n === 'NC' || n === 'N.C.' || n === 'N/C' || (n.startsWith('NC') && [...n.slice(2)].every(c => isDigit(c) || c === '_'));

/** subckt.rs nominal_vout: the nominal output voltage from a fixed regulator's part name (78xx, LM1117-3.3, LP5907_3P8,
 *  LT1963-1.5, LP2985-33), null for an adjustable or unparsed name */
export function nominalVout(mpn: string): number | null {
  const u = up(mpn);
  if (u.includes('ADJ')) return null;
  const i0 = u.indexOf('78');
  if (i0 >= 0) {
    let rest = u.slice(i0 + 2);
    if (rest.startsWith('L') || rest.startsWith('M')) rest = rest.slice(1);
    const d = /^[0-9]*/.exec(rest)![0];
    if (d.length === 2 && (i0 === 0 || !isDigit(u[i0 - 1]))) {
      const v = parseFloat(d);
      // 78L33 / 78M33 / 7833 are the 3.3 V parts: no 78xx makes 33 V
      if (v === 33) return 3.3;
      if (v >= 2 && v <= 40) return v;
    }
  }
  for (let i = 1; i < u.length; i++) {
    if (!isDigit(u[i]) || !(u[i - 1] === '_' || u[i - 1] === '-')) continue;
    let j = i;
    while (j < u.length && isDigit(u[j])) j++;
    if (j + 1 < u.length && (u[j] === 'P' || u[j] === '.' || u[j] === 'V') && isDigit(u[j + 1])) {
      let k = j + 1;
      while (k < u.length && isDigit(u[k])) k++;
      const v = parseFloat(`${u.slice(i, j)}.${u.slice(j + 1, k)}`);
      if (v >= 0.5 && v <= 60) return v;
    } else if (u[i - 1] === '-' && (j === u.length || !(isDigit(u[j]) || isAlpha(u[j]))) && j - i <= 2) {
      const x = parseFloat(u.slice(i, j));
      // two digits: -33 / -50 are 3.3 / 5.0 V; -12 / -15 / -18 are ambiguous (12 V or 1.2 V)
      let v: number;
      if (j - i === 2) { if (x >= 25) v = x / 10; else continue; } else v = x;
      if (v >= 0.5 && v <= 60) return v;
    }
  }
  return null;
}

/** params.rs pin_names_of for a subckt: the names of p.pinout ("name:side ..."), else the pins by number */
export function subcktPinNames(p: BscPart): string[] {
  const po = str(p, 'pinout');
  if (po !== undefined && po.trim() !== '') return po.split(/\s+/).filter(t => t !== '').map(t => t.split(':')[0]);
  return p.pins.map((_, i) => String(i + 1));
}

/** subckt.rs auto_equiv: a live-view equivalent for a vendor subcircuit that has none, from its pin names (and for a
 *  regulator the output voltage in its part name); null for anything else or when a name is ambiguous */
export function autoEquiv(p: BscPart): Json | null {
  const nonEmpty = (k: string) => { const s = str(p, k); return s !== undefined && s.trim() !== ''; };
  if (has(p, 'equiv') || !(nonEmpty('model') || nonEmpty('modelId'))) return null;
  const names = subcktPinNames(p).map(n => up(n.trim()));
  const find = (role: string): number | null => {
    const alias = GD_ALIASES.find(([r]) => r === role)?.[1];
    if (!alias) return null;
    const hits = names.map((n, i) => [n, i] as [string, number]).filter(([n]) => alias.includes(n)).map(([, i]) => i);
    return hits.length === 1 ? hits[0] : null;
  };
  const pick = (roles: string[]): number[] | null => {
    const m: number[] = [];
    for (const r of roles) { const k = find(r); if (k === null) return null; m.push(k); }
    // each role on its own subckt pin, and no subckt pin left over except NC
    const s = new Set(m);
    const restNc = names.every((n, i) => m.includes(i) || isNc(n));
    return s.size === m.length && restNc ? m : null;
  };
  for (const [kind, variant, roles, desc] of FAMILIES) {
    const pins = pick(roles);
    if (!pins) continue;
    const prm: Json = {};
    if (kind === 'scr') { const s = str(p, 'model') ?? str(p, 'value'); if (s !== undefined && tubeLike(s)) continue; }
    if (kind === 'reg') {
      const m = str(p, 'model');
      const mpn = m !== undefined && m.trim() !== '' ? m : str(p, 'value');
      if (mpn === undefined) return null;
      const v = nominalVout(mpn);
      if (v === null) continue;
      prm.vset = v;
    }
    if (kind === 'csa') {
      const m = str(p, 'model');
      const mpn = m !== undefined && m.trim() !== '' ? m : str(p, 'value');
      if (mpn === undefined) return null;
      const g = csaGain(mpn);
      if (g === null) continue;
      prm.gain = g;
    }
    const e: Json = { type: kind, p: prm, pins, auto: true, desc };
    if (variant !== '') e.variant = variant;
    return e;
  }
  return null;
}

/** subckt.rs equiv_value: the equiv of a subckt as stored (an object, or its JSON text) */
function equivValue(p: BscPart): Json | null {
  const e = p.p?.equiv;
  if (typeof e === 'string') { try { const v = JSON.parse(e); return v !== null && typeof v === 'object' ? v : null; } catch { return null; } }
  return e !== undefined && e !== null && typeof e === 'object' ? e : null;
}
/** subckt.rs equiv_json: the declared equiv, else one built from the pin names */
function equivJson(p: BscPart): Json | null {
  const e = p.p?.equiv;
  if (typeof e === 'string') { try { const v = JSON.parse(e); return v !== null && typeof v === 'object' ? v : null; } catch { return null; } }
  if (e !== undefined) return e !== null && typeof e === 'object' ? e : null;
  return autoEquiv(p);
}
export interface Unit { part: BscPart; map: number[] }
type Diag0 = { code: string; message: string; fix: string; severity?: 'error' | 'warning' };
/** subckt.rs equiv_nodes: the internal nodes of a multi equivalent (a network of the vendor's elements; unit pin n + j of
 *  an n-pin box is internal node j, n + nodes the circuit ground), 0 when absent */
export function equivNodes(p: BscPart): number {
  const e = equivJson(p);
  if (!e || e.type !== MULTI) return 0;
  const k = e.nodes;
  return typeof k === 'number' && Number.isInteger(k) && k > 0 ? Math.min(k, 1000) : 0;
}
/** subckt.rs unit_part: one engine part and its pin map from an equivalent {type, variant?, p, pins?}; `nodes` internal
 *  nodes of a multi package (pin index n + j; n + nodes is the circuit ground), null for a single equivalent */
function unitPart(p: BscPart, e: Json, nodes: number | null = null): Unit | Diag0 {
  const bad = (m: string): Diag0 => ({ code: 'E_PARAM', message: `${p.id} (subckt) equiv ${m}.`, fix: `Fix equiv of ${p.id}: {"type": ..., "p": {...}, "pins": [subckt pin per equivalent pin]}.`, severity: 'error' });
  const kind = typeof e.type === 'string' ? e.type : null;
  if (kind === null) return bad('has no type');
  let map: number[];
  if (Array.isArray(e.pins)) {
    if (!e.pins.every((v: unknown) => typeof v === 'number' && Number.isInteger(v) && v >= 0)) return bad('pins must be a list of pin indices');
    map = e.pins.slice();
  } else map = p.pins.map((_, i) => i);
  const top = p.pins.length + (nodes === null ? 0 : nodes + 1);
  const over = map.find(k => k >= top);
  if (over !== undefined) return bad(`pins refers to pin ${over}, but the subckt has ${p.pins.length} pins${nodes !== null ? `, ${nodes} internal nodes and the ground (pin ${p.pins.length + nodes})` : ''}`);
  if (kind === 'subckt') return bad('cannot be another subckt');
  if (!ctorOf(kind)) return bad(`has type ${kind}, which the engine does not support`);
  const inner = { id: p.id, type: kind, pins: map.map(k => (k < p.pins.length ? p.pins[k] : p.pins[0] ?? [0, 0])), p: e.p !== null && typeof e.p === 'object' && !Array.isArray(e.p) ? { ...e.p } : {} } as BscPart;
  if (typeof e.variant === 'string') (inner as Json).variant = e.variant;
  return { part: inner, map };
}
/** subckt.rs equiv_units: the engine parts of a subckt's equivalent with their pin maps; null for none, a generic N-port,
 *  or a multi without units */
export function equivUnits(p: BscPart): Unit[] | Diag0 | null {
  const e = equivJson(p);
  if (!e) return null;
  if (e.type === NPORT) return null;
  if (e.type === MULTI) {
    const us = Array.isArray(e.units) && e.units.length ? e.units : null;
    if (!us) return null;
    const out: Unit[] = [];
    const nodes = equivNodes(p);
    for (const u of us) { const r = unitPart(p, u ?? {}, nodes); if ('code' in r) return r; out.push(r); }
    return out;
  }
  const r = unitPart(p, e);
  return 'code' in r ? r : [r];
}
/** subckt.rs nport_branches: (pin a, pin b or null for circuit ground, siemens) */
function nportBranches(p: BscPart): [number, number | null, number][] {
  const e = equivValue(p);
  if (!e || e.type !== NPORT) return [];
  const n = p.pins.length, out: [number, number | null, number][] = [];
  for (const [k, v] of Object.entries(e.p && typeof e.p === 'object' ? e.p : {})) {
    if (!k.startsWith('g')) continue;
    const rest = k.slice(1), u = rest.indexOf('_');
    if (u < 0) continue;
    const as = rest.slice(0, u), bs = rest.slice(u + 1);
    if (!/^\+?[0-9]+$/.test(as) || typeof v !== 'number') continue;
    const a = parseInt(as, 10), g = v;
    // "n" is circuit ground, and so is a b that does not read as a pin number (Rust: parse().ok() is None)
    const b = bs !== 'n' && /^\+?[0-9]+$/.test(bs) ? parseInt(bs, 10) : null;
    if (a < n && (b === null || (b < n && b !== a)) && Number.isFinite(g) && g > 0) out.push([a, b, g]);
  }
  out.sort((x, y) => x[0] - y[0] || (x[1] === null ? -1 : y[1] === null ? 1 : x[1] - y[1]));
  return out;
}
/** subckt.rs ground_pin: the box's ground pin (GND / VSS / AGND / EP / PAD ...) */
export function groundPin(p: BscPart): number | null {
  const k = subcktPinNames(p).findIndex(n => { const u = up(n); return u === 'GND' || u === 'VSS' || u === '0' || u.startsWith('GND') || u.endsWith('GND') || u === 'EP' || u === 'PAD'; });
  return k >= 0 ? k : null;
}

/** subckt.rs diags: the load-time notices (no model, accurate-only, an approximate or generic equivalent) */
function subcktDiags(p: BscPart): Diag0[] {
  const model = str(p, 'model') ?? str(p, 'modelId') ?? '';
  if (has(p, 'equiv')) {
    const e = equivValue(p);
    if (e && e.approx === true) {
      const how = typeof e.how === 'string' ? e.how : 'a fitted equivalent';
      const fix = e.type === NPORT
        ? 'Press Simulate for the vendor model itself. The live view only loads the pins (supply current, input conductance) and does not compute the part\'s function.'
        : `Press Simulate for the vendor model. The live view's ${typeof e.type === 'string' ? e.type : 'equivalent'} is only a fit to it.`;
      return [{ code: 'W_LIVE_GENERIC', message: `${p.id} (vendor model ${model}) runs in the live view as an approximation: ${how}. Simulate runs the vendor model.`, fix, severity: 'warning' }];
    }
    return [];
  }
  const a = autoEquiv(p);
  if (a) {
    return [{ code: 'W_LIVE_GENERIC', message: `${p.id} (vendor model ${model}) runs live as a generic ${a.desc ?? 'equivalent'} with default thresholds and timing. Simulate runs the vendor model.`,
      fix: `Press Simulate for the vendor model's own timing, or set ${p.id}'s equiv parameters to match its datasheet.`, severity: 'warning' }];
  }
  const m = str(p, 'model');
  if (m === undefined || m.trim() === '') return [{ code: 'W_NO_MODEL', message: `${p.id} has no model: assign one.`, fix: `Double-click ${p.id} and pick a model. Until then its pins are open.`, severity: 'warning' }];
  const lib = str(p, 'lib');
  return [{ code: 'E_MODEL', message: `${p.id} (vendor model ${m}${lib !== undefined ? ` from ${lib}` : ''}) runs only in Simulate. Its pins are open in the live view.`,
    fix: `Press Simulate to run ${p.id}, or give it a behavioural equivalent (equiv).`, severity: 'warning' }];
}

/** subckt.rs OpenPins: no physics, every pin 1 GOhm to the box's GND pin (else to circuit ground), the GND pin 1 GOhm to
 *  circuit ground, and the generic N-port's branches */
class OpenPins extends Dev {
  spec: ParamSpec = {};
  gnd: number | null = null;
  extra_: [number, number | null, number][] = [];
  /** an equivalent that does not build (Rust refuses the part with this E_PARAM) */
  err: Diag0 | null = null;
  setup() {
    this.gnd = groundPin(this.part);
    this.extra_ = nportBranches(this.part);
    this.loadDiags = this.err ? [this.err] : subcktDiags(this.part);
    this.open = !!this.err;
  }
  ref() { return this.gnd !== null ? this.n[this.gnd] : 0; }
  stampA(c: Ctx) {
    const r = this.ref();
    this.n.forEach((n, k) => { if (this.gnd !== k) stG(c, n, r, OPEN_PIN_G); });
    // the box's own ground pin: 1 GOhm to circuit ground too
    if (this.gnd !== null && r !== 0) stG(c, r, 0, OPEN_PIN_G);
    for (const [a, b, g] of this.extra_) stG(c, this.n[a], b === null ? 0 : this.n[b], g);
  }
  accept(c: Ctx) {
    const r = this.ref(), out = this.n.map(() => 0);
    let ig = 0;
    this.n.forEach((n, k) => { out[k] = this.gnd === k ? 0 : OPEN_PIN_G * (nv(c, n) - nv(c, r)); ig += out[k]; });
    // the ground pin returns the leaks
    if (this.gnd !== null) out[this.gnd] = -ig + (r !== 0 ? OPEN_PIN_G * nv(c, r) : 0);
    for (const [a, b, g] of this.extra_) { const i = g * (nv(c, this.n[a]) - (b === null ? 0 : nv(c, this.n[b]))); out[a] += i; if (b !== null) out[b] -= i; }
    this.pinI = out;
  }
}

/** subckt.rs Equiv: one engine part, or the units of a multi equivalent, each behind its pin map. The units are this
 *  engine's own parts: the wrapper hands every engine call to each of them (the internal nodes and branch rows it is
 *  given split among them in order), its pin currents are theirs summed onto the subckt pins, and the type the engine
 *  reads (part.type: the discrete parts, the self-heating ones) is the first unit's. */
class Equiv extends Dev {
  spec: ParamSpec = {};
  units: [Dev, number[]][] = [];
  /** internal nodes of a network package (equiv nodes) */
  nodes = 0;
  private sub: BscPart;
  private _internal: number[] = [];
  private _wired: number[] | null = null;
  private _br = -1;
  private _ev: string[] = [];
  constructor(part: BscPart, n: number[]) {
    super(part, n);
    this.sub = part;
    const self = this;
    const def = (k: string, get: () => any, set: (v: any) => void) => Object.defineProperty(this, k, { get, set, configurable: true, enumerable: true });
    def('internal', () => self._internal, (v: number[]) => { self._internal = v; self._wired = null; });
    def('br', () => self._br, (v: number) => { self._br = v; self.wireBr(); });
    def('changed', () => self.units.some(([d]) => d.changed), (v: boolean) => { for (const [d] of self.units) d.changed = v; });
    def('matrixChanged', () => self.units.some(([d]) => d.matrixChanged), (v: boolean) => { for (const [d] of self.units) d.matrixChanged = v; });
    def('fatal', () => self.units.find(([d]) => d.fatal)?.[0].fatal ?? null, (v: Dev['fatal']) => { for (const [d] of self.units) d.fatal = v; });
    def('events', () => { for (const [d] of self.units) if (d.events.length) { self._ev.push(...d.events); d.events.length = 0; } return self._ev; }, (v: string[]) => { self._ev = v; });
    def('pinI', () => {
      const out = self.n.map(() => 0);
      // a network package's internal nodes (index n and up) are not pins
      for (const [d, map] of self.units) map.forEach((pk, k) => { if (pk < out.length) out[pk] += d.pinI[k] ?? 0; });
      return out;
    }, () => {});
  }
  get discrete() { return this.units.some(([d]) => d.discrete); }
  get hasExtra() { return this.units.length > 0 && this.units[0][0].hasExtra; }
  init(): string[] {
    const prev = this.units.length ? this.save() : null;
    this.sub = { ...this.part, type: 'subckt' } as BscPart;
    const us = equivUnits(this.sub) as Unit[];
    const errs: string[] = [];
    this.units = [];
    this.loadDiags = [];
    this.nodes = equivNodes(this.sub);
    for (const u of us) {
      const C = ctorOf(u.part.type)!;
      // an internal node of the package is numbered by the engine later (wire): node 0 until then
      const d = new C(u.part, u.map.map(k => (k < this.n.length ? this.n[k] : 0)));
      errs.push(...d.init());
      this.loadDiags.push(...d.loadDiags);
      this.units.push([d, u.map]);
    }
    this.loadDiags.push(...subcktDiags(this.sub));
    const d0 = this.units[0][0];
    // the engine reads the unit's type (its discrete state, self-heating), the unit's parameters and its flags
    this.part = { ...this.sub, type: d0.part.type, p: d0.part.p } as BscPart;
    this.p = d0.p;
    this.nl = this.units.some(([d]) => d.nl); this.iter = this.units.some(([d]) => d.iter); this.perStep = this.units.some(([d]) => d.perStep);
    // a package that mixes parts on the Rust interface (limitLoad / converged: a diode) with parts that iterate by update()
    // (a POLY source, a resistor that does not iterate) runs on the Rust interface when any unit does: limitLoad and
    // converged below then also hand the iterating units their update() (a diode array behind a series resistor had
    // the resistor's flag, and its diodes were never limited: 1e287 V)
    this.rust = this.units.some(([d]) => d.rust); this.open = this.units.some(([d]) => d.open);
    this.nInternal = this.nodes + this.units.reduce((s, [d]) => s + d.nInternal, 0);
    this.nBranch = this.units.reduce((s, [d]) => s + d.nBranch, 0);
    this._wired = null;
    if (this._br >= 0) this.wireBr();
    // the parts that talk (warnings, Console lines, text from the Console) talk through the box
    const any = (k: string) => this.units.some(([d]) => typeof (d as any)[k] === 'function');
    const self = this as any;
    if (any('takeDiags')) self.takeDiags = () => this.units.flatMap(([d]) => (typeof (d as any).takeDiags === 'function' ? (d as any).takeDiags() : []));
    if (any('takeLog')) self.takeLog = () => this.units.flatMap(([d]) => (typeof (d as any).takeLog === 'function' ? (d as any).takeLog() : []));
    if (any('textIn')) self.textIn = (s: string) => this.units.some(([d]) => typeof (d as any).textIn === 'function' && (d as any).textIn(s));
    if (prev !== null) this.restore(prev);
    return errs;
  }
  private wireBr() { let b = this._br; for (const [d] of this.units) { if (d.nBranch) { d.br = b; b += d.nBranch; } } }
  /** the internal nodes the engine numbered for the box, given to the units in order (once, before the first stamp) */
  private wire() {
    if (this._wired === this._internal) return;
    // the package's own internal nodes first (subckt.rs Equiv::setup numbers them before its units' own)
    const box = this._internal.slice(0, this.nodes), np = this.n.length;
    let k = this.nodes;
    for (const [d, map] of this.units) {
      // past the internal nodes: the circuit ground (node 0, as built)
      if (this.nodes > 0) map.forEach((pk, j) => { if (pk >= np) d.n[j] = box[pk - np] ?? 0; });
      d.internal = this._internal.slice(k, k + d.nInternal); k += d.nInternal;
    }
    this._wired = this._internal;
  }
  stampA(c: Ctx) { this.wire(); for (const [d] of this.units) d.stampA(c); }
  stampZ(c: Ctx) { this.wire(); for (const [d] of this.units) d.stampZ(c); }
  stampNL(c: Ctx) { this.wire(); for (const [d] of this.units) d.stampNL(c); }
  update(c: Ctx) { let m = 0; for (const [d] of this.units) m = Math.max(m, d.update(c)); return m; }
  limitLoad(c: Ctx, pred: boolean) {
    this.wire(); let lim = false;
    for (const [d] of this.units) {
      if (d.rust) { if (d.limitLoad(c, pred)) lim = true; }
      else if (this.rust && (d.iter || d.nl) && d.update(c) > 0) lim = true;
    }
    return lim;
  }
  converged(c: Ctx) { return this.units.every(([d]) => (d.rust || !this.rust || !(d.iter || d.nl) ? d.converged(c) : d.update(c) === 0)); }
  moved(c: Ctx, xo: Float64Array) { let m = 0; for (const [d] of this.units) m = Math.max(m, d.moved(c, xo)); return m; }
  // every unit sees the step (no short circuit)
  accept(c: Ctx) { this.wire(); for (const [d] of this.units) d.accept(c); }
  dcAccept(c: Ctx) { this.wire(); for (const [d] of this.units) d.dcAccept(c); }
  lte(c: Ctx, o: LteRec) { this.wire(); for (const [d] of this.units) d.lte(c, o); }
  event(c: Ctx) { this.wire(); return this.units.some(([d]) => d.event(c)); }
  nextBreakpoint(t: number) { let b = Infinity; for (const [d] of this.units) b = Math.min(b, d.nextBreakpoint(t)); return b; }
  maxStep() { let m = Infinity; for (const [d] of this.units) m = Math.min(m, d.maxStep()); return m; }
  save(): any {
    if (this.units.length === 1) return this.units[0][0].save();
    return { units: this.units.map(([d]) => d.save()) };
  }
  restore(s: any) {
    if (this.units.length === 1) { this.units[0][0].restore(s); return; }
    if (s && Array.isArray(s.units) && s.units.length === this.units.length) this.units.forEach(([d], k) => d.restore(s.units[k]));
  }
  snap(): any { return this.units.map(([d]) => d.snap()); }
  unsnap(s: any) { if (Array.isArray(s)) this.units.forEach(([d], k) => d.unsnap(s[k])); }
  nlDesc(c: Ctx) { return this.units[0][0].nlDesc(c); }
  // one unit's numbers stand for the package
  extra() { return this.units.length ? this.units[0][0].extra() : null; }
}

/** a subckt part: its equivalent's parts when it has one that builds, else its pins open (an equiv that does not build
 *  is an E_PARAM, as Rust refuses it) */
const Subckt = function (part: BscPart, n: number[]) {
  const us = equivUnits(part);
  if (us === null) return new OpenPins(part, n);
  if ('code' in us) { const d = new OpenPins(part, n); d.err = us; return d; }
  return new Equiv(part, n);
} as unknown as DevCtor;

export const DEVICES: Record<string, DevCtor> = { subckt: Subckt };
export const DISCRETE: string[] = [];
/** checks.rs dc_info for a subckt: the inner parts' groups through their pin maps; open pins: every pin and the GND pin
 *  to ground, or each pin to ground */
export function dcGroups(part: BscPart): number[][] | null {
  if (part.type !== 'subckt') return null;
  const n = part.pins.length;
  const us = equivUnits(part);
  let g: number[][];
  if (us !== null && !('code' in us)) {
    g = [];
    const gndPin = n + equivNodes(part);
    for (const u of us) {
      const m = (k: number) => { const x = k < 0 ? -1 : u.map[k] ?? -1; return x === gndPin ? -1 : x; };
      for (const gr of groupsOf(u.part)) g.push(gr.map(m));
    }
    // checks.rs merge_internal_groups: groups that meet at an internal node of a network package are one group
    if (g.some(gr => gr.some(k => k >= n))) {
      for (let joined = true; joined;) {
        joined = false;
        outer: for (let i = 0; i < g.length; i++) for (let j = i + 1; j < g.length; j++) {
          if (g[i].some(k => k >= n && g[j].includes(k))) { g[i].push(...g.splice(j, 1)[0]); joined = true; break outer; }
        }
      }
      g = g.map(gr => [...new Set(gr.filter(k => k < n))].sort((a, b) => a - b)).filter(gr => gr.length > 0);
    }
  } else {
    const gp = groundPin(part);
    g = gp !== null ? [Array.from({ length: n }, (_, i) => i), [gp, -1]] : Array.from({ length: n }, (_, k) => [k, -1]);
  }
  return g.map(gr => gr.filter(p => p < 0 || p < n));
}
