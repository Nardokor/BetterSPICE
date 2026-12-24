# Tier runner and test tools (`tools/test/`)

`run_tier.py` is the tier runner: it reads the entries in `tiers.json` and `tiers.d/*.json` and runs them in lanes. Three tiers exist, quick (every commit), prerelease (every release) and weekly (the full suite, overnight), and each tier includes the ones before it. The entries cover `bspice verify` on the verification circuits and the examples, the identity check against the previous release on both math paths, the live view against Simulate and native against WASM (`tools/qa/live`), the real-app UI suite (`tools/qa/ui-suite`), the edge suites with the MCP and document fuzzers, the update tests on a mock server, the performance tests P1 to P15, Linux runs in WSL, the cargo and UI node tests, and the source-reading test lint (`lint-source-reads`). `--list` prints one line per entry: the tiers it runs in (`tiers=quick,prerelease,weekly`; a `tier` is cumulative, `only` names its tiers exactly), its lane, `est_s` and the resources it uses.

    python tools/test/run_tier.py quick | prerelease | weekly   [--jobs N] [--only id,id] [--skip id] [--list] [--allow-stale] [--strict-skips]

Build the binaries first and point `CARGO_TARGET_DIR` at a folder on a separate drive (the preflight fails on a stale binary):

    cargo build --profile quick -p bs-cli --bin bspice      # target/quick/bspice.exe, version and mtime are checked
    scripts/build-wasm.ps1                                  # ui/src/engine/wasm/pkg, checked against the engine sources

`selftest.py` proves the counting rules of the runner with fake entries. Run it with `python tools/test/selftest.py`.

## Files

