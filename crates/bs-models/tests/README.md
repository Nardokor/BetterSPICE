# Model pipeline tests (`crates/bs-models/tests/`)

Integration tests for `bs-models`. Most of them reduce a construct that broke a catalog entry to a few lines and check that the converted deck runs in ngspice and gives the vendor model's value. Tests that need ngspice, PSpice or a vendor library skip themselves with a SKIPPED line when it is not installed (`bs_ngspice::require_ngspice!()`), and fail instead under `BS_REQUIRE_ALL=1`. Run all with `cargo test -p bs-models`.

## Files

| File | What it checks |
|---|---|
| `accurate_big.rs` | Accurate-mode Simulate of a big vendor-model circuit saves only the circuit's own nets and branch currents. Ignored by default. |
| `accurate_cancel.rs` | Cancelling an accurate-mode run stops it with "Simulation cancelled." and the next run works. |
| `accurate_converge.rs` | A transient that stops with "timestep too small" is re-run once with ngspice's standard convergence aids and reports the retry. |
| `accurate_converted.rs` | Simulate runs models whose raw text ngspice rejects but whose converted deck runs, including power MOSFETs with thermal pins. |
| `bench_fit.rs` | Device-class benches fit the part: MOSFET subcircuits, polarity, `BV=0` diodes, regulators by pin name. |
| `conv_dialect.rs` | Each dialect construct that broke a catalog entry converts to ngspice-native text and keeps its meaning. |
| `mos_level.rs` | BSIM3v3 MOSFET cards numbered LEVEL=7, 8 or 49 run as BSIM3v3 in every ngspice mode. |
| `conv_network.rs` | Dialect forms inside vendor networks (time derivatives, bracket groups in model cards) convert and keep their meaning. |
| `named_files.rs` | A model file on another computer, named by a circuit or a model text, is not looked up. Files on this PC are read as before. |
| `net_cards.rs` | Vendor cards written as cards with a live part, and the held bench: each through the whole network worker. |
| `digital.rs` | PSpice U-devices and LTspice A-devices convert to XSPICE and follow truth tables, edges, delays and output levels. |
| `f12_ota_srflop.rs` | LTspice OTA and SRFLOP A-devices as written for ngspice match the documented device equations. |
| `f20_laplace.rs` | PSpice LAPLACE sources as written for ngspice match closed forms such as a first-order step response. |
| `f21_vendor_deck.rs` | Two vendor libraries with clashing helper names run in one deck, and operating points use the transient fallback. |
| `f22_ti_convergence.rs` | TI macromodels that Newton iteration cannot start get an operating point, and the converter's switch law holds. |
| `fuzz.rs` | Mutation fuzz of parse, closure and convert on damaged samples. Nothing may panic or hang. |
| `fx1_lib_sections.rs` | `.lib "file" SECTION` reads only that section of the file. |
| `fx4_vendor_crash.rs` | A counter model whose state file path made ngspice crash, and a model whose raw text makes ngspice exit, no longer crash the process. |
| `generic_run.rs` | `bspice models generic` on a planted catalog of 50 models with three planted faults. |
| `implicit_lib.rs` | Models in LTspice's standard library folder are found without an `.include`. |
| `kind_fit.rs` | Parts that only needed a wider bench (electrical pin search, depletion mode) are classified as what they are. |
| `lib_resolve.rs` | A `.lib` path from the model library is relative to its catalog source root, not to the circuit file. |
| `parse2.rs` | Parse and conversion fixes for catalog entries whose converted deck ngspice still rejected. |
| `loss_model_ngspice.rs` | A part with its loss model on runs as the same ideal switch in ngspice. |
| `supply_current_ngspice.rs` | What an output sources comes out of the supply pin in the live engine and in the exported netlist, and the pin currents add up to 0: regulators, op-amp, comparator, 555. |
| `power_flag_ngspice.rs` | A power flag with a voltage exports as a voltage source and gives the same operating point in ngspice. |
| `pspice.rs` | A Cadence-encrypted TI model runs through PSpice and returns the ngspice result shape. Skipped without PSpice. |
| `pspice_start_fail.rs` | A PSpice run that cannot start leaves no work folder in the temp folder. |
| `resolve_deps.rs` | The dependency resolver finds missing models in the documented order and never takes part-local placeholder names. |
| `logic_catalog.rs` | Catalogue logic parts that need the raw model text or a 5 V bench still get their block. |
| `figure_limits.rs` | A simple fit with one wrong figure does not run live, an IGBT behind a MOSFET's bench is no MOSFET, and a depletion MOSFET keeps the sign of its threshold. |
| `odd_terminals.rs` | One-pin parts, a diode with temperature pins, an inverter without supply pins and a grounded digital output are measured and run live. |
| `seq_ngspice.rs` | The engine's flip-flop and latch parts match ngspice XSPICE primitives on the same random stimulus. |
| `table_smoothing.rs` | PSpice `TABLE` sources read exactly in Simulate, without ngspice's rounding of the corners. |
| `unit_letters.rs` | A number followed by ampere unit letters in vendor text reads as PSpice reads it. |

## Folders

| Folder | What it holds |
|---|---|
| `fixtures/` | Small model libraries (`bench/ic.lib`, `kinds.lib`, `power_mos.lib`) used by the bench tests. |
| `w3f_exit_handler.rs` | A deck that calls the ngspice exit handler is flagged fatal, so the worker restarts before the next model. |
| `w3f_store.rs` | `equiv --force` keeps a stored fit until a real result replaces it, and an unreadable shard stops equiv and validate instead of being overwritten. |
| `accurate_fit.rs` | Accurate-only transistor `.model` cards: discrete size from the instance line, process cards over six W/L sizes, the plausibility gate, model-params records and the live operating point proof. |
