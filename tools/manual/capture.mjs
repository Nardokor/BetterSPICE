#!/usr/bin/env node
// User-manual screenshots: every feature, headless, against a running UI (vite preview).
// Writes docs/manual/img/<scene>.jpg (1600x1000 window, deviceScaleFactor 1.5) and docs/manual/img/meta.json
// (window regions for the callout figure, the command list, failed scenes).
//   node tools/manual/capture.mjs [--url http://localhost:4410/] [--only=<substring>]
import { createRequire } from 'node:module';
import { mkdirSync, writeFileSync, readFileSync, existsSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { makeScenes } from './scenes030.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../..');
const require = createRequire(path.join(root, 'ui', 'package.json'));
const puppeteer = require('puppeteer-core');
const args = process.argv.slice(2);
const val = n => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : undefined; };
const URL0 = val('--url') ?? 'http://localhost:4410/';
const only = args.find(a => a.startsWith('--only='))?.split('=')[1];
const outDir = path.join(root, 'docs', 'manual', 'img');
const CHROME = process.env.CHROME ?? 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const W = 1600, H = 1000;
const sleep = ms => new Promise(r => setTimeout(r, ms));
mkdirSync(outDir, { recursive: true });

// ---- step helpers (each returns page => Promise)
const ev = (fn, ...a) => page => page.evaluate(fn, ...a);
const wait = ms => () => sleep(ms);
const ex = file => [ev(f => window.__bs.openExamplePath(f), file), wait(900)];
// Let the live simulation run until its time reaches s seconds. (The old warm() hook stepped the engine by hand; since the
// engine runs in the core worker, that queued thousands of steps and stalled the page, so we just wait for real time.)
const warm = s => async page => {
  await page.waitForFunction(s => window.__bsState.S.time.peek() >= s, { timeout: 45000, polling: 250 }, s).catch(() => {});
  await sleep(150);
};
const pause = ev(() => window.__bs.pause());
const run = id => ev(id => window.__bs.run(id), id);
const key = (k, mod) => async page => { if (mod) await page.keyboard.down(mod); await page.keyboard.press(k); if (mod) await page.keyboard.up(mod); await sleep(400); };
const dock = t => ev(t => window.__bs.dock(t), t);
const select = ids => ev(ids => window.__bs.select(ids), ids);
const view = m => run('view.' + m);
const clickText = (src, sel = 'button, [role=tab], [role=menuitem], a, label, .cat') => async page => {
  const ok = await page.evaluate((src, sel) => {
    const re = new RegExp(src);
    const vis = el => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
    const el = [...document.querySelectorAll(sel)].filter(vis).find(b => re.test((b.innerText || b.getAttribute('aria-label') || '').trim()));
    if (el) el.click();
    return !!el;
  }, src, sel);
  if (!ok) throw new Error('nothing to click matching ' + src);
  await sleep(400);
};
/** page pixel of a part's centre (mean of its pins) */
const partXY = (page, id) => page.evaluate(id => {
  const e = window.__bsEditor, r = e.canvas.getBoundingClientRect();
  const p = window.__bsState.C.doc.peek().parts.find(x => x.id === id);
  if (!p) return null;
  const pins = p.pins ?? [p.at];
  const gx = pins.reduce((a, q) => a + q[0], 0) / pins.length, gy = pins.reduce((a, q) => a + q[1], 0) / pins.length;
  return [r.left + e.ox + gx * 20 * e.scale, r.top + e.oy + gy * 20 * e.scale];
}, id);
const rightClickPart = id => async page => { const xy = await partXY(page, id); if (!xy) throw new Error('no part ' + id); await page.mouse.click(xy[0], xy[1], { button: 'right' }); await sleep(500); };
// make the open circuit "touched" so the next example or File > New opens a tab of its own instead of reusing this one
const touch = ev(() => { const C = window.__bsState.C, r = window.__bs.firstPartOfType(['res']); C.applyOps({ op: 'set', id: r, key: 'r', value: 1234 }, 'user', { summary: 'Changed a resistor' }); });
const addR = ev(() => window.__bsState.C.applyOps({ op: 'add', part: { type: 'res', id: 'R1', pins: [[10, 10], [14, 10]], p: { r: 1000 } } }, 'user', { summary: 'Added R1' }));
const firstOf = types => ev(t => window.__bs.firstPartOfType(t), types);
const analysis = (k, params = {}) => [...Object.entries(params).map(([p, v]) => ev((k, p, v) => window.__bs.setAnalysisParam(k, p, v), k, p, v)), ev(k => window.__bs.runAnalysis(k), k), wait(1800)];
const setup = k => [ev(k => window.__bs.setup(k), k), wait(700)];
const menu = name => [async page => { const b = await page.$(`nav.menu button[data-menu="${name}"]`); if (!b) throw new Error('no menu ' + name); await b.click(); await sleep(500); }];

// clip helpers: a CSS selector, or a function returning a rect
const clipSel = (sel, pad = 0, maxH = 0) => page => page.evaluate((sel, pad, maxH) => {
  const els = [...document.querySelectorAll(sel)].filter(e => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; });
  if (!els.length) return null;
  const rs = els.map(e => e.getBoundingClientRect());
  const x = Math.max(0, Math.min(...rs.map(r => r.left)) - pad), y = Math.max(0, Math.min(...rs.map(r => r.top)) - pad);
  const height = Math.min(innerHeight - y, Math.max(...rs.map(r => r.bottom)) - y + pad);
  return { x, y, width: Math.min(innerWidth - x, Math.max(...rs.map(r => r.right)) - x + pad), height: maxH ? Math.min(maxH, height) : height };
}, sel, pad, maxH);
const inspClip = page => page.evaluate(() => { const a = document.querySelector('aside.side').getBoundingClientRect(), mp = document.querySelector('.meas-panel')?.getBoundingClientRect(); return { x: a.left, y: a.top, width: a.width, height: Math.min(innerHeight - a.top, mp && mp.top - a.top > 200 ? mp.top - a.top - 2 : Math.min(a.height, 780)) }; });
const codeClip = page => page.evaluate(() => { const a = document.querySelector('aside.side').getBoundingClientRect(), c = document.querySelector('.code-tab').getBoundingClientRect(), mp = document.querySelector('.meas-panel')?.getBoundingClientRect(); return { x: a.left, y: a.top, width: a.width, height: Math.min(innerHeight - a.top, c.bottom - a.top + 8, mp ? mp.top - a.top - 2 : 9999) }; });
const clipBox = (x, y, width, height) => () => ({ x, y, width, height });

const BROKEN = {
  bsc: 1, name: 'Broken divider', description: 'C2 leaves the middle node without a DC path to ground.', sim: { dt: 1e-5, speed: 0.01, vRange: 10 },
  parts: [
    { id: 'V1', type: 'vdc', pins: [[4, 4], [4, 12]], p: { v: 10 } }, { id: 'R1', type: 'res', pins: [[8, 2], [14, 2]], p: { r: 1000 } },
    { id: 'R2', type: 'res', pins: [[16, 6], [16, 12]], p: { r: 2200 } }, { id: 'C1', type: 'cap', pins: [[18, 2], [24, 2]], p: { c: 1e-6 } },
    { id: 'C2', type: 'cap', pins: [[24, 6], [24, 12]], p: { c: 1e-6 } }, { id: 'GND', type: 'gnd', pins: [[4, 12]] },
  ],
  wires: [[4, 4, 4, 2], [4, 2, 8, 2], [14, 2, 16, 2], [16, 2, 18, 2], [16, 2, 16, 6], [24, 2, 24, 6], [4, 12, 16, 12], [16, 12, 24, 12]],
  labels: [], probes: [],
};
const HP = 'filters/active-high-pass.bsc';


