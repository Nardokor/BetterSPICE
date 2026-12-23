# Extended device models: class, validation and known approximations

This covers every type implemented in `crates/bs-engine/src/devices/ext` (the DEVICES_EXT.md set). It is written for verification. For each type it gives:

- **class**: exact (ngspice-equivalent R/L/C/diode networks), behavioural, averaged, or placeholder;
- the test file whose hand calculations it already passes;
- what to measure against a reference, and the approximations that will show up as deviations.

All ext devices obey KCL at their pins (`tests/ext_kcl.rs`, live). Every editor type and variant loads and solves a DC operating point (`tests/ext_pins.rs`). Readouts are listed per type in the source (`fn readouts`).

## Switching and electromechanical

| type | class | tests | compare against | approximations |
|---|---|---|---|---|
| relay | behavioural, exact coil R+L(a) | ext_relay | coil i(t) vs RL step, and the datasheet definitions of operate time (rated voltage applied until NO has closed, or NC opened for form B) and release time (coil disconnected until NC has closed, or NO opened for form A), Omron, Panasonic, TE: NO makes t_op after a rated-voltage step, NC recloses t_rel after the coil is disconnected, for every variant | the coil current reaches pick after t_rise = L/R ln(vcoil/(vcoil − vpick)), then the armature moves linearly for t_op − t_rise (at least 0.1 t_op) up and t_rel down. NC opens at a = 0.4, NO makes at a = 1, NO breaks at a = 0.95, NC makes at a = 0 (DEVICES_EXT 0.3, A1). Another drive voltage, a hot coil or a coil kept shorted on release (diode, source at 0 V) moves the contact times through the coil current, as on a real relay. Contacts are log-linear over 1 µs |
| relay_latch | behavioural | ext_relay | set and reset time (rated voltage on the coil until NO, or NC, has closed) = t_op, and the pulse_min margin warning | the armature travels for t_op − t_rise both ways. The magnet completes the travel at the drive rate |
| sw, encoder, jumper | behavioural contacts | ext_switch, ext_mech, ext_board | — | bounce pattern is fixed (10–25 %, 45–55 %, 75–80 % of the window) |
| ssr | behavioural (LED exact) | ext_ssr | LED V–I; zero-cross turn-on; turn-off at the current zero | triac on-state is a smooth knee (vtm) + ron |
| opto | exact LED + Ebers–Moll NPN, filtered photocurrent | ext_opto | CTR vs IF, Vce(sat), rise time τ = tr/2.2 | NPN without Early effect or charge storage; triac/logic outputs behavioural |
| amux | behavioural switches, exact caps and clamps | ext_amux | Ron(V, VDD), ton, charge injection | ron(v) uses V(common); one qinj event per change |
| fuse | behavioural I²t with datasheet families (very fast, fast, slow with a second thermal node, breaker), breaking capacity `ibreak`, arcing time `t_arc`, reset by `replaced` (DEVICES_EXT.md A8); `thermostat`: bimetal contact on a first-order contact temperature (t_amb + rth·I²R, tau_th) | ext_thermal, ext_fuse_datasheet | blow time −τ ln(1 − i2t/(i²τ)) and the published time-current limits of each family; thermostat open > t_open, reclose < t_close | heating term is i² (the hot resistance changes R only) |
| pptc, ntc, ptc, rtd | exact R(T) + thermal node | ext_thermal | R(T) tables; self-heating steady state | single-node thermal model |
| tcouple | exact (NIST ITS-90 polynomials, every range of K, J, T, E, N) | ext_thermal | NIST tables | — |
| xtal, resonator | exact BVD | ext_osc | AC series resonance; fs formula | start-up kick 1 µA unless i0 is set; 4-pin case pins leak 1 nS to the crystal pins |
| xo | behavioural square / clipped sine | ext_osc | frequency, edges | no jitter |
| dcmotor, stepper, bldc | exact windings + rotor ODE nodes | ext_motors | no-load speed, stall current, τ_mech, back-EMF | unipolar steppers: half windings uncoupled; BLDC EMF is a smoothed trapezoid |
| solenoid | exact coil with L(x), explicit mechanics | ext_mech | current dip at pull-in, hold/release | inelastic end stops; spring per DEVICES_EXT (negative stiffness) |
| servo | behavioural | ext_mech | angle vs pulse width, slew | P-loop speed profile |
| buzzer, speaker | exact equivalent networks | ext_audio | impedance curves | spl readout is relative |

