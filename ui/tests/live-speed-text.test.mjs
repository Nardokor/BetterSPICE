// R5: the live view says how fast it really runs: circuit time per real second and the multiple of the timebase, from
// one source (ui/src/shell/liveSpeed.ts). The banner over the schematic, the timebase note (toolbar) and its tooltip, and
// the status bar's step all show that one formatter's output.
//
// Item 3.7: the old test also read Timebase.tsx, LiveQualityBanner.tsx and StatusBar.tsx as text and checked for
// `runSpeedLong(s.rate, s.sp)` / `statusStep(` / no `eng(s.rate` - a rename or a moved call would fail it while the
// rendered text was still right. Here the real components are rendered from the real signals and the text they produce
// is compared with the formatter's own output: same state, same words.
// Run: node --test ui/tests/live-speed-text.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

// the browser stand-in the shell modules read at import (no DOM library is installed here)
const noop = () => {};
const stub = () => new Proxy(function () {}, { get: (t, k) => (k === Symbol.toPrimitive ? () => '' : k === 'style' ? {} : stub()), apply: () => stub(), set: () => true });
if (!globalThis.window) {
  globalThis.window = globalThis;
  Object.assign(globalThis, { addEventListener: noop, removeEventListener: noop, document: stub(), localStorage: { getItem: () => null, setItem: noop, removeItem: noop }, sessionStorage: { getItem: () => null, setItem: noop }, matchMedia: () => ({ matches: false, addEventListener: noop }), requestAnimationFrame: noop,
    location: { hostname: 'example.com', search: '', href: 'http://example.com/', hash: '', pathname: '/', origin: 'http://example.com', protocol: 'http:' }, performance });
}
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); setTimeout(() => process.exit(), 500).unref(); });
const load = f => vite.ssrLoadModule(f);

const L = await load('/src/shell/liveSpeed.ts');
const sim = await load('/src/state/sim.ts');
const adapters = await load('/src/shell/adapters.ts');
const TB = await load('/src/shell/Timebase.tsx');
const Banner = await load('/src/shell/LiveQualityBanner.tsx');
const SB = await load('/src/shell/StatusBar.tsx');
const commands = await load('/src/shell/commands.ts');
const core = await load('/src/shell/coreCommands.ts');
core.registerCoreCommands();

const ms = 1e-3, us = 1e-6;
// eng() writes thin spaces: compare words, not the exact space characters
const plain = t => String(t).replace(/[\u2060\u202f\u00a0\u2009\s]+/g, ' ');
// every string and every title in a rendered vnode tree (function components are called by the caller where needed)
const collect = vnode => {
  const out = { text: [], title: [] };
  const walk = v => {
    if (v == null || typeof v === 'boolean') return;
    if (typeof v === 'string' || typeof v === 'number') { out.text.push(String(v)); return; }
    if (Array.isArray(v)) { v.forEach(walk); return; }
    if (typeof v === 'object' && v.props) {
      if (typeof v.props.title === 'string') out.title.push(v.props.title);
      walk(v.props.children);
    }
  };
  walk(vnode);
  return out;
};
const findFn = (vnode, name) => {
  if (vnode == null || typeof vnode === 'boolean') return null;
  if (Array.isArray(vnode)) { for (const v of vnode) { const r = findFn(v, name); if (r) return r; } return null; }
  if (typeof vnode === 'object' && vnode.props) {
    if (typeof vnode.type === 'function' && vnode.type.name === name) return vnode;
    return findFn(vnode.props.children, name);
  }
  return null;
};
const findByTitle = (vnode, prefix) => {
  if (vnode == null || typeof vnode === 'boolean') return null;
  if (Array.isArray(vnode)) { for (const v of vnode) { const r = findByTitle(v, prefix); if (r) return r; } return null; }
  if (typeof vnode === 'object' && vnode.props) {
    if (typeof vnode.props.title === 'string' && vnode.props.title.startsWith(prefix)) return vnode;
    return findByTitle(vnode.props.children, prefix);
  }
  return null;
};
/** Put the live view in a state: the measured rate, the timebase, the quality and the step facts. */
const live = ({ rate = 0, sp = ms, q = 'exact', dt = 20e-6, base = 0, mean = 0, running = true, held = { list: [], above: 0 } } = {}) => {
  sim.running.value = running;
  sim.liveQuality.value = q;
  sim.dt.value = dt;
  sim.dtBase.value = base;
  sim.liveRate.value = rate;
  sim.liveMeanDt.value = mean;
  sim.liveSimplified.value = held;
  adapters.speed.value = sp;
};
const has = (list, want) => list.some(x => plain(x) === plain(want));

test('the speed text is the measured rate over the timebase', () => {
  assert.equal(L.speedRatio(162 * us, ms), '0.16×');
  assert.equal(L.speedRatio(500 * us, ms), '0.5×');
  assert.equal(L.speedRatio(ms, ms), '1×');
  assert.equal(L.speedRatio(4.2 * us, ms), '0.0042×');
  assert.equal(L.speedRatio(799 * us, ms), '0.79×', 'behind never rounds up to a better figure');
  assert.equal(plain(L.runSpeedShort(162 * us, ms)), '0.16× speed');
  assert.match(plain(L.runSpeedLong(162 * us, ms)), /^162 µs of circuit time per real second, 0\.16× the 1 ms\/s timebase$/);
});

