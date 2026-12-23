# Gain amplifier benches and op-amp fits (`crates/bs-models/src/ic/`)

Support for `../ic.rs`. Op-amp subcircuits that are really gain blocks (instrumentation, difference, current-sense, fixed-gain and power amplifiers) cannot pass the follower test, so they get a bench of their own here. Test with `cargo test -p bs-models`.

## Files

| File | What it does |
|---|---|
| `gain.rs` | Passes a gain amplifier when its differential gain is finite, linear and the same from both inputs, and tells a differential pair from a part that follows one pin. `series_kind()` names the amplifiers the catalog files as `other`. |
| `discrete.rs` | Live-view fits of diodes, transistors, MOSFETs and JFETs from their bench figures, and the check of an engine part on the same figures (`Figures`). Tells an IGBT from a MOSFET by its current at half the drain voltage. |
| `opamp_fit.rs` | Live-view fits of op-amps and comparators: the error limits, the correction of every parameter from its own measurement, and the sentence that names the largest error. |
