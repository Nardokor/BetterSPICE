// command-table.mjs: the shell's real command registry for the behaviour tests (item 3.7, set 1).
//
// The source-text tests this replaces read `ui/src/shell/coreCommands.ts` as a string. The registry is the behaviour:
// `registerCoreCommands()` fills it, and menus, hotkeys, the palette and every hint read it. This module starts Vite's
// SSR loader on `ui/src`, puts the smallest DOM stand-in in place (the checkout has no jsdom and the brief forbids
// `npm install`; the stand-in is not a DOM, it only lets the modules import), imports the real module, calls
// `registerCoreCommands()` and hands back the same `commands.ts` instance the shell uses.
//
// The stand-in is deliberately small: when a product change needs more of the browser than it has, the test fails with
// the missing global on screen - extend the stand-in here, never in the test.
//
// Usage:
//   const { K, load, close } = await loadCommandTable();
//   t.after(close);
//   K.getCommand('file.quit') // the real registered command
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
/** `ui/` */
export const UI = path.join(here, '..');

/** The Vite server config the tests share. */
export const uiServerConfig = () => ({
  root: UI, appType: 'custom', logLevel: 'silent',
  server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true },
});

const noop = () => {};

/** The stand-in element: every property and call answers with something that does not throw. */
function element() {
  const el = {
    style: {}, dataset: {}, classList: { add: noop, remove: noop, toggle: noop, contains: () => false },
    appendChild: x => x, removeChild: x => x, insertBefore: x => x, remove: noop, click: noop,
    addEventListener: noop, removeEventListener: noop, dispatchEvent: () => true,
    querySelector: () => null, querySelectorAll: () => [], closest: () => null, contains: () => false,
    getClientRects: () => [], getBoundingClientRect: () => ({ left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0 }),
    focus: noop, blur: noop, scrollTo: noop, scrollIntoView: noop, setAttribute: noop, removeAttribute: noop, getAttribute: () => null,
    getContext: () => null, offsetParent: null, offsetWidth: 0, offsetHeight: 0, clientWidth: 0, clientHeight: 0,
    isConnected: false, textContent: '', innerHTML: '', outerHTML: '', tabIndex: -1, parentNode: null,
  };
  return el;
}

/** What `window` and `document` get: the element plus the few things modules read by name. */
function dom() {
  const d = element();
  Object.assign(d, {
    body: element(), head: element(), documentElement: element(), activeElement: null,
    createElement: () => element(), createTextNode: () => element(), createDocumentFragment: () => element(),
    getElementById: () => null, getElementsByClassName: () => [], getElementsByTagName: () => [],
    elementFromPoint: () => null,
  });
  return d;
}

/** Put the browser stand-in in place once (no-op when a test already has a `window`). Not a DOM: it only lets the shell
 *  modules import and lets the hook-free components return their vnode tree. */
