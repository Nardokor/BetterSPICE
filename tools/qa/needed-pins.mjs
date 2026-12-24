// A vendor op-amp or comparator whose symbol would leave out a pin it needs is drawn with all its pins (panels/library/neededPins.ts).
// Places the parts with the app's own code, from the library and by Assign model on the generic symbol, simulates what the app made with
// the bspice of --exe on +-5 V and on 5 V alone, and compares the live view of the box with that of the symbol it replaces. Picture of the
// placed LM311: <out>/needed-pins-lm311.png. The catalog needs the records of tools/model-index/needed_pins.mjs.
//   node tools/qa/needed-pins.mjs --url http://localhost:4390/ --exe bspice.exe [--out DIR]
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launch, sleep, opt, OUT } from './lib.mjs';

const exe = opt('--exe', 'bspice'), out = opt('--out', OUT);
fs.mkdirSync(out, { recursive: true });
/** id, name, the pins it must get (null: the symbol is right, as before), and its circuit: every other pin of the vendor part -> its net. */
const PARTS = [
  { id: '601368bebff20b7d', mpn: 'LM311', box: { 0: 'INP', 1: 'INN', 2: 'VP', 3: 'VN', 4: 'NC4', 5: 'OUT', 6: 'VN' } },
  { id: '8f4bc091b1af9306', mpn: 'LM211', box: { 0: 'INP', 1: 'INN', 2: 'VP', 3: 'VN', 4: 'OUT', 5: 'VN' } },
  { id: '9eb682ea09c75715', mpn: 'LM111', box: { 0: 'INP', 1: 'INN', 2: 'OUT', 3: 'VP', 4: 'VN', 5: 'VN' } },
  { id: '4d1a956c42165c48', mpn: 'MAX912', low: 0, box: { 0: 'INP', 1: 'INN', 2: 'VP', 3: 'VN', 4: 'VN', 5: '0', 6: 'OUT', 7: 'NC7' } },
  { id: '9d13457951fb4004', mpn: 'LT1784', amp: true, box: { 0: 'INP', 1: 'OUT', 2: 'VP', 3: 'VN', 4: 'OUT', 5: 'VN' } },
  { id: '16c4adb1c2c13cbb', mpn: 'LT1782', amp: true },
  { id: '924abb3220e2f441', mpn: 'LT1637', amp: true },
  { id: 'b61b8ab4a2c128e0', mpn: 'LT1011' },
];
const SYMBOL = { comparator: ['INP', 'INN', 'OUT', 'VP', 'VN'], opamp: ['INP', 'OUT', 'OUT', 'VP', 'VN'] };

let bad = 0;
const ok = (c, what, got = '') => { if (!c) bad++; console.log(`${c ? 'ok ' : 'BAD'} ${what}${c || got === '' ? '' : ': ' + got}`); };
const { browser, page, boot, takeErrors } = await launch();
await boot();
await page.evaluate(async () => { await window.__bsLib.loadCatalog(); await window.__bsLib.ensureAll(); });

