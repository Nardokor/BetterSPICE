// The web app ships the model catalog and our own generic model data (fitted live-view parameters, equivalents and
// figures) for every source, and never vendor model text (ui/vite-web.ts). A circuit made on the desktop can name a
// model that is not in the catalog, or a Cadence-encrypted model with no live generic stand-in: the part says so, in the
// same Diagnostics / part badge as every other model notice (panels/library/modelNotices.ts), and offers the Part
// Wizard. An id in `ids` runs in the web live view and Simulate on our generic data where we have it.
import type { BscPart as Part, Diag } from '@/engine/types';
import { IS_WEB_APP } from './mode';
import { hasGeneric } from './ownGeneric';

export const MSG_VENDOR_MISSING = "This part's vendor model isn't included in the web app. Import the model file with the Part Wizard, or open the circuit in the desktop app.";
export const MSG_ENCRYPTED = 'This is an encrypted PSpice model. It only runs in the desktop app.';
export const FIX_VENDOR_MISSING = 'Attach the model file in Tools > Part Wizard, or open the circuit in the desktop app. Until then the part has open pins.';
export const FIX_ENCRYPTED = 'Open this circuit in the desktop app with PSpice installed.';

interface WebModels { ids: Set<string>; encrypted: Set<string> }

const base = () => (import.meta.env.BASE_URL || '/').replace(/\/?$/, '/');
let loaded: Promise<WebModels | null> | null = null;

/** catalog/web-models.json (written by the web build): the ids whose models ship (every catalog row, every source), the
 *  encrypted ids with no live generic stand-in (desktop only). */
export function loadWebModels(): Promise<WebModels | null> {
  return (loaded ??= (async () => {
    try {
      const r = await fetch(base() + 'catalog/web-models.json');
      if (!r.ok || !(r.headers.get('content-type') ?? '').includes('json')) return null;
      const j = await r.json();
      return { ids: new Set<string>(j.ids ?? []), encrypted: new Set<string>(j.encrypted ?? []) };
    } catch { return null; }
  })());
}

/** Is this part's model in the web app? 'none': the part names no vendor model. 'ok': its model data ships (the live
 *  view and Simulate run our generic model where we have one); 'encrypted': an encrypted entry with no live generic
 *  stand-in, so only the desktop app runs it; 'missing': the web catalog does not know the model and the part
 *  carries no generic data. */
export function vendorState(p: Part, w: WebModels, aliases: Record<string, string>, resolve: (id: string, a: Record<string, string>) => string): 'ok' | 'missing' | 'encrypted' | 'none' {
  const q = (p.p ?? {}) as Record<string, unknown>;
  const id = typeof q.modelId === 'string' ? q.modelId : '';
  if (id) {
    const k = resolve(id, aliases);
    if (w.encrypted.has(id) || w.encrypted.has(k)) return 'encrypted';
    return w.ids.has(k) ? 'ok' : 'missing';
  }
  // a model file with no catalog id: no vendor text ships, so the part runs only on data of its own
  if (typeof q.lib !== 'string' || !q.lib) return 'none';
  return hasGeneric(q) ? 'ok' : 'missing';
}

/** Web app only: one warning per part whose model the web catalog does not ship, or whose vendor model is encrypted with
 *  no live generic stand-in. */
export async function webModelNotices(parts: Part[], loadAliases: () => Promise<Record<string, string>>, resolve: (id: string, a: Record<string, string>) => string): Promise<Diag[]> {
  if (!IS_WEB_APP) return [];
  const w = await loadWebModels();
  if (!w) return [];
  const aliases = await loadAliases();
  const out: Diag[] = [];
  for (const p of parts) {
    const s = vendorState(p, w, aliases, resolve);
    if (s !== 'missing' && s !== 'encrypted') continue;
    const model = String((p.p as Record<string, unknown> | undefined)?.model ?? (p.p as Record<string, unknown> | undefined)?.title ?? '');
    out.push({
      severity: 'warning', code: s === 'encrypted' ? 'W_WEB_ENCRYPTED' : 'W_WEB_MODEL',
      message: `${s === 'encrypted' ? MSG_ENCRYPTED : MSG_VENDOR_MISSING}${model ? ` (${p.id}: ${model})` : ''}`,
      fix: s === 'encrypted' ? FIX_ENCRYPTED : FIX_VENDOR_MISSING,
      parts: [p.id], at: p.pins.slice(0, 1) as [number, number][], time: null, source: 'editor',
    });
  }
  return out;
}
