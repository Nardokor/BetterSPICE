// Assign model puts a vendor part on a drawn symbol only when its pins are certain (ModelDialog.tsx assign, placement.json). Assigns by the
// dialog, and lets Simulate judge what the app made: a part that lands on the symbol must work as one, a part that goes on the pointer must
// leave the drawing as it is, be placed with all its pins, work with them, and go away with one undo.
//   node tools/qa/assign-certain.mjs --url http://localhost:4390/ --exe bspice.exe
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { launch, sleep, opt, OUT } from './lib.mjs';

const exe = opt('--exe', 'bspice'), out = opt('--out', OUT);
fs.mkdirSync(out, { recursive: true });
/** The drawn symbol, the box's nets in its own pin order, and what Simulate must give: [inputs, output from, output to]. */
const SW = [[{ IN: 5 }, 0, 0.6], [{ IN: 0 }, 9.4, 10]], CMP = [[{ INP: 1, INN: 0 }, 4.7, 5.1], [{ INP: 0, INN: 1 }, -5.1, -4.5]];
const PARTS = [
  { mpn: 'BCR108_IN', type: 'npn', box: ['OUT', 'IN', '0'], want: SW },
  { mpn: 'BSS-125', type: 'nmos', box: ['IN', '0', 'OUT'], want: [[{ IN: 10 }, 0, 0.6], [{ IN: 0 }, 9.4, 10]] },
  { mpn: 'BSP125_IN', type: 'nmos', box: ['IN', '0', 'OUT'], want: [[{ IN: 10 }, 0, 0.6], [{ IN: -5 }, 9.4, 10]] },
  { mpn: 'LM311', type: 'comparator', box: ['INP', 'INN', 'VP', 'VN', 'NC', 'OUT', 'VN'], want: CMP },
  { mpn: 'LT1101', type: 'opamp', want: null },
  // its numbers happened to be in the right order, but the symbol had lost its fitted values: only its box runs live
  { mpn: 'PMSTA3904', type: 'npn', box: ['OUT', 'IN', '0'], want: SW },
  { mpn: 'REF198', type: 'vref', symbol: true, want: null },
  { mpn: 'LT1009', type: 'vref', symbol: true, want: null },
];
let bad = 0;
const ok = (c, what, got = '') => { if (!c) bad++; console.log(`${c ? 'ok ' : 'BAD'} ${what}${c || got === '' ? '' : ': ' + got}`); };
const { browser, page, boot, takeErrors } = await launch();
await boot();
await page.evaluate(async () => { await window.__bsLib.loadCatalog(); await window.__bsLib.ensureAll(); });
const SYMBOL = { npn: ['OUT', 'IN', '0'], nmos: ['OUT', 'IN', '0'], comparator: ['INP', 'INN', 'OUT', 'VP', 'VN'] };

