# Multi-pin equivalent fitters (`crates/bs-models/src/equiv_multi/`)

Each file fits one family of multi-pin vendor subcircuits to a part of the live engine. `../equiv_multi.rs` holds the
family registry (`families()`, `try_families()`, `try_model_families()`, `measure()`) and the bench rig (`PinRig`); the
vendor model is measured in ngspice and the mapping is accepted only when the engine part reproduces it. Run through
`bspice models equiv --family multi`, or as one stage of the automatic run `bspice models generic`. Test with
`cargo test -p bs-models`.

A family is one file that implements `Family` (`family.rs`): `name`, `applies(job, pins)`, `fit(job, rig, pins, why)` returning `EquivOut` with its error (`err`, `max`) and its limit (`limit`, `over_limit`), and `serves_models` for `.model` cards.
Add one line to `families()` in `../equiv_multi.rs` to plug it in.

## Files

| File | What it does |
|---|---|
| `family.rs` | The `Family` trait: applies, measures, fits, returns the record with its error and limit; `within()`. |
| `builtin.rs` | The families that grew up in `../equiv_multi.rs`: vendor network, power MOSFET, logic gate, wide gate, D flip-flop, sequential, counter, register, tri-state buffer, IGBT and the measured truth table. |
| `comb.rs` | Combinational parts that are a pure function of up to 12 input pins, mapped onto the engine's truth-table unit. |
| `igbt.rs` | IGBTs: finds collector, gate and emitter by measurement and fits `vth`, `kp` and `vce_sat` of the engine's `igbt` part. |
| `network.rs` | Parts that are a network of engine primitives (dual diodes, bridges, ESD arrays): flattens the vendor text element for element. |
| `reg.rs` | Counters and shift registers, mapped onto the `cnt<N>` and `sr<N>` gate variants and checked on a random transient. |
| `seq.rs` | Flip-flops, latches and multi-unit packages, mapped onto the sequential gate units. |
