// Custom probe names and probe colours that carry over to every view (engine/probeName.ts, panels/analysis/probeColours.ts,
// the probe op of editor/docops.ts). Run: node --test ui/tests/probe-names.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const N = await vite.ssrLoadModule('/src/engine/probeName.ts');
const PC = await vite.ssrLoadModule('/src/panels/analysis/probeColours.ts');
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
await vite.ssrLoadModule('/src/editor/geometry.ts');

const rc = (probes = []) => D.normalizeDoc({ bsc: 1, name: 'rc', sim: {}, parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [8, 0]], p: { r: 1000 } },
  { id: 'C1', type: 'cap', pins: [[8, 0], [8, 4]], p: { c: 1e-6 } },
  { id: 'G1', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 8, 4]], labels: [{ name: 'OUT', at: [8, 0] }], probes });
const apply = (d, ops) => { for (const op of [ops].flat()) d = D.applyOp(d, op).doc; return d; };
const v = (label, at, extra = {}) => ({ label, kind: 'v', at, ...extra });

test('the shown name: the user\'s own, else the automatic one; blank is no name', () => {
  assert.equal(N.probeName(v('V OUT', [8, 0])), 'V OUT');
  assert.equal(N.probeName(v('V OUT', [8, 0], { name: 'Output ripple' })), 'Output ripple');
  assert.equal(N.probeName(v('V OUT', [8, 0], { name: '  ' })), 'V OUT');
  assert.equal(N.customName(v('V OUT', [8, 0], { name: ' Gate ' })), 'Gate');
});

test('rename, save, reopen, undo: probe.name is one set op, kept in the file, absent = the automatic name', () => {
  const d0 = rc([v('V OUT', [8, 0])]);
  const d1 = apply(d0, N.renameOps(d0.probes, d0.probes[0], 'Output ripple'));
  assert.equal(d1.probes[0].name, 'Output ripple');
  assert.equal(d1.probes[0].label, 'V OUT', 'the automatic name (the id) stays');
  // save and reopen
  const back = D.normalizeDoc(JSON.parse(JSON.stringify(d1)));
  assert.equal(N.probeName(back.probes[0]), 'Output ripple');
  // undo is the document before the op: unchanged
  assert.equal(d0.probes[0].name, undefined);
  // the automatic name or an empty one takes the name off, and the file has no "name" key again (old files unchanged)
  for (const off of ['', 'V OUT']) {
    const d2 = apply(d1, N.renameOps(d1.probes, d1.probes[0], off));
    assert.equal(JSON.stringify(d2.probes[0]).includes('"name"'), false, off);
  }
  // renaming to the same name changes nothing
  assert.deepEqual(N.renameOps(d1.probes, d1.probes[0], 'Output ripple'), []);
});

test('a voltage and current pair sharing one tag: both members named, V and I kept apart', () => {
  const pr = [{ label: 'V R1', kind: 'v', at: [8, 0], pair: 'p1' }, { label: 'I R1', kind: 'i', part: 'R1', pair: 'p1' }];
  const ops = N.renameOps(pr, pr[0], 'Load');
  assert.deepEqual(ops.map(o => [o.id, o.value]), [['p:V R1', 'V Load'], ['p:I R1', 'I Load']]);
  assert.equal(N.duplicateNames([{ ...pr[0], name: 'V Load' }, { ...pr[1], name: 'I Load' }]).size, 0);
});

test('duplicate names are found and named in the warning', () => {
  const pr = [v('V OUT', [8, 0], { name: 'Ripple' }), v('V IN', [0, 0], { name: 'ripple' }), v('V X', [4, 0])];
  assert.deepEqual([...N.duplicateNames(pr)], ['ripple']);
  assert.match(N.nameClash(pr, pr[2], 'RIPPLE'), /Ripple/);
  assert.match(N.nameClash(pr, pr[2], 'V IN'), /ripple \(V IN\)/, 'another probe\'s automatic name clashes too');
  assert.equal(N.nameClash(pr, pr[2], 'Fresh'), null);
  assert.equal(N.nameClash(pr, pr[2], 'V X'), null, 'its own automatic name is no clash');
});

