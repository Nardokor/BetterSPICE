// QA: analyses plot only what the user probed, in the browser (WASM engine) and the desktop path (Tauri `simulate`
// mocked with ngspice-shaped results), plus All signals, cross-probing, progress / cancel, errors, stale runs,
// cursors / zoom / CSV / PNG and a large accurate-mode result.
//   node tools/qa/analysis.mjs [--url http://localhost:4401/] [--fixture <ngspice result json>] [--only <regex on test name>]
// Start the UI first: cd ui && npx vite build && npx vite preview --port 4401
// The large-result test reads the dump of crates/bs-models/tests/accurate_big.rs (BS_DUMP=<file>); skipped without it.
import fs from 'node:fs';
import path from 'node:path';
import { launch, sleep, opt, root, writeJson, gridToScreen, localFile } from './lib.mjs';

const ONLY = new RegExp(opt('--only', '.'));
const FIXTURE = opt('--fixture', process.env.BS_FIXTURE ?? '');
const results = [];
let failed = 0;
const { browser, page, boot, takeErrors, shot } = await launch({ width: 1600, height: 1000 });
await boot();

async function test(name, fn) {
  if (!ONLY.test(name)) return;
  takeErrors();
  const t0 = Date.now();
  const r = { name, ok: true, notes: [] };
  const check = (cond, msg) => { if (!cond) { r.ok = false; r.notes.push('FAIL ' + msg); } };
  try { await fn(check, m => r.notes.push(m)); }
  catch (e) { r.ok = false; r.notes.push('THREW ' + (e?.stack || e)); }
  const errs = takeErrors().filter(e => !/favicon/.test(e));
  if (errs.length) { r.ok = false; r.notes.push('page errors: ' + errs.join(' | ')); }
  r.ms = Date.now() - t0;
  if (!r.ok) { failed++; await shot('analysis-fail-' + name.replace(/\W+/g, '_')).catch(() => {}); }
  results.push(r);
  console.log(`${r.ok ? 'ok  ' : 'FAIL'} ${name} (${r.ms} ms)${r.notes.length ? '\n     ' + r.notes.join('\n     ') : ''}`);
}

