# How the BetterSPICE code is organised

BetterSPICE is a circuit simulator with a live view: the schematic you draw runs while you draw it, with voltages,
currents and scopes updating on every edit. One engine, written in Rust, runs everywhere: compiled to WebAssembly in
the page for the live view, natively in the desktop app and the `bspice` command line for Simulate, and next to ngspice
when a vendor SPICE model needs it. The desktop app is a Tauri 2 shell around a Preact and TypeScript UI, and the same UI
runs in a browser as the web app.

This guide is for a programmer who has just cloned the repository. It gives the map of the folders, then follows six real
code paths through them, then the data formats, the tests and the limits. Each folder that holds code has its own
README.md with a line for every file in it. The contracts are in [docs/](docs/README.md) and are linked from here rather
than repeated.

Sizes, counted on 28 November 2026 from the files git tracks: 13 crates in `crates/` plus the app crate in `src-tauri/`,
about 180,000 lines of Rust of our own (the copied maths library `pxfm-fma` adds about 60,000), about 112,000 lines of
TypeScript in `ui/src` (610 files), 224 Rust test files, 233 UI test files, 1,007 example circuits and 457 verification
circuits.

## The map

```mermaid
flowchart TB
  subgraph Page["UI (ui/src, Preact + TypeScript)"]
    editor["editor/ (canvas, document ops)"]
    state["state/ (signals: circuit, sim, ui)"]
    panels["panels/ (library, inspector, scope, analysis)"]
    shell["shell/ (App.tsx, menus, commands)"]
    uieng["engine/ (WASM bridge, live worker, JS fallback)"]
  end
  wasm["crates/bs-wasm (engine as WebAssembly)"]
  tauri["src-tauri (desktop shell, commands, control API)"]
  cli["crates/bs-cli (bspice, MCP server, hub)"]
  engine["crates/bs-engine (the simulator)"]
  live["crates/bs-live (native live engine)"]
  models["crates/bs-models (vendor model pipeline)"]
  ngspice["crates/bs-ngspice (ngspice loader)"]
  verify["crates/bs-verify (engine against ngspice)"]
  import["crates/bs-import (KiCad, EasyEDA, LTspice, ...)"]
  parts["crates/bs-parts (.bspart, quick models)"]
  update["crates/bs-update (signed patches)"]
  pxfm["crates/pxfm-fma (correctly rounded maths)"]
  cols["crates/bs-cols (result columns)"]

  shell --> panels --> state
  editor --> state
  state --> uieng --> wasm
  wasm --> engine
  wasm --> import
  wasm --> parts
  uieng -. desktop .-> tauri
  tauri --> cli
  tauri --> live --> engine
  tauri --> update
  tauri --> verify
  cli --> engine
  cli --> models --> ngspice
  cli --> verify --> ngspice
  cli --> import
  cli --> parts
  engine --> pxfm
  engine --> cols
  ngspice --> cols
```

The arrows point from a user to what it uses. `bs-engine` uses no other BetterSPICE crate except `bs-cols` and
`pxfm-fma`, so it builds for `wasm32-unknown-unknown` and every other crate can depend on it.

### Rust crates (`crates/`)

