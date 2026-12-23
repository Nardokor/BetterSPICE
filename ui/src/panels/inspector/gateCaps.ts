// Text of the quiet line (GateCapsHint.tsx) under a generic MOSFET's or IGBT's model: which part its default
// capacitances are typical of, and that a larger part has more (plus package inductance), so a real circuit needs real
// values. Not shown for a vendor model.

import { MOS_PRESETS } from './mosPresets';
import { lossWants } from '@/engine/lossModel';

type Part = { type: string; variant?: string; p?: Record<string, unknown> };

/** The part class the placed defaults come from (editor/symbols/catalog.ts MOS_SMALL_N ... IGBT_CAPS). */
function classOf(part: Part): string | null {
  const v = part.variant ?? '';
  if (part.type === 'igbt') return 'a 600 V, 20 A part';
  if (part.type === 'nmos') return v === 'power' ? 'a 55 V, 47 A part' : v === 'gan' ? 'a 100 V, 16 A GaN part' : v === 'sic' ? 'a 650 V, 37 A SiC part' : 'a 60 V, 0.2 A small-signal part';
  if (part.type === 'pmos') return ['power', 'gan', 'sic'].includes(v) ? 'a 55 V, 31 A part' : 'a 50 V, 0.13 A small-signal part';
  return null;
}

const num = (x: unknown) => (typeof x === 'number' ? x : typeof x === 'string' && x.trim() !== '' ? Number(x) : 0);

/** The hint's text for this part, or null (another type, or a vendor model that has its own capacitances). */
export function gateCapsHint(part: Part): string | null {
  // the loss model has no capacitances
  if (lossWants(part)) return null;
  const cls = classOf(part);
  if (!cls || (typeof part.p?.model === 'string' && part.p.model)) return null;
  const vdmos = part.variant === 'vdmos' || num(part.p?.vdmos) !== 0;
  // a part set from a rating (Set from rating, mosPresets.ts) says whose values it has
  const pr = part.type === 'nmos' ? MOS_PRESETS.find(x => Object.entries(x.p).every(([k, v]) => num(part.p?.[k]) === v)) : undefined;
  if (pr) return `Values of the ${pr.part} (${pr.label}). For package inductance, draw inductors or assign a vendor model.`;
  // a part saved before the defaults (or set to 0): its gate has no charge to move
  if (!vdmos && !['cgs', 'cgd', 'cgdmax'].some(k => num(part.p?.[k]) > 0))
    return 'No gate capacitance set: the gate switches at once. For package inductance, draw inductors or assign a vendor model.';
  return `Capacitances typical of ${cls}. For package inductance, draw inductors or assign a vendor model.`;
}
