// LO1: after a run that ended without closing (a crash, the app was stopped, the power went), the next start asks in one
// dialog whether to reopen the circuits that were open with their unsaved edits (from the autosave copies) or to start
// fresh. Start fresh keeps the copies for KEEP_DAYS days for File > Recover unsaved circuits. A normal close asks nothing.
// The desktop app knows from its marker file (take_unclean_exit), a browser tab from a heartbeat left behind.
// Run: node --test ui/tests/crash-restart-prompt.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
import { parseKept, addKept, mergeDocs, crashQuestion, KEEP_DAYS, KEEP_MS } from '../src/state/crashCore.ts';
const here = path.dirname(fileURLToPath(import.meta.url));

globalThis.window = globalThis;
const listeners = [];
globalThis.addEventListener = (type, f) => { listeners.push([type, f]); };
/** Close the page that is open, as the browser does: it says goodbye and its heartbeat stops. Without this it beats on every
 *  5 s in this process, and a page that takes longer to load finds another tab open and starts blank. */
const closePage = () => { for (const [type, f] of listeners.splice(0)) if (type === 'pagehide') f({ type }); };
globalThis.document ??= { addEventListener() {}, visibilityState: 'visible' };
// the heartbeat's interval and the pages' channels must not keep node running after the tests
const SI = globalThis.setInterval;
globalThis.setInterval = (...a) => { const t = SI(...a); t.unref?.(); return t; };
const BC = globalThis.BroadcastChannel;
globalThis.BroadcastChannel = class extends BC { constructor(n) { super(n); this.unref?.(); } };
const mkStore = () => { const m = new Map(); return { m, getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => { m.set(k, String(v)); }, removeItem: k => { m.delete(k); }, get length() { return m.size; }, key: i => [...m.keys()][i] ?? null }; };
const local = mkStore();
globalThis.localStorage = local;
globalThis.sessionStorage = mkStore();

// a stand-in for the desktop backend: what the last run left (desktop.rs take_unclean_exit, take_autosave_discarded)
const backend = { unclean: false, discarded: false, asked: [] };
const tauri = { cbs: new Map(), seq: 0 };
const desktopInternals = {
  transformCallback(cb) { const id = ++tauri.seq; tauri.cbs.set(id, cb); return id; },
  unregisterCallback(id) { tauri.cbs.delete(id); },
  async invoke(cmd) {
    backend.asked.push(cmd);
    if (cmd === 'take_unclean_exit') { const u = backend.unclean; backend.unclean = false; return u; }
    // the marker holds the time of the discard and stays until a start finds none of its copies left (V5)
    if (cmd === 'take_autosave_discarded') return backend.discarded;
    if (cmd === 'autosave_discard_done') { backend.discarded = false; return null; }
    if (cmd === 'set_dirty' || cmd === 'plugin:event|listen' || cmd === 'plugin:event|unlisten') return null;
    throw new Error('not in this stand-in: ' + cmd);
  },
};

const mk = () => createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const servers = [];
after(async () => { for (const v of servers) await v.close(); });
/** A fresh page: its own copy of every module, as a restart has. */
async function page() {
  // a new run: its own window session (so its own tab id)
  globalThis.sessionStorage = mkStore();
  const v = await mk(); servers.push(v);
  const load = m => v.ssrLoadModule(m);
  return { A: await load('/src/state/autosave.ts'), C: await load('/src/state/circuit.ts'), Q: await load('/src/state/crashAsk.ts'), U: await load('/src/state/ui.ts') };
}
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function until(f, ms = 5000) { const t = Date.now(); while (!f()) { if (Date.now() - t > ms) return false; await sleep(10); } return true; }

const circuit = r => ({ bsc: 1, name: 'w', parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [] });
// R1 of every open tab, read without switching tabs (a switch would make that page autosave again)
const r1s = C => C.sessionDocs().flatMap(d => { try { return (JSON.parse(d.text).parts ?? []).filter(p => p.id === 'R1').map(p => p.p.r); } catch { return []; } });
/** What a run killed mid-edit leaves: its session (one unsaved tab) and that tab's autosave copy. The earlier test's page
 *  is left to finish its own autosave first (1.5 s after its last change), so it cannot write into this one's storage. */
