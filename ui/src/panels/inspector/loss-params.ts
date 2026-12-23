// The fields of the loss model on MOSFET, IGBT and diode (docs/DEVICES.md "Loss model"): the switch, then the datasheet
// figures it works with. With it on they replace the analog fields in the Inspector (lossBasics); the analog model's
// values stay in the part and come back when it is turned off.
import type { ParamDef } from './params';
import { lossApplies, lossWants } from '@/engine/lossModel';

type Part = { type: string; variant?: string; p?: Record<string, unknown> };
const P = (key: string, label: string, unit: string, extra: Partial<ParamDef> = {}): ParamDef => ({ key, label, unit, def: 0, min: 0, limit: { gt: 0 }, when: lossWants, ...extra });
const ON = 'On state', SW = 'Switching loss', TP = 'Test point';
const E: Partial<ParamDef> = { group: SW, limit: { ge: 0 } };
const can = (p: Part) => lossApplies(p.type, p.variant);
const freewheel = (p: Part) => lossWants(p) && Number(p.p?.fwd ?? 0) !== 0;

const toggle: ParamDef = { key: 'loss_model', label: 'Loss model', def: 0, options: ['0', '1'], group: 'Loss model', when: can, note: 'Ideal switch. Losses come from the datasheet figures.' };
const test: ParamDef[] = [
  P('lm_itest', 'Test current', 'A', { group: TP }),
  P('lm_vtest', 'Test voltage', 'V', { group: TP, note: 'Where the datasheet gives the energies.' }),
];

const MOS: ParamDef[] = [
  toggle,
  P('lm_ron', 'Rds(on)', 'Ω', { group: ON, note: 'At the working temperature.' }),
  P('lm_vf', 'Body diode Vf', 'V', { group: ON }),
  P('lm_eon', 'Turn-on energy', 'J', E), P('lm_eoff', 'Turn-off energy', 'J', E), P('lm_err', 'Recovery energy', 'J', E),
  ...test,
];
const IGBT: ParamDef[] = [
  toggle,
  P('lm_vce', 'Vce(sat)', 'V', { group: ON }), P('lm_rd', 'Slope resistance', 'Ω', { group: ON, limit: { ge: 0 }, note: 'Rise of the drop with current.' }),
  P('lm_vf', 'Freewheel diode Vf', 'V', { group: ON, when: freewheel }),
  P('lm_eon', 'Turn-on energy', 'J', E), P('lm_eoff', 'Turn-off energy', 'J', E), P('lm_err', 'Recovery energy', 'J', { ...E, when: freewheel }),
  ...test,
];
const DIODE: ParamDef[] = [
  toggle,
  P('lm_vf', 'Forward voltage', 'V', { group: ON }), P('lm_rd', 'Slope resistance', 'Ω', { group: ON, limit: { ge: 0 }, note: 'Rise of the drop with current.' }),
  P('lm_err', 'Recovery energy', 'J', E),
  ...test,
];
export const LOSS_PARAMS: Record<string, ParamDef[]> = { nmos: MOS, pmos: MOS, igbt: IGBT, diode: DIODE };

/** The Inspector's basic fields with the loss model on (`all` then holds its fields): the switch, the gate threshold (and
 *  whether an IGBT has a diode), then the figures. null with it off. */
export function lossBasics(type: string, all: ParamDef[]): ParamDef[] | null {
  if (!all.some(d => d.key === 'lm_itest')) return null;
  const own = new Set((LOSS_PARAMS[type] ?? []).map(d => d.key));
  const gate = type === 'igbt' ? ['vth', 'fwd'] : type === 'diode' ? [] : ['vto'];
  const is = (d: ParamDef, keys: string[]) => keys.includes(d.key) || (!!d.canon && keys.includes(d.canon));
  const plain = (d: ParamDef): ParamDef => ({ ...d, group: undefined });
  return [...all.filter(d => d.key === 'loss_model').map(plain), ...all.filter(d => is(d, gate)).map(plain), ...all.filter(d => own.has(d.key) && d.key !== 'loss_model')];
}