## Semiconductors, protection, LEDs

| type | class | tests | compare against | approximations |
|---|---|---|---|---|
| bridge, diode2, esd, diode tvs_bi | exact diodes (n, is fitted to vf) + smooth breakdown | ext_prot | V–I curves | breakdown is a softplus clamp with rdyn |
| crd | behavioural | ext_prot | I–V | tanh knee; readouts i, in_reg |
| scr, triac, diac, gdt | behavioural latch (triac core) | ext_prot | trigger, hold, breakover; gdt glow (v_glow below i_glow) and arc | on-state = knee + ron; gdt glow/arc switch is discrete (arc above i_glow, glow again below i_glow / 2) |
| mov | behavioural power law + c | ext_prot | V at 1 mA / 10 mA | — |
| led_rgb, led_bar, seg7, seg7x4, ledmatrix | exact LEDs (n 2, no rs) | ext_leds | VF at IF | no series resistance |
| lamp | exact R(T) tungsten + radiative node; neon behavioural | ext_leds | inrush, steady current | R ∝ T^1.215 |
| photodiode, phototr, ldr, solar | exact diode / NPN + photocurrent; LDR behavioural | ext_sensors | Isc/Voc, light current, R(lux) (LDR: min(r_dark, r10 (lux/10)^-gamma), 0.8.0); `link`: light current vs LED current | `link` (photodiode, phototr): lux += link_gain·I(LED), I from the linked LED's junction model (is, n, rs) at its terminal voltage; ldr / solar have no link |
| hall | behavioural | ext_sensors | thresholds, linear output | — |

## ICs