// ---------- page helpers ----------
await page.evaluate(() => {
  const A = () => window.__bs.A;
  window.__qa = {
    async run(kind) {
      await window.__bs.runAnalysis(kind);
      await new Promise(r => setTimeout(r, 120));
      return window.__qa.res();
    },
    res() {
      const r = A().analysisResult.value;
      const legend = [...document.querySelectorAll('main.analysis .wave-legend .lg, main.analysis .wave-pane-head .lg')].map(e => e.textContent);
      const hint = document.querySelector('main.analysis .an-noprobe')?.textContent ?? null;
      const err = document.querySelector('main.analysis .an-error')?.textContent ?? null;
      if (!r) return { kind: null, legend, hint, err, error: A().analysisError.value };
      const base = { kind: r.kind, legend, hint, err, missing: r.missing ?? [], ngspice: !!r.ngspice, error: A().analysisError.value, elapsedMs: r.elapsedMs };
      if (r.kind === 'op') return { ...base, rows: r.op.rows.map(x => x.name), vals: Object.fromEntries(r.op.rows.map(x => [x.name, x.value])) };
      if (r.kind === 'ac') return { ...base, series: r.bode.series.map(s => s.name), all: r.bode.all?.map(s => s.name) ?? null, points: r.bode.f.length };
      return { ...base, series: r.waves.series.map(s => s.name), all: r.waves.all?.map(s => s.name) ?? null, points: r.waves.t.length,
        finals: Object.fromEntries(r.waves.series.map(s => [s.name, s.values[s.values.length - 1]])) };
    },
    idle: async (ms = 60000) => { const t0 = performance.now(); while (A().analysisBusy.value && performance.now() - t0 < ms) await new Promise(r => setTimeout(r, 30)); return !A().analysisBusy.value; },
    toasts: [],
    doc: () => JSON.parse(JSON.stringify(window.__bsState.C.doc.peek())),
    // run the live simulation until sim time `until` (seconds), at most 15 s of wall time
    advance: async until => { const S = window.__bsState.S; S.pause(); const t0 = performance.now(); while (S.time.peek() < until && performance.now() - t0 < 15000) await S.step(500); return S.time.peek(); },
    open: async (d, name = 'qa.bsc') => { window.__bs.openDocJson(d, name); await new Promise(r => setTimeout(r, 150)); },
    // downloads (CSV / PNG) are captured instead of saved
    downloads: [],
  };
  const orig = URL.createObjectURL.bind(URL), blobs = new Map();
  URL.createObjectURL = b => { const u = orig(b); blobs.set(u, b); return u; };
  HTMLAnchorElement.prototype.click = function () { if (this.download) window.__qa.downloads.push({ name: this.download, blob: blobs.get(this.href) }); };
  // toasts: watch the toast host
  new MutationObserver(() => { for (const t of document.querySelectorAll('#toast')) { const s = t.textContent; if (s && !window.__qa.toasts.includes(s)) window.__qa.toasts.push(s); } })
    .observe(document.body, { childList: true, subtree: true, characterData: true });
});
const ev = (fn, ...a) => page.evaluate(fn, ...a);
const run = kind => ev(k => window.__qa.run(k), kind);
const openEx = async f => { await ev(async f => { window.__bsState.S.pause(); await window.__bs.openExamplePath(f); }, f); await sleep(300); };
const same = (a, b) => JSON.stringify([...a].sort()) === JSON.stringify([...b].sort());
const engineName = s => /^[VI]\(/.test(s);

const EX = 'basics/rc-charge.bsc';
await openEx(EX);
const probes = await ev(() => window.__qa.doc().probes.map(p => p.label));
console.log(`${EX}: probes ${probes.join(', ')}`);

// ---------- browser (WASM) path ----------
await test('with probes: every analysis plots only the probes', async (check, note) => {
  await openEx(EX);
  const tr = await run('tran');
  check(same(tr.series, probes), `tran series ${tr.series} != probes ${probes}`);
  check(same(tr.legend, probes), `tran legend ${tr.legend}`);
  check(tr.all === null, 'a WASM transient computes only the probes by default');
  // hovering a probe's legend entry highlights its point on the schematic
  await (await page.$$('main.analysis .wave-legend .lg, main.analysis .wave-pane-head .lg'))[1].hover();
  const hl = await ev(() => window.__bsState.C.netHighlight.peek());
  const p2 = await ev(() => window.__qa.doc().probes[1]);
  check(hl && JSON.stringify(hl.at) === JSON.stringify(p2.at), `hover ${p2.label}: highlight ${JSON.stringify(hl)}`);
  await page.mouse.move(5, 5);
  const ac = await run('ac');
  check(same([...ac.series, ...ac.missing], probes), `ac series ${ac.series} + missing ${ac.missing} != probes`);
  check(ac.series.length >= 2 && ac.legend.every(l => !engineName(l.replace(/^[|∠]|\|$/g, ''))), `ac legend ${ac.legend}`);
  check(ac.all && ac.all.length >= 2, 'ac keeps all signals for the toggle');
  note(`ac: ${ac.series.join(', ')}; not in AC: ${ac.missing.join(', ') || 'none'}`);
  // the capacitor current from its pin voltages: jwC / (1 + jwRC) for 1 V at IN, R = 1k, C = 1u
  const ic = await ev(() => { const b = window.__bs.A.analysisResult.value.bode; const s = b.series.find(x => x.name === 'I C1'); return s && { f0: b.f[0], f1: b.f[b.f.length - 1], lo: s.magDb[0], hi: s.magDb[s.magDb.length - 1], ph0: s.phaseDeg[0] }; });
  const want = f => { const w = 2 * Math.PI * f, re = 1, im = w * 1e-3; return 20 * Math.log10(w * 1e-6 / Math.hypot(re, im)); };
  check(ic && Math.abs(ic.lo - want(ic.f0)) < 0.2 && Math.abs(ic.hi - want(ic.f1)) < 0.2 && Math.abs(ic.ph0 - 90) < 2, `AC I C1: ${JSON.stringify(ic)} want ${want(ic?.f0)} / ${want(ic?.f1)} dB`);
  const dc = await run('dc');
  check(same([...dc.series, ...dc.missing], probes), `dc ${dc.series} + ${dc.missing}`);
  check(dc.legend.every(l => probes.includes(l)), `dc legend ${dc.legend}`);
  const st = await run('step');
  check(st.series.length === probes.length * 5 && st.series.every(n => probes.some(p => n.startsWith(p + ' · '))), `step ${st.series}`);
  const ff = await run('fft');
  check(ff.series.length === 1 && ff.series[0] === `|${probes[0]}|`, `fft ${ff.series}`);
  const op = await run('op');
  check(probes.every((p, i) => op.rows[i] === p), `op rows start with the probes: ${op.rows.slice(0, 5)}`);
  check(op.rows.some(r => r.startsWith('V(')), 'op table also lists net voltages');
  for (const r of [tr, ac, dc, st, ff, op]) check(!r.error && !r.err, `${r.kind}: error ${r.error}`);
});

await test('step: Probe to plot narrows the step; a wrong label says so', async check => {
  await openEx(EX);
  await ev(() => window.__bs.setAnalysisParam('step', 'signal', 'v c1'));
  const st = await run('step');
  check(st.series.length === 5 && st.series.every(n => n.startsWith('V C1 · R1.r = ')), `step ${st.series}`);
  await ev(() => window.__bs.setAnalysisParam('step', 'signal', 'V nope'));
  const bad = await run('step');
  check(/no probe "V nope"/.test(bad.error ?? '') && /V in/.test(bad.error), `error: ${bad.error}`);
  check(bad.err && /V nope/.test(bad.err), 'error banner shown');
  await ev(() => window.__bs.setAnalysisParam('step', 'signal', ''));
  // a value the part does not have would plot the same trace five times: refused with the part's values
  await ev(() => window.__bs.setAnalysisParam('step', 'param', 'R1.x'));
  const nokey = await run('step');
  check(/R1 has no value "x"; its values: r/.test(nokey.error ?? ''), `unknown key: ${nokey.error}`);
  await ev(() => window.__bs.setAnalysisParam('step', 'param', 'r1.r'));
  const lower = await run('step');
  check(!lower.error && lower.series.length === 15, `part id case-insensitive: ${lower.error}`);
  await ev(() => window.__bs.setAnalysisParam('step', 'param', 'R1.r'));
  // B-01: the default parameter names the circuit's first resistor (a fresh open sets the defaults)
  await openEx('basics/voltage-divider.bsc'); await openEx(EX);
  const p = await ev(() => window.__bs.analysis().params.step.param);
  check(p === 'R1.r', `default step parameter ${p}`);
  await ev(() => { window.__bs.setAnalysisParam('step', 'base', 'ac'); });
  const sa = await run('step');
  check(sa.kind === 'ac' && sa.series.length >= 10 && sa.series.every(n => / · R1\.r = /.test(n)), `step over AC: ${sa.kind} ${sa.series.slice(0, 4)}`);
  await ev(() => { window.__bs.setAnalysisParam('step', 'base', 'dc'); });
  const sd = await run('step');
  check(sd.kind === 'step' && sd.series.length >= 10 && !sd.error, `step over DC: ${sd.series.length} ${sd.error}`);
  await ev(() => { window.__bs.setAnalysisParam('step', 'base', 'tran'); });
});

await test('step default parameter on every circuit category (B-01)', async (check, note) => {
  const exs = ['filters/active-high-pass.bsc', 'op-amp-circuits/inverting-amplifier.bsc', 'linear-regulators/lm317-adjustable.bsc', 'diode-circuits/half-wave-rectifier.bsc'];
  const all = fs.readdirSync(path.join(root, 'examples'), { recursive: true }).filter(f => String(f).endsWith('.bsc')).map(f => String(f).replace(/\\/g, '/'));
  const pick = exs.filter(e => all.includes(e));
  for (const f of all) if (pick.length < 8 && /amplifier|regulator|filter/.test(f) && !pick.includes(f)) pick.push(f);
  // circuits without a resistor: the default steps a capacitor / source value instead
  for (const f of ['digital-and-mixed/dff-frequency-divider.bsc', 'linear-regulators/ldo-load-transient.bsc', 'logic-families/cmos-ring-oscillator.bsc']) if (all.includes(f)) pick.push(f);
  for (const f of pick) {
    await openEx(f);
    const param = await ev(() => window.__bs.analysis().params.step.param);
    const vals = { r: '1k, 2k', c: '1u, 2u', l: '1m, 2m', v: '1, 2' }[param.split('.')[1]] ?? '1, 2';
    await ev(v => { window.__bs.setAnalysisParam('tran', 'stop', '2m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); window.__bs.setAnalysisParam('step', 'values', v); }, vals);
    const r = await run('step');
    check(param && !r.error && r.series.length >= 2, `${f}: ${param}: ${r.error ?? r.series.length + ' series'}`);
    note(`${f}: ${param}: ${r.error ?? r.series.length + ' traces'}`);
  }
});

await test('FFT: a 1 kHz sine peaks at 1 kHz although the transient steps are uneven', async (check, note) => {
  // a fast pulse on a second loop makes the engine take sub-microsecond steps at its edges
  const d = { bsc: 1, name: 'fft check', sim: { dt: 1e-6, speed: 1e-3, vRange: 10, simulate: { stop: 0.02, maxStep: 1e-5 } }, parts: [
    { id: 'V1', type: 'vsin', pins: [[0, 0], [0, 4]], p: { amp: 1, freq: 1000 } },
    { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } },
    { id: 'R2', type: 'res', pins: [[4, 0], [4, 4]], p: { r: 1e9 } },
    { id: 'V2', type: 'vpulse', pins: [[10, 0], [10, 4]], p: { v1: 0, v2: 5, period: 3.3e-3, duty: 0.5, rise: 1e-9, fall: 1e-9 } },
    { id: 'R3', type: 'res', pins: [[10, 0], [14, 0]], p: { r: 100 } },
    { id: 'C3', type: 'cap', pins: [[14, 0], [14, 4]], p: { c: 1e-9 } },
    { id: 'G', type: 'gnd', pins: [[0, 4]] }],
    wires: [[0, 4, 14, 4]], labels: [{ name: 'SIN', at: [0, 0] }], probes: [{ label: 'V sin', kind: 'v', at: [0, 0] }] };
  await ev(d => window.__qa.open(d), d);
  await ev(() => { const s = window.__bs.setAnalysisParam; s('tran', 'stop', '20m'); s('tran', 'maxStep', '10u'); s('fft', 'from', '0'); s('fft', 'window', 'rect'); s('fft', 'points', '65536'); });
  await run('tran');
  const steps = await ev(() => { const t = window.__bs.A.analysisResult.value.waves.t; let mn = Infinity, mx = 0; for (let i = 1; i < t.length; i++) { const d = t[i] - t[i - 1]; mn = Math.min(mn, d); mx = Math.max(mx, d); } return { mn, mx }; });
  await run('fft');
  const pk = await ev(() => { const w = window.__bs.A.analysisResult.value.waves; let k = 0; for (let i = 1; i < w.t.length; i++) if (w.series[0].values[i] > w.series[0].values[k]) k = i; return { f: w.t[k], db: w.series[0].values[k], name: w.series[0].name }; });
  note(`steps ${steps.mn.toExponential(2)} .. ${steps.mx.toExponential(2)} s; peak ${pk.f.toFixed(1)} Hz at ${pk.db.toFixed(2)} dBV`);
  check(steps.mx / steps.mn > 10, 'the transient is unevenly sampled (the case this checks)');
  check(Math.abs(pk.f - 1000) <= 50, `peak at ${pk.f} Hz`);
  check(Math.abs(pk.db) < 1, `1 V peak sine reads ${pk.db} dBV (rect window)`);
});

await test('All signals on a run too big to hold falls back to the probes and says why', async (check, note) => {
  await openEx(EX);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '5'); window.__bs.setAnalysisParam('tran', 'maxStep', '1u'); window.__bs.A.showAllSignals.value = true; });
  const t0 = Date.now();
  const r = await run('tran');
  const n = await ev(() => (e => e?.dataset.text ?? e?.textContent ?? '')(document.querySelector('main.analysis .an-missing, main.analysis .an-notes-chip')));
  check(!r.error && r.all === null && same(r.series, probes) && /All signals skipped/.test(n), `big all: ${r.error ?? r.series} all ${r.all?.length} note "${n}"`);
  note(`${r.points.toLocaleString('en-US')} points in ${Date.now() - t0} ms`);
  await ev(() => { window.__bs.A.showAllSignals.value = false; window.__bs.setAnalysisParam('tran', 'stop', '20m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); });
});

await test('AC current of an LED (engine small-signal current) equals its series resistor current', async check => {
  await openEx('basics/led-current-limit.bsc');
  const r = await run('ac');
  check(!r.error && same(r.series, ['V LED', 'I LED']) && !r.missing.length, `ac: ${r.error ?? r.series} missing ${r.missing}`);
  const d = await ev(() => { const b = window.__bs.A.analysisResult.value.bode; const s = b.series.find(x => x.name === 'I LED'); return { db: s.magDb[0], all: b.all.map(x => x.name) }; });
  // 1 V AC into R1 + the LED's dynamic resistance: well above the engine floor, and listed under All signals as I(D1)
  check(d.db > -100 && d.all.includes('I(D1)'), `I LED ${d.db} dB, all ${d.all}`);
});

await test('AC with only current probes (resistor strings)', async check => {
  await openEx('led-drivers/led-strip-series-parallel-12v.bsc');
  const r = await run('ac');
  check(!r.error && same(r.series, ['I string 1', 'I string 2', 'I string 3']), `ac: ${r.error ?? r.series} missing ${r.missing}`);
});

await test('All signals toggle shows everything, off again shows the probes', async check => {
  await openEx(EX);
  await run('tran');
  await page.click('main.analysis .an-tools button[aria-pressed]:not(.tb)');
  await ev(() => window.__qa.idle());
  await sleep(150);
  let r = await ev(() => window.__qa.res());
  // (a transient in All signals lists every signal in the list beside the plot and draws the probes until others are ticked)
  const rows = await ev(() => [...document.querySelectorAll('.signal-list .sl-name')].map(e => e.textContent));
  check(r.all && r.all.length > probes.length && rows.length === r.all.length, `all on: list ${rows.length}, all ${r.all?.length}`);
  check(rows.includes('V(IN)'), `engine names in all view: ${rows.slice(0, 6)}`);
  await page.click('main.analysis .an-tools button[aria-pressed="true"]:not(.tb)');
  await sleep(150);
  r = await ev(() => window.__qa.res());
  check(same(r.legend, probes), `all off: ${r.legend}`);
  await run('ac');
  await page.click('main.analysis .an-tools button[aria-pressed]:not(.tb)');
  await sleep(150);
  r = await ev(() => window.__qa.res());
  check(r.legend.length === 2 * r.all.length, `ac all: ${r.legend.length} legend vs ${r.all.length}`);
  await ev(() => window.__bs.A.setShowAll(false));
});

const noProbeDoc = await ev(() => { const d = window.__qa.doc(); d.probes = []; d.name = 'no probes'; return d; });

await test('no probes: nothing plotted, the hint says how to add one', async check => {
  await ev(d => window.__qa.open(d), noProbeDoc);
  for (const k of ['tran', 'ac', 'dc', 'step', 'fft']) {
    const r = await run(k);
    check(!r.error, `${k}: error ${r.error}`);
    check(r.series.length === 0 && r.legend.length === 0, `${k}: plotted ${r.series}`);
    check(r.hint && r.hint.includes('No probes: press P and click a net, or Alt+click a net/part'), `${k}: hint ${r.hint}`);
  }
  const op = await run('op');
  check(op.rows.length > 2 && op.rows.includes('V(IN)'), `op table still lists values: ${op.rows}`);
  await shot('analysis-no-probes');
});

await test('cross-probe: clicking a net / part adds exactly that trace', async check => {
  await ev(d => window.__qa.open(d), noProbeDoc);
  await run('tran');
  const at = noProbeDoc.labels.find(l => l.name === 'IN').at;
  await ev(at => { window.__bsState.C.probeRequest.value = { kind: 'v', at, net: 'IN', label: 'V(IN)', t: Date.now() }; }, at);
  await sleep(100); await ev(() => window.__qa.idle());
  let r = await ev(() => window.__qa.res());
  check(same(r.series, ['V(IN)']) && same(r.legend, ['V(IN)']), `after net click: ${r.series}`);
  await ev(() => { window.__bsState.C.probeRequest.value = { kind: 'i', part: 'R1', label: 'I(R1)', t: Date.now() }; });
  await sleep(100); await ev(() => window.__qa.idle());
  r = await ev(() => window.__qa.res());
  check(same(r.series, ['V(IN)', 'I(R1)']), `after part click: ${r.series}`);
  check(Math.abs(r.finals['I(R1)']) < 1 && isFinite(r.finals['I(R1)']), `I(R1) final ${r.finals['I(R1)']}`);
  // a second click on the same net does not duplicate it
  await ev(at => { window.__bsState.C.probeRequest.value = { kind: 'v', at, net: 'IN', label: 'V(IN)', t: Date.now() }; }, at);
  await sleep(100); await ev(() => window.__qa.idle());
  r = await ev(() => window.__qa.res());
  check(r.series.length === 2, `no duplicate: ${r.series}`);
  await page.evaluate(() => [...document.querySelectorAll('main.analysis button')].find(b => /Remove 2 probed traces/.test(b.textContent))?.click());
  await sleep(150);
  r = await ev(() => window.__qa.res());
  check(r.series.length === 0 && r.hint, `after Remove: ${r.series}`);
  // AC keeps every signal: a click adds the trace without running again
  await run('ac');
  const before = await ev(() => window.__bs.A.analysisResult.value.elapsedMs);
  const c1 = noProbeDoc.labels.find(l => l.name === 'C1').at;
  let ran = false;
  await ev(() => { window.__qaRan = false; const s = window.__bs.A.analysisBusy.subscribe(v => { if (v) window.__qaRan = true; }); window.__qaUnsub = s; });
  await ev(at => { window.__bsState.C.probeRequest.value = { kind: 'v', at, net: 'C1', label: 'V(C1)', t: Date.now() }; }, c1);
  await sleep(200);
  ran = await ev(() => { window.__qaUnsub(); return window.__qaRan; });
  r = await ev(() => window.__qa.res());
  check(r.series.includes('V(C1)') && r.legend.includes('|V(C1)|'), `ac after click: ${r.series}`);
  check(!ran && r.elapsedMs === before, 'ac cross-probe reads the existing result (no new run)');
});

await test('cross-probe by clicking the schematic in split view', async check => {
  await ev(d => window.__qa.open(d), noProbeDoc);
  await run('tran');
  await page.evaluate(() => window.__bs.run('view.split'));
  await sleep(300);
  const mode = await ev(() => document.querySelector('.viewsw [aria-selected="true"]')?.textContent?.trim());
  await ev(() => window.__bsEditor.fit(false));
  await sleep(300);
  const r1 = noProbeDoc.parts.find(p => p.id === 'R1');
  const mid = [(r1.pins[0][0] + r1.pins[1][0]) / 2, (r1.pins[0][1] + r1.pins[1][1]) / 2];
  const [x, y] = await gridToScreen(page, mid[0], mid[1]);
  // cross-probing from the schematic is Alt+click (a plain click selects)
  const altClick = async (cx, cy) => { await page.keyboard.down('Alt'); await page.mouse.click(cx, cy); await page.keyboard.up('Alt'); };
  await altClick(x, y);
  await sleep(200); await ev(() => window.__qa.idle());
  const r = await ev(() => window.__qa.res());
  check(r.series.includes('I R1') && r.series.length === 1, `split view (${mode}) click on R1: ${r.series}`);
  const w = noProbeDoc.wires[0];
  const [wx, wy] = await gridToScreen(page, (w[0] + w[2]) / 2, (w[1] + w[3]) / 2);
  await altClick(wx, wy);
  await sleep(200); await ev(() => window.__qa.idle());
  const r2 = await ev(() => window.__qa.res());
  check(r2.series.length === 2 && r2.series.some(n => n.startsWith('V ')), `click on a wire: ${r2.series}`);
  await page.evaluate(() => window.__bs.run('view.analysis'));
});

await test('errors reach the user: banner for every failing analysis, none silent', async (check, note) => {
  // no ground, no source for AC, bad setup values
  const bad = { bsc: 1, name: 'broken', sim: { dt: 1e-6, speed: 1e-3, vRange: 10 }, parts: [
    { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r: 1000 } }, { id: 'C1', type: 'cap', pins: [[4, 0], [4, 4]], p: { c: 1e-6 } }],
    wires: [], labels: [], probes: [{ label: 'V a', kind: 'v', at: [4, 0] }] };
  await ev(d => window.__qa.open(d), bad);
  for (const k of ['tran', 'ac', 'dc', 'op', 'fft']) {
    const r = await run(k);
    const plotted = (r.series?.length ?? 0) > 0 || (r.rows?.length ?? 0) > 0;
    check(!!r.err || plotted, `${k}: neither a result nor an error banner`);
    note(`${k}: ${r.err ? r.err.replace(/Dismiss$/, '').slice(0, 110) : `result ${r.series ?? r.rows}`}`);
  }
  await openEx(EX);
  await ev(() => window.__bs.setAnalysisParam('tran', 'stop', '0'));
  let r = await run('tran');
  check(r.err && /Simulate for" must be greater than zero/.test(r.err), `stop 0: ${r.err}`);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '20m'); window.__bs.setAnalysisParam('tran', 'maxStep', 'abc'); });
  r = await run('tran');
  check(!r.err || /step/i.test(r.err), `max step abc: ${r.err ?? 'ran with the default step'}`);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); window.__bs.setAnalysisParam('ac', 'source', 'NOPE'); });
  r = await run('ac');
  check(r.err && /no part NOPE.*sources: V1/.test(r.err), `ac source NOPE: ${r.err ?? 'ran with ' + r.series}`);
  await ev(() => window.__bs.setAnalysisParam('ac', 'source', 'V1'));
  // Dismiss clears the banner
  await ev(() => window.__bs.setAnalysisParam('tran', 'stop', '-1'));
  await run('tran');
  await page.evaluate(() => [...document.querySelectorAll('main.analysis .an-error button')].find(b => /Dismiss/.test(b.textContent))?.click());
  await sleep(100);
  check(!(await ev(() => document.querySelector('main.analysis .an-error'))), 'Dismiss hides the banner');
  await ev(() => window.__bs.setAnalysisParam('tran', 'stop', '20m'));
});

