// LV-ID1 (native live = WASM live), LV-ID6 (the same schedule twice), LV-LR4 (time accumulation, native), LV-ED6 (the
// extended edit schedule on both engines), LV-HB1 (boards of 100+ parts), LV-ID4 (native.ts replays the native replies
// to the WASM hash), LV-ID2 (live at sim.dt = max step = Simulate), LV-ID3 (native Simulate = WASM Simulate).
// Every identity check is bit for bit. A Simulate result too big for one JSON text (E_RESULT_SIZE) is read as typed
// arrays and compared / hashed every step, never skipped: tranPick for LV-ID2's compared signals, tranArrays for LV-ID3.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { register } from 'node:module';
import { root, TMP, NATIVE, examples, readText, short, docTimes, knownDifference, liveSchedule, scheduleInfo, tranHash, check, localPaths, posix, loadWasm } from '../lib.mjs';
import { stressBoards } from '../boards.mjs';

const SCHED = path.join(root, 'tools/qa/live/schedule/id1-sessions.tsv');
const e2Sessions = () => fs.readFileSync(SCHED, 'utf8').split(/\r?\n/).filter(l => l.startsWith('live\t')).map(l => { const f = l.split('\t'); return { file: f[1], total: +f[2], chunks: +f[3] }; });

/** A session for every example: 1/3 of its stop time (at most 20,000 Exact steps), 50 chunks. */
function allSessions() {
  const e2 = new Map(e2Sessions().map(s => [s.file, s]));
  return examples().map(f => {
    if (e2.has(f)) return e2.get(f);
    const d = JSON.parse(readText(f)); const t = docTimes(d);
    return { file: f, total: Math.min(t.stop / 3, 20000 * t.dtExact), chunks: 50 };
  });
}
function boards() {
  const gen = stressBoards().map(b => ({ file: b.file, total: b.total, chunks: 50, board: b.name }));
  // local boards: about 300 live steps each (a 578-part board at its ns step for 2 ms would take minutes)
  const loc = localPaths('live_boards').map(f => ({ file: f, total: Math.min(0.002, 300 * docTimes(JSON.parse(readText(f))).dtExact), chunks: 50, board: path.basename(f, '.bsc'), local: true }));
  return [...gen, ...loc];
}
/** Identity of Simulate runs holds for any prefix: at most CAP max steps of each example keep the slow ones bounded. */
const CAP = 5000;
const shard = (list, n) => { const out = []; for (let k = 0; k < list.length; k += n) out.push(list.slice(k, k + n)); return out; };

export function items(tier) {
  const q = tier === 'quick';
  const out = [];
  const sessions = q ? e2Sessions() : allSessions();
  for (const s of shard(sessions, q ? 15 : 40)) out.push({ group: 'identity', kind: 'id1', sessions: s });
  out.push({ group: 'identity', kind: 'id1', sessions: boards(), hb: true });
  // LV-ED6: the extended schedule (ramp, cap edit, a changed document) on 20 sessions
  const ext = e2Sessions().filter((_, k) => k % 4 === 0).slice(0, 20);
  out.push({ group: 'identity', kind: 'id1', sessions: ext, ext: true });
  // LV-ID4: page-side replay
  const rep = q ? e2Sessions().filter((_, k) => k % 8 === 0) : e2Sessions();
  for (const s of shard(rep, 15)) out.push({ group: 'identity', kind: 'id4', sessions: s });
  // LV-ID2 / LV-ID3
  const ex = examples(); const pick = q ? ex.filter((_, k) => k % 12 === 0) : ex;
  for (const s of shard(pick, q ? 5 : 12)) out.push({ group: 'identity', kind: 'id2', files: s });
  for (const s of shard(q ? ex.filter((_, k) => k % 12 === 6) : ex, q ? 10 : 30)) out.push({ group: 'identity', kind: 'id3', files: s });
  return out;
}

