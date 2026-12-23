// Netlist-diff guard, editor half (audit item 2.3): rotate, mirror, move and paste on every example, connections compared
// before and after. Companion of netlist_guard.py (which guards the exported ngspice netlists).
//
// Per example and scenario one line goes to tools/netlist-golden/edits.txt: `examples/path | scenario | result`.
// result: `ok` (the op ran and every pin kept its net), `refused` (the op refused with a reason), `NETS CHANGED` (it ran
// and joined or split nets), `error` (it threw something else). A diff against the golden file names the examples.
// Rotate and mirror must never end in NETS CHANGED, golden or not.
//
//   node tools/test/netlist_guard_edits.mjs               check, exit 1 on any difference
//   node tools/test/netlist_guard_edits.mjs --update      rewrite edits.txt
//   node tools/test/netlist_guard_edits.mjs --ui DIR --examples DIR --golden FILE    scratch copies (the proof)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from '../../ui/tests/vite-server.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const arg = (n, d) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : d; };
const update = process.argv.includes('--update');
const uiDir = path.resolve(arg('--ui', path.join(repo, 'ui')));
const exDir = path.resolve(arg('--examples', path.join(repo, 'examples')));
const goldenFile = path.resolve(arg('--golden', path.join(repo, 'tools', 'netlist-golden', 'edits.txt')));
const only = arg('--only', '');

const vite = await createServer({ root: uiDir, appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const T = await vite.ssrLoadModule('/src/engine/topology.ts');

const walk = (d, out = []) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p, out); else if (e.name.endsWith('.bsc')) out.push(p); } return out; };
const files = walk(exDir).map(f => path.relative(exDir, f).split(path.sep).join('/')).sort().filter(f => !only || f.includes(only));

/** nets as sets of (part index, pin): independent of ids, so a paste into an empty sheet compares too */
const nets = d => {
  const t = T.buildTopology(d), g = new Map();
  d.parts.forEach((p, i) => p.pins.forEach((_, j) => { const n = t.pinNets[i][j]; let l = g.get(n); if (!l) g.set(n, l = []); l.push(i + ':' + j); }));
  return [...g.values()].map(l => l.sort().join('|')).sort().join(';');
};
const every = (a, k, r) => a.filter((_, i) => i % k === r);
const half = a => a.slice(0, Math.max(1, a.length >> 1));
const run = (doc, op) => {
  try {
    const r = D.applyOp(doc, op);
    return nets(r.doc) === nets(doc) ? 'ok' : 'NETS CHANGED';
  } catch (e) {
    const m = String(e && e.message || e);
    return /connections|refus|stays upright|Nothing to/i.test(m) ? 'refused' : 'error';
  }
};
const lines = [];
const bad = [];
for (const rel of files) {
  let doc;
  try { doc = D.normalizeDoc(JSON.parse(fs.readFileSync(path.join(exDir, rel), 'utf8'))); } catch { lines.push(`${rel} | load | error`); continue; }
  const all = D.elementIds(doc, false), parts = doc.parts.map(p => p.id);
  const sc = [
    ['rotate-all', { op: 'rotate', ids: all }], ['mirror-all', { op: 'mirror', ids: all }],
    ['rotate-odd', { op: 'rotate', ids: every(all, 2, 1) }], ['mirror-odd', { op: 'mirror', ids: every(all, 2, 1) }],
    ['rotate-half', { op: 'rotate', ids: half(all) }], ['mirror-half', { op: 'mirror', ids: half(all) }],
    ['rotate-parts3', { op: 'rotate', ids: every(parts, 3, 0) }], ['mirror-parts3', { op: 'mirror', ids: every(parts, 3, 1) }],
    ['move-all', { op: 'move', ids: all, dx: 3, dy: 2 }], ['move-half', { op: 'move', ids: half(all), dx: 4, dy: 0 }],
  ];
  for (const [name, op] of sc) {
    if (!op.ids.length) continue;
    const r = run(doc, op);
    lines.push(`${rel} | ${name} | ${r}`);
    if (r === 'NETS CHANGED' && /^(rotate|mirror)/.test(name)) bad.push(`${rel} ${name}`);
  }
  // a module made of half the parts, then everything turned (Ctrl+A, R): the box only moves while the rest turns around it
  try {
    const mod = D.applyOp(doc, { op: 'subcircuit', ids: half(parts) }).doc;
    const mall = D.elementIds(mod, false);
    for (const [name, op] of [['module-rotate-all', { op: 'rotate', ids: mall }], ['module-mirror-all', { op: 'mirror', ids: mall }]]) {
      const r = run(mod, op);
      lines.push(`${rel} | ${name} | ${r}`);
      if (r === 'NETS CHANGED') bad.push(`${rel} ${name}`);
    }
  } catch { lines.push(`${rel} | module | refused`); }
  // paste: the whole circuit copied into an empty sheet keeps every net
  try {
    const src = { parts: doc.parts, wires: doc.wires, labels: doc.labels, power: doc.power, globals: doc.globals, ports: doc.ports, graphics: [], buses: doc.buses, busEntries: doc.busEntries, sheets: [], probes: [] };
    const empty = D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
    const { ops } = D.cloneOps(empty, src, 7, 5);
    let e = empty; for (const o of ops) e = D.applyOp(e, o).doc;
    lines.push(`${rel} | paste-all | ${nets(e) === nets(doc) ? 'ok' : 'NETS CHANGED'}`);
  } catch (e) { lines.push(`${rel} | paste-all | error`); }
}
await vite.close();

const out = lines.join('\n') + '\n';
if (update) {
  fs.mkdirSync(path.dirname(goldenFile), { recursive: true });
  fs.writeFileSync(goldenFile, out);
  console.log(`edit guard: wrote ${lines.length} lines, ${files.length} circuits`);
  process.exit(0);
}
const gold = fs.existsSync(goldenFile) ? fs.readFileSync(goldenFile, 'utf8').replace(/\r\n/g, '\n') : '';
const g = new Map(gold.split('\n').filter(Boolean).map(l => [l.split(' | ').slice(0, 2).join(' | '), l]));
const n = new Map(lines.map(l => [l.split(' | ').slice(0, 2).join(' | '), l]));
const diffs = [];
for (const [k, l] of n) { if (!g.has(k)) diffs.push('NEW     ' + l); else if (g.get(k) !== l) diffs.push(`CHANGED ${l}   (golden: ${g.get(k).split(' | ')[2]})`); }
if (!only) for (const [k, l] of g) if (!n.has(k)) diffs.push('GONE    ' + l);
const names = new Set(diffs.map(d => d.split(' | ')[0].replace(/^\S+\s+/, '')));
for (const d of diffs.slice(0, 200)) console.log(d);
if (diffs.length > 200) console.log(`... ${diffs.length - 200} more`);
for (const b of bad) console.log('NETS CHANGED by a turn or flip: ' + b);
console.log(`edit guard: ${files.length} circuits, ${lines.length} checks, ${diffs.length} differ from the golden file (${names.size} circuits), ${bad.length} turns or flips changed nets`);
if (diffs.length) console.log('Update with: node tools/test/netlist_guard_edits.mjs --update   (commit edits.txt with the change)');
process.exit(diffs.length || bad.length ? 1 : 0);