await test('Measurements panel (live) agrees with the operating point', async check => {
  await openEx('basics/voltage-divider.bsc');
  await ev(async () => { const S = window.__bsState.S; for (let i = 0; i < 40; i++) await S.step(50); });
  await sleep(400);
  const meas = await ev(() => Object.fromEntries([...document.querySelectorAll('.meas-panel .mrow2:not(.mhd)')].map(r => { const c = [...r.children].map(x => x.textContent.replace(/⁠/g, '')); return [c[0], { v: c[2], i: c[3], p: c[4] }]; })));
  const op = await run('op');
  const num = s => { const m = /(-?[\d.]+)\s*([µmkMn]?)/.exec(s); return m ? parseFloat(m[1]) * ({ µ: 1e-6, m: 1e-3, k: 1e3, M: 1e6, n: 1e-9 }[m[2]] ?? 1) : NaN; };
  for (const id of ['R1', 'R2', 'RL']) {
    const live = num(meas[id]?.i), dc = op.vals[`I(${id})`];
    check(Math.abs(live - dc) <= 0.01 * Math.abs(dc) + 1e-9, `${id}: live ${meas[id]?.i} vs op ${dc}`);
  }
  check(Math.abs(num(meas.R1.v) - (10 - op.vals['V(VOUT)'])) < 0.02, `R1 voltage ${meas.R1.v}`);
});

await test('placing a probe with a result on screen updates the plot', async check => {
  await ev(d => window.__qa.open(d), noProbeDoc);
  await run('ac');
  const at = noProbeDoc.labels.find(l => l.name === 'C1').at;
  await ev(at => window.__bsState.S.addProbe({ label: 'V cap', kind: 'v', at }), at);
  await sleep(300);
  let r = await ev(() => window.__qa.res());
  check(same(r.series, ['V cap']) && r.legend.includes('|V cap|'), `ac after placing a probe: ${r.series}`);
  await run('tran');
  await ev(at => window.__bsState.S.addProbe({ label: 'V in2', kind: 'v', at }), noProbeDoc.labels.find(l => l.name === 'IN').at);
  await sleep(300); await ev(() => window.__qa.idle()); await sleep(100);
  r = await ev(() => window.__qa.res());
  check(same(r.series, ['V cap', 'V in2']), `tran after placing a probe (quick re-run): ${r.series}`);
});

await test('F5 Simulate and the toolbar button plot the probes in split view', async check => {
  await openEx(EX);
  await ev(() => { window.__bs.A.analysisResult.value = null; window.__bs.run('view.schematic'); });
  await page.mouse.click(800, 500); // focus the canvas (no tool active, empty area click selects nothing)
  await page.keyboard.press('F5');
  await sleep(300); await ev(() => window.__qa.idle()); await sleep(200);
  const r = await ev(() => window.__qa.res());
  const mode = await ev(() => document.querySelector('.viewsw [aria-selected="true"]')?.textContent?.trim());
  check(r.kind === 'tran' && same(r.series, probes) && same(r.legend, probes), `F5: ${r.kind} ${r.series} legend ${r.legend}`);
  check(/split/i.test(mode ?? ''), `view after F5: ${mode}`);
  await ev(() => { window.__bs.A.analysisResult.value = null; });
  const btn = await page.$('button.simbtn');
  if (btn) { await btn.click(); await sleep(300); await ev(() => window.__qa.idle()); await sleep(200); }
  const r2 = await ev(() => window.__qa.res());
  check(!!btn && r2.kind === 'tran' && same(r2.series, probes), `toolbar Simulate: ${!!btn} ${r2.series}`);
  await page.evaluate(() => window.__bs.run('view.analysis'));
});

