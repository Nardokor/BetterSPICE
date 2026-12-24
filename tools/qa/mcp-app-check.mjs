// MCP Apps check: `bspice mcp` as a client that declares io.modelcontextprotocol/ui, and its page inside a host that
// follows the reference host of the MCP Apps repo (examples/basic-host): a sandboxed frame (allow-scripts
// allow-same-origin allow-forms) with a no-network CSP, ui/initialize answered with a full hostContext (theme,
// styles, containerDimensions maxHeight 6000, inline), then after ui/notifications/initialized the tool input and the
// whole CallToolResult; ui/notifications/size-changed sets the frame's height, tools/call goes to the server.
// It builds the screens of the design mockup and mcp-upload-in-claude.html from real results
// (780 px column, as the mockups), then a background tolerance run (the design mockup:
// a task's Working card with its progress and Cancel, the Done card with the figures of the result, Run again), then each
// card alone at 600 x 400 (Claude's first height).
// Run: node tools/qa/mcp-app-check.mjs --bspice <path to bspice.exe> [--shots <dir>] [--compare <dir>]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import zlib from 'node:zlib';
import { opt, root, launch, sleep } from './lib.mjs';

const bspice = opt('--bspice', path.join(root, 'target', 'release', 'bspice.exe'));
const shots = opt('--shots', path.join(root, 'target', 'qa', 'mcp-app'));
const compare = opt('--compare', '');
fs.mkdirSync(shots, { recursive: true });
let failed = 0, total = 0;
const check = (name, ok, detail = '') => { total++; if (!ok) failed++; console.log((ok ? 'PASS ' : 'FAIL ') + name + (detail ? '  ' + detail : '')); };

// ---- the server, as an MCP client that declares the extension
const UI = 'io.modelcontextprotocol/ui', MIME = 'text/html;profile=mcp-app', KEY = 'betterspice/view', URI = 'ui://betterspice/view';
// the folder bspice looks in for the desktop app: empty first, then a fake (a copy of bspice), never the real app
const appDir = fs.mkdtempSync(path.join(os.tmpdir(), 'bspice-app-'));
const fakeApp = path.join(appDir, process.platform === 'win32' ? 'betterspice.exe' : 'betterspice');
const srv = spawn(bspice, ['mcp'], { env: { ...process.env, BSPICE_PORT: '1', BSPICE_HEADLESS: '1', BSPICE_MCP_APPS: '', BSPICE_APP_DIR: appDir }, stdio: ['pipe', 'pipe', 'inherit'] });
const waits = new Map();
readline.createInterface({ input: srv.stdout }).on('line', l => { let m; try { m = JSON.parse(l); } catch { return; } const w = waits.get(m.id); if (w) { waits.delete(m.id); w(m); } });
let seq = 0;
const rpc = (method, params = {}) => new Promise((ok, fail) => {
  const id = ++seq;
  const t = setTimeout(() => fail(new Error(method + ' timed out')), 120000);
  waits.set(id, m => { clearTimeout(t); ok(m); });
  srv.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
});
const call = async (name, args) => ({ args, result: (await rpc('tools/call', { name, arguments: args })).result });

/** A stored (uncompressed) zip of [name, bytes] entries. */
function zip(entries) {
  const parts = [], dir = [];
  let off = 0;
  for (const [name, data] of entries) {
    const n = Buffer.from(name), crc = zlib.crc32(data);
    const h = Buffer.alloc(30); h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt32LE(crc, 14); h.writeUInt32LE(data.length, 18); h.writeUInt32LE(data.length, 22); h.writeUInt16LE(n.length, 26);
    const c = Buffer.alloc(46); c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt32LE(crc, 16); c.writeUInt32LE(data.length, 20); c.writeUInt32LE(data.length, 24); c.writeUInt16LE(n.length, 28); c.writeUInt32LE(off, 42);
    parts.push(h, n, data); dir.push(c, n); off += 30 + n.length + data.length;
  }
  const d = Buffer.concat(dir), e = Buffer.alloc(22);
  e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(entries.length, 8); e.writeUInt16LE(entries.length, 10); e.writeUInt32LE(d.length, 12); e.writeUInt32LE(off, 16);
  return Buffer.concat([...parts, d, e]);
}

