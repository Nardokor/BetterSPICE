# Model pipeline source (`crates/bs-models/src/`)

The modules of the `bs-models` library. `lib.rs` lists them. The flow for one catalog model is: `parse.rs` reads the vendor file, `deck.rs` extracts the model with its dependencies (using `resolve.rs`, `namespace.rs`, `ngcompat.rs`), `convert.rs` rewrites the dialect for ngspice, `map.rs` or `ic.rs` and `bench.rs` tie it to a live engine device, and `validate.rs` runs the benches through `ng.rs` and `pool.rs`. `accurate.rs` builds the full circuit deck that Simulate sends to ngspice. The command line is `cli.rs`. See [MODELS.md](../../../docs/MODELS.md).

## Files

| File | What it does |
|---|---|
| `accurate.rs` | Exports a circuit as an ngspice deck with vendor models in place and runs it (`simulate_accurate`), with convergence retries. The deck build resolves the vendor models in one pass per run, builds the circuit's SPICE net names once, as one vector indexed by net, parses each library file once (so its encryption marker is read once per file), caches the dependency closure and the conversion per library, file and definition, and builds the `.save` list from the element ids the export wrote. On the 2 000-stage vendor board the deck build fell from 5 298 ms to 127 ms and the whole `bspice op` from 7 254 ms to 797-981 ms. `needs_accurate_file` answers the vendor question on a parsed document, for a caller that parses once. |
| `bench.rs` | Device-class benches: one description gives both the ngspice deck and the equivalent `.bsc` circuit. |
| `cardnet.rs` | A diode card no live diode takes as a two-pin network of one element. |
| `catalog.rs` | Reads the model catalog JSON files and the source roots they list, and the retired entries. |
| `check.rs` | Whole-catalog integrity check (`bspice models check`): file, definition, includes, pin list, encrypted flag. |
| `cli.rs` | The `bspice models ...` subcommands, entry point `run`. |
| `local.rs` | Whether a file name in a circuit or model text leads to this PC or the user's own folders. `p.lib`, `.include`, `.lib` and state tables ask it first. |
| `convert.rs` | Dialect converter from PSpice, TINA, TI, LTspice and HSPICE text to ngspice-native syntax. |
| `dbench.rs` | Digital benches for logic parts and timers. |
| `deck.rs` | Extracts one model or subcircuit and everything it needs into a self-contained deck. |
| `digital.rs` | Converts PSpice U-devices and LTspice digital A-devices to XSPICE and behavioural equivalents. |
| `equiv.rs` | Fits live-view equivalents for two-terminal vendor subcircuits (`bspice models equiv`), and measures multi-pin jobs through the family registry for the automatic run (`EquivWorker::run_multi`). |
| `equiv/` | The benches of `equiv.rs` for parts without two free terminals. |
| `equiv/terminals.rs` | Benches for parts without two free terminals: one-pin parts against the circuit ground, diodes with temperature pins at 25 C, and the lead that keeps a grounded digital output off node 0. |
| `equiv_multi.rs` | The family registry and bench rig for multi-pin vendor subcircuits: `families()` (the ordered list), `try_families()`, `measure()` (first family within its limit, else the generic N-port), and the pins, error and record helpers. The families are in `equiv_multi/`. |
| `expr.rs` | Rewrites expressions between dialects and evaluates constant or rational-in-s expressions. |
| `generic.rs` | One automatic live-view run (`bspice models generic`): every model through the params benches, the two-terminal equivalents and the multi-pin families in order. Keeps the best template and flags it when it is over its limit, retries a crash, hang or job no worker took with longer limits and the repair rules, streams one record per model, resumes by content hash and starts no job under 6 GB free RAM. |
| `ic.rs` | Subcircuit benches (op-amp, comparator, regulator, reference), pin-role inference and the behavioural macromodel fit. |
| `info.rs` | Key figures of a vendor model for `bspice models info`, the `model_info` tool and the app. |
| `fit_error.rs` | `FitError`: why a vendor model got no network, fit or run, as one plain message. |
| `lib.rs` | Crate root: module list and re-exports. |
| `live_cover.rs` | The live-view cover report (`bspice models live-cover`): the class of every catalog model (exact, approx, equivalent, functional, placeholder, none, encrypted, accurate-only, non-part), counts per class and kind, the stored error against the vendor model and the number over its limit, the `auto_equiv` column, the `encrypted live` column and the non-part list (`<catalog>/non-parts.json`). `class_of` is the one definition of the classes: a non-part id is counted non-part (never live) whatever records it has. A built stand-in counts as live and an encrypted entry with one is classified by its stand-in (`encrypted live`), while `encrypted` means encrypted without a stand-in. Model-params exact/approx take precedence over a model-equiv record. A placeholder N-port is never live. |
| `map.rs` | Maps discrete `.model` cards (D, BJT, MOSFET, JFET, VDMOS) onto the exact-class engine devices. |
| `moslevel.rs` | The level number of a BSIM MOSFET card: 49 for BSIM3v3, 14 for BSIM4, whichever simulator the card was written for. |
| `namespace.rs` | Gives each vendor library of one deck a private namespace so clashing helper names do not collide. |
| `ng.rs` | In-process ngspice runs for the benches, with compat mode, timeout and line mapping of errors. |
| `ngcompat.rs` | Fixes vendor text that ngspice runs but reads differently from LTspice or PSpice. |
| `ngmath.rs` | Expression arithmetic that ngspice gets wrong in every deck: time derivatives and constant divisions by very small numbers. |
| `parse.rs` | Tolerant SPICE library parser: encodings, continuations, `.lib` sections, `.include`, `.model`, `.subckt`. |
| `pinzero.rs` | A subcircuit pin named `0` as a net of its own, not the circuit ground. |
| `partname.rs` | Finds catalog models from a plain part number such as `1N5819` (`find_part`). |
| `pool.rs` | Process pool for the validation harness: worker processes, kill and restart on hang, sharded results. |
| `pspice.rs` | Runs circuits with Cadence-encrypted models through the user's own PSpice (desktop only). |
| `pspice_proc.rs` | Starts `pspice.exe` invisibly on a private desktop inside a job object (Windows). |
| `pspice_validate.rs` | Validates and characterises encrypted catalog entries through PSpice with the same benches. |
| `repair.rs` | Repairs of vendor text that PSpice and Micro-Cap accept and ngspice does not, applied after conversion. |
| `resolve.rs` | Finds models and subcircuits that a definition uses but does not define, in a fixed search order. |
| `smoke.rs` | `bspice models smoke`: places a catalog model like the library does and runs a small working circuit. |
| `text.rs` | Byte decoding (UTF-16, UTF-8, Latin-1) and SPICE number parsing. |
| `usermodel.rs` | The record of a model file the user brought: the definitions and the one chosen, the part kind, the pins and roles, the card values after the subcircuit parameters are substituted, the embedded text and the converter rules. `read` is what `bspice models import` uses. |
| `validate.rs` | Validates one catalog model: raw run, converted run, status and measurements. |

## Folders

| Folder | What it holds |
|---|---|
| `equiv_multi/` | The per-family fitters for multi-pin equivalents behind the `Family` interface: built-in families (`builtin.rs`), combinational, IGBT, magnetics, network, counters and registers, sequential, timers (555 / 556), and one file per new family. |
| `ic/` | Extra benches for subcircuits filed as op-amps. |
