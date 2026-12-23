import { defineConfig, type Plugin, type UserConfig } from 'vite';
import preact from '@preact/preset-vite';
import { rmSync, readFileSync, existsSync, mkdirSync, copyFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath, URL } from 'node:url';
import { deflateRawSync } from 'node:zlib';
import { webBuild } from './vite-web.ts';
import { execSync } from 'node:child_process';

// the commit this build was made from, shown in Help > Report a problem (empty when git is not there)
const COMMIT = (() => { try { return execSync('git rev-parse --short=10 HEAD', { stdio: ['ignore', 'pipe', 'ignore'], timeout: 5000 }).toString().trim(); } catch { return ''; } })();

// public/catalog/model-status (139 MB) is the `bspice models validate` cache: the pipeline reads it from
// ui/public/catalog on disk and the page never fetches it. Copied into dist it doubled the bundle and was embedded
// (compressed) into the desktop exe, adding minutes to every release build.
function dropPipelineData(): Plugin {
  let outDir = 'dist';
  return {
    name: 'betterspice-drop-pipeline-data',
    apply: 'build',
    configResolved(c) { outDir = resolve(c.root, c.build.outDir); },
    closeBundle() { rmSync(join(outDir, 'catalog', 'model-status'), { recursive: true, force: true }); },
  };
}


// The main build carries the single-file viewer template (dist-viewer/viewer-single.html, made by `npm run build:viewer`)
// as dist/viewer/single.html when it exists: File > Export > Interactive HTML fills it with a circuit. Without the file the
// main build is exactly what it was, and the export says the template is missing.
function carryViewerTemplate(): Plugin {
  let outDir = 'dist', root = '.';
  return {
    name: 'betterspice-carry-viewer-template',
    apply: 'build',
    configResolved(c) { outDir = resolve(c.root, c.build.outDir); root = c.root; },
    closeBundle() {
      const src = join(root, 'dist-viewer', 'viewer-single.html');
      if (!existsSync(src)) return;
      mkdirSync(join(outDir, 'viewer'), { recursive: true });
      copyFileSync(src, join(outDir, 'viewer', 'single.html'));
    },
  };
}

const alias: Record<string, string> = { '@': fileURLToPath(new URL('./src', import.meta.url)), '@fonts': fileURLToPath(new URL('./src/viewer/fonts-site.css', import.meta.url)) };

// ---- the viewer build (`vite build --mode viewer`) and its single-file form (`--mode single`) ----
const here = fileURLToPath(new URL('.', import.meta.url));
/** the app's version (package.json, bumped with tauri.conf.json at each release): the About box and Report a problem of a
 *  build that has no app_info (a browser build) show it, not a fixed literal */
const VERSION = String(JSON.parse(readFileSync(join(here, 'package.json'), 'utf8')).version ?? '');
const SINGLE_FONT_FACES = ['barlow-latin-400', 'barlow-latin-500', 'barlow-latin-600', 'barlow-latin-700', 'jetbrains-mono-latin-400', 'jetbrains-mono-latin-500'];

/** Parts of the app the viewer never runs but the editor imports for test and desktop hooks (the AI bridge, the symbol
 *  editor, the updater), and the Faust tab of the dock with the Faust player and worker (only Export Faust > Listen,
 *  which the viewer has not, opens it). They become empty modules so their code, and what only they pull in (the 644
 *  example circuits behind the bridge, faustwasm), stays out of the viewer. */
const VIEWER_STUBS = /[\/]src[\/](agent[\/]bridge|symbol-editor[\/]index|shell[\/]Updates|panels[\/]faust[\/]FaustPanel|faust[\/](client|player))\.(ts|tsx)$/;
const STUB_ID = '\0bs-stub';
function viewerStubs(): Plugin {
  return {
    name: 'betterspice-viewer-stubs',
    enforce: 'pre',
    async resolveId(source, importer, opts) {
      // relative, `@/` or absolute: Vite 8 hands the plugin `@/` imports with the alias already applied
      if (!importer || !/^(\.|@\/|\/|[A-Za-z]:[\\/])/.test(source)) return null;
      const r = await this.resolve(source, importer, { ...opts, skipSelf: true });
      return r && VIEWER_STUBS.test(r.id) ? STUB_ID : null;
    },
    load(id) { return id === STUB_ID ? 'export {}; export const Updates = () => null; export const UpdateDialog = () => null; export const FaustPanel = () => null;' : null; },
  };
}

