# Model pipeline developer programs (`crates/bs-models/examples/`)

Small programs built on the `bs-models` library for debugging the model pipeline. They are not part of the shipped app. Run one with `cargo run -p bs-models --example <name> -- <arguments>`.

## Files

| File | What it does |
|---|---|
| `ce_damage_models.rs` | Damages the bytes of vendor library files in rounds (cut, flipped bytes, NULs, dropped lines) and feeds them to the parser and converter to find panics. |
| `live_start.rs` | Checks that stored multi-pin records start in the live engine with the rescue paths off. |
| `ngprobe.rs` | Runs a netlist file in ngspice in native or `ltpsa` compat mode and prints the vectors you name. |
| `p4_uc3843.rs` | Runs Simulate in accurate mode on a `.bsc` file and prints the time, the diagnostics and the end of the final netlist. |
| `hsctl_run.rs` | Runs the hot-swap and ideal-diode controller family on catalog parts and writes one JSON line per part. |
| `psprun.rs` | Runs one hand-written `.cir` file through an invisible PSpice batch run, stopping when the listing stops growing (Windows only). |
| `scan.rs` | Checks parser coverage over the catalog: every entry must be found at its file and line. |
| `accurate_fit.rs` | Measures and fits the accurate-only transistor `.model` cards and prints the per-card errors and headline figures (`--catalog`, `--id` or `--mpn`/`--kind` or `--ids`). |
