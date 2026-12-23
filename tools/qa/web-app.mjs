// QA of the hosted web build (npm run build:web): serve ui/dist-web (npx vite preview --outDir dist-web --port 4321) and
//   node tools/qa/web-app.mjs --url http://localhost:4321/ [--out <folder for screenshots>]
// Checks: the library finds parts of open and vendor sources, an example whose vendor chip has our generic model opens
// without a warning, one whose chip has none carries the badge, the message on open and the notice in Diagnostics, a placed open-source part runs in the live view and in Simulate, the
// About dialog links the notices page, no console errors, no failed requests (404 included) for the catalog.
import path from 'node:path';
import { mkdirSync, writeFileSync } from 'node:fs';
import { launch, sleep, opt, OUT } from './lib.mjs';

const url = opt('--url', 'http://localhost:4321/');
const shots = opt('--out', path.join(OUT, 'web-app'));
mkdirSync(shots, { recursive: true });
const { browser, page, boot, ev, takeErrors } = await launch({ width: 1600, height: 1000 });
const bad = [];
const reqs = [];
page.on('response', r => { const u = r.url(); if (u.startsWith(url)) { reqs.push([r.status(), u.slice(url.length)]); if (r.status() >= 400) bad.push(`${r.status()} ${u.slice(url.length)}`); } });
page.on('requestfailed', r => bad.push(`failed ${r.url()}`));
const shot = async name => { const p = path.join(shots, name + '.png'); await page.screenshot({ path: p }); console.log('shot', p); return p; };
let failed = 0;
const check = (ok, msg) => { console.log(`${ok ? 'PASS' : 'FAIL'}  ${msg}`); if (!ok) failed++; };

await boot('', url);
check(await ev(() => !!document.querySelector('canvas')), 'the editor canvas is there');
await page.evaluate(async () => { await window.__bsLib.loadCatalog(); await window.__bsLib.ensureAll(); });
const total = await ev(() => window.__bsLib.models.peek().length);
console.log('models in the web catalog:', total);
// 1.3.0: every catalog row ships (the vendor model text does not), so the library lists what the web build counted
const shipped = await ev(async () => (await (await fetch('/catalog/web-models.json')).json()).ids.length);
check(shipped > 150000 && total >= shipped, `the library lists the whole catalog (${total} of ${shipped} models)`);
const kinds = await ev(() => { const k = {}; for (const m of window.__bsLib.models.peek()) k[m.dialect === 'BSPART' ? 'BSPART' : m.kind] = (k[m.dialect === 'BSPART' ? 'BSPART' : m.kind] || 0) + 1; return k; });
console.log(JSON.stringify(kinds));
await shot('01-app-start');

// ---- library search: a part of an open source, and a vendor part
const search = async q => { await ev(q => { window.__bsLib.query.value = q; }, q); await sleep(500); };
const sel = await ev(() => { const el = document.querySelector('input[type=search], input[placeholder*="Search"], input[aria-label*="earch"]'); return el ? el.outerHTML.slice(0, 160) : null; });
console.log('search input:', sel);
const openSource = await ev(() => { const m = window.__bsLib.models.peek().find(x => x.id && x.origin && /^gh-/.test(x.origin) && x.kind === 'nmos'); return m ? { mpn: m.mpn, origin: m.origin, id: m.id } : null; });
console.log('open-source model:', JSON.stringify(openSource));
if (openSource) { await search(openSource.mpn); await shot('02-library-open-source-part'); check(await ev(q => window.__bsLib.filterModels ? window.__bsLib.filterModels(q, null, ['All']).length > 0 : true, openSource.mpn), `search finds ${openSource.mpn}`); }
// 1.3.0: the web app lists the whole catalog, so a vendor part is found, and only a name nobody has shows the note
await search('TPS54160');
check(await ev(() => /TPS54160/i.test([...document.querySelectorAll('.lib-empty')].length ? '' : document.querySelector('aside')?.innerText ?? '')), 'a vendor part search (TPS54160) finds the part');
await shot('03-library-vendor-part');
await search('ZZ99999QQ');
const note = await ev(() => document.querySelector('[data-web-vendor-note]')?.textContent ?? null);
check(!!note, 'a search without a match shows the note with the Part Wizard button');
await shot('03b-library-no-match');
if (note) { await page.click('[data-web-wizard]'); await sleep(800); check(await ev(() => !!document.querySelector('[role=dialog]')), 'the Part Wizard opens from the note'); await shot('04-part-wizard'); await page.keyboard.press('Escape'); await sleep(300); }