async function killedRun(tab, r, t = Date.now() - 60_000) {
  await sleep(1700);
  for (const k of [...local.m.keys()]) local.removeItem(k);
  local.setItem('bspice.session.v1', JSON.stringify({ v: 1, time: t, active: 0, tab, tabs: [{ kind: 'copy', title: `edit-${r}.bsc`, path: null, dirty: true, text: JSON.stringify(circuit(r)) }] }));
  // the copy holds the circuit as a file is written (indented), the session compact: one circuit all the same
  local.setItem('bspice.autosave.v1.' + tab, JSON.stringify({ time: t - 5, docs: [{ title: `edit-${r}.bsc`, path: null, text: JSON.stringify(circuit(r), null, 2) }] }));
}

test('the kept copies: parsed, dropped after their time, merged without doubles; the question names them and the days', () => {
  const now = 1_000_000_000_000;
  const d = (r, t = 'x.bsc') => ({ title: t, path: null, text: String(r) });
  const raw = addKept(null, { time: now - 10, until: now + KEEP_MS, docs: [d(1)] }, now);
  assert.equal(parseKept(raw, now).length, 1);
  assert.equal(parseKept(raw, now + KEEP_MS + 1).length, 0, `gone after ${KEEP_DAYS} days`);
  assert.equal(parseKept('{bad', now).length, 0);
  assert.equal(parseKept(JSON.stringify({ sets: [{ until: now + 5, docs: [{ title: 1 }] }] }), now).length, 0, 'a damaged entry is nothing');
  const two = addKept(raw, { time: now, until: now + KEEP_MS, docs: [d(2)] }, now);
  assert.equal(parseKept(two, now).length, 2);
  assert.deepEqual(mergeDocs([d(1, 'a')], [d(1, 'a again'), d(2, 'b')]).map(x => x.title), ['a', 'b']);
  assert.equal(mergeDocs([{ title: 'a', path: null, text: '{"x":1}' }], [{ title: 'a', path: null, text: JSON.stringify({ x: 1 }, null, 2) }]).length, 1, 'the same circuit, written another way');
  const q = crashQuestion(['a.bsc', 'untitled-2'], '21/11/2026, 08:12:00');
  assert.match(q.what, /2 circuits had unsaved edits: a\.bsc, untitled-2\./);
  assert.match(q.choice, new RegExp(`keeps the copies for ${KEEP_DAYS} days`));
  assert.match(q.choice, /File > Recover unsaved circuits/);
  assert.match(crashQuestion(['a', 'b', 'c', 'd', 'e', 'f'], 'now').what, /a, b, c, d and 2 more/);
  for (const s of [q.title, q.what, q.choice]) assert.ok(!/;|—/.test(s), s);
});

test('desktop, killed mid-edit: the start asks, Reopen brings the edit back', async () => {
  await killedRun('tabK1', 4321);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = true;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  assert.ok(await until(() => Q.crashAsk.peek() !== null), 'the question is shown');
  assert.deepEqual(Q.crashAsk.peek().titles, ['edit-4321.bsc']);
  assert.ok(!r1s(C).includes(4321), 'nothing is reopened before the answer');
  Q.crashAsk.peek().answer('reopen');
  assert.ok(await until(() => r1s(C).includes(4321)), `the unsaved edit is back (${r1s(C)})`);
  assert.equal(r1s(C).filter(r => r === 4321).length, 1, 'once');
  assert.ok(C.docs.peek().find(t => t.dirty), 'marked unsaved');
  assert.equal(local.getItem(A.AUTOSAVE_KEPT_KEY), null, 'nothing kept aside');
});