await test('Analysis view popped out into its own window shows the same probes', async check => {
  await openEx(EX);
  await run('tran');
  const target = new Promise(res => browser.once('targetcreated', res));
  await page.click('main.analysis button[aria-label="Pop out the Analysis view"]');
  const t = await Promise.race([target, sleep(5000).then(() => null)]);
  const pop = t ? await t.page() : null;
  await sleep(800);
  const legend = pop ? await pop.evaluate(() => [...document.querySelectorAll('main.analysis .wave-legend .lg, main.analysis .wave-pane-head .lg')].map(e => e.textContent)) : null;
  check(legend && same(legend, probes), `popout legend ${legend}`);
  const mainNote = await ev(() => document.querySelector('main.analysis .an-empty')?.textContent ?? '');
  check(/in its own window/.test(mainNote), `main window says where it went: ${mainNote}`);
  if (pop) { await pop.evaluate(() => [...document.querySelectorAll('button')].find(b => /Dock back/.test(b.textContent))?.click()); await sleep(500); }
  check(await ev(() => !!document.querySelector('main.analysis .wave-legend, main.analysis .wave-pane-head')), 'docked back');
});

await test('scope stats against known signals (even and uneven sampling)', async (check, note) => {
  const res = await ev(() => {
    const { traceStats } = window.__bs.scopeOpts;
    const make = (f, T, dtOf) => { const x = [], v = []; for (let t = 0; t <= T; t += dtOf(t)) { x.push(t); v.push(f(t)); } return { x, v }; };
    const sq = t => ((t * 1000) % 1) < 0.3 ? 5 : 0;
    const sine = t => 1 + 2 * Math.sin(2 * Math.PI * 50 * t);
    const out = {};
    out.sqEven = traceStats(...Object.values(make(sq, 0.01, () => 1e-6)));
    // uneven: 10x denser while high (an adaptive step crowding an edge region)
    out.sqUneven = traceStats(...Object.values(make(sq, 0.01, t => (sq(t) ? 1e-6 : 1e-5))));
    out.sineEven = traceStats(...Object.values(make(sine, 0.1, () => 1e-5)));
    out.sineUneven = traceStats(...Object.values(make(sine, 0.1, t => (sine(t) > 1 ? 2e-6 : 2e-5))));
    out.flat = traceStats([0, 1, 2], [3.3, 3.3, 3.3]);
    return out;
  });
  const near = (a, b, tol) => Math.abs(a - b) <= tol * Math.max(1, Math.abs(b));
  for (const k of ['sqEven', 'sqUneven']) {
    const s = res[k];
    check(near(s.min, 0, 1e-9) && near(s.max, 5, 1e-9) && near(s.pp, 5, 1e-9), `${k} min/max ${s.min} ${s.max}`);
    const tol = k === 'sqEven' ? 0.01 : 0.03; // the uneven case steps 10 us across each edge
    check(near(s.avg, 1.5, tol) && near(s.rms, Math.sqrt(7.5), tol), `${k} avg ${s.avg} (1.5) rms ${s.rms} (${Math.sqrt(7.5).toFixed(4)})`);
    check(near(s.freq, 1000, 0.002) && near(s.duty, 0.3, 0.01), `${k} freq ${s.freq} duty ${s.duty}`);
  }
  for (const k of ['sineEven', 'sineUneven']) {
    const s = res[k];
    check(near(s.avg, 1, 0.01) && near(s.rms, Math.sqrt(3), 0.01) && near(s.pp, 4, 0.001) && near(s.freq, 50, 0.002) && near(s.duty, 0.5, 0.01), `${k} ${JSON.stringify(s)}`);
  }
  check(res.flat.freq == null && res.flat.pp === 0 && near(res.flat.avg, 3.3, 1e-12), `flat ${JSON.stringify(res.flat)}`);
  note(`uneven square: avg ${res.sqUneven.avg.toFixed(4)}, rms ${res.sqUneven.rms.toFixed(4)}`);
});

await test('live scope: stats table, trigger, hold, time /2 x2, scale modes, several scopes, hide', async (check, note) => {
  await openEx(EX); // V1: 0-5 V pulse, 100 Hz, 50 % duty
  await page.evaluate(() => window.__bs.run('view.schematic'));
  await sleep(200);
  const tab = async name => { await page.evaluate(n => [...document.querySelectorAll('.scope-h .stabs button')].find(b => b.textContent.startsWith(n))?.click(), name); await sleep(150); };
  await tab('Scope');
  const win0 = await ev(() => window.__bsState.S.traces.peek().window);
  // real time, as the user sees it (the live core bins samples at window / 2400; a manual step records coarser)
  await ev(() => window.__bsState.S.play());
  await sleep(Math.min(9000, (win0 * 1.3 / (await ev(() => window.__bsState.S.speed.peek()))) * 1000));
  await ev(() => window.__bsState.S.pause());
  await ev(() => window.__bs.scopeOpts.setOpts(0, { stats: true }));
  await sleep(400);
  const stats = await ev(() => Object.fromEntries([...document.querySelectorAll('.scope-stats tbody tr')].map(r => { const c = [...r.children].map(x => x.textContent.replace(/⁠/g, '')); return [c[0], c.slice(1)]; })));
  const vin = stats['V in'];
  note(`window ${win0} s; V in stats ${vin?.join(' | ')}`);
  const num = s => parseFloat(s);
  check(vin && /^5\s*V$/.test(vin[0]) && /^0\s*V$/.test(vin[1]) && /^5\s*V$/.test(vin[4]), `V in max/min/p-p: ${vin}`);
  check(vin && Math.abs(num(vin[5]) - 100) <= 0.5 && /Hz$/.test(vin[5]) && Math.abs(num(vin[6]) - 50) <= 0.5, `V in freq ${vin?.[5]} (100 Hz), duty ${vin?.[6]} (50 %)`);
  // the window holds about three periods, not a whole number: the average is close to 2.5 V, the RMS to 3.54 V (the window edge cuts a part period: ±0.25 V)
  check(vin && Math.abs(num(vin[2]) - 2.5) <= 0.25 && Math.abs(num(vin[3]) - 3.536) <= 0.25, `V in avg ${vin?.[2]} rms ${vin?.[3]}`);
  // cursors: the dock's cursor button opens the A / B readout with a row per trace and the 1/Δ frequency
  await page.evaluate(() => document.querySelector('.scope-h button[aria-label="Cursors"]')?.click()); await sleep(200);
  const cur = await ev(() => [...document.querySelectorAll('.sp .wave-read tbody tr')].map(r => r.firstElementChild.textContent));
  check(['Time', '1/Δ', 'V in', 'V C1'].every(n => cur.includes(n)), `scope cursor rows ${cur}`);
  await page.evaluate(() => document.querySelector('.scope-h button[aria-label="Cursors"]')?.click());
  // trigger: the newest rising / falling edge that leaves 75 % of a window after it
  const trig = await ev(() => {
    const { findTrigger } = window.__bs.scopeOpts;
    const sc = window.__bsState.S.traceSeries().find(s => s.label === 'V in');
    const x = sc.t, v = sc.v, w = 0.01;
    const out = {};
    for (const edge of ['rise', 'fall']) {
      const k = findTrigger(x, v, 2.5, edge, w * 0.75);
      out[edge] = k < 0 ? null : { before: v[k - 1], at: v[k], left: x[x.length - 1] - x[k] };
    }
    return out;
  });
  check(trig.rise && trig.rise.before < 2.5 && trig.rise.at >= 2.5 && trig.rise.left >= 0.0075, `rising trigger ${JSON.stringify(trig.rise)}`);
  check(trig.fall && trig.fall.before > 2.5 && trig.fall.at <= 2.5 && trig.fall.left >= 0.0075, `falling trigger ${JSON.stringify(trig.fall)}`);
  // hold: the legend's last values stop changing while the simulation runs on
  const legendVals = () => ev(() => [...document.querySelectorAll('.sp .sp-legend .lg b')].map(b => b.textContent).join('|'));
  await ev(() => window.__bs.scopeOpts.setOpts(0, { hold: true }));
  await sleep(150);
  const h0 = await legendVals();
  await ev(() => window.__qa.advance(window.__bsState.S.time.peek() + 0.0037)); await sleep(300);
  const h1 = await legendVals();
  await ev(() => window.__bs.scopeOpts.setOpts(0, { hold: false })); await sleep(300);
  const h2 = await legendVals();
  check(h0 === h1 && h1 !== h2, `hold freezes the picture: ${h0} / ${h1} / after release ${h2}`);
  // time /2 and x2 from the scope menu
  const menu = async item => {
    const b = await (await page.$('.sp-plot .wave-plot')).boundingBox();
    await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2, { button: 'right' }); await sleep(150);
    // the menu's groups open one at a time: open the one that holds the item
    const grp = /Faster|Slower/.test(item) ? 'Time' : /scale|Max hold|Auto fit/.test(item) ? 'Scale' : '';
    if (grp) { await page.evaluate(g => { const b = [...document.querySelectorAll('.ctx-menu button.ctx-group')].find(x => x.textContent.includes(g)); if (b && b.getAttribute('aria-expanded') !== 'true') b.click(); }, grp); await sleep(100); }
    await page.evaluate(t => [...document.querySelectorAll('.ctx-menu button')].find(x => x.textContent.includes(t))?.click(), item); await sleep(150);
  };
  await menu('Faster');
  const w1 = await ev(() => window.__bsState.S.traces.peek().window);
  await menu('Slower'); await menu('Slower');
  const w2 = await ev(() => window.__bsState.S.traces.peek().window);
  check(Math.abs(w1 - win0 / 2) < 1e-12 && Math.abs(w2 - win0 * 2) < 1e-12, `window ${win0} -> /2 ${w1} -> x2 x2 ${w2}`);
  await menu('Faster');
  // scale: fixed keeps the range, max grows only
  await menu('Fix current scale'); await sleep(200);
  const fixedR = await ev(() => [...window.__bs.scopeOpts.heldRanges.entries()].filter(([k]) => k.startsWith('0|')).map(([, r]) => r)[0]);
  await ev(() => window.__qa.advance(window.__bsState.S.time.peek() + 0.004)); await sleep(300);
  const fixedR2 = await ev(() => [...window.__bs.scopeOpts.heldRanges.entries()].filter(([k]) => k.startsWith('0|')).map(([, r]) => r)[0]);
  check(fixedR && JSON.stringify(fixedR) === JSON.stringify(fixedR2), `fixed scale ${JSON.stringify(fixedR)} -> ${JSON.stringify(fixedR2)}`);
  await menu('Max hold'); await sleep(200);
  check(await ev(() => window.__bs.scopeOpts.optsOf(0).scale === 'max'), 'max-hold scale set');
  await menu('Auto fit');
  // several panes: a new pane (as a drop on the new-pane strip does), move a trace, hide one
  await ev(() => window.__bs.scopes.moveTrace('V C1', window.__bs.scopes.addScope())); await sleep(300);
  const panes = await ev(() => document.querySelectorAll('.scope-stack .sp').length);
  const legends = await ev(() => [...document.querySelectorAll('.scope-stack .sp')].map(p => [...p.querySelectorAll('.sp-legend .lg')].map(l => l.firstChild?.nextSibling?.textContent ?? l.textContent)));
  check(panes === 2 && legends[1]?.some(t => /V C1/.test(t)) && !legends[0]?.some(t => /V C1/.test(t)), `two scopes, V C1 moved: ${JSON.stringify(legends)}`);
  await page.evaluate(() => [...document.querySelectorAll('.scope-stack .sp')][0].querySelector('.sp-legend .lg')?.click()); await sleep(150);
  check(await ev(() => window.__bs.scopeOpts.optsOf(0).hidden.length === 1 && !!document.querySelector('.scope-stack .sp .lg.off')), 'click a legend chip hides the trace');
  await ev(() => window.__bs.scopes.removeScope(1)); await sleep(200);
  check(await ev(() => document.querySelectorAll('.scope-stack .sp').length === 1 && window.__bsState.C.doc.peek().probes.every(p => !p.scope)), 'removing scope 2 moves its traces back');
  await ev(() => window.__bs.scopeOpts.setOpts(0, { stats: false, hidden: [] }));
  // Bode and FFT tabs
  await run('ac'); await page.evaluate(() => window.__bs.run('view.schematic')); await sleep(200);
  await tab('Bode');
  check(await ev(() => !!document.querySelector('.dock-body canvas[aria-label="Waveform plot"]') && !/No AC result/.test(document.querySelector('.dock-body').textContent)), 'Bode tab plots the AC result');
  await tab('FFT');
  await ev(() => window.__qa.advance(window.__bsState.S.time.peek() + 0.03)); await sleep(400);
  check(await ev(() => !!document.querySelector('.dock-body canvas[aria-label="Waveform plot"]')), 'FFT tab shows a spectrum');
  await tab('Scope');
  await page.evaluate(() => window.__bs.run('view.analysis'));
});