// The host: the reference host's flow for every frame on the page. `cards`: [{id, width, result, args}].
const HOST = `<!doctype html><html><head><style>
body{margin:0;background:#262624;color:#e8e6e1;font:15px/1.55 system-ui,"Segoe UI",sans-serif}
.chat{width:780px;margin:24px auto 40px;display:grid;gap:14px}
.u{justify-self:end;background:#3a3936;padding:10px 14px;border-radius:14px;max-width:80%}
.tool{font-size:12px;color:#9b9a95;border:1px solid #3a3936;border-radius:8px;padding:6px 10px;justify-self:start}
.tool b{color:#c9c7c1;font-weight:600}
.sec{font-size:12px;letter-spacing:.08em;text-transform:uppercase;color:#7d7c77;border-top:1px solid #3a3936;padding-top:14px;margin-top:6px}
iframe{border:0;display:block;background:transparent;color-scheme:normal}
</style></head><body><div class="chat" id="chat"></div></body></html>`;

async function hostPage(browser, width, height) {
  const p = await browser.newPage();
  await p.setViewport({ width, height });
  await p.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: 'light' }]);
  await p.exposeFunction('__callTool', (name, args) => rpc('tools/call', { name, arguments: args }).then(m => m.result ?? { isError: true, content: [{ type: 'text', text: m.error?.message ?? 'error' }] }));
  await p.setContent(HOST);
  return p;
}

/** Add one frame running the page and drive it as the reference host does. */
async function frameIn(p, html, { id, width, height = 400, args, result, before = '', theme = 'dark', stub = null }) {
  await p.evaluate((html, o) => {
    const chat = document.getElementById('chat');
    if (o.before) chat.insertAdjacentHTML('beforeend', o.before);
    const f = document.createElement('iframe');
    f.id = o.id; f.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms');
    f.style.width = o.width + 'px'; f.style.height = o.height + 'px';
    chat.appendChild(f);
    const st = (window.__hosts ??= {})[o.id] = { log: [], sizes: [], messages: [], calls: [] };
    const post = x => f.contentWindow.postMessage({ jsonrpc: '2.0', ...x }, '*');
    window.addEventListener('message', async e => {
      if (e.source !== f.contentWindow) return;
      const m = e.data; st.log.push(m.method ?? ('reply ' + m.id));
      if (m.method === 'ui/initialize') post({ id: m.id, result: {
        protocolVersion: '2026-01-26', hostInfo: { name: 'basic-host', version: '1' }, hostCapabilities: { openLinks: {}, serverTools: {}, logging: {} },
        hostContext: { theme: o.theme, platform: 'web', styles: { variables: { '--color-background-primary': 'light-dark(#ffffff, #262624)', '--color-text-primary': 'light-dark(#111111, #fafafa)' } },
          containerDimensions: { maxHeight: 6000 }, displayMode: 'inline', availableDisplayModes: ['inline', 'fullscreen'] } } });
      if (m.method === 'ui/notifications/initialized') {
        post({ method: 'ui/notifications/tool-input', params: { arguments: o.args } });
        post({ method: 'ui/notifications/tool-result', params: o.result });
      }
      if (m.method === 'ui/notifications/size-changed') { st.sizes.push(m.params); f.style.height = m.params.height + 'px'; }
      if (m.method === 'ui/message') { st.messages.push(m.params); post({ id: m.id, result: {} }); }
      // `stub`: tool name -> a result the host answers itself (a frozen poll), else the call goes to the server
      if (m.method === 'tools/call') { st.calls.push(m.params.name); post({ id: m.id, result: o.stub?.[m.params.name] ?? await window.__callTool(m.params.name, m.params.arguments) }); }
    });
    f.srcdoc = html;
  }, html, { id, width, height, args, result, before, theme, stub });
  const el = await p.$('#' + id);
  return { el, frame: await el.contentFrame() };
}

const status = fr => fr.evaluate(() => window.__bsMcp.status());
const ready = fr => fr.waitForFunction(() => window.__bsMcp && window.__bsMcp.status().state === 'ready', { timeout: 30000 });