| File | What it does |
|---|---|
| `cargo-slow.json` | The integration test binaries that take 7 s to 77 s each. The quick tier leaves them out and the prerelease tier runs the whole workspace. |
| `cargo_tests.py` | Runs cargo tests with the quick profile: the crates touched since a ref and their dependents (`quick`, ONE cargo invocation for all of them, so bs-engine compiles once, not 3 times), the whole workspace (`--lib --bins --tests`, then a separate `--doc` run), or named crates. Test runs name their targets, so no example binaries are built. `examples` runs `cargo check --examples --workspace` (entry `cargo-examples-check`, prerelease tier, `tiers.d/q4.json`). The bs-engine tests are one binary (`--test it`). The quick tier skips its slow modules by name. `BS_NEXTEST=1` runs them with cargo-nextest (about 25 % faster, not the default: the tiers count skip lines of passing tests, which needs `--nocapture`). |
| `compat.py` | The file-format compatibility test: circuits and parts saved by released versions must open and reproduce frozen references (`docs/COMPATIBILITY.md`). |
| `harness.sh` | Builds the real-app harness exe at a commit with a private Tauri identifier and debug port, so it never meets the installed app. |
| `identity.py` | The identity check: the engine of one commit gives bit-identical results to a reference commit, on the FMA and the no-FMA path. |
| `linux-smoke.py` | Runs the Linux smoke test of the app and the CLI in a throwaway WSL distro that is removed afterwards. |
| `loud_skips_check.py` | Self check of the loud skips: with ngspice hidden a ngspice test fails under `BS_REQUIRE_ALL=1` with a message that names the library file (`ngspice.dll` or `libngspice.so`) and `BSPICE_NGSPICE`, and skips with a SKIPPED line without it. With ngspice it passes. Run by the entry `ib4-loud-skips`. |
| `mutation_gate.py` | Release gate of rule RL-3.01: runs `tools/mutation` on the current commit (each planted engine bug of `verification/mutations/set.txt` built and verified, about 70 min) and fails unless all of them are caught. `--check FILE` judges an existing `kill-table.md`. Run by the weekly entry `mutation-gate` (`tiers.d/rl301-mutation.json`), alone. |
| `netlist_guard.py` | Netlist-diff guard (audit item 2.3): exports the ngspice netlist of every example (4 workers) and compares it with `tools/netlist-golden/*.cir`. A change prints the circuit and a diff. `--update` rewrites the goldens. Run by the entry `netlist-guard`. |
| `netlist_guard_edits.mjs` | Edit guard (audit item 2.3): rotate, mirror, move and paste on every example, connections compared before and after, against `tools/netlist-golden/edits.txt`. Run by the entry `edit-guard`. |
| `fuzz_night.sh` | Fuzzing night run (audit item 2.2): the ten cargo-fuzz targets of `fuzz/`, 30 minutes each (`FUZZ_MINUTES`), one job, in a WSL distro on D: (`FUZZ_DISTRO`, default `wp5lin`). Corpus and crash files under `D:/BetterSPICE-temp/fuzz`. Exit 1 lists the crash files. Fixed crash files move to `fixed/<target>/` with a `.fixed` note naming the fixing commit. Each night replays them first and a crash there is a REGRESSION. Run by the entry `fuzz-night`. |
| `perf-thresholds.json` | The release limits and minimums of the performance tests. |
| `perf.py` | The performance tests P1 to P15: warm-up, repeats, minimum or median, a quiet-machine flag and baseline compare. |
| `py_api.py` | Builds the `betterspice` wheel (`cargo build -p bs-py --release --features extension-module`, then `tools/py/wheel.py build` and `check`), makes an offline venv under the tier's temp folder and installs the wheel with `pip --no-index` (numpy comes from the base interpreter), then runs the Python API suite (`crates/bs-py/tests`) with `BSPICE_PYTHON`, `BSPICE_PY_WHEEL` and `BSPICE_CLI`, one JSON line per check. Without a CPython 3.9+ interpreter it skips loudly, and `BS_REQUIRE_ALL=1` fails it. Run by the entry `python-api-tests`. |
| `realexe-list.json` | The real-app scripts that `realexe.py` runs, with the serial ones and the quick-tier smoke set marked. |
| `realexe-v100.json` | A second script list for `realexe.py`, run by the tier entry `realexe-v100`. |
| `realexe.py` | Runs the real-app scripts (`tools/qa/*-exe.mjs`) in parallel apps, each copy of the harness exe patched with its own identifier and port. |
| `run_tier.py` | The tier runner: preflight, lanes, resources, timeouts, parsers, and the report in JSON, HTML and a log. |
| `selftest.py` | Self test of the runner with fake entries, and of the variables the WSL lane forwards. |
| `source_reads_allowlist.json` | The allow list of tests that read TypeScript or Rust source as text (item N2): per test file, its kind, why it reads source, and the source files or folders (or `via:<module>`) it may read. |
| `source_reads_lint.mjs` | The source-reading test lint (item N2, `lint-source-reads`): fails a test in `ui/tests` or `crates/*/tests` that reads a `.ts`, `.tsx` or `.rs` product source file unless the test and target are on the allow list. Data and fixture reads pass. `--verbose` prints the allow-list reason beside each read, `--list` prints the allow list. |
| `source_reads_selftest.mjs` | Self test of the source-reading lint (`lint-source-reads-selftest`): a temporary tree with planted source reads (direct, aliased, helper, loop, directory walk, Rust read, `include_str!`, helper module), data reads, a comment that only names a source path, allow-listed reads, a stale entry and a wrong target. |
| `tiers.json` | The base tier entries. |
| `ui-tests.json` | The lists of UI node test files: heavy ones left out of the quick tier, and the sharded file. |
| `ui_tests.py` | Runs `ui/tests/*.test.mjs` through `node --test` from those lists (quick, heavy, all, shard k/n). Builds the WASM package when it is missing and stops with exit 2 if it cannot (`BS_ALLOW_NO_WASM=1` opts out, never under `BS_REQUIRE_ALL=1`). Under `BS_REQUIRE_ALL=1` a skipped node test fails the run. |
| `wsl.py` | Runs the Linux cargo tests and UI node tests in a throwaway WSL distro of its own name. `wsl.exe` does not pass this shell's variables into the distro, so the commands carry `BS_REQUIRE_ALL` (and a Linux `BSPICE_NGSPICE`) themselves. Under `BS_REQUIRE_ALL=1` a skipped UI node test fails the Linux run too. `env` and `plan` print what the distro would get without starting it. |