/** viewer.html is served as index.html; static files the page links to (favicon, fonts) are copied, the catalog is not. */
function viewerSite(): Plugin {
  let outDir = 'dist-viewer';
  return {
    name: 'betterspice-viewer-site',
    apply: 'build',
    enforce: 'post',
    configResolved(c) { outDir = resolve(c.root, c.build.outDir); },
    generateBundle(_o, bundle) {
      const h = bundle['viewer.html'];
      if (h && h.type === 'asset') {
        delete bundle['viewer.html'];
        this.emitFile({ type: 'asset', fileName: 'index.html', source: String(h.source).replace('<!--BS_HEAD-->', '').replace('<!--BS_CIRCUIT-->', '') });
      }
    },
    closeBundle() {
      copyFileSync(join(here, 'public', 'favicon.svg'), join(outDir, 'favicon.svg'));
    },
  };
}

/** The single file: the page, its script, its styles, the engine (deflated, base64) in one .html with a place for the
 *  circuit. Fonts: the six Latin faces the UI uses, inline. */
function viewerSingle(page = 'viewer.html', out = 'viewer-single.html', engine = true): Plugin {
  const wasmPath = join(here, 'src', 'engine', 'wasm', 'pkg', 'bs_wasm_bg.wasm');
  return {
    name: 'betterspice-viewer-single',
    apply: 'build',
    enforce: 'post',
    generateBundle(_o, bundle) {
      const h = bundle[page];
      if (!h || h.type !== 'asset') throw new Error(page + ' missing from the bundle');
      let html = String(h.source);
      const icon = 'data:image/svg+xml;base64,' + readFileSync(join(here, 'public', 'favicon.svg')).toString('base64');
      html = html.replace('href="./favicon.svg"', () => `href="${icon}"`);
      const esc = (js: string) => js.replace(/<\/(script)/gi, '<\\/$1').replace(/<!--/g, '<\\!--');
      for (const [name, f] of Object.entries(bundle)) {
        if (f.type === 'chunk' && f.isEntry) {
          const tag = new RegExp(`<script[^>]*src="[^"]*${name.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}"[^>]*></script>`);
          if (!tag.test(html)) throw new Error('entry script tag not found for ' + name);
          html = html.replace(tag, () => '');
          html = html.replace('</body>', () => `${engine ? '<script>window.__bsNoWorker = true;</script>\n' : ''}<script type="module">${esc(f.code.replace(/__VITE_PRELOAD__/g, 'void 0'))}</script>\n</body>`);
        } else if (f.type === 'asset' && name.endsWith('.css')) {
          const tag = new RegExp(`<link[^>]*href="[^"]*${name.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}"[^>]*>`);
          html = html.replace(tag, () => `<style>${String(f.source)}</style>`);
        }
      }
      // every chunk and asset is in the page now
      for (const name of Object.keys(bundle)) if (name !== page) delete bundle[name];
      if (engine) {
        const wasm = readFileSync(wasmPath);
        const packed = deflateRawSync(wasm, { level: 9 }).toString('base64').replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
        html = html.replace('<!--BS_CIRCUIT-->', () => `<script type="application/octet-stream" id="bs-wasm">${packed}</script>\n<!--BS_CIRCUIT-->`);
      }
      delete bundle[page];
      this.emitFile({ type: 'asset', fileName: out, source: html });
    },
  };
}

/** The six font faces the single file carries, as one stylesheet with the fonts inline (the page has no other files). */
function singleFonts(): Plugin {
  const id = '\0bs-single-fonts.js';
  return {
    name: 'betterspice-single-fonts',
    resolveId(s) { return s === '@fonts' ? id : null; },
    load(i) {
      if (i !== id) return null;
      const dir = join(here, 'public', 'fonts');
      const faces = readFileSync(join(dir, 'fonts.css'), 'utf8').split(/(?=\/\* [a-z0-9-]+-normal \*\/)/).filter(b => SINGLE_FONT_FACES.some(n => b.startsWith(`/* ${n}-normal */`)));
      const css = faces.map(b => b.replace(/url\(\.\/([^)]+)\)/, (_m, f) => `url(data:font/woff2;base64,${readFileSync(join(dir, f)).toString('base64')})`)).join('\n');
      return `const s = document.createElement('style'); s.textContent = ${JSON.stringify(css)}; document.head.appendChild(s);`;
    },
  };
}

function viewerConfig(single: boolean): UserConfig {
  return {
    base: './',
    publicDir: false,
    define: { __BS_VERSION__: JSON.stringify(VERSION) },
    plugins: [viewerStubs(), preact(), ...(single ? [singleFonts(), viewerSingle()] : [viewerSite()])],
    resolve: { alias: single ? { '@': alias['@'] } : alias },
    clearScreen: false,
    build: {
      target: 'es2022', outDir: 'dist-viewer', emptyOutDir: !single, chunkSizeWarningLimit: 1500,
      rollupOptions: { input: join(here, 'viewer.html'), ...(single ? { output: { codeSplitting: false } } : {}) },
      ...(single ? { assetsInlineLimit: 0, cssCodeSplit: false, modulePreload: false } : {}),
    },
    worker: { format: 'es' },
  };
}

