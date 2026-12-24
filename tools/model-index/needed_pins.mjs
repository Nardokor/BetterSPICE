// Which subcircuit pins an op-amp or comparator symbol must not leave out.
//
// The library draws a fitted vendor op-amp or comparator as the 5-pin symbol. Simulate puts a pin the symbol has no place for on 1 GOhm to
// ground: an LM311 whose emitter pin is open never goes low, an LT1784 on +-5 V is shut down by its open shutdown pin. This tool simulates
// every such part as the symbol. Where the output is wrong it wires the left-out pins, one, then two of them, to the negative supply, to 0 V
// or to the positive supply, and leaves the others as Simulate does. A pin counts only when the output is wrong without it and right with it,
// on at least two supplies with the same wiring. A pin that only changes the result does not count. No list of names, only the result.
//
//   node tools/model-index/needed_pins.mjs measure --catalog DIR --exe bspice.exe --results FILE [--jobs 2] [--ids FILE]
//        one line per part in FILE, as it goes, with every output and the wiring that made it right. Run again: only parts without a line
//        for their present pin map
//   node tools/model-index/needed_pins.mjs write --catalog DIR --results FILE [--equiv DIR2] [--apply]
//        puts them in DIR/model-equiv/<kind>.json as {equiv, needs, how}: `needs` = the pins (0 = first pin of the .subckt) with their names.
//        The library then draws the part with all its pins (ModelDialog.tsx). `equiv` is what its live view runs: a comparator's stored
//        fit with its low level on the needed pin, else the vendor's own network from DIR2 (`bspice models equiv --family multi --ids FILE
//        --out DIR2`), else a loading model that computes nothing
//   node tools/model-index/needed_pins.mjs ids --catalog DIR --results FILE
//        the ids that need a pin, one per line
//
// `models equiv` and adopt_generic.py do not know `needs`: run `write` again after them.
//
// Run it after adopt_generic.py: it reads the fits that are in the catalog. Models: BSPICE_MODELS, ngspice: BSPICE_NGSPICE.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { pathToFileURL } from 'node:url';

/** Pins the library never drops, by name (ModelDialog.tsx DRIVE_PIN): such a part has all its pins already. */
export const DRIVE_PIN = /^(v?in\w*|vcc\w*|vdd\w*|v\+|vs\+?|vpos|vbat|vbus|en\w*|shdn\w*|sd|on|ctrl)$/i;
const TYPES = { opamp: ['INP', 'OUT', 'OUT', 'VP', 'VN'], comparator: ['INP', 'INN', 'OUT', 'VP', 'VN'] };
const SUPPLIES = { comparator: [['+-5 V', 5, -5], ['5 V', 5, 0], ['3 V', 3, 0]], opamp: [['+-5 V', 5, -5], ['5 V', 5, 0], ['+-15 V', 15, -15], ['+-2.5 V', 2.5, -2.5]] };

const json = f => JSON.parse(fs.readFileSync(f, 'utf8'));
/** Every record of DIR/<sub>: id -> record. */
function records(dir) {
  const out = new Map();
  if (!fs.existsSync(dir)) return out;
  for (const f of fs.readdirSync(dir)) if (/^[a-z].*\.json$/.test(f) && f !== 'index.json') for (const [i, r] of Object.entries(json(path.join(dir, f)).models ?? {})) out.set(i, r);
  return out;
}
function entries(dir) {
  const out = new Map();
  for (const f of fs.readdirSync(dir)) if (/^models-.*\.json$/.test(f)) { const j = json(path.join(dir, f)); for (const e of Array.isArray(j) ? j : Object.values(j).find(Array.isArray) ?? []) if (!out.has(e.id)) out.set(e.id, e); }
  return out;
}
export const leftOut = (e, fit) => e.pins.map((_, k) => k).filter(k => !fit.pinmap.includes(k));
/** The library draws this fit as a symbol that leaves out a pin. */
export const asSymbol = (e, fit) => !!e && !!TYPES[fit.type] && /^(exact|approx)$/.test(fit.class) && Array.isArray(fit.pinmap) && fit.pinmap.length === 5 && !e.encrypted &&
  leftOut(e, fit).length > 0 && !leftOut(e, fit).some(k => DRIVE_PIN.test(e.pins[k].trim()));