| Crate | What it does | Main entry points | Uses | Used by |
|---|---|---|---|---|
| [bs-engine](crates/bs-engine/README.md) | The simulator. Reads a `.bsc` circuit, builds nets from the drawing, checks it, solves it with modified nodal analysis, Newton iteration and an adaptive transient. Every problem is a `Diag` with a message and a fix. | `lib.rs`: `load`, `load_path`. `analysis.rs`: `op`, `tran`, `ac`, `dc_sweep`. `live.rs`: `Live::new`, `advance`, `edit`, `frame`. `export.rs`: `to_spice`. `export_faust.rs`: `to_faust` (`export_faust/dk.rs`: the DK method). Devices in `src/devices/`. | `bs-cols`, `pxfm-fma`, `pxfm`, `rhai` (the `ctrl` part) | `bs-wasm`, `bs-live`, `bs-cli`, `bs-models`, `bs-verify`, `src-tauri` (and `bs-import` in its tests) |
| [bs-wasm](crates/bs-wasm/README.md) | The engine compiled to WebAssembly with `wasm-bindgen`, for the live view and the browser. | `src/lib.rs`: the `Engine` class (`advance`, `frame`, `edit`, `setParam`) and batch functions (`op`, `tran`, `tranPick`, `ac`, `dcSweep`, `validate`, `exportSpice`, `exportFaust`, `faustInterface`, `importFile`, `quickModel`) | `bs-engine`, `bs-import`, `bs-parts` | `ui/src/engine/wasm.ts` (built into `ui/src/engine/wasm/pkg`) |
| [bs-live](crates/bs-live/README.md) | The live engine run natively inside the desktop app, for circuits too heavy for WebAssembly. Answers the same calls as the WASM `Engine`. | `src/lib.rs`: `Session`, `Session::tick` | `bs-engine` | `src-tauri/src/live_native.rs` |
| [bs-cli](crates/bs-cli/README.md) | The `bspice` program (analyses, render, report, import, verify, models, `mcp`, `serve`) and the library the desktop app shares: the engine adapter, the agent hub, document ops, the drawing gate. | `src/main.rs` (`cmd_*`), `src/sim.rs` (`simulate_in`), `src/hub.rs` (`Hub`), `src/mcp.rs` (`Session::call_tool`), `src/doc.rs` | `bs-engine`, `bs-models`, `bs-ngspice`, `bs-verify`, `bs-import`, `bs-parts`, `bs-cols` | `src-tauri` |
| [bs-py](crates/bs-py/README.md) | The Python API (`import betterspice`): a pyo3 extension module (abi3, CPython 3.9+) that runs the native engine's op, tran, ac and dc, returns read-only numpy arrays, and applies document ops as one atomic batch. The wheel is packed by `tools/py/wheel.py`. | `src/lib.rs`, `src/circuit.rs` (`Circuit`), `src/result.rs`, `src/build.rs` (`ensure_native`), `betterspice.pyi` | `bs-engine`, `bs-doc` | none (Python users) |
| [bs-models](crates/bs-models/README.md) | Vendor SPICE models: a parser for every dialect, a converter to ngspice syntax, the map onto engine devices, validation benches in ngspice, the deck that accurate Simulate runs. | `src/parse.rs`, `src/convert.rs`, `src/map.rs`, `src/validate.rs`, `src/equiv.rs`, `src/accurate.rs` (`simulate_accurate`), `src/cli.rs` (`bspice models ...`) | `bs-engine`, `bs-ngspice`, `bs-parts` | `bs-cli`, `bs-verify` |
| [bs-ngspice](crates/bs-ngspice/README.md) | Loads the ngspice shared library at run time (no link-time dependency), runs decks, reports progress, cancels, and moves a run to a worker process when ngspice is busy or has exited. | `src/lib.rs`: `NgSpice::get`, `run_ngspice`, `run_netlist`, `cancel`, `progress` | `bs-cols`, `libloading` | `bs-models`, `bs-verify`, `bs-cli`, `src-tauri` |
| [bs-verify](crates/bs-verify/README.md) | Runs a circuit through `bs-engine` and through ngspice on the same netlist, compares every signal and classifies the result. Also builds the circuit report. | `src/lib.rs`: `verify_file`, `verify_circuit`, `auto_spec`. `src/html.rs`, `src/report.rs` | `bs-engine`, `bs-ngspice`, `bs-models` | `bs-cli` (`bspice verify`, `bspice report`), `src-tauri` |
| [bs-import](crates/bs-import/README.md) | Opens KiCad, EasyEDA Pro, Altium, LTspice and Multisim schematics and SPICE netlists as `.bsc` circuits, with an import report. | `src/lib.rs`: `read_ir`, `read_circuit`, `import`, `import_ir` | `bs-engine` (tests only) | `bs-cli`, `bs-wasm`, `src-tauri` |
| [bs-parts](crates/bs-parts/README.md) | The `.bspart` part format: reader, checker against templates, mapping to a `.bsc` device, and the quick-model fits from datasheet numbers. | `src/lib.rs`: `load`, `validate`, `to_bsc_part`. `src/quick.rs` | templates from `parts/templates/` (embedded by `build.rs`) | `bs-models`, `bs-cli`, `bs-wasm` |
| [bs-update](crates/bs-update/README.md) | Makes, signs (Ed25519), checks and applies update patches, and asks for a newer version. | `src/patch.rs`: `make`, `read`, `apply`, `recover`. `src/net.rs`: `check`, `download`. `src/bin/bs-patch.rs` | `ed25519-dalek`, `sha2`, `zip`, `ureq` (feature `net`) | `src-tauri` |
| [bs-cols](crates/bs-cols/README.md) | Keeps the number columns of a big result out of `serde_json::Value`, so a long transient costs 8 bytes per number on its way to the page. | `src/lib.rs`: `Scope`, `ser`, `de` | `serde`, `serde_json` | `bs-engine`, `bs-ngspice`, `bs-cli`, `src-tauri` |
| [pxfm-fma](crates/pxfm-fma/README.md) | A copy of the `pxfm` correctly rounded maths library with its fused multiply-add paths switched on and picked at run time. Every `exp`, `ln`, `pow` and `sin` of the engine goes through it, so results have the same bits on every CPU, in the native build and in WebAssembly. | `src/dispatch.rs`, called from `crates/bs-engine/src/math.rs` | `pxfm` | `bs-engine` |
| [bs-unzip](crates/bs-unzip/README.md) | Unpacks the model library zip inside the Windows setups, with long paths and names as stored in the zip. | `src/main.rs` | `zip` | `scripts/installer/model-library.nsi` |

