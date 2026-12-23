// The user's own keys: rebind, conflicts (replace / cancel), clear, reset one, reset all, only the differences are saved,
// the saved keys come back after a restart, and every hint reads the key from the registry.
//
// Behaviour test (item 3.7): the first ten tests below already ran the real registry with a small table of stand-in
// commands. The last two tests used to read `coreCommands.ts`, `editor/keys.ts`, `StatusBar.tsx`, `Toolbar.tsx` and the
// tour files as text. They now read the real shipped command table (command-table.mjs, the same registry the shell
// fills), match a key press to its command, render the hook-free StatusBar before and after a rebind, and read the tours'
// exported step data.
// Run: node --test ui/tests/keybindings.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
import { loadCommandTable, textOf, uiServerConfig } from './command-table.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
// a storage the app can write its preferences to (node has none)
const store = new Map();
globalThis.localStorage = { getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)), removeItem: k => store.delete(k) };
const server = () => createServer(uiServerConfig());
const vite = await server();
after(() => vite.close());
const K = await vite.ssrLoadModule('/src/shell/commands.ts');
const saved = () => JSON.parse(store.get('bs.prefs') || '{}').keys;

const noop = () => {};
K.registerAll([
  { id: 'edit.rotate', label: 'Rotate', hotkey: 'Space', scope: 'editor', run: noop },
  { id: 'edit.rotateCcw', label: 'Rotate counter-clockwise', hotkey: 'Shift+Space', scope: 'editor', run: noop },
  { id: 'sim.toggle', label: 'Run / pause live simulation', hotkey: 'Ctrl+R', scope: 'editor', run: noop },
  { id: 'edit.redo', label: 'Redo', hotkey: 'Ctrl+Y / Ctrl+Shift+Z', scope: 'editor', run: noop },
  { id: 'place.res', label: 'Resistor', hotkey: 'R', scope: 'editor', run: noop },
  { id: 'place.cap', label: 'Capacitor', hotkey: 'C', scope: 'editor', run: noop },
  { id: 'tool.nokey', label: 'A command without a key', run: noop },
  { id: 'escape', label: 'Close dialog', hotkey: 'Esc', scope: 'dialog', run: noop },
]);
const key = id => K.getCommand(id).hotkey;

test('the defaults are the shipped keys and nothing is saved', () => {
  assert.equal(key('edit.rotate'), 'Space');
  assert.equal(key('sim.toggle'), 'Ctrl+R');
  assert.deepEqual(K.keyOverrides.value, {});
  assert.equal(K.hotkeyOf('sim.toggle'), 'Ctrl+R');
  assert.equal(K.findCommand('Space').id, 'edit.rotate');
  assert.equal(K.findCommand('Shift+Space').id, 'edit.rotateCcw');
});

test('rebinding moves the key, the hint and the lookup', () => {
  assert.deepEqual(K.setBinding('sim.toggle', 'Ctrl+Alt+P'), { ok: true });
  assert.equal(key('sim.toggle'), 'Ctrl+Alt+P');
  assert.equal(K.hotkeyOf('sim.toggle'), 'Ctrl+Alt+P');
  assert.equal(K.hotkeyParen('sim.toggle'), ' (Ctrl+Alt+P)');
  assert.equal(K.findCommand('Ctrl+Alt+P').id, 'sim.toggle');
  assert.equal(K.findCommand('Ctrl+R'), undefined);
  assert.equal(K.bindingChanged('sim.toggle'), true);
  assert.equal(K.getCommand('sim.toggle').defaultHotkey, 'Ctrl+R');
});

