// Hunt HA: every catalog type and variant, placed at every turn and mirror, then turned / mirrored by the rotate and mirror
// ops: the pins follow the symbol's orientation, four turns and two mirrors are the identity, a counter-clockwise turn undoes a turn.
// Run: node --test ui/tests/ha-orient.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const D = await vite.ssrLoadModule('/src/editor/docops.ts');
const Cat = await vite.ssrLoadModule('/src/editor/symbols/catalog.ts');

const empty = () => D.normalizeDoc({ bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [] });
const cases = [];
for (const [type, info] of Object.entries(Cat.CATALOG)) {
  const vs = info.variants?.length ? info.variants.map(v => v.id) : [undefined];
  for (const v of vs) cases.push([type, v]);
}
const key = p => JSON.stringify([p.pins, p.rot ?? 0, !!p.mirror]);

test('catalog is not empty', () => assert.ok(cases.length > 100, 'cases ' + cases.length));

test('every type and variant: placed at every turn and mirror has grid pins and the same pin count', () => {
  const bad = [];
  for (const [type, v] of cases) {
    const n0 = Cat.placePins(type, v, [0, 0]).length;
    for (const m of [false, true]) for (let r = 0; r < 4; r++) {
      const pins = Cat.placePins(type, v, [10, 10], { r, m });
      if (pins.length !== n0) bad.push(`${type}/${v} r${r}m${m}: ${pins.length} pins vs ${n0}`);
      if (!pins.every(q => Number.isInteger(q[0]) && Number.isInteger(q[1]))) bad.push(`${type}/${v} r${r}m${m}: off grid`);
      if (Object.is(pins.flat().find(x => Object.is(x, -0)), -0)) bad.push(`${type}/${v} r${r}m${m}: -0 coordinate`);
    }
  }
  assert.deepEqual(bad, []);
});

test('every type and variant: pins at distinct points (no two pins of one symbol on one grid point)', () => {
  const bad = [];
  for (const [type, v] of cases) {
    const pins = Cat.placePins(type, v, [0, 0]);
    const s = new Set(pins.map(q => q.join()));
    if (s.size !== pins.length && pins.length > 1) bad.push(`${type}/${v}`);
  }
  assert.deepEqual(bad, []);
});

test('rotate op: four turns and a turn plus its reverse are the identity, mirror twice too; a turn equals placing turned', () => {
  const bad = [];
  for (const [type, v] of cases) {
    for (const m of [false, true]) for (let r = 0; r < 4; r++) {
      let d = empty();
      try { d = D.applyOp(d, { op: 'add', part: { id: 'X1', type, variant: v, at: [20, 20], rot: r, mirror: m }, splice: false }).doc; } catch (e) { bad.push(`${type}/${v} add r${r}m${m}: ${e.message}`); continue; }
      const k0 = key(d.parts[0]);
      let e = d;
      try {
        for (let k = 0; k < 4; k++) e = D.applyOp(e, { op: 'rotate', ids: ['X1'], dir: 1 }).doc;
        if (key(e.parts[0]) !== k0) bad.push(`${type}/${v} r${r}m${m}: four cw turns changed it ${k0} -> ${key(e.parts[0])}`);
        let f = D.applyOp(d, { op: 'rotate', ids: ['X1'], dir: 1 }).doc;
        f = D.applyOp(f, { op: 'rotate', ids: ['X1'], dir: -1 }).doc;
        if (key(f.parts[0]) !== k0) bad.push(`${type}/${v} r${r}m${m}: cw then ccw changed it`);
        let g = D.applyOp(d, { op: 'mirror', ids: ['X1'] }).doc;
        g = D.applyOp(g, { op: 'mirror', ids: ['X1'] }).doc;
        if (key(g.parts[0]) !== k0) bad.push(`${type}/${v} r${r}m${m}: two mirrors changed it`);
        // the turned part has the pins of the part placed one turn on (compared up to translation and symbol centre)
        const t = D.applyOp(d, { op: 'rotate', ids: ['X1'], dir: 1 }).doc.parts[0];
        const o = Cat.partOrient ? null : null;
        const fit = D.partOrient(t);
        if (!fit && t.pins.length > 1 && !Cat.CATALOG[type].twoPin && !(d.parts[0].symbol)) bad.push(`${type}/${v} r${r}m${m}: turned part has no orientation fit`);
        else if (fit) {
          const want = { r: (r + 1) & 3, m };
          // r counts turns of the placed orientation; a mirror before the turn
          if (t.pins.length > 1 && (fit.o.r !== want.r || fit.o.m !== want.m)) {
            // some symmetric parts fit more than one orientation, fitOrient returns the first: accept when pins coincide
            const alt = Cat.placePins(type, v, fit.off, want, t.p);
            const same = alt.every((q, i) => q[0] === t.pins[i][0] && q[1] === t.pins[i][1]);
            const alt2 = Cat.placePins(type, v, [0, 0], want, t.p); const dx = t.pins[0][0] - alt2[0][0], dy = t.pins[0][1] - alt2[0][1];
            const same2 = alt2.every((q, i) => q[0] + dx === t.pins[i][0] && q[1] + dy === t.pins[i][1]);
            if (!same && !same2) bad.push(`${type}/${v} r${r}m${m}: turned pins differ from placing turned`);
          }
        }
      } catch (err) { bad.push(`${type}/${v} r${r}m${m}: ${err.message}`); }
    }
  }
  assert.deepEqual(bad.slice(0, 40), []);
});
