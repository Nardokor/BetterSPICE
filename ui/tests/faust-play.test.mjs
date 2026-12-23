// The Faust tab's audio (src/faust: signals.ts, render.ts, player.ts; proposals/faust-web/PROPOSAL.md, phases 1 and 2).
// In Node: the test signals and the file loop, and the safety render that runs before a program may play, which
// refuses a program that gives a value that is not a number or goes beyond 1 kV. In Chrome (puppeteer-core, an
// OfflineAudioContext, the modules served by Vite, a page whose script policy refuses blob: modules): the overdrive
// golden rendered through faustwasm's shared AudioWorklet module in the player's graph matches FaustOfflineProcessor
// on the same input within float32 rounding, the clamp holds a 13 V output at ±1, a swap replaces the program in place
// with its crossfade, a swap on a live AudioContext keeps the slider at the pot position set on the first program, a
// swap ends when the graph is disposed under it, a file signal plays the file in a loop, the circuit's own sources go one channel to each input, in volts, and a live
// input (an AudioContext, Chrome's fake microphone) is opened without the browser's voice processing and reaches the
// program at its full scale, one channel or their mean.
// Run: node --test ui/tests/faust-play.test.mjs   (the Chrome cases need Chrome: CHROME=/path/to/chrome, else the
// usual install places; they are skipped without it)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { faustCompiler } = await import('./faust-node.mjs');

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, '..', '..');
const S = await import('../src/faust/signals.ts');
const R = await import('../src/faust/render.ts');
const { C, compiler } = await faustCompiler();
const golden = n => fs.readFileSync(path.join(repo, 'crates', 'bs-engine', 'tests', 'data', 'faust', n), 'utf8');
const peakOf = a => a.reduce((m, v) => Math.max(m, Math.abs(v)), 0);

test('a file loops as the player loops it, its channels mixed to one', () => {
  assert.deepEqual([...S.fileSamples(new Float32Array([1, 2, 3]), 7)], [1, 2, 3, 1, 2, 3, 1]);
  assert.deepEqual([...S.fileSamples(new Float32Array(0), 3)], [0, 0, 0]);
  assert.deepEqual([...S.monoMix([new Float32Array([1, 0]), new Float32Array([0, 1])])], [0.5, 0.5]);
});

test('the test signals have peak 1, and the looped ones repeat their loop', () => {
  const sr = 48000;
  const sine = S.signalSamples('sine', sr, sr, 1000);
  assert.ok(Math.abs(peakOf(sine) - 1) < 1e-6);
  assert.ok(Math.abs(sine[12] - 1) < 1e-6, 'a 1 kHz sine at 48 kHz peaks at sample 12');
  const imp = S.signalSamples('impulse', sr, sr);
  assert.deepEqual([...imp.keys()].filter(i => imp[i] !== 0), [0, sr / S.IMPULSE_RATE]);
  for (const kind of ['sweep', 'noise']) {
    const n = S.loopFrames(kind, sr);
    const a = S.signalSamples(kind, sr, n + 100);
    assert.ok(peakOf(a) <= 1 && peakOf(a) > 0.9, `${kind}: peak ${peakOf(a)}`);
    assert.deepEqual([...a.subarray(n, n + 100)], [...a.subarray(0, 100)], `${kind}: the loop repeats`);
  }
  assert.deepEqual([...S.signalSamples('noise', sr, 64)], [...S.signalSamples('noise', sr, 64)], 'the noise is the same each time');
});

const volts = (kind, v, sr, freq = 1000) => S.signalSamples(kind, sr, sr, freq).map(x => x * v);

test('the safety render passes the overdrive golden on its own input, 0.3 V at 1 kHz', async () => {
  const p = await C.compileProgram(compiler, 'overdrive', golden('dk-overdrive-48000.dsp'));
  const r = await R.safetyCheck(p, 48000, [volts('sine', 0.3, 48000)]);
  assert.ok(r.ok, r.reason);
  assert.ok(r.peak[0] > 0.01 && r.peak[0] < 20, `peak ${r.peak[0]} V`);
});