/** The part in its circuit: supplies, inputs, 10 kOhm. */
function circuit(part, nets, amp, vn, vin) {
  const names = ['0'], at = n => { const m = n === 'VN' && !vn ? '0' : n; let k = names.indexOf(m); if (k < 0) { names.push(m); k = names.length - 1; } return [k * 4, 0]; };
  const src = (id, n, v) => ({ id, type: 'vdc', pins: [at(n), at('0')], p: { v } });
  const parts = [src('VP1', 'VP', 5), ...(vn ? [src('VN1', 'VN', vn)] : []), src('VI1', 'INP', vin[0]), ...(amp ? [] : [src('VI2', 'INN', vin[1])]),
    { id: 'RL', type: 'res', pins: amp ? [at('OUT'), at('0')] : [at('VP'), at('OUT')], p: { r: 1e4 } }, { id: part.id, type: part.type, ...(part.variant ? { variant: part.variant } : {}), pins: nets.map(at), p: part.p }, { id: 'G1', type: 'gnd', pins: [at('0')] }];
  return { bsc: 1, name: 'needed pins', sim: { dt: 1e-6, speed: 1e-3 }, parts, wires: [], labels: names.slice(1).map(n => ({ name: n, at: at(n) })), out: at('OUT') };
}
const simulate = doc => {
  const f = path.join(out, 'needed-pins.bsc');
  fs.writeFileSync(f, JSON.stringify(doc));
  try { const r = JSON.parse(execFileSync(exe, ['op', f], { windowsHide: true, timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'] })); return r.node_v[r.net_names.indexOf('OUT')]; } catch { return NaN; } finally { fs.rmSync(f, { force: true }); }
};
/** The live view's output, after 200 us. */
const live = doc => page.evaluate(async d => {
  const { S } = window.__bsState; S.pause(); window.__bs.openDocJson(d, 'needed'); await new Promise(r => setTimeout(r, 300)); S.reset?.(); await new Promise(r => setTimeout(r, 200));
  await S.step(200); await new Promise(r => setTimeout(r, 200)); return S.pointV(d.out, S.frame.peek());
}, doc);
const cases = (amp, low) => [['+-5 V', -5], ['5 V', 0]].flatMap(([s, vn]) => (amp ? [[s, vn, [vn ? 1 : 2], vn ? 1 : 2]] : [[s + ', in+ high', vn, vn ? [1, 0] : [3, 2], 5], [s + ', in- high', vn, vn ? [0, 1] : [2, 3], low ?? vn]]));

for (const t of PARTS) {
  const placed = await page.evaluate(async id => {
    const m = window.__bsLib.models.peek().find(x => x.id === id);
    if (!m) return null;
    const { C, S } = window.__bsState; S.pause(); C.newDoc();
    const p = await window.__bsLib.placementOf(m);
    C.applyOps([{ op: 'add', part: { id: 'U1', type: p.type, variant: p.variant, at: [14, 10], p: { model: m.mpn, ...p.params } } }]);
    return { part: JSON.parse(JSON.stringify(C.doc.peek().parts.find(x => x.id === 'U1'))), note: p.note };
  }, t.id);
  if (!placed) { ok(false, `${t.mpn} is in the library`); continue; }
  const { part, note } = placed;
  ok(t.box ? part.type === 'subckt' && part.pins.length === Object.keys(t.box).length : part.type !== 'subckt', `${t.mpn}: placed ${t.box ? 'with all its pins' : 'as its symbol'}`, `${part.type}, ${part.pins.length} pins`);
  if (note) console.log('    ' + note);
  const nets = part.type === 'subckt' ? part.pins.map((_, k) => t.box?.[k] ?? 'NC' + k) : SYMBOL[part.type];
  for (const [what, vn, vin, want] of cases(t.amp, t.low)) {
    const v = simulate(circuit(part, nets, t.amp, vn, vin));
    ok(Math.abs(v - want) < (t.amp ? 0.05 : 0.3), `${t.mpn}: Simulate, ${what}: ${(+v).toPrecision(4)} V`, `not ${want} V`);
  }
  if (part.type !== 'subckt' || !part.p.equiv || part.p.equiv.type === 'nport' || part.p.equiv.type === 'multi') { console.log(`    live view of the box: ${part.type !== 'subckt' ? 'the symbol, as before' : part.p.equiv?.type ?? 'none'}`); continue; }
  if (t.mpn === 'LM311') {
    // the emitter at 0 V beside V- at -5 V: the low level is the emitter's, in Simulate and in the live view
    const doc = circuit(part, nets.map((n, k) => (k === 6 ? '0' : n)), false, -5, [0, 1]), v = simulate(doc), l = await live(doc);
    ok(Math.abs(v) < 0.3 && Math.abs(l) < 0.3, `LM311: emitter at 0 V, V- at -5 V, low: Simulate ${v.toPrecision(3)} V, live view ${l.toPrecision(3)} V`);
  }
  // the live view of the box against the symbol with the same stored fit
  const pm = await page.evaluate(async id => { const m = window.__bsLib.models.peek().find(x => x.id === id), f = await (await fetch(`catalog/model-params/${m.kind}.json`)).json(); return f.models[id]; }, t.id);
  const symbol = { id: 'U1', type: pm.type, ...(pm.variant ? { variant: pm.variant } : {}), p: { ...pm.params, pinmap: pm.pinmap } };
  for (const [what, vn, vin] of cases(t.amp)) {
    const a = await live(circuit(part, nets, t.amp, vn, vin)), b = await live(circuit(symbol, SYMBOL[pm.type], t.amp, vn, vin));
    ok(Number.isFinite(a) && Math.abs(a - b) < 1e-6, `${t.mpn}: live view, ${what}: ${(+a).toPrecision(6)} V, as the symbol`, `symbol ${b}`);
  }
}

// Assign model on the generic symbol: a part that needs its pins goes on the pointer, the symbol and its wires stay, and placing it is one undo step
// references and op-amps whose symbol is right are assigned to it as before
for (const [mpn, type, assigned] of [['LM311', 'comparator', false], ['LT1101', 'opamp', false], ['REF198', 'vref', true], ['LT1009', 'vref', true], ['LT1782', 'opamp', true]]) {
  await page.evaluate(t => { const { C, S } = window.__bsState; S.pause(); C.newDoc(); C.applyOps([{ op: 'add', part: { id: 'U1', type: t, at: [14, 10], p: {} } }]); }, type);
  await sleep(200);
  const before = await page.evaluate(() => JSON.stringify(window.__bsState.C.doc.peek()));
  await page.evaluate(() => { window.__bs.select(['U1']); window.__bs.model('U1', 'library'); });
  await sleep(700);
  await (await page.$('.dlg.mdl .srch input')).click();
  await page.keyboard.type(mpn);
  await sleep(900);
  await page.evaluate(q => { const rows = [...document.querySelectorAll('.dlg.mdl .mrow')]; (rows.find(r => r.querySelector('b')?.firstChild?.textContent.trim().toUpperCase() === q) ?? rows[0])?.click(); }, mpn);
  await sleep(400);
  const button = await page.evaluate(() => { const b = [...document.querySelectorAll('.dlg.mdl button')].find(b => /^Assign\s+\S/.test(b.textContent.trim())); const t = b?.textContent.trim(); b?.click(); return t; });
  await sleep(1200);
  const after = await page.evaluate(() => ({ doc: JSON.stringify(window.__bsState.C.doc.peek()), toast: [...new Set([...document.querySelectorAll('[class*=toast]')].map(e => e.textContent.trim()))].join(' | '), dlg: !!document.querySelector('.dlg.mdl') }));
  console.log(`    ${button}: ${after.toast}`);
  if (assigned) { const p = JSON.parse(after.doc).parts; ok(p.length === 1 && p[0].type === type && p[0].p.model === mpn && Array.isArray(p[0].p.pinmap), `${mpn}: assigned to the symbol, as before`, JSON.stringify(p)); continue; }
  ok(after.doc === before, `${mpn}: Assign model leaves the drawn symbol as it is`);
  const n = await page.evaluate(() => { const r = window.__bsEditor.canvas.getBoundingClientRect(); return [r.left + r.width * 0.7, r.top + r.height * 0.4]; });
  await page.mouse.move(n[0] + 5, n[1] + 5); await sleep(50); await page.mouse.move(n[0], n[1]); await sleep(80); await page.mouse.click(n[0], n[1]); await sleep(150);
  await page.keyboard.press('Escape');
  const p2 = await page.evaluate(() => window.__bsState.C.doc.peek().parts.map(p => [p.id, p.type, p.pins.length, p.p?.model]));
  ok(p2.length === 2 && p2[1][1] === 'subckt', `${mpn}: on the pointer with all its pins`, JSON.stringify(p2));
  if (mpn === 'LM311') { await page.evaluate(() => window.__bsEditor.fit(false)); await sleep(500); await page.screenshot({ path: path.join(out, 'needed-pins-lm311.png') }); }
  await page.evaluate(() => window.__bsState.C.undo());
  await sleep(150);
  ok(await page.evaluate(b => JSON.stringify(window.__bsState.C.doc.peek().parts) === JSON.stringify(JSON.parse(b).parts), before), `${mpn}: one undo takes it away again`);
}
const errs = takeErrors();
ok(!errs.length, 'no page errors', errs.slice(0, 3).join(' | '));
await browser.close();
console.log(bad ? `${bad} BAD` : 'all ok');
process.exit(bad ? 1 : 0);
