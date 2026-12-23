// vite-server.mjs: Vite's createServer for tests. Import it instead of `createServer` from 'vite'.
//
// Vite keeps its bundled dependencies in ui/node_modules/.vite, one folder for every process of the checkout and of the
// worktrees linked to it. Test files run in parallel, and two that found the folder missing or out of date both wrote it:
// one ended with `EPERM: rename ... deps_temp_* -> deps`. Here every server has a cache folder of its own, removed when
// the process ends. A server with `optimizeDeps: { noDiscovery: true }` bundles nothing: it only loads modules into Node,
// which takes packages as they are, so the bundle vite.config.ts asks for (faustwasm, for the page) was never read.
import { randomUUID } from 'node:crypto';
import { rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createServer as viteServer } from 'vite';

const folders = [];
process.on('exit', () => { for (const f of folders) try { rmSync(f, { recursive: true, force: true }); } catch { /* a scanner holds a file: the folder is in the temp folder */ } });

/** An inline plugin's config hook runs after vite.config.ts is merged in, so this empties its list too. */
const noBundle = { name: 'bs-test-no-bundle', config(c) { if (c.optimizeDeps?.noDiscovery) c.optimizeDeps.include = []; } };

/** `createServer` of Vite with a cache folder of its own. `config` is Vite's inline config. */
export function createServer(config = {}) {
  const cacheDir = path.join(os.tmpdir(), `bs-ui-test-vite-${randomUUID()}`);
  folders.push(cacheDir);
  return viteServer({ ...config, cacheDir, plugins: [...(config.plugins ?? []), noBundle] });
}
