import { vert, horz } from './_h.mjs';

// Circuits with the loss model of MOSFET, IGBT and diode: ideal switches whose losses come from the datasheet figures.
export default function (def) {
  // ---- 48 V to 12 V, 5 A, 100 kHz: the layout of buck-12v-to-5v
  def({ slug: 'buck-converter-losses', category: 'Switching converters', name: 'Buck converter losses, 48 V to 12 V, 5 A',
    description: 'M1 and D1 run as loss models: ideal switches that add up conduction and switching losses from the datasheet figures. M1 loses the turn-on and turn-off energy once per cycle, so its switching loss is energy times 100 kHz. Open the Energy view or the Measurements table to read the losses, then double the frequency.',
    sim: { dt: 1e-7, speed: 2e-4, vRange: 48, simulate: { stop: 5e-3, maxStep: 1e-7 } },
    measurements: [
      { name: 'M1 loss', kind: 'loss', signal: 'M1', from: 4e-3 },
      { name: 'D1 loss', kind: 'loss', signal: 'D1', from: 4e-3 },
      { name: 'Total loss', kind: 'loss', signal: '', from: 4e-3 }] }, c => {
    vert(c, 'V1', 'vdc', 2, 2, 12, { v: 48 });
    c.wire([2, 2], [6, 2]);
    c.sym('M1', 'nmos', [8, 1], 'md', { vto: 3, loss_model: 1, lm_ron: 0.025, lm_eon: 20e-6, lm_eoff: 15e-6, lm_vf: 1, lm_err: 2e-6, lm_itest: 10, lm_vtest: 50 }, 'power');
    c.add('VG1', 'vpulse', [[8, -1], [8, -5]], { v1: 0, v2: 10, delay: 0, width: 2.62e-6, period: 1e-5, rise: 2e-8, fall: 2e-8 });
    c.wire([8, -5], [11, -5], [11, 2]);
    c.wire([10, 2], [14, 2]);
    vert(c, 'D1', 'diode', 14, 2, 12, { loss_model: 1, lm_vf: 0.8, lm_err: 5e-6, lm_itest: 10, lm_vtest: 50 }, { variant: 'rectifier', flip: true });
    horz(c, 'L1', 'ind', 2, 14, 22, { l: 100e-6, dcr: 0.02 });
    vert(c, 'C1', 'cap', 22, 2, 12, { c: 100e-6, esr: 0.01 });
    c.wire([22, 2], [26, 2]);
    vert(c, 'RL', 'res', 26, 2, 12, { r: 2.4 });
    c.wire([2, 12], [26, 12]);
    c.gnd([8, 12]);
    c.label('SW', [12, 2]); c.label('VOUT', [26, 2]);
    c.v('V SW', [12, 2]); c.v('V out', [26, 2]); c.i('I L1', 'L1');
    c.probes.push({ label: 'Loss M1', kind: 'q', part: 'M1', q: 'p_loss' });
  });

  // ---- one leg of an IGBT inverter on +-200 V, 20 kHz, 20 A out
  def({ slug: 'igbt-inverter-leg-losses', category: 'Power and drives', name: 'IGBT inverter leg losses, 400 V, 20 A',
    description: 'Two IGBTs with freewheel diodes drive an inductive load from ±200 V at 20 kHz. Both run as loss models. The current flows out of the leg, so only Q1 switches hard: it pays the turn-on and turn-off energy, and the diode of Q2 pays the recovery energy. The transistor of Q2 switches at almost no voltage and loses no switching energy. Each part reports its junction temperature.',
    sim: { dt: 2e-7, speed: 5e-4, vRange: 200, simulate: { stop: 5e-3, maxStep: 2e-7 } },
    measurements: [
      { name: 'Q1 loss', kind: 'loss', signal: 'Q1', from: 4e-3 },
      { name: 'Q2 loss', kind: 'loss', signal: 'Q2', from: 4e-3 }] }, c => {
    const q = { vth: 5, fwd: 1, loss_model: 1, lm_vce: 1.5, lm_rd: 0.03, lm_eon: 0.31e-3, lm_eoff: 0.46e-3, lm_vf: 1.65, lm_err: 60e-6, lm_itest: 20, lm_vtest: 400, rth_ja: 1.5, tamb: 40 };
    const g = { v1: -5, v2: 15, rise: 1e-7, fall: 1e-7, period: 5e-5 };
    vert(c, 'V1', 'vdc', 2, 2, 12, { v: 200 });
    vert(c, 'V2', 'vdc', 2, 12, 22, { v: 200 });
    c.wire([2, 12], [4, 12]); c.gnd([4, 12]);
    c.wire([2, 2], [17, 2], [17, 4]);
    c.sym('Q1', 'igbt', [16, 6], 'r', { ...q });
    c.wire([14, 6], [7, 6]);
    c.add('VG1', 'vpulse', [[7, 6], [7, 10]], { ...g, delay: 0, width: 36.5e-6 });
    c.wire([7, 10], [17, 10]);
    c.wire([17, 8], [17, 14]);
    c.sym('Q2', 'igbt', [16, 16], 'r', { ...q });
    c.wire([14, 16], [7, 16]);
    c.add('VG2', 'vpulse', [[7, 16], [7, 20]], { ...g, delay: 37.5e-6, width: 11.5e-6 });
    c.wire([7, 20], [7, 22]);
    c.wire([17, 18], [17, 22]);
    c.wire([2, 22], [17, 22]);
    c.wire([17, 12], [21, 12]);
    c.add('L1', 'ind', [[21, 12], [25, 12]], { l: 2e-3 });
    c.wire([25, 12], [29, 12]);
    c.add('RL', 'res', [[29, 12], [29, 16]], { r: 5 });
    c.wire([29, 16], [29, 18]); c.gnd([29, 18]);
    c.label('SW', [19, 12]);
    c.v('V SW', [19, 12]); c.i('I load', 'L1');
    c.probes.push({ label: 'Loss Q1', kind: 'q', part: 'Q1', q: 'p_loss' }, { label: 'Loss Q2', kind: 'q', part: 'Q2', q: 'p_loss' });
  });
}
