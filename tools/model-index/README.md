# Model catalog tools (`tools/model-index/`)

These scripts build and maintain the model catalog that the library panel reads from `ui/public/catalog/`. `index.py` scans the SPICE model folders and writes the metadata-only shards (`models-<kind>.json`, `categories.json`). `rebuild.py` runs the whole chain end to end: restore retired entries, index, apply the audit decisions, validate, re-kind, check, build replacements, bake the results and optionally retire what cannot run. The `audit_*` scripts decide, per part kind, which copy of a part is kept and write decision files to `audit/`, which `audit_apply.py` applies. The tools use `bspice models validate` and `bspice ngspice` headless. Run the Python tests with `python -I tools/model-index/test_<name>.py`.

## Files

| File | What it does |
|---|---|
| `adopt_generic.py` | Copies the live records of `bspice models generic` into `model-params` / `model-equiv` (the stores the live view and `live-cover` read), replacing N-port placeholders and keeping live records. `--wrong` replaces or takes out stored fits a later measurement disproved. Dry run by default. |
| `needed_pins.mjs` | Finds the pins an op-amp or comparator symbol must not leave out: simulates each part as its symbol and with the left-out pins wired, and writes the pins that make a wrong output right as `needs` into `model-equiv`. Run it after `adopt_generic.py` |
| `audit_apply.py` | Applies the decision files in `audit/` to the catalog shards: drop duplicates into aliases, retire junk, remove fragments, apply fixes. |
| `audit_bjt_jfet.py` | Audit of the npn, pnp and jfet kinds: one model per part number, the most correct and complete copy kept. Writes the decision file. |
| `audit_bjt_jfet_specs.json` | Datasheet figures for the BJT and JFET audit (JFET Idss and Vgs(off) and similar). |
| `audit_bjt_pins.py` | Own ngspice bench that tries all six node orders of a 3-pin BJT subcircuit and reports which order conducts with gain. |
| `audit_bjt_settle.py` | Settles the pin order of BJT subcircuits from the pin bench, node names, comments and gain evidence. |
| `audit_diodes.py` | Audit of the diode, zener, schottky and led kinds: keeper choice, kind and voltage checks. Writes the decision files. |
| `audit_diodes_bench.json` | Stored zener voltage at the datasheet test current, per catalog id, read by the diode audit. |
| `audit_diodes_bench.py` | Measures zener voltage at the datasheet test current in `bspice ngspice` and writes `audit_diodes_bench.json`. |
| `audit_diodes_ds.json` | The datasheets used by the diode audit, with how each was read. |
| `audit_diodes_fix.py` | Tries mechanical fixes on diode models that run but contradict the datasheet and keeps those that pass the bench. |
| `audit_diodes_specs.py` | Spec tables for the diode audit: zener voltage series, rectifier reverse voltage, LED colour to forward voltage, kind rules. |
| `audit_ics.py` | Audit of the timer, comparator, reference, logic, regulator and opamp kinds, with scripted correctness checks. |
| `audit_ics_bench.json` | Stored results of the small ngspice benches (for example comparator output stages) read by `audit_ics.py`. |
| `audit_ics_bench.py` | Runs those benches headless through `bspice ngspice` and writes `audit_ics_bench.json`. |
| `audit_ics_specs.py` | Name rules, datasheet table and scripted checks for `audit_ics.py`. |
| `audit_mos.py` | Audit of the nmos and pmos kinds: one model per part, ranking of the copies of one part. |
| `audit_mos_datasheets.json` | Datasheet key figures (threshold voltage and on-resistance) used by the MOSFET audit. |
| `audit_other.py` | Audit of the `other` kind and of duplicates across kinds: fragments, kind moves, keepers. |
| `audit_other_checked.json` | Datasheet checks of the `other` kind, copied into `audit/other.json` by `audit_other.py`. |
| `audit_other_fixes.json` | Corrected models of the `other` kind, copied into `audit/other.json` as the `fix` list. |
| `audit_residual.py` | Finds duplicates left after all kinds were applied, because entries moved between kinds, and writes `audit/zz-residual.json`. |
| `bake.py` | Bakes validation status, check issues and replacements into the catalog shards so the library shows them without loading the status files. |
| `check-report.json` | The stored result of `bspice models check`: counts per source bucket of complete, incomplete, encrypted and suspect entries. |
| `coverage.py` | Reports which commonly used parts have at least one model, from `jellybeans.json`, and writes `docs/MODEL_COVERAGE.md`. |
| `datasheet-figures.json` | The datasheet column of the Key figures section: figures per part with how each row was obtained. |
| `datasheet-mismatch.json` | Records of models whose figures lie outside the datasheet by the documented threshold. |
| `datasheet_check.py` | Turns the datasheet check results (one JSON per checked part) into `datasheet-check.json` of the catalog, keyed by model id. |
| `dsfix_apply.py` | Points each datasheet-corrected part's catalog entry at its copy in `library/raw-fix/dsfix/<vendor>/<MPN>.lib`, keeps the vendor original in `entry.original` and the correction in `entry.dsfix`. Runs after `index.py` and before `datasheet_check.py`. |
| `kind-overrides.json` | Per-model kind corrections that `index.py` reads, so a rebuild files each part under the checked kind. |
| `rekind-moved.ids` | Ids of the models the last re-kind pass moved to another kind. |
| `datasheet_figures.py` | Builds `datasheet-figures.json` and mirrors it to `ui/src/panels/library/datasheet-figures.json`. |
| `datasheet_mismatch.py` | Validates `datasheet-mismatch.json` and mirrors it to `ui/src/panels/library/datasheet-mismatch.json`. |
| `dedupe_apply.py` | Applies a plan that merges catalog entries of the same part under different names, re-verifying every merge, through the alias flow. |
| `encrypted_facts.py` | Datasheet key figures for the encrypted-model live stand-ins: reads a fitted plan and the read-only datasheet text, extracts each family's figures by rule (multi-part rows tied to the part's own row, the quiescent current is the no-load or lowest-load row, never a full-load row) and writes the facts file keyed by catalog id (numbers, document, page and 1-based md line only). |
| `encrypted_conditions.json` | Test conditions and corrected readings that go over what `encrypted_facts.py` reads by rule: value, unit, line and the printed text on that line, per datasheet text. A text that is not on its line stops the tool. |
| `encrypted_figures.py` | Figures of encrypted regulators, converters and voltage detectors read by hand from the PDF tables: checks each printed value on its page of the same PDF revision, then writes the facts the live stand-ins are built from. |
| `encrypted_figures.json` | The hand-read figures: value, unit, page and printed text, per datasheet and pin family, with the address and checksum of each PDF. |
| `paramfix.py` | Repairs parts whose parameters never reach the helper they call, or with a number that does not read: writes a corrected copy and its change record to `library/raw-fix/dsfix/<vendor>/`. `dsfix_apply.py` then points the catalog at it. `--bench` measures each part in ngspice before and after. |
| `paramfix.json` | The parts `paramfix.py` repairs: source file and hash, reason, repair, datasheet figures with page, measured values. |
| `fetch_vendor.py` | Fetches vendor replacement models into the repair library folder with their source, date, licence link and SHA-256. |
| `figures.py` | Compacts the stored bench figures per kind into `ui/public/catalog/model-figures/<kind>.json` for the Key figures section. |
| `global_deps.py` | Generates the global dependency index (`crates/bs-models/data/global-deps.tsv`) for names a vendor file uses but does not ship. |
| `index.py` | The catalog indexer: scans model folders, classifies each `.model` and `.subckt`, and writes the shards, `categories.json` and fragments. |
| `jellybeans.json` | The checklist of core and extended commonly used parts per category, read by `coverage.py`. |
| `nonparts_apply.py` | Removes entries that are not real parts (helper sub-models, PDK cells, generic blocks) from the library through the fragment flow, reversibly. `--catalog` works on another store. |
| `rebuild.py` | Rebuilds the model catalog end to end, step by step, and calls the other scripts in order. |
| `rekind.py` | Moves entries that run but show no behaviour of their kind to `other` and remembers the move. |
| `rekind_rules.py` | Files entries under the right kind by the classification rules of `index.py` (zeners and TVS, capacitors, MOSFETs). |
| `replace.py` | Builds the replacement table: a working entry of the same part for each broken, encrypted or flagged entry. |
| `replacements.json` | The stored table from catalog id to a working replacement, baked by `bake.py` as `replacedBy`. |
| `retire-hold.json` | Entries whose broken verdict is a bench limit and not a settled model fault, so `retire.py` keeps them. |
| `retire.py` | Retires entries that cannot be made to work into the broken folder, and restores them when they run. |
| `retired_json.py` | Writes `ui/public/catalog/retired.json` from the broken folder so the app can say a model was retired. |
| `test_adopt_generic.py` | Tests of `adopt_generic.py`. |
| `test_audit_apply.py` | Tests for `audit_apply.py`: apply, restore and aliases. |
| `test_block_vendor.py` | Tests that `index.py` does not give every model of a collection file the file-level maker. |
| `test_datasheet_check.py` | Tests for `datasheet_check.py`. |
| `test_encrypted_facts.py` | Tests for `encrypted_facts.py`: each family on a multi-part datasheet table (the value must come from the part's own row), the quiescent-current rule (no-load or lowest-load row, a full-load row is never iq, TPS78001 and TPS78342 take the IOUT = 0 mA row), plus the 1-based line and flag conventions of the facts file. |
| `test_encrypted_figures.py` | Tests for `encrypted_figures.py`: a value must stand on its page and never inside a longer number, another revision is refused, dropped and missing figures. |
| `test_paramfix.py` | Tests for `paramfix.py`: the repair reaches only the named call, a changed source is refused, every measured figure is inside the datasheet range or listed. |
| `test_dedupe_apply.py` | Tests for `dedupe_apply.py`. |
| `test_kinds.py` | Tests of the kind a subcircuit is filed under (`classify_subckt`, `refine_kind`) on real misfiled entries. |
| `test_nonparts_apply.py` | Tests `nonparts_apply.py` on a small catalog: apply, undo, and check the catalog is back as it was. |
| `test_rekind.py` | Tests for `rekind.py` and the kind overrides of `index.py`. |
| `test_rekind_rules.py` | Tests for the zener, TVS, capacitor and MOSFET rules of `index.py` and their use in `rekind_rules.py`. |
| `test_retire.py` | Tests for `retire.py`: retire and restore. |
| `vendor-fetch.json` | The list of vendor replacement models for `fetch_vendor.py`: vendor folder, parts and candidate URLs. |

## Folders

| Folder | What it holds |
|---|---|
| `audit/` | The decision files, one JSON per kind (plus combined ones), that `audit_apply.py` applies to the catalog. |
