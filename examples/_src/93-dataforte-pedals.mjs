import { withLay } from './_lay.mjs';

// Three guitar pedals redrawn from the open-source Dataforte Audio plugins (github.com/dataforte-audio), each the circuit
// that a plugin emulates by hand-written DSP: Rodentia (Pro Co RAT), Cheeky Ape (DigiTech Bad Monkey) and Overbrew
// (Interfax Harmonic Percolator). Values are the ones those plugins document (their READMEs, tools/gen_tf.py and DSP
// constants). Each circuit exports to Faust by the dk method with its pots as live controls.
const sim = (stop, speed, dt = 5e-6, vRange = 5) => ({ dt, speed, vRange, simulate: { stop, maxStep: dt * 2.5 } });
const probes = (L, ...n) => n.flat().forEach(k => L.probe(k, k));
const op5 = (L, id, at, ip, im, out, p) => L.sym(id, 'opamp', at, 'r', p, '5pin', [ip, im, out, 'V9', 'GND']);
const res = (L, id, a, dir, len, r, nets) => L.two(id, 'res', a, dir, len, { r }, undefined, nets);
const cap = (L, id, a, dir, len, c, nets) => L.two(id, 'cap', a, dir, len, { c }, undefined, nets);
/** a pot used as a variable resistor between `x` and `y` (wiper tied to `y`) */
const rheo = (L, id, at, ori, r, pos, taper, x, y, extra = {}) =>
  L.sym(id, 'pot', at, ori, { r, pos, ...extra }, taper, { a: x, b: y, wiper: y });
/** a pot used as a divider: `top` at pin b, ground at pin a, wiper `w` */
const divider = (L, id, at, ori, r, pos, taper, top, w) => L.sym(id, 'pot', at, ori, { r, pos }, taper, { a: 'GND', b: top, wiper: w });

// 1N914 / 1N4148 as the Dataforte plugins model them
const SI = { is: 2.52e-9, n: 1.752 };
// 2N3904-class silicon NPN (beta 200, as Cheeky Ape's gyrator bias)
const Q3904 = { is: 6.7e-15, bf: 200, br: 3, vaf: 74 };

