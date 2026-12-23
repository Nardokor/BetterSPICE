// Bug hunt HX3 round 2: the Updates dialog shows the update server's texts (bs-update net.rs, patch.rs), which are
// clause fragments, as sentences: a capital first letter and a full stop. Before: "this copy has no access to the
// private releases (update.json beside the app). A patch file installs without it (the update file on the project's
// site: HTTP 404)" with a small "this" and no full stop.
// Run: node --test ui/tests/updates-text-hx3.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const U = await vite.ssrLoadModule('/src/shell/Updates.tsx');

test('a server fragment becomes a sentence', () => {
  assert.equal(U.sentence("this copy has no access to the private releases (update.json beside the app). A patch file installs without it (the update file on the project's site: HTTP 404)"),
    "This copy has no access to the private releases (update.json beside the app). A patch file installs without it (the update file on the project's site: HTTP 404).");
  assert.equal(U.sentence('server not reachable (timed out)'), 'Server not reachable (timed out).');
  assert.equal(U.sentence('The rate limit is used up.'), 'The rate limit is used up.');
  // V5: a file name or path at the start keeps its spelling (the patch's "data/new-file.txt could not be replaced")
  assert.equal(U.sentence('data/new-file.txt could not be replaced (test failure). Everything was put back.'), 'data/new-file.txt could not be replaced (test failure). Everything was put back.');
  assert.equal(U.sentence('betterspice.exe: Access is denied'), 'betterspice.exe: Access is denied.');
  assert.equal(U.sentence(''), '');
});

test('the dialog passes the error, the warning and a patch refusal through it', () => {
  const src = fs.readFileSync(path.join(here, '..', 'src', 'shell', 'Updates.tsx'), 'utf8');
  assert.match(src, /update-err" role="alert">\{sentence\(st\.error\)\}/);
  assert.match(src, /\{sentence\(warning\.value\)\}/);
  assert.match(src, /\{sentence\(i\.refusal\)\} Nothing will be changed\./);
});
