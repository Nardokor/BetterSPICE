// Inspector fields for the extension types (docs/DEVICES_EXT.md): every parameter the engine model reads
// (crates/bs-engine/src/devices/ext/**, ranges in each module's `specs`), with a label, unit and default.
// params.ts merges these into PARAMS: the inspector shows the first four that apply (FIRST below), All parameters every one.
//
// Row: [key, label, unit, default, flags?, extra?]
//   flags: 'M' main field (the headline value or the live stimulus), 'b' a 0 / 1 switch (No / Yes)
//   default 'auto': the engine derives it from other parameters (the note says how); typing a number overrides it,
//   and an empty field (or "auto") goes back to the derived value.
import type { ParamDef } from './params';

type Row = [string, string, string, number | string, string?, Partial<ParamDef>?];
const FAMILIES = ['hc', 'hct', 'ahc', 'lvc', 'cd4000', 'ls'];
const COLORS = ['red', 'green', 'blue', 'yellow', 'white'];
// (a numeric field left unset: empty with a muted "auto" placeholder; empty or "auto" typed puts it back, paramHints.unsetText)
const auto = (note: string): Partial<ParamDef> => ({ note });
/** the 6-pin isolated gate driver (a 4-pin isolated in an older file has one ground and no barrier) */
const isoDrv = (part: { variant?: string; pins?: unknown[] }) => part.variant === 'isolated' && part.pins?.length !== 4;

