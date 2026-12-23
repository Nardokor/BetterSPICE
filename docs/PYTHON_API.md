# Python API (`betterspice`)

`import betterspice as bs` loads or builds a `.bsc` circuit, runs `op`, `tran`, `ac` and `dc` on the native
BetterSPICE engine, and returns the results as numpy arrays. The engine stays Rust; this module is the thin layer a
Python script or a PySpice user needs.

## Install

The wheel is `betterspice-<version>-cp39-abi3-win_amd64.whl`: CPython 3.9 to 3.14, 64-bit, one file per platform.
It needs `numpy>=1.21` and nothing else. Install it offline from the folder the wheel was built into:

```powershell
python -m venv --system-site-packages .venv
.venv\Scripts\python.exe -m pip install --no-index --find-links dist betterspice
.venv\Scripts\python.exe -c "import betterspice as bs; print(bs.__version__)"
```

`--system-site-packages` lets the venv use the base interpreter's numpy, so `--no-index` installs with no network at
all. The build commands are at the bottom of this page.

## Scope: the native engine only

The module runs BetterSPICE's native Rust engine. **A circuit with a vendor model is refused**: a `subckt`, or a part
whose `p` names a vendor file through `lib` / `modelId`, raises `BspiceError` with code `E_MODEL`. Simulate that circuit
with the `bspice` command line or the app's Simulate button, which run vendor models in ngspice:

```text
E_MODEL: U1 (subckt) uses a vendor model, which the Python API does not run: it runs the native engine only.
Fix: Run the circuit with bspice or the app's Simulate, which run vendor models in ngspice, or replace the part with
a behavioural model.
```

Not in this version (the CLI has them): `noise`, `pz`, `loopgain`, `tf`, `sens`, `four`, `tolerance`, temperature
sweeps, `fmea`, `derate`, `report`, `render`, screenshots, import, the parts library, `create_symbol` / `create_part` /
`place_part`, transient `--probes` selection, `reltol`, `rescue`, `max_memory`, `timeout`, `--temp` and corners.
Linux and macOS wheels are a follow-up CI step (the commands are at the bottom of this page); this build is Windows x64.

## The worked example

The block below is run by the test suite (`crates/bs-py/tests/test_docs_example.py`), so it cannot drift.

<!-- example -->
```python
import math
import numpy as np
import betterspice as bs

# Build the RC step in code; the same circuit loads from a .bsc with Circuit.load.
c = bs.Circuit.from_json({"bsc": 1, "name": "rc step", "parts": [], "wires": [], "labels": [], "probes": []})
c.apply([
    {"op": "add", "part": {"type": "vpulse", "id": "V1", "pins": [[0, 0], [0, 6]],
                           "p": {"v1": 0, "v2": 1, "delay": 0, "rise": 1e-9, "fall": 1e-9,
                                 "width": 10e-3, "period": 20e-3}}},
    {"op": "add", "part": {"type": "res", "id": "R1", "pins": [[0, 0], [6, 0]], "p": {"r": 1000}}},
    {"op": "add", "part": {"type": "cap", "id": "C1", "pins": [[6, 0], [6, 6]], "p": {"c": 1e-6}}},
    {"op": "add", "part": {"type": "gnd", "id": "G1", "pins": [[0, 6]]}},
    {"op": "wire", "a": [0, 6], "b": [6, 6]},
    {"op": "label", "name": "OUT", "at": [6, 0]},
])

r = c.tran(stop=5e-3, step=1e-5)
t, v = r.time, r["V(OUT)"]                     # float64 arrays, every step kept
exact = 1.0 - np.exp(-t / 1e-3)                # R*C = 1 ms
inside = (t > 0.2e-3) & (t < 3.9e-3)
print("max error V:", float(np.max(np.abs(v[inside] - exact[inside]))))

# the engine takes the step levels from the window's first and last sample: the capacitor is at 0.9933 V by 5 ms,
# so the 10-90 % rise of that step is 2.1391 ms. A settled 20 tau run gives 2.1968 ms (tau*ln 9 = 2.1972 ms).
rise = r.measure([{"name": "rise", "kind": "rise", "signal": "V(OUT)"}])["rise"]
print("rise time:", rise.value, "s")

a = c.ac("V1", 100, 10e3, 100)
z = a["V(OUT)"]                                # complex128
fc = 1.0 / (2 * math.pi * 1e-3)
# bw3db falls 3 dB below the sweep's first point unless `level` gives the reference; 0 dB is the passband.
bw = a.measure([{"name": "bw", "kind": "bw3db", "signal": "V(OUT)", "level": 0.0}])["bw"]
print("corner:", bw.value, "Hz   (1/(2*pi*R*C) =", fc, "Hz)")
print("passband |z|:", float(abs(z[0])))
print("deck head:", c.export_spice().splitlines()[0])
print("diags:", [d.code for d in c.diags])
```
<!-- /example -->