### The desktop app (`src-tauri/`)

[src-tauri](src-tauri/README.md) is the Tauri 2 crate `betterspice`. `src/lib.rs` opens the window, starts the file
watcher (`watcher.rs`) and the control API for agents (`agent_api.rs`), and registers every command the page can call in
one `generate_handler!` list. The commands are thin: `commands.rs` (`simulate`, file open and save), `models.rs` (accurate
runs and model text), `import.rs`, `report.rs`, `update.rs`, `bugreport.rs`. `packed.rs` sends big results as one binary
buffer instead of JSON, and `live_native.rs` runs `bs-live` sessions on their own threads behind a `bslive` URI scheme.
The page reaches all of it through `ui/src/agent/desktop.ts`.

### The UI (`ui/`)

[ui](ui/README.md) is a Vite project with four builds from one source tree: the desktop page, the browser build, the
hosted web app (`vite-web.ts`) and the read-only share viewer (`viewer.html`). The source is [ui/src](ui/src/README.md):

| Folder | What it does |
|---|---|
| [state/](ui/src/state/README.md) | Preact signals shared by everything. `circuit.ts` holds the open document, the selection, undo and the one edit function `applyOps`. `sim.ts` drives the live engine and publishes its frames. `ui.ts` is the shell's state. |
| [editor/](ui/src/editor/README.md) | The schematic canvas (`editor.ts`, Canvas2D with WebGL2 layers in `gl.ts` and `dotsgl.ts`) and the pure document operations (`docops.ts`). Symbols are in `editor/symbols/`. |
| [engine/](ui/src/engine/README.md) | How the page runs simulations. `index.ts` (`createEngine`) picks `WasmEngine` from `wasm.ts`, or the TypeScript fallback engine in `engine/js/` when the WASM package cannot load. `engine/live/` runs the live engine in a Web Worker. |
| [panels/](ui/src/panels/README.md) | The docked tools: library, inspector, scope, measurements, analysis (Simulate and the other analyses), examples, report, the Part Wizard, and more, one folder each. |
| [shell/](ui/src/shell/README.md) | The window: `App.tsx` assembles menus, toolbar, tabs, panels and the canvas. `commands.ts` is the command registry for menus, palette and hotkeys. `adapters.ts` is where the panels reach the editor, state and engines, including `runAnalysis`. |
| [agent/](ui/src/agent/README.md) | The page side of the desktop link: `desktop.ts` wraps the Tauri commands, `bridge.ts` answers agent requests, `packed.ts` decodes packed results. |
| [calc/](ui/src/calc/README.md) | The 17 engineering calculators (filters, dividers, buck, op-amp, trace width and others). |
| [web/](ui/src/web/README.md) | Code that only the hosted web app loads: file handles, share links, the version check, the user's own model files. |
| Others | `logic/` (logic analyzer decoders), `guide/` (in-app guide), `tutorial/`, `symbol-editor/`, `import/`, `share/`, `viewer/`, `styles/` (design tokens). Each has its README. |

