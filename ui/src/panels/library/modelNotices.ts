// Model notices for the open sheet. A part that names a catalog model (p.modelId) is checked against
//  - retired.json / aliases.json: the model was retired (it does not run), possibly as the keeper of the duplicate whose
//    id the circuit stores: the part says "retired: <reason>" instead of failing later with "not found";
//  - the live-view fits (model-params): without a fit the live view runs the generic device (an op-amp with default
//    gain and bandwidth) while Simulate runs the vendor model: the part says so.
// The results are diagnostics (state/modelDiags), so they get a badge on the part, a row in Diagnostics, a count in the
// status bar, and the status bar / Analysis view add a line of their own.
import { effect } from '@preact/signals';
import { doc } from '@/state/circuit';
import { modelDiags } from '@/state/modelDiags';
import { CATALOG } from '@/editor/symbols/index';
import { isDesktop } from '@/agent/desktop';
import { kindsForType } from './catalog';
import { ensureFits, fitOf } from './fits';
import { loadAliases, loadRetired, resolveAlias, retiredIn } from './aliases';
import { genericNotice, nounOf, retiredNotice } from './noticeText';
import type { BscPart as Part, Diag } from '@/engine/types';
import { IS_WEB_APP } from '@/web/mode';
import { webModelNotices } from '@/web/vendorModels';
import { userModelNotices } from '@/web/userModelCards';
import { userEntries } from '@/web/userModels';


/** True: the catalog has a live-view fit of `id` for device type `type`. False: it has fits for the type's kinds but
 *  none for this model. Null: no fit data could be loaded at all (cannot say). */
async function hasFit(type: string, id: string, aliases: Record<string, string>): Promise<boolean | null> {
  const want = resolveAlias(id, aliases);
  let known = false;
  for (const k of kindsForType(type)) {
    const all = await ensureFits(k);
    if (Object.keys(all).length) known = true;
    const f = fitOf({ kind: k, id: want });
    if (f) return f.type === type;
  }
  return known ? false : null;
}

/** The notices of `parts` (pure of the document: fits and retired.json come from the catalog). */
export async function noticesFor(parts: Part[]): Promise<Diag[]> {
  // the web app runs our generic models: a part that has none there gets a notice (web/vendorModels.ts)
  const web = IS_WEB_APP ? [...await webModelNotices(parts, loadAliases, resolveAlias), ...userModelNotices(parts)] : [];
  const skip = new Set(web.flatMap(d => d.parts));
  const cand = parts.filter(p => typeof p.p?.modelId === 'string' && p.p.modelId && !skip.has(p.id));
  if (!cand.length) return web;
  const [retired, aliases] = await Promise.all([loadRetired(), loadAliases()]);
  const out: Diag[] = [...web];
  for (const p of cand) {
    const id = String(p.p!.modelId);
    const r = retiredIn(id, retired, aliases);
    if (r) { out.push(retiredNotice(p, id, r.entry, r.viaAlias)); continue; }
    // an accurate-only subcircuit already says so (E_MODEL); a type with no catalog kind has no fits to miss
    if (p.type === 'subckt' || !kindsForType(p.type).length) continue;
    if ((await hasFit(p.type, id, aliases)) === false) out.push(genericNotice(p, nounOf(p.type, CATALOG[p.type]?.name), isDesktop()));
  }
  return out;
}

let seq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
const same = (a: Diag[], b: Diag[]) => a.length === b.length && a.every((d, i) => d.code === b[i].code && d.message === b[i].message);

/** Keep modelDiags following the open sheet (call once at start-up). */
export function watchModelNotices(): () => void {
  return effect(() => {
    const parts = doc.value.parts;
    if (IS_WEB_APP) userEntries.value; // the notices of a part from the user's own file follow the store (web/userModelCards.ts)
    const mine = ++seq;
    clearTimeout(timer);
    if (!parts.some(p => (typeof p.p?.modelId === 'string' && p.p.modelId) || (IS_WEB_APP && ((typeof p.p?.lib === 'string' && p.p.lib) || typeof p.p?.userModel === 'string')))) {
      if (modelDiags.peek().length) modelDiags.value = [];
      return;
    }
    // parameter drags change the document many times a second: look again once the edits pause
    timer = setTimeout(() => {
      noticesFor(parts).then(ds => { if (mine === seq && !same(ds, modelDiags.peek())) modelDiags.value = ds; }).catch(() => {});
    }, 250);
  });
}