const T: Record<string, Row[]> = {
  relay: [
    ['vcoil', 'Coil voltage (nominal)', 'V', 5, 'M', { min: 1.5, max: 48 }], ['rcoil', 'Coil resistance', 'Ω', 70], ['ron', 'Contact resistance', 'Ω', 0.05],
    ['t_op', 'Operate time', 's', 5e-3], ['t_rel', 'Release time', 's', 3e-3],
    ['vpick', 'Must-operate voltage', 'V', 'auto', '', auto('Default 0.75 × coil voltage.')], ['vdrop', 'Must-release voltage', 'V', 'auto', '', auto('Default 0.1 × coil voltage.')],
    ['imax', 'Contact current rating', 'A', 10], ['vmax', 'Contact voltage rating', 'V', 250], ['diode', 'Built-in coil diode', '', 0, 'b'], ['polar', 'Polarised coil', '', 0, 'b'],
    ['lcoil', 'Coil inductance (open)', 'H', 0.05], ['lcoil_closed', 'Coil inductance (closed)', 'H', 'auto', '', auto('Default 1.5 × coil inductance (open).')],
    ['bounce', 'Contact bounce window', 's', 0], ['roff', 'Open-contact resistance', 'Ω', 1e9], ['state', 'Starts operated', '', 0, 'b'],
    ['tc_coil', 'Coil resistance temperature coefficient', '1/°C', 0, '', { note: 'Coil resistance temperature coefficient. Copper: 0.0039. 0: none.' }], ['temp', 'Coil temperature', '°C', 25], ['tnom', 'Reference temperature of the coil resistance', '°C', 25],
  ],
  relay_latch: [
    ['vcoil', 'Set / reset voltage', 'V', 5, 'M', { min: 1.5, max: 48 }], ['rcoil', 'Coil resistance (each)', 'Ω', 125], ['t_op', 'Set / reset time', 's', 3e-3],
    ['pulse_min', 'Minimum pulse width', 's', 10e-3], ['state', 'Starts set', '', 0, 'b', { note: 'Click the relay on the canvas to toggle it.' }],
    ['vpick', 'Must set / reset voltage', 'V', 'auto', '', auto('Default 0.75 × set / reset voltage.')], ['ron', 'Contact resistance', 'Ω', 0.05],
    ['imax', 'Contact current rating', 'A', 2], ['vmax', 'Contact voltage rating', 'V', 250], ['lcoil', 'Coil inductance', 'H', 0.03], ['bounce', 'Contact bounce window', 's', 0], ['roff', 'Open-contact resistance', 'Ω', 1e9],
  ],
  ssr: [
    ['if_on', 'Input current to turn on', 'A', 5e-3, 'M'], ['ron', 'On resistance', 'Ω', 0.1], ['vf', 'Input LED forward voltage', 'V', 1.2],
    ['if_off', 'Input current to turn off', 'A', 'auto', '', auto('Default 0.4 × turn-on current.')], ['t_on', 'Turn-on delay', 's', 1e-4], ['t_off', 'Turn-off delay', 's', 1e-4],
    ['imax', 'Load current rating', 'A', 2], ['vtm', 'On-state voltage (AC)', 'V', 1], ['ih', 'Holding current (AC)', 'A', 0.05], ['vzc', 'Zero-cross window (AC)', 'V', 15], ['roff', 'Off-state resistance', 'Ω', 1e7],
  ],
  sw: [
    ['state', 'Position', '', 0, 'M', { note: 'Click the switch on the canvas. Here: a bit mask, bit k = switch k+1.' }],
    ['ron', 'Contact resistance', 'Ω', 0.02], ['positions', 'Positions (rotary)', '', 8, '', { min: 2, max: 8 }], ['bounce', 'Bounce window on closing', 's', 0],
    ['b_field', 'Applied magnetic field (reed)', 'T', 0, '', { min: 0, max: 5e-3 }], ['b_close', 'Closing field (reed)', 'T', 1e-3],
    ['imax', 'Contact current rating', 'A', 3], ['t_break', 'Break-before-make gap', 's', 1e-3], ['roff', 'Open-contact resistance', 'Ω', 1e9],
  ],
  encoder: [
    ['pos', 'Detent position', '', 0, 'M', { min: 0, max: 40, note: 'Click the knob on the canvas to step it.' }], ['rpm', 'Turning speed (rpm)', '', 0, '', { min: -120, max: 120, note: 'Turns the knob continuously. Negative = counter-clockwise.' }],
    ['ppr', 'Pulses per revolution', '', 20, '', { min: 1, max: 1000 }], ['detents', 'Detents per revolution', '', 20, '', { min: 1, max: 1000 }],
    ['push', 'Push switch pressed', '', 0, 'b'], ['bounce', 'Contact bounce window', 's', 0], ['ron', 'Contact resistance', 'Ω', 2], ['roff', 'Open-contact resistance', 'Ω', 1e9],
  ],
  amux: [
    ['ron', 'On resistance', 'Ω', 100, 'M'], ['family', 'Logic family (select inputs)', '', 'hc', '', { options: FAMILIES }],
    ['ron_vdd', 'Supply for the rated Ron', 'V', 5], ['ron_flat', 'Ron flatness', '', 0.3], ['tsw', 'Switching time', 's', 1e-7], ['t_bbm', 'Break-before-make time', 's', 1e-8],
    ['cs', 'Source capacitance', 'F', 5e-12], ['cd', 'Drain capacitance', 'F', 25e-12], ['qinj', 'Charge injection', 'C', 2e-12], ['icc', 'Supply current', 'A', 1e-6],
    ['en_high', 'Enable active high', '', 0, 'b'], ['nc', 'Normally closed (off when IN high)', '', 0, 'b'], ['roff', 'Off resistance', 'Ω', 1e9],
  ],
  opto: [
    ['ctr', 'Current transfer ratio', 'A/A', 1, 'M'], ['vf', 'LED forward voltage', 'V', 1.2], ['if_test', 'CTR test current', 'A', 10e-3],
    ['blocked', 'Slot blocked (slot)', '', 0, 'b', { note: 'Click the opto-interrupter on the canvas to block / clear the slot.' }], ['reflect', 'Reflectance (reflective)', '', 1, '', { min: 0, max: 1 }],
    ['ift', 'LED trigger current (triac)', 'A', 10e-3], ['ih', 'Holding current (triac)', 'A', 1e-4], ['vtm', 'On-state voltage (triac)', 'V', 1.8], ['vinh', 'Zero-cross inhibit voltage', 'V', 20],
    ['if_th', 'LED threshold current (logic)', 'A', 5e-3], ['tp', 'Propagation delay (logic)', 's', 5e-8],
    ['bf', 'Phototransistor beta', '', 300], ['tr', 'Rise / fall time', 's', 4e-6], ['iceo', 'Dark current', 'A', 1e-8], ['bvceo', 'Vce rating', 'V', 70], ['ctr_exp', 'CTR current exponent', '', 0, '', { min: -1, max: 2 }],
  ],
  pptc: [
    ['ihold', 'Hold current', 'A', 0.5, 'M'], ['itrip', 'Trip current', 'A', 1], ['t_amb', 'Ambient temperature', '°C', 25, '', { min: -40, max: 125 }],
    ['r_min', 'Resistance (min, untripped)', 'Ω', 0.15], ['rmax', 'Resistance (max, untripped)', 'Ω', 'auto', '', auto('Default 1.8 × the minimum (at most the after-trip maximum). The part sits midway between the two until its first trip.')], ['r1max', 'Resistance after a trip (max)', 'Ω', 0.6], ['t_trip', 'Time to trip', 's', 0.1],
    ['i_ttrip', 'Current for the time to trip', 'A', 'auto', '', auto('Default 8 × trip current.')], ['vmax', 'Voltage rating', 'V', 15], ['t_sw', 'Switching temperature', '°C', 125],
    ['pd', 'Tripped dissipation (typ)', 'W', 'auto', '', auto('Datasheet Pd of a tripped part. Default: a 2.2× resistance rise.')], ['r_rise', 'Resistance rise below the switch', '×', 2.2],
  ],
  ntc: [
    ['t_amb', 'Temperature', '°C', 25, 'M', { min: -40, max: 150 }], ['r25', 'Resistance at 25 °C', 'Ω', 10e3], ['beta', 'B constant (K)', '', 3950],
    ['dissipation', 'Dissipation constant', 'W/K', 2e-3], ['tau', 'Thermal time constant', 's', 10], ['pmax', 'Power rating', 'W', 0.2],
    ['t_ref', 'Reference temperature', '°C', 25], ['sh_a', 'Steinhart-Hart A', '', 0], ['sh_b', 'Steinhart-Hart B', '', 0], ['sh_c', 'Steinhart-Hart C', '', 0],
  ],
  ptc: [
    ['t_amb', 'Temperature', '°C', 25, 'M', { min: -40, max: 150 }], ['r25', 'Resistance at 25 °C', 'Ω', 100], ['t_c', 'Switching temperature (ceramic)', '°C', 80],
    ['slope', 'Switching slope, ceramic (1/K)', '', 0.15], ['r_max_ratio', 'Hot / cold resistance ratio', '', 1e4],
    ['alpha', 'Linear coefficient, silicon (1/K)', '', 7.88e-3], ['beta2', 'Square coefficient, silicon (1/K²)', '', 1.937e-5],
    ['dissipation', 'Dissipation constant', 'W/K', 5e-3], ['tau', 'Thermal time constant', 's', 20],
  ],
  rtd: [
    ['t_amb', 'Temperature', '°C', 25, 'M', { min: -200, max: 600 }], ['r0', 'Resistance at 0 °C', 'Ω', 100],
    ['cvd_a', 'Callendar-Van Dusen A (1/K)', '', 3.9083e-3], ['cvd_b', 'Callendar-Van Dusen B (1/K²)', '', -5.775e-7], ['cvd_c', 'Callendar-Van Dusen C (1/K⁴)', '', -4.183e-12],
    ['dissipation', 'Dissipation constant', 'W/K', 2e-3], ['tau', 'Thermal time constant', 's', 3],
  ],
  tcouple: [['t_hot', 'Hot-junction temperature', '°C', 100, 'M', { min: -200, max: 1300 }], ['t_cold', 'Cold-junction temperature', '°C', 25, '', { min: -40, max: 125 }], ['r', 'Wire resistance', 'Ω', 10]],
  ldr: [
    ['lux', 'Illuminance', 'lx', 100, 'M', { min: 0.1, max: 1e5 }], ['r10', 'Resistance at 10 lx', 'Ω', 15e3], ['gamma', 'Gamma (slope)', '', 0.7],
    ['r_dark', 'Dark resistance', 'Ω', 1e6], ['t_rise', 'Response time (to light)', 's', 0.02], ['t_fall', 'Recovery time (to dark)', 's', 0.03],
    ['link', 'Light from part', '', '', '', { text: true, note: 'Id of an LED in the circuit (e.g. D1): its current adds light: 10 mA gives 1000 lx.' }],
  ],
  ferrite: [['z100', 'Impedance at 100 MHz', 'Ω', 600, 'M'], ['dcr', 'DC resistance', 'Ω', 0.15], ['irated', 'Rated current', 'A', 0.5], ['f_srf', 'Self-resonant frequency', 'Hz', 1e9]],
  mov: [['v1ma', 'Varistor voltage (at 1 mA)', 'V', 470, 'M'], ['alpha', 'Nonlinearity exponent', '', 30, '', { min: 2, max: 100 }], ['c', 'Capacitance', 'F', 100e-12], ['e_max', 'Energy rating', 'J', 10], ['r_bulk', 'Bulk resistance', 'Ω', 1]],
  diac: [['vbo', 'Breakover voltage', 'V', 32, 'M'], ['dv', 'Fold-back voltage (DIAC)', 'V', 6], ['ih', 'Holding current', 'A', 1e-4], ['ron', 'On resistance', 'Ω', 5]],
  crd: [['ip', 'Regulated current', 'A', 10e-3, 'M'], ['vk', 'Knee voltage', 'V', 2.5]],
  strain: [['strain', 'Strain (µε)', '', 0, 'M', { min: -2000, max: 2000 }], ['r0', 'Nominal resistance', 'Ω', 350], ['gf', 'Gauge factor', '', 2]],
  photodiode: [
    ['lux', 'Illuminance', 'lx', 100, 'M', { min: 0, max: 1e5 }], ['s_lux', 'Responsivity', 'A/lx', 5e-8], ['i_dark', 'Dark current', 'A', 2e-9], ['cj0', 'Junction capacitance', 'F', 70e-12],
    ['link', 'Light from part', '', '', '', { text: true, note: 'Id of an LED in the circuit (e.g. D1): its current adds light: 10 mA gives 1000 lx.' }],
  ],
  lamp: [
    ['v_rated', 'Rated voltage', 'V', 12, 'M'], ['p_rated', 'Rated power', 'W', 5], ['tau', 'Filament time constant', 's', 0.05],
    ['v_strike', 'Strike voltage (neon)', 'V', 90], ['v_maint', 'Maintaining voltage (neon)', 'V', 60], ['i_rated', 'Rated current (neon)', 'A', 1e-3],
  ],
  dcmotor: [
    ['t_load', 'Load torque', 'N·m', 0, 'M', { min: 0, max: 0.05 }], ['v_rated', 'Rated voltage', 'V', 12], ['rpm_noload', 'No-load speed (rpm)', '', 3000, '', { note: 'Motor shaft speed before the gear. Output = this / gear ratio.' }], ['i_stall', 'Stall current', 'A', 1],
    ['i_noload', 'No-load current', 'A', 0.05], ['l', 'Winding inductance', 'H', 1e-3], ['tau_mech', 'Mechanical time constant', 's', 0.05], ['gear', 'Gear ratio', '', 1, '', { note: 'Output speed = motor speed / gear ratio. The load torque is at the output shaft.' }],
    ['i_max', 'Current rating', 'A', 2], ['ripple', 'Commutation ripple', '', 0, '', { min: 0, max: 0.3 }], ['segments', 'Commutator segments', '', 3, '', { min: 1, max: 64 }],
  ],
  solenoid: [
    ['v_rated', 'Rated voltage', 'V', 12, 'M'], ['r', 'Coil resistance', 'Ω', 24], ['stroke', 'Stroke', 'm', 5e-3], ['t_move', 'Travel time', 's', 0.01],
    ['l_out', 'Inductance (plunger out)', 'H', 0.02], ['l_in', 'Inductance (plunger in)', 'H', 0.06], ['i_pull', 'Pull-in current', 'A', 'auto', '', auto('Default 0.7 × rated current.')], ['i_release', 'Release current', 'A', 'auto', '', auto('Default 0.3 × rated current.')],
  ],
  buzzer: [
    ['f0', 'Resonant / tone frequency', 'Hz', 2700, 'M'], ['v_rated', 'Rated voltage', 'V', 5], ['i_rated', 'Rated current', 'A', 30e-3], ['v_min', 'Minimum voltage (active)', 'V', 3],
    ['r', 'Coil resistance', 'Ω', 16], ['l', 'Coil inductance', 'H', 1.5e-3], ['c', 'Capacitance (piezo)', 'F', 20e-9], ['q', 'Quality factor', '', 8],
  ],
  speaker: [['z', 'Nominal impedance', 'Ω', 8, 'M'], ['fs', 'Resonant frequency', 'Hz', 150], ['p_rated', 'Power rating', 'W', 1], ['re', 'DC resistance', 'Ω', 6.4], ['le', 'Voice-coil inductance', 'H', 1e-4], ['qms', 'Mechanical Q', '', 3], ['qes', 'Electrical Q', '', 0.8]],
  solar: [
    ['g', 'Irradiance', 'W/m²', 1000, 'M', { min: 0, max: 1200 }], ['isc', 'Short-circuit current', 'A', 0.1], ['voc', 'Open-circuit voltage (per cell)', 'V', 0.6], ['cells', 'Cells in series', '', 1, '', { min: 1, max: 100 }],
    ['rs', 'Series resistance', 'Ω', 0.1], ['rsh', 'Shunt resistance', 'Ω', 1000], ['n', 'Ideality factor', '', 1.3],
    ['temp', 'Cell temperature', '°C', 25, '', { group: 'Temperature', note: 'With a temperature coefficient set, current, voltage and maximum power follow temperature.' }],
    ['tnom', 'Reference temperature', '°C', 25, '', { group: 'Temperature', note: 'The temperature the short-circuit current and the open-circuit voltage are given at (25 °C standard test conditions).' }],
    ['tc_isc', 'Short-circuit current coefficient', '%/°C', 0, '', { group: 'Temperature', note: 'Datasheet Isc temperature coefficient (about +0.05 %/°C for silicon).' }],
    ['tc_voc', 'Open-circuit voltage coefficient', '%/°C', 0, '', { group: 'Temperature', note: 'Datasheet Voc temperature coefficient, about −0.3 %/°C for silicon.' }],
  ],
  peltier: [['r', 'Electrical resistance', 'Ω', 2, 'M'], ['seebeck', 'Seebeck coefficient', 'V/K', 0.05], ['rth', 'Thermal resistance', 'K/W', 1]],
  xtal: [
    ['freq', 'Frequency', 'Hz', 16e6, 'M'], ['cl', 'Load capacitance', 'F', 18e-12], ['esr', 'ESR', 'Ω', 40], ['ppm', 'Frequency offset (ppm)', '', 0, '', { min: -100, max: 100 }],
    ['c0', 'Shunt capacitance', 'F', 3e-12], ['cm', 'Motional capacitance', 'F', 7e-15], ['drive_max', 'Drive level rating', 'W', 1e-4], ['ccase', 'Case capacitance (4 pad)', 'F', 0.5e-12], ['i0', 'Start-up kick', 'A', 0],
  ],
  resonator: [['freq', 'Frequency', 'Hz', 8e6, 'M'], ['cl_int', 'Built-in load capacitors', 'F', 15e-12], ['rm', 'Motional resistance', 'Ω', 10], ['c0', 'Shunt capacitance', 'F', 20e-12], ['cm', 'Motional capacitance', 'F', 2e-12], ['drive_max', 'Drive level rating', 'W', 1e-4], ['i0', 'Start-up kick', 'A', 0]],
  xo: [
    ['freq', 'Frequency', 'Hz', 25e6, 'M'], ['ppm', 'Frequency offset (ppm)', '', 0, '', { min: -100, max: 100 }], ['duty', 'Duty cycle', '', 0.5, '', { min: 0.01, max: 0.99 }],
    ['vdd_min', 'Minimum supply', 'V', 1.6], ['idd', 'Supply current', 'A', 5e-3], ['startup', 'Start-up time', 's', 2e-3], ['tr', 'Edge time', 's', 2e-9], ['rout', 'Output resistance', 'Ω', 30],
    ['en_mode', 'EN pin used (low = tri-state)', '', 1, 'b'], ['vpp', 'Clipped-sine swing (TCXO)', 'V', 0.8], ['pull', 'Pull range, VCXO (ppm)', '', 100], ['jitter', 'Period jitter', 's', 0],
  ],
  stepper: [
    ['t_load', 'Load torque', 'N·m', 0, 'M', { min: 0, max: 0.5 }], ['steps', 'Steps per revolution', '', 200], ['r_phase', 'Phase resistance', 'Ω', 2.8], ['i_rated', 'Rated phase current', 'A', 1],
    ['t_hold', 'Holding torque', 'N·m', 0.4], ['l_phase', 'Phase inductance', 'H', 3e-3], ['j', 'Rotor inertia (kg·m²)', '', 5.4e-6], ['t_detent', 'Detent torque', 'N·m', 0.02], ['b', 'Viscous friction', 'N·m·s', 1e-4], ['gear', 'Gear ratio', '', 1],
  ],
  servo: [
    ['range', 'Travel', '°', 180, 'M'], ['speed', 'Speed', '°/s', 600], ['pw_min', 'Pulse width at 0°', 's', 1e-3], ['pw_max', 'Pulse width at full travel', 's', 2e-3],
    ['angle', 'Start angle', '°', 90], ['v_min', 'Minimum supply', 'V', 4], ['i_idle', 'Idle current', 'A', 6e-3], ['i_stall', 'Stall current', 'A', 0.8], ['vth', 'Signal threshold', 'V', 1.5], ['deadband', 'Dead band', 's', 4e-6],
  ],
  bldc: [
    ['t_load', 'Load torque', 'N·m', 0, 'M', { min: 0, max: 0.1 }], ['kv', 'Speed constant (rpm/V)', '', 1000], ['r_phase', 'Phase resistance', 'Ω', 0.1], ['poles', 'Magnet poles', '', 14, '', { min: 2, max: 100 }],
    ['l_phase', 'Phase inductance', 'H', 20e-6], ['j', 'Rotor inertia (kg·m²)', '', 2e-6], ['emf', 'Back-EMF shape', '', 'trap', '', { options: ['trap', 'sine'] }],
  ],
  pot_dual: [['pos', 'Wiper position', '', 0.5, 'M', { min: 0, max: 1 }], ['r', 'Total resistance (each)', 'Ω', 10e3], ['r_end', 'End resistance', 'Ω', 'auto', '', auto('Default 0.005 × total resistance.')]],
  rnet: [['r', 'Resistance (each)', 'Ω', 10e3, 'M']],
  cmc: [['l', 'Inductance (per winding)', 'H', 1e-3, 'M'], ['dcr', 'DC resistance (per winding)', 'Ω', 0.05], ['k', 'Coupling', '', 0.995, '', { min: 0.9, max: 1 }]],
  cap3: [['c', 'Capacitance', 'F', 100e-9, 'M'], ['l_thru', 'Through inductance', 'H', 2e-9], ['rdc', 'Through resistance', 'Ω', 0.01]],
  xfmr_multi: [
    ['ratio', 'Turns ratio (secondary / primary)', '', 1, 'M', { min: 0.01, max: 100 }], ['lp', 'Primary inductance', 'H', 1e-3], ['k', 'Coupling', '', 0.999, '', { min: 0.9, max: 1 }],
    ['ratio2', 'Second secondary ratio (dual)', '', 'auto', '', auto('Default = turns ratio.')], ['ratio_aux', 'Auxiliary ratio (flyback)', '', 0.2],
    ['n', 'Secondary turns (current transformer)', '', 100], ['rp', 'Primary resistance', 'Ω', 0], ['rs', 'Secondary resistance', 'Ω', 0],
  ],
  jumper: [['state', 'Closed (3-pad: c–b)', '', 0, 'bM', { note: 'Click the jumper on the canvas to toggle it.' }], ['r', 'Closed resistance', 'Ω', 1e-3]],
  bridge: [['vf', 'Forward voltage (per diode)', 'V', 1, 'M'], ['if_test', 'at forward current', 'A', 1], ['irated', 'Rated current', 'A', 2], ['bv', 'Reverse voltage rating', 'V', 1000], ['cj0', 'Junction capacitance', 'F', 20e-12]],
  diode2: [['kind', 'Diode kind', '', 'signal', 'M', { options: ['signal', 'schottky'] }], ['bv', 'Breakdown voltage', 'V', 75], ['n', 'Emission coefficient', '', 1.8], ['is', 'Saturation current', 'A', 'auto', '', auto('Default: fitted to 0.75 V (signal) / 0.4 V (Schottky) at 10 mA.')], ['cj0', 'Junction capacitance', 'F', 2e-12]],
  esd: [['vrwm', 'Working voltage', 'V', 5, 'M'], ['cj', 'Line capacitance', 'F', 1e-12], ['vbr', 'Breakdown voltage', 'V', 'auto', '', auto('Default 1.3 × working voltage.')], ['vc', 'Clamping voltage at Ipp', 'V', 'auto', '', auto('Default 2.4 × working voltage.')], ['ipp', 'Peak pulse current', 'A', 5]],
  scr: [['igt', 'Gate trigger current', 'A', 200e-6, 'M'], ['ih', 'Holding current', 'A', 5e-3], ['vgt', 'Gate trigger voltage', 'V', 0.8], ['vtm', 'On-state voltage', 'V', 1.4], ['itm', 'at on-state current', 'A', 5], ['vdrm', 'Breakover voltage', 'V', 600], ['dvdt_crit', 'Critical dV/dt', 'V/s', 50e6]],
  triac: [['igt', 'Gate trigger current', 'A', 10e-3, 'M'], ['ih', 'Holding current', 'A', 15e-3], ['vgt', 'Gate trigger voltage', 'V', 1], ['vtm', 'On-state voltage', 'V', 1.5], ['itm', 'at on-state current', 'A', 10], ['vdrm', 'Breakover voltage', 'V', 600], ['quadrants', 'Trigger quadrants', '', '123', '', { options: ['123', '1234'] }]],
  gdt: [['v_spark', 'DC spark-over voltage', 'V', 90, 'M'], ['v_arc', 'Arc voltage', 'V', 15], ['v_glow', 'Glow voltage', 'V', 'auto', '', auto('Default 0.7 × spark-over voltage.')], ['i_glow', 'Glow-to-arc current', 'A', 0.5], ['i_hold', 'Extinguish current', 'A', 0.1], ['k_imp', 'Impulse spark-over rise per decade', '', 0.1]],
  darr: [['vce_sat', 'Vce(sat) at 200 mA', 'V', 0.9, 'M'], ['imax', 'Output current rating', 'A', 0.5], ['rin', 'Input resistance', 'Ω', 2.7e3]],
  loadsw: [['ron', 'On resistance', 'Ω', 0.03, 'M'], ['t_rise', 'Output rise time', 's', 1e-3], ['von', 'ON / EN threshold', 'V', 1], ['von_hys', 'Enable hysteresis', 'V', 0], ['en_low', 'Enable active low', '', 0, 'b'], ['von_ref', 'Threshold from VIN', '', 0, 'b'], ['ilim', 'Current limit', 'A', 2], ['k_ilim', 'eFuse ILIM constant (Ilim = k / R)', 'A·Ω', 1e5], ['t_flt', 'eFuse fault delay', 's', 1e-3], ['qod', 'Output discharge when off', '', 1, 'b']],
  hbridge2: [['ron', 'On resistance (high + low side)', 'Ω', 0.36, 'M'], ['ilim', 'Overcurrent trip', 'A', 2], ['deadtime', 'Dead time', 's', 2e-7]],
  stepdrv: [['ilim', 'Phase current limit', 'A', 1, 'M', { note: 'With VREF wired, VREF sets it: VREF / (8 Rsense) A4988, VREF / (5 Rsense) DRV8825.' }], ['rsense', 'Sense resistor', 'Ω', 0.1], ['ron', 'On resistance', 'Ω', 0.32], ['toff', 'Chopper off time', 's', 20e-6], ['ripple', 'Current ripple (averaged)', '', 0, '', { min: 0, max: 1 }]],
  inamp: [
    ['gain', 'Gain (fixed / difference)', 'V/V', 1, 'M'], ['rf', 'Internal feedback resistors (Rg variant)', 'Ω', 24.7e3, '', { note: 'Gain = 1 + 2 rf / Rg.' }], ['gbw', 'Gain-bandwidth', 'Hz', 1e6], ['slew', 'Slew rate', 'V/s', 1.2e6],
    ['vos', 'Input offset', 'V', 50e-6], ['cmrr_db', 'CMRR', 'dB', 100], ['rail', 'Output headroom', 'V', 1.2], ['iq', 'Supply current', 'A', 1.3e-3],
  ],
  csa: [['gain', 'Gain', 'V/V', 50, 'M'], ['bw', 'Bandwidth', 'Hz', 350e3], ['vos', 'Input offset', 'V', 100e-6], ['rail', 'Output headroom', 'V', 0.03], ['ib', 'Input bias current', 'A', 75e-6], ['vcm_max', 'Common-mode rating', 'V', 26]],
  isense_hall: [['sens', 'Sensitivity', 'V/A', 0.185, 'M'], ['r_ip', 'Primary resistance', 'Ω', 1.2e-3], ['bw', 'Bandwidth', 'Hz', 80e3]],
  mult: [['scale', 'Scale factor', 'V', 10, 'M'], ['bw', 'Bandwidth', 'Hz', 1e6]],
  ota: [['rout', 'Output resistance', 'Ω', 1e7, 'M']],
  audioamp: [['gain', 'Gain', 'V/V', 20, 'M', { note: 'LM386: set by the GAIN pins (open 20, capacitor 200).' }], ['iq', 'Quiescent current', 'A', 4e-3], ['eff', 'Efficiency (class D)', '', 0.85, '', { min: 0.05, max: 1 }], ['rail', 'Output headroom', 'V', 0.3]],
  ldo: [
    ['vset', 'Output voltage', 'V', 3.3, 'M', { min: 0.8, max: 15, note: 'Fixed variants. adj3 / adj5: the divider on ADJ sets the output.' }], ['vdo', 'Dropout (at current limit)', 'V', 0.3], ['ilim', 'Current limit', 'A', 0.6],
    ['iq', 'Quiescent current', 'A', 50e-6], ['ven_on', 'EN threshold', 'V', 1], ['vref', 'Reference (adj)', 'V', 1.25], ['iadj', 'ADJ pin current (adj3)', 'A', 50e-6], ['gm', 'Error-amp gain (adj5)', 'A/V', 1e4], ['rout', 'Output resistance', 'Ω', 0.02, '', { note: 'The load regulation: the output falls by this much per amp drawn.' }],
    ['tol', 'Output accuracy', '%', 0, '', { min: 0, max: 100, group: 'Accuracy', note: 'Datasheet output accuracy, used by Tolerance. 0: exact.' }],
    ['tolDist', 'Accuracy distribution', '', 'gauss', '', { options: ['gauss', 'uniform'], group: 'Accuracy', note: 'Gauss: the accuracy is the 3-sigma limit. Uniform: any value inside it is equally likely.' }],
    ['lnr', 'Line regulation', 'mV/V', 0, '', { group: 'Accuracy', note: 'Line regulation: output change per volt of input. 0: none.' }],
    ['vin_nom', 'Input the output is given at', 'V', 'auto', '', { group: 'Accuracy', note: 'Used with the line regulation. Default: the output voltage plus the dropout plus 1 V.' }],
    ['tc', 'Temperature coefficient', 'ppm/°C', 0, '', { group: 'Temperature', note: 'Drift of the output voltage with temperature, around the model temperature. 0: none.' }],
    ['tc2', 'Temperature curvature', 'ppm/°C²', 0, '', { group: 'Temperature' }], ['temp', 'Device temperature', '°C', 25, '', { group: 'Temperature' }], ['tnom', 'Model temperature', '°C', 25, '', { group: 'Temperature', note: 'The temperature the output voltage is given at.' }],
    ['psrr_db', 'Ripple rejection (PSRR)', 'dB', 'auto', '', { group: 'Rejection', note: 'Input ripple rejection above the PSRR corner. Empty: none.' }],
    ['psrr_fc', 'PSRR corner', 'Hz', 'auto', '', { group: 'Rejection', note: 'Below the corner the rejection improves 20 dB per decade. Default 159 Hz.' }],
    ['lnr_dc', 'Ripple by PSRR only', '', 0, 'b', { group: 'Rejection', note: 'The line regulation acts on slow input changes only.' }],
    ['rdis', 'Output to ground', 'Ω', 1e6, 'M', { group: 'Pins', note: 'The resistance from the output to ground inside the part.' }],
    ['ren', 'Enable to ground', 'Ω', 1e6, 'M', { group: 'Pins', note: 'The pull-down inside the EN pin.' }],
    ['vdo0', 'Dropout at zero current', 'V', 0, '', { group: 'Accuracy', note: 'Dropout at no load. 0: proportional to the current.' }],
    ['neg', 'Negative output', '', 0, 'b', { note: 'The output is below the reference pin.' }],
    ['en', 'Output noise', 'nV/√Hz', 0, '', { group: 'Noise', note: 'White output voltage noise density, used by the Noise analysis. 0: noiseless.' }], ['en_fc', 'Noise corner frequency', 'Hz', 0, '', { group: 'Noise', note: 'Where the 1/f noise equals the white noise. 0: no 1/f noise.' }],
    ['tss', 'Soft-start time', 's', 0, '', { group: 'Start-up', note: 'After the input comes up, the output target ramps from 0 over this time. 0: no soft start.' }],
    ['ifold', 'Foldback current', 'A', 'auto', '', { group: 'Protection', note: 'Foldback: the current limit at 0 V output. Empty: constant limit.' }],
    ['fu', 'Loop unity-gain frequency', 'Hz', 'auto', '', { group: 'Stability', note: 'Turns on the regulator loop, so the output capacitor and ESR decide stability. Empty: a plain source. Fixed-output variants only.' }],
    ['rol', 'Open-loop output resistance', 'Ω', 100, '', { group: 'Stability', note: 'The pass device resistance before the loop reduces it to the output resistance above.' }],
    ['fp2', 'Second pole', 'Hz', 'auto', '', { group: 'Stability', note: 'The second pole of the loop. Default 10 times the unity-gain frequency.' }],
  ],

  supervisor: [
    ['vth', 'Threshold', 'V', 2.93, 'M', { note: 'Reset: the output goes low below this voltage. Window: the lower limit.' }], ['hys', 'Hysteresis', 'V', 'auto', '', { note: 'Default 1 % of the threshold.' }],
    ['vth_hi', 'Upper threshold (window)', 'V', 'auto', '', { note: 'Window variant: the output also goes low above this voltage. Default 1.1 times the threshold.' }],
    ['delay', 'Reset delay', 's', 'auto', '', { note: 'How long the output stays low after the input recovers. Default 200 µs for the reset variant, none otherwise.' }],
    ['rout', 'Output resistance', 'Ω', 100], ['open_drain', 'Open-drain output', '', 0, 'b'], ['active_high', 'Active-high output', '', 0, 'b', { note: 'The output is high while the input is out of range.' }],
  ],
  gatedrv: [
    ['src_a', 'Peak source current', 'A', 2, 'M', { note: 'The output current into a low gate: sets the output resistance.' }], ['snk_a', 'Peak sink current', 'A', 3, '', { note: 'The output current out of a high gate.' }],
    ['tpd', 'Propagation delay', 's', 20e-9], ['vth', 'Input threshold', 'V', 1.65], ['vhys', 'Input hysteresis', 'V', 0.8],
    ['vdd_uvlo', 'VDD undervoltage lockout', 'V', 4.5, '', { note: 'The output is held low below this supply.' }], ['vdd_hys', 'VDD lockout hysteresis', 'V', 0.3],
    ['vb_uvlo', 'VB undervoltage lockout', 'V', 4.2, '', { note: 'High-side variants: the high output is held low while the bootstrap supply is below this.' }],
    ['deadtime', 'Dead time', 's', 0, '', { note: 'Half-bridge variants: both outputs stay low this long at each change.' }], ['interlock', 'Shoot-through interlock', '', 0, 'b'],
    ['boot_diode', 'Built-in bootstrap diode', '', 1, 'b'], ['iq', 'Quiescent current', 'A', 0.1e-3],
    ['r_iso', 'Isolation resistance', 'Ω', 1e12, '', { when: isoDrv, note: 'Isolated variant: between GND1 and GND2, the leakage of the isolation barrier.' }],
    ['c_iso', 'Isolation capacitance', 'F', 1e-12, '', { when: isoDrv, note: 'Isolated variant: between GND1 and GND2, the barrier capacitance that couples the output side steps back. 0: none.' }],
  ],
  hbridge: [
    ['rds_on', 'On resistance (per switch)', 'Ω', 0.5, 'M'], ['ilim', 'Current limit', 'A', 3.6], ['deadtime', 'Dead time', 's', 200e-9], ['vth', 'Input threshold', 'V', 1.5], ['vm_uvlo', 'VM undervoltage lockout', 'V', 4],
  ],
  pwmctl: [
    ['vref', 'Feedback reference', 'V', 0.8, 'M', { note: 'The voltage the feedback pin is regulated to (2.5 V default for the PFC variant).' }], ['fsw', 'Switching frequency', 'Hz', 2e5, '', { note: 'The clock of the fixed-frequency variants.' }],
    ['dmax', 'Maximum duty', '', 0.9, '', { min: 0.05, max: 1 }], ['dmin', 'Minimum duty', '', 0, '', { min: 0, max: 1 }],
    ['ea_gm', 'Error-amplifier transconductance', 'A/V', 1e-3, '', { group: 'Error amplifier' }], ['ea_gain', 'Error-amplifier voltage gain', 'V/V', 1e4, '', { group: 'Error amplifier', note: 'Sets the output resistance of the error amplifier with its transconductance.' }],
    ['cs_gain', 'Current-sense gain', 'V/V', 3, '', { group: 'Current sense', note: 'Current mode: the COMP voltage over this is the peak-current threshold.' }], ['cs_limit', 'Cycle-by-cycle current limit', 'V', 1, '', { group: 'Current sense', note: 'The sense-pin voltage that ends the cycle.' }],
    ['slope', 'Slope compensation', 'V/s', 0, '', { group: 'Current sense', note: 'Current mode: the threshold falls by this much per second within the cycle.' }], ['blanking', 'Leading-edge blanking', 's', 1e-7, '', { group: 'Current sense' }],
    ['ss_time', 'Soft-start time', 's', 1e-3, '', { group: 'Start-up' }], ['uvlo_on', 'Turn-on input voltage', 'V', 4.5, '', { group: 'Start-up' }], ['uvlo_off', 'Turn-off input voltage', 'V', 'auto', '', { group: 'Start-up', note: 'Default 0.5 V below the turn-on voltage.' }],
    ['deadtime', 'Dead time (half-bridge outputs)', 's', 5e-8, '', { group: 'Output' }], ['gate_drive', 'Gate drive strength', '', 1, '', { group: 'Output', note: 'Output resistance is 10 ohm divided by this.' }], ['vclamp', 'Gate voltage clamp', 'V', 15, '', { group: 'Output' }],
    ['vramp', 'Ramp / COMP range', 'V', 2, '', { group: 'Modulator', note: 'Voltage mode: the COMP swing that spans 0 to 100 % duty. Transition mode and frequency modulation use it the same way.' }],
    ['ton', 'On time', 's', 1e-6, '', { group: 'Modulator', note: 'Constant-on-time and transition-mode variants (10 µs for the PFC variant).' }], ['toff_min', 'Minimum off time', 's', 2e-7, '', { group: 'Modulator' }],
    ['vhys', 'Feedback hysteresis', 'V', 0.01, '', { group: 'Modulator', note: 'Hysteretic variant.' }], ['fmin', 'Minimum frequency', 'Hz', 'auto', '', { group: 'Modulator', note: 'Resonant variant. Default half the switching frequency.' }], ['fmax', 'Maximum frequency', 'Hz', 'auto', '', { group: 'Modulator', note: 'Default twice the switching frequency.' }],
    ['zcd_th', 'Zero-crossing detect threshold', 'V', 0.05, '', { group: 'Modulator', note: 'Transition-mode variants.' }], ['t_restart', 'Restart time', 's', 50e-6, '', { group: 'Modulator', note: 'Transition-mode variants: the cycle restarts after this long without a zero crossing.' }],
    ['iq', 'Supply current', 'A', 2e-3, '', { group: 'Supply' }],
  ],
  ledctl: [
    ['vcs', 'Current-sense threshold', 'V', 0.2, 'M', { note: 'The sense-pin voltage that ends the cycle: the LED current is this over the sense resistor.' }], ['fsw', 'Switching frequency', 'Hz', 1e5], ['dmax', 'Maximum duty', '', 0.95, '', { min: 0.05, max: 1 }],
    ['dmin', 'Minimum duty', '', 0, '', { min: 0, max: 1 }], ['blanking', 'Leading-edge blanking', 's', 1e-7], ['ss_time', 'Soft-start time', 's', 0], ['uvlo_on', 'Turn-on input voltage', 'V', 4.5], ['uvlo_off', 'Turn-off input voltage', 'V', 'auto', '', { note: 'Default 0.5 V below the turn-on voltage.' }],
    ['deadtime', 'Dead time', 's', 5e-8], ['gate_drive', 'Gate drive strength', '', 1, '', { note: 'Output resistance is 10 ohm divided by this.' }], ['vclamp', 'Gate voltage clamp', 'V', 15], ['iq', 'Supply current', 'A', 2e-3],
  ],
  chgctl: [
    ['ichg', 'Charge current', 'A', 1, 'M'], ['vfloat', 'Float voltage', 'V', 'auto', '', { note: 'Default 4.2 V for the constant-current and constant-voltage variant, 13.6 V for the float variant.' }],
    ['iterm', 'Termination current', 'A', 'auto', '', { note: 'Charge ends at this current. Default: a tenth of the charge current, 0 for float.' }],
    ['precharge', 'Pre-charge current', 'A', 'auto', '', { note: 'The current below the pre-charge voltage. Default a tenth of the charge current (the charge current for the float variant).' }],
    ['vpre', 'Pre-charge threshold', 'V', 'auto', '', { note: 'Below this battery voltage the pre-charge current is used. Default 3 V (0 for the float variant).' }], ['rsense', 'Sense resistor', 'Ω', 0.1],
  ],
  buckic: [
    ['vref', 'Feedback voltage', 'V', 0.8, 'M'], ['fsw', 'Switching frequency', 'Hz', 5e5], ['ilim', 'Switch current limit', 'A', 3], ['ron_hs', 'High-side on resistance', 'Ω', 0.1], ['ron_ls', 'Low-side on resistance (sync)', 'Ω', 0.08],
    ['ss_time', 'Soft-start time', 's', 1e-3], ['dmax', 'Maximum duty', '', 0.95, '', { min: 0.05, max: 1 }], ['ven_on', 'EN threshold', 'V', 1.2], ['iq', 'Quiescent current', 'A', 0.5e-3],
    ['ilim_neg', 'Reverse current limit', 'A', 0, '', { note: '0 = no reverse inductor current (PFM / diode emulation), > 0 = forced PWM.' }], ['deadtime', 'Dead time (sync)', 's', 2e-8], ['kp', 'Current-loop gain', '', 2], ['ripple', 'Ripple (averaged)', '', 0, '', { min: 0, max: 1 }],
  ],
  boostic: [['vref', 'Feedback voltage', 'V', 0.6, 'M'], ['fsw', 'Switching frequency', 'Hz', 1.2e6], ['ilim', 'Switch current limit', 'A', 4], ['ron', 'Switch on resistance', 'Ω', 0.08], ['ss_time', 'Soft-start time', 's', 1e-3], ['dmax', 'Maximum duty', '', 0.9, '', { min: 0.05, max: 0.98 }], ['slope', 'Slope compensation', 'A/s', 1.44e6]],
  charger: [
    ['vfloat', 'Float (charge) voltage', 'V', 4.2, 'M'], ['k_prog', 'PROG constant (Ichg = k / R_PROG)', 'V', 1200], ['i_term', 'Termination current (× Ichg)', '', 0.1, '', { min: 0, max: 1 }], ['v_trickle', 'Trickle-charge threshold', 'V', 2.9],
    ['vin_min', 'Minimum input', 'V', 4], ['t_reg', 'Thermal regulation', '°C', 120], ['rth', 'Thermal resistance', 'K/W', 60], ['t_amb', 'Ambient temperature', '°C', 25],
  ],
  batprot: [['v_oc', 'Overcharge threshold', 'V', 4.25, 'M'], ['v_od', 'Overdischarge threshold', 'V', 2.4], ['v_ocp', 'Overcurrent threshold (CS)', 'V', 0.15], ['v_sc', 'Short-circuit threshold (CS)', 'V', 1.35], ['t_oc', 'Overcharge delay', 's', 80e-3], ['t_od', 'Overdischarge delay', 's', 40e-3], ['t_ocp', 'Overcurrent delay', 's', 10e-3]],
  psu_module: [['vout', 'Output voltage', 'V', 5, 'M'], ['pout', 'Rated power', 'W', 3], ['eff', 'Efficiency', '', 0.75, '', { min: 0.05, max: 1 }], ['vin_min', 'Minimum input', 'V', 4.5], ['vin_max', 'Maximum input', 'V', 5.5], ['rout', 'Output resistance', 'Ω', 0.05], ['ripple', 'Output ripple (p-p)', 'V', 0.05], ['fsw', 'Ripple frequency', 'Hz', 65e3]],
  offline: [['ilim', 'Current limit', 'A', 0.25, 'M'], ['vfb', 'Feedback threshold', 'V', 1.65], ['rds_on', 'Switch on resistance', 'Ω', 24]],
  led_rgb: [['vf_r', 'Red forward voltage', 'V', 2, 'M'], ['vf_g', 'Green forward voltage', 'V', 3.1], ['vf_b', 'Blue forward voltage', 'V', 3.1], ['if_test', 'at forward current', 'A', 20e-3]],
  led_bar: [['vf', 'Forward voltage', 'V', 2, 'M'], ['if_test', 'at forward current', 'A', 10e-3], ['color', 'Colour', '', 'red', '', { options: COLORS }]],
  seg7: [['vf', 'Forward voltage (per segment)', 'V', 2, 'M'], ['if_test', 'at forward current', 'A', 10e-3], ['color', 'Colour', '', 'red', '', { options: COLORS }]],
  seg7x4: [['vf', 'Forward voltage (per segment)', 'V', 2, 'M'], ['if_test', 'at forward current', 'A', 10e-3], ['color', 'Colour', '', 'red', '', { options: COLORS }]],
  ledmatrix: [['vf', 'Forward voltage (per LED)', 'V', 2, 'M'], ['if_test', 'at forward current', 'A', 10e-3], ['color', 'Colour', '', 'red', '', { options: COLORS }]],
  ws2812: [['i_led', 'LED current (per colour, full)', 'A', 12e-3, 'M'], ['idd', 'Quiescent current', 'A', 1e-3], ['t_th', 'Bit threshold (0 / 1)', 's', 0.6e-6], ['t_reset', 'Reset (latch) time', 's', 50e-6]],
  phototr: [
    ['lux', 'Illuminance', 'lx', 100, 'M', { min: 0, max: 1e5 }], ['s_lux', 'Base photocurrent per lux', 'A/lx', 1e-6], ['bf', 'Beta', '', 500], ['i_dark', 'Dark current', 'A', 1e-7], ['tr', 'Rise / fall time', 's', 15e-6],
    ['link', 'Light from part', '', '', '', { text: true, note: 'Id of an LED in the circuit (e.g. D1): its current adds light: 10 mA gives 1000 lx.' }],
  ],
  irrx: [
    ['carrier', 'Carrier received', '', 0, 'bM', { note: 'Yes = an f0 carrier reaches the receiver (OUT goes low). Or link an IR LED, or drive it from code.' }], ['f0', 'Carrier frequency', 'Hz', 38e3],
    ['link', 'IR from part', '', '', '', { text: true, note: 'Id of an IR LED in the circuit (e.g. D1) whose bursts the receiver sees.' }], ['i_th', 'LED current to detect', 'A', 1e-3], ['n_min', 'Carrier cycles to detect', '', 10], ['t_gap', 'Gap to release', 's', 300e-6],
  ],
  display: [['idd', 'Supply current', 'A', 1.5e-3, 'M'], ['vf_bl', 'Backlight forward voltage (LCD)', 'V', 3.1], ['addr', 'I2C address (OLED)', '', 60, '', { min: 0, max: 127, note: '60 = 0x3C.' }], ['r_pull', 'I2C module pull-ups', 'Ω', 4.7e3], ['t_refresh', 'Refresh time (e-paper)', 's', 2]],
  hall: [
    ['b', 'Magnetic field', 'mT', 0, 'M', { min: -50, max: 50 }], ['bop', 'Operate point', 'mT', 10], ['brp', 'Release point', 'mT', 7, '', { note: 'Bipolar latch: release at a negative field (−operate point).' }],
    ['sens', 'Sensitivity, linear (mV/mT)', '', 14], ['icc', 'Supply current', 'A', 4e-3], ['od', 'Open-drain output', '', 1, 'b'],
  ],
  asensor: [
    ['x', 'Measured value', '', 25, 'M', { min: -40, max: 150, note: 'Unit per variant: °C (temperature), kPa (pressure), %RH (humidity), lx (light), g (accelerometer).' }], ['sens', 'Sensitivity (V per unit)', 'V', 0.01], ['offset', 'Output at zero', 'V', 0],
    ['ratiometric', 'Ratiometric to the supply', '', 0, 'b'], ['vcc_ref', 'Supply the sensitivity is given at', 'V', 5], ['rout', 'Output resistance', 'Ω', 100], ['icc', 'Supply current', 'A', 60e-6], ['tau', 'Response time', 's', 0],
  ],
  bridge_sensor: [['x', 'Load (fraction of full scale)', '', 0, 'M', { min: -1, max: 1 }], ['sens', 'Full-scale output (mV/V)', '', 2], ['r_bridge', 'Bridge resistance', 'Ω', 350], ['zero', 'Zero offset (mV/V)', '', 0]],
  gas: [['ppm', 'Gas concentration (ppm)', '', 100, 'M', { min: 10, max: 10000 }], ['r_h', 'Heater resistance', 'Ω', 33], ['r0', 'Sensor resistance at ppm0', 'Ω', 'auto', '', auto('Default from the variant’s datasheet curve: MQ-2 10 kΩ, MQ-135 76.6 kΩ, MQ-7 10 kΩ.')], ['ppm0', 'Reference concentration (ppm)', '', 'auto', '', auto('Default from the variant: MQ-2 574 (LPG), MQ-135 117 (CO2), MQ-7 99 (CO).')], ['k', 'Log slope', '', 'auto', '', auto('Default from the variant: MQ-2 0.45, MQ-135 0.361, MQ-7 0.659 (Rs = r0 · (ppm / ppm0)^−k).')], ['tau_heat', 'Heater warm-up time', 's', 30]],
  mic: [
    ['spl', 'Sound level, test tone (dB SPL)', '', 94, 'M', { min: 30, max: 130 }], ['tone_f', 'Tone frequency', 'Hz', 1e3], ['sens', 'Sensitivity (dBV/Pa)', '', -42], ['sens_dbfs', 'Sensitivity, PDM (dBFS)', '', -26],
    ['i_d', 'Drain current (electret)', 'A', 0.5e-3], ['vbias', 'Output bias (MEMS analog)', 'V', 0.9],
  ],
  touch: [['touch', 'Touched', '', 0, 'bM', { note: 'Click the sensor on the canvas to touch it.' }], ['t_resp', 'Response time', 's', 60e-3]],
  pir: [['motion', 'Motion', '', 0, 'bM', { note: 'Click the sensor on the canvas to trigger it.' }], ['t_hold', 'Output hold time', 's', 2], ['t_resp', 'Response time', 's', 60e-3], ['icc', 'Supply current', 'A', 65e-6]],
  ultrasonic: [['dist', 'Distance to the target', 'm', 0.5, 'M', { min: 0.02, max: 4 }], ['icc', 'Supply current', 'A', 2e-3], ['t_resp', 'Response time', 's', 60e-3]],
  gate: [['family', 'Logic family', '', 'hc', 'M', { options: FAMILIES }], ['vcc', 'Supply (no supply pins)', 'V', 5], ['tpd', 'Propagation delay', 's', 'auto', '', auto('Default: the family value.')], ['schmitt', 'Schmitt-trigger inputs', '', 0, 'b'], ['od', 'Open-drain outputs', '', 0, 'b'], ['rout', 'Output resistance', 'Ω', 'auto', '', auto('Default: the family value. Set, it is the resistance of both output levels.')], ['icc', 'Supply current', 'A', 'auto', '', auto('Default: the family value.')]],
  logic: [['family', 'Logic family', '', 'hc', 'M', { options: FAMILIES }], ['tpd', 'Propagation delay', 's', 'auto', '', auto('Default: the family value.')], ['schmitt', 'Schmitt-trigger inputs', '', 0, 'b'], ['od', 'Open-drain outputs', '', 0, 'b'], ['gain', 'Mid-supply gain (unbuffered)', 'V/V', 20, '', { note: 'The unbuffered inverter (variant u04) is one high-gain stage: its small-signal gain at half the supply.' }], ['rout', 'Output resistance', 'Ω', 'auto', '', auto('Default: the family value (300 Ω for the unbuffered inverter). Set, it is the resistance of both output levels.')], ['icc', 'Supply current', 'A', 'auto', '', auto('Default: the family value (20 µA for the unbuffered inverter).')]],
  lvlshift: [['tpd', 'Propagation delay', 's', 5e-9, 'M'], ['r_pu', 'Internal pull-ups (auto-direction)', 'Ω', 10e3]],
  rs485: [['vod', 'Differential output (54 Ω)', 'V', 2, 'M'], ['vth', 'Receiver threshold', 'V', 0.2], ['tpd', 'Propagation delay', 's', 50e-9], ['rout', 'Driver output resistance', 'Ω', 25], ['rin', 'Receiver input resistance', 'Ω', 12e3], ['failsafe', 'Fail-safe receiver', '', 0, 'b']],
  can: [['v_dom', 'Dominant differential voltage', 'V', 2, 'M'], ['vth', 'Receiver threshold', 'V', 0.7], ['tpd', 'Propagation delay', 's', 100e-9], ['rin', 'Bus input resistance', 'Ω', 25e3]],
  rs232: [['vth', 'Receiver threshold', 'V', 1.3, 'M'], ['v_pump', 'Charge-pump voltage', 'V', 'auto', '', auto('Default 2 × VCC − 1.')], ['rout_pump', 'Charge-pump output resistance', 'Ω', 200], ['rin', 'Receiver input resistance', 'Ω', 5e3]],
  isolator: [['tpd', 'Propagation delay', 's', 10e-9, 'M'], ['icc', 'Supply current (per side)', 'A', 1.5e-3]],
  chip: [
    ['idd', 'Supply current', 'A', 1e-3, 'M'],
    ['pinout', 'Pins', '', '1:l 2:l 3:r 4:r', '', { text: true, note: 'Pins as name:side, side l, r, t or b: VCC:t GND:b IN:l OUT:r.' }],
    ['title', 'Title on the symbol', '', 'IC', '', { text: true }],
    ['baud', 'Baud rate', '', 115200, '', { min: 300, max: 3e6, note: '8N1, the same on both sides: 9600, 115200, …' }],
    ['send', 'Text to send on TXD', '', '', '', { text: true, note: 'Sent at start and whenever changed. Escapes: \\n \\r \\t \\xNN. RXD and Console input go to the Console.' }],
    ['send_at', 'Send start time', 's', 1e-3],
    ['eol', 'Console line ending', '', 'lf', '', { options: ['lf', 'cr', 'crlf', 'none'], note: 'Added to text typed in the Console input.' }],
    ['dtr', 'DTR asserted (pin low)', '', 0, 'b', { note: 'As a terminal opening the port: through 100 nF it resets an Arduino.' }], ['rts', 'RTS asserted (pin low)', '', 0, 'b'],
    ['flow', 'Hardware flow control (wait for CTS low)', '', 0, 'b'],
    ['addr', 'I2C address (7 bit)', '', 72, '', { min: 0, max: 127, note: '72 = 0x48. It ACKs this address and NACKs every other. ADDR high answers at address + 1.' }],
    ['value', 'Live reading', '', 0, '', { note: 'Drag it while running. Read from the reading register.' }],
    ['regs', 'Initial register values', '', '', '', { text: true, note: 'register=value pairs: 0x00=0x12 0x01=0x34. Others start at 0.' }],
    ['cpol', 'Clock idles high (CPOL)', '', 0, 'b', { note: 'Mode 0. First byte after CS: bit 7 = 1 reads, 0 writes, bits 6–0 the register.' }],
    ['cpha', 'Sample on the second edge (CPHA)', '', 0, 'b'],
    ['ro', 'Read-only registers', '', '', '', { text: true, note: 'Numbers or ranges: 0x00 0x10-0x13. Writes to them are acknowledged and ignored.' }],
    ['value_reg', 'Register of the reading', '', 'auto', '', { unset: 'none', note: 'First of the reading’s registers (read-only). Empty: no reading.' }],
    ['value_bytes', 'Reading width (bytes)', '', 2, '', { min: 1, max: 2 }],
    ['scale', 'Counts per unit of the reading', '', 1, '', { note: 'TMP102: 16 counts per °C (0.0625 °C, 12 bits left-justified).' }],
    ['int_above', 'INT low at a reading of', '', 'auto', '', { unset: 'never', note: 'INT is open drain (needs a pull-up), low while the reading is at or above this.' }],
    ['size', 'Number of registers', '', 'auto', '', { unset: '256 (I2C) / 128 (SPI)', min: 1, max: 256, note: 'The register pointer wraps here.' }],
  ],
  mcu: [['idd', 'Supply current', 'A', 10e-3, 'M'], ['pinout', 'Pins (without a program)', '', 'VDD:t GND:b PA0:l PA1:l PB0:r PB1:r', '', { text: true, note: 'Pins as name:side, side l, r, t or b: VCC:t GND:b. An MCU program sets its own pins.' }], ['title', 'Title on the symbol', '', 'MCU', '', { text: true }], ['rout', 'Pin output resistance', 'Ω', 25], ['r_pull', 'Internal pull-up / pull-down', 'Ω', 40e3], ['vbor', 'Brown-out threshold', 'V', 1.8], ['tr', 'Pin edge time', 's', 10e-9]],
  digipot: [['code', 'Wiper code', '', 50, 'M', { min: 0, max: 255 }], ['r', 'End-to-end resistance', 'Ω', 10e3], ['steps', 'Steps', '', 100, '', { min: 2, max: 1024 }], ['r_w', 'Wiper resistance', 'Ω', 75], ['addr', 'I2C address (i2c)', '', 47, '', { min: 0, max: 127, note: '47 = 0x2F.' }]],
  antenna: [['r_rad', 'Radiation resistance', 'Ω', 50, 'M'], ['f0', 'Resonant frequency', 'Hz', 2.45e9], ['x', 'Reactance at f0', 'Ω', 0]],
  saw: [['f0', 'Centre frequency', 'Hz', 433.92e6, 'M'], ['bw', 'Bandwidth', 'Hz', 1e6], ['il_db', 'Insertion loss', 'dB', 2.5], ['z0', 'Port impedance', 'Ω', 50]],
  balun: [['ratio', 'Turns ratio', '', 'auto', '', auto('Default: from the variant (1:1, 1:2, 1:4).')], ['lp', 'Primary inductance', 'H', 200e-9], ['k', 'Coupling', '', 0.9999]],
  rfamp: [['gain_db', 'Gain', 'dB', 15, 'M'], ['f3db', '−3 dB bandwidth', 'Hz', 3e9], ['p1db', 'Output P1dB', 'dBm', 15], ['icc', 'Supply current', 'A', 30e-3], ['vcc_min', 'Minimum supply', 'V', 2.7], ['z_in', 'Input impedance', 'Ω', 50], ['z_out', 'Output impedance', 'Ω', 50]],
  attenuator: [['atten_db', 'Attenuation', 'dB', 10, 'M'], ['z0', 'Impedance', 'Ω', 50]],
  conn: [['n', 'Pins (per row on 2×N)', '', 4, 'M', { min: 1, max: 40 }], ['title', 'Title on the symbol', '', '', '', { text: true }]],
};