### Everything else

| Folder | What it holds |
|---|---|
| [web/](web/README.md) | The Cloudflare Worker behind the hosted web app: share links in a D1 database, the remote MCP endpoint (`claude.js`) that relays to a paired browser tab, link previews. `web/report/` is the problem-report Worker. |
| [tools/](tools/README.md) | Developer tools run from the repository root: the test tier runner (`tools/test`), the real-app QA scripts (`tools/qa`), the model catalog pipeline (`tools/model-index`), the manual build (`tools/manual`), the writing lint (`tools/voice`), the README check (`tools/codedocs`) and more. |
| [scripts/](scripts/README.md) | Build helpers (`build-wasm.ps1`, `build-wasm.sh`, `ensure-wasm.mjs`, `prepare-bundle.mjs`), the installers (`scripts/installer`), the release chain (`scripts/release`) and the web deploy (`scripts/web`). |
| [verification/](verification/README.md) | The accuracy suite: circuits with `.verify.json` sidecars that `bspice verify` runs against ngspice, the specs that generate more of them, and the last reports. |
| [examples/](examples/README.md) | The 1,007 example circuits as `.bsc` files, one folder per category, with `index.json` and the generators in `examples/_src`. The app's copy is `ui/public/examples`. |
| [parts/](parts/README.md) | `.bspart` parts (`parts/library`) and the templates per part kind (`parts/templates`) that `bs-parts` embeds. |
| [library/](library/README.md) | Records about the vendor model library: the licences of its sources and the list of retired models. The model files themselves are not in git. |
| [tests/](tests/fixtures/README.md) | Shared fixtures (import files, UI baselines) and the frozen 1.x compatibility corpus (`tests/compat`). |
| [nix/](nix/README.md) | The NixOS package, with `flake.nix` and `default.nix` at the root. |
| [docs/](docs/README.md) | Contracts, formats and guides. |

## How it fits together

### (a) You draw a wire and the live view updates

1. The canvas is the `Editor` class in `ui/src/editor/editor.ts`, mounted by `EditorCanvas.tsx`. When you finish a wire,
   `Editor.drawWire` builds the op with `drawnWireOp` (`editor/wireJoin.ts`) and calls `applyOps` in
   `ui/src/state/circuit.ts`. Every edit takes this path: a mouse edit, a hotkey, a paste and an AI agent's edit all
   become ops (`{op:'wire',a,b}`, `{op:'add',part}`, `{op:'set',id,key,value}`, defined in `editor/docops.ts`).
2. `applyOps` makes a new document by running `applyOp` for each op (the old one is kept for undo), records the change
   in the activity log with its author (`user` or `ai:<name>`), and calls `emit` with the kind of change: `topology`
   when nets may have changed, `params` when only values did.