// ---- examples with a vendor chip: one that runs on our generic model, one that has none in the web app
const openEx = async query => {
  await page.keyboard.press('Escape');
  await page.evaluate(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true })));
  await sleep(900);
  await ev(() => { const i = document.querySelector('.ex input'); if (i) { i.focus(); } });
  await page.keyboard.type(query);
  await sleep(500);
  const badge = await ev(() => !!document.querySelector('.ex-item [data-ex-vendor]'));
  await shot(`05-examples-${query.split(' ')[0]}`);
  await page.keyboard.press('Enter');
  await sleep(3000);
  await shot(`06-example-${query.split(' ')[0]}`);
  return { badge, name: await ev(() => window.__bsState.C.doc.peek().name),
    toast: await ev(() => document.body.innerText.includes("vendor model isn't included in the web app")),
    diag: await ev(() => window.__bsState.S.diags.peek().filter(d => /^W_WEB_/.test(d.code)).map(d => `${d.code} ${d.parts.join(',')}: ${d.message}`)) };
};
const own = await openEx('uc3843 flyback');
check(/UC3843/.test(own.name) && !own.badge && !own.toast && !own.diag.length, `an example that runs on our generic model carries no vendor warning ${JSON.stringify(own)}`);
const none = await openEx('tps54160');
check(/TPS54160/.test(none.name) && none.badge, 'the example list shows the "needs a vendor model" badge');
check(none.toast, 'opening the example says the vendor model is not included');
console.log(JSON.stringify(none.diag, null, 1));
check(none.diag.length >= 1, 'Diagnostics lists the vendor-model notice for the part(s)');
const engineE = await ev(() => window.__bsState.S.diags.peek().filter(d => d.code === 'E_MODEL').length);
check(engineE === 0, 'no contradicting engine E_MODEL ("Simulate runs it in ngspice") for those parts');

// Diagnostics panel with the notice
await ev(() => { window.__bs.run && window.__bs.run('view.diagnostics'); });
await page.evaluate(() => { const b = [...document.querySelectorAll('button,[role=tab]')].find(x => x.textContent?.trim().startsWith('Diagnostics')); b?.click(); });
await sleep(700);
await shot('07-diagnostics-vendor-notice');
check(await ev(() => document.body.innerText.includes('Open Part Wizard')), 'Diagnostics offers "Open Part Wizard" for the vendor-model notice');

// ---- an open-source part, placed and run: live view and Simulate
await ev(() => { const { C, S } = window.__bsState; S.pause(); C.newDoc(); });
const placed = await page.evaluate(async () => {
  const L = window.__bsLib, { C } = window.__bsState;
  // a model of an open source with a live-view fit (model-params) of class exact
  const params = await (await fetch('/catalog/model-params/nmos.json')).json();
  const id = Object.keys(params.models).find(k => params.models[k].class === 'exact');
  const m = L.models.peek().find(x => x.id === id);
  const pl = await L.placementOf(m);
  const add = (id, type, at, p, variant) => C.applyOps([{ op: 'add', part: { id, type, at, p, ...(variant ? { variant } : {}) } }], 'user');
  add('VD', 'vdc', [10, 10], { v: 1.8 }); add('VG', 'vdc', [10, 30], { v: 1.5 }); add('RL', 'res', [30, 10], { r: 2000 });
  add('M1', pl.type, [30, 30], { model: m.mpn, ...pl.params }, pl.variant);
  const d = C.doc.peek(); const P = id => d.parts.find(p => p.id === id).pins;
  const lab = (name, pt) => C.applyOps([{ op: 'label', name, at: pt }], 'user');
  lab('VDD', P('VD')[0]); lab('VDD', P('RL')[0]); lab('D', P('RL')[1]); lab('D', P('M1')[0]); lab('G', P('VG')[0]); lab('G', P('M1')[1]);
  for (const pt of [P('VD')[1], P('VG')[1], P('M1')[2], ...(P('M1')[3] ? [P('M1')[3]] : [])]) C.applyOps([{ op: 'add', part: { type: 'gnd', at: pt } }], 'user');
  return { mpn: m.mpn, origin: m.origin, type: pl.type, variant: pl.variant, pins: P('M1'), note: pl.note ?? null };
});
console.log('placed', JSON.stringify(placed));
await ev(() => { const { S } = window.__bsState; S.resume && S.resume(); });
await sleep(2500);
const live = await ev(() => { const S = window.__bsState.S; return { diags: S.diags.peek().map(d => d.code), time: S.simTime?.peek?.() ?? null }; });
console.log('live view', JSON.stringify(live));
check(!live.diags.some(c => /^E_/.test(c) && c !== 'E_UNCONNECTED_PIN'), 'the live view runs without an engine error');
await shot('08-open-source-part-live');
const iLive = await ev(() => { const d = window.__bsState.C.doc.peek(); return d.parts.length; });
const rl = await ev(() => { const S = window.__bsState.S; const f = S.latestFrame?.peek?.() ?? null; return f ? Object.keys(f).slice(0, 5) : null; });
console.log('parts', iLive, 'frame keys', JSON.stringify(rl));
check(!placed.note || !/no live-view parameters/.test(placed.note), 'the placed open-source part has live-view parameters (a fit ships with it)');
await ev(async () => { await window.__bs.runAnalysis('tran'); });
await sleep(2500);
const an = await ev(() => window.__bs.analysis());
console.log('simulate', JSON.stringify(an).slice(0, 200));
check(an.error == null && an.kind === 'tran', 'Simulate (transient) of the open-source part finishes without an error');
await shot('09-open-source-part-simulate');

