// The dev server gives every parts/library file and example the app imports as a module, in the app's mode and in the web
// app's mode. Vite 8.3.7 checks the allowed folders for `?raw` imports too: web mode had none set, so each
// `parts/library/*.bspart?import&raw` came back as the plain file and the app logged "parts/library read failed".
// Run: node --test ui/tests/dev-server-library.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const ui = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const library = path.resolve(ui, '../parts/library');

for (const mode of ['development', 'web']) {
  test(`${mode} mode serves the parts library as modules`, async () => {
    const cacheDir = mkdtempSync(path.join(os.tmpdir(), 'bs-dev-library-'));
    const vite = await createServer({ root: ui, mode, cacheDir, logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true, include: [] } });
    const web = http.createServer(vite.middlewares);
    try {
      await new Promise(ok => web.listen(0, '127.0.0.1', ok));
      const base = `http://127.0.0.1:${web.address().port}`;
      const get = async u => { const r = await fetch(base + u); return { status: r.status, type: r.headers.get('content-type') ?? '', text: await r.text() }; };
      const page = await get('/src/editor/userlib.ts');
      const urls = [...page.text.matchAll(/import\("([^"]+\/parts\/library\/[^"]+)"\)/g)].map(m => m[1]);
      const files = readdirSync(library).filter(f => /\.(bspart|bssym)$/.test(f));
      assert.equal(urls.length, files.length, 'one import per library file');
      for (const u of urls) {
        const r = await get(u), file = path.basename(u.split('?')[0]);
        assert.equal(r.status, 200, `${u}: status ${r.status}`);
        assert.match(r.type, /javascript/, `${u}: served as "${r.type}"`);
        const text = JSON.parse(/^export default (".*")/s.exec(r.text)?.[1] ?? 'null');
        assert.equal(text, readFileSync(path.join(library, decodeURIComponent(file)), 'utf8'), file);
      }
      const index = await get((await get('/src/panels/examples/data.ts')).text.match(/import\("([^"]+\/examples\/index\.json[^"]*)"\)/)[1]);
      assert.equal(index.status, 200, 'examples/index.json');
      assert.match(index.type, /javascript/, 'examples/index.json');
    } finally {
      web.closeAllConnections();
      await new Promise(ok => web.close(ok));
      await vite.close();
      rmSync(cacheDir, { recursive: true, force: true });
    }
  });
}
