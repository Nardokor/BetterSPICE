import { sch, SIM, TAU, NM, PM, D4148, SKY, zen, eng } from './_k.mjs';

export default function (def) {
  const cat = 'Switching converters';
  const SK = { is: 3e-5, n: 1.1, rs: 0.03, bv: 100, cj0: 1e-10 };
  const M = (S, id, col, row, d, g, s, p = NM) => S.p(id, 'nmos', col, row, 'r', [d, g, s], p, 'power');
  /** Gate pulse source from net g (+) to net ref (-): duty of period T, delay in seconds. */
  const G = (S, id, g, ref, col, row, duty, delay, T, vhi = 10) =>
    S.V(id, 'vpulse', g, ref, { v1: 0, v2: vhi, delay, width: duty * T, period: T, rise: 2e-8, fall: 2e-8 }, col, row);
  const TS = 1e-5;
  const CONV = (vr, stop = 1e-3, speed = 1e-4) => ({ dt: 5e-8, speed, vRange: vr, simulate: { stop, maxStep: 1e-7 } });

  def({ slug: 'buck-discontinuous-mode', category: cat, name: 'Buck converter in discontinuous conduction mode',
    description: 'A small inductor (4.7 µH) and a light 10 Ω load: the inductor current falls to zero before the next cycle, so SW floats and rings at the end of each period and the output (about 7 V) is higher than D·Vin = 3.6 V. With a larger L (47 µH) the same circuit would be in continuous mode.',
    sim: CONV(14, 6e-4, 6e-5) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('V1', 'VIN', 12, 0, 0.5);
    M(S, 'M1', 1.8, 0.5, 'VIN', 'GH', 'SW');
    G(S, 'VG', 'GH', 'SW', 1.8, 2.0, 0.3, 0, TS);
    S.D('D1', 0, 'SW', SK, 3.0, 1.8, 'v');
    S.L('L1', 'SW', 'OUT', 4.7e-6, 3.8, 0.0, 'h', { dcr: 0.03 });
    S.C('C1', 'OUT', 0, 47e-6, 4.8, 1.8, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 10, 5.5, 1.8, 'v');
    S.v('V sw', 'SW').v('V out', 'OUT').i('I L1', 'L1');
  });

  def({ slug: 'boost-discontinuous-mode', category: cat, name: 'Boost converter in discontinuous mode (light load)',
    description: 'With only 4.7 µH and a 50 Ω load the boost inductor current reaches zero each cycle and the drain rings freely until M1 switches again. The output rises well above Vin/(1 − D) (here about 5 V to 20 V once settled, 20.9 V from the discontinuous-mode formula, the 0.8 ms run shows it still rising, at 17 V) because energy per cycle is fixed and has nowhere else to go.',
    sim: CONV(22, 8e-4, 8e-5) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('V1', 'VIN', 5, 0, 0.5);
    S.L('L1', 'VIN', 'DR', 4.7e-6, 1.5, -0.6, 'h', { dcr: 0.02 });
    M(S, 'M1', 2.4, 0.9, 'DR', 'G', 0);
    G(S, 'VG', 'G', 0, 1.2, 1.6, 0.5, 0, TS);
    S.D('D1', 'DR', 'OUT', SK, 3.3, -0.6);
    S.C('C1', 'OUT', 0, 47e-6, 4.3, 0.9, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 50, 5.0, 0.9, 'v');
    S.v('V drain', 'DR').v('V out', 'OUT').i('I L1', 'L1');
  });

  def({ slug: 'forward-converter-single-switch', category: cat, name: 'Single-switch forward converter with reset winding',
    description: 'During the on-time the transformer passes power straight to the output LC filter through D1. The tertiary winding and D3 return the magnetising energy to the 48 V input when M1 turns off, limiting the drain plateau to twice Vin (96 V, leakage-inductance spikes still reach about 166 V once settled, the start-up in the 1 ms run is worse). Vout = D · n · Vin = 0.45 × 0.5 × 48 = 10.8 V ideal, 10.4 V measured once settled (the 1 ms run is still ringing around it).',
    sim: CONV(100, 1e-3, 1e-4) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('V1', 'VIN', 48, 0, 0.5);
    S.p('T1', 'xfmr_multi', 2.0, 0.5, 'r', ['VIN', 'DR', 'SA', 0, 0, 'RS'], { lp: 2e-3, ratio: 0.5, ratio2: 1, k: 0.9995 }, 'dual');
    S.D('D3', 'RS', 'VIN', SK, 2.2, -1.6, 'h');
    M(S, 'M1', 1.0, 2.2, 'DR', 'G', 0);
    G(S, 'VG', 'G', 0, 0.2, 2.2, 0.45, 0, TS);
    S.R('RN', 'SA', 'NS', 47, 3.0, -1.6); S.C('CN', 'NS', 0, 1e-9, 3.8, -1.6, 'v');
    S.D('D1', 'SA', 'X', SK, 3.3, -0.3, 'h');
    S.D('D2', 0, 'X', SK, 3.8, 1.4, 'v');
    S.L('L1', 'X', 'OUT', 100e-6, 4.4, -0.3, 'h', { dcr: 0.02 });
    S.C('C1', 'OUT', 0, 100e-6, 5.2, 1.4, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 5, 5.9, 1.4, 'v');
    S.v('V drain', 'DR').v('V x', 'X').v('V out', 'OUT').i('I L1', 'L1');
  });

  def({ slug: 'flyback-rcd-clamp', category: cat, name: 'Flyback with leakage inductance and RCD clamp',
    description: 'The transformer has 3 % leakage (k = 0.97): when M1 turns off the leakage energy drives the drain up in a spike. D2, C2 and R2 (the RCD clamp) absorb it and limit the drain to about Vin + reflected output + clamp voltage instead of a destructive overshoot.',
    sim: CONV(80, 8e-4, 8e-5) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('V1', 'VIN', 24, 0, 0.5);
    S.p('T1', 'xfmr', 2.0, 0.5, 'r', ['VIN', 'DR', 0, 'SA'], { lp: 50e-6, ratio: 0.5, k: 0.97 });
    M(S, 'M1', 1.0, 2.2, 'DR', 'G', 0);
    G(S, 'VG', 'G', 0, 0.2, 2.2, 0.4, 0, TS);
    S.D('D2', 'DR', 'CL', SK, 3.0, -1.5, 'h');
    S.C('C2', 'CL', 'VIN', 10e-9, 4.0, -0.8, 'v'); S.R('R2', 'CL', 'VIN', 1500, 4.7, -0.8, 'v');
    S.D('D1', 'SA', 'OUT', SK, 3.4, 0.2, 'h');
    S.C('C1', 'OUT', 0, 100e-6, 4.4, 1.8, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 10, 5.1, 1.8, 'v');
    S.v('V drain', 'DR').v('V clamp', 'CL').v('V out', 'OUT').i('I M1', 'M1');
  });

  def({ slug: 'push-pull-converter', category: cat, name: 'Push-pull converter',
    description: 'The primary centre tap sits on 12 V. M1 and M2 alternately pull each end to ground (40 % duty each, 50 kHz here per transistor), so the core is driven in both directions. A diode bridge and LC filter rectify the secondary. Dead time between the switches avoids the saturation of the core.',
    sim: CONV(60, 6e-4, 6e-5) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    const T = 2e-5;
    S.DC('V1', 'VCT', 12, 0, 0.5);
    S.p('T1', 'xfmr_multi', 2.2, 0.5, 'r', ['DA', 'VCT', 'DB', 'SA', 'SB'], { lp: 200e-6, ratio: 0.75, k: 0.999 }, 'ct_pri');
    M(S, 'M1', 1.0, 2.4, 'DA', 'GA', 0); M(S, 'M2', 2.4, 2.4, 'DB', 'GB', 0);
    G(S, 'VGA', 'GA', 0, 0.2, 2.4, 0.4, 0, T, 12); G(S, 'VGB', 'GB', 0, 3.2, 2.4, 0.4, T / 2, T, 12);
    S.D('D1', 'SA', 'P', SK, 3.5, -0.9, 'h'); S.D('D2', 'SB', 'P', SK, 3.5, 1.9, 'h');
    S.D('D3', 0, 'SA', SK, 4.3, 0.2, 'v'); S.D('D4', 0, 'SB', SK, 4.9, 0.2, 'v');
    S.R('RN1', 'DA', 'NA', 33, 1.0, -1.2); S.C('CN1', 'NA', 0, 1e-9, 0.3, -1.2, 'v');
    S.R('RN2', 'DB', 'NB', 33, 2.4, -1.2); S.C('CN2', 'NB', 0, 1e-9, 3.0, -1.2, 'v');
    S.L('L1', 'P', 'OUT', 47e-6, 5.4, -0.9, 'h', { dcr: 0.02 });
    S.C('C1', 'OUT', 0, 47e-6, 6.0, 1.0, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 10, 6.7, 1.0, 'v');
    S.v('V drain A', 'DA').v('V drain B', 'DB').v('V out', 'OUT');
  });

  def({ slug: 'half-bridge-converter', category: cat, name: 'Half-bridge converter with centre-tapped secondary',
    description: 'Two 470 µF capacitors split the 48 V input. M1 and M2 alternately connect one end of the primary (through DC-blocking C3) to the top or bottom rail, so the transformer sees ±24 V. The centre-tapped secondary (1:1 overall, so ±12 V per half) and two Schottkys rectify full wave. The LC filter averages it to 24 V × 0.5 × 2 × 0.4 (duty of each switch) = 9.6 V ideal, 9.4 V measured.',
    sim: CONV(60, 1.2e-3, 1.2e-4) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    const T = 2e-5;
    S.DC('V1', 'VIN', 48, 0, 0.5);
    S.C('CA', 'VIN', 'MID', 470e-6, 1.0, -0.8, 'v'); S.C('CB', 'MID', 0, 470e-6, 1.0, 2.2, 'v');
    S.R('RA', 'VIN', 'MID', 1e6, 0.4, -0.8, 'v'); S.R('RB', 'MID', 0, 1e6, 0.4, 2.2, 'v');
    M(S, 'M1', 2.2, -0.5, 'VIN', 'GH', 'SW'); G(S, 'VGH', 'GH', 'SW', 2.2, 1.0, 0.4, 0, T, 12);
    M(S, 'M2', 2.2, 2.7, 'SW', 'GL', 0); G(S, 'VGL', 'GL', 0, 1.3, 3.8, 0.4, T / 2, T, 12);
    S.C('C3', 'SW', 'PA', 1e-6, 3.1, 0.5);
    S.p('T1', 'xfmr_multi', 4.0, 0.5, 'r', ['PA', 'MID', 'SA', 0, 'SB'], { lp: 1e-3, ratio: 1, k: 0.999 }, 'ct');
    S.D('D1', 'SA', 'P', SK, 5.0, -0.9, 'h'); S.D('D2', 'SB', 'P', SK, 5.0, 1.9, 'h');
    S.L('L1', 'P', 'OUT', 47e-6, 5.7, -0.9, 'h', { dcr: 0.02 });
    S.C('C1', 'OUT', 0, 100e-6, 6.3, 1.0, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 10, 7.0, 1.0, 'v');
    S.v('V sw', 'SW').v('V primary', 'PA').v('V out', 'OUT');
  });

  def({ slug: 'phase-shift-full-bridge', category: cat, name: 'Phase-shifted full-bridge converter',
    description: 'Both legs switch at 50 % duty. The right leg lags the left by 54°, and power flows only while diagonal switches overlap, so the phase shift is the control variable. The primary voltage (PA − PB) is a quasi-square wave with zero intervals. A rectifier and LC filter on the secondary give about 9 V.',
    sim: CONV(60, 1.2e-3, 1.2e-4) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    const T = 2e-5, ph = 0.15 * T;
    S.DC('V1', 'VIN', 48, 0, 0.5);
    M(S, 'MA', 1.5, -0.5, 'VIN', 'GA', 'LA'); G(S, 'VGA', 'GA', 'LA', 0.5, -0.5, 0.45, 0, T, 12);
    M(S, 'MB', 1.5, 2.7, 'LA', 'GB', 0); G(S, 'VGB', 'GB', 0, 0.5, 2.7, 0.45, T / 2, T, 12);
    M(S, 'MC', 3.0, -0.5, 'VIN', 'GC', 'RA'); G(S, 'VGC', 'GC', 'RA', 3.0, 1.0, 0.45, ph, T, 12);
    M(S, 'MD', 3.0, 2.7, 'RA', 'GD', 0); G(S, 'VGD', 'GD', 0, 3.0, 4.0, 0.45, T / 2 + ph, T, 12);
    S.L('LK', 'LA', 'PA', 5e-6, 4.4, -0.7, 'h');
    S.p('T1', 'xfmr', 5.3, 0.5, 'r', ['PA', 'RA', 'SA', 'SB'], { lp: 1e-3, ratio: 1, k: 0.999 });
    S.D('D1', 'SA', 'P', SK, 6.3, -0.9, 'h'); S.D('D2', 'SB', 'P', SK, 6.3, 1.9, 'h');
    S.D('D3', 0, 'SA', SK, 7.0, 0.2, 'v'); S.D('D4', 0, 'SB', SK, 7.6, 0.2, 'v');
    S.L('L1', 'P', 'OUT', 47e-6, 7.8, -0.9, 'h', { dcr: 0.02 });
    S.C('C1', 'OUT', 0, 100e-6, 8.5, 1.0, 'v', { esr: 0.03 }); S.R('RL', 'OUT', 0, 10, 9.2, 1.0, 'v');
    S.v('V left leg', 'LA').v('V right leg', 'RA').v('V out', 'OUT').i('I leakage', 'LK');
  });

  def({ slug: 'interleaved-three-phase-buck', category: cat, name: 'Three-phase interleaved buck',
    description: 'Three buck legs share the output capacitor and switch 120° apart (3.3 µs offsets at 100 kHz). Each phase carries one third of the 3 A load, and the three triangular inductor currents sum to a much smaller ripple at three times the switching frequency than a single phase would give.',
    sim: CONV(14, 4e-4, 5e-5) }, c => {
    const S = sch(c, { W: 14, H: 12 });
    S.DC('V1', 'VIN', 12, 0, 1);
    for (let i = 0; i < 3; i++) {
      const r = -0.3, x = i * 3.9; // the three legs side by side (stacked, the sheet was a tall strip at 0.49)
      M(S, 'M' + (i + 1), 1.4 + x, r, 'VIN', 'G' + i, 'S' + i); G(S, 'VG' + i, 'G' + i, 'S' + i, 1.4 + x, r + 1.1, 0.42, i * TS / 3, TS);
      S.D('D' + (i + 1), 0, 'S' + i, SK, 2.6 + x, r + 0.6, 'v');
      S.L('L' + (i + 1), 'S' + i, 'OUT', 22e-6, 3.5 + x, r + 0.0, 'h', { dcr: 0.03 });
    }
    S.C('C1', 'OUT', 0, 100e-6, 12.8, 1.1, 'v', { esr: 0.02 }); S.R('RL', 'OUT', 0, 1.7, 13.5, 1.1, 'v');
    S.v('V out', 'OUT').v('V sw1', 'S0').i('I L1', 'L1').i('I L2', 'L2').i('I L3', 'L3');
  });

  def({ slug: 'buck-switch-node-ringing-snubber', category: cat, name: 'Switch-node ringing and RC snubber',
    description: 'A 12 V hard-switched leg carrying 1 A (current source load) with 20 nH of loop inductance and a slow recovery diode: at turn-on the diode\'s capacitance and the loop inductance ring at about 20 MHz and the SW node overshoots to about 21 V. The RC snubber (3.3 Ω + 1 nF) damps it. Open SN1 (click the switch) and the node rings violently to more than 40 V.',
    sim: { dt: 5e-10, speed: 1e-7, vRange: 25, simulate: { stop: 2.2e-6, maxStep: 1e-9 } } }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('V1', 'VIN', 12, 0, 0.5);
    S.L('LP', 'VIN', 'DR', 20e-9, 1.4, -0.6, 'h');
    M(S, 'M1', 2.4, 0.5, 'DR', 'GH', 'SW', { vto: 3, kp: 8, lambda: 0.01, bodyDiode: 1, cgs: 1e-9, cgd: 1e-10 });
    G(S, 'VG', 'GH', 'SW', 2.4, 2.0, 0.5, 1e-7, 1e-6, 10);
    S.D('D1', 0, 'SW', { is: 1e-6, n: 1.1, rs: 0.03, bv: 60, cj0: 3e-10, tt: 1e-8 }, 3.5, 1.6, 'v');
    S.p('IL', 'idc', 4.3, 1.4, 'v', [0, 'SW'], { i: 1 });
    S.p('SN1', 'switch', 5.1, 0.2, 'h', ['SW', 'SN'], { closed: 1, ron: 0.01 });
    S.R('RS', 'SN', 'SN2', 3.3, 5.9, 1.0, 'v'); S.C('CS', 'SN2', 0, 1e-9, 5.9, 2.2, 'v');
    S.v('V sw', 'SW').v('V drain', 'DR');
  });

  def({ slug: 'bidirectional-half-bridge-converter', category: cat, name: 'Bidirectional buck/boost converter (battery to bus and back)',
    description: 'A 24 V bus and a 12 V battery (each with 100 mΩ source resistance) are joined by a half-bridge and an inductor. The PWM duty sets the direction: below 50 % the battery supplies the bus (boost), above 50 % the bus charges the battery (buck). The control voltage steps from 0.45 to 0.55 at 1.5 ms and the inductor current changes sign from about −6 A to +6 A.',
    sim: CONV(30, 3e-3, 3e-4) }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.DC('VB', 'BUS0', 24, 0, 0.5);
    S.R('RB', 'BUS0', 'BUS', 0.1, 0.6, -1.1, 'v');
    M(S, 'M1', 1.8, -0.5, 'BUS', 'GH', 'SW'); M(S, 'M2', 1.8, 2.7, 'SW', 'GL', 0);
    S.p('U1', 'gatedrv', 9.7, 0.3, 'r', ['HI', 'LI', 'VD', 0, 'GH', 'SW', 'GL', 'VBT'], { vdd_uvlo: 4, deadtime: 1e-7, boot_diode: 0 }, 'half_bridge');
    S.DC('VDR', 'VD', 12, 7.1, 0.0);
    S.R('RBT', 'VD', 'VDB', 4.7, 9.96, -1.4); S.D('DBT', 'VDB', 'VBT', SK, 10.9, -1.4, 'h'); S.C('CBT', 'VBT', 'SW', 100e-9, 10.9, -0.1, 'v');
    S.p('U2', 'pwmgen', 7.9, 1.3, 'r', ['CT', 'HI', 0], { freq: 1e5, vramp_lo: 0, vramp_hi: 1, vhi: 5, rout: 10 });
    S.V('VC', 'vpwl', 'CT', 0, { points: [[0, 0.45], [1.5e-3, 0.45], [1.5001e-3, 0.55], [1, 0.55]] }, 7.1, 1.3);
    S.p('N1', 'not', 8.9, 1.3, 'r', ['HI', 'LI'], { vdd: 5, tpd: 1e-8 });
    S.L('L1', 'SW', 'LO', 47e-6, 3.4, 0.5, 'h', { dcr: 0.03 });
    S.C('C1', 'BUS', 0, 100e-6, 3.0, -1.1, 'v'); S.C('C2', 'LO', 0, 100e-6, 4.3, 1.5, 'v');
    S.R('RBAT', 'LO', 'BAT', 0.1, 5.2, 0.5); S.DC('VBAT', 'BAT', 12, 6.0, 1.6);
    S.v('V sw', 'SW').v('V bus', 'BUS').v('V ctrl', 'CT').i('I L1', 'L1');
  });

  def({ slug: 'led-driver-buck-constant-current', category: cat, name: 'Buck constant-current LED driver',
    description: 'A fixed-frequency (300 kHz) peak-current LED-driver controller turns S1 on at every clock edge and off when the voltage across the 0.4 Ω sense resistor reaches 0.2 V (0.5 A peak), so the string of three LEDs carries an average current of about 0.40 A at 24 V in (0.38 A at 20 V, 0.39 A at 28 V as simulated). The inductor current is a triangle from the peak down to a valley of 0.28 to 0.33 A, which depends on the input voltage. The controller is not hysteretic.',
    sim: { dt: 1e-7, speed: 1e-4, vRange: 30, simulate: { stop: 1.5e-3, maxStep: 1e-7 } } }, c => {
    const S = sch(c, { W: 14, H: 14 });
    S.V('V1', 'vfunc', 'VIN', 0, { wave: 'triangle', freq: 1000, vpp: 8, levels: 'custom', offset: 24 }, 0, 0.5);
    S.p('U1', 'ledctl', 2.3, 0.5, 'r', ['VIN', 0, 'CS', 'GATE', 'VIN'], { vcs: 0.2, fsw: 3e5 }, 'buck_cc');
    S.p('S1', 'vswitch', 4.1, -0.7, 'r', ['VIN', 'SW', 'GATE', 0], { ron: 0.1, roff: 1e8, von: 4, voff: 3 });
    S.D('D1', 0, 'SW', SK, 5.2, 0.9, 'v');
    S.L('L1', 'SW', 'A', 100e-6, 5.9, -0.7, 'h', { dcr: 0.05 });
    S.C('C1', 'A', 'CS', 4.7e-6, 6.6, 0.5, 'v');
    S.p('LD1', 'led', 7.3, 0.3, 'v', ['A', 'L1'], { color: 'white', rs: 0.5 }); S.p('LD2', 'led', 7.3, 1.5, 'v', ['L1', 'L2'], { color: 'white', rs: 0.5 });
    S.p('LD3', 'led', 8.0, 0.9, 'v', ['L2', 'CS'], { color: 'white', rs: 0.5 });
    S.R('RS', 'CS', 0, 0.4, 8.7, 0.9, 'v');
    S.v('V sw', 'SW').v('V led+', 'A').v('V sense', 'CS').i('I L1', 'L1').i('I RS', 'RS');
  });

  // closed-loop buck with a controller block: S1 is a voltage-controlled switch driven by GATE
  const ctlBuck = (slug, name, description, variant, ctl, comp) => def({ slug, category: cat, name, description,
    sim: { dt: 1e-7, speed: 1e-3, vRange: 14, simulate: { stop: 0.006, maxStep: 2e-7 } } }, c => {
    const S = sch(c, { W: 14, H: 14, gap: 6 }); // room for the COMP / SS net labels between V1 and U1
    S.DC('V1', 'VCC', 12, 0, 0.5);
    S.p('U1', 'pwmctl', 2.0, 0.5, 'r', ['VCC', 0, 'FB', 'COMP', 'CSN', 'GATE', 'SS', 'VCC', 'RT'], ctl, variant);
    if (comp) S.C('CC', 'COMP', 0, comp, 0.2, 2.6, 'v');
    S.p('S1', 'vswitch', 3.5, -0.7, 'r', ['VCC', 'SW', 'GATE', 0], { ron: 0.05, roff: 1e7, von: 6, voff: 5 });
    S.D('D1', 0, 'SW', SK, 4.3, 0.9, 'v');
    S.L('L1', 'SW', 'OUT', 47e-6, 5.0, -0.7, 'h', { dcr: 0.02 });
    S.C('C1', 'OUT', 0, 100e-6, 5.8, 0.9, 'v', { esr: 0.02 }); S.R('RL', 'OUT', 0, 5, 6.5, 0.9, 'v');
    S.R('R1', 'OUT', 'FB', 52500, 7.2, -0.7, 'v'); S.R('R2', 'FB', 0, 10000, 7.2, 1.2, 'v');
    S.v('V out', 'OUT').v('V sw', 'SW').v('V gate', 'GATE').i('I L1', 'L1');
  });
  ctlBuck('buck-hysteretic-control', 'Hysteretic (bang-bang) buck converter, 12 V to 5 V',
    'The controller has no oscillator: it turns the switch on when FB falls below its reference by half the hysteresis band and off when it rises above. The switching frequency is therefore set by L, C, ESR and the band (about 26 kHz here), and the response to a load step is immediate. The controller soft-starts itself (ss_time, 1 ms). Its SS and RT pins are not used.',
    'hyst', { vref: 0.8, fsw: 1e5 }, null);
  ctlBuck('buck-constant-on-time', 'Constant on-time (COT) buck converter, 12 V to 5 V',
    'Every time FB drops below the 0.8 V reference the controller fires one on-pulse of fixed length (3.5 µs ≈ Vout/Vin/fsw). The off time stretches or shrinks with the load, so the frequency falls at light load. A COT loop needs no compensation and responds within one cycle. The controller soft-starts itself (ss_time, 1 ms). Its SS and RT pins are not used.',
    'cot', { vref: 0.8, ton: 3.5e-6, fsw: 1e5 }, null);
}