test('the timebase note, its tooltip and the banner show the one formatter for a view that is behind', () => {
  const rate = 162 * us, sp = ms;
  live({ rate, sp });
  const note = findFn(TB.Timebase(), 'TimebaseNote');
  assert.ok(note, 'the timebase toolbar still renders its note');
  const n = collect(note.type(note.props));
  assert.ok(has(n.text, L.runSpeedShort(rate, sp)), `the toolbar note: ${JSON.stringify(n.text)}`);
  assert.ok(n.title.some(t => plain(t).includes(plain(L.runSpeedLong(rate, sp)))), `the toolbar tooltip: ${JSON.stringify(n.title.map(plain))}`);
  // the banner over the schematic: the same short text in the bold line, the same long text in its tooltip
  const b = collect(Banner.LiveQualityBanner());
  assert.ok(has(b.text, L.runSpeedShort(rate, sp)), `the banner: ${JSON.stringify(b.text)}`);
  assert.ok(b.title.some(t => plain(t) === plain(`Runs at ${L.runSpeedLong(rate, sp)}: too many steps a second for this computer.`)), `the banner tooltip: ${JSON.stringify(b.title.map(plain))}`);
});

// R5 follow-up: Balanced raised the max step, but the circuit's switching edges set the real step
const ns = 1e-9;
const facts = o => ({ raised: true, behind: true, d: 50 * us, b: 200 * ns, mean: 40 * ns, rate: 40 * us, sp: 200 * us, ...o });
test('edge-bound circuit: the banner does not claim the raised step; it says the edges set the step', () => {
  const f = facts({});
  assert.equal(L.edgeBound(f), true);
  const t = plain(L.stepClause(f, 'Balanced'));
  assert.equal(t, 'step 40 ns');
  assert.doesNotMatch(t, /50 µs/);
});
test('normal Balanced case (steps follow the raised max, or the view keeps up): the raised step is shown', () => {
  for (const f of [facts({ mean: 40 * us }), facts({ mean: 0 }), facts({ behind: false, rate: 200 * us }), facts({ mean: 40 * ns, behind: false, rate: 200 * us })]) {
    assert.equal(L.edgeBound(f), false);
    assert.equal(plain(L.stepClause(f, 'Balanced')), 'step 50 µs (circuit 200 ns)');
  }
  assert.equal(L.stepClause(facts({ raised: false }), 'Exact'), '');
});

test('the banner renders the step clause stepClause makes, edge-bound and not', () => {
  // edge-bound: the mean step is far below the raised max, so the edges set it
  live({ rate: 40 * us, sp: 200 * us, q: 'balanced', dt: 50 * us, base: 200 * ns, mean: 40 * ns });
  const s = TB.liveState();
  assert.equal(s.raised, true);
  const clause = L.stepClause(s, TB.qualityName(s.q));
  const b = collect(Banner.LiveQualityBanner());
  assert.ok(has(b.text, clause.charAt(0).toUpperCase() + clause.slice(1)), `banner text ${JSON.stringify(b.text)} for "${clause}"`);
  assert.ok(!b.text.some(t => plain(t).includes('circuit 200 ns')), 'the banner claims the raised step for an edge-bound circuit');
  // the raised max with steps near it: the clause names both
  live({ rate: 40 * us, sp: 200 * us, q: 'balanced', dt: 50 * us, base: 200 * ns, mean: 0 });
  const clause2 = L.stepClause(TB.liveState(), 'Balanced');
  assert.equal(plain(clause2), 'step 50 µs (circuit 200 ns)');
  const b2 = collect(Banner.LiveQualityBanner());
  assert.ok(has(b2.text, plain(clause2).replace('step', 'Step')), `banner text ${JSON.stringify(b2.text)} for "${clause2}"`);
});

test('the status bar shows statusStep\'s mean step and its title', () => {
  const d = 50 * us, mean = 40 * ns;
  live({ dt: d, mean });
  const want = L.statusStep(d, mean);
  const sv = SB.StatusBar();
  const span = findByTitle(sv, 'Mean step really taken');
  assert.ok(span, 'the status bar still has the step readout');
  assert.equal(span.props.title, want.title);
  const b = span.props.children.find(v => v && v.type === 'b');
  assert.ok(b, 'the step text');
  assert.ok(has(collect(b).text, want.text), `status bar step ${JSON.stringify(collect(b).text)} for "${want.text}"`);
  // not measured (or as long as the max): the max step alone
  const want2 = L.statusStep(d, 0);
  live({ dt: d, mean: 0 });
  const sv2 = SB.StatusBar();
  const span2 = findByTitle(sv2, "The live view's max step");
  assert.ok(span2, 'the status bar title for the max step');
  assert.equal(span2.props.title, want2.title);
  assert.ok(has(collect(span2).text, want2.text));
});

test('the banner text holds a value, not JSX left inside a template string', () => {
  // reduced accuracy, steps near the raised max: the span's title names Simulate with the user's key
  live({ rate: 40 * us, sp: 1e-3, q: 'balanced', dt: 200 * us, base: 50 * us, mean: 0 });
  const b = collect(Banner.LiveQualityBanner());
  const hotkey = commands.hotkeyParen('sim.simulate');
  assert.ok(hotkey.length > 2, `hotkeyParen('sim.simulate') = ${JSON.stringify(hotkey)}`);
  const title = `Edges and fast detail are drawn rougher in the live view. Simulate${hotkey} always runs the full circuit.`;
  assert.ok(b.title.includes(title), `the banner span title: ${JSON.stringify(b.title.map(plain))}`);
  assert.ok(!b.title.some(t => /hotkeyParen|\$\{/.test(t)), 'a template string printed the JSX instead of its value');
});