test('desktop, killed mid-edit: Start fresh opens a blank sheet, keeps the copies, File > Recover unsaved circuits reopens them', async () => {
  await killedRun('tabK2', 5555);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = true;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  assert.ok(await until(() => Q.crashAsk.peek() !== null), 'the question is shown');
  Q.crashAsk.peek().answer('fresh');
  await sleep(300);
  assert.ok(!r1s(C).includes(5555), `not reopened (${r1s(C)})`);
  assert.equal(C.docs.peek().length, 1, 'one tab');
  assert.ok(!C.docs.peek()[0].example && !C.docs.peek()[0].dirty, 'a blank sheet');
  const kept = parseKept(local.getItem(A.AUTOSAVE_KEPT_KEY));
  assert.equal(kept.length, 1);
  assert.ok(kept[0].until - Date.now() > KEEP_MS - 60_000, `kept for ${KEEP_DAYS} days`);
  assert.ok(kept[0].docs[0].text.includes('5555'));
  assert.equal(local.getItem('bspice.autosave.v1.tabK2'), null, 'the copy moved to the kept store');
  // the next start (closed the normal way) asks nothing and does not bring them back on its own
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  const p2 = await page();
  p2.A.installAutosave({ desktop: true, session: true });
  await sleep(400);
  assert.equal(p2.Q.crashAsk.peek(), null, 'no question after a normal start');
  assert.ok(!r1s(p2.C).includes(5555));
  assert.equal(p2.A.recoverKept(), 1, 'File > Recover unsaved circuits');
  assert.ok(r1s(p2.C).includes(5555), 'the kept edit is back');
  assert.ok(p2.C.docs.peek().find(t => t.dirty), 'marked unsaved');
  assert.equal(local.getItem(p2.A.AUTOSAVE_KEPT_KEY), null, 'taken out of the kept store');
  assert.equal(p2.A.recoverKept(), 0, 'nothing left');
});

test('desktop, a normal close: no question, the session comes back as before', async () => {
  await killedRun('tabK3', 6060);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = false;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  assert.ok(await until(() => r1s(C).includes(6060)), 'restored');
  assert.equal(Q.crashAsk.peek(), null, 'never asked');
});

test("desktop, a crash after Don't save: nothing to bring back, no question", async () => {
  await killedRun('tabK4', 7070);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = true; backend.discarded = true;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  await sleep(400);
  assert.equal(Q.crashAsk.peek(), null);
  assert.ok(!r1s(C).includes(7070));
  backend.discarded = false;
});

/** A run that ended with "Don't save" at `at`: what it left in storage (as killedRun) and the marker with that time. */
async function discardedRun(tab, r, at) {
  await killedRun(tab, r, at - 30_000);
  backend.discarded = at;
}
test("desktop, Don't save and a quit soon after the next start (its drop never reached the disk): the discarded circuit stays gone", async () => {
  const at = Date.now() - 20_000;
  await discardedRun('tabD1', 8181, at);
  const before = new Map(local.m);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = false; backend.asked = [];
  const a = await page();
  a.A.installAutosave({ desktop: true, session: true });
  await sleep(500);
  assert.ok(!r1s(a.C).includes(8181), 'the first start does not reopen it');
  assert.equal(backend.discarded, at, 'the marker stays: this start had copies to drop');
  // WebView2 lost the writes of that start (quit within seconds): the storage is as the Don't save run left it
  await sleep(1700);
  local.m.clear(); for (const [k, v] of before) local.m.set(k, v);
  const b = await page();
  b.A.installAutosave({ desktop: true, session: true });
  await sleep(500);
  assert.ok(!r1s(b.C).includes(8181), `the next start does not reopen it either (${r1s(b.C)})`);
  assert.equal(backend.discarded, at, 'the marker still stays');
  // this time the drop reached the disk: the start after finds nothing older and lets the marker go
  await sleep(1700);
  const c = await page();
  c.A.installAutosave({ desktop: true, session: true });
  await sleep(500);
  assert.ok(!r1s(c.C).includes(8181));
  assert.equal(backend.discarded, false, 'autosave_discard_done: the marker is gone');
});

test("desktop, Don't save, then new unsaved work and a crash: the start asks about the new work and Reopen brings it back", async () => {
  const at = Date.now() - 20_000;
  await sleep(1700);
  for (const k of [...local.m.keys()]) local.removeItem(k);
  // the discarded run's copy (before the discard), then new work of the next run (after it), which crashed
  const t = Date.now() - 5_000;
  local.setItem('bspice.autosave.v1.tabOld', JSON.stringify({ time: at - 1000, docs: [{ title: 'edit-1111.bsc', path: null, text: JSON.stringify(circuit(1111)) }] }));
  local.setItem('bspice.session.v1', JSON.stringify({ v: 1, time: t, active: 0, tab: 'tabNew', tabs: [{ kind: 'copy', title: 'edit-2222.bsc', path: null, dirty: true, text: JSON.stringify(circuit(2222)) }] }));
  local.setItem('bspice.autosave.v1.tabNew', JSON.stringify({ time: t - 5, docs: [{ title: 'edit-2222.bsc', path: null, text: JSON.stringify(circuit(2222), null, 2) }] }));
  backend.discarded = at; backend.unclean = true;
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  assert.ok(await until(() => Q.crashAsk.peek() !== null), 'the question is shown');
  assert.deepEqual(Q.crashAsk.peek().titles, ['edit-2222.bsc'], 'about the new work only');
  Q.crashAsk.peek().answer('reopen');
  assert.ok(await until(() => r1s(C).includes(2222)), `the new work is back (${r1s(C)})`);
  assert.ok(!r1s(C).includes(1111), 'the discarded one is not');
  assert.equal(local.getItem('bspice.autosave.v1.tabOld'), null, 'its copy is dropped');
  backend.discarded = false;
});