test('the safety render refuses a program that gives a value that is not a number', async () => {
  const p = await C.compileProgram(compiler, 'nan', 'process = log;');
  const r = await R.safetyCheck(p, 48000, [volts('sine', 0.1, 48000)], {}, ['VOUT']);
  assert.equal(r.ok, false);
  assert.match(r.reason, /^VOUT gives a value that is not a number/);
});

test('the safety render refuses a program that goes beyond 1 kV', async () => {
  const p = await C.compileProgram(compiler, 'loud', 'process = *(10000);');
  const r = await R.safetyCheck(p, 48000, [volts('sine', 0.3, 48000)]);
  assert.equal(r.ok, false);
  assert.match(r.reason, /^Output 1 reaches 3\.00e\+3 V/);
});

test('the safety render applies the sliders it is given', async () => {
  const p = await C.compileProgram(compiler, 'gain', 'process = *(hslider("P1", 1, 0, 2, 0.01));');
  const r = await R.renderOffline(p, 48000, [volts('sine', 1, 48000)], 4800, { '/gain/P1': 0.5 });
  assert.ok(Math.abs(r.peak[0] - 0.5) < 1e-3, `peak ${r.peak[0]}`);
});

// --- in Chrome ---

function findChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const places = {
    darwin: ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/Applications/Chromium.app/Contents/MacOS/Chromium'],
    win32: ['C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe'],
    linux: ['/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'],
  }[process.platform] ?? [];
  return places.find(p => fs.existsSync(p)) ?? null;
}
const chrome = findChrome();

/** The app's script policy (web/_headers, src-tauri/tauri.conf.json) without blob:: libfaust and faustwasm's shared
 *  AudioWorklet module load from the page's own origin, so the player works without it. */
const PAGE_CSP = "script-src 'self' 'wasm-unsafe-eval'";

/** A page of the Vite dev server (the app's own config: libfaust, the @ alias), blank, under PAGE_CSP, that imports
 *  src/faust. */
async function page() {
  const { createServer } = await import('vite');
  // its own cache: node_modules/.vite is shared by every checkout linked to it, and another run may empty it
  const cacheDir = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-faust-vite-'));
  cleanup.push(() => fs.rmSync(cacheDir, { recursive: true, force: true }));
  const vite = await createServer({
    root: path.join(here, '..'), configFile: path.join(here, '..', 'vite.config.ts'), logLevel: 'silent', cacheDir,
    server: { port: 0, host: '127.0.0.1', hmr: false },
    plugins: [{ name: 'faust-play-test', configureServer(s) { s.middlewares.use('/__faust-play', (_q, res) => { res.setHeader('content-type', 'text/html'); res.end(`<!doctype html><meta http-equiv="Content-Security-Policy" content="${PAGE_CSP}"><title>faust-play</title>`); }); } }],
  });
  await vite.listen();
  cleanup.push(() => vite.close());
  const { default: puppeteer } = await import('puppeteer-core');
  const browser = await puppeteer.launch({ executablePath: chrome, headless: true, args: ['--no-first-run', '--autoplay-policy=no-user-gesture-required', '--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] });
  cleanup.push(() => browser.close());
  const pg = await browser.newPage();
  const errors = [];
  pg.on('pageerror', e => errors.push(String(e)));
  await pg.goto(`http://127.0.0.1:${vite.httpServer.address().port}/__faust-play`);
  // the page's own compiler: libfaust in the page (the worker is not needed here)
  await pg.evaluate(async () => {
    const [L, C, R, P, S, Li] = await Promise.all(['/src/faust/libfaust.ts', '/src/faust/compile.ts', '/src/faust/render.ts', '/src/faust/player.ts', '/src/faust/signals.ts', '/src/faust/live.ts'].map(m => import(m)));
    window.__f = { compiler: await L.loadCompiler(), C, R, P, S, Li };
  });
  return { pg, errors };
}

// closed when the file's tests are over (an after() inside a test runs when that test ends)
const cleanup = [];
after(async () => { for (const f of cleanup.reverse()) await f(); });

const browserCase = { skip: chrome ? false : 'no Chrome (set CHROME)', timeout: 120_000 };
let shared;
const getPage = async () => (shared ??= page());

test('in Chrome, the page refuses a blob: worklet module, and the player\'s node has the shared module\'s message controls', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const ctx = new OfflineAudioContext({ numberOfChannels: 1, length: 128, sampleRate: 48000 });
    const src = 'registerProcessor("bs-probe", class extends AudioWorkletProcessor { process() { return true; } });';
    let refused = false;
    try { await ctx.audioWorklet.addModule(URL.createObjectURL(new Blob([src], { type: 'text/javascript' }))); }
    catch { refused = true; }
    const p = await C.compileProgram(compiler, 'gain', 'process = *(hslider("P1", 1, 0, 2, 0.01));');
    const g = await P.FaustGraph.create(ctx, p, 'gain');
    return { refused, params: g.node.parameters.size };
  });
  assert.deepEqual(errors, []);
  assert.equal(r.refused, true, 'the page policy let a blob: module in: the test would not see a return to blob:');
  assert.equal(r.params, 0, 'a node of the shared module has no AudioParams (its sliders go by message)');
});

