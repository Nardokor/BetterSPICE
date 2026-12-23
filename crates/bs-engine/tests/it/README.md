# bs-engine integration tests (`crates/bs-engine/tests/it/`)

The modules of the one `it` test binary of the engine. `crates/bs-engine/tests/it/main.rs` lists them. Run with `cargo test -p bs-engine --test it`.

## Files

| File | What it does |
|---|---|
| `ac_diode_current.rs` | AC currents of diodes and LEDs: I(D1) comes with the AC result (small-signal conductance + junction capacitance |
| `ac_low_r.rs` | Very low resistances next to tiny capacitors. References: a 60-digit nodal solve of the exported netlist. |
| `api.rs` | Engine tests of api. |
| `b7_sustain.rs` | B7: the Pierce oscillator keeps its amplitude at a coarse maximum step, as ngspice does, and at a fine one. |
| `bf_live_sampler_edges.rs` | Odd calls on the live sampler (BF hunt): none may panic, hang, or leave rows that are out of step. |
| `bj_engine.rs` | Agent BJ, 6 November: regressions from the engine bug hunt. |
| `blocks.rs` | Mixed-signal building blocks against hand calculations. |
| `boards.rs` | Imported real boards (KiCad, via `bspice import`): DC operating point. |
| `bypass.rs` | Bypassed parts (`"bypass": "open"` / `"short"` on a part, docs/ARCHITECTURE.md): an open part is the circuit with the |
| `cascade.rs` | Failure analysis, stage 2 (item E3, `notes/BRIEF-E3.md` sections 1-3): the tests-first contract for the cascade |
| `cascade_extra.rs` | Extra integration tests for failure-analysis stage 2 (item E3, `notes/BRIEF-E3.md` sections 1-3): the tool JSON and |
| `ccsources.rs` | Current-controlled sources: CCVS (H, `ccvs`) and CCCS (F, `cccs`) with a 0 V sense port s+ -> s-, against |
| `ce_engine.rs` | Agent CE, 6 November (third run): regressions from the engine bug hunt. |
| `close_rel.rs` | The test helpers `close_rel` and `close_rel_floor` against `close` (audit item 1.1). |
| `cmc_curve.rs` | `cmc` characterised from impedance curves: the fit, the phase rebuilt from the magnitude, the refusal of bad tables, and the |
| `cmc_real_parts.rs` | `cmc` from the typical-impedance graphs of three real Bourns chokes (tests/data/cmc_real_parts.json: numbers read off the graphs, |
| `crystal_frequency.rs` | The crystal Pierce oscillator's frequency against the analytic loaded resonance and ngspice. |
| `ctrl_edit.rs` | Live code edits of a ctrl block keep its script state and PWM timing. |
| `dc_cycle_kcl.rs` | HX4-9: an operating point whose discrete devices keep switching (W_DC_CYCLE: a 555 astable, a latch, a comparator |
| `deadtime_edge_timing.rs` | The dead-time generator's edges start at the input's crossing, interpolated between accepted points, not at the |
| `derate.rs` | Derating and smoke report (P4), engine side: `bs_engine::stress::derate`. |
| `devices.rs` | Engine tests of devices. |
| `devices2.rs` | Engine tests of devices2. |
| `df_mos2.rs` | Agent DF, 7 November: MOSFET level 2 with `vmax` below the threshold. |
| `df_ring.rs` | Agent DF, 7 November: what `W_TRAP_RINGING` flags and what it must not. |
| `diags.rs` | Engine tests of diags. |
| `doctor.rs` | The convergence doctor (doctor.rs): a run that fails to converge is retried with a ladder of settings, the first that |
| `examples_live.rs` | Example circuits run in the live engine (same path as the WASM live view). |
| `export_names.rs` | No shipped example has parts that need a new name in the deck: for them the deck is as it always was. |
| `ext_amux.rs` | amux (DEVICES_EXT A6): decoding, enable, ron(v, supply), timing, clamps, supply check. |
| `ext_analog.rs` | darr, timer556, pot_dual, xfmr_multi, bridge_sensor, asensor, inamp, isense_hall, mult, audioamp, digipot, display. |
| `ext_audio.rs` | buzzer and speaker networks (DEVICES_EXT A22, A23). |
| `ext_board.rs` | batteries by chemistry, supercap, connectors, jumpers, rnet, strain, ferrite, cmc (DEVICES_EXT B1, B12, B14). |
| `ext_ctrl.rs` | Controller and driver ICs (DEVICES.md): gatedrv, hbridge, supervisor, |
| `ext_dcsweep.rs` | DC sweep convergence and speed (QA round 2): continuation between points, oscillators with no |
| `ext_fuse_datasheet.rs` | Fuses, breakers and the PPTC against published datasheets (DEVICES_EXT A8 / A9). |
| `ext_ic.rs` | chip placeholders, csa, 74HC123 monostable, and the en5 LDO regression (imported boards). |
| `ext_iface.rs` | lvlshift, rs485, can, rs232, isolator (DEVICES_EXT B8, B9). |
| `ext_kcl.rs` | Every ext device in the live view: pin currents obey KCL at every frame, |
| `ext_leds.rs` | LED assemblies and lamps (DEVICES_EXT B6). |
| `ext_logic.rs` | gate and logic (74xx / 4000) on the shared din / dout blocks (DEVICES_EXT B8). |
| `ext_lut.rs` | Truth-table units (`gate` variant `lut<NI>x<NO>[_p]`, string parameters `tt` and `zt`) as a subcircuit equivalent. |
| `ext_mcu.rs` | mcu: ctrl programs on MCU pins (DEVICES_EXT B9). |
| `ext_mech.rs` | solenoid, servo, encoder (DEVICES_EXT A21, A19, A5). |
| `ext_models_b.rs` | models-b types at datasheet level: mcu (GPIO), display (HD44780, SSD1306, ILI9341, e-paper), |
| `ext_modules.rs` | pir, ultrasonic, touch, irrx, mic, rf parts, peltier, gas, ota. |
| `ext_motors.rs` | dcmotor, stepper, bldc (DEVICES_EXT A17, A18, A20) against hand calculations. |
| `ext_opto.rs` | opto (DEVICES_EXT A7): CTR, saturation, speed, darlington, slot, triac, logic output. |
| `ext_osc.rs` | xtal / resonator (BVD) and xo modules (DEVICES_EXT A14-A16). |
| `ext_perf.rs` | Live-view throughput with a mix of ext devices (run: cargo test --release --test ext_perf -- --ignored --nocapture). |
| `ext_pins.rs` | Engine pin tables of every ext type / variant against the editor's pin tables |
| `ext_power.rs` | ldo, buckic, loadsw, ws2812 (DEVICES_EXT B3, B5, B6). The averaged converter loss of both switches. |
| `ext_power2.rs` | boostic, charger, batprot, psu_module, hbridge2, stepdrv (DEVICES_EXT B3, B5). |
| `ext_prot.rs` | bridge, diode2, esd, tvs_bi, crd, scr, triac, diac, mov, gdt (DEVICES_EXT B2). |
| `ext_reg.rs` | Counter and shift-register units (`gate` variants `cnt<N>`, `sr<N>`) as the `equiv` of a subcircuit, as `bspice models equiv` stores them. |
| `ext_relay.rs` | relay / relay_latch against hand calculations (DEVICES_EXT A1, A2). |
| `ext_sensors.rs` | photodiode, phototr, ldr, solar, hall (DEVICES_EXT B6, B7). |
| `ext_seq.rs` | Flip-flop and latch units (`gate` variants `ff_d`, `ff_jk`, `latch_d` with `_s _r _oe _nq _p`) and the `multi` |
| `ext_ssr.rs` | ssr (DEVICES_EXT A3): LED input with hysteresis, MOSFET / triac / photomos outputs. |
| `ext_switch.rs` | sw: every variant routes the right contacts. Live clicks and momentary push. |
| `ext_thermal.rs` | fuse, pptc, ntc, ptc, rtd, tcouple (DEVICES_EXT A8-A13) against hand calculations. |
| `ext_usb_uart.rs` | `chip:usb_uart` (CH340C-class USB-UART bridge): UART frames on TXD / RXD, the Console as the USB side, |
| `f13_uc384x_latch.rs` | beta F13: the `uc384x` PWM latch is set by the oscillator pulse (the discharge) whenever the current comparator |
| `f15_hsctl.rs` | The `hsctl` block: hot-swap turn-on, current limit and power-good, the fault timer, the ideal-diode forward drop and reverse block, and the operating point of the live start. |
| `f5_live_fixes.rs` | Beta fixes of the live engine (Phase 3, F5): D44 the first step from setDt's exact max step, D46 the step after a |
| `f9_uc384x.rs` | beta D15: the `uc384x` controller, the live view's stand-in for vendor UC3842 / UC3843 subcircuits. |
| `failure.rs` | Failure analysis, stage 1 (item E2, plan 3.2 and 3.6 B, E, F): the tests-first contract for the failure-mode |
| `floating_input.rs` | W_FLOATING_INPUT: per part family, a floating input that warns and a fixed one that does not. |
| `fmea_interval.rs` | The declared input bracket over the mission time (failure analysis stage 3, E4b): the tests-first contract for |
| `fmea_temperature.rs` | Temperature acceleration over the mission time (failure analysis stage 3, E4b): the tests-first contract for the |
| `fmea_worked_example.rs` | The worked example of the failure estimate, |
| `four.rs` | P2: `.four` (ngspice Fourier analysis) as an analysis on the one period-locked core (`bs_engine::fourier`). |
| `four_thd.rs` | The THD closed forms and the engine fixtures behind the `thd`/`thdn` measurements. |
| `fx1_final.rs` | 0.8.0 hunt, final fixes (FX1): engine regressions found by the hunters and fixed by the lead's fix agent. |
| `fx2_inamp_newton.rs` | Beta FX2 (hunt HM1-2): the rg inamp at +-5 V met its own step equations only to 3.5 mV. Its target row's Jacobian came |
| `fx3_device_derivs.rs` | Agent FX3, 20 November (findings of the device review OR1): device derivatives and charges checked against an |
| `fx4_device_derivs.rs` | Agent FX4, 20 November: the BJT's bias-dependent base resistance (RBM, IRB) has its derivative in the matrix, so |
| `gear2.rs` | Gear-2 (variable-step BDF2) in the built-in engine: second order, far less damping than backward Euler, and the |
| `generic_astable_live.rs` | An astable multivibrator of generic transistors (no model: no junction capacitance) in the live view. Each switch is |
| `golden_values.rs` | IC2 (audit item 1.5): one golden file of value texts (tests/fixtures/values.json) read by this test and by |
| `graphics_entries.rs` | A graphics entry is an object with a "kind" and an [x, y] "at" (docs/ARCHITECTURE.md), as the app's editor reads it |
| `hb_newton_walk.rs` | Agent HB, 7 November: a transient failure that ngspice does not have. |
| `hh_dc_sweep_lowpass.rs` | Hunt HH (0.7.0): a DC sweep point of a regulator is its operating point. The `reg` (ldo kind) and the `ldo` with |
| `hh_selfheat_ambient.rs` | Hunt HH (0.7.0): the ambient of a self-heating IC block without `tamb` / `temp` is its own default device temperature |
| `hh_timestep_names.rs` | Hunt HH (0.7.0): a transient that crawls because Newton keeps failing at one part names that part, not the source with |
| `hier.rs` | Hierarchy, power flags and global labels (docs/SYMBOLS.md "Connectivity rules"). |
| `hl_live_hunt.rs` | 0.8.0 bug hunt HL (live view): regressions for the live engine's findings. |
| `hu2_identity.rs` | The live view at Simulate's step gives Simulate's numbers to the last bit (the live accuracy figure, section 3.1). |
| `hunt_hk.rs` | 0.8.0 bug hunt HK: engine regressions found against closed forms. |
| `ic3_param_edges.rs` | IC3: the four causes behind the 17 red cases of the ext_param_edges sweep, each checked on its own in the regular |
| `ics.rs` | Engine tests of ics. |
| `importance.rs` | Birnbaum importance over the mission time (tracker item E4b, failure analysis stage 3): the tests-first contract |
| `iso_ground.rs` | Isolated grounds (SYMBOLS.md rule 3a): a `gnd` part with a `net` name is its own ground domain, tied to the |
| `iso_parts.rs` | Isolating parts have two grounds (0.7.1): the isolated DC/DC (`reg` kind `iso`, pins in, out, gnd, gnd2) and the |
| `jump_breakpoint.rs` | The "jump" step (a state that must jump: Newton fails down to the minimum step, then one backward-Euler step of the |
| `kcl.rs` | KCL at every approximate-class part: pin currents sum to zero (or the |
| `ld1_ldo_model.rs` | LD1 (0.9.0 hunt): the regulator model against its documentation, ngspice on the export and datasheet behaviour. Supply current of a micropower part, line regulation next to a PSRR. |
| `ld1_pid_op.rs` | LD1 (0.9.0 hunt): the `pid` block's operating point is the loop's steady state. The DC solve took one sample of the |
| `leakage_node.rs` | W_LEAKAGE_NODE: a node whose operating point is set by leakage (gmin) only. |
| `led_tempco.rs` | 0.8.1: an LED's forward voltage falls with temperature. The level-1 diode's IS(T) law with the silicon EG (1.11 eV) made |
| `live.rs` | Engine tests of live. |
| `live_edit.rs` | Engine tests of live edit. |
| `live_edit_module.rs` | A topology edit that moves parts into a module starts its transient from node voltages carried over by grid point. The |
| `live_fuse_blown.rs` | A blown fuse stays open through an edit of any other value, also when the part carries an explicit `blown: 0` (a fuse |
| `live_keep.rs` | A capacitor edited while the live view runs keeps its voltage, an inductor keeps its current (0.6.1): the part's |
| `live_keep_x.rs` | A capacitor with a DC-bias curve, ESL or leakage keeps its voltage, and an inductor with a saturation curve keeps its |
| `live_logic_watch.rs` | Nets on the logic analyzer, thresholded on every engine step (Live::set_logic): every edge the engine computes is |
| `live_phase.rs` | A frequency (or period) edited while the circuit runs keeps a periodic source's phase: the waveform goes on from |
| `live_ramp.rs` | Live::ramp_param: a slider dragged while running turns the parameter like a pot, linearly over simulated time, |
| `live_ramp_pulse.rs` | A dragged duty (Live::ramp_param on a square wave) must not slow the engine to a crawl (HB round 2). |
| `live_rebuild_keep.rs` | A capacitor that gets an ESR or an ESL while the circuit runs (the part rebuilds: new internal nodes) keeps the |
| `live_sampler.rs` | Scope rows taken inside the step loop: what the live worker reads instead of returning from the engine per row. |
| `live_sim_identity.rs` | The live view at Simulate's step gives Simulate's numbers to the last bit (the live accuracy figure, section 3.1). |
| `loss_model.rs` | The loss model against hand calculations: a buck, a leg in both current directions, DCM, self-heating, a rectifier, and the off state unchanged. |
| `main.rs` | Engine tests of main. |
| `mcu_arduino.rs` | The Arduino-flavoured surface of the MCU language (crates/bs-engine/src/devices/ext/mcu_syntax.rs): |
| `mcu_bus_waveforms.rs` | The MCU buses against independent references (1.0.0 hunt, HN2): the CAN frame bit by bit against a CRC-15 and bit-stuffing |
| `mcu_comp_pwm.rs` | MCU language: complementary PWM with dead time (`pin LO complement HI dead 500ns`), docs/MCU_PERIPHERALS.md. |
| `mcu_debug.rs` | The MCU debugger (breakpoints, step, variables) in the live engine, and its cost when no breakpoint is set. |
| `mcu_hunt3.rs` | Hunt 3 (2026-11-08): the MCU language against real Arduino and C behaviour. |
| `mcu_lang.rs` | The MCU language on the `mcu` part (docs/MCU_PERIPHERALS.md): interpreter timing, pins |
| `md1_network.rs` | A `multi` equivalent with internal nodes of its own (`equiv.nodes`, a network package: `bspice models equiv` translates |
| `measure.rs` | H3: the `thd` and `thdn` measurement kinds on the survey's fixtures. |
| `misc_devices.rs` | Engine tests of misc devices. |
| `mission.rs` | Mission-time failure probability (tracker item E4, failure analysis stage 3): the tests-first contract for the |
| `models_a.rs` | The models-a types (darr, timer556, digipot, inamp, mult, ota, audioamp, pot_dual, xfmr_multi, |
| `mos1_gate_curve.rs` | The level 1 MOSFET with the VDMOS gate-drain curve and `rg`: gate charging against a numerical reference, charge kept over cycles, DC unchanged. |
| `mos_body_bias_fixed_nodes.rs` | RV2-6 (0.8.0): a MOSFET with every terminal held by a source and a strong reverse body bias. |
| `n4_thermal_relay.rs` | A transient from rest starts thermal, relay and SSR parts at their physical rest state. |
| `p17_hier.rs` | P17 hierarchical SPICE export: deck shapes and refusals on the `tests/circuits/p17/` fixtures. |
| `p2_acmag.rs` | P2 (0.7.0): `ac_mag` / `ac_phase` on a source drive the AC analysis only. Noise (input-referred), pole-zero and loop gain |
| `p2_poly.rs` | P2 (0.7.0): POLY controlled sources (devices/poly.rs) against closed forms. The ngspice comparison is in |
| `p2_selfheat.rs` | P2 (0.7.0): junction self-heating (devices/selfheat.rs), against hand calculations. |
| `p2_tolerance.rs` | P2 (0.7.0): Tolerance analysis over every part kind with a stated accuracy (tolerance.rs EXTRA_TOLS). |
| `p3_exports.rs` | 0.7.0: the datasheet curves of the VDMOS (Rds(on) against temperature, gate charge) fitted to the model's own parameters, |
| `par_load.rs` | The parallel device load (par.rs: blocks taken by whichever thread is free, added in device order) gives the bits |
| `param_diags.rs` | Item 3.6, no silent parameter defaults: a user parameter that cannot be read must come back as an `E_PARAM` |
| `params_p1.rs` | Datasheet helpers of 0.6.1 (P1 audit round): an LED's Vf at a test current and its IV curve, a MOSFET's Rds(on) at a gate |
| `params_passive.rs` | The datasheet parameters of passives and sources (BetterSPICE 0.6.1): temperature coefficients, a resistor's voltage |
| `parity_hier.rs` | W3G (audit item 1.6): flattening (`hier.rs`) and the netlister against the shared vector file |
| `parity_measure.rs` | W3G (audit item 1.6): the measurements of `measure.rs` against the shared vector file tests/fixtures/parity-measure.json, |
| `parity_sources.rs` | W3G (audit item 1.6): the source time functions of `devices/sources.rs` (`Wave::from_part`, `Wave::value`) against the |
| `passive_parasitics.rs` | `cap` with `esl` and `ind` with `cp` / `rp`: the real-component parasitics the live-view equivalents of vendor |
| `power_flag_source.rs` | A power flag with a voltage (`v`) is an ideal DC source from its net to the main ground (0.6.1): the net holds the voltage, |
| `predictor.rs` | The Newton predictor (`SimOptions::predictor`, `Engine::predictor`, agent c1, 13 November): off by default and then the |
| `prot_uic.rs` | Stateful protection parts (`ext/prot.rs`) at a start from rest (`ic` on a capacitor: every node at 0 V, no operating point): the SCR does not fire on the all-zero point, the GDT sparks at its DC level, MOV, bridge, CRD and triac start from rest. |
| `pwl_repeat.rs` | vpwl time offset (`td`, SPICE td=) and repeat (`r`, SPICE r=): values, breakpoints, a transient run, the |
| `readout_signals.rs` | Physical quantities of the behavioural parts as signals (`@ID[key]`, crate::readouts): every readout is a series of |
| `review_core.rs` | Regression tests for the engine-core review (live-edit state, analysis limits, export names). |
| `review_defaults.rs` | Defaults and parameters against docs/DEVICES_EXT.md: every documented default is what runs, |
| `review_engine.rs` | Engine core items the reviewers suspected: dc_sweep's first point, Live::set_param cost. |
| `review_export.rs` | Exported ngspice netlists of every shipped example are well formed: unique element and model |
| `review_fuzz.rs` | Mutation fuzz over the shipped examples: odd input must give Diags, never a panic. |
| `review_kcl.rs` | Pin currents of every core device type obey KCL at the nets they sit on (display currents match the solve). |
| `review_newton.rs` | Newton edge cases the reviewers suspected (ldo, crd, solenoid, reg). |
| `review_perf.rs` | Engine tests of review perf. |
| `review_sim.rs` | Fixes from the 2026-10-27 simulation review: picked transient series, label rank with power flags. |
| `review_state.rs` | Behavioural device state across a topology edit while running (`Live::edit` rebuilds the engine). |
| `selfheat_direct_temp.rs` | A self-heating part takes its junction temperature straight into its model (`Device::set_temp`) instead of |
| `semi_models.rs` | Full ngspice device models (AG18): every circuit in tests/circuits/semi |
| `sens.rs` | P2 part 2: `.sens` (DC sensitivity of one output to every part parameter), tests written first against the |
| `seq_logic.rs` | Sequential logic parts: jkff, tff, dlatch, srlatch (truth tables, edges, asynchronous inputs, the SR forbidden |
| `sheet_paths.rs` | Where a sheet file may be read from and written to. A sheet `file` names a circuit relative to its parent's folder |
| `spice_names.rs` | HX4-14: a source written with ngspice's parameter names (PULSE td tr tf pw per, SIN vo va td, SFFM / AM fc) ran on the |
| `states_at_solution.rs` | Audit item 1.8 (W4F): the integration states of a converged non-linear transient solve against a closed form. |
| `stress.rs` | Overstress warnings (stress.rs): each code with a circuit that triggers it and one that must not. |
| `structure.rs` | Reliability structure over the mission time (tracker item E4b, failure analysis stage 3): the tests-first contract |
| `subckt.rs` | Generic subcircuit / IC: no model, vendor model, behavioural equivalent. |
| `temperature.rs` | The circuit temperature (`sim.temp`, temperature.rs) against hand calculations with the SPICE temperature equations |
| `text_params.rs` | Text parameters (catalog ids, model names) are not numbers: an id like "3e2024c1..." must not be read as 3e2024. |
| `tf.rs` | P2: `.tf` (DC transfer function). The small-signal gain from an input source to an output node, the input |
| `timer555_family.rs` | 0.8.1: the `family` key of the 555 (bipolar NE555, cmos TLC555 / LMC555) and `tdelay`, the propagation delay from a comparator |
| `tline.rs` | Transmission lines (`tline`, `tline_diff`): reflections, DC, exact AC, modes. |
| `trap_guard.rs` | The trapezoidal ringing guard (agent acc-trap, 11 November): a state whose derivative zig-zags from step to step |
| `ui_param_keys.rs` | Item 3.7: every SPICE parameter the Inspector lists is a key the engine really reads, with the engine's defaults. |
| `ui_readout_units.rs` | Item 3.7: the units of a part's readouts (`@ID[key]`) are the engine's own (`crates/bs-engine/src/readouts.rs`). |
| `uic_machines.rs` | Stateful motors, mechanical parts, oscillators, converters and drivers, a transformer with a saturating core and a choke with an inductance curve at a uic start: chgctl's precharge state comes from the first solved point, and the rest start at rest, uncharged or off (xfmr_wdg, xtal and cmc also against ngspice). |
| `unknown_keys.rs` | A mistyped part parameter key used to be ignored without a word (ENG-09: `temp` on an `ntc`, whose key is `t_amb`). |
| `v3_dnet.rs` | The digital network `dnet` (devices/dnet.rs) against the event times of ngspice's XSPICE cells. |
| `v14_bsim3.rs` | BSIM3v3 against ngspice on seven vendor cards: current, conductance and capacitance per bias. |
| `v4_bsrc.rs` | The behavioural source `bsrc` (devices/bsrc.rs): SPICE B sources and E / G VALUE expressions of vendor networks. |
| `v4_comparator.rs` | The comparator's open-drain output and its delay against overdrive (V4, verify-approx LM393 85 %). |
| `v7_signals.rs` | Signal sources against their definitions (V7, 1.0.0: every signal type and variation checked against ngspice, |
| `validate_beta_f1.rs` | Validate and message checks fixed in the beta Phase 3 (F1): D06 lone net labels, D33 the E_SINGULAR advice for a |
| `value_text.rs` | HX4-12: a part value stored as text is read as ngspice reads it. ngspice reads RKM values ("4k7" = 4.7 k, "2R2" = 2.2, |
| `vfunc.rs` | Function generator sources (vfunc / ifunc): waveform shapes, levels, duty, edges, phase, export. |
| `w2b_params.rs` | Datasheet parameters of the generic voltage reference, op-amp, comparator and regulator blocks (0.6.1). Every new key |
| `wave_math.rs` | Waveform math (tracker item P1, BRIEF-P1 step 2): `ddt`, `integ`, `avg`, `rms`, `db` and `xy` as signal |
| `wireseg.rs` | Plain wire (wireseg): resistance and self-inductance from length, size, material and temperature. |
| `xfmr_wdg.rs` | `xfmr_wdg` (transformer with any windings and taps): every number is checked against a hand calculation, |