test('only the differences are saved, and they survive a restart', async () => {
  assert.deepEqual(saved(), { 'sim.toggle': 'Ctrl+Alt+P' });
  K.setBinding('place.res', 'F2');
  assert.deepEqual(saved(), { 'sim.toggle': 'Ctrl+Alt+P', 'place.res': 'F2' });
  // restart: a new app instance reads the saved preferences before it registers its commands
  const v2 = await server();
  try {
    const K2 = await v2.ssrLoadModule('/src/shell/commands.ts');
    K2.registerAll([
      { id: 'sim.toggle', label: 'Run / pause', hotkey: 'Ctrl+R', run: noop },
      { id: 'place.res', label: 'Resistor', hotkey: 'R', run: noop },
      { id: 'place.cap', label: 'Capacitor', hotkey: 'C', run: noop },
    ]);
    assert.equal(K2.getCommand('sim.toggle').hotkey, 'Ctrl+Alt+P');
    assert.equal(K2.getCommand('place.res').hotkey, 'F2');
    assert.equal(K2.getCommand('place.cap').hotkey, 'C');
    // a later default change reaches whoever did not change that key
    K2.registerAll([{ id: 'place.cap', label: 'Capacitor', hotkey: 'Shift+C', run: noop }]);
    assert.equal(K2.getCommand('place.cap').hotkey, 'Shift+C');
  } finally { await v2.close(); }
});

test('a key another command has: conflict, Cancel leaves both, Replace moves it', () => {
  const r = K.setBinding('place.cap', 'F2');
  assert.equal(r.ok, false);
  assert.deepEqual(r.conflicts.map(c => c.id), ['place.res']);
  assert.equal(key('place.cap'), 'C', 'nothing changed');
  assert.equal(key('place.res'), 'F2');
  assert.deepEqual(K.setBinding('place.cap', 'F2', true), { ok: true });
  assert.equal(key('place.cap'), 'F2');
  assert.equal(key('place.res'), undefined, 'the other command lost it');
  assert.equal(K.findCommand('F2').id, 'place.cap');
  assert.equal(saved()['place.res'], '', 'saved as "no key"');
});

test('replacing one of two keys leaves the other', () => {
  assert.deepEqual(K.setBinding('place.res', 'Ctrl+Y', true), { ok: true });
  assert.equal(key('edit.redo'), 'Ctrl+Shift+Z');
  assert.equal(K.findCommand('Ctrl+Y').id, 'place.res');
  assert.equal(K.findCommand('Ctrl+Shift+Z').id, 'edit.redo');
});

test('clear removes the key, reset brings the default back', () => {
  assert.deepEqual(K.setBinding('sim.toggle', ''), { ok: true });
  assert.equal(key('sim.toggle'), undefined);
  assert.equal(K.hotkeyOf('sim.toggle'), '');
  assert.equal(K.hotkeyParen('sim.toggle'), '');
  assert.equal(saved()['sim.toggle'], '');
  K.resetBinding('sim.toggle');
  assert.equal(key('sim.toggle'), 'Ctrl+R');
  assert.equal('sim.toggle' in saved(), false, 'a key at its default is not stored');
  // setting the default again also stores nothing
  K.setBinding('sim.toggle', 'F3'); K.setBinding('sim.toggle', 'Ctrl+R');
  assert.equal('sim.toggle' in saved(), false);
});

test('reserved keys cannot be taken', () => {
  for (const k of ['Esc', 'F1', 'Ctrl+Shift+R']) {
    const r = K.setBinding('place.cap', k);
    assert.equal(r.ok, false, k);
    assert.ok(r.why, k);
  }
  assert.equal(key('place.cap'), 'F2');
  assert.ok(K.reservedReason('Esc') && K.reservedReason('F1') && !K.reservedReason('F2'));
});

test('a command without a key can be given one', () => {
  assert.equal(K.hotkeyOf('tool.nokey'), '');
  assert.deepEqual(K.setBinding('tool.nokey', 'Ctrl+Alt+K'), { ok: true });
  assert.equal(K.findCommand('Ctrl+Alt+K').id, 'tool.nokey');
});

test('reset all puts every default back', () => {
  assert.ok(Object.keys(saved()).length > 2);
  K.resetAllBindings();
  assert.deepEqual(K.keyOverrides.value, {});
  assert.deepEqual(saved(), {});
  assert.equal(key('place.cap'), 'C');
  assert.equal(key('place.res'), 'R');
  assert.equal(key('edit.redo'), 'Ctrl+Y / Ctrl+Shift+Z');
  assert.equal(key('tool.nokey'), undefined);
});

test('a dialog-only command does not clash with a canvas one', () => {
  assert.equal(K.conflictsFor('place.cap', 'Esc').length, 0);
});

