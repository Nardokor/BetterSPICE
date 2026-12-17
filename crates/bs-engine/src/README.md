# bs-engine source (`crates/bs-engine/src/`)

`lib.rs` declares the modules and the loading functions (`parse`, `from_file`, `load`, `load_path`, `validate`). The flow for a run is: `circuit.rs` parses the file and builds nets, `hier.rs` flattens sheets and global names, `checks.rs` finds problems before a matrix exists, `devices/` builds the device models, `engine.rs` solves, and `analysis.rs` runs the batch analyses on top. The live view uses `live.rs` over the same `Engine`. Everything numeric goes through `math.rs`, and `matrix.rs` holds the sparse solver.

## Files

| File | What it does |
|---|---|
| `analysis.rs` | The batch analyses of Simulate: `op`, `tran`, `ac`, `dc_sweep`, the options (`SimOptions`, `Method`), progress and cancel state, the trapezoidal ringing guard and result recording. The engine of a run is built on the circuit's load-time check verdict (`Circuit::checked`): a circuit the loader checked is not checked again. |
| `autostep.rs` | Chooses the transient's maximum step from the circuit when a run gives none, by the same rule as the app's Auto step. |
| `checks.rs` | Pre-solve checks that give exact diagnostics (no ground, floating nets, voltage source loops, bad parameters) before any matrix is built. |
| `circuit.rs` | The `.bsc` file model (`BscFile`, `Part`, `Circuit`) and the geometric net list: pins and wire ends on the same grid point form one net. `Circuit::checked` records that the loader ran the pre-solve checks and found no errors. |
| `device.rs` | The `Device` trait: stamps, states, breakpoints, events, pin currents, readouts and the life cycle of a model. |
| `diag.rs` | `Diag`: one problem with a code, a direct message and a fix, and the code list. |
| `doctor.rs` | The convergence doctor: retries a run that failed with a fixed ladder of settings and reports the one that worked. |
| `engine.rs` | The MNA core: unknowns, Newton iteration, the operating point (gmin and source stepping) and the adaptive transient with LTE control, breakpoints and event location. The per-unknown names a diagnostic prints are built when it asks (`Engine::unk_name`). A part's pin names come from the declared table for a type with a fixed pin list. |
| `export.rs` | ngspice netlist export (`to_spice`) with every parameter written explicitly, used by verification. |
| `export_faust.rs` | Faust export of an audio circuit (`to_faust`, `bspice export-faust`): the inputs, outputs and controls it takes, the limits it checks (the sample rates, the oversampling and the size of one `dk` export), the choice of method, and the `sos` method (the small-signal transfer from each input to each output as second-order sections), contract in `docs/FAUST_EXPORT.md`. |
| `export_faust/` | The `dk` method of the Faust export (the circuit with its distortion, live pots and resistors) and `bspice verify-faust`. |
| `export_ext.rs` | ngspice export of the extension parts that are plain networks: supercapacitor, feed-through capacitor, ferrite bead, crystals and resonators, varistor. |
| `export_hier.rs` | Hierarchical ngspice export (`to_spice_hier`): one `.subckt` per distinct sheet content, one `X` line per placement, a global label or power flag used inside a sheet as an extra port, and no analysis line or `.end`. Refuses a vendor (`subckt`) part and a sheet pin that shadows a global. |
| `export_ics.rs` | ngspice export of the comparator, the 555 and 556 timers and the `reg` power block. |
| `export_logic.rs` | ngspice export of the behavioural logic parts as XSPICE digital primitives between bridges. |
| `failure_modes.rs` | The failure-mode table (`../data/failure-modes.json`, embedded and validated), the overstress table stage 2 uses (the failure mode a destroyed part takes per kind, variant and rating key, each with a source, a part's own `overstress` note overrides it), the Arrhenius table stage 3 uses (the fit reference temperature 40 C and the activation energy per kind, each an own estimate with its source, `ea_for` and `reference_c`), and the nine fault transforms on a copy of the circuit: open, short, pin open/short, drift, stuck high/low, leak, ESR up. |
| `fmea.rs` | The failure analysis: stage 1 runs the nominal analysis and then one run per failure mode of every part, with severity 0/1/2 from the measurements, 4 for a run that could not be judged, the unsupported bucket for a mode the part cannot carry, and the tool JSON/CSV. Stage 2 derates each faulted circuit with `stress::derate`, applies the overstress mode of every part the fault destroyed, runs again up to `maxDepth` steps (severity 3, `cascade`, `W_CASCADE_DEPTH` on a chain cut at the limit), and judges the row on the last circuit of the chain. Stage 3 (with `missionHours`) builds the probability block from the same rows: the declared `structure`, the mission `temperature`, the `rateSpread` input bracket, the ranked Birnbaum importance, and the refusals (a part outside the circuit or without data/rate, a bad temperature or spread). |
| `four.rs` | The Fourier analysis (`.four`): runs the transient (or takes one), picks the signal out of its `Waves` and hands the samples to the engine's one period-locked core (`fourier::four`). The plan that sizes the default transient. The result also carries the window's `dc`/`rms`. |
| `fourier.rs` | The one Fourier core: FFT, windows, spectrum and THD (moved from `bs-verify`), and `four`, the last whole periods on a uniform grid with the direct harmonic sum, THD and the window's `dc`/`rms` (used by the THD+N measurement). The WASM `fourier(...)` export calls it. |
| `hier.rs` | Hierarchy and global names: flattens sheets, ports, power flags and labels into one flat circuit. |
| `lib.rs` | Crate root: module list, public re-exports and the load functions. |
| `live.rs` | `Live`, the stepping engine of the live view: advance, edits that keep state, parameter changes and ramps, the sampler and the logic analyzer feed. It takes the integration method of the circuit's Setup (`trap`, `gear` or `be`), as Simulate does. A Setup gmin is still Simulate's alone and raises the `W_LIVE_SETUP` note. |
| `loopgain.rs` | Loop gain and stability margins by Tian double injection: loop gain, crossover, phase margin and gain margin. |
| `math.rs` | One math library for every build: the `CrMath` methods call correctly rounded functions so all platforms give the same bits. A source scan test refuses the std float methods (`.exp(`, `.powi(`, `f64::sin(` and the rest) in `src/`, the test modules included, so tests use plain arithmetic there (`1.0 / 1048576.0` for `2f64.powi(-20)`). |
| `matrix.rs` | The MNA matrix pattern with handles into a flat value array, and the dense and sparse LU solvers. The sparse LU's symbolic fill is a mark-and-worklist closure over a stamp array and emits the same `rowptr`/`cols`/`diag` as the old `BTreeSet` fill, which is kept in the tests as the reference it must match element for element. On the 4 097-unknown mesh the fill fell from 34.41 ms to 5.30 ms (6.50x) and on the 10 001-unknown mesh from 166.15 ms to 17.11 ms (9.71x). The whole `bspice op` gained 1.095x and 1.137x, the load and the JSON being most of the rest. A prototype that also put the pick on flat arrays measured the whole ordering 2.38x faster on the 4 097-unknown mesh (238.5 ms to 100.1 ms) with byte-identical output. The pick change is not in this build. |
| `measure.rs` | Named measurements with pass and fail limits (rise time, overshoot, settling, ripple, efficiency, phase margin, THD and THD+N) evaluated on a finished run. The `thd`/`thdn` arms call the Fourier core, add the `W_FOUR_WINDOW`/`W_FOUR_STEP` guards and compute the transient an absent stop or step needs (`fourier_need`). |
| `noise.rs` | Small-signal noise analysis like ngspice `.noise`: output and input-referred noise and each part's share. |
| `num.rs` | Numeric helpers: a scalar trait for the real and complex solvers, a small complex type and smooth functions so Newton never sees a kink. |
| `par.rs` | Parallel device loading inside one Newton iteration with the same bits as the serial load. |
| `params.rs` | The device type table: pin names (`pin_names`), parameter ranges (`specs`), and the ngspice source parameter aliases. |
| `pin_roles.rs` | Pin roles for the floating-input check: the inputs that must not float and the open-drain outputs of each part. |
| `probability.rs` | The first-order failure probability over a mission time (stage 3): the counted rate per part, `1 - exp(-lambda x T x 1e-9)`, the Arrhenius factor (`exp((Ea/k)(1/T_ref - 1/T))`, Ea by kind from the `.json`, reference 40 C), the declared reliability structure (parallel and k-of-n groups in series with the unnamed parts, the Poisson-binomial tail), the declared input bracket (`rateSpread`: every rate at `/spread` and `x spread`, never a confidence interval), the Birnbaum importance `dP/dp` ranked per part, and the `probability` JSON block. |
| `pz.rs` | Pole-zero analysis like ngspice `.pz`, by shift and invert on the pencil G + sC. |
| `readouts.rs` | A part's readouts (motor speed, relay armature, thermistor temperature) as signals named `@ID[key]`, with their units. |
| `sens.rs` | The DC sensitivity analysis (ngspice `.sens`): one output at the operating point against every numeric part parameter, by the adjoint solve of the small-signal matrix (`SensResult`, `SensRow`, the `W_SENS` diagnostic for a row the model cannot perturb). |
| `spice_aliases.json` | The table of ngspice source parameter names (`PULSE`, `SIN`, `SFFM`, `AM`) read as BetterSPICE keys, the same table as in `params.rs` and the UI. |
| `stress.rs` | Overstress warnings computed from a finished solution: a part over its rating, and a diode straight across a voltage source. Also the derating report (`DeratingState`, `DeratingRow`, `DeratingSummary`, `derate`): every non-ground part against each rating its kind carries, the worst peak as a percent, PASS / DERATE / SMOKE at a derating limit, and the parts with no rating or not checked. |
| `temperature.rs` | The circuit temperature `sim.temp`: applies one temperature to every part whose model depends on it. |
| `tf.rs` | The DC transfer function (`.tf`): gain, input and output resistance and the DC output at the operating point, from one LU of the linearised circuit. |
| `threads.rs` | The thread count for independent work (verify suites, folder runs, parameter steps): the Threads setting, `BSPICE_THREADS` and Auto. |
| `tolerance.rs` | Tolerance analysis: Monte Carlo and worst case on part tolerances. |
| `types.rs` | Result types shared by the live view and the analyses (`Frame`, `Report`, `Waves`, `Series`, `OpResult`, `AcResult`). |
| `wavemath.rs` | Waveform math: `ddt`, `integ`, `avg`, `rms`, `db` and `xy` as signal functions. |

## Folders

| Folder | What it holds |
|---|---|
| `devices/` | The device models and the factory that builds them. |