| type | class | tests | compare against | approximations |
|---|---|---|---|---|
| gate, logic (74xx/4000) | behavioural din/dout on own supply pins; `u04` (74HCU04) continuous single-stage inverter | ext_logic, ext_osc | truth tables, VOH/VOL into loads, tpd; u04: gain 20 at VDD/2, Pierce oscillation | one tpd per chip; no input current except clamps; 123 uses the real RC; u04 has no tpd (rout 300 Ω only) |
| lvlshift, rs485, can, rs232, isolator | behavioural drivers on supply pins | ext_iface | levels into termination (0.8.0: CAN dominant VOD 2.00 V into 60 Ω, ISO 11898-2 1.5 to 3.0 V; RS-485 1.998 V into 54 Ω) | no slew-rate limits beyond tpd / edge time |
| ldo | behavioural (smooth reg/dropout/ilim, 1 mA sink to REF, 1 MΩ internal divider, 100 Ω overvoltage sink above target + 50 mV) | ext_power, ext_ic | line/load regulation, dropout, board topologies (unloaded OUT, series-R input) | no PSRR or noise; step-limited bracketing linearization (FdLim) |
| buckic | averaged current-mode; `ripple` = 1: switching peak current mode at fsw in the transient (op averaged) | ext_power | Vout via divider, soft start, power balance; ripple: SW swing, 1 pulse per period | averaged: no ripple; anti-windup on the duty integrator; high-side body diode; EN 1 MΩ pull-up; BST 1 MΩ to SW |
| boostic | switching peak current mode (PI sets the peak command, slope compensation, 60 ns blanking, dmax, ilim) | ext_power2 | Vout, ripple, peak vs load | PI sampled once per cycle |
| loadsw, charger, batprot, psu_module, offline | behavioural / averaged | ext_power, ext_power2 | turn-on slew, CC/CV, thresholds and delays | psu acdc uses resistive emulation; offline is averaged |
| hbridge2, stepdrv | behavioural switches / averaged current drive; hbridge2 overcurrent trip at `ilim` with a 1.6 ms retry; stepdrv `ripple` = 1: fixed-off-time chopper (slow decay) | ext_power2, models_a | truth table, phase currents, chopper saw-tooth, OCP retry | averaged stepdrv: 0.1 mS Norton output, hyperbolic body-diode knee, common-mode reference |
| darr | exact Darlington pairs (Ebers–Moll) + resistors + collector resistance (from vce_sat) + clamp, lumped input / stored-charge / Miller capacitances | ext_analog, models_a | Vce(sat) at 200 mA, input current, t_on / t_off | bf 150, no Early effect; switching times from fixed capacitances (t_on 0.12 µs, t_off 0.85 µs at 100 mA) |
| timer556 | two core timer555 | ext_analog | astable frequency | as core 555 |
| inamp, isense_hall, mult, audioamp, asensor, csa, ota, rfamp | behavioural amplifiers (target → pole → output stage on supply pins) | ext_analog, ext_ic, ext_modules, models_a, ext_models_b, fx2_inamp_newton | gain, rails, bandwidth; inamp CMRR and slew; audioamp SD; ota output swing | single pole (inamp: slew-limited at `slew`, input-referred vos + vcm / CMRR; `fixed` and `diff` add vos as rg does, 0.8.0); ota: rout scales as 1 / Iabc and returns to mid-supply (0.8.0); the target row takes its exact Jacobian where the forward difference misses it, so Newton converges on the circuit's own step equations at the rails (0.8.0); lm386 gain from the real gain-pin network |
| digipot | exact resistors, behavioural interface (up/down, SPI command, bit-level I2C target with ACK and read-back) | ext_analog, models_a | wiper ratio, step decode, I2C write / ACK | one register (wiper 0); no EEPROM / TCON commands |
| chip | placeholder | ext_ic | supply current (readouts idd, vdd) | no function |
| display | behavioural controllers (models_b_display.rs): HD44780 bus decoder (8 / 4-bit, instruction set and busy times, busy / data reads, DDRAM and shift), SSD1306 over I2C (ACK, control bytes) or SPI, ILI9341 SPI frame buffer, e-paper BUSY / refresh; exact backlight LED | ext_models_b, ext_analog | text shown after an init sequence, writes lost while busy, I2C ACK, lit fraction and supply current, BUSY timing | no CGRAM glyphs, no reads on the SPI / I2C variants, the TFT's 18-bit colour mode is not decoded |
| mcu | without a program: GPIO block (models_b.rs: `gpio` modes, brown-out, NRST); with code + pinmap: ctrl engine on mapped pins, GPIO block on the rest | ext_mcu, ext_models_b | output levels into loads, PWM average, reset / brown-out release | ctrl outputs return current through GND, not VDD; no peripherals beyond pin modes |
| ws2812 | behavioural protocol | ext_power | decoded colour, supply current | DOUT repeats DIN (no reshaping) |
| pir, ultrasonic, touch, irrx, mic | behavioural modules; mic `mems_pdm`: first-order sigma-delta on the clock edges, LR channel, tri-state DATA; irrx (models_b.rs): carrier detector on the live `carrier` switch, the `code` replay or a linked IR LED (keying within 10 % of f0) | ext_modules, ext_models_b | timing; PDM density vs tone; electret output into 2.2 k = sensitivity | irrx has no AGC or sensitivity curve: any keying within the band above i_th counts |
| antenna, attenuator, balun, saw, cap3, cmc, ferrite, xfmr_multi, pot_dual, rnet, strain, bridge_sensor, supercap, battery chemistries | exact networks (battery: OCV table + R1C1) | ext_modules, ext_board, ext_analog | S21 / impedance / OCV | battery OCV tables are typical curves |
| peltier, gas | behavioural thermal | ext_modules | dT, Rs(ppm) | single thermal node, fixed cth |
| conn, tp, mhole, fiducial, net_tie | pass-through | ext_board | — | mating and net merging are done by the netlister |

