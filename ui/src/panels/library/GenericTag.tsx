// The "Generic" tag (generic.ts) of a parts list row and of the part panel's header.
import { isDesktop } from '@/agent/desktop';
import { pspiceAvailable } from '@/agent/desktop-shell';
import type { BscPart } from '@/engine/types';
import type { Model } from './catalog';
import { kindsForType } from './kinds';
import { genericLabel, genericOfModel, genericOfPart, genericTip, type Generic } from './generic';

export function GenericTag({ g }: { g: Generic | null }) {
  if (!g) return null;
  // a space, not a margin: it goes away when the tag wraps to a line of its own
  return <>{' '}<span class="dsc dsc-gen" data-generic={g.kind} title={genericTip(g, isDesktop(), !!g.pspice && pspiceAvailable() !== true)}>{genericLabel(g)}</span></>;
}
export const GenericFor = ({ m }: { m: Model }) => <GenericTag g={genericOfModel(m)} />;
export const GenericForPart = ({ part }: { part: BscPart }) => <GenericTag g={genericOfPart(part, kindsForType(part.type))} />;
