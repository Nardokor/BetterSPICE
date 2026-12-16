# Multi-pin equivalent fitters (`crates/bs-models/src/equiv_multi/`)

Each file fits one family of multi-pin vendor subcircuits to a part of the live engine. `../equiv_multi.rs` holds the
family registry (`families()`, `try_families()`, `try_model_families()`, `measure()`) and the bench rig (`PinRig`); the
vendor model is measured in ngspice and the mapping is accepted only when the engine part reproduces it. Run through
`bspice models equiv --family multi`, or as one stage of the automatic run `bspice models generic`. Test with
`cargo test -p bs-models`.

The short `how` a record shows in the live view is built with `HowText` in `../equiv_multi.rs` from four parts: the
source of the values, the key figures a user knows, the figures assumed where the source gives none, and what is not
modelled (`HowText::datasheet`, `.figure`, `.assumed`, `.not_modelled`, `.how()`; at most 240 characters, no "md",
"block", "residual", "facts", "usable typical", brackets or semicolons). The full text (rows, limits, residuals, pin
maps) stays in the record's `detail` and is not shown to users; `how_problems` checks a user text against the rule.

A family is one file that implements `Family` (`family.rs`): `name`, `applies(job, pins)`, `fit(job, rig, pins, why)` returning `EquivOut` with its error (`err`, `max`) and its limit (`limit`, `over_limit`), and `serves_models` for `.model` cards.
Add one line to `families()` in `../equiv_multi.rs` to plug it in.

## Files

| File | What it does |
|---|---|
| `family.rs` | The `Family` trait: applies, measures, fits, returns the record with its error and limit; `within()`. |
| `builtin.rs` | The families that grew up in `../equiv_multi.rs`: vendor network, power MOSFET, logic gate, wide gate, D flip-flop, sequential, counter, register, tri-state buffer, IGBT and the measured truth table. |
| `accurate.rs` | Accurate-only `.model` cards (MOS level 3, VDMOS, Gummel-Poon BJT) fitted from measured curves (`serves_models()`, the automatic run's accurate-only stage). |
| `comb.rs` | Combinational parts that are a pure function of up to 12 input pins, mapped onto the engine's truth-table unit. |
| `detector.rs` | Voltage detectors (supervisors): detection and release thresholds, hysteresis, release delay (the detect delay is not modelled), push-pull or open-drain output and its sink resistance, mapped onto `supervisor` variant `reset`. |
| `encrypted.rs` | Datasheet-built live stand-ins for Cadence-encrypted models: gate drivers, TVS/ESD and diodes, references, power MOSFETs, tri-state buffer, load switches/eFuses, supervisors, LDOs, and nominal inductors from the Murata part-number code (`datasheet_families()`, never runs the vendor file; facts in `encrypted_facts.json`). |
| `igbt.rs` | IGBTs: finds collector, gate and emitter by measurement and fits `vth`, `kp` and `vce_sat` of the engine's `igbt` part. |
| `magnetics.rs` | Coupled inductors and transmission lines: the vendor's own `R`/`C`/`L`/`K`/`T`/`O` network as the engine's `xfmr_wdg`, `ind_matrix`, `tline`, `ind`, `cap` and `res` parts, checked against the vendor model. |
| `network.rs` | Parts of any kind that are a network of engine primitives (dual diodes, bridges, ESD arrays, op-amp / regulator / reference / logic macromodels): flattens the vendor text element for element, runs the vendor model and the network side by side in ngspice (DC on every pin pair within 1 %, zero-bias AC within 2 %, a powered comparison of every pin voltage, the supply current and one AC point at the family's supply when the pin names give a supply and a ground pin, a transient where the model has a time function), times the live engine's operating points and transient steps, and keeps a network that misses its bench or its live step budget (`over_limit`) with the reason in `how`. |
| `reg.rs` | Counters and shift registers, mapped onto the `cnt<N>` and `sr<N>` gate variants and checked on a random transient. |
| `regulators.rs` | Linear regulators (fixed, negative, enable, adjustable) and voltage references: measures the vendor model on line, load, dropout, PSRR and enable benches and fits the engine's `ldo` / `reg` (`ref`) / `vref` blocks. |
| `seq.rs` | Flip-flops, latches and multi-unit packages, mapped onto the sequential gate units. |
| `switch.rs` | Load switches, protected switches (e-fuses) and power muxes: on-resistance, enable threshold and hysteresis (or the high-side gate threshold above VIN for a half-bridge power stage), rise time and current limit (`ilim`, or `k_ilim / R_ILIM` on an e-fuse with an ILIM pin), mapped onto `loadsw` / `efuse`; gate-input power stages also report the low-side on-resistance. |
