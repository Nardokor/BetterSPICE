// Module hook for the web-catalog proof (ui/tests/web-catalog.test.mjs): it loads the page's model lookup modules
// (panels/library/fits.ts, equivs.ts, aliases.ts, web/vendorModels.ts) in plain node, with the two things Vite gives
// them that node does not: import.meta.env (BASE_URL and VITE_BS_WEB) and the symbol catalogue that fits.ts imports
// (which pulls Vite's import.meta.glob). The test sets globalThis.__BS_WEB_ENV__ and globalThis.fetch before importing
// the modules; nothing else in the sources is changed.
const STUB = 'data:text/javascript,export const CATALOG = {};';
export async function resolve(specifier, context, next) {
  if (specifier === '@/editor/symbols/index' || specifier.endsWith('/editor/symbols/index.ts')) return { url: STUB, shortCircuit: true };
  if (specifier.startsWith('@/')) specifier = new URL('../src/' + specifier.slice(2), import.meta.url).href;
  try { return await next(specifier, context); }
  catch (e) {
    const missing = e.code === 'ERR_MODULE_NOT_FOUND' || e.code === 'ERR_UNSUPPORTED_DIR_IMPORT';
    if (!missing || !(specifier.startsWith('.') || specifier.startsWith('file:')) || /\.\w+$/.test(specifier)) throw e;
    try { return await next(specifier + '.ts', context); }
    catch (e2) { if (e2.code !== 'ERR_MODULE_NOT_FOUND') throw e2; }
    return next(specifier.replace(/\/$/, '') + '/index.ts', context);
  }
}
export async function load(url, context, next) {
  const r = await next(url, context);
  if (!url.endsWith('.ts') || !url.includes('/src/')) return r;
  const src = String(r.source);
  if (!src.includes('import.meta.env')) return r;
  return { ...r, source: src.replace(/import\.meta\.env\b/g, '(globalThis.__BS_WEB_ENV__ ?? {})') };
}