3. `ui/src/state/sim.ts` listens with `onChange`. A topology change goes to `editEngine`, then `sendEdit`, which
   flattens a document with sheets into one level (`engineInput`) and posts `{t:'edit', doc}` to the live worker through `LiveClient`
   (`engine/live/client.ts`). While one edit is in flight, only the newest waiting document is sent, so a drag on a big
   board sends one edit per engine round trip.
4. In the worker (`engine/live/live.worker.ts`), `LiveCore` (`engine/live/core.ts`) handles `edit`: it calls
   `WasmEngine.edit` (`engine/wasm.ts`), which calls `Engine::edit` in `crates/bs-wasm/src/lib.rs`, which loads the new
   circuit with `bs_engine::load` and hands it to `Live::edit` in `crates/bs-engine/src/live.rs`. `Live::edit` keeps the
   state of every net that survived the edit, so a capacitor keeps its charge across an edit elsewhere.
5. `LiveCore` keeps stepping (`kick`, then `Live::advance` under a time and step budget), and posts frames back: node
   voltages, pin currents into each part, scope rows. `sim.ts` publishes them as the signals `frame` and `readoutFrame`.
6. The editor has an `effect` on `readoutFrame` that marks the canvas dirty, and the next animation frame redraws wire
   colours, current dots and readouts. Wire currents come from the pin currents by the tree method.

On the desktop app a heavy circuit can run in the app process instead of WebAssembly: `engine/live/native.ts` stands in
for the WASM `Engine` with the same methods and sends each call over the `bslive` URI scheme to a `bs_live::Session` in
`src-tauri/src/live_native.rs`. The live worker drives both the same way, and both use the same maths library, so the
frames have the same bits. When the WASM package cannot load at all, `createEngine` falls back to `JsEngine`
(`engine/js/JsEngine.ts`), a TypeScript port of the device models.

### (b) Simulate runs a transient

1. The Analysis view (`ui/src/panels/analysis/AnalysisView.tsx`, setup in `SimSetup.tsx`, state in `state.ts`) calls
   `runAnalysis` in `ui/src/shell/adapters.ts`.
2. On the desktop app, `runAnalysisOn` takes `nativeAnalysis` for a transient, AC, DC sweep or operating point. It calls
   `simulate` in `ui/src/agent/desktop.ts`, which invokes the Tauri command `simulate_packed` (`src-tauri/src/packed.rs`,
   with `simulate` in `src-tauri/src/commands.rs` as the plain JSON form). Both run `simulate_blocking` from
   `commands.rs` on a worker thread.
3. `simulate_run` decides the engine. If the circuit needs the ngspice path for its vendor models (`accurate::needed`,
   which is `bs_cli::mcp::accurate_needed`), it calls `bs_models::accurate::simulate_accurate`: the
   engine's netlist with the vendor definitions spliced in, run in ngspice through `bs_ngspice::run_ngspice`. Otherwise
   it calls `bs_cli::sim::simulate_in`, which runs `bs_engine::analysis::tran`.
4. The result travels back as one binary buffer: a JSON header and the raw `f64` columns, which `bs-cols` writes
   straight from the engine's vectors. `ui/src/agent/packed.ts` (`unpackResult`) turns it back
   into the same object, with typed arrays instead of copies.
5. `WaveView.tsx` plots the result (Canvas2D, with a WebGL2 path in `plotGl.ts`).

In the browser there is no Tauri: `builtInAnalysis` calls `engineTran` (`panels/analysis/engineRun.ts`), which runs
`tranPick` of the WASM package in a worker pool (`pool.ts`, `analysis.worker.ts`, `tranCore.ts`). It is the same
`bs_engine::analysis::tran` code, so a circuit without vendor models gives the same numbers in both.

### (c) A vendor SPICE model becomes a library part