## Folders

| Folder | What it holds |
|---|---|
| `edge/` | The edge-case suites, the MCP and document fuzzers, and the crash-recovery test. |
| `identity/` | The identity lists and the small harness crates that hash engine results. |
| `tiers.d/` | One entry file per work package, added to the entries of `tiers.json`. |

## Entries, reports and exit codes

Vendor models: a `bspice` in `target/` has no models folder beside it. Entries whose env asks for `{models}` (`verify-examples`) get `BSPICE_MODELS` from the environment, else from the `bspice_models` line of the git-ignored `local-tests.txt` (the installed model library: the folder with `catalog/` and `library/` in it). The preflight line `models` says which folder it passes. Without one, the four UC3843 examples fail with "model file not found" and the message lists where it looked.

Reports go to a folder per run, `<tier>-<timestamp>`, under the runs folder (`BS_TEST_RUNS`): `report.json`, `report.html`, `run.log` and `logs/<id>.log`.

Entries live in `tiers.json` and `tiers.d/<wp>.json`, one file per work package. An entry has these fields: `id`, `tier` (the lowest tier it runs in, tiers are cumulative) or `only` (a list of tiers), `cmd` (argv with the placeholders `{repo}` `{py}` `{node}` `{bspice}` `{target}` `{run}` `{tmp}` `{id}` `{harness_exe}`, and `{version}` `{next_version}`: the workspace version and the next one), `cwd`, `timeout_s`, `lane` (entries in one lane run one after the other, lanes run in parallel up to `--jobs`), `needs` (bspice, wasm, harness, ngspice, wsl: checked by the preflight), `uses` (`port1_listener` never overlaps `port1_free`, `alone` runs after everything else, one at a time), `env`, `parse` (jsonl, cargo, node, verify or exit), `p0`, `est_s` and `doc`.

A suite reports one JSON line per check, `{"id":..,"ok":true|false,"skip":bool,"ms":..,"msg":..}`, or just its exit code. Skips are counted as skips and never as passes. A step that exits 0 but ran no check is "skipped". A test that returns early because a folder or tool is missing must print `<reason>: skipped` (or `BS-SKIP: <reason>`), or use the loud-skip helper, whose `SKIPPED (set BS_REQUIRE_ALL=1 to make this a failure): <reason>` line the runner also counts. The runner moves it from pass to skip. Failing checks that stay failing because of a real bug carry the bug id (D01 and so on) in their message.

Exit codes: 0 ok, 1 a P0 step failed, 2 preflight failed, 3 a P0 step skipped under `--strict-skips`.

Parsers: `verify` counts SKIP and APPROX rows as skips. `verify-approx` reads its "N / M fixtures measured, K skipped" line: a skipped fixture is a skip, and "FAIL: no fixture was measured" is a failure. A suite line whose `ms` is missing or not a number, a command that is not a program, or an output the runner cannot read is that step's error, so no lane waits for ever. A timed-out item of the live suite has its whole process tree stopped by PID.

## Rules that came from bugs

* `BS_REQUIRE_ALL=1` (item 1.2): every skip is a failure. `run_tier.py` sets it for every entry of every tier (an outer value wins, `BS_REQUIRE_ALL=0` shows a run with skips), and the WSL lane (`wsl.py`) puts it into the distro command because `wsl.exe` passes no shell variable through. Rust tests that need ngspice start with `bs_ngspice::require_ngspice!();`, other skips use `bs_ngspice::skip_test!("reason")`. Without the switch they print `SKIPPED (set BS_REQUIRE_ALL=1 ...)` on stderr, and the runner counts that line as a skip.

