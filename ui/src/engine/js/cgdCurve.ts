// The VDMOS gate-drain capacitance curve (CGDMIN, CGDMAX, A) of crates/bs-engine/src/devices/semi/vdmos.rs, with its
// charge: j1/vdmos.ts and the level 1 to 3 MOSFET of devices.ts use it.

/** devsup.c DevCapVDMOS: half capacitances (gs, gd) */
export function devcap(vgd: number, cgdmin: number, cgdmax: number, a: number, cgs: number): [number, number] {
  const s = (cgdmax - cgdmin) / (1 + Math.PI / 2), y = cgdmax - s;
  return [0.5 * cgs, vgd > 0 ? 0.5 * (s * Math.tanh(a * vgd) + y) : 0.5 * (s * Math.atan(a * vgd) + y)];
}

/** vdmos.rs charge_and_cap: [cgdCharge(v, 0, ...), the capacitance at v], bit for bit, for the load of every iteration */
export function chargeAndCap(v: number, cmin: number, cmax: number, a: number): [number, number] {
  const s = (cmax - cmin) / (1 + Math.PI / 2), y = cmax - s, x = a * v;
  if (v > 0) return [y * v + s * (x + Math.log(1 + Math.exp(-2 * x)) - Math.LN2) / a, s * Math.tanh(x) + y];
  const at = Math.atan(x);
  return [y * v + s * (v * at - Math.log(1 + a * a * v * v) / (2 * a)), s * at + y];
}

/** datasheet.rs cgd_charge: the integral of the gate-drain capacitance from Vgd = -vds to v */
export function cgdCharge(v: number, vds: number, cmin: number, cmax: number, a: number): number {
  const s = (cmax - cmin) / (1 + Math.PI / 2), y = cmax - s;
  const gg = (u: number) => u * Math.atan(a * u) - Math.log(1 + a * a * u * u) / (2 * a);
  const neg = (w: number) => y * (w + vds) + s * (gg(w) - gg(-vds));
  if (v <= 0) return neg(v);
  const x = a * v, lncosh = x + Math.log(1 + Math.exp(-2 * x)) - Math.LN2;
  return neg(0) + y * v + s * lncosh / a;
}
