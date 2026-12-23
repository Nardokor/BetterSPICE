# bs-engine examples (`crates/bs-engine/examples/`)

Command line programs built on `bs-engine` for looking into a circuit file: timing, sweeps over a folder of circuits, damaged-file fuzzing and printing the device tables. Run one with `cargo run --release -p bs-engine --example <name> -- <arguments>`. The usage line of each is in the first lines of its file. `ngcmp.py` is a Python script that drives the `verify` example against ngspice.

## Files

| File | What it does |
|---|---|
| `bj_specs.rs` | Prints the parameter ranges of every device type (`params::specs`) as JSON lines. |
| `bj_tran.rs` | Transient of one `.bsc` file at a chosen `reltol` and `abstol`. |
| `caps.rs` | Prints the engine capability list (device type to modelled variants) as JSON. |
| `cd_sweep.rs` | Runs the operating point and the circuit's own transient of every `.bsc` under the given folders and prints one JSON line each with the errors, convergence notes and stress warnings. |
| `ce_damage.rs` | Damaged-file sweep: corrupts a circuit file in many ways and runs `load`, `op`, a short `tran` and `ac`, reporting any panic, hang or non-finite result. |
| `ce_ring.rs` | Lists which circuit files get the `W_TRAP_RINGING` warning in their own transient settings. |
| `ce_tran.rs` | Transient of one `.bsc` at a chosen `reltol` with selected signals written as CSV. |
| `ch_ring.rs` | Decides whether a `W_TRAP_RINGING` flag is a real ring by running trapezoidal and Euler at the file's step and a quarter of it. |
| `dcprof.rs` | DC sweep cost per point: Newton iterations, method and time. |
| `editbench.rs` | Time of `Live::edit` on a big generated sheet. |
| `float_sweep.rs` | Lists the W_FLOATING_INPUT warnings of every example circuit. |
| `livebench.rs` | Live speed of every circuit under a folder: the fraction of real time reached, steps, microseconds per step and the share of rejected steps. |
| `measure_dump.rs` | Reads waveforms and measurement definitions as JSON on stdin and prints the results of `measure::eval_all`. |
| `mos_cap_cost.rs` | Steps, Newton iterations and CPU time of the live engine for one circuit with different MOSFET parameters, run in turn. |
| `netinfo.rs` | Prints the members of a named net with their part types. |
| `ngcmp.py` | Python script that compares `bs-engine` with the ngspice shared library for an operating point, transient or AC run, using the `verify` example. |
| `prof.rs` | Times the engine phases on a circuit. |
| `smoke.rs` | Loads every `.bsc` under a folder and runs the operating point and a short live run. |
| `verify.rs` | Runs a `.bsc` through `bs-engine` and prints the result and the ngspice deck as JSON, for `ngcmp.py`. |