test('desktop, a crash with nothing unsaved: no question', async () => {
  await sleep(1700);
  for (const k of [...local.m.keys()]) local.removeItem(k);
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = true;
  const { A, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  await sleep(400);
  assert.equal(Q.crashAsk.peek(), null);
});

test('kept copies older than their days are dropped at the start', async () => {
  await sleep(1700);
  for (const k of [...local.m.keys()]) local.removeItem(k);
  local.setItem('bspice.autosave.kept', JSON.stringify({ v: 1, sets: [{ time: 1, until: Date.now() - 1, docs: [{ title: 'old', path: null, text: '{}' }] }] }));
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  const { A } = await page();
  A.installAutosave({ desktop: true, session: true });
  await sleep(300);
  assert.equal(local.getItem('bspice.autosave.kept'), null);
});

test('browser tab: a heartbeat left behind (the tab crashed) asks, a tab that closed (pagehide) does not', async () => {
  delete globalThis.__TAURI_INTERNALS__;
  await killedRun('deadtab1', 8080);
  local.setItem('bspice.alive.deadtab1', `${Date.now() - 10 * 60_000}:v`); // stopped beating ten minutes ago, never said goodbye
  const p = await page();
  p.A.installAutosave({ session: true });
  assert.ok(await until(() => p.Q.crashAsk.peek() !== null), 'the question is shown');
  p.Q.crashAsk.peek().answer('reopen');
  assert.ok(await until(() => r1s(p.C).includes(8080)), 'reopened');
  assert.equal(local.getItem('bspice.alive.deadtab1'), null, 'the old heartbeat is gone, the next start asks nothing');
  // closed the normal way: no heartbeat left
  closePage();
  await killedRun('closedtab', 9090);
  const q = await page();
  q.A.installAutosave({ session: true });
  assert.ok(await until(() => r1s(q.C).includes(9090)), 'restored as before');
  assert.equal(q.Q.crashAsk.peek(), null, 'never asked');
});

// T1 (1.0.0 gate, found by edge-f07 and restore-exe in the real exe): autosaveNow wrote a browser heartbeat in the desktop
// app too. A start within 20 s of a crash then took the crashed run's window for one that is open: it never wrote its own
// session (the closed tab and "Reopen last session on start" off were not kept) and left that run's copy behind, so a circuit
// the user had closed came back at a later start
test('desktop, restarted at once after a crash: the old run counts as gone, its copy is taken over and the session is kept', async () => {
  await killedRun('tabK9', 7777);
  local.setItem('bspice.alive.tabK9', `${Date.now()}:v`); // what the crashed run's last autosave wrote
  globalThis.__TAURI_INTERNALS__ = desktopInternals;
  backend.unclean = true;
  const { A, C, Q } = await page();
  A.installAutosave({ desktop: true, session: true });
  assert.ok(await until(() => Q.crashAsk.peek() !== null), 'the question is shown');
  Q.crashAsk.peek().answer('reopen');
  assert.ok(await until(() => r1s(C).includes(7777)), `the unsaved edit is back (${r1s(C)})`);
  assert.equal(local.getItem('bspice.autosave.v1.tabK9'), null, 'the crashed run\'s copy is taken over, not left to come back later');
  C.closeTab(C.docs.peek().find(t => t.dirty).id);
  assert.ok(await until(() => !(local.getItem('bspice.session.v1') ?? '').includes('7777')), 'the session no longer holds the closed circuit');
  const own = JSON.parse(local.getItem('bspice.session.v1')).tab; // this page's window id (the session says who wrote it)
  assert.ok(own && own !== 'tabK9' && local.getItem('bspice.alive.' + own) === null, 'the desktop app writes no browser heartbeat');
});