test('in Chrome, the overdrive golden through the player\'s AudioWorklet matches FaustOfflineProcessor', browserCase, async () => {
  const { pg, errors } = await getPage();
  const text = golden('dk-overdrive-48000.dsp');
  const r = await pg.evaluate(async text => {
    const { compiler, C, R, P, S } = window.__f;
    const sr = 48000, frames = sr / 2;
    const p = await C.compileProgram(compiler, 'overdrive', text);
    const input = S.signalSamples('sine', sr, frames, 1000).map(x => x * 0.3);
    const want = (await R.renderOffline(p, sr, [input], frames)).outputs[0];
    const ctx = new OfflineAudioContext({ numberOfChannels: 1, length: frames, sampleRate: sr });
    const g = await P.FaustGraph.create(ctx, p, 'overdrive');
    // the program's node alone: the test's own source in, the node out to the destination (the monitor stays at 0)
    const b = ctx.createBuffer(1, frames, sr);
    b.copyToChannel(input, 0);
    const src = ctx.createBufferSource();
    src.buffer = b;
    src.connect(g.node);
    g.node.connect(ctx.destination);
    src.start(0);
    const got = (await ctx.startRendering()).getChannelData(0);
    let err = 0, peak = 0;
    for (let n = 0; n < frames; n++) { err = Math.max(err, Math.abs(got[n] - want[n])); peak = Math.max(peak, Math.abs(want[n])); }
    return { err, peak };
  }, text);
  assert.deepEqual(errors, []);
  assert.ok(r.peak > 0.01, `the output peak is ${r.peak} V`);
  assert.ok(r.err <= r.peak * 1e-6, `largest difference ${r.err} V for a peak of ${r.peak} V`);
});

test('in Chrome, the clamp holds a 13 V output at ±1 on the speakers', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const sr = 48000, frames = sr / 2;
    const p = await C.compileProgram(compiler, 'opamp', 'process = *(130);');
    const ctx = new OfflineAudioContext({ numberOfChannels: 2, length: frames, sampleRate: sr });
    const g = await P.FaustGraph.create(ctx, p, 'opamp');
    g.setMonitor(0); // 0 dB: full scale per volt, so 13 V asks for 13 times full scale
    g.setSignal({ kind: 'sine', freq: 1000, volts: 0.1 });
    g.start(0);
    const out = await ctx.startRendering();
    const peak = c => out.getChannelData(c).reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    const head = out.getChannelData(0).subarray(0, 48).reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    return { left: peak(0), right: peak(1), head };
  });
  assert.deepEqual(errors, []);
  assert.equal(r.left, 1);
  assert.equal(r.right, 1);
  assert.ok(r.head < 0.2, `the fade-in starts low: ${r.head} in the first millisecond`);
});