export default function (def0) {
  const def = withLay(def0);
  const cat = 'Audio';

  // ---- Pro Co RAT (Rodentia, model 0: LM308 + 1N914)
  def({ slug: 'rat-distortion-lm308-diode-clipper', category: cat, name: 'RAT distortion: LM308 gain stage, shunt diode clipper, filter and JFET buffer',
    description: 'The Pro Co RAT as the Rodentia plugin documents it. An LM308 (1 MHz gain-bandwidth) runs as a non-inverting stage whose gain leg has two shelves to ground (47 Ω + 2.2 µF and 560 Ω + 4.7 µF) and whose feedback is the DISTORTION pot with 100 pF across it: the gain climbs to about 2100 at full DISTORTION and the gain-bandwidth then limits the top end. The op-amp output, coupled by 4.7 µF and 1 kΩ, is clamped by two silicon diodes to ground, the FILTER pot and 3.3 nF make a 32 kHz to 475 Hz low-pass, and a JFET source follower drives the VOLUME pot. A 0.1 V, 440 Hz tone is clipped hard at the default settings.',
    tags: ['rat', 'distortion', 'guitar pedal', 'lm308', 'diode clipper', 'jfet', 'pot', 'faust'],
    sim: sim(0.02, 2e-3, 5e-6, 5) }, L => {
    L.vdc('V9', 3, 4, 9, 'V9');
    L.vsn('VI', 9, 4, 'IN', { amp: 0.1, freq: 440, offset: 0 });
    // input: 1 MΩ pull-down, 22 nF, 1 kΩ and 1 nF, 1 MΩ bias to the 4.5 V reference
    res(L, 'RPD', [14, 16], 'd', 6, 1e6, ['IN', 'GND']);
    cap(L, 'C1', [16, 14], 'r', 4, 22e-9, ['IN', 'N1']);
    res(L, 'R2', [22, 14], 'r', 4, 1000, ['N1', 'NP']);
    cap(L, 'C2', [28, 16], 'd', 4, 1e-9, ['NP', 'GND']);
    res(L, 'R1', [31, 16], 'd', 6, 1e6, ['NP', 'VB']);
    // gain stage
    op5(L, 'U1', [44, 13], 'NP', 'NN', 'OA', { gain: 3e5, gbw: 1e6, slew: 3e5, rail: 1.5, rout: 50 });
    rheo(L, 'DIST', [44, 6], 'r', 100e3, 0.5, 'log', 'NN', 'OA', { r_end: 10 });
    cap(L, 'C4', [41, 2], 'r', 6, 100e-12, ['NN', 'OA']);
    res(L, 'R3', [35, 20], 'd', 4, 47, ['NN', 'G1']);
    cap(L, 'C5', [35, 24], 'd', 4, 2.2e-6, ['G1', 'GND']);
    res(L, 'R4', [39, 20], 'd', 4, 560, ['NN', 'G2']);
    cap(L, 'C6', [39, 24], 'd', 4, 4.7e-6, ['G2', 'GND']);
    // shunt clipper
    cap(L, 'C7', [50, 13], 'r', 4, 4.7e-6, ['OA', 'N7']);
    res(L, 'R5', [56, 13], 'r', 4, 1000, ['N7', 'CLIP']);
    L.two('D1', 'diode', [62, 15], 'd', 4, SI, 'signal', ['CLIP', 'GND']);
    L.two('D2', 'diode', [65, 19], 'u', 4, SI, 'signal', ['GND', 'CLIP']);
    // filter
    res(L, 'R6', [68, 13], 'r', 4, 1500, ['CLIP', 'NF']);
    rheo(L, 'FILTER', [76, 13], 'r', 100e3, 0.5, 'log', 'NF', 'TONE', { r_end: 10 });
    cap(L, 'C8', [81, 15], 'd', 4, 3.3e-9, ['TONE', 'GND']);
    // JFET follower and volume
    cap(L, 'C9', [84, 13], 'r', 4, 22e-9, ['TONE', 'NG']);
    res(L, 'R7', [90, 15], 'd', 6, 1e6, ['NG', 'VB']);
    L.sym('Q1', 'njf', [96, 13], 'r', { vto: -1.5, beta: 1.33e-3 }, undefined, ['V9', 'NG', 'NS']);
    res(L, 'R8', [97, 18], 'd', 6, 10e3, ['NS', 'GND']);
    cap(L, 'C10', [101, 16], 'r', 4, 1e-6, ['NS', 'NO']);
    divider(L, 'VOLUME', [109, 16], 'l', 100e3, 0.5, 'log', 'NO', 'OUT');
    res(L, 'RL', [115, 18], 'd', 6, 1e6, ['OUT', 'GND']);
    // 4.5 V reference
    res(L, 'RB1', [20, 28], 'd', 5, 100e3, ['V9', 'VB']);
    res(L, 'RB2', [20, 35], 'd', 5, 100e3, ['VB', 'GND']);
    cap(L, 'CB', [24, 35], 'd', 5, 47e-6, ['VB', 'GND']);
    probes(L, 'IN', 'OA', 'CLIP', 'OUT');
  });

  // ---- DigiTech Bad Monkey (Cheeky Ape)
  const NJM = { gain: 1e5, gbw: 15e6, slew: 5e6, rail: 0.9, rout: 50 };
  def({ slug: 'bad-monkey-overdrive-jfet-gyrator-eq', category: cat, name: 'Bad Monkey overdrive: JFET buffer, diode feedback clipper, HIGH and gyrator LOW controls',
    description: 'The DigiTech Bad Monkey as the Cheeky Ape plugin documents it. A J201 source follower buffers the guitar, then a Tube Screamer style op-amp stage clips: two 1N4148 diodes across the 10 kΩ + GAIN feedback, a 1 kΩ + 220 nF gain leg (723 Hz) and 220 pF across the feedback. The HIGH pot sits between the inputs of the second op-amp with its wiper on 47 nF and 1 kΩ, a treble cut or boost. The LOW pot does the same around a one-transistor gyrator, a simulated inductor that resonates near 107 Hz, for a bass cut or boost. LEVEL and an emitter follower give the AMP output, and a fourth-order low-pass after it gives the MIXER (cabinet) output.',
    tags: ['bad monkey', 'overdrive', 'tube screamer', 'gyrator', 'jfet', 'tone control', 'pot', 'faust'],
    sim: sim(0.02, 2e-3, 5e-6, 5) }, L => {
    L.vdc('V9', 3, 4, 9, 'V9');
    L.vsn('VI', 9, 4, 'IN', { amp: 0.1, freq: 440, offset: 0 });
    // input buffer
    res(L, 'R2', [14, 14], 'r', 4, 1000, ['IN', 'NA']);
    cap(L, 'C2', [20, 14], 'r', 4, 47e-9, ['NA', 'NG']);
    cap(L, 'C1', [25, 16], 'd', 4, 120e-12, ['NG', 'GND']);
    res(L, 'R1', [28, 16], 'd', 6, 1e6, ['NG', 'VREF']);
    L.sym('Q1', 'njf', [34, 14], 'r', { vto: -1.5, beta: 8.9e-4 }, undefined, ['V9', 'NG', 'NS']);
    res(L, 'R4', [35, 19], 'd', 6, 10e3, ['NS', 'GND']);
    cap(L, 'C3', [38, 16], 'r', 4, 1e-6, ['NS', 'P1']);
    res(L, 'R3', [43, 18], 'd', 6, 1e6, ['P1', 'VREF']);
    // clipper
    op5(L, 'U1', [52, 15], 'P1', 'N1', 'O1', NJM);
    res(L, 'R7', [46, 8], 'r', 4, 10e3, ['N1', 'NF']);
    rheo(L, 'GAIN', [54, 8], 'r', 100e3, 0.5, 'lin', 'NF', 'O1', { r_end: 100 });
    cap(L, 'C4', [49, 4], 'r', 8, 220e-12, ['N1', 'O1']);
    L.two('D1', 'diode', [49, 1], 'r', 8, SI, 'signal', ['N1', 'O1']);
    L.two('D2', 'diode', [57, -2], 'l', 8, SI, 'signal', ['O1', 'N1']);
    res(L, 'R6', [47, 22], 'd', 4, 1000, ['N1', 'NL']);
    cap(L, 'C5', [47, 26], 'd', 4, 220e-9, ['NL', 'VREF']);
    // HIGH: pot between the + and - inputs, wiper on 47 nF + 1 kΩ
    res(L, 'R8', [60, 16], 'r', 4, 5000, ['O1', 'P2']);
    cap(L, 'C6', [65, 18], 'd', 4, 47e-9, ['P2', 'GND']);
    res(L, 'R10', [68, 18], 'd', 6, 100e3, ['P2', 'VREF']);
    L.sym('HIGH', 'pot', [74, 8], 'r', { r: 100e3, pos: 0.5, r_end: 100 }, 'lin', { a: 'P2', b: 'M2', wiper: 'W2' });
    cap(L, 'C7', [74, 2], 'u', 4, 47e-9, ['W2', 'K2']);
    res(L, 'R11', [78, -2], 'r', 4, 1000, ['K2', 'VREF']);
    op5(L, 'U2', [80, 15], 'P2', 'M2', 'O2', NJM);
    res(L, 'R9', [78, 22], 'r', 6, 5000, ['M2', 'O2']);
    // LOW: pot between the + and - inputs, wiper on 470 nF into the gyrator
    res(L, 'R12', [88, 16], 'r', 4, 22e3, ['O2', 'P3']);
    L.sym('LOW', 'pot', [100, 8], 'r', { r: 100e3, pos: 0.5, r_end: 100 }, 'lin', { a: 'P3', b: 'M3', wiper: 'W3' });
    cap(L, 'C9', [100, 4], 'u', 4, 470e-9, ['W3', 'GB']);
    cap(L, 'C10', [104, -2], 'r', 4, 47e-9, ['GB', 'BQ2']);
    res(L, 'R16', [110, -6], 'u', 6, 100e3, ['BQ2', 'VREF']);
    L.sym('Q2', 'npn', [114, -2], 'r', Q3904, undefined, ['V9', 'BQ2', 'EQ2']);
    res(L, 'R15', [104, 4], 'r', 8, 1000, ['GB', 'EQ2']);
    res(L, 'R14', [118, 2], 'd', 6, 10e3, ['EQ2', 'GND']);
    op5(L, 'U3', [108, 15], 'P3', 'M3', 'O3', NJM);
    res(L, 'R13', [105, 22], 'r', 6, 22e3, ['M3', 'O3']);
    cap(L, 'C8', [105, 25], 'r', 6, 47e-12, ['M3', 'O3']);
    // LEVEL and the output follower: AMP OUT
    cap(L, 'C11', [114, 15], 'r', 4, 10e-6, ['O3', 'LT']);
    divider(L, 'LEVEL', [122, 17], 'l', 100e3, 0.5, 'log', 'LT', 'LW');
    cap(L, 'C12', [125, 19], 'r', 4, 1e-6, ['LW', 'B4']);
    res(L, 'R17', [130, 21], 'd', 6, 100e3, ['B4', 'VREF']);
    L.sym('Q3', 'npn', [134, 19], 'r', Q3904, undefined, ['V9', 'B4', 'E4']);
    res(L, 'R18', [135, 24], 'd', 6, 10e3, ['E4', 'GND']);
    cap(L, 'C13', [138, 22], 'r', 4, 10e-6, ['E4', 'NO']);
    res(L, 'R20', [144, 22], 'r', 4, 100, ['NO', 'AMP']);
    res(L, 'RL1', [150, 24], 'd', 6, 1e6, ['AMP', 'GND']);
    // MIXER OUT: unity-gain Sallen-Key low-pass, passive RC-RC, buffer
    res(L, 'R72', [138, 32], 'r', 4, 10e3, ['E4', 'S1']);
    res(L, 'R73', [144, 32], 'r', 4, 10e3, ['S1', 'S2']);
    cap(L, 'C43', [149, 34], 'd', 4, 2.2e-9, ['S2', 'GND']);
    cap(L, 'C41', [143, 43], 'r', 14, 15e-9, ['S1', 'S3']);
    op5(L, 'U4', [156, 33], 'S2', 'S3', 'S3', NJM);
    res(L, 'R74', [162, 33], 'r', 4, 3320, ['S3', 'S4']);
    cap(L, 'C36', [167, 35], 'd', 4, 10e-9, ['S4', 'GND']);
    res(L, 'R75', [169, 33], 'r', 4, 3320, ['S4', 'S5']);
    cap(L, 'C44', [174, 35], 'd', 4, 2.2e-9, ['S5', 'GND']);
    op5(L, 'U5', [180, 33], 'S5', 'S6', 'S6', NJM);
    cap(L, 'C14', [186, 33], 'r', 4, 10e-6, ['S6', 'NM']);
    res(L, 'R21', [192, 33], 'r', 4, 100, ['NM', 'MIXER']);
    res(L, 'RL2', [198, 35], 'd', 6, 1e6, ['MIXER', 'GND']);
    // 4.5 V reference
    res(L, 'R101', [20, 30], 'd', 5, 27e3, ['V9', 'VREF']);
    res(L, 'R102', [20, 37], 'd', 5, 27e3, ['VREF', 'GND']);
    cap(L, 'C101', [24, 37], 'd', 5, 100e-6, ['VREF', 'GND']);
    probes(L, 'IN', 'O1', 'AMP', 'MIXER');
  });

  // ---- Interfax Harmonic Percolator (Overbrew, stock values, germanium clipper)
  def({ slug: 'harmonic-percolator-germanium-silicon-fuzz', category: cat, name: 'Harmonic Percolator: germanium PNP and silicon NPN stacked fuzz with an asymmetric clipper',
    description: 'The Interfax Harmonic Percolator as the Overbrew plugin documents it (stock values). A germanium PNP (2N404A) and a silicon NPN (2N3565) share their emitters, stacked between 9 V and ground, and a 47 µF capacitor makes that node an AC ground: each transistor is then a common-emitter stage with a collector-to-base resistor, cascaded through 1 µF. The germanium stage sits close to saturation. Two germanium diodes limit the output: D3 cuts the negative half hard, D2 has 4.7 kΩ in series and only rounds the positive half, which gives strong even harmonics. HARMONICS sets the drive and BALANCE the output level.',
    tags: ['harmonic percolator', 'fuzz', 'germanium', 'guitar pedal', 'bjt', 'asymmetric clipper', 'pot', 'faust'],
    sim: sim(0.02, 2e-3, 5e-6, 5) }, L => {
    L.vdc('V9', 3, 4, 9, 'V9');
    L.vsn('VI', 9, 4, 'IN', { amp: 0.2, freq: 440, offset: 0 });
    divider(L, 'HARM', [18, 14], 'mx', 100e3, 0.75, 'log', 'IN', 'HW');
    cap(L, 'C1', [22, 18], 'd', 4, 100e-12, ['HW', 'GND']);
    cap(L, 'C2', [24, 16], 'r', 4, 47e-9, ['HW', 'B1']);
    L.sym('Q1', 'pnp', [32, 16], 'mx', { is: 2.4e-7, bf: 35, br: 2 }, undefined, ['C1N', 'B1', 'E']);
    res(L, 'R1', [26, 24], 'r', 8, 220e3, ['B1', 'C1N']);
    res(L, 'R2', [36, 20], 'd', 6, 20e3, ['C1N', 'GND']);
    cap(L, 'C5', [40, 20], 'd', 6, 1e-9, ['C1N', 'GND']);
    cap(L, 'C3', [36, 6], 'r', 6, 47e-6, ['E', 'GND']);
    cap(L, 'C4', [42, 16], 'r', 4, 1e-6, ['C1N', 'B2']);
    L.sym('Q2', 'npn', [52, 16], 'r', { is: 4.5e-15, bf: 200, br: 3 }, undefined, ['C2N', 'B2', 'E']);
    res(L, 'R3', [48, 8], 'r', 10, 750e3, ['B2', 'C2N']);
    res(L, 'R4', [61, 2], 'd', 6, 91e3, ['V9', 'C2N']);
    cap(L, 'C6', [60, 14], 'r', 4, 100e-9, ['C2N', 'OUTN']);
    L.two('D3', 'diode', [66, 20], 'u', 4, { is: 1.23e-6, n: 1.5 }, 'signal', ['GND', 'OUTN']);
    L.two('D2', 'diode', [70, 16], 'd', 4, { is: 1.23e-6, n: 1.5 }, 'signal', ['OUTN', 'DM']);
    res(L, 'R5', [70, 20], 'd', 4, 4700, ['DM', 'GND']);
    divider(L, 'BALANCE', [78, 14], 'l', 50e3, 0.75, 'log', 'OUTN', 'OUT');
    res(L, 'RL', [84, 16], 'd', 6, 1e6, ['OUT', 'GND']);
    probes(L, 'IN', 'C1N', 'C2N', 'OUT');
  });
}
