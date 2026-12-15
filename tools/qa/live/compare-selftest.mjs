// Planted-error proofs of the chunked live-vs-Simulate compare (tests/identity.mjs liveEqualsSimulate for LV-ID2, and the
// LV-ID3 Simulate hash): a Simulate result over one JSON text (E_RESULT_SIZE) is compared and hashed, never skipped.
// Nothing here is part of the suite's item list (the checks themselves run in LV-ID2 and LV-ID3).
//   node tools/qa/live/compare-selftest.mjs   (from a harness root; needs the WASM pkg and the native driver:
//   node tools/qa/live/build.mjs first, or BSPICE_LIVE_PKG / BSPICE_LIVE_NATIVE / BSPICE_TEST_TMP)
// Proofs:
//   1. equivalence: on a spread of examples, tranPick on the compared signals returns the same time axis and the same bits
//      as the full tran result, so the picked read is the same run, not a thinned or shifted one.
//   2. the oversized example (offline-flyback-mcu-12v-24v): the full tran result is over one JSON text (E_RESULT_SIZE,
//      RED); liveEqualsSimulate takes the picked path, compares all 310,930 steps bit for bit and returns no skip (GREEN);
//      a planted 1 % change in the live circuit's source is reported as a mismatch at a step (the streamed compare still
//      fails on a real difference).
//   3. the same example's LV-ID3 hash: the full tran result is over one JSON text; tranArrays + tranHash (hashed in
//      batches) equals the native driver's hash of the same run, every series and every step.
//   4. the ordinary full-result path: a planted 1 % change in the live circuit still fails it.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { examples, readText, short, docTimes, loadWasm, root, NATIVE, tranHash } from './lib.mjs';
import { liveEqualsSimulate } from './tests/identity.mjs';

