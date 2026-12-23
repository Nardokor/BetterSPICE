// The Faust tab's Render (src/faust/drive.ts, bs-wasm faustDrive; proposals/faust-web/PROPOSAL.md, phase 3): the
// relative RMS difference is verify.rs rel_rms, and for every audio example that `bspice verify-faust` checks with its
// defaults, the program compiled by libfaust and rendered offline by faustwasm on the circuit's own sources computes
// what the export's model computes in Rust on them. Only the float32 of the Web Audio buffers separates the two.
// With the transient analysis, the program's difference from it is the model's, as verify-faust measures it.
// Run: node --test ui/tests/faust-render.test.mjs   (the render cases need ui/src/engine/wasm/pkg: skipped without it)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, '..', '..');
const D = await import('../src/faust/drive.ts');

test('the relative RMS difference follows verify-faust: lag, first sample, zero reference', () => {
  assert.equal(D.relRms([1, 2, 3], [1, 2, 3]), 0);
  assert.ok(Math.abs(D.relRms([1, 2, 4], [1, 2, 3]) - Math.sqrt(1 / 14)) < 1e-15);
  // the program lags the reference by one sample, and the first sample is left out
  assert.equal(D.relRms([9, 9, 1, 2, 3], [5, 1, 2, 3], 1, 1), 0);
  assert.equal(D.relRms([0.5, 0], [0, 0]), 0.5, 'a zero reference: the absolute RMS difference');
});

test('the figures compare the program with the model, and with the transient only when there is one', () => {
  const d = { outputs: ['OUT'], model: [[1, 2, 3]], tran: [[1, 2, 3.3]], lag: 0, from: 0, modelVsTran: [0.07], noTran: null };
  const f = D.renderFigures([Float32Array.of(1, 2, 3)], d);
  assert.deepEqual(f.programVsModel, [0]);
  assert.ok(Math.abs(f.programVsTran[0] - D.relRms([1, 2, 3], [1, 2, 3.3])) < 1e-15);
  assert.deepEqual(f.modelVsTran, [0.07]);
  const g = D.renderFigures([Float32Array.of(1, 2, 3)], { ...d, tran: [], noTran: 'V1 holds still' });
  assert.equal(g.programVsTran, null);
  assert.equal(g.modelVsTran, null);
  assert.ok(D.sameInput({ sr: 1, u: [[1, 2]] }, { sr: 1, u: [[1, 2]] }));
  assert.ok(!D.sameInput({ sr: 1, u: [[1, 2]] }, { sr: 1, u: [[1, 3]] }));
});

const pkg = path.join(here, '..', 'src', 'engine', 'wasm', 'pkg');
const skip = fs.existsSync(path.join(pkg, 'bs_wasm.js')) ? false : 'no WASM engine package (scripts/ensure-wasm.mjs)';

let shared;
/** The WASM engine (through the app's src/engine/wasm.ts) and libfaust in Node. */
async function tools() {
  return (shared ??= (async () => {
    const { faustCompiler } = await import('./faust-node.mjs');
    const R = await import('../src/faust/render.ts');
    const { C, compiler } = await faustCompiler();
    const { createServer } = await import('./vite-server.mjs');
    globalThis.__bsWasm = async () => fs.readFileSync(path.join(pkg, 'bs_wasm_bg.wasm'));
    const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
    after(() => vite.close());
    const W = await vite.ssrLoadModule('/src/engine/wasm.ts');
    return { R, C, compiler, W, m: await W.loadWasmModule() };
  })());
}

/** The audio examples verify-faust checks with its defaults (no `.faust.json` sidecar), as the export test lists them. */
function examples() {
  const dir = path.join(repo, 'examples', 'audio');
  const files = fs.readdirSync(dir).filter(f => f.endsWith('.bsc') && !fs.existsSync(path.join(dir, f.replace(/\.bsc$/, '.faust.json'))));
  files.push('../op-amp-circuits/guitar-overdrive-diode-clipper-in-feedback-loop.bsc');
  return files.sort().map(f => ({ name: path.basename(f, '.bsc'), doc: JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8')) }));
}

/** The program as the Faust tab plays it at `sr` (dk exported at that rate), rendered on the circuit's drive. */
async function renderOne(t, doc, name, sr, withTran) {
  const prog = await t.W.exportFaustProgram(doc, { sr: [sr] });
  const opts = prog.method === 'dk' ? { sr: [sr] } : {};
  const d = t.m.faustDrive(JSON.stringify(doc), JSON.stringify(opts), sr, withTran);
  assert.equal(d.method, prog.method, name);
  const p = await t.C.compileProgram(t.compiler, 'p', prog.text);
  const ins = D.driveInputs(d);
  const r = await t.R.renderOffline(p, sr, ins, ins[0].length, {});
  assert.equal(r.nonFinite, null, `${name}: the render gives a value that is not a number`);
  return { d, program: r.outputs, figures: D.renderFigures(r.outputs, d) };
}

/** The difference the float32 buffers alone make: the program differs from the model by about the float32 epsilon
 *  (6e-8) relative, times the gain from the input to the output's own scale. */
const FLOAT32_TOL = 1e-6;

test('every audio example verify-faust checks renders in the page as its Rust model computes it', { skip, timeout: 600_000 }, async () => {
  const t = await tools();
  const sr = 48000;
  const rows = [];
  for (const { name, doc } of examples()) {
    const { d, figures } = await renderOne(t, doc, name, sr, false);
    for (const [o, out] of d.outputs.entries()) {
      const rel = figures.programVsModel[o];
      rows.push(`${name} V(${out}) ${d.method}: ${rel.toExponential(1)}`);
      assert.ok(rel < FLOAT32_TOL, `${name} V(${out}) (${d.method}): the program differs from the Rust model by ${rel}`);
    }
  }
  assert.ok(rows.length >= 40, `only ${rows.length} outputs`);
  console.log(rows.join('\n'));
});

test('with the transient analysis, the program differs from it as the model does (Baxandall, overdrive)', { skip, timeout: 300_000 }, async () => {
  const t = await tools();
  for (const f of ['audio/baxandall-bass-treble-tone-control-op-amp.bsc', 'audio/overdrive-diode-clipping-stage.bsc']) {
    const doc = JSON.parse(fs.readFileSync(path.join(repo, 'examples', f), 'utf8'));
    const { d, figures } = await renderOne(t, doc, f, 48000, true);
    assert.equal(d.noTran, null, `${f}: ${d.noTran}`);
    for (const [o, out] of d.outputs.entries()) {
      const p = figures.programVsTran[o], m = figures.modelVsTran[o];
      assert.ok(m <= D.TRAN_TOL, `${f} V(${out}): the model is ${m} from the transient`);
      assert.ok(Math.abs(p - m) <= Math.max(1e-6, 1e-3 * m), `${f} V(${out}): the program is ${p} from the transient, the model ${m}`);
      assert.equal(d.tran[o].length, d.model[o].length);
      console.log(`${f} V(${out}): against the transient, the program ${p.toExponential(2)}, the model ${m.toExponential(2)}`);
    }
  }
});