* D22: a test that returns early prints `<reason>: skipped` and the runner moves it from pass to skip. `#[ignore]` counts as a skip. A step that ran no check is "skipped".
* D23: the preflight compares `bspice` (version and mtime), the WASM package and the harness exe with the sources. It exports the fresh binary to every child as `BSPICE_BIN`, `BSPICE` and `BSPICE_EXE`, so no test falls back to an old `target/release`.
* D40: CLI tests that need "nothing listens" use a free port of their own. Real-app scripts get their own `BSPICE_PORT`, never 1.
* PSpice is never started: every entry gets `BSPICE_PSPICE=off`, and `edge_lib.py`, `compat.py`, `perf.py` and `robust.py` set it themselves. Only a path in `BSPICE_PSPICE` allows it. The two tests of PSpice itself are ignored and run by hand with `--ignored`.
* D41: every identity row has an explicit stop. The two tline circuits run 30 ns at 20 ps in `quick.tsv` and at the long stop in `full-long.tsv`.

## Speed

* The live suite keeps its WASM package and native driver in `BS_LIVE_CACHE` (a folder on the temp drive by default), keyed by HEAD and the working tree of the engine crates. Unchanged sources take well under a second, an engine edit takes a few minutes, and a cold build takes the longest.
* The update tests (`bs-update` and the app crate) run in the lane `cargo-app` with their own `CARGO_TARGET_DIR` beside the cargo lane. The first run fills that target, and warm runs take seconds.

## Source-reading tests (item N2)

A test must check behaviour, not the text of the product. Item 3.7 rewrote the top 15 source-text tests. `lint-source-reads` (quick tier, `tiers.d/n2.json`) keeps new ones out. It scans `ui/tests/**/*.mjs` (also `.js`, `.cjs`, and the local `.mjs` helpers they import) and `crates/*/tests/**/*.rs`, and fails when a test reads a **product source file** as text, unless `source_reads_allowlist.json` lists the test and the target:

    node tools/test/source_reads_lint.mjs            # the quick-tier entry. Exit 0 when every read is allow-listed
    node tools/test/source_reads_lint.mjs --verbose  # also print the allow-list reason for each read
    node tools/test/source_reads_lint.mjs --list     # the allow list, one entry per test
    node tools/test/source_reads_selftest.mjs        # the self test (lint-source-reads-selftest)

**What counts.** Source files are `.ts`, `.tsx`, `.mts`, `.cts` and `.rs` files under `ui/`, `src-tauri/`, `crates/`, `fuzz/` and `tools/`, but not in a data or test tree: the top-level `library/`, `examples/`, `parts/`, `vendor/`, `verification/`, `docs/` and `proposals/` folders. Any `tests/`, `fixtures/`, `data/`, `public/`, `dist/`, `dist-web/`, `target/` or `node_modules/` folder. Or the generated `ui/src/engine/wasm/pkg/`. The scan knows `readFileSync`, `readFile`, `createReadStream`, `openSync`/`open`, `readdirSync`/`readdir` in JavaScript (including local aliases such as `import { readFileSync as slurp }`), local helper functions that wrap a read (`const src = f => fs.readFileSync(...)`), literal arrays in a `for ... of` or `.map`, and directory walks over a source folder that read source files. In Rust it knows `read_to_string`, `read`, `File::open`, `read_dir`, `include_str!` and `include_bytes!`, with simple local bindings and helper functions resolved. A test also counts as reading source when it imports a local JavaScript helper that reads source (`tools/voice/texts.mjs`, reported as `via:<module>`). Reading `.json`, `.css`, `.html`, `.md`, `.bsc`, `.bspart`, `.lib`, `.asy`, `.wasm` and other data, fixtures, examples, catalog files, docs, generated output or the WASM package is not a source read. The scan is static: a path built at run time from a non-literal argument is outside what it can see.