function simulate(part, nets, type, vin) {
  const names = ['0'], at = n => { let k = names.indexOf(n); if (k < 0) { names.push(n); k = names.length - 1; } return [k * 4, 0]; };
  const cmp = type === 'comparator', src = (n, v) => ({ id: 'V_' + n, type: 'vdc', pins: [at(n), at('0')], p: { v } });
  const parts = [...(cmp ? [src('VP', 5), src('VN', -5)] : [src('VS', 10)]), ...Object.entries(vin).map(([n, v]) => src(cmp ? n : 'G', v)),
    { id: 'RL', type: 'res', pins: [at(cmp ? 'VP' : 'VS'), at('OUT')], p: { r: cmp ? 1e4 : 1000 } }, ...(cmp ? [] : [{ id: 'RG', type: 'res', pins: [at('G'), at('IN')], p: { r: 1000 } }]),
    { id: part.id, type: part.type, ...(part.variant ? { variant: part.variant } : {}), pins: nets.map(at), p: part.p }, { id: 'GND', type: 'gnd', pins: [at('0')] }];
  const f = path.join(out, 'assign-certain.bsc');
  fs.writeFileSync(f, JSON.stringify({ bsc: 1, name: 'assign', parts, wires: [], labels: names.slice(1).map(n => ({ name: n, at: at(n) })) }));
  try { const r = JSON.parse(execFileSync(exe, ['op', f], { windowsHide: true, timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'] })); return r.node_v[r.net_names.indexOf('OUT')]; } catch { return NaN; } finally { fs.rmSync(f, { force: true }); }
}
const judge = (t, part, nets, how) => { for (const [vin, lo, hi] of t.want ?? []) { const v = simulate(part, nets, t.type, vin); ok(v >= lo && v <= hi, `${t.mpn} ${how}: ${Object.entries(vin).map(([n, x]) => `${n} ${x} V`).join(', ')}: ${(+v).toPrecision(3)} V`, `not ${lo} to ${hi} V`); } };

for (const t of PARTS) {
  await page.evaluate(t => { const { C, S } = window.__bsState; S.pause(); C.newDoc(); C.applyOps([{ op: 'add', part: { id: 'U1', type: t, at: [14, 10], p: {} } }]); }, t.type);
  await sleep(200);
  const before = await page.evaluate(() => JSON.stringify(window.__bsState.C.doc.peek().parts));
  await page.evaluate(() => { window.__bs.select(['U1']); window.__bs.model('U1', 'library'); });
  await sleep(700);
  await (await page.$('.dlg.mdl .srch input')).click();
  await page.keyboard.type(t.mpn);
  await sleep(900);
  await page.evaluate(q => { const rows = [...document.querySelectorAll('.dlg.mdl .mrow')]; rows.find(r => r.querySelector('b')?.firstChild?.textContent.trim().toUpperCase() === q)?.click(); }, t.mpn.toUpperCase());
  await sleep(400);
  const button = await page.evaluate(() => { const b = [...document.querySelectorAll('.dlg.mdl button')].find(b => /^Assign\s+\S/.test(b.textContent.trim())); const x = b?.textContent.trim(); b?.click(); return x; });
  await sleep(1200);
  const now = await page.evaluate(() => { const T = [...document.querySelectorAll('[class*=toast]')].map(e => e.textContent.trim()); return { parts: window.__bsState.C.doc.peek().parts, toast: T[T.length - 1] ?? '' }; });
  console.log(`    ${button}: ${now.toast}`);
  if (button !== 'Assign ' + t.mpn) { ok(false, `${t.mpn}: in the list`, String(button)); continue; }
  const on = JSON.stringify(now.parts) !== before;
  ok(on === !!t.symbol, `${t.mpn}: ${t.symbol ? 'assigned to the symbol, as before' : 'the drawn symbol stays as it is'}`, JSON.stringify(now.parts[0]?.p?.pinmap));
  if (on) { ok(!t.symbol || Array.isArray(now.parts[0].p.pinmap), `${t.mpn}: with a pin map`); judge(t, now.parts[0], SYMBOL[t.type] ?? [], 'on the symbol'); continue; }
  const [x, y] = await page.evaluate(() => { const r = window.__bsEditor.canvas.getBoundingClientRect(); return [r.left + r.width * 0.7, r.top + r.height * 0.4]; });
  await page.mouse.move(x + 5, y + 5); await sleep(50); await page.mouse.move(x, y); await sleep(80); await page.mouse.click(x, y); await sleep(150);
  await page.keyboard.press('Escape');
  const two = await page.evaluate(() => window.__bsState.C.doc.peek().parts);
  ok(two.length === 2 && two[1].type === 'subckt' && two[1].p.model === t.mpn && (!t.box || two[1].pins.length === t.box.length), `${t.mpn}: on the pointer with all its pins`, JSON.stringify(two.map(p => [p.id, p.type, p.pins.length])));
  if (two[1]) judge(t, two[1], t.box ?? [], 'with all its pins');
  await page.evaluate(() => window.__bsState.C.undo());
  await sleep(150);
  ok(await page.evaluate(b => JSON.stringify(window.__bsState.C.doc.peek().parts) === b, before), `${t.mpn}: one undo takes it away again`);
}
const errs = takeErrors();
ok(!errs.length, 'no page errors', errs.slice(0, 3).join(' | '));
await browser.close();
console.log(bad ? `${bad} BAD` : 'all ok');
process.exit(bad ? 1 : 0);