// ---- About and the notices page
await ev(() => window.__bs.run('help.about'));
await sleep(500);
check(await ev(() => !!document.querySelector('[data-about-notices]')), 'About links the licences and notices page');
await shot('10-about');
await page.keyboard.press('Escape');
const np = await page.evaluate(async () => { const r = await fetch('/notices.html'); const t = await r.text(); return { ok: r.ok, ofl: /Open Font License/.test(t), bsd: /Regents of the University of California/.test(t), src: (t.match(/class="src"/g) || []).length }; });
check(np.ok && np.ofl && np.bsd && np.src >= 9, `notices.html lists the fonts, the ngspice BSD notice and ${np.src} model sources`);
const page2 = await browser.newPage(); await page2.setViewport({ width: 1100, height: 900 }); await page2.goto(url + 'notices.html', { waitUntil: 'load' }); await sleep(500);
await page2.screenshot({ path: path.join(shots, '11-notices.png') }); console.log('shot 11-notices'); await page2.close();

// ---- Part Wizard: a user's own model files (a plain one and an encrypted one) attached in the browser

const plain = path.join(shots, 'sample-model.lib'), encf = path.join(shots, 'encrypted-model.lib');
writeFileSync(plain, ['* sample', '.SUBCKT AMP1 IN OUT VCC GND', 'R1 IN OUT 1k', '.ENDS', ''].join('\n'));
writeFileSync(encf, ['* encrypted', '.SUBCKT AMP2 IN OUT VCC GND', '$CDNENCSTART', 'abcdef0123456789', '$CDNENCFINISH', '.ENDS', ''].join('\n'));
await ev(async () => { await window.__bs.wizStart('regulator.ldo', 1); });
let found = false;
for (let s = 1; s <= 8 && !found; s++) {
  await ev(s => window.__bs.wizSet({ step: s }), s);
  await sleep(350);
  found = await ev(() => [...document.querySelectorAll('button')].some(b => b.textContent?.trim() === 'Attach…'));
}
check(found, 'the Part Wizard has a vendor SPICE model step with Attach');
if (found) {
  await shot('12-wizard-spice-step');
  check(await ev(() => !!document.querySelector('[data-web-spice-note]')), 'the wizard says the model text is not stored or run in the web app');
  const attach = async f => { const [chooser] = await Promise.all([page.waitForFileChooser(), page.evaluate(() => [...document.querySelectorAll('button')].find(b => b.textContent?.trim() === 'Attach…').click())]); await chooser.accept([f]); await sleep(700); };
  await attach(plain);
  const st1 = await ev(() => window.__bs.wizState().spice);
  console.log('plain model:', JSON.stringify({ file: st1.file, subckt: st1.subckt, nodes: st1.nodes, encrypted: st1.encrypted }));
  check(st1.subckt === 'AMP1' && st1.nodes.length === 4 && !st1.encrypted, 'a plain .lib: the subcircuit and its 4 nodes are read');
  await attach(encf);
  const st2 = await ev(() => window.__bs.wizState().spice);
  check(st2.encrypted === true, 'an encrypted .lib is detected');
  check(await ev(() => document.body.innerText.includes('This is an encrypted PSpice model. It only runs in the desktop app.')), 'the encrypted message is shown');
  await shot('13-wizard-encrypted-model');
}
console.log('requests', reqs.length, 'bad', JSON.stringify(bad));
check(bad.length === 0, 'no failed or 404 requests');
const errs = takeErrors();
console.log('console errors', JSON.stringify(errs));
check(errs.length === 0, 'no console errors');
await browser.close();
process.exit(failed ? 1 : 0);