**The allow list and its kinds.** One entry per test file: `test`, `kind`, `why`, `targets`. `targets` are repo paths (a file, or a folder ending in `/` that covers the files under it) or `via:<module>`. A read of a target the entry does not list fails. A read in an unlisted test fails. An entry whose test no longer reads source fails as stale. This keeps the allow list honest as tests are rewritten. The 8 deliberate policy scans (`kind: "scan"`) are:

| Test | Why it reads source |
|---|---|
| `ui/tests/voice-lint.test.mjs` | Banned words and patterns over every user-facing string in `ui/src`, the generated pages, Rust messages, docs and examples (owner voice rules), through `tools/voice/texts.mjs`. |
| `ui/tests/ui-text-rules.test.mjs` | The owner's writing rules (em dash, semicolon, exclamation mark) on the Babel AST of every `ui/src` file and JSON, the generated pages and the Rust messages. |
| `ui/tests/he-ui.test.mjs` | The older quoted-string scan of the same writing rules over `ui/src` in plain text, where the AST scan skips. |
| `ui/tests/utf8-sources.test.mjs` | Every file under `ui/src` must decode as UTF-8. A Windows-1252 byte once broke the production build. |
| `ui/tests/pl-text-polish.test.mjs` | Tour wording: keys go through `{key:command}`, no typed F-keys or shortcuts and no semicolons in the tour prose (`tutorial/steps-*.ts`). |
| `ui/tests/hx1-hunt.test.mjs` | Banned leftover literal: `desktop-shell.ts` must not contain the stale `'0.2.1'` version. |
| `ui/tests/vcolor-standard.test.mjs` | Banned old name: `state/ui.ts` and `shell/coreCommands.ts` must not contain `standard`. |
| `ui/tests/tour-integrity.test.mjs` | Selector cross-reference: every selector a tour step points at names a class, id or label that exists in the `ui/src` sources. |

The other entries are the same deliberate docs-consistency scans (`docs-cli-commands`, `docs-themes`), the Code-tab template readers (`mcu_lang.rs`, `mcu_arduino.rs`), the UI tables read as input data (`ui_param_keys.rs`, `ui_readout_units.rs`), and the source reads kept by item 3.7 because the behaviour lives in a component with no DOM renderer here or crosses into Rust/Tauri with no runner (`kind: "keep"`). A new test that needs to read source gets an entry with a one-line `why`. A behaviour test does not.

## Timed checks under load

The check LV-JS1 requires the JS fallback engine to finish each example within 30 s. On a busy PC that wall time measured the other processes as well, so the heaviest runs skipped whenever other jobs ran. The check times them as follows (`JS1_HEAVY`, `JS1_TIMING` and `js1Calibrated` in `tools/qa/live/tests/accuracy.mjs`):

* A serial lane: `suite.mjs` runs every item marked `serial` after all other items, one at a time on a worker of its own.
* Calibration slices at the same moment: a slice is the same circuit's first 0.5 % of its run from a fresh load, timed before the run, after every second of it and after it. The PC's slowdown is the median slice against the reference, which is the least median of earlier runs of the same circuit with the same JS engine sources (`jsEngineHash` in `lib.mjs`) on the same CPU model and Node version, kept in `calib.json` under `BS_LIVE_CACHE` (`calibRef`, `keepCalib`). A slowdown below 1.1 counts as 1. The run's own wall time, slices left out, divided by the slowdown must be within 30 s. A run beyond that is a skip, and its message gives the wall time, the slices, the reference and the slowdown.
* The bar never gets easier on a quiet PC: there the slowdown is 1 and the run must finish in 30 s of wall time. The first run of a new engine version has no reference yet, so it keeps its own median and is held to the plain 30 s. The reference only ever goes down, so a busy first run makes later checks stricter and never looser.
* Every other LV-JS1 run keeps the plain 30 s wall-time limit.
