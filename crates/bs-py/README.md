# `bs-py` (`betterspice`)

The Python API for the BetterSPICE engine: a pyo3 extension module (abi3, CPython 3.9 and later) that calls
`bs-engine` for the analyses and `bs-doc` for the document ops, so the numbers and the edits are the CLI's, not a
second implementation. The wheel is assembled by `tools/py/wheel.py`, without maturin. The reference page for users is
`docs/PYTHON_API.md`.

The module runs the native engine only: a circuit with a vendor model (`subckt`, `lib`, `modelId`) is refused with
`E_MODEL` and the fix (run it with `bspice` or the app's Simulate, which use ngspice).

## Files

| File | What it is |
|---|---|
| `Cargo.toml` | The crate manifest: `cdylib` + `rlib`, the `extension-module` feature, pyo3 0.30.1 with `abi3-py39`, numpy 0.30.0, `bs-engine`, `bs-doc`. |
| `build.rs` | The cargo build script: links the VC runtime statically (`static_vcruntime`), as `bs-cli` does, so the wheel needs no VC++ redistributable. |
| `betterspice.pyi` | The type stub, packed next to the module in the wheel (PEP 561, single-file extension). |
| `src/` | The module's Rust source, one file per concern (see `src/README.md`). |
| `tests/` | The Rust wheel test and the Python suite (see `tests/README.md`). |

## Build and test

`PYO3_PYTHON` names the interpreter pyo3 builds against (without it, pyo3 picks the default `python` on PATH, which
may be another version). Under the workspace's RAM rules, build at `CARGO_BUILD_JOBS=2` and one cargo at a time.

```powershell
$env:PYO3_PYTHON='python'   # the CPython 3.9+ that has the build headers (Windows: its python.exe)
cargo build -p bs-py --release --features extension-module
python tools\py\wheel.py build --module target\release\betterspice.dll --out dist
python tools\py\wheel.py check dist\betterspice-1.3.0-cp39-abi3-win_amd64.whl
```

`cargo test -p bs-py` builds the crate without `extension-module`, so the test binary links libpython like a normal
Rust test. `tests/wheel_record.rs` runs `wheel.py check` on the wheel named by `BSPICE_PY_WHEEL`, with the interpreter
named by `BSPICE_PYTHON`. Without both it prints SKIPPED, and `BS_REQUIRE_ALL=1` makes that a failure.

The Python suite needs the wheel installed in an offline venv (base interpreter's numpy through
`--system-site-packages`, `pip --no-index`). The exact commands and the expected results are in `tests/README.md` and
in `docs/PYTHON_API.md`.