1. The vendor files (about 160,000 models from makers' sites and open collections) are not in git. The indexer
   `tools/model-index/index.py` scans them and writes metadata-only shards to `ui/public/catalog/`
   (`models-<kind>.json`, `categories.json`). `tools/model-index/rebuild.py` runs the whole chain in order.
2. `bspice models validate` (`crates/bs-models/src/validate.rs`) parses each model (`parse.rs`), extracts it with what it
   uses (`deck.rs`, `resolve.rs`), converts the dialect (`convert.rs`) and runs device-class benches in ngspice. The result
   per model is `works`, `converted`, `encrypted` or `broken`, in `ui/public/catalog/model-status/`.
3. A discrete `.model` card (diode, BJT, MOSFET, JFET) maps onto the engine's own device (`map.rs`), written to
   `model-params/`. A subcircuit gets a live-view equivalent from `bspice models equiv` (`equiv.rs`), a part of the
   engine's own fitted to the vendor model's curves, written to `model-equiv/`.
4. The library panel (`ui/src/panels/library/Library.tsx`) loads the shards through `catalog.ts` and lists each model by
   the taxonomy (`taxonomy.ts`). Placing one (`placeItem` in `place.ts`) puts a part on the schematic that names its vendor
   model, with the fitted live-view parameters for a `.model` card, or with the equivalent (`p.equiv`, from `equivs.ts`)
   for a subcircuit.
5. The live view runs the engine's own device. For a subcircuit, `crates/bs-engine/src/devices/subckt.rs` reads `p.equiv`
   and runs the equivalent part. Simulate ignores the equivalent and runs the vendor file itself in ngspice, path (b)
   step 3. The details and every catalog file are in [docs/MODELS.md](docs/MODELS.md).

### (d) An AI agent drives the app through MCP

1. The agent starts `bspice mcp` (`crates/bs-cli/src/mcp.rs`), an MCP server over stdio with one tool per action
   (`open_circuit`, `apply`, `simulate`, `screenshot` and the rest, listed in [docs/AGENT_API.md](docs/AGENT_API.md)).
   Every call goes through `Session::call_tool`, which first runs the drawing gate (`src/drawing.rs`): a schematic the
   user sees must use library symbols and drawn wires, with no shorts or drawing faults.
2. If the desktop app is running, the session connects to its control API, `ws://127.0.0.1:47800` with the token from
   the user's settings folder, and forwards the call as JSON-RPC 2.0. Otherwise it works headless on files with
   `doc.rs` and `sim.rs`.
3. In the app, `src-tauri/src/agent_api.rs` runs the protocol core `bs_cli::hub::Hub` and sends each request to the
   window as the Tauri event `agent://request`.
4. `ui/src/agent/bridge.ts` listens for that event and calls the same functions the user's actions call:
   `applyOps` with author `ai:<name>`, selection, view focus, Simulate. It replies with the `agent_reply` command. The
   user sees each change as it lands, and the activity panel lists it with the agent's name.
5. Changes the user makes go the other way as events (`circuit.changed`, `selection.changed`, `sim.state`), which the
   agent reads with `get_events`.

`bspice serve` runs the same hub for the browser UI in development. The hosted web app has its own remote MCP endpoint
in `web/claude.js`, which relays tool calls to a browser tab the user paired.

### (e) An update is found and applied

1. `ui/src/shell/Updates.tsx` calls `update_check` in `src-tauri/src/update.rs`, at most once a day when it runs on
   its own (`bs_update::schedule`).
2. `bs_update::net::check` (`crates/bs-update/src/net.rs`) first reads a small signed `latest.json` from the project's
   site and asks the GitHub Releases API only when that file is missing or does not verify. The manifest (`app.json` of
   a release) lists each package with its platform, kind, the oldest version it applies to, size and SHA-256.
   `choose` picks the package for this install.
3. `update_install` downloads it (`net::download`), checks it (`net::verified`) and installs it. A patch is a zip of the
   changed files with a `patch.json` signed with Ed25519 (`sign.rs`). `patch::apply` checks the signature and the
   installed version and writes the files under a lock with a journal. At every start `patch::recover` rolls back an
   unfinished journal and deletes the old files of a finished one.
4. Where the user cannot write the install folder (a `.deb` or Arch package), the app runs the patch through `pkexec`.
   Patches are made on the build PC by `bs-patch` (`src/bin/bs-patch.rs`) and published by `scripts/release/release.py`.
   The steps are in [docs/RELEASING.md](docs/RELEASING.md).

### (f) `bspice verify` compares with ngspice

1. `bspice verify verification/circuits` (`cmd_verify` in `crates/bs-cli/src/main.rs`) calls `bs_verify::verify_file`
   for each `.bsc`.
2. `verify_file` reads the `.verify.json` sidecar next to the circuit (which analyses, which signals, which tolerance
   class), or builds one with `auto_spec`. It runs our engine (`bs_engine::analysis`) and writes the same circuit as an
   ngspice netlist with `bs_engine::export::to_spice`, which it runs through `bs-ngspice`.
3. Both results go onto common time or frequency points and are compared signal by signal against the class tolerances
   (exact class: 1e-6 V on an operating point, 0.1 % of the signal range on a transient, 0.01 dB and 0.1 degree on AC). A
   difference that was proven to be ngspice's error, against a reference independent of both, is listed in the sidecar
   as a known difference and printed `PASS!`, never as a plain pass.
4. `bs_verify::html::verify_report_with` writes `verification/report.html` with overlay plots, and the command updates
   `verification/status.json`. The method and the current results are in [docs/VERIFICATION.md](docs/VERIFICATION.md).

## Processes at run time

```mermaid
flowchart LR
  subgraph App["Desktop app process (src-tauri)"]
    rust["Rust side: commands, packed results, file watcher"]
    hub["Control API 127.0.0.1:47800 (bs_cli::hub)"]
    native["bs-live sessions (one thread each)"]
    subgraph WebView["Webview"]
      page["UI thread: editor, panels, state"]
      worker["Live worker: LiveCore + WASM engine"]
      pool["Analysis worker pool (browser runs)"]
    end
  end
  ng["ngspice worker process (when ngspice is busy or has exited)"]
  mcp["bspice mcp (started by the agent)"]
  agent["AI agent"]

  page <--> worker
  page <--> pool
  page <-- "invoke / events" --> rust
  worker <-- "bslive URI scheme" --> native
  rust --> ng
  agent <-- stdio --> mcp <-- "WebSocket JSON-RPC" --> hub
  hub <-- "agent://request / agent_reply" --> page
```

ngspice runs inside the app process through `bs-ngspice`. A second run while it is busy, and every run after a deck that
made ngspice call its exit handler, goes to a separate worker process (`crates/bs-ngspice/src/pool.rs`).

## Data formats

| Format | What | Where it is defined |
|---|---|---|
| `.bsc` | A circuit: JSON, version 1. Parts with pins on grid points, wires, labels, probes, sheets, simulation settings. Connectivity comes from geometry. | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) ("Circuit file"), [docs/schema/bsc.schema.json](docs/schema/bsc.schema.json), pin orders in [docs/DEVICES.md](docs/DEVICES.md) and [docs/DEVICES_EXT.md](docs/DEVICES_EXT.md), the 1.x promise in [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) |
| `.bspart` | One real component: maker, package, pins, datasheet numbers, limits, model and symbol. | [docs/BSPART.md](docs/BSPART.md), [docs/schema/bspart.schema.json](docs/schema/bspart.schema.json), `crates/bs-parts` |
| `.bssym` | A schematic symbol (also the `symbol` section of a `.bspart`). | [docs/SYMBOL_FORMAT.md](docs/SYMBOL_FORMAT.md) |
| Catalog | `ui/public/catalog/`: model shards, status, live-view parameters, equivalents, key figures, taxonomy. | [ui/public/README.md](ui/public/README.md), [docs/MODELS.md](docs/MODELS.md) |
| `.verify.json` | The sidecar of a verification circuit: analyses, signals, class, known differences. | [docs/VERIFICATION.md](docs/VERIFICATION.md) |
| Patches | `patch.json` in a patch zip, `app.json` per release, `latest.json` on the site. | [docs/RELEASING.md](docs/RELEASING.md), `crates/bs-update/src/patch.rs` |
| Agent protocol | MCP tools and the JSON-RPC methods of the control API. | [docs/AGENT_API.md](docs/AGENT_API.md) |

