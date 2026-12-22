// The rows of a part's live values, shared by the Inspector "Live values" section (LiveValues.tsx) and the pinned live
// values cards on the schematic (editor/pinCards.ts): the device's own quantities (a MOSFET's Vgs, Vds, Id and region, a
// BJT's Vbe, Vce, Ic, Ib and beta, a diode's Vf and If, a capacitor's stored energy, a 555's output state), the power the
// part takes, every pin's voltage and current, and the engine's extra readouts for it.
import { partReading, floored } from '@/state/sim';
import type { Frame } from '@/engine/types';
import { eng, engNum } from '@/shell/format';
import { CATALOG } from '@/editor/symbols/catalog';
import type { BscPart } from '@/engine/types';
import { readoutLabel, readoutUnit } from './ext-readouts';
import { dutyText } from '@/engine/duty';
import { lossWants } from '@/engine/lossModel';

export type Row = { label: string; value: number | string; unit?: string; title?: string; pct?: boolean; /** a readout: clicking the row probes it */ key?: string };

const num = (p: BscPart, k: string, d: number) => { const v = Number(p.p?.[k]); return isFinite(v) ? v : d; };

/** The device's own quantities, from its pin voltages and currents (pins in docs/DEVICES.md order). */
export function deviceRows(part: BscPart, V: number[], I: number[]): Row[] {
  const t = part.type;
  if (t === 'nmos' || t === 'pmos') {
    const [d, g, s] = [0, 1, 2];
    const vgs = V[g] - V[s], vds = V[d] - V[s];
    // the engines flip a depletion part's threshold (bs-engine mos.rs): N-channel -|vto|, P-channel +|vto|
    let vto = num(part, 'vto', t === 'nmos' ? 2 : -2);
    if (part.variant === 'dep') vto = t === 'nmos' ? -Math.abs(vto) : Math.abs(vto);
    const sg = t === 'nmos' ? 1 : -1, ov = sg * (vgs - vto);
    const region = ov <= 0 ? 'Off (cut-off)' : sg * vds < ov ? 'Linear (triode)' : 'Saturation';
    const own: Row = lossWants(part) ? { label: 'Switch', value: ov > 0 ? 'On' : 'Off' } : { label: 'Region', value: region, title: 'From the model\'s Vth and the pin voltages' };
    return [{ label: 'Vgs', value: vgs, unit: 'V' }, { label: 'Vds', value: vds, unit: 'V' }, { label: 'Id', value: I[d], unit: 'A', title: 'Drain current, into the drain' },
      { label: 'Ig', value: I[g], unit: 'A' }, { label: 'Vgs − Vth', value: vgs - vto, unit: 'V', title: `Overdrive against Vth = ${eng(vto, 'V')} (the model's vto)` }, own];
  }
  if (t === 'npn' || t === 'pnp') {
    const [c, b, e] = [0, 1, 2];
    const vbe = V[b] - V[e], vce = V[c] - V[e], sg = t === 'npn' ? 1 : -1;
    const region = sg * vbe < 0.5 ? 'Off (cut-off)' : sg * vce < 0.2 ? 'Saturation' : 'Active';
    // no beta in cut-off: Ic / Ib is then a ratio of leakage currents (β −0.3); in saturation it is the forced beta
    const beta = region !== 'Off (cut-off)' && Math.abs(I[b]) > 1e-15 ? I[c] / I[b] : NaN;
    return [{ label: 'Vbe', value: vbe, unit: 'V' }, { label: 'Vce', value: vce, unit: 'V' }, { label: 'Ic', value: I[c], unit: 'A', title: 'Collector current, into the collector' },
      { label: 'Ib', value: I[b], unit: 'A' }, { label: 'Ie', value: I[e], unit: 'A' }, { label: 'β (Ic / Ib)', value: isFinite(beta) ? beta.toFixed(1) : '–' }, { label: 'Region', value: region }];
  }
  if (t === 'diode' || t === 'led') return [{ label: 'Vf (A − K)', value: V[0] - V[1], unit: 'V' }, { label: 'If (A → K)', value: I[0], unit: 'A' }];
  if (t === 'igbt') return [{ label: 'Vge', value: V[1] - V[2], unit: 'V' }, { label: 'Vce', value: V[0] - V[2], unit: 'V' }, { label: 'Ic', value: I[0], unit: 'A' }];
  if (t === 'njf' || t === 'pjf') return [{ label: 'Vgs', value: V[1] - V[2], unit: 'V' }, { label: 'Vds', value: V[0] - V[2], unit: 'V' }, { label: 'Id', value: I[0], unit: 'A' }];
  if (t === 'opamp' || t === 'comparator') {
    // in+, in−, out [, v+, v−]: the 3-pin op-amp runs on internal ±15 V rails
    const rows: Row[] = [{ label: 'Vin+ − Vin−', value: V[0] - V[1], unit: 'V', title: 'Differential input' }, { label: 'Vout', value: V[2], unit: 'V' }, { label: 'Iout', value: -I[2], unit: 'A', title: 'Current out of the output pin' }];
    const hi = V.length >= 5 ? V[3] : 15, lo = V.length >= 5 ? V[4] : -15;
    if (t === 'comparator') rows.push({ label: 'Output', value: V[2] > (hi + lo) / 2 ? 'High' : 'Low' });
    else rows.push({ label: 'Headroom to rails', value: Math.min(hi - V[2], V[2] - lo), unit: 'V', title: `Output against the supply ${eng(lo, 'V')} … ${eng(hi, 'V')}` });
    return rows;
  }
  if (t === 'reg') {
    // in, out, gnd (, gnd2 on the isolated DC/DC: the output's return): efficiency from the power in and out (Iq included)
    const vin = V[0] - V[2], vout = V[1] - V[V.length > 3 ? 3 : 2], iout = -I[1], pin = vin * I[0], pout = vout * iout;
    return [{ label: 'Vin', value: vin, unit: 'V' }, { label: 'Vout', value: vout, unit: 'V' }, { label: 'Iout', value: iout, unit: 'A' }, { label: 'Iin', value: I[0], unit: 'A' },
      { label: 'Efficiency', value: pin > 1e-12 && pout > 0 ? `${(100 * pout / pin).toFixed(1)} %` : '–' }, { label: 'Dissipation', value: pin - pout, unit: 'W', title: 'Power in minus power out' }];
  }
  if (t === 'cap') {
    // ½·C·V²: the energy the capacitor holds now (C from the part, V across its two pins)
    const c = Number(part.p?.c), v = V[0] - V[1];
    return isFinite(c) && c > 0 ? [{ label: 'Energy', value: 0.5 * c * v * v, unit: 'J', title: '½·C·V², the energy stored in the capacitor' }] : [];
  }
  if (t === 'timer555' && V.length >= 8) {
    // gnd, trig, out, reset, ctrl, thr, dis, vcc: High when OUT is above half the supply (VCC − GND)
    const vcc = V[7] - V[0], out = V[2] - V[0];
    return [{ label: 'Output', value: out > vcc / 2 ? 'High' : 'Low', title: `OUT ${eng(out, 'V')} against half the supply (${eng(vcc / 2, 'V')})` }];
  }
  if (t === 'vref') return [{ label: part.variant === 'shunt' ? 'Vka' : 'Vout', value: V[0] - V[1], unit: 'V' }, { label: part.variant === 'shunt' ? 'Ika' : 'Iout', value: part.variant === 'shunt' ? I[0] : -I[0], unit: 'A' }];
  return [];
}


