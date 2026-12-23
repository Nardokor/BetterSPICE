# Vendor model pipeline crate (`crates/bs-models/`)

`bs-models` reads vendor SPICE model files, converts them, checks them and ties them to the live engine. It has a tolerant parser for every SPICE dialect (`src/parse.rs`), a dialect converter to ngspice syntax (`src/convert.rs`), a direct mapping of discrete `.model` cards onto the engine devices (`src/map.rs`), a validation harness that runs device-class benches in ngspice (`src/validate.rs`, `src/pool.rs`) and the accurate-mode deck writer used by Simulate (`src/accurate.rs`, entry point `simulate_accurate`). `src/usermodel.rs` is the record of a model file the user brought (the definitions, the chosen one, the part kind and pins, the card values after parameter substitution, the embedded text), which `bspice models import` builds its part from. The live-view side: `bspice models equiv` fits live equivalents (`src/equiv.rs`, `src/equiv_multi.rs` and its family files behind the `Family` interface), `bspice models generic` is the automatic run over the catalog (params, equivalents and multi-pin families in order, best template kept and flagged, crash/hang retries, content-hash resume, 6 GB memory gate, `src/generic.rs`), and `bspice models live-cover` reports the live class of every catalog model (`src/live_cover.rs`). The command line side is `bspice models ...` (`src/cli.rs`, called from `crates/bs-cli/src/models_cmd.rs`). The crate depends on `bs-engine`, `bs-ngspice` and `bs-parts`. `bs-cli` and `bs-verify` depend on it. The background is in [MODELS.md](../../docs/MODELS.md). Run the tests with `cargo test -p bs-models`.

## Files

| File | What it does |
|---|---|
| `Cargo.toml` | Crate manifest: dependencies on `bs-engine`, `bs-ngspice`, `bs-parts`, and `windows-sys` on Windows for the hidden PSpice desktop. |

## Folders

| Folder | What it holds |
|---|---|
| `data/` | Generic fallback models, the global dependency table and XSPICE counter state files used by the resolver and the digital converter. `supply-pins.tsv` and `drive-pins.tsv`: how to power and drive a part in the network family's checks, by catalogue id. |
| `examples/` | Small developer programs: an ngspice runner, a parser coverage scan, a PSpice batch runner and diagnostics. |
| `src/` | The library source: parser, converter, mapper, benches, validation, accurate decks, equivalents. |
| `tests/` | Integration tests, one file per feature or per fixed class of catalog failures, with `fixtures/`. |
