// The part types J1 ported to the JS live engine (the logic chips, relay, amux, pid, vco, pwmctl), each in a file of its
// own so the shared registry in devices.ts stays as it was. JsEngine looks a type up in devices.ts DEVICES first, then in
// J2's and this registry; the DC groups (the floating-net check and the weak nets, as the Rust part's dc_info) and the
// discrete types (the parts whose accept runs at the DC point, engine.rs op_from and uic_start) come from here as well.
import type { BscPart } from '../../types';
import type { Dev } from '../devices';
import * as blocks from './blocks';
import * as amux from './amux';
import * as relay from './relay';
import * as logic from './logic';
import * as pwmctl from './pwmctl';
import * as vdmos from './vdmos';
import * as bsimfet from './bsimfet';

export type DevCtor = new (part: BscPart, n: number[]) => Dev;
export interface Mod { DEVICES: Record<string, DevCtor>; DISCRETE: string[]; dcGroups(part: BscPart): number[][] | null }
const MODS: Mod[] = [blocks, amux, relay, logic, pwmctl, vdmos, bsimfet];

export const J1_DEVICES: Record<string, DevCtor> = Object.assign({}, ...MODS.map(m => m.DEVICES));
/** the types whose accept runs at the DC point (JsEngine DISCRETE) */
export const J1_DISCRETE: string[] = MODS.flatMap(m => m.DISCRETE);
/** the pins that conduct at DC of a type ported here (-1 = ground), null for any other type */
export function j1DcGroups(part: BscPart): number[][] | null {
  if (!(part.type in J1_DEVICES)) return null;
  for (const m of MODS) { const g = m.dcGroups(part); if (g) return g; }
  return null;
}
