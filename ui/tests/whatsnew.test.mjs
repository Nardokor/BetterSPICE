// "What's new" after an update (ui/src/shell/whatsnew.ts). Run: node --test ui/tests/whatsnew.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('./ts-hooks.mjs', import.meta.url);
const { WHATS_NEW, plainVersion, notesFor, toShowAtStart } = await import('../src/shell/whatsnew.ts');

test('versions are read from the forms the app writes', () => {
  assert.equal(plainVersion('0.4.0'), '0.4.0');
  assert.equal(plainVersion('v0.4.0'), '0.4.0');
  assert.equal(plainVersion('0.4.0-beta.2'), '0.4.0');
  assert.equal(plainVersion('0.4.0 (browser)'), '0.4.0');
  assert.equal(plainVersion(''), '');
  assert.equal(plainVersion(null), '');
});

test('shown on the first start after the version changed, once', () => {
  assert.equal(toShowAtStart('0.3.8', '0.4.0')?.version, '0.4.0');
  assert.equal(toShowAtStart(null, '0.4.0')?.version, '0.4.0');      // an install from before this note existed
  assert.equal(toShowAtStart('0.4.0', '0.4.0'), null);                // seen
  assert.equal(toShowAtStart('v0.4.0', '0.4.0-beta'), null);
  assert.equal(toShowAtStart('0.4.0', '0.4.1')?.version, '0.4.1');   // 0.4.1 has notes of its own
  assert.equal(toShowAtStart('0.4.1', '0.4.2')?.version, '0.4.2');   // 0.4.2 has notes of its own
  assert.equal(toShowAtStart('0.4.2', '0.4.3'), null);                // a patch without notes shows nothing
  assert.equal(toShowAtStart('0.4.3', '0.5.0')?.version, '0.5.0');   // 0.5.0 has notes of its own
  assert.equal(toShowAtStart('0.5.0', '0.6.0')?.version, '0.6.0');   // 0.6.0 has notes of its own
  assert.equal(toShowAtStart('0.6.0', '0.7.0')?.version, '0.7.0');   // 0.7.0 has notes of its own
  assert.equal(toShowAtStart('0.7.0', '0.7.1')?.version, '0.7.1');   // 0.7.1 has notes of its own
  assert.equal(toShowAtStart('0.7.1', '0.8.0')?.version, '0.8.0');   // 0.8.0 has notes of its own
  assert.equal(toShowAtStart('0.8.0', '0.8.1')?.version, '0.8.1');   // 0.8.1 has notes of its own
  assert.equal(toShowAtStart('0.8.1', '0.8.2')?.version, '0.8.2');   // 0.8.2 has notes of its own
  assert.equal(toShowAtStart('0.8.2', '0.8.3')?.version, '0.8.3');   // 0.8.3 has notes of its own
  assert.equal(toShowAtStart('0.8.3', '0.9.0')?.version, '0.9.0');   // 0.9.0 has notes of its own
  assert.equal(toShowAtStart('0.9.0', '1.0.0')?.version, '1.0.0');   // 1.0.0 has notes of its own
  assert.equal(toShowAtStart('1.0.0', '1.1.0')?.version, '1.1.0');   // 1.1.0 has notes of its own
  assert.equal(toShowAtStart('1.1.0', '1.2.0')?.version, '1.2.0');   // 1.2.0 has notes of its own
  assert.equal(toShowAtStart('1.2.0', '1.3.0')?.version, '1.3.0');   // 1.3.0 has notes of its own
  assert.equal(toShowAtStart('0.3.8', ''), null);                     // no version known yet
});

test('an update that skips a version with notes shows those notes (0.4.1 hunt: 0.3.8 to 0.4.1 showed nothing)', () => {
  assert.equal(toShowAtStart('0.3.8', '0.4.3')?.version, '0.4.2');   // the newest notes since the version last seen
  assert.equal(toShowAtStart(null, '0.4.3')?.version, '0.4.2');      // a 0.3.x install (no notes seen) straight to 0.4.3
  assert.equal(toShowAtStart('0.4.1', '0.5.0')?.version, '0.5.0');   // the newest notes win
  assert.equal(toShowAtStart('0.4.2', '0.4.3'), null);                // patches after the notes were seen
  assert.equal(toShowAtStart('0.4.1', '0.4.0'), null);                // an older version started again
  assert.equal(toShowAtStart('0.3.10', '0.4.0')?.version, '0.4.0');   // numbers, not text, are compared
  assert.equal(toShowAtStart('0.4.10', '0.4.9'), null);
});

test('1.3.0 is listed first, in plain words, with its features', () => {
  const n = notesFor('1.3.0');
  assert.ok(n && n === WHATS_NEW[0], 'newest first');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['vendor models live', 'loss model', 'faust', 'german, japanese, polish and turkish', 'everyone on this pc', 'generic tag', 'report-problem']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]|NaN|undefined/, text); assert.ok(it.text.length < 200, `short: ${it.title}`); }
});

