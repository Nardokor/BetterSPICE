// The schematic in the loop of the Faust tab (src/faust/links.ts; proposals/faust-web/PROPOSAL.md, phase 2): a slider
// of the program is linked to its part (a pot's `pos`, a slider resistor's `r`), moving P1 of the Baxandall in the
// document sends `/<name>/P1` to the node and nothing else, the same value coming back from the circuit is not sent
// twice, and any other change of the circuit changes circuitKey (the program must be exported again). Then the
// program's render with P1 at 0.25 matches the official compiler's: `faustprobe --set P1=0.25` (tools/faust) on the same program.
// Run: node --test ui/tests/faust-link.test.mjs   (the render case needs ui/src/engine/wasm/pkg, faustprobe
// and the Faust compiler: BSPICE_FAUSTPROBE and BSPICE_FAUST, else on PATH, see tools/faust/README.md; it is skipped without them)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, '..', '..');
const L = await import('../src/faust/links.ts');
const BAX = 'baxandall-bass-treble-tone-control-op-amp';
const baxandall = () => JSON.parse(fs.readFileSync(path.join(repo, 'examples', 'audio', BAX + '.bsc'), 'utf8'));
const withP = (doc, id, key, value) => ({ ...doc, parts: doc.parts.map(p => (p.id === id ? { ...p, p: { ...p.p, [key]: value } } : p)) });

// the export's controls of the Baxandall (faustInterface) and the compiled program's sliders, as the tab gets them
const CONTROLS = [{ part: 'P1', key: 'pos' }, { part: 'P2', key: 'pos' }, { part: 'R9', key: 'r' }];
const SLIDERS = [{ path: '/bax/P1', label: 'P1' }, { path: '/bax/P2', label: 'P2' }, { path: '/bax/gain', label: 'gain' }];

test('a slider is linked to the part its label names, with that part\'s key', () => {
  assert.deepEqual(L.makeLinks(CONTROLS, SLIDERS), [{ part: 'P1', key: 'pos', path: '/bax/P1' }, { part: 'P2', key: 'pos', path: '/bax/P2' }]);
});

test('moving P1 of the Baxandall in the document sends /…/P1 to the node, once', () => {
  const links = L.makeLinks(CONTROLS, SLIDERS);
  const sent = [];
  const sync = new L.LinkSync(links, (p, v) => sent.push([p, v]));
  const doc = baxandall();
  sync.sync(doc);
  assert.deepEqual(sent, [['/bax/P1', 0.5], ['/bax/P2', 0.5]], 'the first sync sends the circuit\'s values');
  sent.length = 0;
  const moved = withP(doc, 'P1', 'pos', 0.25);
  sync.sync(moved);
  assert.deepEqual(sent, [['/bax/P1', 0.25]]);
  sent.length = 0;
  sync.sync(moved);
  assert.deepEqual(sent, [], 'an unchanged value is not sent again');
  sync.note('P2', 0.8); // the tab's own slider moved P2 and wrote it to the circuit
  sync.sync(withP(moved, 'P2', 'pos', 0.8));
  assert.deepEqual(sent, [], 'the value the tab sent, coming back from the circuit, is not sent again');
});

test('circuitKey ignores the linked values and sees every other change', () => {
  const links = L.makeLinks(CONTROLS, SLIDERS);
  const doc = baxandall();
  const key = L.circuitKey(doc, links);
  assert.equal(L.circuitKey(withP(doc, 'P1', 'pos', 0.1), links), key, 'a pot turned: same program');
  assert.notEqual(L.circuitKey(withP(doc, 'P1', 'r', 47000), links), key, 'the pot\'s resistance: another program');
  const r = doc.parts.find(p => p.type === 'res');
  assert.notEqual(L.circuitKey(withP(doc, r.id, 'r', 2 * Number(r.p.r)), links), key, `${r.id} changed: another program`);
  assert.notEqual(L.circuitKey(withP(doc, 'P1', 'pos', 0.1), []), key, 'without links, a pot is part of the program');
});

// --- the render against faustprobe ---