test('a name finds its probe: own name first, then the automatic one, any case', () => {
  const pr = [v('V OUT', [8, 0], { name: 'Output ripple' }), v('V IN', [0, 0])];
  assert.equal(N.probeByName(pr, 'Output ripple').label, 'V OUT');
  assert.equal(N.probeByName(pr, 'output RIPPLE').label, 'V OUT');
  assert.equal(N.probeByName(pr, 'V OUT').label, 'V OUT');
  assert.equal(N.probeByName(pr, 'v in').label, 'V IN');
  assert.equal(N.probeByName(pr, 'nothing'), undefined);
});

test('export headers and legends read the probe name in every wrapper a view puts around it', () => {
  const pr = [v('V OUT', [8, 0], { name: 'Output ripple' }), v('V IN', [0, 0])];
  assert.equal(N.shownName('V OUT', pr), 'Output ripple');
  assert.equal(N.shownName('|V OUT|', pr), '|Output ripple|');
  assert.equal(N.shownName('∠V OUT', pr), '∠Output ripple');
  assert.equal(N.shownName('V OUT · R1.r = 1000', pr), 'Output ripple · R1.r = 1000');
  assert.equal(N.shownName('ref · V OUT', pr), 'ref · Output ripple');
  assert.equal(N.shownName('V IN', pr), 'V IN');
  assert.equal(N.shownName('V(OUT)', pr), 'V(OUT)', 'an engine name is no probe label');
  assert.equal(N.probeOfTrace('∠V OUT', pr).label, 'V OUT');
  assert.equal(N.probeOfTrace('V OUT · R1.r = 2k', pr).label, 'V OUT');
});

test('engine names read in the scope\'s words: V(PWM) is V PWM, I(R1) is I R1', () => {
  assert.equal(N.wordName('V(PWM)'), 'V PWM');
  assert.equal(N.wordName('I(R1)'), 'I R1');
  assert.equal(N.wordName('|V(OUT)|'), '|V OUT|');
  assert.equal(N.wordName('∠V(OUT)'), '∠V OUT');
  assert.equal(N.wordName('V(C1 pin 2)'), 'V C1 pin 2');
  assert.equal(N.wordName('V(A,B)'), 'V(A,B)', 'a difference stays');
  assert.equal(N.wordName('V OUT'), 'V OUT');
});

test('a new probe gets its colour stored once; adding or removing others never changes it', () => {
  let d = rc();
  d = apply(d, [{ op: 'probe', probe: v('V OUT', [8, 0]) }, { op: 'probe', probe: v('V IN', [0, 0]) }, { op: 'probe', probe: { label: 'I R1', kind: 'i', part: 'R1' } }]);
  assert.deepEqual(d.probes.map(p => p.color), ['var(--tr1)', 'var(--tr2)', 'var(--tr3)']);
  // removing the first: the others keep theirs, and the next probe takes the free colour
  d = apply(d, { op: 'del', ids: ['p:V OUT'] });
  assert.deepEqual(d.probes.map(p => p.color), ['var(--tr2)', 'var(--tr3)']);
  d = apply(d, { op: 'probe', probe: v('V OUT', [8, 0]) });
  assert.equal(d.probes[2].color, 'var(--tr1)', 'the free colour, not the second again');
  // a colour the caller gives stays
  d = apply(d, { op: 'probe', probe: v('V X', [4, 0], { color: 'var(--tr6)' }) });
  assert.equal(d.probes[3].color, 'var(--tr6)');
  // quantity vi makes two probes, each with its own colour
  const e = apply(rc(), { op: 'probe', probe: { label: 'R1', at: [8, 0], part: 'R1', quantity: 'vi' } });
  assert.equal(e.probes.length, 2);
  assert.notEqual(e.probes[0].color, e.probes[1].color);
});

