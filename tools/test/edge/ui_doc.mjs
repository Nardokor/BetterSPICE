// The UI's document code (normalizeDoc, applyOp) as the edge suites use it, loaded through vite SSR like ui/tests/h1-fuzz.test.mjs.
//   node tools/test/edge/ui_doc.mjs verdict <file.bsc>... | --list <file>   one JSON line per file: does normalizeDoc accept it
//   node tools/test/edge/ui_doc.mjs fuzz [--n 2000] [--seed 1]   FZ6: mutated example documents through normalizeDoc and applyOp
// Run with cwd = ui/ (the vite root). FZ6 oracle: a document is accepted or refused with an Error whose message is written by
// the code (not a TypeError / RangeError from reading a missing field), and an accepted one survives applyOp without a throw
// other than such an Error.
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from '../../../ui/tests/vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '..', '..', '..', 'ui');
const vite = await createServer({ root: uiRoot, appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const { applyOp, normalizeDoc, elementIds } = await vite.ssrLoadModule('/src/editor/docops.ts');
const [mode, ...rest] = process.argv.slice(2);
const arg = (n, d) => { const i = rest.indexOf(n); return i >= 0 ? rest[i + 1] : d; };
let code = 0;

if (mode === 'verdict') {
  // `--list <file>`: the paths one per line (a command line is too short for 2,000 of them)
  const files = rest[0] === '--list' ? fs.readFileSync(rest[1], 'utf8').split(/\r?\n/).filter(Boolean) : rest;
  for (const f of files) {
    let ok = true, error = '';
    try { normalizeDoc(JSON.parse(fs.readFileSync(f, 'utf8'))); } catch (e) { ok = false; error = String(e.message).slice(0, 200); }
    console.log(JSON.stringify({ file: f, ok, error }));
  }
} else if (mode === 'fuzz') {
  const n = Number(arg('--n', '2000'));
  let seed = Number(arg('--seed', '1')) >>> 0 || 1;
  const rnd = () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 2 ** 32; };
  const pick = a => a[Math.floor(rnd() * a.length)];
  const ex = path.join(uiRoot, '..', 'examples');
  const walk = d => fs.readdirSync(d, { withFileTypes: true }).flatMap(e => e.isDirectory() ? walk(path.join(d, e.name)) : e.name.endsWith('.bsc') ? [path.join(d, e.name)] : []);
  const files = walk(ex).sort();
  const junk = [null, undefined, 0, -1, 1e300, NaN, 'x', '', true, [], {}, [[]], { a: 1 }, '1e999', 3.5, [1, 2], 'null'];
  // a documented Error is one the code threw on purpose: its message is a sentence, not the engine's own "Cannot read properties"
  const engineError = e => !(e instanceof Error) || e instanceof TypeError || e instanceof RangeError || e instanceof ReferenceError || /Cannot read|Cannot set|Cannot destructure|of undefined|of null|is not a function|is not iterable|not iterable|Maximum call stack/.test(e.message);
  const mutate = doc => {
    const d = JSON.parse(JSON.stringify(doc));
    const k = 1 + Math.floor(rnd() * 3);
    for (let m = 0; m < k; m++) {
      const kind = Math.floor(rnd() * 8);
      const keys = Object.keys(d);
      const P = Array.isArray(d.parts) ? d.parts.filter(x => x && typeof x === 'object') : [];
      const W = Array.isArray(d.wires) ? d.wires : [];
      if (kind === 0) d[pick(keys)] = pick(junk);
      else if (kind === 1 && P.length) P[Math.floor(rnd() * P.length)][pick(['id', 'type', 'pins', 'p', 'rot', 'variant'])] = pick(junk);
      else if (kind === 2 && P.length) P[Math.floor(rnd() * P.length)].pins = pick([[[1.5, 2]], [[1e300, 0]], [['a', 'b']], [[0]], [null]]);
      else if (kind === 3 && W.length) W[Math.floor(rnd() * W.length)] = pick([[1, 2, 3], [0, 0, 'x', 1], null, [0, 0, 0, 0], [NaN, 0, 1, 1]]);
      else if (kind === 4) d.labels = pick([[{ name: 5, at: [0, 0] }], [{ name: 'a' }], [null], 'x', [{ name: 'a', at: [1.5, 1] }]]);
      else if (kind === 5 && Array.isArray(d.parts) && d.parts.length) d.parts.splice(Math.floor(rnd() * d.parts.length), 1);
      else if (kind === 6 && P.length) { const p = P[Math.floor(rnd() * P.length)]; d.parts.push({ ...p }); }
      else if (kind === 7) delete d[pick(keys)];
    }
    return d;
  };
  const bad = []; let accepted = 0, refused = 0;
  for (let i = 0; i < n; i++) {
    const file = pick(files);
    let doc; try { doc = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { continue; }
    const m = mutate(doc);
    let nd = null;
    try { nd = normalizeDoc(m); accepted++; } catch (e) {
      refused++;
      if (engineError(e)) bad.push({ i, file: path.relative(ex, file), stage: 'normalizeDoc', error: String(e.message).slice(0, 120) });
      continue;
    }
    try {
      const ids = elementIds(nd);
      for (const op of [{ op: 'move', ids, dx: 2, dy: 1 }, { op: 'rotate', ids, dir: 1 }, { op: 'mirror', ids }, { op: 'del', ids: ids.slice(0, 3) }]) applyOp(nd, op);
    } catch (e) {
      if (engineError(e)) bad.push({ i, file: path.relative(ex, file), stage: 'applyOp', error: String(e.message).slice(0, 120) });
    }
  }
  console.log(JSON.stringify({ n, accepted, refused, bad: bad.length, first: bad.slice(0, 8) }));
  if (bad.length) code = 1;
} else {
  console.error('usage: ui_doc.mjs verdict <files> | fuzz [--n N] [--seed S]');
  code = 2;
}
await vite.close();
process.exit(code);