// ---- tutorial sequences: one page, many pictures (snap(name, clip)). They follow the steps in the manual with real keys and
// mouse, so a capture that fails here means the tutorial text no longer matches the app.
const gxy = (page, gx, gy) => page.evaluate((gx, gy) => { const e = window.__bsEditor, r = e.canvas.getBoundingClientRect(); return [r.left + e.ox + gx * 20 * e.scale, r.top + e.oy + gy * 20 * e.scale]; }, gx, gy);
const gmove = async (page, gx, gy) => { const [x, y] = await gxy(page, gx, gy); await page.mouse.move(x, y, { steps: 4 }); await sleep(150); return [x, y]; };
const gclick = async (page, gx, gy, opts) => { const [x, y] = await gmove(page, gx, gy); await page.mouse.click(x, y, opts); await sleep(250); };
const gdrag = async (page, a, b) => { await gmove(page, ...a); await page.mouse.down(); const [x1, y1] = await gxy(page, ...b); await page.mouse.move(x1, y1, { steps: 12 }); await sleep(120); await page.mouse.up(); await sleep(300); };
const docNow = page => page.evaluate(() => window.__bsState.C.doc.peek());
/** clip around the circuit's parts (page px), with room for labels, and optionally the dock below the canvas */
const circuitClip = (pad = 70, withDock = false) => page => page.evaluate((pad, withDock) => {
  const e = window.__bsEditor, r = e.canvas.getBoundingClientRect(), d = window.__bsState.C.doc.peek();
  const pts = d.parts.flatMap(p => p.pins ?? []);
  if (!pts.length) return { x: r.left, y: r.top, width: r.width, height: r.height };
  const px = pts.map(q => r.left + e.ox + q[0] * 20 * e.scale), py = pts.map(q => r.top + e.oy + q[1] * 20 * e.scale);
  const x = Math.max(r.left, Math.min(...px) - pad), y = Math.max(r.top, Math.min(...py) - pad);
  const right = Math.min(r.right, Math.max(...px) + pad);
  let bottom = Math.min(r.bottom, Math.max(...py) + pad);
  if (withDock) bottom = innerHeight - 30;
  return { x, y, width: right - x, height: bottom - y };
}, pad, withDock);
const canvasDock = page => page.evaluate(() => { const r = document.querySelector('main.canvas').getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: innerHeight - 30 - r.top }; });
const RC_DOC = {
  bsc: 1, name: 'rc-lowpass', sim: { dt: 1e-6, speed: 0.001, vRange: 2 },
  parts: [
    { id: 'V1', type: 'vsin', pins: [[10, 8], [10, 12]], p: { amp: 1, freq: 1000 } }, { id: 'R1', type: 'res', pins: [[16, 8], [20, 8]], p: { r: 1000 } },
    { id: 'C1', type: 'cap', pins: [[26, 8], [26, 12]], p: { c: 1e-7 } }, { id: 'GND1', type: 'gnd', pins: [[10, 15]] }, { id: 'GND2', type: 'gnd', pins: [[26, 15]] },
  ],
  wires: [[10, 8, 13, 8], [13, 8, 16, 8], [20, 8, 23, 8], [23, 8, 26, 8], [10, 12, 10, 15], [26, 12, 26, 15]],
  labels: [{ name: 'IN', at: [13, 8] }, { name: 'OUT', at: [23, 8] }],
  probes: [{ label: 'V IN', kind: 'v', at: [10, 8] }, { label: 'V OUT', kind: 'v', at: [23, 8] }],
};
const FLOAT_DOC = {"bsc":1,"name":"floating-input","sim":{"dt":1e-06,"speed":0.001,"vRange":10,"start":"rest"},"parts":[{"id":"U1","type":"gate","pins":[[17,6],[17,8],[23,7]],"p":{"family":"hc","vcc":5},"variant":"and2"},{"id":"R1","type":"res","pins":[[25,7],[29,7]],"p":{"r":1000}},{"id":"LED1","type":"led","pins":[[30,9],[30,13]],"p":{"color":"red"},"variant":"standard"},{"id":"GND1","type":"gnd","pins":[[30,15]],"p":{}},{"id":"V1","type":"vdc","pins":[[5,8],[5,12]],"p":{"v":5}},{"id":"SW3","type":"sw","pins":[[10,6],[14,6]],"p":{"ron":0.02,"state":0},"variant":"push_no"},{"id":"SW4","type":"sw","pins":[[10,8],[14,8]],"p":{"ron":0.02,"state":0},"variant":"push_no"},{"id":"R3","type":"res","pins":[[16,6],[16,16]],"p":{"r":10000}},{"id":"G3","type":"gnd","pins":[[16,16]]}],"wires":[[5,8,5,6],[5,12,5,15],[5,15,30,15],[30,15,30,13],[30,9,30,7],[30,7,29,7],[25,7,23,7],[14,8,17,8],[5,8,10,8],[5,6,10,6],[14,6,16,6],[16,6,17,6]],"labels":[{"name":"VCC","at":[5,6]},{"name":"DRV","at":[23,7]}],"probes":[]};
const SEQS = [
  { name: 't1', seq: async (page, snap) => {
    await page.mouse.click(800, 400); await key('n', 'Control')(page); await sleep(900);
    await snap('t1-empty', page => page.evaluate(() => { const el = [...document.querySelectorAll('main.canvas *')].find(e => /^Empty sheet/.test(e.innerText ?? '') && e.getBoundingClientRect().width < 700); if (!el) return null; const r = el.getBoundingClientRect(); return { x: r.left - 60, y: r.top - 50, width: r.width + 120, height: r.height + 100 }; }));
    await gmove(page, 10, 10); await key('a')(page); await gmove(page, 10, 10); await sleep(300);
    await gclick(page, 10, 10);
    await key('r')(page); await gmove(page, 18, 8); await sleep(300);
    await snap('t1-placing', circuitClip(110));
    await gclick(page, 18, 8);
    await key('c')(page); await key('c')(page); await gclick(page, 26, 10);
    await key('g')(page); await gclick(page, 10, 15); await gclick(page, 26, 15);
    await key('Escape')(page);
    // zoom in on the small circuit so the pictures read at print size
    await page.mouse.click(5, 500); await key('f')(page); await key('=', 'Control')(page); await key('=', 'Control')(page);
    await page.mouse.move(5, 500); await sleep(600);
    await snap('t1-parts', circuitClip(120));
    let d = await docNow(page);
    const P = id => d.parts.find(x => x.id === id).pins;
    await gmove(page, ...P('V1')[0]); await sleep(500);
    await snap('t1-pin', circuitClip(120));
    await gdrag(page, P('V1')[0], P('R1')[0]); await gdrag(page, P('R1')[1], P('C1')[0]);
    await gdrag(page, P('V1')[1], P('GND1')[0]); await gdrag(page, P('C1')[1], P('GND2')[0]);
    await page.mouse.move(5, 500); await sleep(1200);
    await snap('t1-wired', circuitClip(120));
    await key('n')(page); await gclick(page, 13, 8); await sleep(300); await page.keyboard.type('IN'); await key('Enter')(page);
    await gclick(page, 23, 8); await sleep(300); await page.keyboard.type('OUT'); await key('Enter')(page); await key('Escape')(page);
    await page.mouse.move(5, 500); await sleep(500);
    await snap('t1-labels', circuitClip(120));
    // values through the inspector, as a reader would
    const field = label => page.evaluate(label => { const l = [...document.querySelectorAll('label.insp-lab')].find(e => e.textContent.trim().startsWith(label)); const i = l ? (document.getElementById(l.getAttribute('for')) ?? l.parentElement.querySelector('input')) : null; if (!i) return null; const r = i.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }, label);
    const typeIn = async (label, v) => { const f = await field(label); if (!f) throw new Error('no field ' + label); await page.mouse.click(f[0], f[1]); await sleep(150); await page.keyboard.type(v); await key('Enter')(page); };
    await gclick(page, 26, 10); await typeIn('Capacitance', '100n');
    await snap('t1-capacitance', inspClip);
    await gclick(page, 10, 10); await typeIn('Amplitude', '1'); await typeIn('Frequency', '1k');
    await snap('t1-source', inspClip);
    await gclick(page, 4, 4); await key('p')(page); await gclick(page, 11, 8); await gclick(page, 25, 8); await sleep(400);
    await snap('t1-duplicate-toast', canvasDock); await key('Escape')(page);
    await gclick(page, 4, 4); await key('1')(page); await sleep(4500);
    await snap('t1-running', page => page.evaluate(() => { const e = window.__bsEditor, r = e.canvas.getBoundingClientRect(), d = window.__bsState.C.doc.peek(); const py = d.parts.flatMap(p => p.pins).map(q => r.top + e.oy + q[1] * 20 * e.scale); const y = Math.max(r.top, Math.min(...py) - 90); return { x: r.left, y, width: r.width, height: innerHeight - 30 - y }; }));
    await key('Escape')(page);
  } },
  { name: 't2', seq: async (page, snap) => {
    await ev(d => window.__bs.openDocJson(d, 'rc-lowpass.bsc'), RC_DOC)(page); await sleep(1200);
    await ev(() => { window.__bs.setAnalysisParam('tran', 'stop', '5m'); window.__bs.setAnalysisParam('tran', 'maxStep', '1u'); })(page);
    await page.mouse.click(800, 400); await key('F5')(page); await sleep(4000);
    await snap('t2-split', canvasDock);
    await clickText('^Cursors$', 'button')(page); await sleep(800);
    await snap('t2-cursors', canvasDock);
    await key('F7')(page); await sleep(900);
    await snap('t2-ac-setup', clipSel('.dlg', 0));
    await page.evaluate(() => [...document.querySelectorAll('.dlg button')].find(b => /^Run AC sweep$/.test(b.innerText.trim()))?.click()); await sleep(2500);
    await snap('t2-ac', canvasDock);
    await ev(() => { window.__bs.setAnalysisParam('step', 'param', 'R1.r'); window.__bs.setAnalysisParam('step', 'values', '500, 1k, 2k, 4k'); window.__bs.setAnalysisParam('step', 'base', 'ac'); })(page);
    await ev(() => window.__bs.setup('step'))(page); await sleep(900);
    await snap('t2-step-setup', clipSel('.dlg', 0));
    await page.evaluate(() => [...document.querySelectorAll('.dlg button')].find(b => /^Run parameter step$/.test(b.innerText.trim()))?.click()); await sleep(4500);
    await snap('t2-step', canvasDock);
  } },
  { name: 'qs', seq: async (page, snap) => {
    await ex('filters/rc-low-pass.bsc')[0](page); await sleep(1500); await warm(0.012)(page); await sleep(1500);
    await snap('qs-example', canvasDock);
  } },
  { name: 'floating-input', seq: async (page, snap) => {
    await ev(d => window.__bs.openDocJson(d, 'floating-input.bsc'), FLOAT_DOC)(page); await sleep(1500);
    await pause(page); await run('view.fit')(page); await sleep(1500);
    await sleep(1500); await snap('floating-input', circuitClip(100));
  } },
  { name: 't3', seq: async (page, snap) => {
    await ex('linear-regulators/opamp-series-regulator.bsc')[0](page); await sleep(1500);
    await ev(() => window.__bs.model('U1', 'library'))(page); await sleep(1200);
    await page.keyboard.type('lm358'); await sleep(1500);
    const ok = await page.evaluate(() => { const r = [...document.querySelectorAll('button.mrow')].find(e => /Subcircuit · 5 pins · Texas Instruments/.test(e.innerText)); if (r) r.click(); return !!r; });
    if (!ok) throw new Error('no TI LM358 subcircuit row');
    await sleep(900);
    await snap('t3-model', clipSel('.dlg', 0));
  } },
  { name: 't4', seq: async (page, snap) => {
    await page.keyboard.down('Control'); await page.keyboard.down('Shift'); await page.keyboard.press('N'); await page.keyboard.up('Shift'); await page.keyboard.up('Control'); await sleep(1200);
    await page.keyboard.type('ldo'); await sleep(900);
    await snap('t4-template', clipSel('.dlg', 0));
    await ev(() => window.__bs.wizard(7))(page); await sleep(1200);
    await clickText('^Save to My parts$', 'button')(page); await sleep(400);
    await page.keyboard.press('Escape'); await sleep(500);
    await snap('t4-saved', page => page.evaluate(() => { const t = [...document.querySelectorAll('[class*=toast]')].map(e => e.getBoundingClientRect()).filter(r => r.width > 0); if (!t.length) return null; const x = Math.min(...t.map(r => r.left)) - 300, y = Math.min(...t.map(r => r.top)) - 20; return { x, y, width: Math.max(...t.map(r => r.right)) - x + 20, height: Math.max(...t.map(r => r.bottom)) - y + 120 }; }));
  } },
  { name: 'menus-ctx', seq: async (page, snap) => {
    await ev(d => window.__bs.openDocJson(d, 'rc-lowpass.bsc'), RC_DOC)(page); await sleep(1200); await pause(page);
    await gclick(page, 11, 8, { button: 'right' }); await sleep(500);
    await snap('context-net', circuitClip(220));
    await key('Escape')(page);
    await gclick(page, 18, 18, { button: 'right' }); await sleep(500);
    await snap('context-canvas', circuitClip(260));
    await key('Escape')(page);
    await ev(d => window.__bs.openDocJson(d, 'broken-divider.bsc'), BROKEN)(page); await sleep(900); await dock('diagnostics')(page); await sleep(800);
    await snap('diagnostics-quickfix', canvasDock);
  } },
  // ---- fourth edition: editable subcircuits (double-click a blank Subcircuit: it becomes a sheet and opens in a "↳ X1" tab)
  { name: 'subckt-edit', seq: async (page, snap) => {
    await ev(() => { const { C } = window.__bsState; C.newTab(); }) (page); await sleep(500);
    await ev(() => { const { C } = window.__bsState; C.applyOps({ op: 'add', part: { type: 'subckt', at: [20, 10] } }); window.__bsEditor.fit(false); })(page); await sleep(500);
    await rightClickPart('X1')(page); await sleep(500);
    await snap('subckt-menu', clipSel('.bs-menu', 60));
    await key('Escape')(page);
    const [x, y] = await partXY(page, 'X1');
    await page.mouse.click(x, y); await sleep(150); await page.evaluate(([x, y]) => window.__bsEditor.canvas.dispatchEvent(new MouseEvent('dblclick', { clientX: x, clientY: y, bubbles: true })), [x, y]); await sleep(900);
    await ev(() => {
      const { C } = window.__bsState; const P = n => C.doc.peek().ports.find(p => p.name === n).at;
      const p1 = P('1'), p2 = P('2'), p3 = P('3');
      C.applyOps({ op: 'add', part: { id: 'R1', type: 'res', pins: [[p1[0] + 4, p1[1]], [p1[0] + 8, p1[1]]], p: { r: 1000 } } });
      C.applyOps({ op: 'add', part: { id: 'R2', type: 'res', pins: [[p2[0] + 4, p2[1]], [p2[0] + 8, p2[1]]], p: { r: 1000 } } });
      C.applyOps({ op: 'wire', a: p1, b: [p1[0] + 4, p1[1]] }); C.applyOps({ op: 'wire', a: p2, b: [p2[0] + 4, p2[1]] });
      C.applyOps({ op: 'wire', a: [p1[0] + 8, p1[1]], b: p3, via: 'hv' }); C.applyOps({ op: 'wire', a: [p2[0] + 8, p2[1]], b: p3, via: 'hv' });
      window.__bsEditor.fit(false);
    })(page); await sleep(900);
    await snap('subckt-tab', page => page.evaluate(() => { const t = document.querySelector('.doctabs').getBoundingClientRect(), c = document.querySelector('main.canvas').getBoundingClientRect(); return { x: c.left, y: t.top, width: c.width, height: Math.min(c.bottom - t.top, 520) }; }));
  } },
];