## Tests

| What | Where | How to run |
|---|---|---|
| Everything, in tiers | `tools/test/run_tier.py` reads `tiers.json` and `tiers.d/` | `python tools/test/run_tier.py quick` (also `prerelease`, `weekly`). See [tools/test/README.md](tools/test/README.md). |
| Rust unit and integration tests | `src/` test modules and `crates/*/tests/` | `cargo test -p bs-engine` (any crate name). Tests that need ngspice skip without it. |
| UI tests | `ui/tests/*.test.mjs`, pure modules loaded in Node | `node --test ui/tests/<name>.test.mjs`, or `python tools/test/ui_tests.py` |
| Engine against ngspice | `verification/circuits` and the examples | `bspice verify verification/circuits` |
| The real app | `tools/qa` (scripts that drive the built app), `tools/qa/ui-suite`, `tools/qa/live` | entries in the tiers, each script's header says how to start it |
| Supply chain (crates with known advisories, licences, sources) | `deny.toml` and `.cargo/audit.toml` at the root, entries `supply-deny` and `supply-audit` in `tools/test/tiers.d/ia5.json` | `cargo deny check` and `cargo audit` (install: `cargo install --locked cargo-deny cargo-audit`). Run in the prerelease and weekly tiers. |
| Writing and READMEs | `tools/voice`, `tools/codedocs` | `node tools/voice/check.mjs`, `node tools/codedocs/check.mjs` (both run in `ui/tests/voice-lint.test.mjs`) |