await test('live scope: drag a trace chip onto the new-pane strip, and back onto the first pane', async check => {
  await openEx(EX);
  await page.evaluate(() => window.__bs.run('view.schematic')); await sleep(200);
  check(await ev(() => !document.querySelector('.scope-stack .sp-new')), 'no new-pane strip while nothing is dragged');
  // the strip shows once a chip is dragged; a drop on it gives the trace a pane of its own
  const drag = (to) => ev(async (to) => {
    const chip = [...document.querySelectorAll('.scope-stack .sp-legend .lg')].find(l => l.textContent.startsWith('V C1'));
    const dt = new DataTransfer();
    chip.dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer: dt }));
    await new Promise(r => setTimeout(r, 150));
    const t = to === 'new' ? document.querySelector('.scope-stack .sp-new') : document.querySelectorAll('.scope-stack .sp')[to];
    const shown = !!document.querySelector('.scope-stack .sp-new');
    t.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: dt }));
    t.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt }));
    chip.dispatchEvent(new DragEvent('dragend', { bubbles: true, dataTransfer: dt }));
    await new Promise(r => setTimeout(r, 300));
    return { shown, scope: window.__bsState.C.doc.peek().probes.find(p => p.label === 'V C1')?.scope ?? 0, panes: document.querySelectorAll('.scope-stack .sp').length, left: !!document.querySelector('.scope-stack .sp-new') };
  }, to);
  const a = await drag('new');
  check(a.shown && a.scope === 1 && a.panes === 2 && !a.left, `dropped on the strip: ${JSON.stringify(a)}`);
  const b = await drag(0);
  check(!b.scope, `dropped back on pane 1: ${JSON.stringify(b)}`);
  check(await ev(() => !document.querySelector('.scope-h button[aria-label="Add a pane"], .scope-h button[aria-label="Add scope"]')), 'no other button makes a pane');
  await ev(() => { if (document.querySelectorAll('.scope-stack .sp').length > 1) window.__bs.scopes.removeScope(1); });
  await page.evaluate(() => window.__bs.run('view.analysis'));
});

await test('agent run_analysis returns the probed signals, all: true every signal', async check => {
  await openEx(EX);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '20m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); });
  const a = await ev(() => window.__bs.agent('run_analysis', { analysis: 'tran' }));
  check(a.result && same(a.result.signals, probes) && a.result.points > 10 && !a.result.note, `default: ${JSON.stringify(a.error ?? a.result?.signals)}`);
  const b = await ev(() => window.__bs.agent('run_analysis', { analysis: 'tran', all: true }));
  check(b.result && b.result.signals.length > probes.length && probes.every((p, i) => b.result.signals[i] === p) && b.result.signals.includes('V(IN)'), `all: ${JSON.stringify(b.error ?? b.result?.signals)}`);
  check(await ev(() => window.__bs.analysis().params.tran.all === undefined), 'all is not stored as an analysis setting');
  const c = await ev(() => window.__bs.agent('run_analysis', { analysis: 'ac' }));
  check(c.result && same(c.result.signals, probes), `ac default: ${JSON.stringify(c.error ?? c.result?.signals)}`);
  await ev(d => window.__qa.open(d), noProbeDoc);
  const n = await ev(() => window.__bs.agent('run_analysis', { analysis: 'tran' }));
  check(n.result && n.result.signals.length === 0 && /no probes/.test(n.result.note ?? ''), `no probes: ${JSON.stringify(n.result)}`.slice(0, 300));
});

await test('Scope (live) shows the same probes', async check => {
  await openEx(EX);
  const live = await ev(async () => { const S = window.__bsState.S; S.pause(); for (let i = 0; i < 20; i++) await S.step(50); return S.traceSeries().map(s => s.label); });
  check(same(live, probes), `live scope ${live}`);
  await ev(d => window.__qa.open(d), noProbeDoc);
  const none = await ev(async () => { const S = window.__bsState.S; for (let i = 0; i < 5; i++) await S.step(50); return S.traceSeries().map(s => s.label); });
  check(none.length === 0, `live scope without probes: ${none}`);
});

await test('cursors, zoom, pan, reset, CSV and PNG export', async check => {
  await openEx(EX);
  await run('tran');
  const hash = () => ev(() => { const c = document.querySelector('main.analysis canvas[aria-label="Waveform plot"]'); const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let h = 0; for (let i = 0; i < d.length; i += 97) h = (h * 31 + d[i]) | 0; return h; });
  await page.mouse.move(5, 5); await sleep(100);
  const h0 = await hash();
  const box = await page.$eval('main.analysis .wave-plot', e => { const r = e.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; });
  const cx = box.x + box.w / 2, cy = box.y + box.h / 3;
  await page.mouse.move(cx, cy); await page.mouse.wheel({ deltaY: -400 }); await sleep(150);
  await page.mouse.move(5, 5); await sleep(100);
  const h1 = await hash();
  check(h1 !== h0, 'wheel zoom redraws');
  await page.keyboard.down('Control'); await page.mouse.move(cx, cy); await page.mouse.down(); await page.mouse.move(cx + 120, cy, { steps: 4 }); await page.mouse.up(); await page.keyboard.up('Control');
  await page.mouse.move(5, 5); await sleep(100);
  check((await hash()) !== h1, 'ctrl-drag pans');
  await page.mouse.click(cx, cy, { count: 2 }); await page.mouse.move(5, 5); await sleep(150);
  const h2 = await hash();
  await page.click('main.analysis button[aria-label="Fit"]'); await page.mouse.move(5, 5); await sleep(150);
  const h3 = await hash();
  // the first frame can differ from a reset one by antialiasing only: compare the two reset views
  check(h2 === h3 && h2 !== h1, `double-click resets the view like Fit (${h1} ${h2} fit ${h3})`);
  await page.click('main.analysis button[aria-label="Cursors"]'); await sleep(150);
  const rows = await ev(() => [...document.querySelectorAll('main.analysis .wave-read tbody tr')].map(r => r.firstElementChild.textContent));
  check(probes.every(p => rows.includes(p)), `cursor readout rows ${rows}`);
  await page.click('main.analysis button[aria-label="Cursors"]');
  await ev(() => { window.__qa.downloads.length = 0; });
  await page.click('main.analysis button[aria-label="Export CSV"]'); await sleep(200);
  await page.click('main.analysis button[aria-label="Export PNG"]'); await sleep(600);
  const dl = await ev(async () => Promise.all(window.__qa.downloads.map(async d => ({ name: d.name, type: d.blob?.type, size: d.blob?.size, head: d.blob?.type?.startsWith('text') ? (await d.blob.text()).split('\n')[0] : '' }))));
  const csv = dl.find(d => d.name === 'tran.csv'), png = dl.find(d => d.name === 'tran.png');
  check(csv && csv.head === ['s', ...probes].join(','), `csv header ${csv?.head}`);
  check(png && png.type === 'image/png' && png.size > 5000, `png ${JSON.stringify(png)}`);
  const op = await run('op');
  await ev(() => { window.__qa.downloads.length = 0; });
  await page.click('main.analysis button[aria-label="Export CSV"]'); await sleep(200);
  const opc = await ev(async () => { const d = window.__qa.downloads[0]; return d ? { name: d.name, text: await d.blob.text() } : null; });
  check(opc && opc.name === 'operating-point.csv' && opc.text.split('\n').length === op.rows.length + 1, `op csv ${opc?.name}`);
});