The same numbers are asserted in `crates/bs-py/tests/`: the RC step against `1 - exp(-t/tau)`, the AC response
against `1/sqrt(1 + (f/fc)^2)`, the corner against `1/(2*pi*R*C)`, and the rise time against the engine's own step
levels (the window's first and last sample, so 2.1391 ms on this 5 ms run).

## The API

### `Circuit`: a `.bsc` document

| Call | What it does |
|---|---|
| `Circuit.load(path)` | Read a UTF-8 `.bsc`, run the app's document checks and the engine's load, with sheet files resolved next to the file. A read failure is `E_FILE`, a bad document `E_PARSE`, an invalid circuit its engine code (`E_NO_GROUND`, ...). Warnings stay on `.diags`. |
| `Circuit.from_json(text)` | The same without a path; `text` is the `.bsc` JSON as a string or a dict. A relative sheet `file` cannot resolve without a path (`E_PARSE`). |
| `apply(ops)` | One atomic batch of the document ops `bspice app apply` takes: `add`, `wire`, `move`, `rotate`, `mirror`, `set`, `del`, `bypass`, `label`, `probe`, `doc`, `pindir`. On a refused op nothing changes and the exception names the op index. Returns `ApplyResult`. |
| `op()` | The operating point, with the file's `sim.simulate.method` and `gmin`. |
| `tran(stop=None, step=None, method=None, predictor=False)` | A transient. `stop` falls back to `sim.simulate.stop`; `step` to `sim.simulate.maxStep`, then the app's Auto step, then `stop/1000` (the CLI's rule). `method` is `"trap"`, `"gear"` or `"be"`. |
| `ac(source=None, fstart=1.0, fstop=1e6, ppd=20)` | An AC sweep. `source` defaults to the first source part in document order (one of `vsin`, `vdc`, `vpulse`, `isin`, `idc`). |
| `dc(source=None, start, stop, step=None)` | A DC sweep of one source; `source` defaults to the first `vdc`/`idc` part in document order, `step` to `(stop-start)/100`. |
| `measure(defs=None)` | Measure the most recent run. `defs=None` uses the circuit's saved `measurements` array. |
| `diags` | The engine's load and validation diagnostics of the current document (a list of `Diag`, errors included). |
| `export_spice()` | The flat ngspice deck as text (the bytes `bspice export-spice` writes for a flat circuit). It never writes a file. |
| `to_json()` / `save(path=None)` | The current `.bsc` as pretty-printed text, and the same text written to `path` (or back to the loaded file). `save()` is the only write. |
| `summary()` | The headless `get_circuit` summary: counts, parts, wires, labels, probes, sim. |
| `name`, `path` | The document name and the loaded path (`None` for `from_json`). |

Two differences from `bspice app apply`, on purpose: the Python API is headless and never draws, so it has no drawing
gate, and it owns the document in memory with no file lock and no auto-save: `save()` is the only write.

### `Result`: one finished run

| Member | `op` | `tran` | `dc` | `ac` |
|---|---|---|---|---|
| `.analysis` | `"op"` | `"tran"` | `"dc"` | `"ac"` |
| `.time` | `None` | `t` float64 | `None` | `None` |
| `.freq` | `None` | `None` | `None` | `f` float64 |
| `.x` / `.x_name` | `None` / `""` | `t` / `"time"` | swept values / source id | `f` / `"f"` |
| `r[name]` | `float` | float64 array | float64 array | complex128 array |
| `.names` | `V(net)`, `I(part)`, `@part[q]` | engine series names | engine series names | `V(net)` names |
| `.diags` | warning diagnostics | warning diagnostics | warning diagnostics | warning diagnostics |

`r[name]` looks up:

