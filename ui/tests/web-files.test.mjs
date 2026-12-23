// The hosted web app's file handle store and its pure rules (ui/src/web/handleStore.ts, tabHandles.ts, support.ts, and the
// session keeping a tab's file across a reload). Handles here are fakes with isSameEntry; the real IndexedDB and real
// OPFS handles are exercised in the browser by tools/qa/web-files.mjs.
// Run: node --test ui/tests/web-files.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const H = await vite.ssrLoadModule('/src/web/handleStore.ts');
const T = await vite.ssrLoadModule('/src/web/tabHandles.ts');
const S = await vite.ssrLoadModule('/src/web/support.ts');
const SC = await vite.ssrLoadModule('/src/state/sessionCore.ts');
const CW = await vite.ssrLoadModule('/src/panels/analysis/csvWrite.ts');

/** A handle that is the same file as every other handle with the same key. */
const fake = (name, key = name) => ({ name, key, isSameEntry: async o => o.key === key });
const mk = () => { let t = 1000; const kv = H.memoryKV(); return { kv, st: new H.HandleStore(kv, () => (t += 10)) }; };

test('remember: a new file is listed first, the same file again moves up and keeps its id', async () => {
  const { st } = mk();
  const a = await st.remember(fake('a.bsc')), b = await st.remember(fake('b.bsc'));
  assert.deepEqual((await st.recent()).map(r => r.name), ['b.bsc', 'a.bsc']);
  const a2 = await st.remember(fake('renamed.bsc', 'a.bsc'));
  assert.equal(a2.id, a.id);
  assert.deepEqual((await st.recent()).map(r => r.name), ['renamed.bsc', 'b.bsc']);
  assert.notEqual(a.id, b.id);
});
test('the list holds at most RECENT_MAX files, the oldest drop off and prune removes them unless a tab keeps them', async () => {
  const { st, kv } = mk();
  const first = await st.remember(fake('f0.bsc'));
  for (let i = 1; i <= H.RECENT_MAX + 2; i++) await st.remember(fake(`f${i}.bsc`));
  const r = await st.recent();
  assert.equal(r.length, H.RECENT_MAX);
  assert.ok(!r.some(x => x.id === first.id));
  assert.equal(kv.map.size, H.RECENT_MAX + 3); // the dropped ones are still stored
  const keep = [...kv.map.values()].filter(x => !x.recent)[0];
  assert.equal(await st.prune([keep.id]), 2);
  assert.ok(await st.get(keep.id));
});
test('forget removes a stale file for good', async () => {
  const { st } = mk();
  const a = await st.remember(fake('a.bsc')); await st.remember(fake('b.bsc'));
  await st.forget(a.id);
  assert.deepEqual((await st.recent()).map(r => r.name), ['b.bsc']);
  assert.equal(await st.get(a.id), undefined);
});
test('clear recent, then Undo puts the same list back in the same order', async () => {
  const { st } = mk();
  for (const n of ['a', 'b', 'c']) await st.remember(fake(n + '.bsc'));
  const before = (await st.recent()).map(r => r.name);
  const ids = await st.clearRecent();
  assert.equal((await st.recent()).length, 0);
  await st.restore(ids);
  assert.deepEqual((await st.recent()).map(r => r.name), before);
});
test('a file stored without being recent (a tab only) is not listed', async () => {
  const { st } = mk();
  const r = await st.remember(fake('t.bsc'), false);
  assert.equal((await st.recent()).length, 0);
  assert.ok(await st.get(r.id));
});
test('the poll rule: only while visible, at most every 2 s', () => {
  assert.equal(H.shouldPoll(true, 5000, 3000), true);
  assert.equal(H.shouldPoll(true, 4999, 3000), false);
  assert.equal(H.shouldPoll(false, 99999, 0), false);
  assert.equal(H.shouldPoll(true, 3600, 3000, 500), true);
});
test('a file counts as changed when its time or size moved, or was never read', () => {
  assert.equal(H.fileMoved({ mtime: 5, size: 10 }, { lastModified: 5, size: 10 }), false);
  assert.equal(H.fileMoved({ mtime: 5, size: 10 }, { lastModified: 6, size: 10 }), true);
  assert.equal(H.fileMoved({ mtime: 5, size: 10 }, { lastModified: 5, size: 11 }), true);
  assert.equal(H.fileMoved({ mtime: 0, size: 0 }, { lastModified: 5, size: 10 }), true);
});
test('stale errors are the ones that end a handle', () => {
  for (const n of ['NotFoundError', 'NotAllowedError', 'SecurityError']) assert.equal(H.staleError({ name: n }), true);
  assert.equal(H.staleError({ name: 'AbortError' }), false);
  assert.equal(H.staleError(new Error('x')), false);
});
test('bscName adds .bsc only when there is no .bsc or .json', () => {
  assert.equal(H.bscName('a'), 'a.bsc'); assert.equal(H.bscName('a.bsc'), 'a.bsc'); assert.equal(H.bscName('A.JSON'), 'A.JSON');
});
test('tab bindings: bind, read, unbind', () => {
  T.bindTab(7, { id: 'h1', handle: {}, name: 'x.bsc', mtime: 1, size: 2 });
  assert.equal(T.handleIdOfTab(7), 'h1'); assert.deepEqual(T.boundTabs(), [7]);
  T.unbindTab(7); assert.equal(T.handleOfTab(7), undefined);
});
test('without the web build flag fsaAvailable is false, and big downloads get a sentence', () => {
  assert.equal(S.fsaAvailable(), false);
  assert.equal(S.bigDownloadNote(99e6), null);
  assert.match(S.bigDownloadNote(250e6), /250 MB/);
  assert.doesNotMatch(S.bigDownloadNote(250e6), /[;!]/);
});
test('the session keeps a tab\'s handle id for an unsaved copy and parses it back', () => {
  const s = SC.buildSession([{ title: 'a.bsc', path: 'a.bsc', dirty: false, text: '{}', handle: 'h9' }, { title: 'b', path: null, dirty: true, text: '{}' }], 0, 1);
  assert.equal(s.tabs[0].handle, 'h9'); assert.equal(s.tabs[1].handle, undefined);
  const back = SC.parseSession(JSON.stringify(s));
  assert.equal(back.tabs[0].handle, 'h9');
  assert.equal(SC.planRestore(back, false).tabs[0].handle, 'h9');
});
test('the CSV the browser streams is the same text as the whole CSV (pieces joined)', () => {
  const x = Float64Array.from({ length: 1000 }, (_, i) => i * 1e-6), v = Float64Array.from(x, t => Math.sin(t * 1e4));
  const cols = [{ name: 'V(out)', values: v }];
  const whole = CW.csvText(x, 't', cols, 0, x.length, Infinity);
  assert.equal([...CW.csvPieces(x, 't', cols, 0, x.length, Infinity, 2000)].join(''), whole);
});
