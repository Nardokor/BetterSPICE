// Hunt H1: turn / mirror / move of a whole document keeps what is connected to what, and the inverse puts it back.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { applyOp, normalizeDoc, elementIds } = await vite.ssrLoadModule('/src/editor/docops.ts');
const ex = path.join(here, '..', '..', 'examples');
const walk = d => fs.readdirSync(d, { withFileTypes: true }).flatMap(e => e.isDirectory() ? walk(path.join(d, e.name)) : e.name.endsWith('.bsc') ? [path.join(d, e.name)] : []);
const files = walk(ex);
function parts(d) {
  const par = new Map(); const f = k => { if (!par.has(k)) par.set(k, k); while (par.get(k) !== k) { par.set(k, par.get(par.get(k))); k = par.get(k); } return k; };
  const u = (a, b) => par.set(f(a), f(b));
  const key = p => p[0] + ',' + p[1];
  for (const w of d.wires) u(key([w[0], w[1]]), key([w[2], w[3]]));
  const pts = new Set(); d.parts.forEach(p => (p.pins || []).forEach(q => pts.add(key(q))));
  for (const l of d.labels) pts.add(key(l.at));
  for (const l of d.power || []) pts.add(key(l.at));
  d.parts.forEach(p => { if (p.type === 'gnd') pts.add(key(p.pins[0])); });
  for (const k of pts) { const [x, y] = k.split(',').map(Number);
    for (const w of d.wires) { const [a,b,c,e]=w; if (a===c&&x===a&&y>=Math.min(b,e)&&y<=Math.max(b,e)) u(k,key([a,b])); else if (b===e&&y===b&&x>=Math.min(a,c)&&x<=Math.max(a,c)) u(k,key([a,b])); } }
  const byName = new Map(); const named = [...d.labels.map(l => ({ name: l.name, at: l.at })), ...(d.power || []).map(l => ({ name: l.net, at: l.at })), ...d.parts.filter(p => p.type === 'gnd').map(p => ({ name: '0', at: p.pins[0] }))]; for (const l of named) { if (/^gnd$/i.test(l.name)) l.name = '0'; const k = key(l.at); if (byName.has(l.name)) u(k, byName.get(l.name)); else byName.set(l.name, k); }
  const groups = new Map();
  d.parts.forEach(p => (p.pins || []).forEach((q, i) => { const r = f(key(q)); (groups.get(r) ?? groups.set(r, []).get(r)).push(p.id + '.' + i); }));
  return JSON.stringify([...groups.values()].map(g => g.sort().join('|')).sort());
}
// floor: the loops below make one test per file, so an empty or missing examples folder made no test and passed
test('the examples folder gives the turn, mirror and move tests their circuits', () => {
  assert.ok(files.length >= 500, `${files.length} example circuits found under ${ex}`);
});
for (const file of files) {
  const rel = path.relative(ex, file);
  test(`${rel}: rotate/mirror all keeps connections, inverse restores`, () => {
    let d; try { d = normalizeDoc(JSON.parse(fs.readFileSync(file, 'utf8'))); } catch { return; }
    if (d.sheets?.length) return;
    const c0 = parts(d);
    const ids = elementIds(d);
    for (const op of [{ op: 'rotate', ids, dir: 1 }, { op: 'rotate', ids, dir: -1 }, { op: 'mirror', ids }, { op: 'move', ids, dx: 3, dy: -2 }]) {
      const r = applyOp(d, op).doc;
      assert.equal(parts(r), c0, op.op + ' changed connections');
    }
    const m2 = applyOp(applyOp(d, { op: 'mirror', ids }).doc, { op: 'mirror', ids: elementIds(applyOp(d, { op: 'mirror', ids }).doc) }).doc;
    assert.equal(JSON.stringify(m2.parts.map(p => [p.id, p.pins])), JSON.stringify(d.parts.map(p => [p.id, p.pins])), 'mirror twice');
  });
}

const { landsOnOtherNet, selectionMap } = await vite.ssrLoadModule('/src/editor/docops.ts');
for (const file of files.slice(0, 80)) {
  const rel = path.relative(ex, file);
  test(`${rel}: moving or turning one part keeps its connections`, () => {
    let d; try { d = normalizeDoc(JSON.parse(fs.readFileSync(file, 'utf8'))); } catch { return; }
    if (d.sheets?.length) return;
    const c0 = parts(d);
    const bad = [];
    for (const p of d.parts.slice(0, 12)) {
      for (const op of [{ op: 'move', ids: [p.id], dx: 3, dy: 2 }, { op: 'rotate', ids: [p.id], dir: 1 }, { op: 'mirror', ids: [p.id] }]) {
        let m = null; try { m = selectionMap(d, op); } catch {}
        if (op.op === 'move' ? landsOnOtherNet(d, op.ids, q => [q[0] + 3, q[1] + 2]) : (m && landsOnOtherNet(d, op.ids, m))) continue;
        const r = applyOp(d, op).doc;
        if (parts(r) !== c0) bad.push(p.id + ' ' + op.op);
      }
    }
    assert.deepEqual(bad, []);
  });
}
