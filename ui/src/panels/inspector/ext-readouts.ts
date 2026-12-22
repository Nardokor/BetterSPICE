// Names and units for the engine's extra readouts (Frame.extra[part]: a relay's armature, a motor's speed, a
// thermistor's temperature), shown in the inspector's Live values. Keys come from the ext models' `readouts`
// (crates/bs-engine/src/devices/ext/**). A key without an entry keeps its raw name.

/** `pct`: a fraction 0-1 shown in % (a duty cycle: "42.5 %") */
type R = { label: string; unit?: string; pct?: boolean };

// The unit of each key follows the engine's table (crates/bs-engine/src/readouts.rs `unit`, the unit of the `@ID[key]`
// signal in a Simulate result); ui/tests/readout-units.test.mjs compares the two. A key without a unit is a pure number
// (a state 0 / 1, a fraction 0 to 1, a count).
const GENERIC: Record<string, R> = {
  state: { label: 'State' }, on: { label: 'On (1) / off (0)' }, a: { label: 'Armature position (0–1)' }, i_coil: { label: 'Coil current', unit: 'A' },
  rpm: { label: 'Speed', unit: 'rpm' }, torque: { label: 'Torque', unit: 'N·m' }, p_mech: { label: 'Mechanical power', unit: 'W' }, eff: { label: 'Efficiency (0–1)' },
  back_emf: { label: 'Back-EMF', unit: 'V' },
  angle: { label: 'Angle', unit: '°' }, target: { label: 'Target angle', unit: '°' }, step: { label: 'Step' }, pos: { label: 'Detent position' }, x: { label: 'Plunger travel', unit: 'mm' },
  force: { label: 'Force', unit: 'N' }, speed: { label: 'Speed', unit: 'm/s' },
  tj: { label: 'Junction temperature', unit: '°C' }, T: { label: 'Body temperature', unit: '°C' }, temp: { label: 'Temperature', unit: '°C' }, dT: { label: 'Temperature rise', unit: 'K' }, r: { label: 'Resistance', unit: 'Ω' },
  tripped: { label: 'Tripped' }, blown: { label: 'Blown' }, w: { label: 'Melting I²t used (0–1)' }, i2t_arc: { label: 'Arc I²t', unit: 'A²s' },
  lux: { label: 'Illuminance', unit: 'lx' }, i_ph: { label: 'Photocurrent', unit: 'A' }, ic: { label: 'Collector current', unit: 'A' }, if: { label: 'LED current', unit: 'A' },
  i: { label: 'Current (model)', unit: 'A' }, v: { label: 'Voltage (model)', unit: 'V' }, p: { label: 'Power (model)', unit: 'W' }, energy: { label: 'Energy', unit: 'J' },
  vout: { label: 'Output voltage', unit: 'V' }, duty: { label: 'Duty cycle', pct: true }, i_chg: { label: 'Charge current', unit: 'A' }, i_sw: { label: 'Switch current', unit: 'A' },
  idd: { label: 'Supply current (model)', unit: 'A' }, icc: { label: 'Supply current (model)', unit: 'A' }, vdd: { label: 'Supply voltage', unit: 'V' },
  soc: { label: 'State of charge (0–1)' }, load: { label: 'Load (× rated)' }, i_cm: { label: 'Common-mode current', unit: 'A' }, i_dm: { label: 'Differential current', unit: 'A' },
  f_osc: { label: 'Oscillation frequency', unit: 'Hz' }, f: { label: 'Frequency', unit: 'Hz' }, p_drive: { label: 'Drive level', unit: 'W' },
  spl: { label: 'Loudness (0–1)' }, backlight: { label: 'Backlight (0–1)' }, contrast: { label: 'Contrast (0–1)' }, busy: { label: 'Busy' }, cursor: { label: 'Cursor address' },
  lit: { label: 'Pixels lit (0–1)' }, bytes: { label: 'Bytes received' }, pixels: { label: 'Pixels written' }, black: { label: 'Black (0–1)' }, refreshes: { label: 'Refreshes' }, sleep: { label: 'Asleep' },
  run: { label: 'Running' }, out: { label: 'Output' }, carrier: { label: 'Carrier received' }, emf: { label: 'Thermo-EMF', unit: 'V' }, in_reg: { label: 'In regulation' },
  fault: { label: 'Fault' }, od: { label: 'OD (discharge FET)' }, oc: { label: 'OC (charge FET)' }, vab: { label: 'Bus A − B', unit: 'V' }, vdiff: { label: 'CANH − CANL', unit: 'V' },
  dominant: { label: 'Dominant' }, ro: { label: 'Receiver output' }, density: { label: 'PDM ones density' }, warm: { label: 'Warmed up (0–1)' }, rs: { label: 'Sensor resistance', unit: 'Ω' },
  i_out: { label: 'Output current', unit: 'A' }, i_abc: { label: 'Bias current (IABC)', unit: 'A' }, code: { label: 'Wiper code' }, glow: { label: 'Glowing' },
  i_load: { label: 'Load current', unit: 'A' }, uvlo_ok: { label: 'Above UVLO' }, ok: { label: 'OK' }, vref: { label: 'Reference', unit: 'V' }, comp: { label: 'COMP voltage', unit: 'V' },
  cs_th: { label: 'Current-sense threshold', unit: 'V' },
  cycles: { label: 'Switching cycles' }, phase: { label: 'Charge phase' }, in: { label: 'Input bits' }, dir_or_oe: { label: 'DIR / OE' },
  i_sense: { label: 'Sensed current (s+ to s−)', unit: 'A' }, rx_bytes: { label: 'Bytes received on RXD' }, tx_bytes: { label: 'Bytes sent on TXD' }, tx_queued: { label: 'Bytes waiting to be sent' },
  p_loss: { label: 'Total loss', unit: 'W' }, p_cond: { label: 'Conduction loss', unit: 'W' }, p_sw: { label: 'Switching loss', unit: 'W' },
  e_on: { label: 'Turn-on energy', unit: 'J' }, e_off: { label: 'Turn-off energy', unit: 'J' }, e_rr: { label: 'Recovery energy', unit: 'J' },
  e_cond: { label: 'Conduction energy, total', unit: 'J' }, e_sw: { label: 'Switching energy, total', unit: 'J' },
  hours: { label: 'Hours', unit: 'h' }, minutes: { label: 'Minutes', unit: 'min' }, seconds: { label: 'Seconds', unit: 's' },
};