/** Fields that only some variants read: key -> variants ("!a b" = every variant but a, b). A part with no variant is
 *  its type's default variant (DEFAULT_VARIANT). */
const ONLY: Record<string, Record<string, string>> = {
  ssr: { vtm: 'ac', ih: 'ac', vzc: 'ac' },
  logic: { gain: 'u04' },
  sw: { positions: 'rotary', b_field: 'reed', b_close: 'reed', t_break: 'spdt toggle slide dpdt rotary micro' },
  encoder: { push: '5pin' },
  opto: {
    blocked: 'slot', reflect: 'reflective', ift: 'triac triac_zc', ih: 'triac triac_zc', vtm: 'triac triac_zc', vinh: 'triac_zc', if_th: 'logic', tp: 'logic',
    ctr: '!triac triac_zc logic', if_test: '!triac triac_zc logic', bf: '!triac triac_zc logic', tr: '!triac triac_zc logic', iceo: '!triac triac_zc logic', bvceo: '!triac triac_zc logic', ctr_exp: '!triac triac_zc logic',
  },
  ntc: { pmax: 'icl' },
  ptc: { t_c: 'switching', slope: 'switching', r_max_ratio: 'switching', alpha: 'linear', beta2: 'linear' },
  diac: { dv: 'diac' },
  lamp: { v_rated: 'lamp', p_rated: 'lamp', tau: 'lamp', v_strike: 'neon', v_maint: 'neon', i_rated: 'neon' },
  dcmotor: { gear: 'gear' },
  xtal: { ccase: '4pin' },
  resonator: { cl_int: '3pin' },
  xo: { vpp: 'tcxo', pull: 'vcxo' },
  xfmr_multi: { ratio: '!current', ratio2: 'dual', ratio_aux: 'flyback', n: 'current' },
  loadsw: { k_ilim: 'efuse', t_flt: 'efuse', ilim: 'efuse' },
  inamp: { rf: 'rg', gain: 'fixed diff' },
  audioamp: { gain: '!lm386', eff: 'btl' },
  ldo: { vset: '!adj3 adj5', vref: 'adj3 adj5', iadj: 'adj3', gm: 'adj5', ven_on: 'en5 en_pg adj5', ren: 'en5 en_pg adj5', fu: '!adj3 adj5', rol: '!adj3 adj5', fp2: '!adj3 adj5' },
  buckic: { ron_ls: 'sync', deadtime: 'sync', ripple: 'module', ilim_neg: 'module' },
  display: { vf_bl: 'hd44780', addr: 'oled_i2c', r_pull: 'oled_i2c', t_refresh: 'epaper' },
  hall: { sens: 'linear', bop: '!linear', brp: '!linear', od: '!linear' },
  mic: { sens: '!mems_pdm', sens_dbfs: 'mems_pdm', i_d: 'electret', vbias: 'mems_analog' },
  mcu: { pinout: 'generic', title: 'generic' },
  digipot: { addr: 'i2c' },
  conn: { n: '1xN 2xN' },
  chip: {
    pinout: 'generic', title: 'generic',
    baud: 'usb_uart', send: 'usb_uart', send_at: 'usb_uart', eol: 'usb_uart', dtr: 'usb_uart', rts: 'usb_uart', flow: 'usb_uart',
    addr: 'i2c_dev', cpol: 'spi_dev', cpha: 'spi_dev', regs: 'i2c_dev spi_dev', ro: 'i2c_dev spi_dev', value: 'i2c_dev spi_dev', value_reg: 'i2c_dev spi_dev',
    value_bytes: 'i2c_dev spi_dev', scale: 'i2c_dev spi_dev', int_above: 'i2c_dev spi_dev', size: 'i2c_dev spi_dev',
  },
};
const DEFAULT_VARIANT: Record<string, string> = {
  chip: 'generic', mcu: 'generic',
  relay: 'spdt', relay_latch: 'single_coil', ssr: 'dc', sw: 'spst', encoder: '3pin', opto: 'transistor', ntc: 'sensor', ptc: 'switching', diac: 'diac', lamp: 'lamp', dcmotor: 'brushed',
  xtal: '2pin', resonator: '3pin', xo: 'xo', xfmr_multi: 'ct', loadsw: 'loadsw', inamp: 'rg', audioamp: 'btl', ldo: 'fixed3', buckic: 'async', display: 'hd44780', hall: 'switch', mic: 'electret', digipot: 'updown', conn: '1xN',
};
/** Basic tier, in order: the inspector shows the first four fields that apply to the part (variant-only fields are
 *  listed where they should appear); the rest follow in table order under "All parameters". */
