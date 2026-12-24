# Multi-pin equivalent fitters (`crates/bs-models/src/equiv_multi/`)

Each file fits one family of multi-pin vendor subcircuits to a part of the live engine. `../equiv_multi.rs` holds the
family registry (`families()`, `try_families()`, `try_model_families()`, `measure()`) and the bench rig (`PinRig`). The
vendor model is measured in ngspice and the mapping is accepted only when the engine part reproduces it. Run through
`bspice models equiv --family multi`, or as one stage of the automatic run `bspice models generic`. Test with
`cargo test -p bs-models`.

The short `how` a record shows in the live view is built with `HowText` in `../equiv_multi.rs` from four parts: the
source of the values, the key figures a user knows, the figures assumed where the source gives none, and what is not
modelled (`HowText::datasheet`, `.figure`, `.assumed`, `.not_modelled`, `.how()`; at most 240 characters, no "md",
"block", "residual", "facts", "usable typical", brackets or semicolons). The full text (rows, limits, residuals, pin
maps) stays in the record's `detail` and is not shown to users. `how_problems` checks a user text against the rule.

A family is one file that implements `Family` (`family.rs`): `name`, `applies(job, pins)`, `fit(job, rig, pins, why)` returning `EquivOut` with its error (`err`, `max`) and its limit (`limit`, `over_limit`), and `serves_models` for `.model` cards.
Add one line to `families()` in `../equiv_multi.rs` to plug it in.

## Files