const SCENES = [
  // ---- the window
  { name: 'window', steps: [warm(0.12), select(['U1']), wait(1500)], regions: true },
  { name: 'window-light', steps: [run('view.theme.light'), warm(0.12), select(['C1']), wait(1500)] },
  ...['File', 'Edit', 'View', 'Place', 'Simulate', 'Analysis', 'Tools', 'Examples', 'Help'].map(m => ({ name: 'menu-' + m.toLowerCase(), steps: [pause, ...menu(m)], clip: clipSel('nav.menu .drop, nav.menu .mbtn[aria-expanded=true]', 10) })),
  { name: 'palette', steps: [pause, key('k', 'Control'), wait(500)] },
  { name: 'shortcuts', steps: [pause, key('?'), wait(600)] },
  { name: 'about', steps: [pause, run('help.about'), wait(600)] },
  { name: 'toolbar', steps: [warm(0.05), wait(300)], clip: clipSel('div.tool') },
  { name: 'statusbar', steps: [warm(0.05), wait(300)], clip: page => page.evaluate(() => ({ x: 0, y: innerHeight - 30, width: innerWidth, height: 30 })) },
  // ---- library and placing
  { name: 'library', steps: [pause, wait(300)], clip: clipSel('aside.lib', 0, 600) },
  { name: 'library-search', steps: [pause, async page => { await page.click('aside.lib input'); await page.keyboard.type('TLV9062'); await sleep(1500); }], clip: clipSel('aside.lib', 0, 600) },
  { name: 'library-search-mosfet', steps: [pause, async page => { await page.click('aside.lib input'); await page.keyboard.type('IRLZ44'); await sleep(1500); }], clip: clipSel('aside.lib', 0, 600) },
  { name: 'placing', steps: [pause, async page => { await page.mouse.move(760, 420); await page.keyboard.press('r'); await page.mouse.move(800, 430); await sleep(300); await page.mouse.move(820, 440); await sleep(500); }] },
  { name: 'context-menu', steps: [pause, rightClickPart('U1'), wait(400)] },
  { name: 'inspector', steps: [warm(0.12), select(['U1']), wait(1200)], clip: inspClip },
  { name: 'inspector-resistor', steps: [...ex(HP), warm(0.01), ev(() => { const r = window.__bs.firstPartOfType(['res']); window.__bs.select([r]); }), wait(1200)], clip: inspClip },
  { name: 'measurements', steps: [warm(0.12), wait(1000)], clip: clipSel('.meas-panel', 0, 470) },
  { name: 'overview', steps: [warm(0.05), clickText('^Overview$'), wait(800)] },
  { name: 'hierarchy', steps: [warm(0.05), ev(() => window.__bs.sheetDemo()), wait(1500)] },
  { name: 'voltage-colours', steps: [run('view.vcolor'), warm(0.12), wait(1200)] },
  // ---- live simulation
  { name: 'live-run', steps: [...ex(HP), warm(0.02), wait(1500)] },
  { name: 'scope', steps: [...ex(HP), warm(0.02), dock('none'), run('view.scope'), wait(1500)], clip: page => page.evaluate(() => ({ x: 280, y: Math.round(innerHeight * 0.68), width: 1000, height: Math.round(innerHeight * 0.32) - 26 })) },
  { name: 'scope-menu', steps: [...ex(HP), warm(0.02), run('view.scope'), wait(800), async page => { await page.mouse.click(780, Math.round(H * 0.84), { button: 'right' }); await sleep(600); }] },
  { name: 'bode-dock', steps: [...ex(HP), warm(0.02), run('view.bode'), wait(1500)] },
  { name: 'fft-dock', steps: [...ex('oscillators/wien-bridge-diode-limited.bsc'), warm(0.05), run('view.fft'), wait(1500)] },
  { name: 'logic', steps: [...ex('digital-and-mixed/binary-counter-leds.bsc'), warm(0.02), dock('logic'), wait(2000)] },
  { name: 'iso-grounds', steps: [...ex('interface/isolated-grounds-transformer-opto.bsc'), wait(2500), select(['GNDI1']), wait(800), ev(() => window.__bs.pause()), wait(300)] },
  { name: 'diagnostics', steps: [ev(d => window.__bs.openDocJson(d, 'broken-divider.bsc'), BROKEN), wait(900), dock('diagnostics'), wait(600), ev(() => window.__bs.clickDiag()), run('view.fit'), wait(1500)] },
  { name: 'console-code', steps: [...ex('digital-control/digital-pi-buck.bsc'),
    ev(() => { const c = window.__bs.firstPartOfType(['ctrl']); return c && window.__bs.patchCode(c, 'pwm(0, 100000.0, duty);', '\n    if (t * 2000.0) % 1.0 < 0.05 { log("vout=" + vout + " duty=" + duty); }', ''); }),
    wait(300), warm(0.004), ev(() => { const c = window.__bs.firstPartOfType(['ctrl']); if (c) window.__bs.select([c]); }), dock('console'), wait(1500),
    ev(() => { const b = [...document.querySelectorAll('.insp-tabs button')].find(x => x.textContent === 'Code'); b?.click(); }), wait(800)] },
  { name: 'tline', steps: [warm(0.02), ev(() => window.__bs.addTline('tline', 'microstrip')), wait(1200)], clip: inspClip },
  { name: 'tline-diff', steps: [warm(0.02), ev(() => window.__bs.addTline('tline_diff', 'microstrip')), wait(1200)], clip: inspClip },
  // ---- simulate and analyses
  ...['tran', 'ac', 'dc', 'op', 'step', 'fft'].map(k => ({ name: 'setup-' + k, steps: [page => page.setViewport({ width: W, height: 1500, deviceScaleFactor: 1.5 }), ...ex(HP), pause, ...setup(k)], clip: clipSel('.dlg', 0) })),
  { name: 'analysis-tran', steps: [...ex(HP), warm(0.01), ...analysis('tran', { stop: '20m' })] },
  { name: 'analysis-ac', steps: [...ex(HP), ...analysis('ac')] },
  { name: 'analysis-dc', steps: [...ex('basics/voltage-divider.bsc'), ...analysis('dc')] },
  { name: 'analysis-op', steps: [...ex(HP), ...analysis('op')] },
  { name: 'analysis-step', steps: [...ex('basics/rc-charge.bsc'), ev(() => { const r = window.__bs.firstPartOfType(['res']); window.__bs.setAnalysisParam('step', 'param', r + '.r'); window.__bs.setAnalysisParam('step', 'values', '1k, 2.2k, 4.7k, 10k'); }), ...analysis('step')] },
  { name: 'analysis-fft', steps: [...ex('oscillators/wien-bridge-diode-limited.bsc'), ...analysis('fft')] },
  { name: 'simulate-f5', steps: [...ex(HP), pause, key('F5'), wait(4500)] },
  { name: 'split-crossprobe', steps: [...ex(HP), warm(0.01), ...analysis('tran', { stop: '20m' }), view('split'), wait(600), ev(() => window.__bs.crossProbe()), wait(1800)] },
  // ---- models and parts
  { name: 'model-library', steps: [...ex('switching-converters/sync-buck.bsc'), warm(0.002), ev(() => { const m = window.__bs.firstPartOfType(['nmos', 'pmos']); if (m) window.__bs.model(m, 'library'); }), wait(3500)] },
  { name: 'model-quick', steps: [...ex('switching-converters/sync-buck.bsc'), pause, ev(() => { const m = window.__bs.firstPartOfType(['nmos', 'pmos']); if (m) window.__bs.model(m, 'quick'); }), wait(1500)] },
  { name: 'model-advanced', steps: [...ex('switching-converters/sync-buck.bsc'), pause, ev(() => { const m = window.__bs.firstPartOfType(['nmos', 'pmos']); if (m) window.__bs.model(m, 'advanced'); }), wait(1500)] },
  { name: 'model-params-search', steps: [...ex('switching-converters/sync-buck.bsc'), pause, ev(() => { const m = window.__bs.firstPartOfType(['nmos', 'pmos']); if (m) window.__bs.model(m, 'advanced'); }), wait(1200),
    async page => { const inp = await page.$('.modal input'); if (inp) { await inp.click(); await page.keyboard.type('capac'); await sleep(900); } }] },
  ...[0, 1, 2, 3, 4, 5, 6, 7].map(s => ({ name: 'wizard-' + s, steps: [pause, ev(s => window.__bs.wizard(s), s), wait(1300)] })),
  { name: 'symbol-editor', steps: [pause, run('tools.symbolEditor'), wait(1500)] },
  { name: 'my-parts', steps: [pause, run('tools.myParts'), wait(1500)] },
  // ---- files, import, export, examples, AI
  { name: 'examples', steps: [warm(0.1), key('e'), wait(900)] },
  { name: 'import-report', steps: [pause, ev(() => window.__bs.importDemo()), wait(900)] },
  { name: 'export-image', steps: [pause, run('file.exportPng'), wait(900)] },
  { name: 'export-netlist', steps: [pause, run('file.exportNetlist'), wait(900)] },
  { name: 'export-faust', steps: [...ex('audio/overdrive-diode-clipping-stage.bsc'), pause, run('file.exportFaust'), wait(1800), ev(() => document.activeElement?.blur()), wait(200)] },
  // the Faust tab with its sliders and a render: Play for a moment, then Stop, with the dock dragged up (1.3.0)
  { name: 'faust-tab', steps: [...ex('audio/rat-distortion-lm308-diode-clipper.bsc'), pause, run('file.exportFaust'), wait(2500), clickText('^Clip at the rails$', 'button'), wait(1500), clickText('^Listen$', 'button'), wait(1500),
    async page => { const y = await page.evaluate(() => document.querySelector('.fxp').closest(':has(> .rsz-top)').getBoundingClientRect().top); await page.mouse.move(780, y + 2); await page.mouse.down(); await page.mouse.move(780, 520, { steps: 8 }); await page.mouse.up(); await sleep(500); },
    clickText('^Circuit$', 'button'), async page => {
      const b = await page.evaluateHandle(() => [...document.querySelectorAll('.fxp button')].find(x => x.innerText.trim() === 'Play')); await b.click();
      await page.waitForFunction(() => /Playing at/.test(document.querySelector('.fxp')?.innerText ?? ''), { timeout: 60000 }); await sleep(1500);
    }, clickText('^Stop$', '.fxp button'), wait(500), clickText('^Render$', '.fxp button'),
    async page => { await page.waitForSelector('[aria-label="Faust render"]', { timeout: 60000 }); await sleep(1200); }, clickText('^V\\(CLIP\\)$', 'button'), wait(300)],
    clip: page => page.evaluate(() => { const r = document.querySelector('.fxp').closest(':has(> .rsz-top)').getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: r.height }; }) },
  // the Generic tag with its error in the library list (1.3.0)
  { name: 'generic-tag', steps: [pause, key('/'), async page => { await page.keyboard.type('tlv90'); await sleep(3500); }], clip: page => page.evaluate(() => { const r = document.querySelector('.lib, aside.left, .library')?.getBoundingClientRect(); return r && { x: r.left, y: r.top, width: r.width, height: Math.min(r.height, 610) }; }) },
  // the notes of the version the manual is for, also before the app's own version is raised
  { name: 'whatsnew', steps: [async page => {
      const v = /export const VERSION = '([^']+)'/.exec(readFileSync(path.join(here, 'content', 'index.mjs'), 'utf8'))[1];
      await page.goto(page.url() + '&whatsnew=' + v, { waitUntil: 'load', timeout: 60000 });
      await page.waitForFunction(v => document.querySelector('.whatsnew .wn-ver')?.textContent === v, { timeout: 60000 }, v); await sleep(900);
    }], clip: page => page.evaluate(() => { const r = document.querySelector('[role=dialog]').getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: r.height }; }) },
  // ---- languages
  { name: 'menu-languages', steps: [pause, wait(1500), ...menu('Languages'), page => page.waitForFunction(() => document.body.innerText.includes('日本語'), { timeout: 15000 })] },
  // the list is scrolled to its end, so the newest pack shows
  { name: 'lang-dialog', steps: [pause, ...menu('Languages'), clickText('^Manage language packs'), wait(900), async page => {
    await page.evaluate(() => { for (const el of document.querySelectorAll('[role=dialog] *')) if (el.scrollHeight > el.clientHeight + 20 && /auto|scroll/.test(getComputedStyle(el).overflowY)) el.scrollTop = el.scrollHeight; });
    await sleep(300);
  }] },
  { name: 'lang-edit', steps: [pause, ...menu('Languages'), clickText('^Manage language packs'), wait(900), clickText('^Edit texts$'), wait(1200)] },
  { name: 'lang-new', steps: [pause, ...menu('Languages'), clickText('^Manage language packs'), wait(900), clickText('^New pack$'), wait(400),
    async page => { for (const [l, v] of [['Language name in its own script', 'Français'], ['Name in English', 'French'], ['Language code', 'fr'], ['Author', 'Marie Dupont']]) { await page.click(`input[aria-label="${l}"]`); await page.keyboard.type(v); } await page.evaluate(() => document.activeElement?.blur()); await sleep(300); }] },
  { name: 'lang-check', steps: [pause, ...menu('Languages'), clickText('^Manage language packs'), wait(900), clickText('^Check packs$'), wait(900)] },
  { name: 'lang-switched', steps: [...ex('audio/overdrive-diode-clipping-stage.bsc'), pause, ...menu('Languages'), clickText('^简体中文'), wait(1500)] },
  { name: 'ai-presence', steps: [warm(0.1), dock('activity'), ev(() => window.__bs.presence()), ev(() => window.__bs.aiOps()), wait(1300)] },
  // ---- second edition: the inspector for sources, wires and pots, scope stats, cursors, step over AC, model preview, pin list
  { name: 'insp-funcgen', steps: [ev(d => window.__bs.openDocJson(d, 'funcgen.bsc'), one('vfunc', 'square', { freq: 1000, vpp: 5, duty: 0.3 })), wait(900), warm(0.002), select(['X1']), wait(1200)], clip: inspClip },
  { name: 'insp-sine', steps: [ev(d => window.__bs.openDocJson(d, 'sine.bsc'), one('vsin', undefined, { amp: 2, freq: 1000, offset: 1 })), wait(900), warm(0.002), select(['X1']), wait(1200)], clip: inspClip },
  { name: 'insp-pwl', steps: [ev(d => window.__bs.openDocJson(d, 'pwl.bsc'), one('vpwl', undefined, { points: [[0, 0], [1e-3, 5], [2e-3, 5], [3e-3, 0]] })), wait(900), warm(0.002), select(['X1']), wait(1200),
    ev(() => { [...document.querySelectorAll('.insp label')].find(l => l.textContent.includes('Repeat the points'))?.querySelector('input')?.click(); }), wait(800), ev(() => { const m = document.querySelector('.meas-panel'); if (m) m.style.display = 'none'; }), wait(500), ev((t, b) => { const e = [...document.querySelectorAll('.insp .insp-lab, .insp label, .insp .fg-sum')].find(x => x.textContent.trim().startsWith(t)); e?.scrollIntoView({ block: b }); }, 'After the last', 'end'), wait(500)], clip: inspClip },
  { name: 'insp-wire', steps: [ev(d => window.__bs.openDocJson(d, 'wire.bsc'), wireDoc()), wait(900), warm(0.002), select(['X1']), wait(1200)], clip: inspClip },
  { name: 'insp-pot', steps: [ev(d => window.__bs.openDocJson(d, 'pot.bsc'), potDoc()), wait(900), warm(0.01), select(['P1']), wait(1200)], clip: inspClip },
  { name: 'tline-coax', steps: [warm(0.02), ev(() => window.__bs.addTline('tline', 'coax')), wait(1200)], clip: inspClip },
  { name: 'scope-stats', steps: [...ex(HP), warm(0.02), run('view.scope'), wait(800), async page => { await page.mouse.click(780, Math.round(H * 0.84), { button: 'right' }); await sleep(500); }, clickText('Display$'), clickText('Show stats'), wait(1500)], clip: page => page.evaluate(() => ({ x: 280, y: Math.round(innerHeight * 0.66), width: 1040, height: Math.round(innerHeight * 0.34) - 26 })) },
  { name: 'analysis-cursors', steps: [...ex(HP), warm(0.01), ...analysis('tran', { stop: '5m' }), clickText('^Cursors$', 'button'), wait(1200)] },
  // paused scope: the master Go to bar under the scopes, playhead in the middle of the history
  { name: 'scope-scrub', steps: [...ex(HP), warm(0.02), dock('none'), run('view.scope'), wait(1500), pause, wait(600), async page => {
    await page.evaluate(() => { const r = document.querySelector('.scope-scrub .ws-r'); if (!r) return; const mid = (Number(r.min) * 0.4 + Number(r.max) * 0.6); r.value = String(mid); r.dispatchEvent(new Event('input', { bubbles: true })); });
    await sleep(600);
  }], clip: page => page.evaluate(() => ({ x: 280, y: Math.round(innerHeight * 0.62), width: 1040, height: Math.round(innerHeight * 0.38) - 26 })) },
  // Analysis view: Go to a time, the playhead with every trace's value
  { name: 'analysis-goto', steps: [...ex(HP), warm(0.01), ...analysis('tran', { stop: '5m' }), async page => {
    await page.click('#ws-time', { clickCount: 3 }); await page.type('#ws-time', '2.5m'); await page.keyboard.press('Enter'); await sleep(800);
  }] },
  { name: 'analysis-step-ac', steps: [...ex(HP), ev(() => { const c = window.__bs.firstPartOfType(['cap']); window.__bs.setAnalysisParam('step', 'param', c + '.c'); window.__bs.setAnalysisParam('step', 'values', '10n, 22n, 47n, 100n'); window.__bs.setAnalysisParam('step', 'base', 'ac'); }), ...analysis('step')] },
  { name: 'model-preview', steps: [...ex(HP), pause, ev(() => { const u = window.__bs.firstPartOfType(['opamp']); if (u) window.__bs.model(u, 'library'); }), wait(2500), async page => {
    const inp = await page.$('.modal input[type=search], .modal input'); if (inp) { await inp.click(); await page.keyboard.type('TLV9062'); await sleep(2500); }
    await page.evaluate(() => { const r = [...document.querySelectorAll('.modal li, .modal [role=option], .modal .row, .modal tr')].find(x => /TLV9062/i.test(x.textContent || '')); r?.click(); }); await sleep(1200); }] },
  { name: 'symbol-pins', steps: [pause, run('tools.symbolEditor'), wait(1200), async page => {
    const ta = await page.$('textarea'); if (ta) { await ta.click(); await page.keyboard.type('1 VIN in\n2 GND gnd\n3 EN in\n4 NC nc\n5 VOUT out'); }
    await sleep(300); }, clickText('Auto-place pins'), wait(900)] },
  // ---- third edition: ground domains, document tabs, per-tab analysis results, the empty scope
  { name: 'iso-menu', steps: [...ex('interface/isolated-grounds-transformer-opto.bsc'), wait(1500), pause, rightClickPart('GNDI1'), wait(500)], clip: clipSel('.bs-menu', 40) },
  { name: 'tabs-list', steps: [...ex('filters/rc-low-pass.bsc'), touch, ...ex('filters/active-high-pass.bsc'), touch, ...ex('basics/voltage-divider.bsc'), touch, key('n', 'Control'), wait(600), addR, key('n', 'Control'), wait(600), addR,
    wait(9000), ev(() => document.querySelector('.dt-list')?.click()), wait(600)], clip: page => page.evaluate(() => { const r = document.querySelector('.doctabs').getBoundingClientRect(), m = document.querySelector('.dt-menu')?.getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: (m ? m.bottom : r.bottom) - r.top + 10 }; }) },
  { name: 'analysis-edited', steps: [...ex(HP), warm(0.01), ...analysis('ac'), ev(() => { const r = window.__bs.firstPartOfType(['res']); window.__bsState.C.applyOps({ op: 'set', id: r, key: 'r', value: 2200 }, 'user', { summary: 'Changed a resistor' }); }), wait(1200)] },
  { name: 'analysis-notrun', steps: [...ex(HP), warm(0.01), ...analysis('ac'), run('analysis.show.fft'), wait(1200)] },
  { name: 'scope-empty', steps: [key('n', 'Control'), wait(800), run('view.scope'), wait(800)], clip: page => page.evaluate(() => ({ x: 280, y: Math.round(innerHeight * 0.62), width: 1000, height: Math.round(innerHeight * 0.38) - 26 })) },
  // ---- fourth edition: the MCU language, the new inspector, probe tags
  { name: 'mcu-code', steps: [...ex('digital-control/mcu-pot-pwm-fan.bsc'), pause, select(['U1']), wait(800), ev(() => { [...document.querySelectorAll('.insp-tabs button')].find(x => x.textContent === 'Code')?.click(); }), wait(900)], clip: codeClip },
  { name: 'mcu-code-syntax', steps: [...ex('digital-control/mcu-blink.bsc'), pause, select(['U1']), wait(800), ev(() => { [...document.querySelectorAll('.insp-tabs button')].find(x => x.textContent === 'Code')?.click(); }), wait(600),
    ev(() => { const d = document.querySelector('details.code-ref'); d?.setAttribute('open', ''); d?.scrollIntoView({ block: 'end' }); }), wait(700)], clip: codeClip },
  { name: 'mcu-code-error', steps: [...ex('digital-control/mcu-blink.bsc'), pause, select(['U1']), wait(800), ev(() => { [...document.querySelectorAll('.insp-tabs button')].find(x => x.textContent === 'Code')?.click(); }), wait(600),
    ev(() => window.__bsState.C.applyOps([{ op: 'set', id: 'U1', key: 'code', value: '# Blink\npin LED out\n\nloop\n  LED toggle\n  wait 500\nend\n' }], 'user', { summary: 'Edited U1 code' })), wait(1200)], clip: codeClip },
  { name: 'mcu-symbol', steps: [...ex('digital-control/mcu-i2c-oled.bsc'), warm(0.01), pause, select(['U1']), wait(800)], clip: page => page.evaluate(() => { const e = window.__bsEditor, r = e.canvas.getBoundingClientRect(), p = window.__bsState.C.doc.peek().parts.find(x => x.id === 'U1'); const xs = p.pins.map(q => r.left + e.ox + q[0] * 20 * e.scale), ys = p.pins.map(q => r.top + e.oy + q[1] * 20 * e.scale); const x = Math.max(r.left, Math.min(...xs) - 120), y = Math.max(r.top, Math.min(...ys) - 90); return { x, y, width: Math.min(r.right, Math.max(...xs) + 260) - x, height: Math.min(r.bottom, Math.max(...ys) + 90) - y }; }) },
  { name: 'mcu-blink-run', steps: [...ex('digital-control/mcu-blink.bsc'), warm(0.2), wait(500)] },
  { name: 'mcu-uart-run', steps: [...ex('digital-control/mcu-uart-two-mcus.bsc'), warm(0.1), dock('console'), wait(1500)] },
  { name: 'mcu-warn-float', steps: [...ex('digital-control/mcu-button-led.bsc'),
    ev(() => window.__bsState.C.applyOps([{ op: 'set', id: 'U1', key: 'code', value: '# Button to LED, no pull-up\npin BTN in\npin LED out\n\nloop\n  if BTN is low\n    LED on\n  else\n    LED off\n  end\n  wait 10ms\nend\n' }], 'user', { summary: 'Edited U1 code' })), wait(500), warm(0.02), dock('diagnostics'), wait(1500)] },
  { name: 'mcu-warn-i2c', steps: [...ex('digital-control/mcu-i2c-oled.bsc'),
    ev(() => window.__bsState.C.applyOps([{ op: 'del', ids: ['R1', 'R2'] }], 'user', { summary: 'Removed the pull-ups' })), wait(500), warm(0.02), dock('diagnostics'), wait(1500)] },
  { name: 'insp-presets', steps: [...ex(HP), warm(0.01), ev(() => { const r = window.__bs.firstPartOfType(['res']); window.__bs.select([r]); }), wait(1000), pause,
    async page => { await page.click('button.pi-pre'); await sleep(700); }] },
  { name: 'insp-battery', steps: [ev(d => window.__bs.openDocJson(d, 'battery.bsc'), one('battery', 'liion', { cells: 1 })), wait(900), warm(0.002), select(['X1']), wait(1200)], clip: inspClip },
  { name: 'probe-tags', steps: [...ex(HP), warm(0.03), ev(() => { const C = window.__bsState.C; for (const p of C.doc.peek().probes) C.applyOps({ op: 'set', id: C.probeId(p), key: 'value', value: true }, 'user', { summary: 'value on' }); }), warm(0.04), wait(800)], clip: clipSel('main.canvas', 0, 600) },
  // ---- fifth edition: the Console input bar for a USB-UART bridge, the table editors of the filter and the state machine, PWL repeat
  { name: 'console-send', steps: [page => page.evaluate(uartCircuit, UART_CODE), wait(900), dock('console'), wait(500), async page => {
      await page.evaluate(() => window.__bsState.S.play());
      await page.waitForFunction(() => window.__bsState.S.time.peek() >= 0.0045, { timeout: 60000, polling: 250 }).catch(() => {});
      await sleep(400);
      await page.click('.con-send input'); await page.keyboard.type('hi'); await page.keyboard.press('Enter');
      const t1 = await page.evaluate(() => window.__bsState.S.time.peek());
      await page.waitForFunction(t => window.__bsState.S.time.peek() >= t + 0.0030, { timeout: 60000, polling: 250 }, t1).catch(() => {});
      await sleep(700);
    }], clip: page => page.evaluate(() => { const c = document.querySelector('.con-wrap')?.getBoundingClientRect(); const r = c ?? document.querySelector('.console').getBoundingClientRect(); return { x: r.left, y: Math.max(0, r.top - 34), width: r.width, height: r.height + 34 }; }) },
  { name: 'insp-fsm', steps: [...ex('mixed-signal/fsm-traffic-light.bsc'), pause, select(['U1']), wait(1200), ev(() => { const m = document.querySelector('.meas-panel'); if (m) m.style.display = 'none'; }), wait(500), ev((t, b) => { const e = [...document.querySelectorAll('.insp .insp-lab, .insp label, .insp .fg-sum')].find(x => x.textContent.trim().startsWith(t)); e?.scrollIntoView({ block: b }); }, 'States', 'start'), wait(500)], clip: inspClip },
  { name: 'insp-filter', steps: [...ex('control-systems/iir-low-pass-filter-block.bsc'), pause, select(['U1']), wait(1200), ev(() => { const m = document.querySelector('.meas-panel'); if (m) m.style.display = 'none'; }), wait(500)], clip: inspClip },
  ...SEQS,
  ...makeScenes({ ev, wait, sleep, ex, pause, run, key, dock, warm, analysis, clipSel, clipBox, HP, RC_DOC, select, outDir }),
];
const UART_CODE = 'bus U uart TX RX 115200\nwait 1ms\nsend U "hello from the MCU" 10\nwhen U gets\n  print "got" U.byte\nend\n';
async function uartCircuit(code) {
  const { C } = window.__bsState;
  C.openDoc(JSON.stringify({ bsc: 1, name: 'usb-uart', sim: { dt: 1e-6, speed: 0.01 }, parts: [], wires: [], labels: [], probes: [] }), 'usb-uart.bsc');
  await new Promise(r => setTimeout(r, 300));
  C.applyOps([
    { op: 'add', part: { id: 'V1', type: 'vdc', at: [2, 4], p: { v: 3.3 } } },
    { op: 'add', part: { id: 'UM', type: 'mcu', at: [20, 10], p: { code } } },
    { op: 'add', part: { id: 'UB', type: 'chip', variant: 'usb_uart', at: [50, 10], p: { baud: 115200 } } },
  ]);
  await new Promise(r => setTimeout(r, 300));
  const pins = Object.fromEntries(C.doc.peek().parts.map(p => [p.id, p.pins]));
  const L = (name, at) => ({ op: 'label', name, at });
  C.applyOps([L('3V3', pins.V1[0]), L('0', pins.V1[1]), L('3V3', pins.UM[0]), L('0', pins.UM[1]), L('M2B', pins.UM[2]), L('B2M', pins.UM[3]),
    L('0', pins.UB[0]), L('B2M', pins.UB[1]), L('M2B', pins.UB[2]), L('3V3', pins.UB[3]), L('3V3', pins.UB[15])]);
  C.applyOps([{ op: 'add', part: { id: 'G1', type: 'gnd', at: [2, 12] } }]);
  const g = C.doc.peek().parts.find(p => p.id === 'G1').pins[0];
  C.applyOps([{ op: 'label', name: '0', at: g }]);
}
// a one-part circuit: the part X1 across a load, for inspector pictures
function one(type, variant, p) {
  return { bsc: 1, name: type, sim: { dt: 1e-6, speed: 0.001, vRange: 10 }, parts: [
    { id: 'X1', type, ...(variant ? { variant } : {}), pins: [[10, 6], [10, 14]], p },
    { id: 'R1', type: 'res', pins: [[16, 6], [16, 14]], p: { r: 1000 } }, { id: 'GND', type: 'gnd', pins: [[10, 14]] }],
    wires: [[10, 6, 16, 6], [10, 14, 16, 14]], labels: [], probes: [{ label: 'V X1', kind: 'v', at: [10, 6] }] };
}
function wireDoc() { return { bsc: 1, name: 'wire', sim: { dt: 1e-6, speed: 0.01, vRange: 13 }, parts: [
  { id: 'V1', type: 'vdc', pins: [[4, 4], [4, 14]], p: { v: 12 } }, { id: 'X1', type: 'wireseg', pins: [[8, 4], [16, 4]], p: { len: 2, mm2: 1.5 } },
  { id: 'R1', type: 'res', pins: [[20, 4], [20, 14]], p: { r: 4 } }, { id: 'GND', type: 'gnd', pins: [[4, 14]] }],
  wires: [[4, 4, 8, 4], [16, 4, 20, 4], [4, 14, 20, 14]], labels: [], probes: [] }; }