/** The MCP App page (`npm run build:mcp-app`): the viewer's canvas and the Analysis plot in one self-contained file that
 *  `bspice mcp` serves as `ui://betterspice/view` (crates/bs-cli/src/mcp_apps.rs). No engine: the live client is an empty
 *  class, so the page starts no worker and fetches nothing. */
const MCP_STUBS: [RegExp, string][] = [
  [/[\/]src[\/]engine[\/]live[\/]client\.ts$/, 'export class LiveClient { mode = "inline"; ready = true; send() {} }'],
];
function mcpStubs(): Plugin {
  return {
    name: 'betterspice-mcp-stubs',
    enforce: 'pre',
    async resolveId(source, importer, opts) {
      if (!importer || !/^(\.|@\/)/.test(source)) return null;
      const r = await this.resolve(source, importer, { ...opts, skipSelf: true });
      const i = r ? MCP_STUBS.findIndex(([re]) => re.test(r.id)) : -1;
      return i >= 0 ? `\0bs-mcp-stub-${i}` : null;
    },
    load(id) { const m = /^\0bs-mcp-stub-(\d+)$/.exec(id); return m ? MCP_STUBS[Number(m[1])][1] : null; },
  };
}
function mcpConfig(): UserConfig {
  return {
    base: './',
    publicDir: false,
    define: { __BS_VERSION__: JSON.stringify(VERSION) },
    plugins: [viewerStubs(), mcpStubs(), preact(), singleFonts(), viewerSingle('mcp-app.html', 'mcp-app.html', false)],
    resolve: { alias: { '@': alias['@'] } },
    clearScreen: false,
    build: {
      // straight into the crate that serves it: `cargo build` needs no UI build
      target: 'es2022', outDir: join(here, '..', 'crates', 'bs-cli', 'assets'), emptyOutDir: false, chunkSizeWarningLimit: 4000,
      rollupOptions: { input: join(here, 'mcp-app.html'), output: { codeSplitting: false } },
      assetsInlineLimit: 0, cssCodeSplit: false, modulePreload: false,
    },
    worker: { format: 'es' },
  };
}

/** What a dev server of the app needs in every mode. fs.allow: parts/, examples/ and library/ sit next to ui/, and since
 *  Vite 8.3.7 an import of theirs with `?raw` outside the allowed folders comes back as the plain file, not as a module.
 *  optimizeDeps: faustwasm is pre-bundled at start-up (found only when the Faust worker first loads, it would reload the
 *  page); libfaust's ES module form imports nothing, so it is served as it is (src/faust/libfaust.ts). */
const DEV: Pick<UserConfig, 'server' | 'optimizeDeps'> = {
  server: { port: 5173, strictPort: true, fs: { allow: ['..'] } },
  optimizeDeps: { include: ['@grame/faustwasm/dist/esm/index.js'], exclude: ['@grame/faustwasm/libfaust-wasm/libfaust-wasm.mjs'] },
};

export default defineConfig(({ mode }) => {
  if (mode === 'mcp') return mcpConfig();
  if (mode === 'viewer') return viewerConfig(false);
  if (mode === 'single') return viewerConfig(true);
  // the hosted web app (`npm run build:web`, ui/.env.web sets VITE_BS_WEB=1): the main build with a licence-filtered
  // catalog (vite-web.ts) and the notices page, written to dist-web
  if (mode === 'web') {
    return {
      ...DEV,
      define: { __BS_COMMIT__: JSON.stringify(COMMIT), __BS_VERSION__: JSON.stringify(VERSION) },
      plugins: [preact(), carryViewerTemplate(), webBuild(JSON.parse(readFileSync(join(here, 'package.json'), 'utf8')).version)],
      resolve: { alias },
      clearScreen: false,
      build: { target: 'es2022', outDir: 'dist-web', chunkSizeWarningLimit: 1000 },
      worker: { format: 'es' },
    };
  }
  return {
    ...DEV,
    define: { __BS_COMMIT__: JSON.stringify(COMMIT), __BS_VERSION__: JSON.stringify(VERSION) },
    plugins: [preact(), dropPipelineData(), carryViewerTemplate()],
    resolve: { alias },
    clearScreen: false,
    // the app shell is one 725 kB chunk, loaded from disk by the desktop app: the 500 kB default is meant for web pages
    build: { target: 'es2022', outDir: 'dist', chunkSizeWarningLimit: 1000 },
    // the live engine worker (src/engine/live/live.worker.ts) is an ES module worker: it code-splits and loads the
    // WASM package the same way as the page, and so does the Faust worker (src/faust/compiler.worker.ts)
    worker: { format: 'es' },
  };
});