const FIRST: Record<string, string[]> = {
  relay: ['vcoil', 'rcoil', 'ron', 't_op'], relay_latch: ['vcoil', 'rcoil', 'state', 'pulse_min'], ssr: ['if_on', 'ron', 'vtm', 'ih', 'imax'],
  sw: ['state', 'positions', 'b_field', 'b_close', 'ron', 'bounce'], encoder: ['pos', 'rpm', 'ppr', 'push'], amux: ['ron', 'family', 'tsw'],
  opto: ['blocked', 'reflect', 'ift', 'vinh', 'ih', 'if_th', 'tp', 'ctr', 'vf', 'if_test'],
  pptc: ['ihold', 'itrip', 't_amb'], ntc: ['t_amb', 'r25', 'beta', 'pmax'], ptc: ['t_amb', 'r25', 't_c', 'alpha'], rtd: ['t_amb', 'r0'], tcouple: ['t_hot', 't_cold'],
  ldr: ['lux', 'r10', 'gamma', 'link'], ferrite: ['z100', 'dcr', 'irated'], mov: ['v1ma', 'e_max'], diac: ['vbo', 'dv', 'ih'], crd: ['ip', 'vk'], strain: ['strain', 'r0', 'gf'],
  photodiode: ['lux', 's_lux', 'link'], lamp: ['v_rated', 'p_rated', 'v_strike', 'v_maint', 'i_rated'], dcmotor: ['t_load', 'v_rated', 'rpm_noload', 'gear', 'i_stall'],
  solenoid: ['v_rated', 'r', 'stroke'], buzzer: ['f0', 'v_rated', 'i_rated'], speaker: ['z', 'fs', 'p_rated'], solar: ['g', 'isc', 'voc', 'cells'], peltier: ['r', 'seebeck'],
  xtal: ['freq', 'cl', 'esr'], resonator: ['freq', 'cl_int', 'rm'], xo: ['freq', 'vpp', 'pull', 'ppm'], stepper: ['t_load', 'steps', 'r_phase', 'i_rated'], servo: ['range', 'speed', 'pw_min', 'pw_max'],
  bldc: ['t_load', 'kv', 'r_phase', 'poles'], pot_dual: ['pos', 'r'], rnet: ['r'], cmc: ['l', 'dcr', 'k'], cap3: ['c'],
  xfmr_multi: ['ratio', 'n', 'ratio2', 'ratio_aux', 'lp', 'k'], jumper: ['state'], bridge: ['vf', 'irated'], diode2: ['kind', 'bv'], esd: ['vrwm', 'cj'],
  scr: ['igt', 'ih', 'vdrm'], triac: ['igt', 'ih', 'vdrm'], gdt: ['v_spark', 'v_arc'], darr: ['vce_sat', 'imax'], loadsw: ['ron', 't_rise', 'von', 'k_ilim', 'ilim'], hbridge2: ['ron', 'ilim'],
  stepdrv: ['ilim', 'rsense', 'ron'], inamp: ['rf', 'gain', 'gbw', 'slew'], csa: ['gain', 'bw', 'vos'], isense_hall: ['sens', 'bw'], mult: ['scale', 'bw'], ota: ['rout'],
  audioamp: ['gain', 'iq', 'eff', 'rail'], ldo: ['vset', 'vref', 'vdo', 'ilim'], buckic: ['vref', 'fsw', 'ilim'], boostic: ['vref', 'fsw', 'ilim'],
  charger: ['vfloat', 'k_prog', 'i_term'], batprot: ['v_oc', 'v_od', 'v_ocp'], psu_module: ['vout', 'pout', 'eff'], offline: ['ilim', 'vfb'],
  led_rgb: ['vf_r', 'vf_g', 'vf_b'], led_bar: ['color', 'vf'], seg7: ['color', 'vf'], seg7x4: ['color', 'vf'], ledmatrix: ['color', 'vf'], ws2812: ['i_led'],
  phototr: ['lux', 's_lux', 'link'], irrx: ['carrier', 'f0', 'link'], display: ['idd', 'vf_bl', 'addr', 't_refresh'], hall: ['b', 'sens', 'bop', 'brp'],
  asensor: ['x', 'sens', 'offset'], bridge_sensor: ['x', 'sens', 'r_bridge'], gas: ['ppm', 'r0'], mic: ['spl', 'tone_f', 'sens', 'sens_dbfs'],
  touch: ['touch'], pir: ['motion', 't_hold'], ultrasonic: ['dist'], gate: ['family', 'vcc', 'schmitt'], logic: ['family', 'tpd'], lvlshift: ['tpd'], rs485: ['vod', 'vth'], can: ['v_dom', 'vth'],
  rs232: ['vth'], isolator: ['tpd'], chip: ['pinout', 'title', 'baud', 'send', 'dtr', 'addr', 'value', 'regs', 'cpol', 'cpha', 'idd'], mcu: ['pinout', 'title', 'idd', 'rout', 'vbor'], digipot: ['code', 'r', 'steps'], antenna: ['r_rad', 'f0'], saw: ['f0', 'bw', 'il_db'], balun: ['ratio'],
  rfamp: ['gain_db', 'f3db', 'p1db'], attenuator: ['atten_db'], conn: ['n'],
};