function potDoc() { return { bsc: 1, name: 'pot', sim: { dt: 1e-6, speed: 0.01, vRange: 10 }, parts: [
  { id: 'V1', type: 'vdc', pins: [[4, 4], [4, 14]], p: { v: 10 } },
  { id: 'P1', type: 'pot', pins: [[12, 4], [12, 14], [14, 9]], p: { r: 10000, pos: 0.3 } },
  { id: 'R1', type: 'res', pins: [[20, 9], [20, 14]], p: { r: 100000 } }, { id: 'GND', type: 'gnd', pins: [[4, 14]] }],
  wires: [[4, 4, 12, 4], [4, 14, 12, 14], [14, 9, 20, 9], [12, 14, 20, 14]], labels: [], probes: [] }; }

async function regions(page) {
  return page.evaluate(() => {
    const box = el => { if (!el) return null; const r = el.getBoundingClientRect(); return r.width && r.height ? { x: r.left, y: r.top, w: r.width, h: r.height } : null; };
    const q = s => document.querySelector(s);
    const tabsRow = [...document.querySelectorAll('button, [role=tab]')].find(b => /^Scope$/.test(b.innerText?.trim() ?? '') && b.getBoundingClientRect().top > innerHeight * 0.5);
    let dockEl = tabsRow; while (dockEl && dockEl.parentElement && dockEl.getBoundingClientRect().height < 150) dockEl = dockEl.parentElement;
    const status = [...document.querySelectorAll('footer, .status, .statusbar, [class*=status]')].map(box).filter(b => b && b.y > innerHeight - 40 && b.w > innerWidth * 0.6)[0] ?? { x: 0, y: innerHeight - 26, w: innerWidth, h: 26 };
    return {
      menu: box(q('nav.menu')), viewsw: box(q('.viewsw')), toolbar: box(q('div.tool')), simgrp: box(q('.simgrp')), library: box(q('aside.lib')),
      canvas: box(q('main.canvas')), inspector: box(q('.insp-panel')), measurements: box(q('.meas-panel')), dock: box(dockEl), status,
    };
  });
}

