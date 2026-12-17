# bs-engine tests (`crates/bs-engine/tests/`)

Integration tests of the engine, one file per topic. Most build a small circuit from a part list with the helpers in `common/mod.rs` (`net`, `v`, `wave`, `close` for volt-scale values, `close_rel` and `close_rel_floor` for currents and other small values) and compare the result with a hand calculation, a closed form or a number recorded from ngspice. Files named `ext_*.rs` cover the extension devices of `src/devices/ext`, `live*.rs` the live view, `review_*.rs` regression reviews of the engine core and `mcu_*.rs` the MCU language. Since 3.3 every file below except ten is a module of one test binary, `tests/it/main.rs` (files in `tests/it/`, run with `cargo test -p bs-engine --test it`, a test is named `file::test`, so `--test boards` is now `--test it boards::`). The ten that stay their own binary at `tests/*.rs` use process-wide state (cancel and progress flags, panic hooks, threads): `run_cancel`, `run_cancel_epoch`, `record_cancel`, `edge_cancel_same`, `run_progress_owned`, `run_progress_concurrent`, `record_thread`, `ext_robust`, `ext_param_edges`, `ext_live_update`. A new test file goes in `tests/it/` with a `mod name;` line in `main.rs`. It stays a separate binary only if it changes process-wide state. Tests marked `#[ignore]` (benchmarks and the imported boards) run only with `--ignored`. Run all of them with `cargo test -p bs-engine`.

## Files

