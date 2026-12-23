// UX-11: the export dialogs suggested "untitled_2.svg" for a circuit saved as save-test.bsc: the circuit's inner name is not
// the file's name. The suggestion is the open file's own name; a circuit that was never saved keeps its own name.
// Tests 1-2 call state/circuit.ts's exportBase directly. Test 3 opens a saved circuit and runs the real exporters
// (panels/report/report.ts generateReport, share/share.ts exportInteractiveHtml) through a browser stub, then checks
// the file name each one offered to save. The two component handlers (ExportImage.tsx, ShareDialog.tsx) have no DOM
// renderer here, so their call of the same builder stays a text check (stated where it is used).
// Run: node --test ui/tests/export-name.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
import { runBrowserChecks, childMain } from './browser-stub.mjs';

/** The child side of test 3: a saved circuit, then the two real exporters and the names they offer. */
async function nameChecks(M, stub) {
  const BS = String.fromCharCode(92);
  const doc = name => ({ bsc: 1, name, parts: [], wires: [], labels: [], probes: [] });
  M.C.openDoc(doc('untitled 2'), 'C:' + BS + 'work' + BS + 'Save-Test.bsc');
  globalThis.fetch = async () => ({ ok: true, text: async () => '<html><title>BetterSPICE viewer</title><script id="bs-wasm"></script><!--BS_CIRCUIT--></html>' });
  const share = await M.SH.exportInteractiveHtml();
  stub.downloads.length = 0;
  await M.R.generateReport({ sections: [], runMissing: false });
  return { share: share && share.name, downloads: [...stub.downloads] };
}

if (process.env.BSPICE_CHECK_CHILD) await childMain(nameChecks);

const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const C = await vite.ssrLoadModule('/src/state/circuit.ts');
const BS = String.fromCharCode(92);
const doc = name => ({ bsc: 1, name, parts: [], wires: [], labels: [], probes: [] });

test('a saved circuit suggests its file name, not its inner name', () => {
  C.openDoc(doc('untitled 2'), 'C:' + BS + 'work' + BS + 'Save-Test.bsc');
  assert.equal(C.exportBase(), 'Save-Test');
  C.openDoc(doc('untitled 2'), '/home/a/save-test.bsc');
  assert.equal(C.exportBase(), 'save-test');
  C.openDoc(doc('x'), 'My circuit v2.bsc');
  assert.equal(C.exportBase(), 'My circuit v2');
});
test('a circuit that was never saved keeps its own name, made safe', () => {
  C.openDoc(doc('Isolated grounds: transformer'), null);
  assert.equal(C.exportBase(), 'isolated_grounds_transformer');
  C.openDoc(doc(''), null);
  assert.equal(C.exportBase(), 'circuit');
});
test('the exporters suggest the open file name, not the circuit inner name', async () => {
  const d = await runBrowserChecks(import.meta.url, [['C', 'state/circuit.ts'], ['R', 'panels/report/report.ts'], ['SH', 'share/share.ts']]);
  assert.equal(d.share, 'Save-Test.html', 'the interactive HTML file');
  assert.ok(d.downloads.includes('Save-Test-report.html'), `the report file: ${JSON.stringify(d.downloads)}`);
  // the two component save handlers (hook functions; no DOM renderer in this checkout) call the same builder
  const read = f => fs.readFileSync(path.join(here, '..', f), 'utf8');
  assert.match(read('src/panels/export/ExportImage.tsx'), /C\.exportBase\(\)/);
  assert.match(read('src/panels/share/ShareDialog.tsx'), /C\.exportBase\(info\?\.doc\) \+ '\.bsc'/);
});