## Controllers and drivers (`ctrl.rs`, `ctrl_pwm.rs`)

| type | class | tests | compare against | approximations |
|---|---|---|---|---|
| gatedrv | behavioural: hysteretic inputs, UVLO (VDD and VB-HS), tpd (turn-off: `tpd_off`, default tpd), dead time (`deadtime` on every turn-on, `dt_min` from the other output's turn-off), optional interlock, Norton outputs on their own supply pins (src_a / snk_a), exponential bootstrap diode VDD → VB | ext_ctrl | bootstrap voltage, edges into gate charge, UVLO | one output resistance per direction (10 V / src_a, 10 V / snk_a); no Miller plateau model inside |
| hbridge | behavioural switches (rds_on) + body diodes, break-before-make, cycle-by-cycle chopping above ilim (25 µs off) | ext_ctrl | truth tables, current limit | slow-decay chopping only |
| supervisor | behavioural comparator + delay, push-pull or open drain | ext_ctrl | thresholds, reset delay, window | output high level = VIN |
| pwmctl | switching: clock on breakpoints, OTA error amplifier (ea_gm, ea_gain) with tail-free COMP clamps, comparator events; vmode, cmode (UC3843 threshold (COMP − 1.4) / cs_gain, slope, blanking), hyst, cot, pfc_tm (on-time from COMP, ZCD on RT), qr, llc (50 % HO / LO, frequency from COMP) | ext_ctrl, examples/power-management | closed loops: buck 12 → 5 V, boost 12 → 24 V, PFC line current, LLC gain vs FHA | op = start-up state (reference 0, gate low); internal soft start on the reference (SS / RT pins only leak) |
| ledctl | pwmctl core in fixed-threshold peak current mode (vcs), DIM as enable | ext_ctrl | peak and average LED current | no analog dimming |
| chgctl | linear CC / CV controller driving an external PMOS gate (sink with a 0.3 V floor, 100 kΩ pull-up), smooth precharge blend, termination in CV below iterm | ext_ctrl | CC, CV, precharge currents | termination only in the transient |
| uc384x (`ctrl_uc.rs`, 0.8.0) | behavioural UC3842 / UC3843 current-mode controller, the live stand-in of a vendor UC384x subcircuit: UVLO and clamp on VCC, VREF behind ref_rout with its current limit and line regulation, transconductance error amplifier into COMP, RT/CT oscillator, current comparator, latch set by the oscillator pulse once the comparator releases it (reset wins), COMP below two diode drops holds OUT low | f9_uc384x, f13_uc384x_latch, hunt_hk, fx1_final | the vendor models in Simulate (tools/qa/live LV-VS1: boost, SEPIC, PFC within the live suite's Balanced limits, the PFC output within 0.6 %), TI SLUS223 start-up and operating currents | a switching model; the vendor model's internal delays and the opto and TL431 beside it are fits |
| hsctl (`hsctl.rs`, 1.3.0) | behavioural controller of an external N-FET, the live stand-in of a vendor hot-swap or ideal-diode subcircuit. hotswap: gate current up to a clamp above OUT, current-limit amplifier on the shunt, fault timer with retry or latch, power good from FB or the FET voltage. ideal_diode: regulated forward drop, reverse comparator, OFF input, forward-drop flag | f15_hsctl, ui/tests/j6/e.mjs | the vendor models in Simulate (LM25061, LM25069, LM5069, LM5050) | no power limit and no temperature; timer trip, over-voltage and reverse thresholds are the model's own values, not measured |

## Engine-side helpers used here

- `FdLim` (common.rs): finite-difference block whose selected voltages are step-limited with bracketing / bisection while Newton jumps out of flat saturated regions; used by ldo, buckic, pwmctl COMP, chgctl GATE.
- DC operating point (engine.rs): after source stepping, a pseudo-transient continuation (conductance to the previous solution, shrinking) is the last fallback, and the discrete-state settle pass uses the same ladder when a switch turning on defeats plain Newton. The singular fallback shunt is 1 nS.