const tmpDir = sub => { const d = path.join(TMP, sub, `${process.pid}-${Math.random().toString(36).slice(2, 8)}`); fs.mkdirSync(d, { recursive: true }); return d; };
/** An edit document for LV-ED6: the first resistor 1.5x and the first capacitor 0.8x (an edit through `edit`). */
function editedDoc(file, dir) {
  const d = JSON.parse(readText(file));
  const r = d.parts.find(p => p.type === 'res' && typeof p.p?.r === 'number'); if (r) r.p.r *= 1.5;
  const c = d.parts.find(p => p.type === 'cap' && typeof p.p?.c === 'number'); if (c) c.p.c *= 0.8;
  const out = path.join(dir, path.basename(file, '.bsc') + '-edit.bsc'); fs.writeFileSync(out, JSON.stringify(d)); return posix(out);
}
function native(tsv, extra = [], timeout = 600000) {
  if (!fs.existsSync(NATIVE)) throw new Error(`no native driver at ${NATIVE}: run node tools/qa/live/build.mjs`);
  const out = execFileSync(NATIVE, [tsv, '--root', root, ...extra], { encoding: 'utf8', timeout, maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'pipe'] });
  const m = new Map(); for (const l of out.split(/\r?\n/)) { const f = l.split('\t'); if (f.length >= 3) m.set(`${f[0]}\t${f[1]}`, f); }
  return m;
}

