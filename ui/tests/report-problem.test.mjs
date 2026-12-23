// Help > Report a problem (M8) and the update-check switch (M9): the diagnostics hold no circuit content unless the box is
// ticked, the issue address stays within its length, Help really holds both entries and the switch is the stored setting,
// and the quiet check at start is off with the switch.
//
// Item 3.7: the old test also grepped `coreCommands.ts` for the menu lines and called that "the menu has both entries".
// Those entries are now read from the real command registry and run: Report a problem must open the problem dialog, and
// the automatic-update switch must show (and toggle) the real `autoCheck` setting. The two checks that cannot run in this
// checkout stay as text, marked with the reason: the Updates.tsx start effect (a hook effect; there is no DOM runner and no
// `npm install`) and the desktop backend's command names (cross-language: a Tauri command has no runner here).
// Run: node --test ui/tests/report-problem.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

// the browser stand-in: coreCommands/Updates read window/document/location/localStorage at import
const noop = () => {};
const stub = () => new Proxy(function () {}, { get: (t, k) => (k === Symbol.toPrimitive ? () => '' : k === 'style' ? {} : stub()), apply: () => stub(), set: () => true });
if (!globalThis.window) {
  globalThis.window = globalThis;
  Object.assign(globalThis, { addEventListener: noop, removeEventListener: noop, document: stub(), localStorage: { getItem: () => null, setItem: noop, removeItem: noop }, sessionStorage: { getItem: () => null, setItem: noop }, matchMedia: () => ({ matches: false, addEventListener: noop }), requestAnimationFrame: noop,
    location: { hostname: 'example.com', search: '', href: 'http://example.com/', hash: '', pathname: '/', origin: 'http://example.com', protocol: 'http:' }, performance });
}
const here = path.dirname(fileURLToPath(import.meta.url));
const src = f => fs.readFileSync(new URL('../src/' + f, import.meta.url), 'utf8');
globalThis.__BS_COMMIT__ = 'abc1234567';

const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); setTimeout(() => process.exit(), 500).unref(); });
const load = f => vite.ssrLoadModule(f);

const facts = { version: '1.0.0', commit: 'abc1234567', build: 'desktop app', os: 'windows x86_64', engine: 'bs-engine', ngspice: '45', webview: '130.0', tauri: '2',
  userAgent: 'UA', desktop: true, gpu: 'plot auto', memory: '32 GB', parts: 3, sheets: 0, log: 'line one\nline two' };

test('the diagnostics name the system and the part count, and no circuit content unless ticked', async () => {
  const d = await load('/src/shell/diagnosticsText.ts');
  const t = d.buildDiagnostics(facts, { withParts: false, partsText: 'R1 resistor r=1000' });
  assert.match(t, /Version: 1\.0\.0 \(commit abc1234567\)/);
  assert.match(t, /Open circuit: 3 parts/);
  assert.match(t, /WebView: 130\.0/);
  assert.ok(t.includes('line two'), 'the log tail is in');
  assert.ok(!t.includes('R1 resistor'), 'no part list without the tick');
  const t2 = d.buildDiagnostics(facts, { withParts: true, partsText: 'R1 resistor r=1000' });
  assert.ok(t2.includes('R1 resistor r=1000'));
  assert.ok(!d.buildDiagnostics(facts, { withParts: false, withLog: false }).includes('line one'));
});
test('the part list has no wires, positions or paths', async () => {
  const d = await load('/src/shell/diagnosticsText.ts');
  const s = d.partList({ parts: [{ id: 'R1', type: 'resistor', p: { r: 1000, note: 'x'.repeat(80) }, pins: [[1, 2]] }] });
  assert.equal(s, 'R1 resistor r=1000');
});
test('the issue address is prefilled when it fits, and null (paste it) when it does not', async () => {
  const d = await load('/src/shell/diagnosticsText.ts');
  const q = d.issueQuery('short text');
  assert.ok(q && q.startsWith('body=') && q.length <= d.MAX_URL);
  assert.equal(d.issueQuery('x'.repeat(20000)), null);
  assert.ok(d.ISSUES_URL.startsWith('https://github.com/') && d.ISSUES_URL.endsWith('/issues/new'));
});

test('Help > Report a problem opens the report dialog, and the update switch is the stored setting', async () => {
  const cmds = await load('/src/shell/commands.ts');
  const ui = await load('/src/state/ui.ts');
  const upd = await load('/src/shell/Updates.tsx');
  const core = await load('/src/shell/coreCommands.ts');
  core.registerCoreCommands();

  const report = cmds.getCommand('help.report');
  assert.ok(report, 'Help > Report a problem is registered');
  assert.equal(report.menuPath, 'Help/Report a problem');
  ui.dialog.value = null;
  report.run();
  assert.equal(ui.dialog.peek(), 'problem', 'Report a problem opens the problem dialog');

  const auto = cmds.getCommand('help.autoUpdates');
  assert.ok(auto, 'Help > Check for updates automatically is registered');
  assert.equal(auto.menuPath, 'Help/Check for updates automatically');
  assert.equal(auto.checked(), upd.autoCheck.peek(), 'the switch shows the stored setting');
  upd.autoCheck.value = false;
  assert.equal(auto.checked(), false);
  auto.run();
  assert.equal(upd.autoCheck.peek(), true, 'the switch turns the automatic check on');
  assert.equal(auto.checked(), true);
  auto.run();
  assert.equal(upd.autoCheck.peek(), false, 'and off again');
  assert.equal(auto.checked(), false);

  // a browser tab has no update installs: both update entries are off with the window hint (the report entry stays usable)
  assert.equal(auto.enabled(), false);
  assert.match(auto.disabledHint, /window/i);
  assert.equal(cmds.getCommand('help.updates').enabled(), false);
  assert.equal(report.enabled ? report.enabled() : true, true, 'Report a problem works in a browser tab too');
});

test('the quiet update check at start runs only while the switch is on (kept: a hook effect, no DOM runner)', () => {
  const u = src('shell/Updates.tsx');
  assert.match(u, /if \(autoCheck\.peek\(\)\) setTimeout\(\(\) => \{ void check\(true\)/);
  assert.ok(src('tutorial/Tutorial.tsx').includes('<UpdateNote />'), 'the Welcome card says it');
});

test('the desktop backend takes the issue query and offers the log (kept: cross-language command names, no Tauri runner)', () => {
  const lib = fs.readFileSync(new URL('../../src-tauri/src/lib.rs', import.meta.url), 'utf8');
  for (const c of ['browser::open_issue_page', 'desktop::log_tail']) assert.ok(lib.includes(c), c);
});