test('in Chrome, a swap replaces the program in place with a 20 ms crossfade, its sliders set from the start', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const sr = 48000, frames = sr / 2, at = 0.25;
    const a = await C.compileProgram(compiler, 'a', 'process = *(1);');
    // the new program's slider is 1 by default: the swap sets it to 3 by message before the node runs
    const b = await C.compileProgram(compiler, 'b', 'process = *(hslider("P1", 1, 0, 4, 0.01));');
    const ctx = new OfflineAudioContext({ numberOfChannels: 2, length: frames, sampleRate: sr });
    const g = await P.FaustGraph.create(ctx, a, 'a');
    g.setMonitor(0);
    g.setSignal({ kind: 'sine', freq: 1000, volts: 0.1 });
    g.start(0);
    const first = g.node;
    ctx.suspend(at).then(async () => { await g.swap(b, 'b', { '/b/P1': 3 }, at); ctx.resume(); });
    const out = (await ctx.startRendering()).getChannelData(0);
    const peak = (t0, t1) => { let m = 0; for (let n = Math.round(t0 * sr); n < Math.round(t1 * sr); n++) m = Math.max(m, Math.abs(out[n])); return m; };
    return { before: peak(0.1, at), after: peak(at + 0.03, 0.45), fade: peak(at, at + 0.02), fits: g.fits(b), swapped: g.node !== first };
  });
  assert.deepEqual(errors, []);
  assert.ok(r.swapped && r.fits);
  assert.ok(Math.abs(r.before - 0.1) < 1e-3, `before the swap: ${r.before}`);
  assert.ok(Math.abs(r.after - 0.3) < 1e-3, `after the swap: ${r.after}`);
  assert.ok(r.fade <= 0.3 + 1e-3, `the crossfade stays between the two: ${r.fade}`);
});

test('in Chrome, a live AudioContext swap keeps the slider at the pot position set on the first program', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const ctx = new AudioContext();
    await ctx.resume();
    // the first program's pot sits at 3 (0.3 V on the 0.1 V sine); the new program's slider starts at 1 (0.1 V)
    const a = await C.compileProgram(compiler, 'a', 'process = *(hslider("P1", 1, 0, 4, 0.01));');
    const b = await C.compileProgram(compiler, 'b', 'process = *(hslider("P1", 1, 0, 4, 0.01));');
    // Resolves when the audio clock reaches `when`, from a silent source's ended event; the wall-clock timer only
    // fails a stuck clock, so the levels are read at an audio time and never after a wall-clock sleep.
    const audioWait = (when, limitMs = 5000) => new Promise((res, rej) => {
      const c = ctx.createConstantSource();
      c.offset.value = 0;
      c.connect(ctx.destination);
      const timer = setTimeout(() => { c.onended = null; try { c.stop(); } catch { /* not running */ } c.disconnect(); rej(new Error(`the audio clock did not reach ${when.toFixed(3)} s`)); }, limitMs);
      c.onended = () => { clearTimeout(timer); c.disconnect(); res(); };
      c.start(ctx.currentTime);
      c.stop(when);
    });
    // the meter's last 2048 samples: wait for them to hold only the program that is playing
    const meter = 2048 / ctx.sampleRate;
    let g;
    try {
      g = await P.FaustGraph.create(ctx, a, 'a');
      g.setMonitor(0);
      g.setSignal({ kind: 'sine', freq: 1000, volts: 0.1 });
      g.start();
      g.setParam('/a/P1', 3); // the pot position set on the first program while it plays
      // the monitor fades in over FADE_SECONDS; read the meter once it holds P1 = 3 only
      await audioWait(ctx.currentTime + P.FADE_SECONDS + 0.05 + meter);
      const before = g.peaks().left;
      const first = g.node;
      await g.swap(b, 'b', { '/b/P1': 3 });
      const swappedAt = ctx.currentTime;
      // the 20 ms crossfade ends and the old node goes 10 ms after it; read once the meter holds the new program only
      await audioWait(swappedAt + P.SWAP_SECONDS + 0.05 + meter);
      const after = g.peaks().left;
      const swapped = g.node !== first;
      const fits = g.fits(b);
      // a later slider move on the new program still reaches it
      const setAt = ctx.currentTime;
      g.setParam('/b/P1', 2);
      await audioWait(setAt + 0.05 + meter);
      const later = g.peaks().left;
      return { before, after, later, swapped, fits };
    } finally {
      g?.dispose();
      await ctx.close();
    }
  });
  assert.deepEqual(errors, []);
  assert.ok(r.swapped && r.fits);
  assert.ok(Math.abs(r.before - 0.3) < 1e-3, `before the swap: ${r.before}`);
  assert.ok(Math.abs(r.after - 0.3) < 1e-3, `after the swap: ${r.after}`);
  assert.ok(Math.abs(r.later - 0.2) < 1e-3, `after P1 is moved to 2: ${r.later}`);
});

