# Python packaging (`tools/py/`)

Assembles the `betterspice` wheel by hand, without maturin: cargo builds the extension module, `wheel.py` packs it
with the type stub and the wheel metadata. Standard library only, no network, nothing written outside `--out`.

A wheel is a zip: the extension module (`betterspice.pyd` on Windows, `betterspice.abi3.so` on Linux/macOS), the stub
`betterspice.pyi`, and a `betterspice-<version>.dist-info/` folder with `METADATA`, `WHEEL`, `top_level.txt` and
`RECORD` (a sha256 and a size per file, the RECORD's own line has neither). The tag is `cp39-abi3`, so one wheel runs
on CPython 3.9-3.14 on the platform it was built for. The version comes from the root `Cargo.toml`
`[workspace.package] version`, the same value the module reports as `__version__`.

## Files

| File | What it does |
|---|---|
| `wheel.py` | `build` (pack a built module and the stub), `check` (verify RECORD hashes, metadata, tags, module magic and the stub), `info` (name, version, tag, entries, sha256 and size for the status file). |

## Commands (Windows x64)

```powershell
cargo build -p bs-py --release --features extension-module
python tools\py\wheel.py build --module target\release\betterspice.dll --out dist
python tools\py\wheel.py check dist\betterspice-1.3.0-cp39-abi3-win_amd64.whl
python tools\py\wheel.py info dist\betterspice-1.3.0-cp39-abi3-win_amd64.whl
```

`build` refuses to replace an existing wheel without `--force`. It prints `built <path> <bytes> sha256=<hex>`. The
sha256 goes into the status file. `check` prints `OK <n> files <bytes>` and exits 1 with `FAIL: <reason>` otherwise. The
Rust gate `cargo test -p bs-py --test wheel_record` runs it on the wheel named by `BSPICE_PY_WHEEL`.

The build is deterministic (sorted entries, the fixed 1980-01-01 zip timestamp), so the same module and stub give the
same wheel bytes. `crates/bs-py/betterspice.pyi` is the default stub. `--stub` and `--root` exist for a checkout that
keeps the script elsewhere.

## Linux and macOS

The same script packs those wheels. Build the module on the target and pass the platform tag:

```bash
# Linux (from a manylinux_2_28 image for the manylinux tag; a plain runner gives linux_x86_64)
cargo build -p bs-py --release --features extension-module
python tools/py/wheel.py build --module target/release/libbetterspice.so --out dist --platform manylinux_2_28_x86_64

# macOS, one architecture per wheel
cargo build -p bs-py --release --features extension-module --target aarch64-apple-darwin
python tools/py/wheel.py build --module target/aarch64-apple-darwin/release/libbetterspice.dylib --out dist --platform macosx_11_0_arm64
```

The target tags are `linux_x86_64`, `manylinux_2_28_x86_64`, `manylinux_2_28_aarch64`, `macosx_10_12_x86_64` and
`macosx_11_0_arm64`. `check` verifies the filename, the WHEEL tag and the module's magic for each. The CI workflow file
is a later item. `docs/PYTHON_API.md` carries the commands.