const CAP = 5000;
const BIG = 'examples/discrete-switching-regulators/offline-flyback-mcu-12v-24v.bsc';
const checks = [];
const say = (ok, what, detail = '') => {
  checks.push({ ok, what, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${what}${detail ? `\n      ${String(detail).replace(/\n/g, ' ').slice(0, 700)}` : ''}`);
};
const m = await loadWasm();
const capOf = f => { const d = JSON.parse(readText(f)); const T = docTimes(d); return { doc: d, T, stop: Math.min(T.stop, CAP * T.maxStep) }; };
/** A planted difference in the live circuit only: the first part with a numeric two-terminal source value (else the first
 *  resistor) scaled by 1 %. Mutates the document and returns the part id ('' when there is none). */
function plantLive(doc) {
  const v = doc.parts.find(p => typeof p.p?.v === 'number' || typeof p.p?.v1 === 'number' || typeof p.p?.amp === 'number');
  const pick = v ?? doc.parts.find(p => p.type === 'res' && typeof p.p?.r === 'number');
  if (!pick) return '';
  if (typeof pick.p.v === 'number') pick.p.v *= 1.01;
  else if (typeof pick.p.v1 === 'number') pick.p.v1 *= 1.01;
  else if (typeof pick.p.amp === 'number') pick.p.amp *= 1.01;
  else pick.p.r *= 1.01;
  return pick.id;
}

// 1. equivalence of the picked read and the full result on the compared signals (spread over the folders).
const all = examples();
const EQ = all.filter((_, k) => k % 97 === 0).filter(f => f !== BIG);
for (const f of EQ) {
  const { doc, T, stop } = capOf(f);
  const json = readText(f);
  let full;
  try { full = m.tran(json, stop, T.maxStep); } catch (e) { say(false, `equivalence ${short(f)}: the full tran result fits`, `tran threw ${e.diags?.[0]?.code ?? e.message}`); continue; }
  // the live engine's nets and parts, as liveEqualsSimulate builds them
  let e, nn, ids;
  try { e = new m.Engine(JSON.stringify({ ...doc, sim: { ...doc.sim, dt: T.maxStep, simulate: { ...doc.sim?.simulate, stop } } })); nn = e.netNames(); ids = [...e.partIds()]; } catch (err) { say(false, `equivalence ${short(f)}: the live engine loads`, String(err.message).slice(0, 120)); e?.free(); continue; }
  e.free();
  const vs = full.series.filter(s => /^V\(/.test(s.name) && nn.includes(s.name.slice(2, -1))).slice(0, 6);
  const is = full.series.filter(s => /^I\([^.)]*\)$/.test(s.name) && ids.includes(s.name.slice(2, -1))).slice(0, 2);
  const names = [...vs, ...is].map(s => s.name);
  const p = m.tranPick(json, stop, T.maxStep, names);
  const fullBy = new Map(full.series.map(s => [s.name, s.values]));
  let bad = '';
  if (p.t.length !== full.t.length) bad = `points ${p.t.length} vs ${full.t.length}`;
  else for (let k = 0; k < full.t.length && !bad; k++) if (!Object.is(p.t[k], full.t[k])) bad = `t[${k}]: ${p.t[k]} vs ${full.t[k]}`;
  for (let k = 0; k < names.length && !bad; k++) {
    const a = fullBy.get(names[k]), b = p.series[k];
    if (!a || !b) { bad = `${names[k]} ${b ? 'is not in the full result' : 'is null from tranPick'}`; break; }
    if (a.length !== b.length) { bad = `${names[k]} points ${b.length} vs ${a.length}`; break; }
    for (let j = 0; j < a.length; j++) if (!Object.is(a[j], b[j])) { bad = `${names[k]}[${j}]: ${b[j]} vs ${a[j]}`; break; }
  }
  say(!bad && names.length > 0, `equivalence ${short(f)}: tranPick = tran on the compared signals, every step`, bad || `${names.length} signals (${vs.length} V, ${is.length} I), ${full.t.length} steps`);
}

// 2. the oversized example: the full result is over one JSON text; the picked read compares every step; a planted change fails.
{
  const { doc, T, stop } = capOf(BIG); const json = readText(BIG);
  let red = '';
  try { const w = m.tran(json, stop, T.maxStep); red = w ? `returned ${w.t.length} points` : 'null'; } catch (e) { red = e.diags?.[0]?.code ?? String(e.message).slice(0, 80); }
  say(red === 'E_RESULT_SIZE', `${short(BIG)}: the full tran result is over one JSON text (E_RESULT_SIZE) at the compare's stop ${stop} s`, red);
  const r = liveEqualsSimulate(m, json, json, T.maxStep, stop);
  say(!r.skip && !r.bad && r.chunked === true && r.need > 0, `${short(BIG)}: liveEqualsSimulate streams the compared signals and compares every step (no skip)`, JSON.stringify({ skip: r.skip ?? null, bad: r.bad ?? null, chunked: r.chunked, need: r.need, n: r.n, V: r.nets?.length, I: r.parts?.length }));
  const md = JSON.parse(json); const who = plantLive(md);
  const p = liveEqualsSimulate(m, JSON.stringify(md), json, T.maxStep, stop);
  say(!!who && !!p.bad && p.chunked === true && p.k < p.n, `${short(BIG)}: a planted 1 % change in the live circuit's ${who || '?'} fails the streamed compare`, JSON.stringify({ bad: p.bad, k: p.k, n: p.n, chunked: p.chunked }));
}

// 3. the oversized example's Simulate hash: tranArrays + batched tranHash equals the native driver's hash.
{
  const { T, stop } = capOf(BIG); const json = readText(BIG);
  if (!fs.existsSync(NATIVE)) say(false, 'the native driver is needed for the hash proof (run node tools/qa/live/build.mjs)', NATIVE);
  else {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'bspice-compare-selftest-'));
    const tsv = path.join(dir, 'cases.tsv');
    fs.writeFileSync(tsv, ['tran', BIG, String(stop), String(T.maxStep)].join('\t') + '\n');
    let out = '';
    try { out = execFileSync(NATIVE, [tsv, '--root', root], { encoding: 'utf8', timeout: 900000, maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'pipe'] }); }
    catch (e) { say(false, 'the native driver runs the oversized tran', String(e.message).slice(0, 200)); }
    fs.rmSync(dir, { recursive: true, force: true });
    const line = out.split(/\r?\n/).find(l => l.startsWith('tran\t')) ?? '';
    const f = line.split('\t'); const nh = f[2] ?? 'MISSING';
    let wh = null, how = '';
    try { wh = tranHash(m.tranArrays(json, stop, T.maxStep)); how = 'tranArrays + hash in batches'; } catch (e) { how = 'tranArrays threw ' + (e.diags?.[0]?.code ?? String(e.message).slice(0, 80)); }
    say(!!nh && nh === wh, `${short(BIG)}: tranArrays + batched hash equals the native driver's hash`, `wasm ${wh ?? 'null'} (${how}); native ${nh} ${f[4] ?? ''}`);
  }
}

// 4. the ordinary full-result path still fails on a planted difference.
{
  const f = 'examples/basics/capacitor-charge-sharing.bsc';
  if (!all.includes(f)) say(false, 'the planted-error example exists', f);
  else {
    const { T, stop } = capOf(f); const json = readText(f);
    const md = JSON.parse(json); const who = plantLive(md);
    const p = liveEqualsSimulate(m, JSON.stringify(md), json, T.maxStep, stop);
    say(!!who && !!p.bad && p.chunked === false, `${short(f)}: a planted 1 % change in the live circuit's ${who || '?'} still fails the full-result compare`, JSON.stringify({ bad: p.bad, k: p.k, n: p.n, chunked: p.chunked }));
  }
}

const bad = checks.filter(c => !c.ok).length;
console.log(`\ncompare self-test: ${checks.length - bad} of ${checks.length} proofs pass${bad ? ` (${bad} failed)` : ''}`);
process.exit(bad ? 1 : 0);
