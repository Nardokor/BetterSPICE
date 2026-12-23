// Does a part carry our own generic model data? The web build (ui/vite-web.ts, the examples it flags) and the page
// (vendorModels.ts) ask the same question, so it has one answer. No imports: the build config loads this file too.

/** Keys of a part's parameters that name the vendor model or how the part is drawn, not our data (`equiv` is our
 *  generic stand-in and is checked on its own). */
const REF_KEYS = new Set(['model', 'modelId', 'modelLine', 'modelText', 'lib', 'libSource', 'title', 'pinout', 'pinmap', 'equiv', 'color', 'temp', 'dtemp', 'mult', 'area', 'r1', 'r2', 'sliders', 'userModel', 'note']);

/** An equivalent, a fitted parameter, or a model card's own values. */
export function hasGeneric(q: Record<string, unknown>): boolean {
  if (q.equiv !== undefined && q.equiv !== null) return true;
  return Object.keys(q).some(k => !REF_KEYS.has(k) && q[k] !== null && q[k] !== undefined && typeof q[k] !== 'string');
}