/* ------------------------------------------------ the shipped command table (item 3.7) ------------------------------------------------ */
// a second Vite instance and its own registry: the real commands register into it, the stand-in table above stays as it is.
// The stand-in table shares this storage, so start the real registry from a viewer with nothing saved (the tests above
// rebind keys and save them); the two are separate module instances.
store.delete('bs.prefs');
const real = await loadCommandTable();
after(real.close);
const R = real.K;
const STATUS = await real.load('/src/shell/StatusBar.tsx');
const EDITOR_KEYS = (await real.load('/src/editor/keys.ts')).EDITOR_KEYS;
const QUICK = (await real.load('/src/tutorial/steps-quick.ts')).QUICK;
const CHAPTERS = (await real.load('/src/tutorial/steps-full.ts')).CHAPTERS;

/** every string in the tours' exported data (step bodies, titles, Try-it texts; functions and cues are skipped) */
function tourTexts(v, out = [], depth = 0) {
  if (depth > 8 || v == null) return out;
  if (typeof v === 'string') out.push(v);
  else if (Array.isArray(v)) for (const x of v) tourTexts(x, out, depth + 1);
  else if (typeof v === 'object') for (const x of Object.values(v)) tourTexts(x, out, depth + 1);
  return out;
}

test('the shipped defaults: Space rotates, Shift+Space turns back, Ctrl+R runs, F5 stays Simulate', () => {
  assert.deepEqual(R.keyOverrides.value, {});
  const shipped = id => R.getCommand(id).hotkey;
  assert.equal(shipped('edit.rotate'), 'Space');
  assert.equal(shipped('edit.rotateCcw'), 'Shift+Space');
  assert.equal(shipped('sim.toggle'), 'Ctrl+R');
  assert.equal(shipped('sim.simulate'), 'F5');
  // the registry is what a key press is matched against, so the press reaches that command
  assert.equal(R.findCommand('Space').id, 'edit.rotate');
  assert.equal(R.findCommand('Shift+Space').id, 'edit.rotateCcw');
  assert.equal(R.findCommand('Ctrl+R').id, 'sim.toggle');
  assert.equal(R.findCommand('F5').id, 'sim.simulate');
  // the editor's own key table names the same key for the same action (docs/HOTKEYS.md is generated from it)
  const row = EDITOR_KEYS.find(r => r.keys === 'Ctrl+R');
  assert.ok(row, 'the editor key table has the Ctrl+R row');
  assert.equal(row.action, 'Run / pause the live simulation');
  assert.equal(R.hotkeyOf('sim.toggle'), 'Ctrl+R');
});

test('hints are read from the registry, not typed', () => {
  // a hint fragment from the real registry
  assert.equal(R.hotkeyParen('sim.toggle'), ' (Ctrl+R)');
  assert.equal(R.hotkeyOf('sim.toggle'), 'Ctrl+R');
  R.setBinding('sim.toggle', 'Ctrl+Alt+P');
  try {
    assert.equal(R.hotkeyParen('sim.toggle'), ' (Ctrl+Alt+P)');
    // the status bar is hook-free: call it and read what it draws
    const text = textOf(STATUS.StatusBar()).join(' ');
    assert.match(text, /Ctrl\+Alt\+P run/, 'the status bar hint shows the key the user gave it');
    assert.doesNotMatch(text, /Ctrl\+R run/, 'the shipped key is not typed there');
  } finally { R.resetAllBindings(); }
  // the toolbar has hooks (no DOM runner in this checkout): the smallest check that it asks the registry, not a literal
  const toolbar = fs.readFileSync(new URL('../src/shell/Toolbar.tsx', import.meta.url), 'utf8');
  assert.match(toolbar, /hotkeyParen\('sim\.toggle'\)/);
  assert.ok(!/\(Ctrl\+R\)/.test(toolbar), 'the Simulate tooltip does not type the key');
  // the tours show the run key through the {key:...} token (Tutorial.tsx fills it from the registry), never as a typed
  // Space keycap; tour-integrity (item 3.7, set 2) checks every token names a registered command
  const tours = QUICK.concat(...CHAPTERS.map(c => c.steps));
  const texts = tourTexts(tours);
  assert.ok(texts.some(t => t.includes('{key:sim.toggle}')), 'the tours name the run key through the registry');
  assert.deepEqual(texts.filter(t => t.includes('<kbd>Space</kbd>')), [], 'no tour types the rebindable Space key');
});