test('an older file without colours: removing a probe writes down the colours the others showed', () => {
  const d0 = rc([v('A', [0, 0]), v('B', [8, 0]), v('C', [4, 0])]);
  const shown = d0.probes.map((p, j) => N.probeColour(p, j));
  const d1 = apply(d0, { op: 'del', ids: ['p:A'] });
  assert.deepEqual(d1.probes.map((p, j) => N.probeColour(p, j)), shown.slice(1));
  // nothing moved: nothing written (the file stays as it was)
  const d2 = apply(d0, { op: 'del', ids: ['p:C'] });
  assert.equal(d2.probes.some(p => 'color' in p), false);
});

// one probe list, every analysis kind: the trace of a probe has the probe's colour (and the plot's name rule its name)
const probes = [v('V PWM', [0, 0]), v('V OUT', [8, 0], { name: 'Output ripple' }), { label: 'I R1', kind: 'i', part: 'R1' }, v('V R3', [4, 0], { color: 'var(--tr6)' })];
const scopeColours = probes.map((p, j) => N.probeColour(p, j));
const wave = names => names.map(name => ({ name, unit: 'V', values: [0, 1] }));
const kinds = {
  tran: { kind: 'tran', waves: { t: [0, 1], series: wave(['I R1', 'V R3', 'V PWM', 'V OUT']) }, elapsedMs: 0 },
  dc: { kind: 'dc', waves: { t: [0, 1], series: wave(['V OUT', 'I R1', 'V PWM', 'V R3']) }, elapsedMs: 0 },
  fft: { kind: 'fft', waves: { t: [0, 1], series: wave(['|V OUT|']) }, elapsedMs: 0 },
  ac: { kind: 'ac', bode: { f: [1, 2], series: ['V R3', 'I R1', 'V OUT', 'V PWM'].map(name => ({ name, magDb: [0, 0], phaseDeg: [0, 0] })) }, elapsedMs: 0 },
};
for (const [k, r] of Object.entries(kinds)) {
  test(`${k}: every probe's trace has its probe's colour, whatever the result order`, () => {
    const out = PC.probeColoured(r, probes);
    for (const s of (out.waves ?? out.bode).series) {
      const p = N.probeOfTrace(s.name, probes);
      assert.equal(s.color, scopeColours[probes.indexOf(p)], s.name);
      assert.equal(s.shade, undefined);
    }
    // names: the legend shows the probe's own name
    for (const s of (out.waves ?? out.bode).series) if (N.probeOfTrace(s.name, probes).label === 'V OUT') assert.match(N.shownName(s.name, probes), /Output ripple/);
  });
}
test('parameter step: every value of a probe in the probe\'s colour, later values a shade of it', () => {
  const r = { kind: 'step', waves: { t: [0, 1], series: wave(['V OUT · R1.r = 1k', 'I R1 · R1.r = 1k', 'V OUT · R1.r = 2k', 'I R1 · R1.r = 2k', 'V OUT · R1.r = 3k']) }, elapsedMs: 0 };
  const s = PC.probeColoured(r, probes).waves.series;
  assert.deepEqual(s.map(x => x.color), [scopeColours[1], scopeColours[2], scopeColours[1], scopeColours[2], scopeColours[1]]);
  assert.deepEqual(s.map(x => x.shade ?? 0), [0, 0, 0.3, 0.6, 0.6]);
});
test('a colour changed after the run shows at once (force), extra traces keep theirs, op is left alone', () => {
  const r = { kind: 'tran', waves: { t: [0, 1], series: [{ name: 'V OUT', unit: 'V', values: [0, 1], color: 'var(--tr1)' }, { name: 'V(N@3,3)', unit: 'V', values: [0, 1] }] }, elapsedMs: 0 };
  assert.equal(PC.probeColoured(r, probes).waves.series[0].color, 'var(--tr1)', 'without force a given colour stays');
  const f = PC.probeColoured(r, probes, true).waves.series;
  assert.equal(f[0].color, scopeColours[1]);
  assert.equal(f[1].color, undefined, 'a signal that is no probe keeps the view\'s order colour');
  const op = { kind: 'op', op: { rows: [] }, elapsedMs: 0 };
  assert.equal(PC.probeColoured(op, probes), op);
});