async function main() {
  const browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ['--font-render-hinting=none'] });
  const meta = existsSync(path.join(outDir, 'meta.json')) ? JSON.parse(readFileSync(path.join(outDir, 'meta.json'), 'utf8')) : {};
  meta.failed = []; meta.taken = meta.taken ?? {};
  try {
    for (const sc of SCENES) {
      if (only && !sc.name.includes(only)) continue;
      // a fresh profile per scene: theme and language choices must not leak into the next picture
      const ctx = await (browser.createBrowserContext ?? browser.createIncognitoBrowserContext).call(browser);
      const page = await ctx.newPage();
      const errs = [];
      page.on('pageerror', e => errs.push(e.message));
      page.on('dialog', d => d.dismiss().catch(() => {}));
      await page.setViewport({ width: W, height: H, deviceScaleFactor: 1.5 });
      try {
        await page.goto(URL0 + '?e2e=1', { waitUntil: 'load', timeout: 60000 });
        await page.evaluate(() => document.fonts.ready);
        await page.waitForFunction(() => !!window.__bs && !!window.__bsEditor, { timeout: 30000 });
        await sleep(1200);
        if (sc.seq) {
          const snap = async (name, clipFn) => {
            const clip = clipFn ? await clipFn(page) : null;
            await page.screenshot({ path: path.join(outDir, name + '.jpg'), type: 'jpeg', quality: 88, ...(clip ? { clip } : {}) });
            meta.taken[name] = { w: Math.round(clip?.width ?? W), h: Math.round(clip?.height ?? H), errors: errs.slice(0, 3) };
            console.log(`✓ ${name}${clip ? ' (clip)' : ''}`);
          };
          await sc.seq(page, snap);
          await page.close(); await ctx.close().catch(() => {});
          continue;
        }
        for (const st of sc.steps) await st(page);
        if (sc.regions) meta.regions = await regions(page);
        if (sc.name === 'window') meta.commands = await page.evaluate(() => window.__bs.commands());
        let clip = sc.clip ? await sc.clip(page) : null;
        if (sc.clip && !clip && !sc.fallbackFull) throw new Error('clip target not found');
        const file = path.join(outDir, sc.name + '.jpg');
        await page.screenshot({ path: file, type: 'jpeg', quality: 88, ...(clip ? { clip } : {}) });
        meta.taken[sc.name] = { w: Math.round((clip?.width ?? W)), h: Math.round((clip?.height ?? H)), errors: errs.slice(0, 3) };
        console.log(`✓ ${sc.name}${clip ? ' (clip)' : ''}${errs.length ? '  page errors: ' + errs.join('; ').slice(0, 200) : ''}`);
      } catch (e) { meta.failed.push({ name: sc.name, error: String(e.message).slice(0, 300) }); console.log(`! ${sc.name}: ${e.message}`); }
      await page.close(); await ctx.close().catch(() => {});
    }
  } finally { await browser.close(); }
  meta.examples = readdirSync(path.join(root, 'examples'), { withFileTypes: true }).filter(d => d.isDirectory())
    .map(d => ({ category: d.name, files: readdirSync(path.join(root, 'examples', d.name)).filter(f => f.endsWith('.bsc')) }));
  writeFileSync(path.join(outDir, 'meta.json'), JSON.stringify(meta, null, 1));
  console.log(`\n${Object.keys(meta.taken).length} shots, ${meta.failed.length} failed`);
}
main().catch(e => { console.error(e); process.exit(2); });