test('in Chrome, a swap ends when the graph is disposed under it, and drops the new program', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const a = await C.compileProgram(compiler, 'a', 'process = *(hslider("P1", 1, 0, 4, 0.01));');
    const b = await C.compileProgram(compiler, 'b', 'process = *(hslider("P1", 1, 0, 4, 0.01));');
    const ctx = new AudioContext();
    await ctx.resume();
    const g = await P.FaustGraph.create(ctx, a, 'a');
    g.setSignal({ kind: 'sine', freq: 1000, volts: 0.1 });
    g.start();
    const first = g.node;
    // the worklet never answers the swap, as when Stop closes the device under it: the new node's port is cut
    const post = MessagePort.prototype.postMessage;
    let sent;
    const asked = new Promise(res => { sent = res; });
    MessagePort.prototype.postMessage = function (m, ...rest) {
      if (m?.type === 'param') { sent(); return; }
      return post.call(this, m, ...rest);
    };
    try {
      const swap = g.swap(b, 'b', { '/b/P1': 3 }).then(() => 'ended');
      await asked;
      g.dispose();
      const end = await Promise.race([swap, new Promise(res => setTimeout(res, 3000, 'still waiting'))]);
      return { end, kept: g.node === first };
    } finally {
      MessagePort.prototype.postMessage = post;
      await ctx.close();
    }
  });
  assert.deepEqual(errors, []);
  assert.equal(r.end, 'ended');
  assert.ok(r.kept, 'the disposed graph did not take the new program');
});

test('in Chrome, a file signal plays the file in a loop at its full scale in volts', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const sr = 48000, frames = sr / 2;
    const p = await C.compileProgram(compiler, 'id', 'process = _;');
    const ctx = new OfflineAudioContext({ numberOfChannels: 2, length: frames, sampleRate: sr });
    const file = ctx.createBuffer(1, sr / 10, sr); // 0.1 s: plays five times
    const d = file.getChannelData(0);
    for (let n = 0; n < d.length; n++) d[n] = 0.5 * Math.sin(2 * Math.PI * 440 * n / sr);
    const g = await P.FaustGraph.create(ctx, p, 'id');
    g.setMonitor(0);
    g.setSignal({ kind: 'file', freq: 1000, volts: 1.5 }, file);
    g.start(0);
    const out = (await ctx.startRendering()).getChannelData(0);
    let err = 0;
    for (let n = Math.round(0.06 * sr); n < frames; n++) err = Math.max(err, Math.abs(out[n] - 1.5 * d[n % d.length]));
    return { err };
  });
  assert.deepEqual(errors, []);
  assert.ok(r.err < 1e-5, `largest difference from the looped file: ${r.err}`);
});

test('in Chrome, the circuit signal gives each input its own channel of the drive, in volts', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const sr = 48000, frames = sr / 4;
    const p = await C.compileProgram(compiler, 'two', 'process(a, b) = a, 2 * b;');
    const ctx = new OfflineAudioContext({ numberOfChannels: 2, length: frames, sampleRate: sr });
    const drive = ctx.createBuffer(2, sr / 50, sr); // 20 ms, as a circuit's simulation time
    const a = drive.getChannelData(0), b = drive.getChannelData(1);
    for (let n = 0; n < a.length; n++) { a[n] = 0.3 * Math.sin(2 * Math.PI * 1000 * n / sr); b[n] = n / a.length - 0.5; }
    const g = await P.FaustGraph.create(ctx, p, 'two');
    g.setMonitor(0);
    g.setOutputs(0, 1);
    g.setDrive(drive);
    g.setSignal({ kind: 'circuit', freq: 1000, volts: 7 }); // the level does not apply: the drive is in volts
    g.start(0);
    const rendered = await ctx.startRendering();
    const l = rendered.getChannelData(0), rt = rendered.getChannelData(1);
    let errA = 0, errB = 0;
    for (let n = Math.round(0.06 * sr); n < frames; n++) {
      errA = Math.max(errA, Math.abs(l[n] - a[n % a.length]));
      errB = Math.max(errB, Math.abs(rt[n] - 2 * b[n % b.length]));
    }
    return { errA, errB };
  });
  assert.deepEqual(errors, []);
  assert.ok(r.errA < 1e-5 && r.errB < 1e-5, `largest differences from the drive's channels: ${r.errA}, ${r.errB}`);
});