| File | What it does |
|---|---|
| `family.rs` | The `Family` trait: applies, measures, fits, returns the record with its error and limit. `within()`. `yields_to_network()` for a family that fits a block (the exact vendor network is taken instead when it fits). `keeps_over_limit()` for the truth table, whose over-limit delay keeps the table as the functional block. |
| `builtin.rs` | The families that grew up in `../equiv_multi.rs`: vendor network, power MOSFET, logic gate (a gate with supply pins is recorded as the powered `_p` variant, so its threshold and levels follow the supply pins, with the family supply range in `detail`), wide gate, D flip-flop, sequential, counter, register, tri-state buffer, IGBT and the measured truth table. |
| `caps.rs` | `bspice models caps`: Ciss, Coss, Crss, gate resistance and gate charge of the fitted level 1 MOSFETs, measured on the vendor model and on the live part. |
| `caps_merge.rs` | `bspice models caps --merge` and `--undo`: those capacitances into the `model-params` of a copy of the catalogue, and out again. |
| `accurate.rs` | Accurate-only `.model` cards (MOS level 3, VDMOS, Gummel-Poon BJT) fitted from measured curves (`serves_models()`, the automatic run's accurate-only stage). |
| `comb.rs` | Combinational parts that are a pure function of up to 12 input pins, mapped onto the engine's truth-table unit: the measured table (`tt`, and `zt` for released outputs), the measured propagation delay `tpd` (every input stepped up and down, one delay within 20 % of every measured edge or under the absolute floor of 2 ns / 5 % of the family default, differing paths are fitted to the slowest, a table whose delay stays over the 20 % limit is kept as the functional block with `over_limit`, its measured and live delay in `how`) and the fitted edge time `tr`. The output-enable table. Also the single truth-table unit's fit. |
| `compset.rs` | Comparators with a threshold inside the part or two outputs: finds what switches each output, builds one engine comparator per output. |
| `detector.rs` | Voltage detectors (supervisors): detection and release thresholds, hysteresis, release delay (the detect delay is not modelled), push-pull or open-drain output and its sink resistance, mapped onto `supervisor` variant `reset`. |
| `encrypted.rs` | Datasheet-built live stand-ins for Cadence-encrypted models: gate drivers, TVS/ESD and diodes, references, power MOSFETs, tri-state buffer, load switches/eFuses, supervisors, linear regulators, converters, and nominal inductors from the Murata part-number code (`datasheet_families()`, never runs the vendor file, facts in `encrypted_facts.json`). |
| `encrypted/` | The part kinds of `encrypted.rs`, one file each, and their benches. |
| `encrypted/bench.rs` | The benches of the gate drivers, clamps, diodes, references, MOSFETs, buffer, load switches and supervisors of `encrypted.rs`: each datasheet figure measured on the finished record at its test condition and 25 C. |
| `encrypted/checked.json` | Per real part: the number of figures its record is checked on and its error ceiling. A test compares both. After a reviewed change take the new values from the `CHECKED` lines of the `equiv_multi::encrypted` tests. |
| `encrypted/mosfet.rs` | Two equal MOSFETs of `encrypted.rs` in one package, each on its own pins and measured at every drain lead. |
| `encrypted/ldo.rs` | The linear regulators of `encrypted.rs`: pin roles, the record around the `ldo` block, and a bench that measures each datasheet figure on the record in the live engine. |
| `encrypted/converter.rs` | The step-down, step-up and module converters of `encrypted.rs` on `buckic` and `boostic`, measured the same way. |
| `encrypted/detector.rs` | The voltage detectors of `encrypted.rs` with a sense pin and a delay capacitor pin: detect voltage, hysteresis, output and supply currents and delays, measured the same way. |
| `encrypted/efuse.rs` | The eFuses of `encrypted.rs` with several supply pins: current limit, slew, overvoltage lockout and supply current, measured the same way. |
| `fda.rs` | Fully differential amplifiers: reads the loop gain, common-mode pin, slew and swing of both outputs, builds a composite of engine parts and checks it in the live engine. |
| `gainamp.rs` | Instrumentation, difference, current-sense and other fixed-gain amplifiers: finds the reference, sense and gain-resistor pins by measurement, builds a composite of engine parts and checks it in the live engine. |
| `hsctl.rs` | External-FET power-path controllers: hot-swap / in-rush controllers (current-limit and VDS-comparator forms) and ideal-diode (ORing) controllers, measured on a labelled bench in ngspice and fitted to the `hsctl` block (gate charge current, gate clamp, current limit, enable / OFF threshold, power-good edge, forward drop and reverse block). |
| `igbt.rs` | IGBTs: finds collector, gate and emitter by measurement and fits `vth`, `kp` and `vce_sat` of the engine's `igbt` part. |
| `driver.rs` | Half-bridge gate drivers: the vendor's own network in a half bridge with a floating switch node, live against the vendor model in ngspice. Compares every edge and level of both gates. |
| `linear.rs` | Linear regulators: the vendor's own network in a regulator circuit, live against the vendor model in ngspice. Compares output and supply current through start, load step, supply step and dropout. |
| `magnetics.rs` | Coupled inductors and transmission lines: the vendor's own `R`/`C`/`L`/`K`/`T`/`O` network as the engine's `xfmr_wdg`, `ind_matrix`, `tline`, `ind`, `cap` and `res` parts, checked against the vendor model. |
| `magnetics/` | `flat.rs`: flattens a magnetics subcircuit element for element. |
| `digital_net.rs` | The digital cells of a vendor model (XSPICE `A` cards) as one `dnet` part of a network, written back for ngspice and checked on random input pulses against the live engine. |
| `supply.rs` | Supply pins, voltages and driven inputs by catalogue id for the powered check, from `data/supply-pins.tsv` |
| `drive.rs` | The driven check of parts with a control pin, from `data/drive-pins.tsv` |
| `network/` | The held bench of `network.rs` and its handling of unconnected parts. |
| `network/held.rs` | The held bench of `network.rs`: every pin against one reference pin, the others at fixed voltages, for vendor models without an operating point with open pins. |
| `network/supplied.rs` | The supplied bench of `network.rs`: an amplifier or another part with known supply pins on its supplies, every other pin swept, an amplifier also with its loop closed, when the vendor model has no single state with its supply pins open. |
| `network/islands.rs` | Leaves out the parts of a network that reach no pin and no ground. |
| `netprep.rs` | Vendor cards without a live part written as cards that have one, before `network.rs` reads the text: currents of any element, `ISWITCH` switches, current sources of time, lines given by frequency. |
| `mos_pair.rs` | Two power MOSFETs in one package, half bridge or dual, found by pin names, or by pin numbers after every other family: each one measured on the single MOSFET bench with the other held off, recorded as two units. |
| `network.rs` | Parts of any kind that are a network of engine primitives (dual diodes, bridges, ESD arrays, op-amp / regulator / reference / logic macromodels): flattens the vendor text element for element, runs the vendor model and the network side by side in ngspice (DC on every pin pair within 1 %, zero-bias AC within 2 %, a powered comparison of every pin voltage, the supply current and one AC point at the family's supply when the pin names give a supply and a ground pin, both inputs driven on an op-amp or comparator whose header or names give its pins, a transient where the model has a time function), times the live engine's operating points and transient steps, and keeps a network that misses its bench or its live step budget (`over_limit`) with the reason in `how`. |
| `opamp.rs` | Op-amps and comparators the device-class fit does not take: externally compensated op-amps (a capacitor on the pins the header names), current-feedback amplifiers (a record whose loop answers to the feedback resistor) and closed-loop buffers, both fitted on the follower response, and comparators. Limits and fits come from `ic/opamp_fit.rs`. |
| `openpins.rs` | The pins an op-amp, comparator or gain stage fit leaves open: read on the vendor model, a fit without a pin the circuit needs is refused, one that may stay open is named in the record. |
| `reg.rs` | Counters and shift registers, mapped onto the `cnt<N>` and `sr<N>` gate variants and checked on a random transient. A last-stage-only shift register with no parallel data pins has its length (8, 16, 4 or 2 stages) chosen by the bench. |
| `proof.rs` | Which circuit a part has to pass in before it runs live: a converter, a half bridge or a regulator circuit. A part one of them fits is never live by a check between its pins. A switching part that none of them fits has "Not compared in a converter." in its text. |
| `regulators.rs` | Linear regulators (fixed, negative, enable, adjustable) and voltage references: measures the vendor model on line, load, dropout, PSRR and enable benches and fits the engine's `ldo` / `reg` (`ref`) / `vref` blocks. |
| `retext.rs` | Rebuilds the user text of a stored live record from the record itself. |
| `seq.rs` | Flip-flops, latches and multi-unit packages, mapped onto the sequential gate units. A J or K input that acts inverted under a plain pin name is found by trying both polarities. Unit numbers between a letter and a bar suffix (`Q1B`) and leading `_` active-low names (`_CLR`, `_Q1`) are read. |
| `switch.rs` | Load switches, protected switches (e-fuses) and power muxes: on-resistance, enable threshold and hysteresis (or the high-side gate threshold above VIN for a half-bridge power stage), rise time and current limit (`ilim`, or `k_ilim / R_ILIM` on an e-fuse with an ILIM pin), mapped onto `loadsw` / `efuse`; gate-input power stages also report the low-side on-resistance. |
| `switcher.rs` | Switching regulators with an internal switch: the vendor's own network in a buck or boost converter, live against the vendor model in ngspice. Compares output, ripple, frequency and a load step. |
| `thyristor.rs` | AC switches of the ACS and ACST series: trigger current per quadrant, on-state, holding current and breakover voltage, recorded as a `triac`. |
| `timer.rs` | 555 timers: fits the astable frequency and duty from the vendor model's own RC bench and records the engine's `timer555` unit (a dual 556 as two units in a `multi` record). |