export async function run(it) {
  const m = await loadWasm();
  const res = [];
  if (it.kind === 'id1') {
    const dir = tmpDir('id1');
    const rows = it.sessions.map(s => ({ ...s, edit: it.ext ? editedDoc(s.file, dir) : '-' }));
    const tsv = path.join(dir, 'cases.tsv');
    fs.writeFileSync(tsv, rows.map(s => ['live', s.file, s.total, s.chunks, s.edit, it.ext ? 'ext' : ''].join('\t')).join('\n') + '\n');
    const t0 = performance.now(); const nat = native(tsv, ['--twice']); const nms = performance.now() - t0;
    for (const s of rows) {
      const name = s.board ? `board:${s.board}` : short(s.file);
      const json = readText(s.file); const editJson = s.edit === '-' ? json : fs.readFileSync(s.edit, 'utf8');
      const w0 = performance.now();
      const h1 = liveSchedule(m, json, editJson, s.total, s.chunks, !!it.ext);
      const stalled = scheduleInfo.stalled;
      const ms = performance.now() - w0;
      const h2 = liveSchedule(m, json, editJson, s.total, s.chunks, !!it.ext);
      const f = nat.get(`live\t${s.file}`) ?? [];
      const nh = f[2] ?? 'MISSING', nh2 = f[5] ?? 'MISSING';
      const id = it.hb ? 'LV-HB1' : it.ext ? 'LV-ED6' : 'LV-ID1';
      const parts = it.hb ? ` (${JSON.parse(json).parts.length} parts${s.local ? ', local' : ''})` : '';
      const mcu = JSON.parse(json).parts.some(p => p.type === 'mcu' || p.type === 'ctrl');
      const tag = h1 === nh ? '' : mcu ? 'D45 (native live leaves WASM live on a circuit with a script part, mcu / ctrl: fixed once, it was the driver reading the t of a console line): ' : 'untriaged: ';
      res.push(check(`${id}:${name}`, h1 === nh, `${tag}wasm ${h1} native ${nh}${parts}${h1 === 'LOADERR' ? ' (both refuse it)' : ''}`, ms));
      // a chunk that used the whole step budget: the live step collapsed after the schedule's edits (Simulate and a
      // fresh live run of the edited circuit go on); the identity still holds, this is its own finding
      if (stalled) res.push(check(`LV-ID1:progress:${name}`, false, `D48: a chunk used the whole budget of ${1e5} steps (the step collapsed after the schedule's setParam / edit)`));
      if (!it.ext && !it.hb) {
        res.push(check(`LV-ID6:wasm:${name}`, h1 === h2, `${h1} then ${h2}`));
        res.push(check(`LV-ID6:native:${name}`, nh === nh2, `${nh} then ${nh2}`));
        const lr = (f[4] ?? '').match(/lr4=(\S+)(.*)/);
        if (lr && lr[1] !== 'LOADERR') res.push(check(`LV-LR4:native:${name}`, lr[1] === 'ok', `${lr[1]}${lr[2]}`));
      }
    }
    res.push(check(`LV-ID1:native-driver:${it.sessions.length}${it.hb ? '-boards' : it.ext ? '-ext' : ''}@${process.pid}`, true, `native ${Math.round(nms)} ms for ${it.sessions.length} sessions x 3`, nms));
    fs.rmSync(dir, { recursive: true, force: true });
  } else if (it.kind === 'id4') {
    const dir = tmpDir('id4');
    const tsv = path.join(dir, 'cases.tsv');
    fs.writeFileSync(tsv, it.sessions.map(s => ['live', s.file, s.total, s.chunks].join('\t')).join('\n') + '\n');
    native(tsv, ['--dump', dir]);
    register(pathToFileURL(path.join(root, 'ui/tests/ts-hooks.mjs')).href);
    const { nativeModule } = await import(pathToFileURL(path.join(root, 'ui/src/engine/live/native.ts')).href);
    for (const s of it.sessions) {
      const json = readText(s.file);
      const want = liveSchedule(m, json, json, s.total, s.chunks);
      const bin = path.join(dir, path.basename(s.file, '.bsc') + '.bin');
      if (!fs.existsSync(bin)) { res.push(check(`LV-ID4:${short(s.file)}`, want === 'LOADERR', `no native replies (wasm ${want})`)); continue; }
      const b = fs.readFileSync(bin); let o = 0; const recs = [];
      while (o < b.length) { const len = b.readUInt32LE(o); o += 4; const ol = b.readUInt32LE(o); const op = b.toString('utf8', o + 4, o + 4 + ol); const rep = b.subarray(o + 4 + ol, o + len); recs.push([op, rep.buffer.slice(rep.byteOffset, rep.byteOffset + rep.length)]); o += len; }
      let k = 0;
      const tr = op => { const r = recs[k++]; if (!r || r[0] !== op) throw new Error(`replay: expected ${r && r[0]}, got ${op} at ${k - 1}`); return { buf: r[1], sid: 1 }; };
      let got;
      try { got = liveSchedule(nativeModule(tr), json, json, s.total, s.chunks); } catch (e) { got = 'THROW ' + e.message; }
      res.push(check(`LV-ID4:${short(s.file)}`, got === want, `replayed ${got} wasm ${want} (${k} of ${recs.length} replies used)`));
    }
    fs.rmSync(dir, { recursive: true, force: true });
  } else if (it.kind === 'id2') {
    for (const f of it.files) res.push(id2(m, f));
  } else if (it.kind === 'id3') {
    const dir = tmpDir('id3'); const tsv = path.join(dir, 'cases.tsv');
    const runs = it.files.map(f => { const d = JSON.parse(readText(f)); const t = docTimes(d); return { f, stop: Math.min(t.stop, CAP * t.maxStep), maxStep: t.maxStep }; });
    fs.writeFileSync(tsv, runs.map(r => ['tran', r.f, String(r.stop), String(r.maxStep)].join('\t')).join('\n') + '\n');
    const nat = native(tsv);
    for (const r of runs) {
      const w0 = performance.now(); const json = readText(r.f); let wh, how = '';
      try { const wr = m.tran(json, r.stop, r.maxStep); wh = wr ? tranHash(wr) : null; } catch (e) { const code = e.diags?.[0]?.code; wh = code === 'E_RESULT_SIZE' ? null : 'ERR ' + (code ?? String(e.message).slice(0, 40)); }
      // wasm's full `tran` turns its result into one JSON text: a run of hundreds of thousands of points over every net and
      // part current is too big for it (E_RESULT_SIZE since 1.0.1; null from an older pkg). Such a run is read as typed
      // arrays instead (tranArrays: every series, every step, no text in between) and hashed in batches with the same FNV-1a
      // over the same bytes, so it is compared with native instead of skipped.
      if (wh === null) {
        try { wh = tranHash(m.tranArrays(json, r.stop, r.maxStep)); how = ' (typed arrays, hashed in batches: the full result is over one JSON text)'; }
        catch (e) { const code = e.diags?.[0]?.code; wh = 'ERR ' + (code ?? String(e.message).slice(0, 40)); }
      }
      const nf = nat.get(`tran\t${r.f}`) ?? []; const nh = nf[2] ?? 'MISSING';
      const bothErr = wh.startsWith('ERR') && nh.startsWith('ERR');
      res.push(check(`LV-ID3:${short(r.f)}`, wh === nh || bothErr, `wasm ${wh} native ${nh} ${nf[4] ?? ''}${how}`, performance.now() - w0));
    }
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return res;
}

/** LV-ID2: the live engine with sim.dt = setDt = Simulate's max step takes Simulate's steps, bit for bit, every step up
 *  to and including the stop time (the live run takes the stop of its Setup as Simulate does: first step and breakpoint). */
function id2(m, f) {
  const id = `LV-ID2:${short(f)}`; const w0 = performance.now();
  const json = readText(f); const doc = JSON.parse(json); const t = docTimes(doc);
  const kd = knownDifference(doc);
  if (kd) return check(id, true, `known difference: ${kd}`, 0, true);
  const stop = Math.min(t.stop, CAP * t.maxStep);
  // Simulate's first step and its last steps come from its stop (engine.rs start_tran_until, stop_bp); the live view takes
  // both from the stop of the document's Setup (live.rs first_step), so liveEqualsSimulate gives the live run this stop
  const r = liveEqualsSimulate(m, json, json, t.maxStep, stop);
  if (r.skip) return check(id, true, r.skip, 0, true);
  const { bad, k, n, off, nets, parts, need, chunked } = r;
  const tag = !bad ? '' : k + off === 1 ? 'D44 (the first step: live and Simulate one unit in the last place apart; fixed once, the live first step now comes from the exact max step of setDt): ' : 'untriaged: ';
  const via = chunked ? ' (Simulate streamed as typed arrays: the full result is over one JSON text)' : '';
  return check(id, !bad, (bad ? `${tag}${bad} (step ${k + off} of ${n})` : `${need} steps the same bits (${nets.length} V, ${parts.length} I)`) + via, performance.now() - w0);
}

/** Live (sim.dt = setDt = maxStep, the Setup's stop = `stop`) against Simulate of `simJson` to `stop` at maxStep: the first
 *  step where the times or the bits of up to 6 node voltages and 2 part currents differ, every step up to and including the
 *  stop (Simulate lands on its stop breakpoint; the live run lands on its Setup's stop the same way, then runs on).
 *
 *  Simulate's result is read whole when it fits one JSON text. A run of a big circuit over hundreds of thousands of steps is
 *  over that limit (tran throws E_RESULT_SIZE): the comparison then reads only the signals it compares, as typed arrays
 *  (tranPick: the same names in the same order, the full run at the same stop and max step, not thinned), and every step is
 *  still compared bit for bit. `chunked` says which path was taken. */
export function liveEqualsSimulate(m, liveJson, simJson, maxStep, stop) {
  // the stop as a Setup holds it, a short decimal: a capped stop like 5000 x 9.999999999999999e-6 = 0.049999999999999996
  // came to the live engine through serde_json, whose float parser is not correctly rounded (0.05), while Simulate got the
  // number itself, so the live run landed one unit in the last place off (LV3: 7 examples, the last 1 or 2 steps)
  stop = Number(stop.toPrecision(15));
  // Simulate first, whole: a refusal other than the size limit is nothing to compare; the size limit (E_RESULT_SIZE, or
  // null from an older pkg) falls through to the picked read below, once the signals are known
  let w = null;
  try { w = m.tran(simJson, stop, maxStep); } catch (e) { if (e.diags?.[0]?.code !== 'E_RESULT_SIZE') return { skip: `Simulate refuses it (${e.diags?.[0]?.code ?? 'error'}): nothing to compare` }; }
  let e;
  const doc = JSON.parse(liveJson);
  try { e = new m.Engine(JSON.stringify({ ...doc, sim: { ...doc.sim, dt: maxStep, simulate: { ...doc.sim?.simulate, stop } } })); } catch (err) { return { bad: `live refuses what Simulate runs: ${String(err.message).slice(0, 160)}`, k: 0, n: 0, off: 0, nets: [], parts: [] }; }
  e.setDt(maxStep);
  const nn = e.netNames(); const ids = [...e.partIds()];
  let chunked = false;
  if (!w || !w.series) {
    // the full result is over one JSON text: ask for the signals this comparison keeps, in the order Simulate lists them
    // (V(net) for every net, then I(part) for every part); `thin` is not set, so the run is not thinned. A name the run
    // does not have (the ground net, a multi-pin part's pins) comes back null and is left out, as the filters below did.
    const names = [...nn.map(n => `V(${n})`), ...ids.map(id => `I(${id})`)];
    let p;
    try { p = m.tranPick(simJson, stop, maxStep, names); } catch (err) { e.free(); return { skip: `Simulate refuses it (${err.diags?.[0]?.code ?? 'error'}): nothing to compare` }; }
    const series = []; for (let k = 0; k < names.length; k++) if (p.series[k]) series.push({ name: names[k], values: p.series[k] });
    w = { t: p.t, series }; chunked = true;
  }
  const vs = w.series.filter(s => /^V\(/.test(s.name) && nn.includes(s.name.slice(2, -1))).slice(0, 6);
  const is = w.series.filter(s => /^I\([^.)]*\)$/.test(s.name) && ids.includes(s.name.slice(2, -1))).slice(0, 2);
  const nets = vs.map(s => nn.indexOf(s.name.slice(2, -1))); const parts = is.map(s => ids.indexOf(s.name.slice(2, -1)) >>> 0);
  e.setSampler(Int32Array.from(nets), Uint32Array.from(parts), 1e-300);
  const W = 1 + nets.length + parts.length; const rows = []; let tt = 0, guard = 0, stopped = '';
  const n = w.t.length;
  while (tt < w.t[n - 1] && guard++ < 1e5) {
    const r = e.advance(stop / 50, 1e9); tt = r.t;
    const k = e.sampledLen(); const o = new Float64Array(k); e.takeSamples(o); for (const x of o) rows.push(x);
    if (r.stopped) { stopped = (r.diags || []).map(d => d.code).join(','); break; }
  }
  e.free();
  // live rows start at the first step; Simulate starts with t = 0 unless it starts with uic (ic on a cap / inductor)
  const off = w.t[0] === 0 ? 1 : 0;
  // every step up to and including the stop (LV3: the last steps were left out while the live run had no stop breakpoint)
  const need = n - off;
  let k = 0, bad = '';
  for (; k < need; k++) {
    const lt = rows[k * W], st = w.t[k + off];
    if (lt === undefined) { bad = `live stopped at row ${k} (${stopped || 'no rows'})`; break; }
    if (lt !== st) { bad = `time ${k + off}: live ${lt} Simulate ${st}`; break; }
    let c = 0;
    for (; c < nets.length; c++) if (!Object.is(rows[k * W + 1 + c], vs[c].values[k + off])) break;
    if (c < nets.length) { bad = `${vs[c].name} at t = ${st}: live ${rows[k * W + 1 + c]} Simulate ${vs[c].values[k + off]}`; break; }
    for (c = 0; c < parts.length; c++) if (!Object.is(rows[k * W + 1 + nets.length + c], is[c].values[k + off])) break;
    if (c < parts.length) { bad = `${is[c].name} at t = ${st}: live ${rows[k * W + 1 + nets.length + c]} Simulate ${is[c].values[k + off]}`; break; }
  }
  return { bad, k, n, off, nets, parts, need, chunked };
}
