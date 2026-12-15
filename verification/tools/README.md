# Verification tools (`verification/tools/`)

Scripts that generate the verification circuits and run the whole verification. Run them from the repository root.

## Files

| File | What it does |
|---|---|
| `dump_pins.mjs` | Writes the editor's pin positions for every part type and variant to `verification/gen/pins.json`. With `--check` it exits 1 when the file is out of date. |
| `examples_batches.sh` | Runs `bspice verify --all` on each folder of `examples/` in turn, with a timeout per batch, one JSON per folder. |
| `gen_suite.py` | Generates `verification/circuits/*.bsc` and their `.verify.json` from the specs, with every pin on a wire stub that ends in a net label or ground. `--specs --list` prints one line per circuit with its start mode (`dc` or `uic`) and coverage; `--specs --check` refuses a `covers` start that disagrees with the circuit's parts. |
| `run_all.sh` | Rebuilds `bspice` and reruns the suite, the examples, the vendor models and the approximate class. |
| `summarize_examples.py` | Totals the JSON files that `examples_batches.sh` wrote: circuits, passes, skips, signals and failures. |
