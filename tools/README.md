# Developer tools (`tools/`)

This folder holds the scripts around the code: test runners, QA scripts that drive the app, generators for data the app reads, the model catalog pipeline and the manual build. Most are Node (`.mjs`) or Python scripts and each is run from the repository root. The tier runner in `test/` is the usual way to run the test suites. The other folders are run by hand or by the scripts that call them. Each folder has its own README with the files it holds and the command to run them.

## Files

| File | What it does |
|---|---|
| `tracker.py` | The one writer of the local plan tracker: start, progress, proof, commit, done, block and the lead's decisions, with a file lock, an atomic write and an activity log. `job` adds a scheduled night job and sets its state, which colours it on the timeline. `add` puts in an item found after the plan was written (a user report becomes U1, U2 and so on). `check-agent` tells the stop hook whether an agent recorded its work. `check` validates the plan (dangling needs, cycles, wave order, proof text, decisions, overlapping `writes`), `ready` lists what can start, `writes` and `needs` set those item fields, and `decision` refuses to set an owner's decision decided without `--by owner`. `req`, `check-def`, `measure`, `link` and `fail-path` keep the requirements, numeric checks, gates and failure paths of the plan template inside `tracker.json`: `done` also needs every check the item gates on passed, and a threshold changes only with `check-def edit --by owner`. |
| `tracker_test.py` | Tests of `tracker.py` on a small tracker file of its own (`TRACKER_FILE`), never the real one. |
| `gen_notices.py` | Writes `THIRD-PARTY-NOTICES.md` from `Cargo.lock` and `ui/package-lock.json`: the licences of the Rust crates and npm packages that ship in BetterSPICE. `--check` exits 1 when the file on disk is out of date. |
| `gen_notices_test.py` | Tests of `gen_notices.py` on small lock files of its own. |
| `weaken_gate_test.mjs` | Self-test of the test-weakening stop gate (`.claude/hooks/weaken-gate.mjs`): plants one weakening per commit in a throwaway repository and checks the gate blocks each one and passes clean changes. |

## Folders

| Folder | What it holds |
|---|---|
| `bench/` | Timing benchmarks on the larger example and verification circuits: one analysis of the same circuit through the built-in engine and through ngspice, with a quiet-machine guard, a time-against-netlist-nodes plot and JSON output. |
| `codedocs/` | The check that every source folder has a README.md naming each of its files. |
| `e2e/` | Browser end-to-end suite that builds the UI and drives it in headless Chrome. |
| `faust/` | Check of the Faust programs `bspice export-faust` writes, rendered with faustprobe. |
| `headless-defaults/` | Generator of the part defaults the command line uses when it adds a part. |
| `import/` | Generator of the LTspice standard symbol table for the importer. |
| `release/` | The release version sweep (every place that names the version or a changing figure), its allow list and facts, and the checklist for any release. |
| `manual/` | Build of the PDF manual and the in-app guide from one set of chapter sources. |
| `lints/` | The unwrap ratchet (item 3.5): `ratchet.py` and its baseline. The quick tier fails when the counts of unwrap, `let _ =` and `Result<_, String>` grow. |
| `model-index/` | The model catalog pipeline: indexing, audits, validation baking, replacements and retirement. |
| `mutation/` | The mutation driver of `bspice verify`: plants the engine bugs of `verification/mutations/set.txt` one at a time and counts the ones the suite catches. |
| `netlist-golden/` | Golden ngspice netlists of every example and the edit-guard results, read by `tools/test/netlist_guard.py` and `netlist_guard_edits.mjs` (item 2.3). |
| `release-email/` | Sends the release email to the people who signed up on the website, run by the release workflow. |
| `param-kinds/` | Generator of the list of numeric part parameters for the command line. |
| `picker/` | Builders of the library picker data for inductors, op-amps and regulators. |
| `py/` | The Python API's wheel assembler without maturin: `wheel.py` builds the wheel, checks its RECORD hashes and prints its info. |
| `qa/` | QA scripts that drive the UI in headless Chrome or the real desktop app, plus the live, part battery and UI suites. |
| `report-receiver/` | Receiver that collects bug reports from the report Worker and saves them to folders. |
| `robustness/` | Comparison of BetterSPICE, ngspice and LTspice on the same circuits. |
| `test/` | The tier runner and the test tools: edge and fuzz suites, identity check, performance tests, and `fuzz_night.sh`, the night run of the ten cargo-fuzz targets in `fuzz/` (item 2.2). |
| `ui-audit/` | Audits of the running UI: clipped text, hotkey map, frame rate, screenshots. |
| `validate-examples/` | Build, validation and measurement tools for the example circuits. |
| `text/` | The inventory of every text the app shows, the start of the 1.2.0 text review. |
| `voice/` | The writing-rule lint and the scripts that find and check user-facing text. |
| `web-claude/` | End-to-end test of Connect Claude against the local Worker. |
