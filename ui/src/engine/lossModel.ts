// The loss model of MOSFET, IGBT and diode (`loss_model` = 1): which parts have one, the datasheet figures it works with
// and their defaults. The twin of crates/bs-engine/src/devices/loss.rs (`typical`, `figures`, `thresholds`), read by the
// JS engine (engine/js/loss.ts), the Inspector and the energy tool. ui/tests/loss-model.test.mjs compares the two tables.

import { engineValue } from './format';

type Part = { type: string; variant?: string; p?: Record<string, unknown> };

/** Leakage of everything that is open (S). */
export const GOFF = 1e-9;
/** Slope of a knee without `lm_rd`, as a share of the drop. */
export const SLOPE = 0.02;

export function lossApplies(type: string, variant?: string): boolean {
  if (type === 'nmos' || type === 'pmos' || type === 'igbt') return true;
  return type === 'diode' && !['zener', 'tvs', 'tvs_bi', 'varactor'].includes(variant ?? '');
}

function num(p: Part, k: string, d: number): number {
  const v = p.p?.[k];
  if (typeof v === 'boolean') return v ? 1 : 0;
  const x = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? engineValue(v, p.type, k) : NaN;
  return isFinite(x) ? x : d;
}

/** Does this part run as a loss model? */
export const lossWants = (p: Part): boolean => lossApplies(p.type, p.variant) && num(p, 'loss_model', 0) !== 0;

export interface LossFigures {
  ron: number; vce: number; rd: number; vf: number; eon: number; eoff: number; err: number; itest: number; vtest: number;
}

/** ron, vce, vf, eon, eoff, err, itest, vtest of one datasheet per class (loss.rs `typical` names them) */
function typical(type: string, variant = ''): number[] {
  if (type === 'nmos') {
    if (variant === 'sic') return [0.06, 0, 4.8, 60e-6, 20e-6, 12e-6, 13.2, 400];
    if (variant === 'gan') return [7e-3, 0, 1.7, 1.5e-6, 0.6e-6, 0, 16, 50];
    if (variant === 'power') return [0.025, 0, 1.3, 29e-6, 5.3e-6, 2.9e-6, 25, 28];
    return [2, 0, 0.9, 30e-9, 30e-9, 30e-9, 0.2, 30];
  }
  if (type === 'pmos') {
    if (['power', 'gan', 'sic'].includes(variant)) return [0.06, 0, 1.3, 15e-6, 14e-6, 2.4e-6, 16, 28];
    return [5, 0, 0.9, 20e-9, 20e-9, 20e-9, 0.13, 30];
  }
  if (type === 'igbt') return [0, 1.5, 1.65, 0.31e-3, 0.46e-3, 60e-6, 20, 400];
  if (variant === 'schottky') return [0, 0, 0.45, 0, 0, 0, 1, 20];
  if (variant === 'signal' || variant === 'switching') return [0, 0, 1, 0, 0, 0.2e-9, 0.01, 20];
  if (variant === 'fast') return [0, 0, 1.2, 0, 0, 10e-6, 1, 400];
  return [0, 0, 1, 0, 0, 0.2e-3, 1, 400];
}

/** The figures of a part: its `lm_*` keys, else the datasheet keys it already carries, else its class. */
export function lossFigures(p: Part): LossFigures {
  const t = typical(p.type, p.variant);
  const pos = (keys: string[], d: number) => { for (const k of keys) { const x = num(p, k, NaN); if (x > 0) return x; } return d; };
  const itest = pos(['lm_itest'], t[6]), vtest = pos(['lm_vtest'], t[7]);
  const k = (itest / t[6]) * (vtest / t[7]);
  const vce = p.type === 'igbt' ? pos(['lm_vce', 'vce_sat'], t[1]) : t[1];
  const vf = pos(p.type === 'igbt' ? ['lm_vf', 'fwd_vf'] : p.type === 'diode' ? ['lm_vf', 'vf'] : ['lm_vf'], t[2]);
  const drop = p.type === 'igbt' ? vce : vf;
  const ge0 = (key: string, d: number) => Math.max(num(p, key, d), 0);
  return {
    ron: t[0] > 0 ? pos(['lm_ron', 'rdson', 'rds_on'], t[0]) : 0, vce, vf, itest, vtest,
    rd: ge0('lm_rd', (SLOPE * drop) / itest), eon: ge0('lm_eon', t[3] * k), eoff: ge0('lm_eoff', t[4] * k), err: ge0('lm_err', t[5] * k),
  };
}

const KEY: Record<string, keyof LossFigures> = { lm_ron: 'ron', lm_vce: 'vce', lm_rd: 'rd', lm_vf: 'vf', lm_eon: 'eon', lm_eoff: 'eoff', lm_err: 'err', lm_itest: 'itest', lm_vtest: 'vtest' };

/** What the engine uses for a loss model key this part does not set (undefined: not such a key). */
export function lossDefault(p: Part, key: string): number | undefined {
  const f = KEY[key];
  if (!f || !lossApplies(p.type, p.variant)) return undefined;
  const q = { ...(p.p ?? {}) };
  delete q[key];
  return Number(lossFigures({ ...p, p: q })[f].toPrecision(4));
}

/** Gate thresholds [on above, off below] in N-channel coordinates. */
export function lossThresholds(p: Part): [number, number] {
  const pol = p.type === 'pmos' ? -1 : 1;
  let v: number;
  if (p.type === 'igbt') v = num(p, 'vth', 5);
  else {
    const vd = p.variant === 'vdmos' || num(p, 'vdmos', 0) !== 0;
    v = num(p, 'vto', num(p, 'vt0', num(p, 'vth0', pol * (vd ? 3 : 2))));
    if (p.variant === 'dep') v = -pol * Math.abs(v);
    v *= pol;
  }
  return [v, v - Math.max(0.1 * Math.abs(v), 0.05)];
}
