// Keys another program holds as a global hotkey (ui/src/shell/heldKeys.ts; the probe is src-tauri hotkeys.rs): which
// commands lose their key (the user's own bindings included), the notice once per start and its Don't show again for that
// exact set, the at-once check of a key picked in Keyboard shortcuts, and the wording rules of the UI text.
// Run: node --test ui/tests/held-keys.test.mjs
import { test, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const K = await vite.ssrLoadModule('/src/shell/commands.ts');
const H = await vite.ssrLoadModule('/src/shell/heldKeys.ts');

const noop = () => {};
K.register('t.calc', 'Calculators…', 'Ctrl+Shift+C', noop);
K.register('t.saveAs', 'Save as…', 'Ctrl+Shift+S', noop);
K.register('t.palette', 'Command palette', 'Ctrl+K', noop);
K.register('t.redo', 'Redo', 'Ctrl+Y / Ctrl+Shift+Z', noop);
K.register('t.esc', 'Close', 'Esc', noop, undefined, { scope: 'dialog' });
const probeOf = held => async keys => keys.filter(k => held.includes(k));

beforeEach(() => { H.resetHeldForTests(); K.resetAllBindings(); });

test('the commands whose key in force is held, in the app spelling', () => {
  const uses = H.heldInUse(K.allCommands(), ['Ctrl+Shift+C', 'Ctrl+Shift+Z', 'Ctrl+Alt+L']);
  assert.deepEqual(uses.filter(u => u.id.startsWith('t.')).map(u => `${u.id} ${u.key}`), ['t.calc Ctrl+Shift+C', 't.redo Ctrl+Shift+Z']);
  assert.equal(H.isHeld('Ctrl+Shift+C', ['Ctrl+Shift+C']), true);
  assert.equal(H.isHeld('Ctrl+K', ['Ctrl+Shift+C']), false);
  assert.deepEqual(H.heldInUse(K.allCommands(), []), []);
});

test('the start-up check asks for every key in force once, keeps the held set and shows one notice', async () => {
  let asked = null;
  const probe = async keys => { asked = keys; return keys.filter(k => ['Ctrl+Shift+C', 'Ctrl+Shift+S'].includes(k)); };
  const uses = await H.checkHeldAtStart(probe);
  for (const k of ['Ctrl+Shift+C', 'Ctrl+Shift+S', 'Ctrl+K', 'Ctrl+Y', 'Ctrl+Shift+Z']) assert.ok(asked.includes(k), k);
  assert.ok(!asked.includes('Esc'), 'the fixed dialog key is not asked about');
  assert.deepEqual(H.heldKeys.value, ['Ctrl+Shift+C', 'Ctrl+Shift+S']);
  assert.deepEqual(uses.map(u => u.id), ['t.calc', 't.saveAs']);
  assert.deepEqual(H.heldNotice.value.map(u => u.key), ['Ctrl+Shift+C', 'Ctrl+Shift+S']);
  // one per start
  H.dismissHeldNotice(false);
  assert.deepEqual(await H.checkHeldAtStart(probe), []);
  assert.equal(H.heldNotice.value, null);
});

test('the user\'s own key is what counts: a command moved to a held key is listed, one moved away is not', async () => {
  assert.ok(K.setBinding('t.palette', 'Ctrl+Shift+M').ok);
  assert.ok(K.setBinding('t.calc', 'Ctrl+Shift+K').ok);
  const uses = await H.checkHeldAtStart(probeOf(['Ctrl+Shift+C', 'Ctrl+Shift+M']));
  assert.deepEqual(uses.map(u => `${u.id} ${u.key}`), ['t.palette Ctrl+Shift+M']);
});

test('Don\'t show again turns off that exact set of keys only', async () => {
  await H.checkHeldAtStart(probeOf(['Ctrl+Shift+C']));
  assert.ok(H.heldNotice.value);
  H.dismissHeldNotice(true);
  assert.deepEqual(H.heldDismissed.value, ['Ctrl+Shift+C']);
  // next start, same set: no notice, but the held set is still known (Keyboard shortcuts marks it)
  const keep = H.heldDismissed.value;
  H.resetHeldForTests(); H.heldDismissed.value = keep;
  await H.checkHeldAtStart(probeOf(['Ctrl+Shift+C']));
  assert.equal(H.heldNotice.value, null);
  assert.deepEqual(H.heldKeys.value, ['Ctrl+Shift+C']);
  // another start, a new key taken too: announced again
  H.resetHeldForTests(); H.heldDismissed.value = keep;
  await H.checkHeldAtStart(probeOf(['Ctrl+Shift+C', 'Ctrl+Shift+S']));
  assert.deepEqual(H.heldNotice.value.map(u => u.key), ['Ctrl+Shift+C', 'Ctrl+Shift+S']);
});

test('a key picked in Keyboard shortcuts is checked at once and the held set follows', async () => {
  assert.equal(await H.checkKey('Ctrl+Shift+S', probeOf(['Ctrl+Shift+S'])), true);
  assert.deepEqual(H.heldKeys.value, ['Ctrl+Shift+S']);
  assert.equal(await H.checkKey('Ctrl+Shift+S', probeOf([])), false, 'freed in the other program since');
  assert.deepEqual(H.heldKeys.value, []);
  assert.equal(await H.checkKey('', probeOf(['Ctrl+Shift+S'])), false);
});

test('outside the desktop app nothing is held (and nothing is asked)', async () => {
  assert.deepEqual(await H.probeHeld(['Ctrl+Shift+C']), []);
  assert.deepEqual(await H.checkHeldAtStart(), []);
  assert.equal(H.heldNotice.value, null);
});

test('the texts: what to do, no em dash, semicolon or exclamation mark', () => {
  const one = H.heldNoticeText([{ id: 't.calc', label: 'Calculators…', key: 'Ctrl+Shift+C' }]);
  const two = H.heldNoticeText([{ id: 't.calc', label: 'Calculators…', key: 'Ctrl+Shift+C' }, { id: 't.saveAs', label: 'Save as…', key: 'Ctrl+Shift+S' }]);
  assert.match(one, /takes this key before BetterSPICE sees it: Calculators \(Ctrl\+Shift\+C\)\. Pick another key in Keyboard shortcuts/);
  assert.match(two, /these keys .* Calculators \(Ctrl\+Shift\+C\), Save as \(Ctrl\+Shift\+S\)\. Pick other keys/);
  for (const t of [one, two, H.HELD_TEXT]) assert.doesNotMatch(t, /[—;!]/, t);
});