/** A circuit for one part. `tie`: null = the symbol as the library places it, else pin -> 'n' | '0' | 'p', the others on 1 GOhm to ground, as Simulate does. */
export function circuit(e, fit, [, vp, vn], inputs, tie) {
  const nets = ['0'], at = n => { let k = nets.indexOf(n); if (k < 0) { nets.push(n); k = nets.length - 1; } return [k * 4, 0]; };
  const parts = [], src = (n, v) => parts.push({ id: 'V' + parts.length, type: 'vdc', pins: [at(n), at('0')], p: { v } }), res = (a, b, r) => parts.push({ id: 'R' + parts.length, type: 'res', pins: [at(a), at(b)], p: { r } });
  const N = vn ? 'VN' : '0', of = n => (n === 'VN' ? N : n);
  src('VP', vp);
  if (vn) src('VN', vn);
  for (const [n, v] of Object.entries(inputs)) src(n, v);
  if (fit.type === 'comparator') res('VP', 'OUT', 1e4); else res('OUT', '0', 1e4);
  const p = { model: e.mpn, lib: e.file, libSource: e.source, modelId: e.id, modelLine: e.line }, roles = TYPES[fit.type].map(of);
  if (!tie) parts.push({ id: 'DUT', type: fit.type, ...(fit.variant ? { variant: fit.variant } : {}), pins: roles.map(at), p: { ...p, pinmap: fit.pinmap } });
  else {
    const pins = e.pins.map((_, k) => {
      const j = fit.pinmap.indexOf(k);
      if (j >= 0) return roles[j];
      if (tie[k]) return { n: N, 0: '0', p: 'VP' }[tie[k]];
      res('X' + k, '0', 1e9);
      return 'X' + k;
    });
    parts.push({ id: 'DUT', type: 'subckt', pins: pins.map(at), p: { ...p, pinout: pins.map((_, k) => `p${k}:${k % 2 ? 'r' : 'l'}`).join(' ') } });
  }
  parts.push({ id: 'GND', type: 'gnd', pins: [at('0')] });
  return JSON.stringify({ doc: JSON.stringify({ bsc: 1, name: 'pins', parts, wires: [], labels: nets.slice(1).map(n => ({ name: n, at: at(n) })) }), checks: [['OUT', -1e9, 1e9]] });
}

function runner(exe, catalog) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-pins-'));
  let n = 0;
  const run = text => new Promise(done => {
    const f = path.join(dir, `${n++}.json`);
    fs.writeFileSync(f, text);
    execFile(exe, ['models', 'smoke-one', f], { timeout: 40000, windowsHide: true, env: { ...process.env, BETTERSPICE_CATALOG: catalog } }, (_, out) => {
      fs.rmSync(f, { force: true });
      try { done(JSON.parse(out).v?.OUT ?? null); } catch { done(null); }
    });
  });
  return { run, end: () => fs.rmdirSync(dir) };
}

/** The output of the part at one supply, and whether it is right: an op-amp follower within 0.1 V of its input, a comparator within 1.5 V of the
 *  positive supply (10 kOhm there) or higher than half of it, and down again within 0.6 V of a rail with the inputs the other way round. */
export async function output(run, e, fit, supply, tie) {
  const [, vp, vn] = supply;
  if (fit.type === 'opamp') {
    const want = vn ? 1 : 2, v = await run(circuit(e, fit, supply, { INP: want }, tie));
    return { v: [v], ok: v !== null && Math.abs(v - want) < 0.1 };
  }
  const m = vn ? 0 : vp > 4 ? 2 : 1, d = vp > 4 ? 1 : 0.5;
  const hi = await run(circuit(e, fit, supply, { INP: m + d, INN: m }, tie));
  if (hi === null || hi < vp / 2 || hi > 1.1 * vp + 0.2) return { v: [hi], ok: false };
  const lo = await run(circuit(e, fit, supply, { INP: m, INN: m + d }, tie));
  return { v: [hi, lo], ok: lo !== null && lo < 0.6 && lo > vn - 0.6 && hi - lo > vp / 3 };
}

/** The wirings to try, fewest pins first: one pin, two pins (up to four left-out pins), each at V-, 0 V and V+. */
export function wirings(left) {
  const one = left.flatMap(k => ['n', '0', 'p'].map(t => ({ [k]: t }))), two = [];
  if (left.length <= 4) for (const a of one) for (const b of one) if (Number(Object.keys(a)[0]) < Number(Object.keys(b)[0])) two.push({ ...a, ...b });
  return [...one, ...two];
}

/** The pin of a comparator that sets its low level (LM311's emitter, a ground pin beside V-): right with it at V- and at 0 V on +-5 V, and
 *  the low level goes with it. The live comparator can run with its low level on that pin. Any other needed pin (a shutdown, a latch) does
 *  something the live part does not, and the part gets no live view. */