await test('WASM run: Cancel stops it, the next run works, a second Simulate while busy says so', async (check, note) => {
  await openEx(EX);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '20'); window.__bs.setAnalysisParam('tran', 'maxStep', '2u'); window.__qa.toasts.length = 0; });
  const t0 = Date.now();
  await ev(() => { window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
  await sleep(700);
  check(await ev(() => window.__bs.A.analysisBusy.value), 'busy while running');
  const bar = await ev(() => document.querySelector('main.analysis .an-run-txt')?.textContent ?? '');
  check(/Simulating/.test(bar), `progress text ${bar}`);
  await ev(() => window.__bs.A.runCurrentAnalysis());
  await sleep(100);
  await page.evaluate(() => [...document.querySelectorAll('main.analysis button')].find(b => b.textContent === 'Cancel')?.click());
  await ev(() => window.__qaP);
  const ms = Date.now() - t0;
  const toasts = await ev(() => window.__qa.toasts.slice());
  check(toasts.some(t => /already running/.test(t)), `second Simulate toast: ${toasts}`);
  check(toasts.some(t => /cancelled/i.test(t)), `cancel toast: ${toasts}`);
  check(ms < 5000, `cancelled after ${ms} ms`);
  check(!(await ev(() => window.__bs.A.analysisError.value)), 'no error banner after cancel');
  note(`cancelled after ${ms} ms`);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '5m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); });
  const r = await run('tran');
  check(same(r.series, probes) && r.points > 10, `run after cancel: ${r.series} ${r.points}`);
  // run twice in a row
  const [a, b] = await ev(async () => { const A = window.__bs.A; A.analysisKind.value = 'tran'; const p1 = A.runCurrentAnalysis(); const p2 = A.runCurrentAnalysis(); await p1; await p2; return [A.analysisResult.value?.kind, A.analysisBusy.value]; });
  check(a === 'tran' && b === false, `twice: ${a} ${b}`);
});

await test('a slow DC sweep runs off the UI thread and Cancel stops it', async (check, note) => {
  // the engine needs ~0.13 s per point here (1201 points at the default 10 mV step): it used to freeze the page
  await openEx('op-amp-circuits/voltage-to-frequency-integrator.bsc');
  await ev(() => { window.__qa.toasts.length = 0; window.__bs.A.analysisKind.value = 'dc'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
  await sleep(1200);
  const t0 = Date.now();
  const busy = await ev(() => window.__bs.A.analysisBusy.value);
  const lag = Date.now() - t0;
  check(busy && lag < 500, `UI answers while the sweep runs (busy ${busy}, ${lag} ms)`);
  const t1 = Date.now();
  await page.evaluate(() => [...document.querySelectorAll('main.analysis button')].find(b => b.textContent === 'Cancel')?.click());
  await ev(() => window.__qaP);
  const s = await ev(() => ({ err: window.__bs.A.analysisError.value, toasts: window.__qa.toasts.slice(), diags: window.__bsState.C.docDiags.peek().filter(d => d.source === 'wasm-analysis').length }));
  check(Date.now() - t1 < 3000 && !s.err && !s.diags && s.toasts.some(t => /cancelled/i.test(t)), `cancel: ${JSON.stringify(s)} after ${Date.now() - t1} ms`);
  // explicit range: the default range follows the swept source
  await ev(() => { window.__bs.setAnalysisParam('dc', 'start', '0'); window.__bs.setAnalysisParam('dc', 'stop', '12'); window.__bs.setAnalysisParam('dc', 'step', '1'); });
  const r = await run('dc');
  check(!r.error && r.points === 13, `coarse sweep after cancel: ${r.error ?? r.points + ' points'}`);
  note(`UI lag while sweeping ${lag} ms; cancel ${Date.now() - t1} ms`);
});

await test('switching circuits mid-run discards the stale result', async (check, note) => {
  await openEx(EX);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '20'); window.__bs.setAnalysisParam('tran', 'maxStep', '2u'); window.__qa.toasts.length = 0; });
  await ev(() => { window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
  await sleep(500);
  await openEx('basics/voltage-divider.bsc');
  await ev(() => window.__qaP);
  const r = await ev(() => window.__qa.res());
  check(r.kind === null, `stale result shown: ${r.kind} ${r.series}`);
  check(!r.error, `error: ${r.error}`);
  check(!(await ev(() => window.__bs.A.analysisBusy.value)), 'not busy after the switch');
  const r2 = await run('tran');
  const p2 = await ev(() => window.__qa.doc().probes.map(p => p.label));
  check(same(r2.series, p2), `new circuit runs: ${r2.series} vs ${p2}`);
});

// ---------- desktop path: Tauri `simulate` mocked with ngspice-shaped results from the WASM engine ----------
// ngspice upper-cases names, sanitises nets (N@12,4 -> N_12_4), names element currents I(RLOAD), and (without the
// deck's .save cards) adds hundreds of subcircuit-internal vectors: all of these must still map to the probes.
async function installMock(opts = {}) {
  await ev(o => {
    const st = window.__mock = { calls: [], cancels: 0, delay: o.delay ?? 0, fail: o.fail ?? null, fixture: null, pending: null, started: 0, limit: false, params: [] };
    const clean = s => s.replace(/[^A-Za-z0-9_]/g, '_').toUpperCase();
    const pref = { res: 'R', cap: 'C', ind: 'L', vdc: 'V', vsin: 'V', vpulse: 'V', battery: 'V', idc: 'I' };
    const ngNames = (d, map) => {
      const net = n => { const i = map.netNames.indexOf(n); return i > 0 && (!map.netNames[i] || map.netNames[i] === '0') ? `N${i}` : clean(n); };
      const elem = id => { const p = d.parts.find(x => x.id === id); const L = p && pref[p.type]; if (!L) return null; const c = clean(id); return c.startsWith(L) ? c : L + c; };
      return name => { let m = /^V\((.*)\)$/.exec(name); if (m) return `V(${net(m[1])})`; m = /^I\(([^.]*)\)$/.exec(name); if (m) { const e = elem(m[1]); return e ? `I(${e})` : null; } return null; };
    };
    const internals = (n, len, ac) => Array.from({ length: n }, (_, k) => ({ name: [`V(XU1.N${k})`, `V(A.XU1.XCLAWN.AG${k}#BRANCH_1_0)`, `I(B.XU1.XAMP.BG${k}+)`][k % 3], unit: 'V', ...(ac ? { mag_db: new Array(len).fill(-20), phase_deg: new Array(len).fill(0) } : { values: new Array(len).fill(1e3) }) }));
    async function simulate(args) {
      const m = await window.__bs.wasm();
      const json = args.json, d = JSON.parse(json), map = m.netMap(json), to = ngNames(d, map);
      const p = args.params || {}, num = (v, x) => { const n = window.__bs.adapters.parseEngNum?.(v); return typeof v === 'number' ? v : parseFloat(v) || x; };
      if (st.fixture) return st.fixture;
      if (args.analysis === 'op') {
        const r = m.op(json);
        const names = ['0'], v = [0], currents = {};
        r.net_names.forEach((n, i) => { if (i) { names.push(to(`V(${n})`).slice(2, -1)); v.push(r.node_v[i]); } });
        d.parts.forEach(q => { const k = r.part_ids.indexOf(q.id); const e = to(`I(${q.id})`); if (k >= 0 && e && r.pin_i[k]?.length) currents[e] = r.pin_i[k][0]; });
        for (let k = 0; k < 30; k++) { names.push(`XU1.N${k}`); v.push(7); }
        return { analysis: 'op', net_names: names, node_v: v, part_ids: [], pin_i: [], power: [], currents, engine: 'ngspice', diags: [] };
      }
      if (args.analysis === 'ac') {
        const r = m.ac(json, p.source, 1, 1e6, 20);
        const series = r.series.map(s => ({ ...s, name: to(s.name) })).filter(s => s.name);
        return { analysis: 'ac', f: Array.from(r.f), series: [...series.map(s => ({ name: s.name, mag_db: Array.from(s.mag_db ?? s.magDb), phase_deg: Array.from(s.phase_deg ?? s.phaseDeg) })), ...internals(60, r.f.length, true)], engine: 'ngspice', diags: [] };
      }
      const r = args.analysis === 'dc' ? m.dcSweep(json, p.source, 0, 5, 0.1) : m.tran(json, o.stop ?? 5e-3, o.maxStep ?? 1e-5);
      const series = r.series.map(s => ({ name: to(s.name), unit: s.unit, values: Array.from(s.values) })).filter(s => s.name);
      // a "long run": ngspice kept only the vectors the UI named in params.probes (bs_models::accurate::save_for_run)
      if (st.limit) {
        const want = (p.probes ?? []).map(x => x.toUpperCase());
        return { analysis: args.analysis, t: Array.from(r.t), x_name: 'time', series: series.filter(s => want.includes(s.name.toUpperCase())), engine: 'ngspice',
          diags: [{ severity: 'Warning', code: 'W_SAVE_PROBES', message: 'Long run (about 2000000 points): only the probed signals were kept.', fix: 'Click a net to add it.', parts: [], at: [], time: null }] };
      }
      return { analysis: args.analysis, t: Array.from(r.t), x_name: 'time', series: [...series, ...internals(300, r.t.length)], engine: 'ngspice', diags: [] };
    }
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 0, unregisterCallback: () => {}, convertFileSrc: s => s,
      invoke: async (cmd, args) => {
        // the desktop answers through simulate_packed (DK's binary transfer; an object reply is accepted too)
        if (cmd === 'simulate_packed') cmd = 'simulate';
        st.calls.push(cmd);
        if (cmd === 'simulate') {
          st.params.push(args.params ?? {});
          st.started = performance.now();
          if (st.fail) throw st.fail;
          const out = await simulate(args);
          // a circuit with Cadence-encrypted vendor models: the desktop ran it in PSpice (same result shape)
          if (st.engineResult && out && typeof out === 'object') out.engine = st.engineResult;
          if (st.delay) {
            await new Promise((res, rej) => { const t = setTimeout(res, st.delay); st.pending = () => { clearTimeout(t); rej([{ severity: 'Error', code: 'E_MODEL', message: 'ngspice (accurate mode) failed: Simulation cancelled.', fix: 'Press Simulate to run it again.', parts: [], at: [], time: null }]); }; });
            st.pending = null;
          }
          return out;
        }
        if (cmd === 'simulate_progress') return st.pending ? { busy: true, queued: 0, status: 'tran 42 %', percent: Math.min(99, (performance.now() - st.started) / st.delay * 100), elapsed_ms: performance.now() - st.started, engine: st.engine ?? 'ngspice' } : { busy: false, queued: 0, status: '', percent: null, elapsed_ms: 0, engine: 'ngspice' };
        if (cmd === 'simulate_cancel') { st.cancels++; if (st.pending) { st.pending(); return true; } return false; }
        if (cmd === 'save_file') { st.saved = args; return 'C:/out/' + (args.suggestedName ?? 'x'); }
        return null;
      },
    };
  }, opts);
}
const removeMock = () => ev(() => { delete window.__TAURI_INTERNALS__; });