/** A pin's name, from the part's symbol (pin 1, pin 2 … when it has none). */
export function pinNamesOf(part: BscPart): string[] {
  let names: string[] = [];
  try { names = CATALOG[part.type]?.pinNames(part.variant, part.p) ?? []; } catch { names = []; }
  return part.pins.map((_, j) => names[j] || `pin ${j + 1}`);
}

export interface LiveSet {
  /** simulation time of the frame */
  t: number;
  /** the device's own quantities, then Power */
  dev: Row[];
  /** per pin: name, voltage against ground, current into the part */
  pins: { name: string; v: number; i: number }[];
  /** the engine's extra readouts (each with its key: a click probes it) */
  extra: Row[];
}

/** Everything the frame knows about the part, or null when it has no reading (fewer than two pins, not in the frame). */
export function liveSet(part: BscPart, f: Frame | null | undefined): LiveSet | null {
  if (!f || part.pins.length < 2) return null;
  const r = partReading(part.id, f);
  if (!r) return null;
  const names = pinNamesOf(part);
  const dev: Row[] = [...deviceRows(part, r.pinV, r.pinI)];
  dev.push({ label: 'Power', value: r.pinI.reduce((s, c, j) => s + c * (r.pinV[j] || 0), 0), unit: 'W', title: 'Σ V·I over the pins: the power the part takes (negative: it delivers power)' });
  const pins = r.pinV.map((v, j) => ({ name: names[j] ?? `pin ${j + 1}`, v, i: r.pinI[j] }));
  const extra: Row[] = [];
  const ex = f.extra?.[part.id];
  // the model's own readouts, named (ext-readouts.ts); an unnamed key shows as the engine gives it
  if (ex) for (const [k, v] of Object.entries(ex)) if (typeof v === 'number') { const d = readoutLabel(part.type, k), u = readoutUnit(part.type, k); extra.push({ label: d?.label ?? k, value: v, unit: u || undefined, pct: d?.pct, title: `${k}: click to probe it (value beside ${part.id}, trace on the scope)`, key: k }); }
  return { t: f.t, dev, pins, extra };
}

/** A row's value as text: engineering units, the display floor on V / A / W, '–' when not a number. */
export function showRow(x: Row): string {
  return typeof x.value === 'string' ? x.value : !isFinite(x.value) ? '–' : x.pct ? dutyText(x.value) : x.key && x.unit ? eng(x.value, x.unit) : x.unit ? eng(floored(x.value, x.unit), x.unit) : engNum(x.value, '');
}
/** A voltage or current with the display floor. */
export const showVI = (x: number, unit: 'V' | 'A' | 'W') => isFinite(x) ? eng(floored(x, unit), unit) : '–';
