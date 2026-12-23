# Engine bridge and engine-side helpers (`ui/src/engine/`)

How the UI talks to the simulation engines. `types.ts` defines the `.bsc` document types, diagnostics, frames and the `LiveEngine` contract. `index.ts` has `createEngine`: it uses `WasmEngine` from `wasm.ts` (the Rust engine of `crates/bs-wasm`) when the WASM package is built and falls back to `JsEngine` in `js/` when it is missing or fails to load. `live/` runs the live engine off the UI thread, and `state/sim.ts` is its main caller through `live/client.ts`. The other files are small pure helpers that mirror engine rules in TypeScript (source waveforms, pot split, wire geometry, power flags, probe naming) so previews, symbols and the JS engine give the same numbers as the Rust engine. The tests are the `ui/tests/js-*` files and the tests named for each helper, run with `node --test ui/tests/<name>.test.mjs`.

## Files

| File | What it does |
|---|---|
| `duty.ts` | Duty cycle of pulse and square sources in one place: high time at the 50 % level over the period. |
| `format.ts` | Engineering notation formatting and parsing (`eng`, `engv`, `parseEng`). |
| `funcgen.ts` | Function generator waveform shared by the JS engine, the inspector preview and the symbol. Mirrors `Wave::func` in the Rust engine. |
| `index.ts` | Engine entry: `createEngine` picks WASM or the JS fallback and re-exports types, topology and formatting. |
| `lossModel.ts` | Loss model of MOSFET, IGBT and diode: which parts have one, their datasheet figures and the defaults. |
| `mcuDebug.ts` | UI-thread store of the MCU debugger state reported by the live core. |
| `mcuDebugCore.ts` | The MCU debugger inside the live core: passes commands to the engine, tracks armed MCUs, runs Step. |
| `mcuDebugTypes.ts` | Types of the MCU debugger messages and state. Types only. |
| `paramtext.ts` | Reads numbers written as text in an op ("10n", "100k") the way the CLI does. |
| `pot.ts` | Potentiometer resistances as the engine computes them: wiper split, taper, end resistance. |
| `powerSource.ts` | A power flag with a voltage is an ideal DC source to the main ground. Same rule as the Rust netlister. |
| `probe.ts` | Probe values from a frame (`probeValue`, `isQtyProbe`), used by the live view and the analyses. |
| `probeName.ts` | A probe's name and colour, one source of truth for every view. |
| `probepair.ts` | A voltage and current probe pair stored as two probes that share a `pair` id. |
| `sourcewave.ts` | The time function of every independent source for previews and symbols. Mirrors `Wave::from_part`. |
| `spiceNames.ts` | ngspice names of source parameters and the BetterSPICE keys they map to. |
| `topology.ts` | Geometric netlist shared by the JS engine and the renderer: nets from pins, wire ends and labels, and each wire's current from the pin currents (`wireCurrents`), through net names, power flags and grounds too. |
| `types.ts` | Shared types: the `.bsc` document, diagnostics, frames and the `LiveEngine` contract. |
| `wasm.ts` | `WasmEngine`: adapter over the Rust engine compiled with wasm-bindgen, plus `wasmAvailable` and `loadWasmModule`. |
| `wiregeom.ts` | Resistance and self-inductance of a plain wire from length, size, material and temperature. |

## Folders

| Folder | What it holds |
|---|---|
| `js/` | The TypeScript fallback engine and its device models. |
| `live/` | The live engine in a Web Worker: core, protocol, client, tolerance band corners. |