// the same circuit with ngspice-unfriendly names: a lowercase net label, an unnamed net, a vd probe
await openEx(EX);
const tricky = await ev(() => {
  const d = window.__qa.doc();
  d.name = 'ngspice names';
  const c1 = d.labels.find(l => l.name === 'C1');
  c1.name = 'out_1k';
  d.labels = d.labels.filter(l => l.name !== 'IN');
  const r1 = d.parts.find(p => p.id === 'R1');
  d.probes.push({ label: 'V R1', kind: 'vd', at: r1.pins[0], ref: r1.pins[1] }, { label: 'I R1', kind: 'i', part: 'R1' });
  return d;
});
const trickyProbes = tricky.probes.map(p => p.label);

await test('desktop (ngspice-shaped): probes resolve by upper-cased, sanitised names; internals never plotted', async (check, note) => {
  await ev(d => window.__qa.open(d), tricky);
  await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '5m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); });
  const ref = await run('tran'); // browser engine: the reference values
  check(same(ref.series, trickyProbes), `browser ${ref.series}`);
  await installMock();
  try {
    const r = await run('tran');
    check(r.ngspice, 'mock result is an ngspice run');
    check(same(r.series, trickyProbes) && same(r.legend, trickyProbes), `ngspice tran plotted ${r.series} (missing ${r.missing})`);
    for (const p of trickyProbes) check(Math.abs(r.finals[p] - ref.finals[p]) <= 1e-6 * (1 + Math.abs(ref.finals[p])), `${p}: ${r.finals[p]} vs ${ref.finals[p]}`);
    check(r.all && r.all.every(n => !n.includes('.')), `all keeps no internals: ${r.all?.filter(n => n.includes('.')).slice(0, 3)}`);
    note(`all signals: ${r.all?.join(', ')}`);
    const ac = await run('ac');
    check(ac.series.includes('V in') && ac.series.includes('V C1') && ac.series.includes('V R1'), `ngspice ac ${ac.series} missing ${ac.missing}`);
    check(ac.legend.every(l => !/XU1/.test(l)), 'ac: no internals');
    const dc = await run('dc');
    check(['V in', 'V C1', 'V R1'].every(p => dc.series.includes(p)) && dc.legend.every(l => !/XU1/.test(l)), `ngspice dc ${dc.series} missing ${dc.missing}`);
    const op = await run('op');
    check(trickyProbes.slice(0, 2).every((p, i) => op.rows[i] === p) && !op.rows.some(x => x.includes('XU1')), `ngspice op rows ${op.rows.slice(0, 8)}`);
    check(op.rows.some(x => /^I\(/.test(x)), `ngspice op lists branch currents: ${op.rows}`);
    // cross-probe on the native result: read from it, no second ngspice run
    await run('tran');
    const n0 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    const at = tricky.parts.find(p => p.id === 'V1').pins[0];
    await ev(at => { window.__bsState.C.probeRequest.value = { kind: 'v', at, label: 'V(V1 +)', t: Date.now() }; }, at);
    await sleep(200); await ev(() => window.__qa.idle());
    const x = await ev(() => window.__qa.res());
    const n1 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    check(x.series.includes('V(V1 +)') && n1 === n0, `cross-probe: ${x.series}, simulate calls ${n0} -> ${n1}`);
    // no probes: nothing plotted in the desktop path either
    await ev(d => { d.probes = []; return window.__qa.open(d); }, tricky);
    const np = await run('tran');
    check(np.series.length === 0 && np.hint && np.all.length > 0, `desktop no probes: ${np.series} hint ${!!np.hint}`);
  } finally { await removeMock(); }
});

await test('desktop, long vendor-model run: only the probes are kept, a clicked net runs again with it', async (check, note) => {
  const vend = JSON.parse(JSON.stringify(tricky));
  vend.parts.find(p => p.id === 'R1').p = { r: 1000, model: 'RVENDOR', lib: 'vendor.lib' };
  await ev(d => window.__qa.open(d), vend);
  await installMock();
  try {
    await ev(() => { window.__mock.limit = true; window.__bs.setAnalysisParam('tran', 'stop', '5m'); });
    const r = await run('tran');
    const sent = await ev(() => window.__mock.params.at(-1).probes);
    note(`probes sent: ${sent}`);
    check(Array.isArray(sent) && sent.some(s => /^V\(out_1k\)$/i.test(s)) && sent.includes('I(R1)') && sent.some(s => /^V\(N_\d+_\d+\)$/.test(s)), `params.probes ${sent}`);
    check(same(r.series, trickyProbes), `limited run plots the probes: ${r.series} missing ${r.missing}`);
    const warn = await ev(() => window.__bsState.C.docDiags.peek().filter(d => d.code === 'W_SAVE_PROBES').length);
    check(warn === 1, 'the "kept only the probes" warning is in Diagnostics');
    const n0 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    // V1's current was not kept (both nets are probed, so a net click is still read from the result)
    await ev(() => { window.__bsState.C.probeRequest.value = { kind: 'i', part: 'V1', label: 'I V1', t: Date.now() }; });
    await sleep(200); await ev(() => window.__qa.idle());
    const x = await ev(() => window.__qa.res());
    const n1 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    const again = await ev(() => window.__mock.params.at(-1).probes);
    check(n1 === n0 + 1 && x.series.includes('I V1') && again.includes('I(V1)'), `click after a limited run: ${n1 - n0} new runs, ${x.series}, sent ${again}`);
  } finally { await removeMock(); }
});

await test('desktop, vendor-model circuit: parameter step and FFT run the native (ngspice) transient', async (check, note) => {
  // R1 "has a vendor model": the desktop app would run this circuit in ngspice, so step / FFT must too
  const vend = JSON.parse(JSON.stringify(tricky));
  vend.parts.find(p => p.id === 'R1').p = { r: 1000, model: 'RVENDOR', lib: 'vendor.lib' };
  await ev(d => window.__qa.open(d), vend);
  await installMock();
  try {
    await ev(() => { const s = window.__bs.setAnalysisParam; s('step', 'param', 'C1.c'); s('step', 'values', '1u, 2u, 4u'); s('step', 'signal', 'V C1'); s('tran', 'stop', '5m'); s('fft', 'from', '0'); s('fft', 'signal', ''); });
    const n0 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    const st = await run('step');
    const n1 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    check(!st.error && st.ngspice && st.series.length === 3 && st.series.every(n => n.startsWith('V C1 · C1.c = ')), `step ${st.error ?? st.series}`);
    check(n1 - n0 === 3, `one native run per value: ${n1 - n0}`);
    const vals = await ev(() => window.__bs.A.analysisResult.value.waves.series.map(s => s.values[Math.floor(s.values.length / 4)]));
    check(new Set(vals.map(v => v.toFixed(6))).size === 3, `the three values differ: ${vals}`);
    const ff = await run('fft');
    const n2 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    check(!ff.error && ff.ngspice && ff.series[0] === '|V in|' && n2 - n1 === 1, `fft ${ff.error ?? ff.series} (${n2 - n1} runs)`);
    note(`step ${st.series.length} traces, fft ${ff.points} bins`);
  } finally { await removeMock(); await ev(() => { window.__bs.setAnalysisParam('step', 'signal', ''); }); }
});

await test('transient setup: start / method / initial conditions are honoured or the plot says why not', async check => {
  await openEx(EX);
  await ev(() => { const s = window.__bs.setAnalysisParam; s('tran', 'stop', '20m'); s('tran', 'maxStep', '10u'); s('tran', 'method', 'gear'); s('tran', 'start', '5m'); });
  const b = await run('tran');
  const t0 = await ev(() => window.__bs.A.analysisResult.value.waves.t[0]);
  const note = await ev(() => (e => e?.dataset.text ?? e?.textContent ?? '')(document.querySelector('main.analysis .an-missing, main.analysis .an-notes-chip')));
  check(t0 >= 5e-3 - 1e-12 && !/Integration method/.test(note), `browser: t0 ${t0}, note "${note}"`);
  await installMock();
  try {
    const r = await run('tran');
    const sent = await ev(() => window.__mock.params.at(-1));
    const t1 = await ev(() => window.__bs.A.analysisResult.value.waves.t[0]);
    check(sent.method === 'gear' && sent.uic === 'no', `desktop params ${JSON.stringify(sent)}`);
    check(t1 >= 5e-3 - 1e-12 && same(r.series, probes), `desktop start slice: t0 ${t1}, ${r.series}`);
    check(!(await ev(() => window.__bs.A.analysisResult.value.note)), 'an ngspice run takes the method: no note');
  } finally {
    await removeMock();
    await ev(() => { const s = window.__bs.setAnalysisParam; s('tran', 'method', 'trap'); s('tran', 'start', '0'); });
  }
  await ev(() => window.__bs.setAnalysisParam('op', 'gmin', 'off'));
  await run('op');
  const opNote = await ev(() => document.querySelector('main.analysis .op-note')?.textContent ?? '');
  check(/gmin stepping off applies to accurate-mode/.test(opNote), `op note "${opNote}"`);
  await ev(() => window.__bs.setAnalysisParam('op', 'gmin', 'auto'));
});

await test('desktop: a huge plain transient runs the probes in the WASM pool instead of returning every signal', async check => {
  await openEx(EX);
  await installMock();
  try {
    await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '5'); window.__bs.setAnalysisParam('tran', 'maxStep', '1u'); });
    const n0 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    const r = await run('tran');
    const n1 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    check(n1 === n0 && !r.error && same(r.series, probes) && r.points > 1e6, `huge plain tran: ${n1 - n0} native calls, ${r.error ?? r.series}, ${r.points} points`);
    await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '20m'); window.__bs.setAnalysisParam('tran', 'maxStep', '10u'); });
    await run('tran');
    const n2 = await ev(() => window.__mock.calls.filter(c => c === 'simulate').length);
    check(n2 === n1 + 1, 'a normal run still uses the native engine');
  } finally { await removeMock(); }
});