## Building

The developer setup (Node, Rust, wasm-pack, ngspice) is in [docs/GETTING_STARTED.md](docs/GETTING_STARTED.md). The UI
commands are in [ui/README.md](ui/README.md). The release builds and installers are in
[docs/RELEASING.md](docs/RELEASING.md). `npm run dev` in `ui/` rebuilds the WASM engine first when an engine source is
newer (`scripts/ensure-wasm.mjs`).

## Limits

- **Approximate parts.** The exact class (resistors, capacitors, inductors, sources, diodes, BJTs, MOSFET levels 1 to 3,
  JFETs, controlled sources, transformers) uses ngspice's equations and is checked against ngspice. Power blocks,
  controller ICs, mixed-signal blocks and the op-amp macromodel are approximate, compared against a reference circuit and
  marked with their measured error. The table is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), the per-type notes in
  [docs/EXT_MODELS.md](docs/EXT_MODELS.md).
- **The live view of a vendor subcircuit is a fit.** Its equivalent is one of the engine's own parts fitted to the vendor
  curves. Only Simulate runs the vendor file, in ngspice. A vendor subcircuit without an equivalent is an IC box whose pins
  the live view leaves open.
- **What needs ngspice.** Simulate with vendor models, `bspice verify`, the model validation and the catalog pipeline.
  Without the ngspice library these report that it is missing, and the ngspice tests skip. PSpice-encrypted models need PSpice for TI,
  which runs on Windows or under Wine.
- **Desktop only.** The full vendor library and ngspice, the native live engine (`bs-live`), the local control API and
  `bspice mcp` against the open window, updates and patches, save in place. The web app runs the built-in engine with
  about 600 openly licensed models and the user's own model files.
- **Datasheet checks.** Comparing models with their datasheets covers a small part of the library so far. The README's
  accuracy section gives the current count.