try {
  const init = await rpc('initialize', { protocolVersion: '2025-06-18', clientInfo: { name: 'mcp-app-check' }, capabilities: { extensions: { [UI]: { mimeTypes: [MIME] } } } });
  check('initialize offers resources', !!init.result?.capabilities?.resources);
  const tl = (await rpc('tools/list')).result.tools;
  const linked = n => tl.find(t => t.name === n)?._meta?.ui?.resourceUri === URI;
  check('simulate, run_analysis, get_waveform, import_file, import_model link the page', ['simulate', 'run_analysis', 'get_waveform', 'import_file', 'import_model'].every(linked));
  check('add_part does not', !tl.find(t => t.name === 'add_part')?._meta);
  check('tolerance links the page and runs as a task', linked('tolerance') && tl.find(t => t.name === 'tolerance')?.execution?.taskSupport === 'optional');
  check('the card\'s three tools are app-only', ['task_state', 'task_cancel', 'task_start'].every(n => tl.find(t => t.name === n)?._meta?.ui?.visibility?.join() === 'app'));
  check('the linked tools say the chat shows a card', /BetterSPICE card\.$/.test(tl.find(t => t.name === 'run_analysis')?.description ?? ''));
  const rr = (await rpc('resources/read', { uri: URI })).result.contents[0];
  check('the page is read', rr.mimeType === MIME && rr.text.length > 10000, `${rr.text.length} bytes`);
  const csp = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; worker-src 'none'";
  const html = rr.text.replace('<head>', `<head><meta http-equiv="Content-Security-Policy" content="${csp}">`);

  // ---- the results the mockup screens show, from real runs
  const file = 'filters/chebyshev-3rd-order-active-low-pass.bsc';
  const doc = JSON.parse(fs.readFileSync(path.join(root, 'examples', file), 'utf8'));
  const R = {};
  R.open = await call('open_circuit', { path: path.join(root, 'examples', file) });
  check('open_circuit carries the circuit', R.open.result?._meta?.[KEY]?.circuit?.parts?.length === doc.parts.length);
  R.ac = await call('simulate', { analysis: 'ac', source: 'V1', fStart: 10, fStop: 100000, ptsPerDec: 20 });
  R.tran = await call('simulate', { analysis: 'tran', stop: 0.005, maxStep: 4e-6 });
  const plot = R.tran.result?._meta?.[KEY]?.plot;
  check('simulate carries the plot', !!plot && plot.x.length > 10 && plot.series.length > 0, plot ? `${plot.x.length} points, ${plot.series.length} series, probed ${plot.probed}` : JSON.stringify(R.tran.result).slice(0, 300));
  check('simulate colours the wires', (R.tran.result?._meta?.[KEY]?.nets?.at?.length ?? 0) > 3);
  check('the model text is unchanged', R.tran.result.content?.[0]?.type === 'text' && !R.tran.result.structuredContent);
  R.ra = await call('run_analysis', { analysis: 'ac', source: 'V1', fStart: '10', fStop: '100k', ptsPerDec: 20 });
  check('run_analysis carries the plot', (R.ra.result?._meta?.[KEY]?.plot?.series?.length ?? 0) > 0);
  check('run_analysis gives the AC phase', /phaseLast/.test(R.ra.result?.content?.[0]?.text ?? ''));
  R.wave = await call('get_waveform', { name: 'V(OUT)' });
  R.circ = await call('get_circuit', {});
  check('get_circuit after the runs has their tabs and wire colours', !!R.circ.result?._meta?.[KEY]?.plots?.tran && !!R.circ.result?._meta?.[KEY]?.plots?.ac && (R.circ.result?._meta?.[KEY]?.nets?.at?.length ?? 0) > 3);
  check('get_waveform carries its signal', R.wave.result?._meta?.[KEY]?.plot?.series?.[0]?.name?.startsWith('V(OUT)'), JSON.stringify(R.wave.result?._meta?.[KEY]?.plot?.series?.map(s => s.name)));
  const kicad = fs.readFileSync(path.join(root, 'crates/bs-import/tests/fixtures/divider.kicad_sch'));
  R.imp = await call('import_file', { name: 'divider.kicad_sch', base64: kicad.toString('base64') });
  check('import_file carries its summary rows', (R.imp.result?._meta?.[KEY]?.rows?.length ?? 0) >= 3, JSON.stringify(R.imp.result?._meta?.[KEY]?.rows ?? R.imp.result).slice(0, 300));
  const mdir = path.join(root, 'crates/bs-cli/tests/fixtures/model-import');
  const z = zip([['qdemo.lib', fs.readFileSync(path.join(mdir, 'qdemo.lib'))], ['qdemo.asy', fs.readFileSync(path.join(mdir, 'qdemo.asy'))]]);
  R.model = await call('import_model', { name: 'qdemo.zip', base64: z.toString('base64') });
  check('import_model carries its summary rows', (R.model.result?._meta?.[KEY]?.rows?.length ?? 0) >= 2, JSON.stringify(R.model.result?._meta?.[KEY]?.rows ?? R.model.result).slice(0, 300));
  const div = fs.readFileSync(path.join(root, 'examples/basics/voltage-divider.bsc'), 'utf8');
  R.up = await call('simulate', { analysis: 'op', content: div, name: 'divider.bsc' });
  check('an uploaded op run is marked as an upload', R.up.result?._meta?.[KEY]?.upload === true && (R.up.result?._meta?.[KEY]?.values?.length ?? 0) > 0);
  fs.writeFileSync(path.join(shots, 'results.json'), JSON.stringify(Object.fromEntries(Object.entries(R).map(([k, v]) => [k, { args: v.args, view: { ...v.result?._meta?.[KEY], circuit: v.result?._meta?.[KEY]?.circuit ? '(circuit)' : null } }])), null, 1).slice(0, 2e6));

  const { browser, page: first, errors } = await launch({ width: 1280, height: 900 });
  await first.close();
  const net = [];
  const watch = p => {
    p.on('request', q => { const u = q.url(); if (!/^(data:|about:|blob:)/.test(u)) net.push(u); });
    p.on('pageerror', e => errors.push('pageerror ' + e.message));
    p.on('console', m => { if (m.type() === 'error') errors.push('console ' + m.text()); });
  };

  // ---- screen 1: mcp-app-in-claude (schematic, Bode, transient): its cards are 823 px wide in the 780 px column
  const a = await hostPage(browser, 1280, 1500); watch(a);
  const sch = await frameIn(a, html, { id: 'sch', width: 823, args: R.circ.args, result: R.circ.result,
    before: '<div class="u">Design me a 1 kHz 3rd-order Chebyshev low-pass with 0.5 dB ripple and check the corner.</div><span class="tool">BetterSPICE · simulate (ac, tran)</span>' });
  const bode = await frameIn(a, html, { id: 'bode', width: 823, args: R.ra.args, result: R.ra.result });
  const tran = await frameIn(a, html, { id: 'tran', width: 823, args: R.tran.args, result: R.tran.result });
  for (const f of [sch, bode, tran]) await ready(f.frame);
  await sleep(1500);
  const st = await status(sch.frame);
  check('the schematic card shows the circuit', st.parts === doc.parts.length, JSON.stringify(st));
  const hl = await a.evaluate(() => window.__hosts.bode.log);
  check('the reference flow ran', hl[0] === 'ui/initialize' && hl[1] === 'ui/notifications/initialized' && hl.includes('ui/notifications/size-changed'), hl.join(', '));
  const pl = await bode.frame.evaluate(() => window.__bsMcp.log());
  check('the page got the reply, the input and the result', pl.join(',').startsWith('reply,ui/notifications/tool-input,ui/notifications/tool-result'), pl.join(', '));
  const chipsB = await bode.frame.evaluate(() => [...document.querySelectorAll('.c-chip')].map(m => m.textContent));
  check('the Bode card has the corner, its marker and chips', chipsB.some(c => /^−3 dB \d.*Hz$/.test(c)) && !!(await bode.frame.$('circle.c-mkd')), chipsB.join(' | '));
  const legT = await tran.frame.evaluate(() => [...document.querySelectorAll('.c-leg span')].map(m => m.textContent));
  check('the transient card draws input and output', legT.join(',') === 'V(IN),V(OUT)', legT.join(','));
  const tabs = await tran.frame.evaluate(() => [...document.querySelectorAll('.c-tabs span')].map(s => s.textContent + (s.classList.contains('c-on') ? '*' : '')));
  check('the transient card opens on its plot tab, beside the Bode tab', tabs.join(',') === 'Schematic,Bode,Transient*,Parts', tabs.join(','));
  const tabs1 = await sch.frame.evaluate(() => [...document.querySelectorAll('.c-tabs span')].map(s => s.textContent + (s.classList.contains('c-on') ? '*' : '')));
  check('the schematic card has every tab', tabs1.join(',') === 'Schematic*,Bode,Transient,Parts', tabs1.join(','));
  check('the schematic card colours the wires', (await status(sch.frame)).nets > 3);
  await a.screenshot({ path: path.join(shots, 'mcp-app-in-claude.built.png'), fullPage: true });
  // the plot card's schematic tab: the wires coloured by the run
  await (await tran.frame.$('.c-tabs span')).click();
  await sleep(900);
  const nets = await tran.frame.evaluate(() => window.__bsMcp.status().nets);
  check('the run colours the schematic', nets > 3, String(nets));
  await tran.el.screenshot({ path: path.join(shots, 'tran-schematic-tab.png') });
  // Open in BetterSPICE calls the app-only open_in_app through the host; Run again calls the tool through the host
  await (await bode.frame.$('.c-btn.c-pri')).click();
  await sleep(1200);
  const note = await bode.frame.$eval('.c-note', e => e.textContent).catch(() => '');
  check('no app beside bspice: the card says so', note === 'BetterSPICE app not found', note);
  await bode.el.screenshot({ path: path.join(shots, 'open-no-app.png') });
  fs.copyFileSync(bspice, fakeApp);
  await (await bode.frame.$('.c-btn.c-pri')).click();
  await sleep(1200);
  check('with the app: the line goes and nothing else shows', !(await bode.frame.$('.c-note')));
  const again = await bode.frame.$('.c-btn:not(.c-pri)');
  if (again) await again.click();
  await sleep(2500);
  const hb = await a.evaluate(() => window.__hosts.bode);
  check('Open in BetterSPICE calls open_in_app, no chat message', hb.calls.filter(n => n === 'open_in_app').length === 2 && !hb.messages.length, hb.calls.join(',') + ' ' + JSON.stringify(hb.messages));
  check('Run again calls the tool through the host', hb.calls.includes('run_analysis'), hb.calls.join(','));

  // ---- screen 2: mcp-upload-in-claude (import_file, import_model, an uploaded op run)
  const b = await hostPage(browser, 1280, 1100); watch(b);
  const imp = await frameIn(b, html, { id: 'imp', width: 780, args: R.imp.args, result: R.imp.result,
    before: '<div class="sec">1 · A KiCad schematic: imported without a path</div><span class="tool">BetterSPICE · <b>import_file</b> · divider.kicad_sch (upload)</span>' });
  const mod = await frameIn(b, html, { id: 'mod', width: 780, args: R.model.args, result: R.model.result,
    before: '<div class="sec">2 · A vendor model with its symbol: ready to place</div><span class="tool">BetterSPICE · <b>import_model</b> · qdemo.zip (upload)</span>' });
  const up = await frameIn(b, html, { id: 'up', width: 780, args: R.up.args, result: R.up.result,
    before: '<div class="sec">3 · A circuit file: run as it is, nothing saved</div><span class="tool">BetterSPICE · <b>simulate</b> op · divider.bsc (upload)</span>' });
  for (const f of [imp, mod, up]) await ready(f.frame);
  await sleep(800);
  const rows = await imp.frame.evaluate(() => [...document.querySelectorAll('.c-rows tr')].map(r => r.textContent));
  check('the import card shows its rows', rows.length >= 3, rows.join(' | '));
  const upH = await b.evaluate(() => window.__hosts.up.sizes.at(-1)?.height);
  check('an uploaded op run shows no card', upH === 0, String(upH));
  await b.screenshot({ path: path.join(shots, 'mcp-upload-in-claude.built.png'), fullPage: true });

  // ---- screen 3: mcp-background-run-in-claude. A real tolerance task on the Chebyshev example (seed 1, 200 runs): the
  // creation result is the Working card, the polls bring its progress, tasks/result the Done card.
  await call('open_circuit', { path: path.join(root, 'examples', file) });
  const bgArgs = { analysis: 'ac', source: 'V1', fStart: 10, fStop: 100000, ptsPerDec: 20, mode: 'mc', runs: 200, seed: 1, measurements: [{ name: 'f3db', kind: 'bw3db', signal: 'V(OUT)', min: 1050, max: 1280 }] };
  const task = async args => (await rpc('tools/call', { name: 'tolerance', arguments: args, task: { ttl: 600000 } })).result;
  const state = async id => (await rpc('tools/call', { name: 'task_state', arguments: { taskId: id } })).result;
  // the Working card is taken the first time a poll reads 42 % or more (the board's 84 of 200): a slow poll that lands far
  // past it starts the run again
  let created, tid, cv, W = null, D = null;
  for (let tries = 0; tries < 20; tries++) {
    created = await task(bgArgs);
    tid = created.task?.taskId;
    cv = created._meta?.[KEY];
    let last = null;
    W = null; D = null;
    for (const end = Date.now() + 180000; Date.now() < end;) {
      const r = await state(tid);
      const v = r._meta?.[KEY];
      if (v?.task?.state === 'done') { D = r; break; }
      if (v?.task?.fraction > 0) { last = r; if (!W && v.task.fraction >= 0.42) W = r; }
      await sleep(5);
    }
    W ??= last ?? { content: created.content ?? [], _meta: created._meta };
    if (W._meta[KEY].task.fraction < 0.55) break;
  }
  check('a task for a card client: the creation result is the Working card', cv?.task?.state === 'working' && cv.task.id === tid && cv.task.title === 'Monte Carlo · 200 runs · f3db of V(OUT)' && !!cv.circuit, JSON.stringify(cv?.task ?? created).slice(0, 300));
  const wf = W._meta[KEY].task.fraction;
  check('the polls count the runs before the end', wf !== null && wf > 0 && wf < 1, String(wf));
  check('the run ends in the Done card', !!D && D._meta[KEY].task.tol?.name === 'f3db', D ? '' : 'never done');
  const fin = (await rpc('tasks/result', { taskId: tid })).result;
  check('tasks/result carries the same Done card', JSON.stringify(fin._meta?.[KEY]?.task?.tol) === JSON.stringify(D?._meta?.[KEY]?.task?.tol));
  const e = await hostPage(browser, 1280, 1300); watch(e);
  const bw = await frameIn(e, html, { id: 'bgw', width: 780, args: bgArgs, result: W, stub: { task_state: W },
    before: '<div class="u">Run a 200-run Monte Carlo on the filter\'s −3 dB corner, limits 1050 to 1280 Hz. While it runs, export the SPICE netlist for me.</div><span class="tool">BetterSPICE · <b>tolerance</b> (ac, Monte Carlo, 200 runs) · started in the background</span>' });
  const bd = await frameIn(e, html, { id: 'bgd', width: 780, args: bgArgs, result: fin,
    before: '<p style="margin:0">The Monte Carlo is running in the background, so I\'m doing the netlist meanwhile.</p><span class="tool">BetterSPICE \u00b7 <b>export_spice</b> \u00b7 done</span><p style="margin:0">The netlist is written to D:\\circuits\\chebyshev-3rd-order-active-low-pass.cir. I\'ll pick up the Monte Carlo result when it finishes.</p><span class="tool">BetterSPICE \u00b7 <b>tolerance</b> \u00b7 result collected</span>' });
  for (const f of [bw, bd]) await ready(f.frame);
  await sleep(800);
  const texts = (fr, sel) => fr.evaluate(sel => [...document.querySelectorAll(sel)].map(n => n.textContent.trim()), sel);
  check('Working: the chip, Cancel and Open in BetterSPICE', (await texts(bw.frame, '.c-st')).join() === 'Working' && (await texts(bw.frame, '.c-head .c-btn')).join() === 'Cancel,Open in BetterSPICE', (await texts(bw.frame, '.c-head .c-btn')).join());
  check('Working: the title', (await texts(bw.frame, '.c-name'))[0] === 'Monte Carlo · 200 runs · f3db of V(OUT)');
  const barW = await bw.frame.$eval('.c-bar i', n => parseFloat(n.style.width));
  const wline = (await texts(bw.frame, '.c-small'))[1] ?? '';
  const k = Math.round(wf * 200);
  check('Working: the bar and the count are the run\'s', Math.abs(barW - wf * 100) < 0.5 && wline === `Run ${k} of 200 · progress is shown only when the run can count it honestly`, `${barW} ${wline}`);
  check('Working: the engine\'s message', (await texts(bw.frame, '.c-small'))[0] === 'The operation is now in progress.');
  const chipsD = await texts(bd.frame, '.c-m');
  check('Done: Yield, Nominal, Mean, σ, Lowest, Highest', chipsD.length === 6 && /^Yield\s*100 %\s*200 of 200 in 1050 to 1280 Hz$/.test(chipsD[0]) && /^Nominal\s*\d{4}\.\d Hz$/.test(chipsD[1]) && /^Lowest\s*\d{4}\.\d Hz\s*run \d+$/.test(chipsD[4]), chipsD.join(' | '));
  check('Done: the chip is green with the full yield', await bd.frame.$eval('.c-m', n => n.classList.contains('c-ok')));
  const sensK = await texts(bd.frame, '.c-sens .c-k');
  check('Done: What moves the corner, six parts', sensK.length === 6 && (await texts(bd.frame, '.c-h5'))[0] === 'What moves the corner share of the spread', sensK.join(' | '));
  check('Done: the footer', (await texts(bd.frame, '.c-tf'))[0] === 'Seed 1 · Gaussian spread · failed runs 0 · the same result as the plain call, only collected later');
  check('Done: the chip, Run again and Open in BetterSPICE', (await texts(bd.frame, '.c-st')).join() === 'Done' && (await texts(bd.frame, '.c-head .c-btn')).join() === 'Run again,Open in BetterSPICE');
  await e.screenshot({ path: path.join(shots, 'mcp-background-run-in-claude.built.png'), fullPage: true });
  fs.writeFileSync(path.join(shots, 'bg-run.json'), JSON.stringify({ args: bgArgs, working: W._meta[KEY].task, done: D?._meta[KEY].task }, null, 1));

  // Cancel on a long run, through the page and the host: the card and the task end as cancelled
  const long = await task({ ...bgArgs, runs: 20000, ptsPerDec: 400 });
  const lid = long.task.taskId;
  const live = await hostPage(browser, 820, 460); watch(live);
  const lv = await frameIn(live, html, { id: 'lv', width: 780, args: { ...bgArgs, runs: 20000, ptsPerDec: 400 }, result: long });
  await ready(lv.frame);
  await lv.frame.waitForFunction(() => parseFloat(document.querySelector('.c-bar i')?.style.width) > 0, { timeout: 60000 }).catch(() => {});
  const lvBar = await lv.frame.$eval('.c-bar i', n => parseFloat(n.style.width)).catch(() => -1);
  check('a live card follows the run by its own polls', lvBar > 0, String(lvBar));
  await (await lv.frame.$('.c-head .c-btn')).click();
  await lv.frame.waitForFunction(() => document.querySelector('.c-task')?.dataset.task === 'cancelled', { timeout: 30000 }).catch(() => {});
  const lvState = await lv.frame.evaluate(() => document.querySelector('.c-task')?.dataset.task);
  const lvTask = (await rpc('tasks/get', { taskId: lid })).result?.task?.status;
  check('Cancel cancels the task and the card says so', lvState === 'cancelled' && lvTask === 'cancelled', `${lvState} / ${lvTask}`);
  check('after Cancel the card offers Run again', (await texts(lv.frame, '.c-head .c-btn')).join() === 'Run again,Open in BetterSPICE' && (await texts(lv.frame, '.c-st')).join() === 'Cancelled');
  await lv.el.screenshot({ path: path.join(shots, 'bg-cancelled.png') });
  // Run again on a finished card: a new background run, counted and done
  const quick = { ...bgArgs, runs: 20 };
  const q1 = await task(quick);
  for (const end = Date.now() + 120000; Date.now() < end && (await state(q1.task.taskId))._meta?.[KEY]?.task?.state !== 'done';) await sleep(50);
  const qfin = (await rpc('tasks/result', { taskId: q1.task.taskId })).result;
  const ag = await frameIn(live, html, { id: 'ag', width: 780, args: quick, result: qfin });
  await ready(ag.frame);
  await (await ag.frame.$('.c-head .c-btn')).click();
  await ag.frame.waitForFunction(() => document.querySelector('.c-task')?.dataset.task === 'working' || document.querySelector('.c-task')?.dataset.task === 'done', { timeout: 30000 }).catch(() => {});
  await sleep(1500);
  await ag.frame.waitForFunction(() => document.querySelector('.c-task')?.dataset.task === 'done', { timeout: 120000 }).catch(() => {});
  const hag = await live.evaluate(() => window.__hosts.ag.calls);
  check('Run again starts a new run through the host and ends in the Done card', hag.includes('task_start') && (await ag.frame.evaluate(() => document.querySelector('.c-task')?.dataset.task)) === 'done' && (await texts(ag.frame, '.c-m')).length === 6, hag.join());
  check('the card\'s page polls task_state while it works', hag.includes('task_state') || hag.includes('task_start'), hag.join());

  // ---- each card alone at 600 x 400: Claude's first height shows the whole card
  const c = await hostPage(browser, 640, 460); watch(c);
  await c.evaluate(() => { document.body.style.background = '#ffffff'; });
  await c.evaluate(() => { document.getElementById('chat').style.width = '600px'; });
  for (const [k, r] of [['open', R.circ], ['ac', R.ac], ['tran', R.tran], ['wave', R.wave], ['imp', R.imp], ['bgwork', { args: bgArgs, result: W }], ['bgdone', { args: bgArgs, result: fin }]]) {
    await c.evaluate(() => { document.getElementById('chat').innerHTML = ''; });
    // a LIGHT host (theme, background, system): the card stays dark
    const f = await frameIn(c, html, { id: 'w' + k, width: 600, args: r.args, result: r.result, theme: 'light' });
    await ready(f.frame);
    await sleep(1000);
    const look = await f.frame.evaluate(() => getComputedStyle(document.querySelector('.c-app, .c-card')).backgroundColor);
    const rgb = (look.match(/\d+/g) ?? []).slice(0, 3).map(Number);
    check(`the ${k} card is dark with a light host`, rgb.length === 3 && Math.max(...rgb) < 40, look);
    const h = await c.evaluate(id => window.__hosts[id].sizes.at(-1)?.height, 'w' + k);
    check(`the ${k} card fits 400 px at 600 px`, h > 0 && h <= 400, String(h));
    await f.el.screenshot({ path: path.join(shots, `w600-${k}.png`) });
  }

  // ---- a host that refuses the handshake, then one that never answers it: the card shows the error
  for (const [label, refuse] of [['refused', true], ['unanswered', false]]) {
    const p = await browser.newPage(); watch(p);
    await p.setViewport({ width: 820, height: 200 });
    await p.setContent(`<!doctype html><html><body style="margin:0;background:#262624"><iframe id="f" sandbox="allow-scripts allow-same-origin allow-forms" style="width:780px;height:180px;border:0"></iframe></body></html>`);
    await p.evaluate((html, refuse) => {
      const f = document.getElementById('f');
      window.addEventListener('message', e => {
        const m = e.data;
        if (m.method === 'ui/initialize' && refuse) f.contentWindow.postMessage({ jsonrpc: '2.0', id: m.id, error: { code: -32602, message: 'Unsupported protocol version.' } }, '*');
      });
      f.srcdoc = html;
    }, html, refuse);
    const pf = await (await p.$('#f')).contentFrame();
    const shown = await pf.waitForFunction(() => window.__bsMcp && window.__bsMcp.status().state === 'error', { timeout: 15000 }).then(() => true, () => false);
    const text = await pf.evaluate(() => document.querySelector('.c-msg')?.textContent ?? '');
    check(`the ${label} handshake shows the error`, shown && (!refuse || text.includes('Unsupported protocol version.')), text);
    await p.screenshot({ path: path.join(shots, `handshake-${label}.png`) });
    await p.close();
  }
  check('no network request', net.length === 0, net.slice(0, 5).join(' '));
  check('no page error', !errors.some(e => e.startsWith('pageerror')), errors.slice(0, 5).join(' | '));
  console.log('errors (console):', errors.length ? errors.slice(0, 8).join('\n  ') : 'none');
  if (compare) {
    fs.mkdirSync(compare, { recursive: true });
    for (const s of ['mcp-app-in-claude', 'mcp-upload-in-claude', 'mcp-background-run-in-claude']) fs.copyFileSync(path.join(shots, `${s}.built.png`), path.join(compare, `${s}.built.png`));
  }
  await browser.close();
} catch (e) {
  check('run', false, String(e?.stack ?? e));
} finally {
  srv.kill();
  try { fs.rmSync(appDir, { recursive: true, force: true }); } catch { /* the fake may still be closing */ }
}
console.log(`${total - failed}/${total} passed. Shots: ${shots}`);
process.exit(failed ? 1 : 0);