| File | What it does |
|---|---|
| `ac_diode_current.rs` | AC current of a diode or LED (small-signal conductance plus junction capacitance) equals the current of the resistor in series with it. |
| `ac_low_r.rs` | AC analysis with very low resistances next to tiny capacitors, against a high-precision nodal solve of the exported netlist. |
| `api.rs` | The public load API: a divider loads with its nets, and a parse error comes back as a `Diag`. |
| `b7_sustain.rs` | The Pierce oscillator keeps its amplitude at a coarse maximum step (Vpp of V(XOUT) over the last 200 cycles at 1.25 ns and at 62.5 ps), with the 300 us coarse and 60 us fine cases `#[ignore]`d for the weekly tier and the 100 us case in the default suite. |
| `bf_live_sampler_edges.rs` | Odd calls on the live sampler must not panic, hang or leave rows out of step. |
| `bj_engine.rs` | Regressions from an engine bug hunt: operating point and transient cases that once failed. |
| `blocks.rs` | The mixed-signal building blocks against hand calculations. |
| `boards.rs` | Imported real boards (ignored by default): the DC operating point of KiCad boards read from a local list of paths. |
| `bypass.rs` | A part bypassed open or short gives the same bits as the circuit with the part deleted or replaced by a wire, in operating point, transient, AC and live. |
| `cascade.rs` | Failure analysis stage 2: the cascade from overstress and severity 3, the closed-form chains, the last-circuit judgement, the `maxDepth` cut and its `W_CASCADE_DEPTH` warning, the vendor refusal and the same seed on 1 and 6 threads. |
| `cascade_extra.rs` | The stage-2 tool surface on top of `cascade.rs`: the `report_json`/`csv_report` cascade shape (`ratingValue`, the `part:mode` CSV column), the estimate and run-cap arithmetic, the `maxDepth` default/`0`/`2` contract, the vendor refusal and a same-seed repeat. |
| `ccsources.rs` | Current-controlled sources (CCVS, CCCS) against hand calculations and their SPICE export. |
| `ce_engine.rs` | Regressions from an engine bug hunt: operating point and transient cases that once failed. |
| `close_rel.rs` | The relative helpers `close_rel` and `close_rel_floor` against `close`: a 10x error on 1 uA and a dead 1 mA supply pass `close` and fail `close_rel`. |
| `cmc_curve.rs` | The common mode choke from impedance curves: the fit, phase rebuilt from magnitude, refusal of bad tables, and the network in AC and in time. |
| `cmc_real_parts.rs` | The common mode choke from the typical impedance graphs of three real chokes (`tests/data/cmc_real_parts.json`). |
| `ctrl_edit.rs` | Live code edits of a `ctrl` block keep its script state and PWM timing. |
| `dc_cycle_kcl.rs` | An operating point of switching devices (555 astable, latch, comparator with hysteresis) reports pin currents of the same device state as its node voltages. |
| `deadtime_edge_timing.rs` | The dead-time generator's edges start at the input's crossing, interpolated between accepted points. |
| `derate.rs` | Derating and smoke (P4), engine side: `stress::derate` on operating points and transients gives each rating's percent and state, the summary counts, and lists parts without a rating. |
| `devices.rs` | Basic devices: a divider operating point and a forward diode. |
| `devices2.rs` | Passives, sources, switches, diodes, BJT, MOSFET and JFET against closed forms and hand calculations. |
| `df_mos2.rs` | MOSFET level 2 with `vmax` below the threshold converges. |
| `df_ring.rs` | What `W_TRAP_RINGING` flags and what it must not: alternation of the trapezoidal rule, not a real ring. |
| `diags.rs` | Diagnostics: no ground, floating nets, unconnected pins, voltage source loops, bad parameters and singular matrices name the part and give a fix. |
| `doctor.rs` | The convergence doctor retries a failed run with a ladder of settings, names the one that worked, and never touches a run that converges. |
| `edge_cancel_same.rs` | A transient cancelled at 100 different moments ends with the cancel message, and the next run gives exactly the numbers of an uncancelled run. |
| `eng_lu.rs` | Sparse LU: a stale pivot order is dropped when the factor entries grow, checked against dense LU. |
| `examples_live.rs` | The shipped example circuits run in the live engine, the same path as the WASM live view. |
| `export_faust.rs` | The Faust export's `sos` method against the AC analysis on the audio examples and an RC low-pass, every program it writes (either method) compiled with the Faust compiler (`BSPICE_FAUST`, or `faust` on the PATH, a loud skip without it), the golden texts in `data/faust/` at 44.1, 48, 96 and 192 kHz compared byte for byte, and a sample rate of 1e12 or 1e10 Hz refused in under a second with the limit in the error. |
| `export_faust_dk.rs` | The Faust export's `dk` method: `verify-faust` on the audio examples (the model against the transient analysis), the Faust programs against the Rust model with `faustprobe` (`BSPICE_FAUSTPROBE`, or on the PATH, a loud skip without it), the same with the live controls moved, the Baxandall's two live pots against the AC analysis at 25 pairs of positions, a resistor slider (live) and a capacitor slider (frozen), the `controls` option, a live pot that moves a diode bias, diodes merged into one port, too few Newton iterations, an RC low-pass as its bilinear transform. The Faust tab's drive (`export_faust::drive`): its input is the one `choose_iters` runs and its model's difference from the transient is `verify-faust`'s. The `sos` cascades run in Rust against the sos programs rendered by `faustprobe`. |
| `export_names.rs` | No shipped example has a part that needs a renamed element in the exported ngspice deck. |
| `ext_amux.rs` | `amux`: decoding, enable, on-resistance against supply, timing, clamps and supply check. |
| `ext_analog.rs` | `darr`, `timer556`, `pot_dual`, `xfmr_multi`, `bridge_sensor`, `asensor`, `inamp`, `isense_hall`, `mult`, `audioamp`, `digipot` and `display`. |
| `ext_audio.rs` | `buzzer` and `speaker` networks. |
| `ext_board.rs` | Batteries by chemistry, supercapacitor, connectors, jumpers, resistor networks, strain gauge, ferrite and `cmc`. |
| `ext_ctrl.rs` | Controller and driver ICs: `gatedrv`, `hbridge`, `supervisor`, `pwmctl` closed loops, `ledctl` and `chgctl`. |
| `ext_dcsweep.rs` | DC sweep convergence and speed: continuation between points, oscillators with no stable DC state, refusals that say their real reason. |
| `ext_fuse_datasheet.rs` | Fuses, breakers and the PPTC against published time-current tables. |
| `ext_ic.rs` | `chip` placeholders, `csa`, the 74HC123 monostable and an LDO regression from an imported board. |
| `ext_iface.rs` | `lvlshift`, `rs485`, `can`, `rs232` and `isolator`. |
| `ext_kcl.rs` | Every extension device in the live view: pin currents obey KCL at every frame and readouts are published with their names. |
| `ext_ldo_ref.rs` | Linear regulators and references: PSRR corner, zero-current dropout, negative enable and reference PSRR. |
| `ext_leds.rs` | LED assemblies and lamps. |
| `ext_live_update.rs` | Live parameter edits of extension devices end where a circuit built with that value starts, and neither `set_param` nor `edit` may panic. |
| `ext_logic.rs` | `gate` and `logic` (74xx and 4000) on the shared input and output blocks. |
| `ext_lut.rs` | Truth-table units (`gate` variant `lut`) as a subcircuit equivalent: the table, a released output (`zt`), the output-enable transitions, the measured `tpd` delay and a fitted edge time (`tr`). |
| `ext_mcu.rs` | `mcu`: `ctrl` programs on MCU pins. |
| `ext_mech.rs` | `solenoid`, `servo` and `encoder`. |
| `ext_models_b.rs` | The `models-b` types (MCU GPIO, displays, sensors, RF parts) load without `W_NO_MODEL` and meet datasheet-level checks. |
| `ext_modules.rs` | `pir`, `ultrasonic`, `touch`, `irrx`, `mic`, RF parts, `peltier`, `gas` and `ota`. |
| `ext_motors.rs` | `dcmotor`, `stepper` and `bldc` against hand calculations. |
| `ext_opto.rs` | `opto`: current transfer ratio, saturation, speed, darlington, slot, triac and logic output. |
| `ext_osc.rs` | `xtal` and `resonator` (BVD networks) and `xo` modules. |
| `ext_param_edges.rs` | Every extension type and variant with each numeric parameter at the ends of its range must not panic or produce NaN or infinity. |
| `ext_perf.rs` | Live-view throughput with a mix of extension devices (ignored by default, run with `--ignored`). |
| `ext_pins.rs` | The engine's pin tables of every extension type against the editor's pin tables in `crates/bs-import/data/symbols.json`. |
| `ext_power.rs` | `ldo`, `buckic`, `loadsw` and `ws2812`. |
| `ext_power2.rs` | `boostic`, `charger`, `batprot`, `psu_module`, `hbridge2` and `stepdrv`. |
| `ext_prot.rs` | `bridge`, `diode2`, `esd`, `tvs_bi`, `crd`, `scr`, `triac`, `diac`, `mov` and `gdt`. |
| `ext_reg.rs` | Counter and shift-register units (`gate` variants `cnt` and `sr`) as the equivalent of a subcircuit. |
| `ext_relay.rs` | `relay` and `relay_latch` against hand calculations. |
| `ext_robust.rs` | Every device type and variant with defaults and with out-of-range parameters must end in a clear `Diag`, never a panic, hang or hidden NaN. |
| `ext_sensors.rs` | `photodiode`, `phototr`, `ldr`, `solar` and `hall`. |
| `ext_seq.rs` | Flip-flop and latch units (`gate` variants `ff_d`, `ff_jk`, `latch_d`) and the `multi` equivalent of several units in one package. |
| `ext_ssr.rs` | `ssr`: LED input with hysteresis and MOSFET, triac and photoMOS outputs. |
| `ext_switch.rs` | `sw`: every variant routes the right contacts, live clicks and momentary push. |
| `ext_thermal.rs` | `fuse`, `pptc`, `ntc`, `ptc`, `rtd` and `tcouple` against hand calculations. |
| `ext_usb_uart.rs` | `chip:usb_uart`: UART frames, the console as the USB side, DTR and RTS outputs and the 3.3 V regulator. |
| `f13_uc384x_latch.rs` | The `uc384x` PWM latch is set by the oscillator pulse and reset by the current comparator, as the vendor model and datasheet do. |
| `f5_live_fixes.rs` | Live engine fixes: first step from the set maximum step, the step after a value edit, the LDO's source and sink split and the note for unused Setup options. |
| `f9_uc384x.rs` | The `uc384x` controller against the RC oscillator, the current-sense threshold and the UVLO thresholds. |
| `failure.rs` | Failure analysis stage 1 (E2): the failure-mode table and its shares, every fault transform, and the single-fault runner's severities, JSON/CSV and same-seed rows. |
| `fmea_interval.rs` | Failure analysis stage 3 (E4b), the input bracket: `rateSpread` 1 is off and byte-identical to no argument, the low/high figures of one part, two in series, the x1.2 factor and the worked structure at its declared temperature, the nominal figure fixed, the bad-factor refusal and the "input bracket, never a confidence interval" wording. |
| `fmea_temperature.rs` | Failure analysis stage 3 (E4b), the Arrhenius factor: the closed form and exactly 1 at the 40 C reference, the two class activation energies at 25/55/85/105/-40 C, the 20 kinds' `Ea` and the own-estimate source rule, the part-temperature precedence, the accelerated part and CSV figures, the -273..1000 C refusal and the fault rows unchanged by the estimate's temperature. |
| `fmea_worked_example.rs` | The worked example of the failure estimate, `examples/power-management/high-side-shunt-failure-estimate.bsc`: the hand calculation of its mission figure (Arrhenius at 55 C, the counted shares, the parallel shunt pair, the series figure, the input bracket and the Birnbaum importances) against the engine at 1e-12, the CSV contract (23 columns in the documented order, `cascade` 19, `birnbaum` 20, `importanceRank` 21 and `pFail` 22 the last, one line per fault and measurement, the per-row fractions and the exactly 1 at the 40 C reference), the rows that decide the counted shares (the IC never moves the load current, the load short's cascade opens both shunts), and the ngspice check: every power-path fault applied and exported, its deck's `.op` compared with the engine on the same circuit. |
| `four.rs` | P2: `.four` (ngspice Fourier analysis) on the shared Fourier core: signal and window picking, the table shape, a bad option as one diagnostic, and the `verification/circuits` runs against W43's ngspice-47 tables. |
| `four_thd.rs` | The THD closed forms and engine fixtures behind the `thd`/`thdn` measurements: a polynomial's exact harmonics, a hard-clipped sine's Fourier series, a linear RC and op-amp follower at the numeric floor, the 1/5/50-period lock, the overdrive example against ngspice's stored `.four` value, percent as the default unit, the dB unit and its limit, and the THD+N band. |
| `fx1_final.rs` | Engine regressions found by bug hunters and fixed together. |
| `fx2_inamp_newton.rs` | The `inamp` at plus and minus 5 V meets its own step equations because its target row has an exact Jacobian. |
| `fx3_device_derivs.rs` | Device derivatives and charges against the device's own DC curve, including the BJT's quasi-saturation charges. |
| `fx4_device_derivs.rs` | The BJT's bias-dependent base resistance has its derivative in the matrix, so the small-signal gain matches the DC sweep. |
| `gear2.rs` | Gear-2 integration: second order, less damping than backward Euler, and the trapezoidal rule untouched. |
| `generic_astable_live.rs` | An astable multivibrator of generic transistors runs in the live view without Newton cycling. |
| `golden_values.rs` | The engine reader of value text (`parse_value`, `parse_rkm`, `part_value`) reads every text in `tests/fixtures/values.json` to the same number as the UI reader. |
| `parity_sources.rs` | Audit item 1.6: `devices/sources.rs` `Wave` gives every [time, value] sample of `tests/fixtures/parity-sources.json` (SIN, PULSE, square, function generator, EXP, SFFM, AM, PWL), the file the UI copy is checked against too. |
| `parity_measure.rs` | Audit item 1.6: `measure.rs` gives the value, unit and verdict of every measurement in `tests/fixtures/parity-measure.json` (closed-form waveforms), the file the UI copy is checked against too. |
| `parity_hier.rs` | Audit item 1.6: `hier.rs` flattening and the netlister give the nets of every document in `tests/fixtures/parity-hier.json`, the file the editor's flatten and topology are checked against too. |
| `graphics_entries.rs` | A graphics entry needs a `kind` and an `[x, y]` position, as the app's editor reads it. |
| `hb_newton_walk.rs` | A transient failure that ngspice does not have: a Darlington pair cut off at once when a switch opens. |
| `hh_dc_sweep_lowpass.rs` | A DC sweep point of a regulator is its operating point, with the input low-pass in steady state. |
| `hh_selfheat_ambient.rs` | The ambient of a self-heating IC block without `tamb` or `temp` is its own default device temperature. |
| `hh_timestep_names.rs` | A transient that crawls because Newton keeps failing at one part names that part in the error. |
| `hier.rs` | Hierarchy, power flags and global labels, per the connectivity rules in `docs/SYMBOLS.md`. |
| `hl_live_hunt.rs` | Regressions for findings in the live engine. |
| `hu2_identity.rs` | The live view at Simulate's step gives Simulate's numbers to the last bit, on a set of circuits. |
| `hunt_hk.rs` | Engine regressions found against closed forms. |
| `ic3_param_edges.rs` | The causes of the red `ext_param_edges` cases one by one: a gas sensor curve with no finite Rs and a crystal with cm at or above c0 + cl are refused, a live gas edit keeps the variant curve, an ldo with IN and OUT on the same edge and an inamp at gbw 1 PHz step normally. |
| `ics.rs` | Analog IC macromodels: op-amp, comparator with hysteresis, reference, LDO, buck, 555, logic gates, flip-flop, counter, `pwmgen` and `ctrl`. |
| `importance.rs` | Failure analysis stage 3 (E4b), Birnbaum importance: the series/parallel/k-of-n and series-of-blocks closed forms, the +-1 % numeric-derivative check, ranking and ties, the two CSV columns before `pFail`, the zero-rate part, the no mission-time case and same-seed determinism on 1 and 6 threads. |
| `iso_ground.rs` | Isolated grounds: a `gnd` part with a `net` name is its own domain, tied to the main ground only through its isolation barrier. |
| `iso_parts.rs` | Isolating parts with two grounds: the isolated DC/DC and the isolated gate driver. |
| `jump_breakpoint.rs` | The jump step with a breakpoint inside it must not step past a stop breakpoint. |
| `kcl.rs` | KCL at every approximate-class part: pin currents sum to zero and unpowered blocks draw nothing from their input. |
| `ld1_ldo_model.rs` | The regulator model against its documentation, ngspice on the export and datasheet behaviour: PSRR in AC, EN of `ldo`. |
| `ld1_pid_op.rs` | The `pid` block's operating point is the loop's steady state. |
| `leakage_node.rs` | `W_LEAKAGE_NODE`: a node whose operating point is set by leakage only. |
| `led_tempco.rs` | An LED's forward voltage falls with temperature at the datasheet rate for its colour. |
| `live.rs` | The live engine runs a bridge rectifier and the verify circuits, with ignored benchmarks. |
| `live_edit.rs` | `set_param` in place, rejection of bad values, `edit` keeping capacitor voltage, errors during a run, step budget and reset, digital trace and log. |
| `live_edit_module.rs` | A topology edit that moves parts into a module retries the first step from the document's own start when the carried guess is singular. |
| `live_fuse_blown.rs` | A blown fuse stays open through an edit of any other value, and closes on Replace or when 'Starts blown' is taken off. |
| `live_keep.rs` | A capacitor edited while the live view runs keeps its voltage and an inductor keeps its current, for typed, set and dragged values. |
| `live_keep_x.rs` | The same keep-on-edit rule for a capacitor with a bias curve, ESL or leakage and an inductor with a saturation curve. |
| `live_logic_watch.rs` | Nets on the logic analyzer are thresholded on every engine step, so every edge is caught however coarse the scope rows are. |
| `live_phase.rs` | A frequency or period edited while running keeps a periodic source's phase. |
| `live_ramp.rs` | `Live::ramp_param`: a dragged slider turns the parameter linearly over simulated time. |
| `live_ramp_pulse.rs` | A dragged duty on a square wave must not slow the engine to a crawl. |
| `live_rebuild_keep.rs` | A capacitor that gets an ESR or ESL while running keeps the voltage it holds. |
| `live_sampler.rs` | Scope rows taken inside the step loop. |
| `live_sim_identity.rs` | The live view at Simulate's step gives Simulate's numbers bit for bit, every node voltage and two-pin current. |
| `mcu_arduino.rs` | The Arduino-style surface of the MCU language gives the same waveforms as its line-based equivalent. |
| `mcu_bus_waveforms.rs` | The MCU buses against independent references: CAN frame bits with CRC-15 and stuffing, UART, SPI mode 0, I2C and PWM. |
| `mcu_comp_pwm.rs` | MCU language: complementary PWM with dead time. |
| `mcu_debug.rs` | The MCU debugger (breakpoints, step, variables) in the live engine, and its cost with no breakpoint set. |
| `mcu_hunt3.rs` | The MCU language against real Arduino and C behaviour. |
| `mcu_lang.rs` | The MCU language on the `mcu` part: interpreter timing, pins with real electrical behaviour and peripherals. |
| `md1_network.rs` | A `multi` equivalent with internal nodes runs exactly as the same parts drawn flat, in DC, transient and AC. |
| `misc_devices.rs` | Pot, battery, fuse, sine current source, 8-pin op-amp, IGBT, power conservation, AC initial conditions and LED colour. |
| `mission.rs` | Failure analysis stage 3 (E4): the first-order probability over a mission time from the FMEA rows: the closed forms, the counted severities 2 and 3, a destructive row counted once, `fit: 0`, the no-rate and no-data cases, the series system figure and the mission-time probability JSON/CSV. |
| `models_a.rs` | The `models-a` types load and solve without `W_NO_MODEL` and meet datasheet numbers. |
| `mos_body_bias_fixed_nodes.rs` | A MOSFET with every terminal held by a source and a strong reverse body bias gives the ngspice currents. |
| `p17_hier.rs` | The hierarchical ngspice export (`src/export_hier.rs`) on the `circuits/p17/` fixtures: one `.subckt` per sheet definition and one `X` line per placement, two- and three-level nested sheets (embedded and from sheet files in subfolders), a global and a power flag inside a sheet as extra ports, two same-name sheets as `Stage` and `Stage_2`, the vendor-part and pin-shadows-global refusals, and the unchanged flat deck. |
| `p17_reference.rs` | The P17 reference comparison in ngspice (a separate binary because it loads the ngspice library and runs many decks): the flat deck and the `--hier` deck of every fixture, of the three-level fixtures (also at `.tran`, every sample) and of four multi-sheet examples plus one example's own transient are loaded into ngspice and every `V(...)`/`I(...)` vector must be bit-identical under the documented flat-to-hierarchical name map. The two refusal fixtures must refuse with their diagnostic. A loud skip without ngspice. |
| `p2_acmag.rs` | `ac_mag` and `ac_phase` on a source drive the AC analysis only, not noise, pole-zero or loop gain. |
| `p2_poly.rs` | POLY controlled sources against closed forms. |
| `p2_selfheat.rs` | Junction self-heating against hand calculations. |
| `p2_tolerance.rs` | Tolerance analysis over every part kind with a stated accuracy. |
| `p3_exports.rs` | VDMOS datasheet curve fits and the ngspice export of the comparator, 555 and 556, power blocks and extension networks. |
| `par_load.rs` | The parallel device load gives the bits of the serial load at any thread and block count. |
| `param_diags.rs` | Item 3.6 parameter diagnostics: a malformed parameter (transformer winding `par`, `cw` or `rev`, gate `tt`, subckt `equiv.p`, fsm `states`) must come back as an `E_PARAM` naming the part and the parameter through `load` / `op`, not be replaced by a default. A transformer with `par: 2` and `rev: [true]` still loads and runs. |
| `params_p1.rs` | Datasheet helpers: LED Vf at a test current and IV curve, MOSFET Rds(on) at a gate voltage, IGBT on-state slope, battery open-circuit curve. |
| `params_passive.rs` | Datasheet parameters of passives and sources: temperature coefficients, parasitics, leakage, bias and saturation curves, damping, source resistance. |
| `passive_parasitics.rs` | `cap` with `esl` and `ind` with `cp` and `rp`: impedance from AC against the closed-form network. |
| `power_flag_source.rs` | A power flag with a voltage is an ideal DC source from its net to ground, and conflicting voltages are errors. |
| `predictor.rs` | The Newton predictor: off by default and then the exact path, and within the measured bounds when on. |
| `pwl_repeat.rs` | `vpwl` time offset and repeat: values, breakpoints, a transient run, the parameter check and the SPICE export. |
| `readout_signals.rs` | Physical quantities of behavioural parts as `@ID[key]` signals in the transient, DC sweep and operating point, with units. |
| `record_cancel.rs` | Stop in the middle of a wide transient that records on a second thread ends at once and the next run is unchanged. |
| `record_thread.rs` | A wide transient recording on a second thread gives the same numbers as recording in place. |
| `review_core.rs` | Engine-core review regressions: live-edit state, analysis limits and export names. |
| `review_defaults.rs` | Every documented default in `docs/DEVICES_EXT.md` is what runs, and every accepted parameter does something. |
| `review_engine.rs` | The first point of `dc_sweep` and the cost of `Live::set_param`. |
| `review_export.rs` | Exported ngspice netlists of every shipped example are well formed: unique names, no NaN or infinity, plain node tokens. |
| `review_fuzz.rs` | Mutation fuzz over the shipped examples: odd input gives Diags, never a panic. |
| `review_kcl.rs` | Pin currents of every core device type obey KCL at their nets. |
| `review_newton.rs` | Newton edge cases for `ldo`, `crd`, `solenoid` and `reg`. |
| `review_perf.rs` | Time of the operating point and transient of a large generated resistor ladder. |
| `review_sim.rs` | Picked transient series and label rank with power flags. |
| `review_state.rs` | Behavioural device state carries across a topology edit while running. |
| `run_cancel.rs` | Progress and cancel of a batch transient and DC sweep. |
| `run_cancel_epoch.rs` | Cancel stops the runs going at that moment, not one that starts right after. |
| `run_progress_concurrent.rs` | Two runs at once keep their own progress. |
| `run_progress_owned.rs` | Runs of two owners at once: each reads its own progress and cancels only its own runs. |
| `selfheat_direct_temp.rs` | A self-heating part sets its junction temperature directly (`Device::set_temp`) with the same bits as a rebuild. |
| `semi_models.rs` | Every circuit in `tests/circuits/semi` solves and its operating point matches the recorded ngspice numbers in `golden.json`. |
| `sens.rs` | P2 part 2: `.sens` (DC sensitivity) by the adjoint method: closed forms, W43/W89's ngspice references, a whole-operating-point difference on every row, and the bad-output/limit diagnostics, on the fixtures in `circuits/p2/`. |
| `seq_logic.rs` | Sequential logic parts: truth tables, edges, asynchronous inputs, and their electrical model against the `dff`. |
| `sheet_paths.rs` | Where a sheet file is read from: inside the circuit's folder (subfolders included). A path with a drive, share or root, one that climbs out with `..`, and one through a link that leads out are refused and not read, and so is a sheet file over 64 MB. |
| `spice_names.rs` | A source written with ngspice's parameter names is read as BetterSPICE's, and a part that sets both is told which one is used. |
| `states_at_solution.rs` | The integration states of a converged transient step and of the operating point are the solution's: a current step into C and a diode against its closed form (second order in the step), and a diode with a diffusion charge that stays at its operating point. |
| `stress.rs` | Overstress warnings: each code with a circuit that triggers it and one that must not. |
| `structure.rs` | Failure analysis stage 3 (E4b), the declared reliability structure: parallel 2 and 3, 2-of-3, 3-of-5, a group in series with a single part, the two parallel groups with an unnamed part, the `pFail`/`pFailSeries` identity, the `sim.failure.structure` parser and its `E_PARAM` refusals, `fit: 0` in a parallel group and same-seed determinism. |
| `subckt.rs` | Generic subcircuit or IC: no model, vendor model, behavioural equivalent. |
| `temperature.rs` | The circuit temperature `sim.temp` against hand calculations with the SPICE temperature equations and datasheet tempcos. |
| `text_params.rs` | A text parameter such as a catalog id that looks like a number is not read as a number. |
| `tf.rs` | P2: `.tf` (DC transfer function): gain, input and output resistance from one LU factor of the operating point's matrix, against hand values and W43's ngspice-47 references. |
| `timer555_family.rs` | The 555 `family` key (bipolar or CMOS) and `tdelay`. |
| `tline.rs` | Transmission lines `tline` and `tline_diff`: reflections, DC, exact AC and modes. |
| `trap_guard.rs` | The trapezoidal ringing guard: a state that zig-zags gets a few Gear-2 steps, the note it gives and what it leaves alone. |
| `unknown_keys.rs` | A mistyped part parameter key is reported instead of ignored. |
| `v4_bsrc.rs` | The behavioural source `bsrc` against the engine's own linear parts, Kirchhoff's law and closed forms. |
| `v4_comparator.rs` | The comparator's open-drain output and its delay against overdrive. |
| `v7_signals.rs` | Signal sources against their definitions, every type and variation. |
| `validate_beta_f1.rs` | Validate and message checks: lone net labels, the `E_SINGULAR` advice, absurd model values and number formatting in messages. |
| `value_text.rs` | A part value stored as text is read as ngspice reads it: RKM values on R, C and L, first number and scale letter elsewhere. |
| `vfunc.rs` | Function generator sources (`vfunc`, `ifunc`): shapes, levels, duty, edges, phase and export. |
| `w2b_params.rs` | Datasheet parameters of the generic voltage reference, op-amp, comparator and regulator blocks, each against a hand calculation. |
| `wave_math.rs` | Waveform math (P1): `ddt`, `integ`, `avg`, `rms`, `db` and `xy` as signal functions on closed-form signals, on uniform and non-uniform grids, with units, nesting and one `E_PARAM` per bad expression. The contract of `src/wavemath.rs` (17 tests). |
| `wireseg.rs` | Plain wire: resistance and self-inductance from length, size, material and temperature. |
| `xfmr_wdg.rs` | `xfmr_wdg`: every number checked against a hand calculation, with the formulas in `docs/TRANSFORMER.md`. |
| `fixtures/` | Input files the engine tests read. |
| `it/` | The integration tests, one module per topic. |

## Folders

| Folder | What it holds |
|---|---|
| `circuits/` | Circuit files the tests load, with `semi/` (ngspice reference circuits and the recorded numbers), `hier/` (hierarchy cases) and `p2/` (the `.sens` fixtures: divider, difference output, VCCS, diode, op-amp and capacitor decks). |
| `common/` | Helpers shared by the test files: circuit builders, readers and the closeness checks (`close`, `close_rel`, `close_rel_floor`). |
| `data/` | Reference data the tests read (`cmc_real_parts.json`), and `faust/`. |
| `data/faust/` | Golden Faust texts at 44.1, 48, 96 and 192 kHz for a `dk`, a `sos` and a `wdf` example, written by `bspice export-faust`. Its README says how to regenerate them. |
| `faust_tools/` | `mod.rs`: where the Faust tests find the Faust compiler and `faustprobe` (`BSPICE_FAUST`, `BSPICE_FAUSTPROBE`, else the PATH) and the loud skip when they are missing. A module of `export_faust.rs` and `export_faust_dk.rs`. |
