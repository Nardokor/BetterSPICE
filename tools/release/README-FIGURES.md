# The figures of README.md

Every figure in the root `README.md` that a release changes, and the command that gives it. Run them on the release commit, then fill in the numbers. "Repository now" was counted on 24 December 2026.

`bspice` is the release build of the commit (`cargo build --release -p bs-cli`), with `BSPICE_MODELS` set to the model library.

## Counted in the repository

One command stores the figures of the first table in `facts.json` and prints them: `python -u tools/release/version_sweep.py --facts-update --to <version>`

| Figure | Where in README.md | Name in the output | Repository now |
|---|---|---|---|
| Vendor models | models badge, table under the first picture, model check paragraph, heading of the models section, browser table | `models` | 160,784 |
| Models with a datasheet record, and the percent of all | "A model against its datasheet" | `datasheet_records` | 21,538, 13.4 % |
| Pass every figure, pass with some not checkable, flagged | the same line | `datasheet_pass`, `datasheet_partial`, `datasheet_flagged` | 5,976, 15,205, 357 |
| Unverified | the same line | `unverified` | 139,246 |
| Examples | examples badge, table under the first picture, heading of the examples section, result table rows Examples and Live view | `examples` | 1,007 |

| Figure | Where in README.md | Command | Repository now |
|---|---|---|---|
| Corrected from datasheet: the models that carry this tag in the app | "A model against its datasheet" | `python -I -c "import json,glob;print(sum(m.get('source')=='rawfix' and m['file'].startswith(('audit/','dsfix/')) for f in glob.glob('ui/public/catalog/models-*.json') for m in json.load(open(f,encoding='utf-8'))))"`. Not `corrected` in `facts.json`, which leaves out the files of the model audit | 1,420 |
| Example categories | examples section | `python -I -c "import json;print(len({e['category'] for e in json.load(open('examples/index.json',encoding='utf-8'))}))"` | 40 |
| Regulators on real vendor chips | examples section | `python -I -c "import json;print(sum(e['category']=='Vendor-chip regulators' for e in json.load(open('examples/index.json',encoding='utf-8'))))"` | 8 |
| Part types of the Part Wizard, and their fields | table under the first picture, Part Wizard section | `python -I -c "import json;d=json.load(open('parts/templates/index.json',encoding='utf-8'));print(len(d),sum(t['fields'] for t in d))"` | 133 and 1,310 |
| Models that run live | version paragraph, What's new entry | `bspice models live-cover`, after the last model run | not run |
| Files of the model library | "The Full package carries the library itself" | `find <library folder of the release> -type f \| wc -l` | not run |
| Op-amps under Show all | caption of the Show all picture | read it in the picture after `node tools/manual/capture.mjs --only=library-showall` | not taken again |

## Measured on the release commit

The counts of the first row go to `verification/runs/<version>.txt` and `docs/VERIFICATION.md` too. `release.py publish` refuses when they differ.

| Figure | Where in README.md | Command |
|---|---|---|
| Circuits, analyses, signals, signals against ngspice, signals against a closed form | ngspice badge, table under the first picture, result table, "The engine against ngspice" | `bspice verify verification/circuits --threads 6 --json verify.json` |
| Part parameter circuits, analyses, signals | result table, Part parameters | `bspice verify verification/params --threads 6 --json params.json` |
| Examples compared, signals, analyses, examples skipped | result table, Examples | `bspice verify examples --all --threads 6 --json examples.json` |
| Examples where the live view equals Simulate | result table, Live view | `cargo test --profile quick -p bs-engine --test it -- --ignored --nocapture live_sim_identity::all_examples_live_equals_simulate_stepwise` |
| Live view checks, fails, named skips | the same row | `node tools/qa/live/suite.mjs --tier prerelease --jobs 6` |
| Date and run file | first line of the result table | `verification/runs/<version>.txt` |

The result table says 7 examples use Gear and run as trapezoidal in the live view. The live view now uses the method of the Simulation setup, so the sentence goes when the test gives no such row.

## Known after the builds

| Figure | Where in README.md | Command |
|---|---|---|
| Names, sizes and links of the packages | both Install tables | `ls -l <release folder>`, sizes in MB of 1,000,000 bytes |
| Checksums | `SHA256SUMS.txt`, `SHA256SUMS-full.txt` | written by the collecting step |
| Version and date | status badge and its alt text, version paragraph, "What is counted", browser table, Install, What's new | `python -u tools/release/version_sweep.py --from <previous> --to <version>` lists each place left |

## Dated, stays as it is

These name the version or the day they were measured. They change only when the measurement is repeated: 144 frames a second, 1.4 times on the 578-part board, the Newton predictor on 92 circuits, the table "How close the two simulators are", the comparison with LTspice and its 61 examples.

The badges come from `BADGES` in `docs/readme/brand/make_brand.py`: change the four figures there and run it.