await test('desktop: CSV export of a plot and of a live scope goes through the Save dialog', async check => {
  await openEx(EX);
  await installMock();
  try {
    await run('tran');
    await ev(() => { window.__qa.toasts.length = 0; window.__qa.downloads.length = 0; });
    await page.click('main.analysis button[aria-label="Export CSV"]'); await sleep(300);
    const s = await ev(() => ({ saved: window.__mock.saved, toasts: window.__qa.toasts.slice(), dl: window.__qa.downloads.length }));
    check(s.saved?.suggestedName === 'tran.csv' && s.saved.text.split('\n')[0] === ['s', ...probes].join(',') && s.dl === 0, `analysis CSV: ${JSON.stringify({ ...s, saved: s.saved?.suggestedName })}`);
    check(s.toasts.some(t => /Saved C:\/out\/tran\.csv/.test(t)), `toast ${s.toasts}`);
    // live scope: right-click menu, Export CSV
    await page.evaluate(() => window.__bs.run('view.schematic'));
    await ev(async () => { const S = window.__bsState.S; for (let i = 0; i < 10; i++) await S.step(50); });
    await sleep(300);
    const plot = await page.$('.sp-plot .wave-plot');
    if (plot) {
      const b = await plot.boundingBox();
      await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2, { button: 'right' });
      await sleep(200);
      await page.evaluate(() => [...document.querySelectorAll('.ctx-menu button')].find(x => /Export CSV/.test(x.textContent))?.click());
      await sleep(300);
    }
    const sc = await ev(() => window.__mock.saved);
    check(!!plot && sc?.suggestedName === 'scope1.csv' && /^t,/.test(sc.text), `scope CSV: ${sc?.suggestedName}`);
    await page.evaluate(() => window.__bs.run('view.analysis'));
  } finally { await removeMock(); }
});

await test('desktop, plain circuit: bs-engine progress and Cancel', async check => {
  await openEx(EX);
  await installMock({ delay: 2500 });
  try {
    await ev(() => { window.__mock.engine = 'bs-engine'; window.__qa.toasts.length = 0; window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
    await sleep(900);
    const txt = await ev(() => document.querySelector('main.analysis .an-run-txt')?.textContent ?? '');
    const bar = await ev(() => document.querySelector('button.simbtn.busy')?.textContent ?? '');
    check(/\d+ %/.test(txt) && !/ngspice/.test(txt) && /\d+ %/.test(bar), `progress "${txt}" toolbar "${bar}"`);
    await page.click('button.simbtn.busy');
    await ev(() => window.__qaP);
    const s = await ev(() => ({ err: window.__bs.A.analysisError.value, busy: window.__bs.A.analysisBusy.value, toasts: window.__qa.toasts.slice(), cancels: window.__mock.cancels }));
    check(!s.err && !s.busy && s.cancels === 1 && s.toasts.some(t => /cancelled/i.test(t)) && !s.toasts.some(t => /cannot be cancelled/.test(t)), `cancel ${JSON.stringify(s)}`);
  } finally { await removeMock(); }
});

await test('desktop: progress bar, Cancel, run after cancel, error banner, stale run on circuit switch', async (check, note) => {
  await openEx(EX);
  await installMock({ delay: 2500 });
  try {
    await ev(() => { window.__qa.toasts.length = 0; window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
    await sleep(900);
    const txt = await ev(() => document.querySelector('main.analysis .an-run-txt')?.textContent ?? '');
    check(/ngspice/.test(txt) && /\d+ %/.test(txt), `progress text: ${txt}`);
    await page.evaluate(() => [...document.querySelectorAll('main.analysis button')].find(b => b.textContent === 'Cancel')?.click());
    await ev(() => window.__qaP);
    const s = await ev(() => ({ err: window.__bs.A.analysisError.value, busy: window.__bs.A.analysisBusy.value, toasts: window.__qa.toasts.slice(), cancels: window.__mock.cancels }));
    check(!s.err && !s.busy && s.cancels === 1 && s.toasts.some(t => /cancelled/i.test(t)), `after cancel ${JSON.stringify(s)}`);
    await ev(() => { window.__mock.delay = 0; });
    const r = await run('tran');
    check(same(r.series, probes), `run after cancel: ${r.series}`);
    // error: banner + Diagnostics, no silent failure
    await ev(() => { window.__mock.fail = [{ severity: 'Error', code: 'E_MODEL', message: 'ngspice (accurate mode) failed: singular matrix at node XU1.21', fix: 'Check U1.', parts: ['U1'], at: [], time: null }]; });
    const e = await run('tran');
    check(e.err && /singular matrix/.test(e.err), `error banner: ${e.err}`);
    const dg = await ev(() => window.__bsState.C.docDiags.peek().filter(d => d.source === 'native').map(d => d.message));
    check(dg.some(m => /singular matrix/.test(m)), `diagnostics: ${dg}`);
    await ev(() => { window.__mock.fail = null; });
    const ok = await run('tran');
    check(!ok.err && !(await ev(() => window.__bsState.C.docDiags.peek().some(d => d.source === 'native'))), 'a good run clears the error');
    // switching circuits while ngspice runs: the run is cancelled and its result never shows
    await ev(() => { window.__mock.delay = 3000; window.__mock.cancels = 0; window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
    await sleep(400);
    await openEx('basics/voltage-divider.bsc');
    await ev(() => window.__qaP);
    const st = await ev(() => ({ r: window.__bs.A.analysisResult.value?.kind ?? null, busy: window.__bs.A.analysisBusy.value, cancels: window.__mock.cancels, err: window.__bs.A.analysisError.value }));
    check(st.r === null && !st.busy && st.cancels === 1 && !st.err, `switch mid-run: ${JSON.stringify(st)}`);
  } finally { await removeMock(); }
});

await test('large accurate-mode result (a vendor-model circuit: 5 probes, 94 vectors after .save)', async (check, note) => {
  const fx = FIXTURE;
  const bsc = localFile('vendor_circuit');
  if (!fx || !fs.existsSync(fx) || !bsc) { note(`skipped: no fixture ${fx}`); return; }
  const raw = JSON.parse(fs.readFileSync(fx, 'utf8'));
  // the desktop's engine shape (bs-cli accurate_engine_shape): t + series
  const shaped = { analysis: 'tran', t: raw.waves.x, x_name: 'time', series: raw.waves.series.map(s => ({ name: s.name, unit: s.unit, values: s.values })), engine: 'ngspice', diags: [] };
  const doc = JSON.parse(fs.readFileSync(bsc, 'utf8'));
  await ev(d => window.__qa.open(d, path.basename(bsc)), doc);
  await installMock();
  try {
    await page.evaluate(f => { window.__mock.fixture = f; }, shaped);
    const t = await ev(async () => {
      const t0 = performance.now();
      await window.__bs.runAnalysis('tran');
      while (!document.querySelector('main.analysis .wave-legend, main.analysis .wave-pane-head')) await new Promise(r => requestAnimationFrame(r));
      await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      return performance.now() - t0;
    });
    const r = await ev(() => window.__qa.res());
    const want = doc.probes.map(p => p.label);
    check(same(r.series, want) && same(r.legend, want), `plotted ${r.legend} vs ${want} (missing ${r.missing})`);
    check(r.all.length === shaped.series.length, `all ${r.all.length}`);
    // the lower-case net INA_REF_1k is V(INA_REF_1K) in ngspice
    const v = r.finals['INA_REF 1k'], want1k = shaped.series.find(s => s.name === 'V(INA_REF_1K)').values.at(-1);
    check(v === want1k, `INA_REF 1k final ${v} vs V(INA_REF_1K) ${want1k}`);
    note(`time to plot (UI side, ${shaped.series.length} vectors x ${shaped.t.length} points): ${t.toFixed(0)} ms`);
    await shot('analysis-vendor-circuit');
  } finally { await removeMock(); }
});

await test('desktop (PSpice-shaped): an encrypted-model circuit runs in PSpice with the same result shape', async (check, note) => {
  await openEx(EX);
  await installMock({ delay: 2000 });
  try {
    // bs_models::pspice: engine "pspice" in the result and in simulate_progress
    await ev(() => { window.__mock.engine = 'pspice'; window.__mock.engineResult = 'pspice'; window.__qa.toasts.length = 0; window.__bs.A.analysisKind.value = 'tran'; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
    await sleep(800);
    const txt = await ev(() => document.querySelector('main.analysis .an-run-txt')?.textContent ?? '');
    check(/in PSpice/.test(txt) && /\d+ %/.test(txt), `progress text: ${txt}`);
    await ev(() => window.__qaP);
    await ev(() => { window.__mock.delay = 0; });
    const r = await run('tran');
    check(r.ngspice && same(r.series, probes) && same(r.legend, probes), `PSpice tran plotted ${r.series} (missing ${r.missing})`);
    const flag = await ev(() => window.__bs.A.analysisResult.value?.pspice === true);
    check(flag, 'the result says it came from PSpice');
    const op = await run('op');
    check(op.rows.length > 0 && !op.rows.some(x => x.includes('XU1')), `PSpice op rows ${op.rows.slice(0, 6)}`);
    // a PSpice warning (its own text) reaches Diagnostics like an ngspice one
    await ev(() => { window.__mock.fixture = null; });
    // Cancel goes to simulate_cancel (the PSpice process is killed)
    await ev(() => { window.__mock.delay = 2000; window.__qaP = window.__bs.A.runCurrentAnalysis(); });
    await sleep(600);
    await page.evaluate(() => [...document.querySelectorAll('main.analysis button')].find(b => b.textContent === 'Cancel')?.click());
    await ev(() => window.__qaP);
    const s = await ev(() => ({ err: window.__bs.A.analysisError.value, cancels: window.__mock.cancels, toasts: window.__qa.toasts.slice() }));
    check(!s.err && s.cancels >= 1 && s.toasts.some(t => /cancelled/i.test(t)), `cancel ${JSON.stringify(s)}`);
    note(`progress: ${txt}`);
  } finally { await removeMock(); }
});

writeJson('analysis', results);
console.log(`\n${results.length - failed}/${results.length} passed`);
await browser.close();
process.exit(failed ? 1 : 0);