- **op**: `V(OUT)`, a bare `OUT` (means `V(OUT)`), `I(R1)` (the current into the part's first pin), `@M1[rpm]`.
  Anything else is `KeyError`; `r.get(name)` returns `None` (or its default).
- **tran / dc**: an exact series name first, else the engine's waveform math on the stored run: `ddt`, `integ`, `avg`,
  `rms`, `db`, `V(A,B)`, arithmetic and `xy`. `xy(...)` returns a `(x, y)` tuple of float64 arrays; every other name one
  array. A name that resolves to nothing is `KeyError`; a broken expression is `BspiceError` (`E_PARAM`).
- **ac**: an exact series name gives the complex response (`complex128`, rebuilt from the engine's magnitude in dB and
  phase in degrees). Any other name is evaluated with each series' magnitude in dB over the frequency axis, the CLI's
  rule: `db(V(OUT))` is the identity. The time operators (`ddt`, `integ`, `avg`, `rms`) need a transient and are
  refused on an AC result with `E_PARAM`.

Arrays are built once per signal on first read and cached: a second `r["V(OUT)"]` returns the same object. They are
**read-only** (`writeable=False`), so an in-place edit raises `ValueError` instead of changing the run. `measure()`
does not go through the arrays: it hands the engine data straight to the measurement code. A later run on the same
`Circuit` never touches an older `Result`.

### `Measurements` and `Measurement`

```python
m = r.measure([{"name": "vfinal", "kind": "final", "signal": "V(OUT)", "min": 0.99}])
m.results            # list[Measurement]
len(m); list(m)      # iterable
m["vfinal"]; m[0]    # by name (case-insensitive) or by index
m.all_pass           # False when any row failed its limits
m.diags              # W_FOUR_WINDOW / W_FOUR_STEP, always a list
m.to_json()          # {"results": [...], "allPass": bool, "diags": [...]}
```

`Measurement` has `name`, `kind`, `value` (`None` when it cannot be measured), `unit`, `passed` (`None`, `True` or
`False`; the JSON key is `pass`, a Python keyword), `min`, `max`, `note` and `to_json()`. The kinds and fields are the
`.bsc` `measurements` objects (`docs/AGENT_API.md`, Measurements): `min`, `max`, `mean`, `rms`, `pp`, `final`, `value`,
`at`, `freq`, `duty`, `rise`, `fall`, `overshoot`, `settling`, `ripple`, `delay`, `efficiency`, `thd`, `thdn`, and on
an AC result `gain`, `phase`, `bw3db`, `ugf`, `phase_margin`, `gain_margin`. `bw3db` falls 3 dB below the first sweep
point unless `level` gives the reference in dB; give `"level": 0.0` for a passband-referenced corner.

### `Diag`, `BspiceError`, `ApplyResult`

`Diag`: `severity` (`"Error"` / `"Warning"`), `code`, `message`, `fix`, `parts`, `at`, `time`, `apply`, `to_json()`.

Every failure that is not a Python type error is `BspiceError` (an `Exception` subclass):

```python
try:
    c.tran(stop=-1)
except bs.BspiceError as e:
    e.code       # "E_PARAM"
    e.message    # the engine's one-sentence message; also str(e)
    e.fix        # the engine's one-line fix
    e.diags      # list[Diag]: every diagnostic, errors and warnings
```

A name that is not in the run raises `KeyError` (`r.get()` returns `None`); a wrong argument type raises `TypeError`.
A successful `apply` never raises, and a refused batch changes nothing.

`ApplyResult`: `applied` (False for an empty batch), `summary` (one line per op), `added` (the ids the batch added),
`steps` (one summary line per op) and `to_json()`.

## Versions and wheels

`bs.__version__` is the workspace version (`Cargo.toml`, `[workspace.package] version`), the same value the wheel
metadata reports. The module targets CPython 3.9+ (it is built against the stable ABI), but the build host needs
CPython 3.11+ because `tools/py/wheel.py` reads the version with `tomllib`; `PYO3_PYTHON` selects the interpreter cargo
builds against when several are installed:

```powershell
cargo build -p bs-py --release --features extension-module
python tools\py\wheel.py build --module target\release\betterspice.dll --out dist
python tools\py\wheel.py check dist\betterspice-1.3.0-cp39-abi3-win_amd64.whl
```

Then install it into a venv and run the suite (see `crates/bs-py/tests/README.md`):

```powershell
python -m venv --clear --system-site-packages .venv
.venv\Scripts\python.exe -m pip install --no-index --find-links dist betterspice
$env:BSPICE_CLI='target\quick\bspice.exe'   # optional: the two CLI parity cases
.venv\Scripts\python.exe -m unittest discover -s crates\bs-py\tests -t crates\bs-py\tests -p "test_*.py" -v
```

Linux and macOS wheels use the same script with the target platform (the CI workflow file is a later item):
`manylinux_2_28_x86_64` / `manylinux_2_28_aarch64` (built inside the manylinux_2_28 image) or `linux_x86_64`, and
`macosx_10_12_x86_64` / `macosx_11_0_arm64` (one architecture per wheel). Free-threaded CPython builds (3.13t/3.14t)
are not supported: abi3 does not cover them.
