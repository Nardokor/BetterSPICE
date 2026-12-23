// HX4-1: a duplicated browser tab (Chrome's Duplicate, or the app opened with window.open from itself) starts with a copy
// of the first tab's sessionStorage, so the same tab id. Both tabs then wrote one autosave copy, each over the other's
// unsaved work, and the second tab reopened the first one's open circuits as its own. The second tab now takes its own id.
// Run: node --test ui/tests/autosave-dup-tab.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));

globalThis.window = globalThis;
// the pages' channels must not keep node running after the tests
const BC = globalThis.BroadcastChannel;
globalThis.BroadcastChannel = class extends BC { constructor(n) { super(n); this.unref?.(); } };
const mkStore = () => { const m = new Map(); return { m, getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => { m.set(k, String(v)); }, removeItem: k => { m.delete(k); }, get length() { return m.size; }, key: i => [...m.keys()][i] ?? null }; };
const local = mkStore();
globalThis.localStorage = local;
// the duplicate: both pages read the same sessionStorage id
const session = mkStore();
session.setItem('bspice.tabid', 'dupid123');
globalThis.sessionStorage = session;

const mk = () => createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const vite = await mk();
const vite2 = await mk();
after(async () => { await vite.close(); await vite2.close(); });

const circuit = r => ({ bsc: 1, name: 'w', parts: [
  { id: 'V1', type: 'vdc', pins: [[0, 0], [0, 4]], p: { v: 5 } },
  { id: 'R1', type: 'res', pins: [[0, 0], [4, 0]], p: { r } },
  { id: 'G', type: 'gnd', pins: [[0, 4]] }], wires: [[0, 4, 4, 4]], labels: [], probes: [] });

test('HX4-1: a duplicated tab gets its own id, and neither tab overwrites the other one\'s autosave copy', async () => {
  const T1 = await vite.ssrLoadModule('/src/state/tabs.ts');
  const C1 = await vite.ssrLoadModule('/src/state/circuit.ts');
  const A1 = await vite.ssrLoadModule('/src/state/autosave.ts');
  const T2 = await vite2.ssrLoadModule('/src/state/tabs.ts');
  const C2 = await vite2.ssrLoadModule('/src/state/circuit.ts');
  const A2 = await vite2.ssrLoadModule('/src/state/autosave.ts');
  assert.equal(T1.tabId, 'dupid123');
  assert.equal(T2.tabId, 'dupid123', 'the duplicate starts with the copied id');
  // tab 1 is open (it beats and answers), with unsaved work
  T1.answerTabIdQuestions(); T1.beat();
  C1.openDoc(circuit(1000), null);
  C1.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 1111 }], 'user');
  assert.equal(A1.autosaveNow(), 1);
  // tab 2 starts: it must find that the id is in use and take its own
  assert.equal(await T2.claimTabId(), true);
  assert.notEqual(T2.tabId, T1.tabId);
  assert.equal(session.getItem('bspice.tabid'), T2.tabId);
  assert.equal(T2.otherTabAlive(), true, 'tab 2 sees tab 1 as another open tab');
  assert.equal(A2.recoverAutosave(), 0, "tab 2 does not reopen tab 1's open work");
  // tab 2's own unsaved work
  C2.openDoc(circuit(2000), null);
  C2.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 2222 }], 'user');
  assert.equal(A2.autosaveNow(), 1);
  C1.applyOps([{ op: 'set', id: 'R1', key: 'r', value: 1112 }], 'user');
  A1.autosaveNow();
  const copies = [...local.m.keys()].filter(k => k.startsWith(A1.AUTOSAVE_KEY + '.')).map(k => local.getItem(k));
  assert.equal(copies.length, 2, 'one copy per tab');
  assert.ok(copies.some(c => c.includes('2222')), "tab 2's unsaved work is kept");
  assert.ok(copies.some(c => c.includes('1112')), "tab 1's unsaved work is kept");
  T1.forgetTab(T1.tabId);
});

test('HX4-1: a tab reloaded after a crash (its heartbeat left behind, nobody answers) keeps its id and its copy', async () => {
  const T = await vite2.ssrLoadModule('/src/state/tabs.ts');
  local.setItem('bspice.alive.' + T.tabId, `${Date.now()}:v`);
  const was = T.tabId;
  const t0 = Date.now();
  assert.equal(await T.claimTabId(150), false);
  assert.equal(T.tabId, was);
  assert.ok(Date.now() - t0 < 1000);
  // a normal start (no heartbeat under the id): no question, no wait
  local.removeItem('bspice.alive.' + T.tabId);
  const t1 = Date.now();
  assert.equal(await T.claimTabId(5000), false);
  assert.ok(Date.now() - t1 < 100);
});