function findProbe() {
  if (process.env.BSPICE_FAUSTPROBE) return process.env.BSPICE_FAUSTPROBE;
  try { return execFileSync(process.platform === 'win32' ? 'where' : 'which', ['faustprobe'], { encoding: 'utf8' }).split(/\r?\n/)[0].trim() || null; }
  catch { return null; }
}
const probe = findProbe();
const pkg = path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
const haveWasm = fs.existsSync(path.join(pkg, 'bs_wasm.js'));
const skip = !haveWasm ? 'no WASM engine package (scripts/ensure-wasm.mjs)' : !probe ? 'no faustprobe (set BSPICE_FAUSTPROBE)' : false;

/** A mono 32-bit float WAV file. */
function wav(x, sr) {
  const h = Buffer.alloc(44);
  h.write('RIFF', 0); h.writeUInt32LE(36 + x.length * 4, 4); h.write('WAVEfmt ', 8); h.writeUInt32LE(16, 16);
  h.writeUInt16LE(3, 20); h.writeUInt16LE(1, 22); h.writeUInt32LE(sr, 24); h.writeUInt32LE(sr * 4, 28); h.writeUInt16LE(4, 32); h.writeUInt16LE(32, 34);
  h.write('data', 36); h.writeUInt32LE(x.length * 4, 40);
  return Buffer.concat([h, Buffer.from(x.buffer, x.byteOffset, x.byteLength)]);
}

/** The first column of a float64 .npy file of the shape (rows, columns). */
function npyColumn(b) {
  const at = 10 + b.readUInt16LE(8), head = b.toString('latin1', 10, at);
  const [, rows, cols] = head.match(/'<f8'.*'shape': \((\d+), (\d+)\)/).map(Number);
  assert.equal(b.length, at + rows * cols * 8, 'the .npy file is whole');
  return Float64Array.from({ length: rows }, (_, n) => b.readDoubleLE(at + n * cols * 8));
}

test('the Baxandall with P1 at 0.25 renders as faustprobe --set P1=0.25 renders it', { skip, timeout: 120_000 }, async () => {
  const { faustCompiler } = await import('./faust-node.mjs');
  const R = await import('../src/faust/render.ts');
  const { C, compiler } = await faustCompiler();
  const { createServer } = await import('./vite-server.mjs');
  globalThis.__bsWasm = async () => fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm'));
  const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
  after(() => vite.close());
  const W = await vite.ssrLoadModule('/src/engine/wasm.ts');
  const sr = 48000, frames = 4800;
  const prog = await W.exportFaustProgram(baxandall(), { method: 'dk', sr: [sr], sourceName: BAX + '.bsc' });
  assert.ok(prog.controls.includes('P1'), `P1 is live: ${prog.controls}`);
  const p = await C.compileProgram(compiler, 'bax', prog.text);
  const path1 = p.summary.controls.find(c => c.label === 'P1').path;
  const impulse = new Float32Array(frames); impulse[0] = 1;
  const ours = (await R.renderOffline(p, sr, [impulse], frames, { [path1]: 0.25 })).outputs[0];
  const mid = (await R.renderOffline(p, sr, [impulse], frames, {})).outputs[0];

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-faust-link-'));
  after(() => fs.rmSync(dir, { recursive: true, force: true }));
  fs.writeFileSync(path.join(dir, 'bax.dsp'), prog.text);
  fs.writeFileSync(path.join(dir, 'in.wav'), wav(impulse, sr));
  execFileSync(probe, ['--double', '--sr', String(sr), '--in', 'file:' + path.join(dir, 'in.wav'), '-n', String(frames), '--set', 'P1=0.25', '--out', path.join(dir, 'out.npy'), path.join(dir, 'bax.dsp')], { stdio: 'pipe' });
  const theirs = npyColumn(fs.readFileSync(path.join(dir, 'out.npy')));
  assert.equal(theirs.length, frames);
  let err = 0, peak = 0, moved = 0;
  for (let n = 0; n < frames; n++) {
    err = Math.max(err, Math.abs(ours[n] - theirs[n]));
    peak = Math.max(peak, Math.abs(theirs[n]));
    moved = Math.max(moved, Math.abs(mid[n] - theirs[n]));
  }
  assert.ok(peak > 1e-3, `faustprobe's peak is ${peak}`);
  assert.ok(err <= peak * 1e-6, `largest difference ${err} for a peak of ${peak}`);
  assert.ok(moved > peak * 1e-3, `P1 at 0.25 differs from P1 at 0.5 (${moved}): the slider reached the program`);
});