async function lowLevelPin(run, e, fit, needs) {
  if (fit.type !== 'comparator' || needs.length !== 1) return null;
  const s = SUPPLIES.comparator[0], low = [];
  for (const t of ['n', '0']) { const r = await output(run, e, fit, s, { [needs[0]]: t }); if (!r.ok) return null; low.push(r.v[1]); }
  return low[0] < -4 && Math.abs(low[1]) < 0.6 ? needs[0] : null;
}

/** One part: {id, mpn, type, pinmap, needs, tie, low, supplies}. `needs` is empty when the symbol is right, or when no wiring tried makes the part right. */
export async function measure(run, e, fit) {
  const list = SUPPLIES[fit.type], out = { id: e.id, mpn: e.mpn, type: fit.type, pinmap: fit.pinmap, pins: e.pins, needs: [], supplies: {} };
  for (const s of list) out.supplies[s[0]] = { symbol: await output(run, e, fit, s, null) };
  const wrong = list.filter(s => !out.supplies[s[0]].symbol.ok), fine = list.filter(s => out.supplies[s[0]].symbol.ok);
  if (!wrong.length) return out;
  for (const tie of wirings(leftOut(e, fit))) {
    const got = [];
    for (const s of wrong) {
      // at 5 V alone V- is 0 V: the same circuit
      const r = await output(run, e, fit, s, tie);
      if (r.ok) got.push([s, r]);
      else if (!got.length && wrong.length + fine.length - wrong.indexOf(s) - 1 < 2) break;
    }
    if (!got.length) continue;
    // right where the symbol is right too, and on two supplies at least
    let both = got.length;
    for (const s of fine) if ((await output(run, e, fit, s, tie)).ok) both++; else both = -9;
    if (both < 2) continue;
    for (const [s, r] of got) out.supplies[s[0]].wired = r;
    const needs = Object.keys(tie).map(Number).sort((a, b) => a - b);
    return { ...out, needs, tie, low: await lowLevelPin(run, e, fit, needs) };
  }
  return out;
}

const readResults = f => { const m = new Map(); if (f && fs.existsSync(f)) for (const l of fs.readFileSync(f, 'utf8').split('\n')) if (l.endsWith('}')) { const r = JSON.parse(l); m.set(r.id, r); } return m; };
const same = (r, fit) => !!r && r.type === fit.type && JSON.stringify(r.pinmap) === JSON.stringify(fit.pinmap) && (!r.needs.length || r.low !== undefined);

/** The needed pins of a measured part, stricter than the measurement: wrong on +-5 V or on 5 V (a part that fails only on +-15 V or +-2.5 V is
 *  outside its supply range there), and an op-amp within 0.05 V once wired. */
export function needed(r) {
  if (!r.needs.length) return [];
  const right = x => x.ok && (r.type !== 'opamp' || [1, 2].some(w => Math.abs(x.v[0] - w) < 0.05));
  const fixed = Object.entries(r.supplies).filter(([, x]) => !x.symbol.ok && x.wired && right(x.wired)).map(([s]) => s);
  const fine = Object.values(r.supplies).filter(x => x.symbol.ok).length;
  return fixed.length + fine > 1 && fixed.some(s => s === '+-5 V' || s === '5 V') ? r.needs : [];
}

/** The vendor's own network, translated part for part: it follows every pin. A fitted block of the same run does not. */
const isNetwork = r => r?.equiv?.type === 'multi' && !r.over_limit && (r.equiv.units ?? []).length > 0 && !r.equiv.units.some(u => TYPES[u.type]);

/** The model-equiv record of a part that needs its pins. With a low-level pin the live view runs the stored fit behind the part's own pins, its
 *  low level on that pin. Else `network`, when there is one. Else a loading model that computes nothing: the live view must not show an
 *  output the open pin would stop. */
export function record(fit, r, network) {
  const needs = r.needs.map(k => [k, r.pins[k]]);
  if (Number.isInteger(r.low)) {
    const pins = [...fit.pinmap];
    pins[4] = r.low;
    const err = Math.max(0, ...Object.values(fit.fit_err ?? {}).filter(Number.isFinite));
    return { equiv: { type: fit.type, p: { ...fit.params }, pins }, err, max: err, band: [0, 0], how: 'comparator fitted to the vendor model', needs };
  }
  if (isNetwork(network)) return { ...network, needs };
  return { equiv: { type: 'nport', p: {} }, err: 0, max: 0, band: [0, 0], how: 'its pins only, without its function', needs };
}