test('1.2.0 is listed second, in plain words, with its features', () => {
  const n = notesFor('1.2.0');
  assert.ok(n && n === WHATS_NEW[1], 'second');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['faust', 'chinese', 'language packs']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]|NaN|undefined/, text); assert.ok(it.text.length < 400, `short: ${it.title}`); }
});

test('1.1.0 is listed third, in plain words, with its features', () => {
  const n = notesFor('1.1.0');
  assert.ok(n && n === WHATS_NEW[2], 'second');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['suggest a feature', 'unverified', 'corrected from datasheet', 'live view', 'ngspice']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]|NaN|undefined/, text); assert.ok(it.text.length < 400, `short: ${it.title}`); }
});

test('1.0.0 is listed fourth, in plain words, with its features', () => {
  const n = notesFor('1.0.0');
  assert.ok(n && n === WHATS_NEW[3], 'second');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['report a problem', 'physical quantit', 'duty cycle', 'live view', 'empty schematic', 'recover unsaved circuits', 'datasheet checked', '4k7']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]|NaN|undefined/, text); assert.ok(it.text.length < 400, `short: ${it.title}`); }
});

test('0.9.0 is listed third, in plain words, with its features', () => {
  const n = notesFor('0.9.0');
  assert.ok(n && n === WHATS_NEW[4], 'third');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['bypass', 'ctrl+shift+d', 'temperature', 'corners', 'import', 'multisim', 'altium', '1n5819', 'live view']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]|NaN|undefined/, text); assert.ok(it.text.length < 400, `short: ${it.title}`); }
});

test('0.8.3 is listed fourth, in plain words, with its fixes', () => {
  const n = notesFor('0.8.3');
  assert.ok(n && n === WHATS_NEW[5], 'fourth');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['slate', 'unsaved', 'freeze', 'file > quit', 'open log folder', 'undo']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.8.2 is listed second, in plain words, with its features', () => {
  const n = notesFor('0.8.2');
  assert.ok(n && n === WHATS_NEW[6], 'second, after 0.8.3');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['graphite', 'open in browser', 'share link', 'bspicesim.com/view/', 'undo', 'phones', '820 px', 'help > betterspice website']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.8.1 lists its features in plain words', () => {
  const n = notesFor('0.8.1');
  assert.ok(n && n === WHATS_NEW[7], 'second, after 0.8.2');
  // 0.8.1 shipped with two items a little over 240 characters; they stay as released
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 300, `short: ${it.title}`); }
});

test('0.8.0 lists its features in plain words', () => {
  const n = notesFor('0.8.0');
  assert.ok(n && n === WHATS_NEW[8], 'third, after 0.8.2 and 0.8.1');
  const all = n.items.map(i => `${i.title} ${i.text}`).join(' | ').toLowerCase();
  for (const w of ['digits', 'divider', 'slider', 'memory', 'vendor', 'relay', 'live view', 'fallback', '--timeout', 'test suite']) assert.ok(all.includes(w), w);
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.7.1 lists its features in plain words', () => {
  const n = notesFor('0.7.1');
  assert.ok(n && n === WHATS_NEW[9], 'fourth, after 0.8.2, 0.8.1 and 0.8.0');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.7.0 lists its features in plain words', () => {
  const n = notesFor('0.7.0');
  assert.ok(n && n === WHATS_NEW[10], 'fifth');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.6.0 lists its features in plain words', () => {
  const n = notesFor('0.6.0');
  assert.ok(n && n === WHATS_NEW[11], 'sixth');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.5.0 lists its features in plain words', () => {
  const n = notesFor('0.5.0');
  assert.ok(n && n === WHATS_NEW[12], 'seventh');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.4.2 lists its features in plain words', () => {
  const n = notesFor('0.4.2');
  assert.ok(n && n === WHATS_NEW[13], 'eighth');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.4.1 lists its features in plain words', () => {
  const n = notesFor('0.4.1');
  assert.ok(n && n === WHATS_NEW[14], 'ninth');
  for (const it of n.items) { const text = `${it.title} ${it.text}`; assert.doesNotMatch(text, /[—;!]/, text); assert.ok(it.text.length < 240, `short: ${it.title}`); }
});

test('0.4.0 lists the new features in plain words', () => {
  const r = notesFor('0.4.0');
  assert.ok(r && r === WHATS_NEW[15], 'tenth, after 0.8.2, 0.8.1, 0.8.0, 0.7.1, 0.7.0, 0.6.0, 0.5.0, 0.4.2 and 0.4.1');
  const titles = r.items.map(i => i.title.toLowerCase()).join(' | ');
  for (const w of ['live look', 'library', 'inspector', 'probe', 'maximum step', 'oscillator', 'threads']) assert.match(titles, new RegExp(w), w);
  for (const it of r.items) {
    const text = `${it.title} ${it.text}`;
    // the UI writing rules: no em dashes, no semicolons, no exclamation marks
    assert.doesNotMatch(text, /[\u2014;!]/, text);
    assert.ok(it.text.length < 240, `short: ${it.title}`);
  }
});
