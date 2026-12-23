// A power flag named after its voltage follows the voltage set in the Inspector (ui/src/panels/inspector/PowerFlagFields.tsx):
// "+5V" set to 10 V is "+10V", one name, with every flag of that net, in one undo step, still selected (state/circuit.ts).
// A name that is no voltage (VCC) stays and shows its value beside it; the canvas draws "+10V" once (editor/extras.ts).
// Run: node --test ui/tests/power-flag-rename.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const X = await vite.ssrLoadModule('/src/editor/extras.ts');
const { PowerFlagFields } = await vite.ssrLoadModule('/src/panels/inspector/PowerFlagFields.tsx');

const open = power => {
  C.openDoc({ bsc: 1, name: 't', wires: [], labels: [], probes: [], power,
    parts: [{ id: 'R1', type: 'res', pins: [[0, 0], [0, 4]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] }] });
};
const flags = () => (C.doc.value.power || []).map(p => ({ net: p.net, at: p.at.join(','), v: p.v }));
/** the Inspector's fields for one flag, as rendered now (a plain function component: its vnode tree) */
const fields = id => PowerFlagFields({ id });
const find = (n, ok) => {
  if (!n || typeof n !== 'object') return null;
  if (Array.isArray(n)) { for (const c of n) { const r = find(c, ok); if (r) return r; } return null; }
  if (n.props && ok(n.props)) return n.props;
  return find(n.props?.children, ok);
};
const typeVolts = (id, text) => find(fields(id), p => p.label === 'Power flag voltage').onChange(text);
const slide = (id, x) => find(fields(id), p => p['aria-label'] === 'Voltage slider').onInput({ currentTarget: { value: String(x) } });

test('a +5V flag set to 10 V is +10V, still selected, one undo step back to +5V', () => {
  open([{ net: '+5V', at: [0, 0], v: 5 }]);
  C.selection.value = ['pw:+5V@0,0'];
  typeVolts('pw:+5V@0,0', '10');
  assert.deepEqual(flags(), [{ net: '+10V', at: '0,0', v: 10 }]);
  assert.deepEqual(C.selection.value, ['pw:+10V@0,0']);
  assert.ok(C.undo());
  assert.deepEqual(flags(), [{ net: '+5V', at: '0,0', v: 5 }]);
  assert.equal(C.canUndo.value, false, 'it was one step');
});

test('every flag of the net follows; a flag of it without a voltage is renamed too', () => {
  open([{ net: '+5V', at: [0, 0], v: 5 }, { net: '+5V', at: [10, 0], v: 5 }, { net: '+5V', at: [20, 0] }, { net: 'VCC', at: [30, 0], v: 5 }]);
  C.selection.value = ['pw:+5V@10,0'];
  typeVolts('pw:+5V@10,0', '-3.3');
  assert.deepEqual(flags(), [{ net: '-3.3V', at: '0,0', v: -3.3 }, { net: '-3.3V', at: '10,0', v: -3.3 }, { net: '-3.3V', at: '20,0', v: undefined }, { net: 'VCC', at: '30,0', v: 5 }]);
  assert.deepEqual(C.selection.value, ['pw:-3.3V@10,0']);
});

test('3V3 style names follow too; VCC keeps its name', () => {
  open([{ net: '3V3', at: [0, 0], v: 3.3 }, { net: 'VCC', at: [10, 0], v: 5 }]);
  typeVolts('pw:3V3@0,0', '1.8');
  typeVolts('pw:VCC@10,0', '12');
  assert.deepEqual(flags(), [{ net: '+1.8V', at: '0,0', v: 1.8 }, { net: 'VCC', at: '10,0', v: 12 }]);
});

test('a name already taken by a net with another voltage is not joined: only the voltage changes', () => {
  open([{ net: '+5V', at: [0, 0], v: 5 }, { net: '+10V', at: [10, 0], v: 12 }]);
  typeVolts('pw:+5V@0,0', '10');
  assert.deepEqual(flags(), [{ net: '+5V', at: '0,0', v: 10 }, { net: '+10V', at: '10,0', v: 12 }]);
});

test('a slider drag renames step by step, stays selected and is one undo step', () => {
  open([{ net: '+5V', at: [4, 2], v: 5 }]);
  C.selection.value = ['pw:+5V@4,2'];
  for (const x of [5.1, 5.2, 6, 7.5, 10]) slide(C.selection.value[0], x);
  assert.deepEqual(flags(), [{ net: '+10V', at: '4,2', v: 10 }]);
  assert.deepEqual(C.selection.value, ['pw:+10V@4,2']);
  assert.ok(C.undo());
  assert.deepEqual(flags(), [{ net: '+5V', at: '4,2', v: 5 }]);
  assert.equal(C.canUndo.value, false, 'the drag was one step');
});

test('a typed rename keeps the flag selected under its new id', () => {
  open([{ net: 'VCC', at: [0, 0], v: 5 }]);
  C.selection.value = ['pw:VCC@0,0'];
  C.applyOps({ op: 'set', id: 'pw:VCC@0,0', key: 'net', value: 'VDD' }, 'user');
  assert.deepEqual(C.selection.value, ['pw:VDD@0,0']);
});

/** the texts drawConnectors writes, with where */
function drawn(power) {
  const doc = { bsc: 1, name: 't', parts: [], wires: [], labels: [], probes: [], power };
  const texts = [];
  const ctx = new Proxy({}, { get: (t, k) => k === 'fillText' ? (s, x, y) => texts.push({ s, x, y }) : k in t ? t[k] : () => {}, set: (t, k, v) => { t[k] = v; return true; } });
  const th = { line: '#fff', text: '#fff', value: '#fff', label: '#fff', bg: '#000', accent: '#0f0', sel: '#ff0', font: 'sans', body: '#fff' };
  X.drawConnectors(ctx, doc, X.layoutExtras(doc, s => s.length * 6), th, () => '#fff', new Set(), 1);
  return texts;
}

test('the canvas draws a name that says the voltage once, in the place of a name alone; VCC with its value beside', () => {
  const ten = drawn([{ net: '+10V', at: [0, 0], v: 10 }]);
  assert.deepEqual(ten.map(t => t.s), ['+10V']);
  const plain = drawn([{ net: '+10V', at: [0, 0] }]);
  assert.deepEqual(ten.map(t => [t.x, t.y]), plain.map(t => [t.x, t.y]), 'no room kept for a value that is not drawn');
  assert.deepEqual(drawn([{ net: 'VCC', at: [0, 0], v: 5 }]).map(t => t.s), ['VCC', '+5V']);
  // a name that says another voltage than the flag gives (an old file) still shows the value in force
  assert.deepEqual(drawn([{ net: '+5V', at: [0, 0], v: 10 }]).map(t => t.s), ['+5V', '+10V']);
  assert.deepEqual(drawn([{ net: '3V3', at: [0, 0], v: 3.3 }]).map(t => t.s), ['3V3']);
});
