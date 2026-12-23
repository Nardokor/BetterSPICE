// Hunt HX1 round 3: File > Quit / closing the window with unsaved work, the part under the native prompt.
// The prompt itself (Save / Don't save / Cancel, a system message box) cannot be clicked from a test. What it decides
// from (close_prompt, the Don't-save marker) is tested in Rust (src-tauri/src/tests.rs close_asks_only_with_unsaved_work,
// desktop.rs dont_save_marker_is_taken_once). This drives the page's side through a stand-in for the Tauri bridge:
// the unsaved list the page reports (set_dirty, what the prompt names), and "Save" (app://save-and-close): every unsaved
// tab is saved before close_now, and a Save As cancelled on any tab keeps the window open with its work.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const noop = () => {};
const stub = () => new Proxy(function () {}, { get: (t, k) => (k === Symbol.toPrimitive ? () => '' : k === 'style' ? {} : stub()), apply: () => stub(), set: () => true });
if (!globalThis.window) {
  globalThis.window = globalThis;
  Object.assign(globalThis, { addEventListener: noop, removeEventListener: noop, document: stub(), localStorage: { getItem: () => null, setItem: noop, removeItem: noop }, sessionStorage: { getItem: () => null, setItem: noop }, matchMedia: () => ({ matches: false, addEventListener: noop }), requestAnimationFrame: noop, location: { search: '', href: 'http://localhost/', hash: '', pathname: '/', origin: 'http://localhost' } });
}
// the Tauri bridge: records every command; save_file answers from a queue (a path = saved, null = Save As cancelled)
const calls = [], saveAnswers = [], callbacks = new Map(), events = new Map();
let cbId = 0;
window.__TAURI_INTERNALS__ = {
  transformCallback: cb => { callbacks.set(++cbId, cb); return cbId; },
  unregisterCallback: noop,
  invoke: async (cmd, args = {}) => {
    calls.push({ cmd, args });
    if (cmd === 'plugin:event|listen') { events.set(args.event, callbacks.get(args.handler)); return args.handler; }
    if (cmd === 'save_file') return saveAnswers.length ? saveAnswers.shift() : null;
    if (cmd === 'app_info') return { app: 'BetterSPICE', version: 'test', engine: 'bs-engine', ngspice: 'none', controlApi: { listening: true } };
    if (cmd === 'recent_files' || cmd === 'take_open_requests') return [];
    if (cmd === 'update_status') return { version: 'test', platform: 'windows', how: 'none', root: '', access: false, repo: '' };
    return null;
  },
  convertFileSrc: p => p,
  metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
};
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(async () => { await vite.close(); setTimeout(() => process.exit(), 500).unref(); });
const load = f => vite.ssrLoadModule(f);
const tick = (ms = 30) => new Promise(r => setTimeout(r, ms));
/** Until `done` holds: the first save loads its module, which takes seconds on a busy PC. */
const until = async done => { for (const end = Date.now() + 30_000; !done() && Date.now() < end;) await tick(10); };
const lastDirty = () => calls.filter(c => c.cmd === 'set_dirty').at(-1)?.args;
const count = cmd => calls.filter(c => c.cmd === cmd).length;
const resistor = x => ({ op: 'add', part: { type: 'res', pins: [[x, 0], [x + 4, 0]], p: { r: 100 } } });

test('HX1 quit: the unsaved tabs reach the close prompt, Save saves them all before closing, a cancelled Save keeps the window', async () => {
  const C = await load('/src/state/circuit.ts');
  const shell = await load('/src/agent/desktop-shell.ts');
  await shell.startDesktopShell(); // the module starts itself when it loads: wait for that start to finish
  for (let i = 0; i < 200 && !events.has('app://save-and-close'); i++) await tick(25);
  await tick(100);
  assert.ok(events.has('app://save-and-close'), 'the page listens for Save from the close prompt');
  assert.equal(lastDirty()?.dirty, false, 'nothing unsaved at start: closing does not ask');

  // two edited tabs
  C.newDoc();
  C.applyOps(resistor(0));
  const a = C.activeDoc.peek();
  C.newTab();
  C.applyOps(resistor(10));
  const b = C.activeDoc.peek();
  assert.notEqual(a, b);
  await tick();
  const d = lastDirty();
  assert.equal(d.dirty, true, 'unsaved work arms the prompt');
  assert.deepEqual(d.titles, C.docs.peek().filter(t => t.dirty).map(t => t.title), 'the prompt names the unsaved tabs');
  assert.equal(d.titles.length, 2);

  // "Save", and the user cancels the Save As of the second tab: the window stays, nothing is closed
  const saveAndClose = events.get('app://save-and-close');
  saveAnswers.push('D:/x/first.bsc', null);
  saveAndClose({ event: 'app://save-and-close', id: 1, payload: null });
  await until(() => count('save_file') >= 2);
  await tick(300); // a third save or a close would come now
  assert.equal(count('save_file'), 2, 'each unsaved tab was saved in turn');
  assert.equal(count('close_now'), 0, 'a cancelled Save As does not close the window');
  assert.deepEqual(C.docs.peek().filter(t => t.dirty).map(t => t.title), [d.titles[1]], 'the tab not saved keeps its unsaved work');
  assert.equal(lastDirty().dirty, true, 'the next close asks again');
  assert.equal(C.activeDoc.peek(), b, 'the tab the user was on is the one not saved: still in front');

  // "Save" again, and this time it saves: close_now only after the last save
  saveAnswers.push('D:/x/second.bsc');
  saveAndClose({ event: 'app://save-and-close', id: 2, payload: null });
  await until(() => count('close_now') > 0);
  await tick(300);
  const order = calls.map(c => c.cmd).filter(c => c === 'save_file' || c === 'close_now');
  assert.deepEqual(order, ['save_file', 'save_file', 'save_file', 'close_now'], 'the window closes once, after the save');
  assert.equal(C.docs.peek().filter(t => t.dirty).length, 0, 'nothing left unsaved');
  assert.equal(lastDirty().dirty, false);
  assert.equal(C.activeDoc.peek(), b, 'back on the tab the user was on');
  const saved = calls.filter(c => c.cmd === 'save_file').map(c => c.args.text);
  assert.ok(saved.every(t => /"res"/.test(t)), 'the saved files hold the edits');
});