/** keys whose meaning depends on the type */
const BY_TYPE: Record<string, Record<string, R>> = {
  hall: { b: { label: 'Magnetic field', unit: 'mT' }, state: { label: 'Output active' } },
  solar: { g: { label: 'Irradiance', unit: 'W/m²' }, p: { label: 'Power delivered', unit: 'W' } },
  display: { r: { label: 'Mean red (0–255)' }, g: { label: 'Mean green (0–255)' }, b: { label: 'Mean blue (0–255)' } },
  ws2812: { r: { label: 'Red (0–255)' }, g: { label: 'Green (0–255)' }, b: { label: 'Blue (0–255)' } },
  led_rgbw: { r: { label: 'Red (0–255)' }, g: { label: 'Green (0–255)' }, b: { label: 'Blue (0–255)' } },
  lamp: { p: { label: 'Lamp power', unit: 'W' }, T: { label: 'Filament temperature', unit: 'K' } },
  buzzer: { p: { label: 'Drive power', unit: 'W' }, f: { label: 'Tone frequency', unit: 'Hz' } }, speaker: { p: { label: 'Drive power', unit: 'W' } },
  relay: { state: { label: 'Operated' } }, relay_latch: { state: { label: 'Set' } }, ssr: { state: { label: 'Output on' } },
  charger: { state: { label: 'State (0 off, 1 charging, 2 done)' } },
  scr: { state: { label: 'Conducting' } }, triac: { state: { label: 'Conducting' } }, diac: { state: { label: 'Conducting' } }, gdt: { state: { label: 'State (0 off, 1 glow, 2 arc)' } },
  solenoid: { state: { label: 'Pulled in' } }, sw: { state: { label: 'Position' } }, jumper: { state: { label: 'Closed' } },
  stepper: { step: { label: 'Step (motor full steps)' } },
  chip: { ptr: { label: 'Register pointer' } },
  xfmr_wdg: { Im: { label: 'Magnetising current (winding 1)', unit: 'A' }, Vm: { label: 'Volts across winding 1 (ideal part)', unit: 'V' }, Flux: { label: 'Core flux', unit: 'Wb' }, B: { label: 'Core flux density', unit: 'T' }, Lm: { label: 'Incremental magnetising inductance', unit: 'H' }, Satur: { label: 'Saturation (0 none, 1 fully)' }, Pcore: { label: 'Core loss', unit: 'W' } },
};

/** The unit of readout `key` of a part of type `type`, as the engine gives its `@ID[key]` signal ("" for a pure number). */
export function readoutUnit(type: string, key: string): string {
  return readoutLabel(type, key)?.unit ?? '';
}

/** A quantity probe's automatic name: the readout key, then the part ("rpm M1", "angle M1", "T TH1"), as "V OUT" and
 *  "I R1" name the others. */
export function qtyProbeLabel(part: string, key: string): string {
  return `${key} ${part}`;
}

/** The physical quantities each electromechanical and thermal type reports (docs/DEVICES_EXT.md), in the engine's
 *  order: what the part menu offers to probe before the live view has run. Any other type offers what its live frame
 *  lists. */
export const PHYSICAL: Record<string, string[]> = {
  dcmotor: ['rpm', 'torque', 'p_mech', 'eff', 'angle', 'back_emf'],
  stepper: ['angle', 'rpm', 'step', 'torque'],
  bldc: ['rpm', 'torque', 'angle'],
  servo: ['angle', 'target'],
  solenoid: ['x', 'state', 'force', 'speed'],
  relay: ['state', 'a', 'i_coil'],
  relay_latch: ['state', 'a'],
  encoder: ['pos', 'angle'],
  buzzer: ['spl', 'f'],
  speaker: ['p', 'spl'],
  ntc: ['T', 'r'], ptc: ['T', 'r'], rtd: ['T', 'r'], pptc: ['T', 'r', 'tripped'],
  fuse: ['w', 'blown'], tcouple: ['emf'], lamp: ['T', 'p'],
};

export function readoutLabel(type: string, key: string): R | undefined {
  // chip i2c_dev / spi_dev register contents: reg_1f -> "Register 0x1F"
  const m = /^reg_([0-9a-f]{2})$/.exec(key);
  if (m) return { label: `Register 0x${m[1].toUpperCase()}` };
  // a PWM output's duty and period (pwmgen out_duty, ctrl out0_duty, an MCU pin PB1_duty, a gate driver's out_duty): in %
  // and seconds, named by the pin (V1: the duty next to the period on everything PWM)
  const d = /^(.+)_(duty|period)$/.exec(key);
  if (d && !(BY_TYPE[type]?.[key] ?? GENERIC[key])) return d[2] === 'duty' ? { label: `Duty cycle ${d[1]}`, pct: true } : { label: `Period ${d[1]}`, unit: 's' };
  return BY_TYPE[type]?.[key] ?? GENERIC[key];
}
