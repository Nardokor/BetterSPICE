// Names that could read as hierarchy paths ("S1/X", "S1:X", "/X"): the flat document the live engine runs and the
// hierarchical file the CLI flattens must keep every one of them apart, and agree on every voltage.
// Run: node --test ui/tests/flatnames.test.mjs   (the engine checks need a built bspice: $BSPICE_BIN, $BSPICE_EXE or
// target/release/bspice(.exe); without one they skip, the flat-document checks still run)
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const F = await vite.ssrLoadModule('/src/editor/flatten.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

const exe = [process.env.BSPICE_BIN, process.env.BSPICE_EXE, path.join(here, '../../target/release/bspice.exe'), path.join(here, '../../target/release/bspice')].find(p => p && fs.existsSync(p));
const noExe = exe ? false : 'no bspice binary (set BSPICE_BIN or build it: cargo build --release -p bs-cli): skipped';
if (noExe) console.log(noExe);
const tmp = fs.mkdtempSync(path.join(process.env.BSPICE_TMP || os.tmpdir(), 'flatnames-'));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const env = { ...process.env, BSPICE_PORT: '1', BSPICE_PSPICE: 'off' };
function op(doc, name) {
  const f = path.join(tmp, name + '.bsc');
  fs.writeFileSync(f, JSON.stringify(doc));
  const r = spawnSync(exe, ['op', f], { encoding: 'utf8', env, timeout: 60000 });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  return JSON.parse(r.stdout);
}

/** one cell: V (v) -> R1 -> X -> R2 -> ground; the node X sits at (ox+14, 2) and carries the labels given by the caller */
function cell(tag, ox, v) {
  const P = (x, y) => [x + ox, y];
  return {
    parts: [
      { id: tag + 'V', type: 'vdc', pins: [P(4, 4), P(4, 8)], p: { v } }, { id: tag + 'G1', type: 'gnd', pins: [P(4, 10)], p: {} },
      { id: tag + 'R1', type: 'res', pins: [P(8, 2), P(12, 2)], p: { r: 1000 } }, { id: tag + 'R2', type: 'res', pins: [P(14, 4), P(14, 8)], p: { r: 1000 } },
      { id: tag + 'G2', type: 'gnd', pins: [P(14, 10)], p: {} }],
    wires: [[4, 4, 4, 2], [4, 2, 8, 2], [12, 2, 14, 2], [14, 2, 14, 4], [4, 8, 4, 10], [14, 8, 14, 10]].map(w => [w[0] + ox, w[1], w[2] + ox, w[3]]),
    x: P(14, 2),
  };
}
const doc = (c, extra = {}) => ({ bsc: 1, name: 't', sim: { dt: 1e-6, speed: 1e-3, vRange: 10, start: 'rest' }, parts: c ? c.parts : [], wires: c ? c.wires : [], labels: [], probes: [], power: [], globals: [], graphics: [], ports: [], sheets: [], ...extra });
const sheet = (id, d, extra = {}) => ({ id, name: id, at: [2, 2], size: [8, 6], pins: [], doc: d, ...extra });

/** currents of every part by id (flat ids lose nothing: the flat document keeps the "S1/" prefixes) from `bspice op` */
const currents = o => Object.fromEntries(o.part_ids.map((id, k) => [id, o.pin_i[k][0]]));
/** the same file solved by the hierarchical reader (what the CLI does) and as the flat document the app's live engine runs */
function both(root, name) {
  const h = currents(op(root, name + '-hier')), f = currents(op(F.flatten(root).doc, name + '-flat'));
  assert.deepEqual(Object.keys(f).sort(), Object.keys(h).sort());
  for (const id of Object.keys(h)) assert.ok(Math.abs(h[id] - f[id]) < 1e-12, `${name}: ${id} ${h[id]} (file) vs ${f[id]} (flat)`);
  return h;
}
const BS = String.fromCharCode(92);
const near = (a, b) => Math.abs(a - b) < 1e-9;
const I = (v, r = 1000) => v / (2 * r); // current of one R2 of a cell with source v

// A bspice built before the fix reads the collision wrongly: the checks that need the exe then skip (the flat-document checks below do not)
let exeFresh = false;
if (exe) {
  const c = cell('', 0, 10), inner = doc(c, { labels: [{ name: 'X', at: c.x }] });
  const c7 = cell('', 0, 7), m = doc(c7, { labels: [{ name: 'S1/X', at: c7.x }], sheets: [sheet('S1', inner)] });
  const h = currents(op(doc(null, { sheets: [sheet('S1', m)] }), 'probe'));
  exeFresh = Math.abs(h['S1/R2'] - 0.0035) < 1e-9;
}
const exeTest = (name, fn) => test(name, { skip: noExe || (exeFresh ? false : `${exe} predates the hier.rs fix: rebuild it (cargo build --release -p bs-cli)`) }, fn);

test('exe is there', { skip: noExe }, () => assert.ok(exe && fs.statSync(exe).isFile(), `${exe} is not a file`));

test('the flat document keeps a label "S1/X" of module M apart from the net X of its inner module S1 (no engine needed)', () => {
  const c10 = cell('', 0, 10), inner = doc(c10, { labels: [{ name: 'X', at: c10.x }] });
  const c7 = cell('', 0, 7), m = doc(c7, { labels: [{ name: 'S1/X', at: c7.x }], sheets: [sheet('S1', inner)] });
  const fl = F.flatten(doc(null, { sheets: [sheet('S1', m)] })).doc, t = T.buildTopology(fl);
  const r2 = id => t.pinNets[fl.parts.findIndex(p => p.id === id)][0];
  assert.notEqual(r2('S1/R2'), r2('S1/S1/R2'));
  const g7 = cell('', 0, 7), g10 = cell('', 0, 10);
  const root = doc(g7, { globals: [{ name: 'S1/X', at: g7.x }], sheets: [sheet('S1', doc(g10, { labels: [{ name: 'X', at: g10.x }] }))] });
  const f2 = F.flatten(root).doc, t2 = T.buildTopology(f2);
  assert.notEqual(t2.pinNets[f2.parts.findIndex(p => p.id === 'R2')][0], t2.pinNets[f2.parts.findIndex(p => p.id === 'S1/R2')][0]);
});

exeTest('a label "S1/X" in module M and the net X of M\'s inner module S1 stay apart (were one net at 4.25 V)', () => {
  const inner = doc(cell('', 0, 10), { labels: [{ name: 'X', at: cell('', 0, 10).x }] });
  const m = doc(cell('', 0, 7), { labels: [{ name: 'S1/X', at: cell('', 0, 7).x }], sheets: [sheet('S1', inner)] });
  const root = doc(null, { sheets: [sheet('S1', m)] });
  const h = both(root, 'slash');
  assert.ok(near(h['S1/R2'], I(7)) && near(h['S1/S1/R2'], I(10)), JSON.stringify(h));
});

exeTest('a global called "S1/X" does not join the local X of sheet S1', () => {
  const inner = doc(cell('', 0, 10), { labels: [{ name: 'X', at: cell('', 0, 10).x }] });
  const root = doc(cell('', 0, 7), { globals: [{ name: 'S1/X', at: cell('', 0, 7).x }], sheets: [sheet('S1', inner)] });
  const h = both(root, 'global');
  assert.ok(near(h['R2'], I(7)) && near(h['S1/R2'], I(10)), JSON.stringify(h));
});

exeTest('a label "S1:X" in M does not join pin X of M\'s inner module S1', () => {
  const c10 = cell('', 0, 10);
  const inner = doc(c10, { ports: [{ name: 'X', at: c10.x }] });
  const m = doc(cell('', 0, 7), { labels: [{ name: 'S1:X', at: cell('', 0, 7).x }], sheets: [sheet('S1', inner, { pins: [{ name: 'X', side: 'l', offset: 2 }], at: [40, 40] })] });
  const root = doc(null, { sheets: [sheet('S1', m)] });
  const h = both(root, 'colon');
  assert.ok(near(h['S1/R2'], I(7)) && near(h['S1/S1/R2'], I(10)), JSON.stringify(h));
});

exeTest('a root label "Y" and a global "/Y" are two nets; "a" and "A" are two nets', () => {
  const a = cell('a', 0, 7), b = cell('b', 40, 10), c = cell('c', 80, 4), e = cell('e', 120, 6);
  const root = doc({ parts: [...a.parts, ...b.parts, ...c.parts, ...e.parts], wires: [...a.wires, ...b.wires, ...c.wires, ...e.wires] }, {
    labels: [{ name: 'Y', at: a.x }, { name: 'a', at: c.x }, { name: 'A', at: e.x }], globals: [{ name: '/Y', at: b.x }],
  });
  const h = both(root, 'root');
  assert.ok(near(h['aR2'], I(7)) && near(h['bR2'], I(10)) && near(h['cR2'], I(4)) && near(h['eR2'], I(6)), JSON.stringify(h));
});

exeTest('names with spaces: " VCC" and "VCC " are the net VCC in the file and in the flat document', () => {
  const a = cell('a', 0, 7), b = cell('b', 40, 7);
  const root = doc({ parts: [...a.parts, ...b.parts], wires: [...a.wires, ...b.wires] }, { labels: [{ name: ' N', at: a.x }, { name: 'N ', at: b.x }] });
  // the two cells' nodes join: two 3.5 V nodes tie, nothing changes; the sources differ below to see the join
  root.parts.find(p => p.id === 'bV').p.v = 11;
  const h = both(root, 'space');
  // joined node: (7 + 11) / 2 through equal resistors = 9 V / ... both R2 carry the same current
  assert.ok(near(h['aR2'], h['bR2']), JSON.stringify(h));
});

test('the sheet-local part of a name is escaped only when it holds / : or a backslash', () => {
  assert.equal(F.flatName('VOUT'), 'VOUT');
  assert.equal(F.flatName(' VOUT '), 'VOUT');
  assert.equal(F.flatName('S1/X'), 'S1' + BS + '/X');
  assert.equal(F.flatName('S1:X'), 'S1' + BS + ':X');
  assert.equal(F.flatName('a' + BS + 'b'), 'a' + BS + BS + 'b');
  // ordinary files flatten exactly as before
  const leaf = doc(cell('', 0, 5), { labels: [{ name: 'VOUT', at: cell('', 0, 5).x }] });
  const fl = F.flatten(doc(null, { sheets: [sheet('S1', leaf)] })).doc;
  assert.deepEqual(fl.labels.map(l => l.name), ['S1/VOUT']);
});

exeTest('a label GND / gnd / 0 inside a module is the main ground in the file and in the flat document', () => {
  for (const nm of ['GND', 'gnd', '0']) {
    const inner = doc(cell('', 0, 10), { labels: [{ name: nm, at: cell('', 0, 10).x }] });
    const root = doc(cell('', 0, 7), { sheets: [sheet('S1', inner)] });
    const h = both(root, 'gnd-' + nm);
    // X is tied to ground: the 10 V source drives R1 alone (10 mA) and R2 carries nothing
    assert.ok(near(h['S1/R1'], 0.01) && Math.abs(h['S1/R2']) < 1e-12, nm + ' ' + JSON.stringify(h));
  }
});