export function ensureDomStub() {
  if (globalThis.window) return globalThis.window;
  const doc = dom();
  const win = {
    addEventListener: noop, removeEventListener: noop, dispatchEvent: () => true,
    // no frames: `state/sim.ts` starts the inline live engine and its tick reschedules itself every frame; with a
    // timer-backed requestAnimationFrame the test process never ends (the repo's other stubs use a no-op too)
    requestAnimationFrame: () => 0, cancelAnimationFrame: noop,
    matchMedia: () => ({ matches: false, addEventListener: noop, removeEventListener: noop }),
    getComputedStyle: () => ({ getPropertyValue: () => '', width: '0px', height: '0px' }),
    innerWidth: 1280, innerHeight: 800, devicePixelRatio: 1,
    location: { search: '', href: 'http://localhost/', hash: '', pathname: '/', origin: 'http://localhost', protocol: 'http:', hostname: 'localhost' },
    localStorage: { getItem: () => null, setItem: noop, removeItem: noop, clear: noop },
    sessionStorage: { getItem: () => null, setItem: noop, removeItem: noop },
    navigator: { clipboard: { writeText: async () => {}, readText: async () => '' }, userAgent: 'node', webdriver: false, platform: 'node' },
    document: doc,
    ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
    IntersectionObserver: class { observe() {} unobserve() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} takeRecords() { return []; } },
    EventSource: class { close() {} },
    Event: class { constructor(type) { this.type = type; } },
    KeyboardEvent: class { constructor(type, init = {}) { Object.assign(this, init); this.type = type; } },
    MouseEvent: class { constructor(type, init = {}) { Object.assign(this, init); this.type = type; } },
    Element: class {}, HTMLElement: class {}, Node: class {}, File: class {}, Blob: class {}, URL: { createObjectURL: () => 'blob:', revokeObjectURL: noop },
  };
  win.window = win;
  win.self = win;
  win.globalThis = win;
  globalThis.window = win;
  globalThis.document = doc;
  for (const k of ['addEventListener', 'removeEventListener', 'dispatchEvent', 'requestAnimationFrame', 'cancelAnimationFrame', 'matchMedia', 'getComputedStyle', 'innerWidth', 'innerHeight', 'devicePixelRatio', 'location', 'localStorage', 'sessionStorage', 'navigator', 'ResizeObserver', 'IntersectionObserver', 'MutationObserver', 'EventSource', 'Event', 'KeyboardEvent', 'MouseEvent', 'Element', 'HTMLElement', 'Node', 'File', 'Blob', 'URL']) {
    if (!(k in globalThis)) globalThis[k] = win[k];
  }
  return win;
}

/** Start the loader on `ui/src` with the stand-in in place. `load` takes a path under `ui/src` ("shell/commands.ts"). */
export async function startUi() {
  ensureDomStub();
  const vite = await createServer(uiServerConfig());
  const load = p => vite.ssrLoadModule(p.startsWith('/') ? p : '/src/' + p);
  const close = async (keepServer = false) => {
    if (!keepServer) await vite.close();
    // The shell modules leave work running that a browser page has forever: `adapters.ts` starts its 500 ms figure sampler
    // and the inline live engine schedules its next tick (state/sim.ts at import). They hold nothing once the tests have
    // run, so end the process the way `hx1-quit.test.mjs` does; process.exit() keeps node:test's exit code (0, or 1 for a
    // failed test) and the summary has already been printed.
    setTimeout(() => process.exit(), 500).unref();
  };
  return { vite, load, close };
}

/**
 * Start the loader, import `coreCommands.ts` (which imports the editor and the panels it wires up), call
 * `registerCoreCommands()` and return the registry module - the same instance the shell uses.
 * @returns {Promise<{ vite: import('vite').ViteDevServer, K: any, core: any, load: (path: string) => Promise<any>, close: () => Promise<void> }>}
 */
export async function loadCommandTable() {
  const ui = await startUi();
  try {
    const core = await ui.load('/src/shell/coreCommands.ts');
    const K = await ui.load('/src/shell/commands.ts');
    if (!K.getCommand('file.new')) core.registerCoreCommands();
    return { ...ui, K, core };
  } catch (e) {
    await ui.close();
    throw e;
  }
}

/** Every text a hook-free preact component returns, in order (strings in the vnode tree, including `<kbd>` contents). */
export function textOf(vnode) {
  const out = [];
  const walk = v => {
    if (v === null || v === undefined || v === false || v === true) return;
    if (typeof v === 'string' || typeof v === 'number') { out.push(String(v)); return; }
    if (Array.isArray(v)) { for (const c of v) walk(c); return; }
    if (typeof v === 'object' && v.props) walk(v.props.children);
  };
  walk(vnode);
  return out;
}

/** The vnodes of one tag (`kbd`, `b`, `span`, ...) in a hook-free component's return value. */
export function nodesOf(vnode, tag) {
  const out = [];
  const walk = v => {
    if (!v || typeof v !== 'object') return;
    if (Array.isArray(v)) { for (const c of v) walk(c); return; }
    if (v.type === tag) { out.push(v); return; }
    if (v.props) walk(v.props.children);
  };
  walk(vnode);
  return out;
}