test('a live input failure says what to do', async () => {
  const Li = await import('../src/faust/live.ts');
  assert.match(Li.liveErrorText({ name: 'NotAllowedError' }), /^The audio input was refused\. Allow the microphone/);
  assert.match(Li.liveErrorText({ name: 'NotFoundError' }), /^No audio input was found/);
  assert.match(Li.liveErrorText({ name: 'NotSupportedError' }), /different sample rates/);
  assert.deepEqual(Li.liveProcessing({ settings: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } }), []);
  assert.deepEqual(Li.liveProcessing({ settings: { echoCancellation: 'remote-only', noiseSuppression: true } }), ['echo cancellation', 'noise suppression']);
});

test('in Chrome, the live input opens without echo cancellation, noise suppression or automatic gain', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { Li } = window.__f;
    const l = await Li.openLiveInput('', 48000);
    const out = { why: Li.liveUnavailable(), channels: l.channels, settings: l.settings, kept: Li.liveProcessing(l), live: l.stream.getAudioTracks()[0].readyState };
    Li.closeLiveInput(l);
    return { ...out, after: l.stream.getAudioTracks()[0].readyState };
  });
  assert.deepEqual(errors, []);
  assert.equal(r.why, null);
  assert.deepEqual(r.kept, [], `processing the browser kept on: ${JSON.stringify(r.settings)}`);
  assert.ok(r.channels === 1 || r.channels === 2, `channels ${r.channels}`);
  assert.deepEqual([r.live, r.after], ['live', 'ended'], 'closing the input ends its track (the recording indicator goes off)');
});

test('in Chrome, a live input reaches the program at its full scale in volts, one channel or their mean', browserCase, async () => {
  const { pg, errors } = await getPage();
  const r = await pg.evaluate(async () => {
    const { compiler, C, P } = window.__f;
    const ctx = new AudioContext();
    await ctx.resume();
    // a two-channel stream of known levels: 0.2 on the first channel, 0.6 on the second
    const m = ctx.createChannelMerger(2), dst = ctx.createMediaStreamDestination();
    dst.channelCount = 2;
    [0.2, 0.6].forEach((v, i) => { const c = ctx.createConstantSource(); c.offset.value = v; c.connect(m, 0, i); c.start(); });
    m.connect(dst);
    const p = await C.compileProgram(compiler, 'id', 'process = _;');
    const g = await P.FaustGraph.create(ctx, p, 'id');
    g.setMonitor(-120);
    g.start();
    const wait = ms => new Promise(res => setTimeout(res, ms));
    const out = {};
    for (const ch of ['mix', 0, 1]) {
      g.setLive(dst.stream, ch);
      g.setSignal({ kind: 'live', freq: 1000, volts: 2 });
      await wait(300);
      // a busy machine can take longer to bring the first samples of the stream
      for (let ms = 0; g.peaks().input === 0 && ms < 10_000; ms += 300) await wait(300);
      await wait(300);
      out[ch] = g.peaks();
    }
    g.dispose();
    await ctx.close();
    return out;
  });
  assert.deepEqual(errors, []);
  for (const [ch, want] of [['0', 0.4], ['1', 1.2], ['mix', 0.8]]) {
    const pk = r[ch];
    assert.ok(Math.abs(pk.left - want) < 1e-3, `channel ${ch}: output ${pk.left} V, not ${want} V`);
    assert.ok(Math.abs(pk.input - want) < 1e-3, `channel ${ch}: input meter ${pk.input} V, not ${want} V`);
    assert.equal(pk.nonFinite, false);
  }
});