// HX4-3: two tabs, each with unsaved work, both closed. The session is written by one of them; the other one's autosave
// copy was never reopened (recoverAutosave ran only when there was no session), so its unsaved circuit did not come back.
test('HX4-3: a restart reopens the session and the unsaved circuits another closed tab left behind, each once', async () => {
  globalThis.addEventListener ??= () => {};
  globalThis.document ??= { addEventListener() {}, visibilityState: 'visible' };
  const vite3 = await mk();
  try {
    const S = await vite3.ssrLoadModule('/src/state/session.ts');
    const A = await vite3.ssrLoadModule('/src/state/autosave.ts');
    const C = await vite3.ssrLoadModule('/src/state/circuit.ts');
    const t = Date.now() - 60_000;
    const docOf = r => ({ title: `r${r}.bsc`, path: null, text: JSON.stringify(circuit(r)) });
    for (const k of [...local.m.keys()]) local.removeItem(k);
    // the tab that wrote the session last (its copy: the same circuit, written just before the session)
    local.setItem('bspice.session.v1', JSON.stringify({ v: 1, time: t, active: 0, tab: 'tabA', tabs: [{ kind: 'copy', title: 'r1111.bsc', path: null, dirty: true, text: JSON.stringify(circuit(1111)) }] }));
    local.setItem(A.AUTOSAVE_KEY + '.tabA', JSON.stringify({ time: t - 5, docs: [docOf(1111)] }));
    // the other tab, closed before it (no heartbeat): its unsaved circuit is only in its copy
    local.setItem(A.AUTOSAVE_KEY + '.tabB', JSON.stringify({ time: t - 2000, docs: [docOf(2222)] }));
    await S.startupDocs(false, s => A.recoverAutosave(s), false);
    const rs = [];
    for (const d of C.docs.peek()) { C.switchTab(d.id); rs.push(...C.doc.peek().parts.filter(p => p.id === 'R1').map(p => p.p.r)); }
    assert.equal(rs.filter(r => r === 1111).length, 1, `the session's circuit once (${rs})`);
    assert.equal(rs.filter(r => r === 2222).length, 1, `the other tab's unsaved circuit came back (${rs})`);
    assert.equal(local.getItem(A.AUTOSAVE_KEY + '.tabB'), null, 'its copy is taken over');
  } finally { await vite3.close(); }
});

test('HX4-3: a session older than its own tab\'s copy (not written while another tab was open) loses nothing', async () => {
  const vite4 = await mk();
  try {
    const S = await vite4.ssrLoadModule('/src/state/session.ts');
    const A = await vite4.ssrLoadModule('/src/state/autosave.ts');
    const C = await vite4.ssrLoadModule('/src/state/circuit.ts');
    const t = Date.now() - 60_000;
    for (const k of [...local.m.keys()]) local.removeItem(k);
    local.setItem('bspice.session.v1', JSON.stringify({ v: 1, time: t, active: 0, tab: 'tabA', tabs: [{ kind: 'copy', title: 'a.bsc', path: null, dirty: true, text: JSON.stringify(circuit(1111)) }] }));
    local.setItem(A.AUTOSAVE_KEY + '.tabA', JSON.stringify({ time: t + 30_000, docs: [{ title: 'a.bsc', path: null, text: JSON.stringify(circuit(1112)) }] }));
    await S.startupDocs(false, s => A.recoverAutosave(s), false);
    const rs = [];
    for (const d of C.docs.peek()) { C.switchTab(d.id); rs.push(...C.doc.peek().parts.filter(p => p.id === 'R1').map(p => p.p.r)); }
    assert.ok(rs.includes(1112), `the newer edit came back (${rs})`);
  } finally { await vite4.close(); }
});

// HX4-2: closing a tab fires pagehide (the heartbeat is removed) and then visibilitychange (hidden), whose beat wrote it
// back: the closed tab counted as an open hidden tab for 4 minutes, and the app opened again in that time started blank.
test('HX4-2: no heartbeat after pagehide, so a closed tab is not taken for an open one', async () => {
  const on = {};
  const saved = { w: globalThis.addEventListener, d: globalThis.document };
  globalThis.addEventListener = (n, f) => { (on[n] ||= []).push(f); };
  globalThis.document = { visibilityState: 'visible', addEventListener: (n, f) => { (on['doc:' + n] ||= []).push(f); } };
  const vite5 = await mk();
  try {
    const T = await vite5.ssrLoadModule('/src/state/tabs.ts');
    const realSI = globalThis.setInterval; globalThis.setInterval = () => 0;
    try { T.startHeartbeat(); } finally { globalThis.setInterval = realSI; }
    const key = 'bspice.alive.' + T.tabId;
    assert.ok(local.getItem(key));
    for (const f of on.pagehide) f();
    globalThis.document.visibilityState = 'hidden';
    for (const f of on['doc:visibilitychange']) f();
    T.beat();
    assert.equal(local.getItem(key), null, 'the closed tab left no heartbeat');
    // back from the back-forward cache it is alive again
    globalThis.document.visibilityState = 'visible';
    for (const f of on.pageshow) f();
    assert.ok(local.getItem(key));
  } finally { globalThis.addEventListener = saved.w; globalThis.document = saved.d; await vite5.close(); }
});
