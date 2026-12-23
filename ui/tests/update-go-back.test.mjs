// LO1, REL-12: a way back to the version before an update. A patch only goes forward (bs-update patch.rs refusal), so the
// Updates dialog offers "Go back to <version>" (the version before the last update the app installed: update.rs
// previous_version) with the steps to get there: the full setup (0.5.0 or older), or the 0.5.0 full setup then that version's patch (0.6.0 on), and opens its release page.
// The Rust side (history note, release page address) is tested in src-tauri update.rs. Run: node --test ui/tests/update-go-back.test.mjs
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

test('the steps back say what the app cannot do, name the version, the setup to use and the update check', () => {
  const w = U.goBackSteps('0.9.0', '1.0.0', 'windows-x64');
  assert.match(w.lead, /cannot be undone from inside BetterSPICE: a patch only goes forward/);
  assert.match(w.lead, /go back to 0\.9\.0/);
  // 0.9.0 is a patch-only release on Windows: the 0.5.0 full setup first, then the 0.9.0 patch
  assert.match(w.lead, /install the 0\.5\.0 full setup first, then the patch of 0\.9\.0/);
  assert.match(w.steps[0], /setup for Windows .* of 0\.5\.0/);
  assert.match(w.steps[1], /Uninstall before installing/);
  assert.match(w.steps[1], /Delete the application data unticked/);
  assert.match(w.steps[2], /BetterSPICE-0\.9\.0-Windows-Patch\.exe/);
  assert.match(w.steps[3], /offers 1\.0\.0 again/);
  // 0.5.0 and older are full setups: one install, no patch step
  const old = U.goBackSteps('0.5.0', '1.0.0', 'windows-x64');
  assert.doesNotMatch(old.lead, /first/);
  assert.match(old.steps[0], /setup for Windows .* of 0\.5\.0/);
  assert.equal(old.steps.length, 3);
  assert.match(w.after, /not touched/);
  assert.match(U.goBackSteps('0.9.0', '1.0.0', 'macos-arm64').steps[0], /\.dmg/);
  assert.match(U.goBackSteps(null, '1.0.0', 'linux-deb-x86_64').lead, /go back to an earlier version/);
  assert.match(U.goBackSteps(null, '1.0.0', 'linux-deb-x86_64').steps[0], /AppImage, \.deb/);
  for (const t of [w.lead, ...w.steps, w.after]) assert.ok(!/;|—/.test(t), t);
});

test('the dialog offers the way back while nothing is being installed, and opens the release page through the backend', () => {
  const src = fs.readFileSync(path.join(here, '..', 'src', 'shell', 'Updates.tsx'), 'utf8');
  assert.match(src, /previous\?: string \| null/);
  assert.match(src, /st\.s === 'none' \|\| st\.s === 'error' \|\| st\.s === 'found'/);
  assert.match(src, /invoke<string>\('open_release_page', \{ version: st\.version \}\)/);
  const lib = fs.readFileSync(path.join(here, '..', '..', 'src-tauri', 'src', 'lib.rs'), 'utf8');
  assert.match(lib, /update::open_release_page,/);
});