async function main() {
  const [cmd, ...a] = process.argv.slice(2), opt = (n, d) => { const i = a.indexOf(n); return i < 0 ? d : a[i + 1]; };
  const cat = opt('--catalog'), results = opt('--results');
  if (!cat || !results || !['measure', 'write', 'ids'].includes(cmd)) { console.log('needed_pins.mjs measure|ids|write --catalog DIR --results FILE (see the head of this file)'); process.exit(2); }
  const ents = entries(cat), fits = records(path.join(cat, 'model-params')), have = readResults(results);
  const parts = [...fits].map(([i, f]) => [ents.get(i), f]).filter(([e, f]) => asSymbol(e, f));
  if (cmd === 'measure') {
    const only = opt('--ids') && new Set(fs.readFileSync(opt('--ids'), 'utf8').split(/\s+/)), todo = parts.filter(([e, f]) => (!only || only.has(e.id)) && !same(have.get(e.id), f)), total = todo.length;
    console.log(`${parts.length} symbols leave out a pin, ${total} to measure`);
    const { run, end } = runner(opt('--exe', 'bspice'), cat);
    let n = 0;
    await Promise.all(Array.from({ length: Number(opt('--jobs', 2)) }, async () => {
      while (todo.length) {
        const [e, f] = todo.shift(), r = await measure(run, e, f);
        fs.appendFileSync(results, JSON.stringify(r) + '\n');
        console.log(`${++n}/${total} ${r.mpn} ${r.needs.length ? 'needs ' + r.needs.map(k => r.pins[k]).join(' ') : Object.values(r.supplies).filter(s => s.symbol.ok).length > 1 ? 'right' : 'no wiring helps'}`);
      }
    }));
    end();
    return;
  }
  if (cmd === 'ids') { for (const [e, f] of parts) if (same(have.get(e.id), f) && needed(have.get(e.id)).length) console.log(e.id); return; }
  // write
  const nets = opt('--equiv') ? records(opt('--equiv')) : new Map();
  const dir = path.join(cat, 'model-equiv'), want = new Map(parts.filter(([e, f]) => same(have.get(e.id), f) && needed(have.get(e.id)).length).map(([e, f]) => [e.id, record(f, have.get(e.id), nets.get(e.id))]));
  const missing = parts.filter(([e, f]) => !same(have.get(e.id), f)).length;
  let put = 0, gone = 0, kept = 0;
  const at = new Map();
  for (const f of fs.readdirSync(dir)) if (/^[a-z].*\.json$/.test(f) && f !== 'index.json') {
    const j = json(path.join(dir, f));
    let touched = false;
    for (const [i, r] of Object.entries(j.models ?? {})) {
      at.set(i, f);
      // an older record of this tool goes; any other record (a network of the vendor model) stays: the part has no fit in the way of it
      if (r.needs && !want.has(i)) { delete j.models[i]; gone++; touched = true; }
      else if (want.has(i)) { if (r.needs || r.equiv?.type === 'nport') { j.models[i] = want.get(i); put++; touched = true; } else { r.needs = want.get(i).needs; kept++; touched = true; } }
    }
    const kind = f.replace(/(-\d+)?\.json$/, '');
    if (!/-([2-9]|\d\d+)\.json$/.test(f)) for (const [i, r] of want) if (!at.has(i) && ents.get(i).kind === kind && !fs.readdirSync(dir).some(g => g !== f && g.replace(/(-\d+)?\.json$/, '') === kind && json(path.join(dir, g)).models?.[i])) { j.models[i] = r; at.set(i, f); put++; touched = true; }
    if (!touched) continue;
    j.models = Object.fromEntries(Object.entries(j.models).sort(([x], [y]) => (x < y ? -1 : 1)));
    if ('count' in j && !('parts' in j)) j.count = Object.keys(j.models).length;
    if (a.includes('--apply')) fs.writeFileSync(path.join(dir, f), JSON.stringify(j));
  }
  const how = { network: 0, low: 0, none: 0 };
  for (const r of want.values()) how[r.equiv.type === 'nport' ? 'none' : r.equiv.type === 'comparator' ? 'low' : 'network']++;
  console.log(`live view: ${how.network} the vendor's network, ${how.low} the comparator fit, ${how.none} none`);
  console.log(`${want.size} parts need a pin their symbol leaves out: ${put} written, ${kept} with a record of their own, ${gone} old ones taken out, ${missing} symbols not measured${a.includes('--apply') ? '' : ' (dry run: add --apply)'}`);
  const lost = [...want.keys()].filter(i => !at.has(i));
  if (lost.length) { console.log('no file for the kind of', lost.join(' ')); process.exit(1); }
}
if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) await main();
