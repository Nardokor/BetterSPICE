// The catalog kinds and the device type each one places. No imports, so the editor can use it without the catalog.
/** catalog kind -> [library model category, device type, variant] */
export const KIND_TO: Record<string, [string, string, string?]> = {
  nmos: ['mosfet', 'nmos', 'enh'], pmos: ['mosfet', 'pmos', 'enh'], diode: ['diode', 'diode', 'rectifier'], zener: ['diode', 'diode', 'zener'],
  schottky: ['diode', 'diode', 'schottky'], led: ['diode', 'led'], npn: ['bjt', 'npn'], pnp: ['bjt', 'pnp'], jfet: ['jfet', 'njf'],
  opamp: ['opamp', 'opamp', '5pin'], comparator: ['comparator', 'comparator'], regulator: ['regulator', 'reg', 'ldo'], reference: ['reference', 'vref'],
  timer: ['timer', 'timer555'], logic: ['logic', 'subckt'], other: ['other', 'subckt'],
};

/** Catalog kinds compatible with a device type (model dialog). */
export function kindsForType(type: string): string[] {
  // P-channel JFETs are listed under jfet with the N-channel ones (their fits say `pjf`)
  if (type === 'pjf') return ['jfet'];
  return Object.entries(KIND_TO).filter(([, v]) => v[1] === type).map(([k]) => k);
}
