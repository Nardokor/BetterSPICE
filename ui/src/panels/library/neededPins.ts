// The pins of a vendor op-amp, comparator, reference or regulator that its symbol must not leave out. Simulate puts a pin the symbol has no
// place for on 1 GOhm to ground: an LM311 whose emitter pin is open never goes low. A part with such a pin is drawn with all its pins,
// from the library and by Assign model alike.
//
// Known by name: supplies, inputs, enables (DRIVE_PIN). Known by measurement: `needs` of the catalog's model-equiv record, written by
// tools/model-index/needed_pins.mjs (the output is wrong with the pin open and right with it wired).
//
// The file imports nothing, so `node --test ui/tests/needed-pins.test.mjs` runs it.

/** Subcircuit pins a live-view device must not drop: supplies, inputs and enables. */
const DRIVE_PIN = /^(v?in\w*|vcc\w*|vdd\w*|v\+|vs\+?|vpos|vbat|vbus|en\w*|shdn\w*|sd|on|ctrl)$/i;

/** A pin of the vendor subcircuit: its place in the .subckt line (0 = first) and its name there. */
export type NeededPin = [index: number, name: string];

/** The names of the pins the symbol of `fit` leaves out and the part needs. Empty: the symbol will do. */
export function neededPins(pins: string[], fit: { type: string; pinmap?: number[] }, needs: NeededPin[] = []): string[] {
  if (!Array.isArray(fit.pinmap)) return [];
  // a reference or regulator symbol has nothing but its supply / input to drop, whatever the vendor calls the pin ("104")
  return pins.filter((p, i) => !fit.pinmap!.includes(i) && (DRIVE_PIN.test(p.trim()) || fit.type === 'vref' || fit.type === 'reg' || needs.some(n => n[0] === i)));
}

interface Diag { message: string; fix?: string; parts?: string[] }
interface Part { id: string; type: string; p?: Record<string, unknown> }
interface Doc { parts: Part[]; sheets?: { doc?: unknown }[] }

const OPEN = /not connected by the pin map/;
/** Simulate said that a part leaves out a pin. */
export const saysOpenPins = (diags: unknown): boolean => Array.isArray(diags) && diags.some(d => OPEN.test(String((d as Diag)?.message ?? '')));

/** Simulate's messages with the pins named, for the parts that need them (circuits saved with the symbol). `needsOf` = the catalog's
 *  needed pins of a model id. Every other message stays as it is. */
export function nameOpenPins<T extends Diag>(diags: T[], doc: Doc, needsOf: (modelId: string) => NeededPin[] | undefined): T[] {
  const parts = new Map<string, Part>();
  const read = (d: Doc) => { for (const p of d.parts ?? []) if (!parts.has(p.id)) parts.set(p.id, p); for (const s of d.sheets ?? []) if (s.doc && typeof s.doc === 'object') read(s.doc as Doc); };
  read(doc);
  return diags.map(d => {
    if (!OPEN.test(d.message)) return d;
    const id = d.parts?.[0] ?? '', part = parts.get(id) ?? parts.get(id.split('.').pop() ?? '');
    const map = part?.p?.pinmap, model = part?.p?.modelId;
    if (!Array.isArray(map) || typeof model !== 'string') return d;
    const open = (needsOf(model) ?? []).filter(n => !map.includes(n[0])).map(n => n[1]);
    if (!open.length) return d;
    const name = String(part!.p!.model ?? model);
    return {
      ...d,
      message: open.length === 1 ? `${name} on ${id}: pin ${open[0]} is open. The output may be wrong.` : `${name} on ${id}: pins ${open.join(', ')} are open. The output may be wrong.`,
      fix: 'Place it from the library with all its pins.',
    };
  });
}
