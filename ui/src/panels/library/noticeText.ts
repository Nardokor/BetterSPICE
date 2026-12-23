// The wording of the model notices the app shows for a part (kept free of app imports so it can be tested with node):
// "retired: <reason>" for a part whose catalog model was retired, and "the live view uses a generic <thing>" for a
// part whose vendor model has no live-view fit. Diagnostics with these texts feed the part badge, the Diagnostics
// panel, the status bar and the Analysis view (modelNotices.ts).
import type { Diag } from '../../engine/types';
import type { Retired } from './aliases';

export const W_MODEL_RETIRED = 'W_MODEL_RETIRED';
export const W_LIVE_GENERIC = 'W_LIVE_GENERIC';

/** The sentence that says a part is retired, with the reason (same wording as bspice: "OPA2189 (opamp, TI) was retired
 *  from the model catalog: <reason>."). */
export function retiredSentence(r: Retired): string {
  const who = [r.kind, r.maker].filter(Boolean).join(', ');
  const why = r.reason.trim().replace(/\.$/, '');
  return `${r.mpn}${who ? ` (${who})` : ''} was retired from the model catalog: ${why || 'it does not run in BetterSPICE'}.`;
}

export interface NoticePart { id: string; type: string; variant?: string; p?: Record<string, unknown> }

/** "op-amp", "voltage reference", "diode": what the live view falls back to for a device type. */
export function nounOf(type: string, name?: string): string {
  if (type === 'opamp') return 'op-amp';
  if (type === 'vref') return 'voltage reference';
  if (type === 'reg' || type === 'ldo') return 'regulator';
  if (type === 'njf' || type === 'pjf') return 'JFET';
  const n = (name ?? type).trim();
  return n.length > 1 && n[1] === n[1].toLowerCase() ? n[0].toLowerCase() + n.slice(1) : n;
}

const str = (v: unknown) => (typeof v === 'string' ? v : '');

/** The model name a part asks for (its definition name, else the catalog id). */
export const modelNameOf = (p: NoticePart) => str(p.p?.model) || str(p.p?.modelId);

export function retiredNotice(p: NoticePart, id: string, r: Retired, viaAlias: boolean): Diag {
  const alias = viaAlias ? ` (its id ${id} is a duplicate of a catalog entry that was retired)` : '';
  return {
    severity: 'warning', code: W_MODEL_RETIRED,
    message: `${p.id}: retired: ${retiredSentence(r)}${alias} The live view keeps the values saved in the circuit. Simulate cannot load the model.`,
    fix: `Open ${p.id} and pick another model in Assign model: the reason above is why this one does not run. (A source checkout lists every retired entry and what was tried in library/broken/index.csv, an install does not carry that file.)`,
    parts: [p.id], at: [], time: null, source: 'editor',
  };
}

/** `desktop`: the desktop app's Simulate runs the vendor model in ngspice; in the browser it runs the built-in engine,
 *  with the same generic device as the live view. */
export function genericNotice(p: NoticePart, noun: string, desktop = true): Diag {
  const model = modelNameOf(p);
  return {
    severity: 'warning', code: W_LIVE_GENERIC,
    message: desktop ? `${p.id}: the live view uses a generic ${noun}. Simulate uses the vendor model${model ? ` ${model}` : ''}.`
      : `${p.id}: in the browser the live view and Simulate use a generic ${noun}. The desktop app's Simulate runs the vendor model${model ? ` ${model}` : ''}.`,
    fix: desktop ? `The live view has no fitted values for ${model || 'this model'}, so its results can differ from Simulate (F5). Trust Simulate for this part, or set the ${noun}'s values by hand.`
      : `There are no fitted values for ${model || 'this model'}. Run the circuit in the desktop app for the vendor model, or set the ${noun}'s values by hand.`,
    parts: [p.id], at: [], time: null, source: 'editor',
  };
}

/** The engine's own notices of a box with a vendor model (bs-engine devices/subckt.rs, engine/js/j6/subckt.ts) as the web
 *  app says them: there Simulate runs the generic model too, and a box without one has open pins in both. Any other
 *  notice comes back as it is. */
export function webGenericNotice(d: Diag): Diag {
  const box = d.code === 'E_MODEL' ? /^(.*) (?:is accurate-only\. .* ngspice|runs only in Simulate\. .* live view)\.$/s.exec(d.message)?.[1] : undefined;
  if (box) return { ...d, message: `${box} has no generic model. Its pins are open. The desktop app simulates it.`, fix: 'Use the desktop app for the vendor model.' };
  if (d.code !== W_LIVE_GENERIC || !d.message.endsWith('Simulate runs the vendor model.')) return d;
  return {
    ...d,
    message: d.message.replace(' runs in the live view as ', ' runs as ').replace(' runs live as ', ' runs as ')
      .replace('Simulate runs the vendor model.', 'The desktop app simulates the vendor model.'),
    fix: `${/only loads the pins/.test(d.fix ?? '') ? 'This app only loads its pins. ' : ''}Use the desktop app for the vendor model.`,
  };
}

/** One line for the status bar and the Analysis view, from the notices of the open sheet. */
export function noticeSummary(ds: Pick<Diag, 'code' | 'parts'>[]): { text: string; retired: string[]; generic: string[] } {
  const ids = (c: string) => ds.filter(d => d.code === c).flatMap(d => d.parts);
  const retired = ids(W_MODEL_RETIRED), generic = ids(W_LIVE_GENERIC);
  const bits: string[] = [];
  if (retired.length) bits.push(`retired model on ${retired.join(', ')}`);
  if (generic.length) bits.push(`generic live-view model on ${generic.join(', ')}`);
  return { text: bits.join(' · '), retired, generic };
}