type VPart = { variant?: string };
function onlyWhen(type: string, spec: string) {
  const not = spec.startsWith('!'), list = (not ? spec.slice(1) : spec).split(' ');
  return (part: VPart) => list.includes(part.variant ?? DEFAULT_VARIANT[type] ?? '') !== not;
}
/** a gate with supply pins (`_p`) takes its supply from them, not from vcc */
const gateVcc = (part: VPart) => !(part.variant ?? '').endsWith('_p');

export const EXT_PARAMS: Record<string, ParamDef[]> = {};
for (const [type, rows] of Object.entries(T)) {
  const first = FIRST[type] ?? [];
  const rank = (k: string) => { const i = first.indexOf(k); return i < 0 ? first.length : i; };
  const sorted = rows.map((r, i) => [r, i] as const).sort((a, b) => rank(a[0][0]) - rank(b[0][0]) || a[1] - b[1]).map(([r]) => r);
  EXT_PARAMS[type] = sorted.map(([key, label, unit, def, flags = '', extra = {}]) => ({
    key, label, def, ...(unit ? { unit } : {}),
    ...(flags.includes('M') ? { main: true } : {}),
    ...(flags.includes('b') ? { options: ['0', '1'] } : {}),
    ...(typeof def === 'string' && !extra.options ? { text: true } : {}),
    ...(ONLY[type]?.[key] ? { when: onlyWhen(type, ONLY[type][key]) } : type === 'gate' && key === 'vcc' ? { when: gateVcc } : {}),
    ...extra,
  }));
}
