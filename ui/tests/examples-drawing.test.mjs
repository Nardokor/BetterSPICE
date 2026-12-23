// Every example passes the drawing check of tools/validate-examples (no part on top of another, no wire through a body),
// and that check reads the stored turn of a one-pin part: its pin alone does not say on which side the body lies.
// Run: node --test ui/tests/examples-drawing.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';

const tools = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../tools/validate-examples');
const { bodyOf } = await import(pathToFileURL(path.join(tools, 'lib/check.mjs')).href);

test('a one-pin part lies where its rotation and mirror put it', () => {
  const body = t => bodyOf({ id: 'J1', type: 'conn', pins: [[10, 10]], p: { n: 1 }, ...t }).rect;
  assert.deepEqual(body({}), [11, 9, 15, 11]);
  assert.deepEqual(body({ mirror: true }), [5, 9, 9, 11]);
  assert.deepEqual(body({ rot: 1 }), [9, 11, 11, 15]);
  assert.deepEqual(body({ rot: 2 }), [5, 9, 9, 11]);
  assert.deepEqual(body({ rot: 3 }), [9, 5, 11, 9]);
});

test('every example passes the drawing check', () => {
  const r = spawnSync(process.execPath, [path.join(tools, 'validate.mjs')], { encoding: 'utf8', timeout: 170000, windowsHide: true });
  assert.equal(r.status, 0, r.stdout.slice(0, 2000) + r.stderr.slice(0, 500));
});
