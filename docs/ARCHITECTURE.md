# BetterSPICE architecture and contracts

This file describes how BetterSPICE is built and the contracts between its parts.

## Stack

| Layer | Tech | Where |
|---|---|---|
| Desktop shell | Tauri 2 (Rust) | `src-tauri/` |
| Simulation engine | Rust, no unsafe in core | `crates/bs-engine/` |
| Engine in the UI | same crate compiled to WebAssembly via wasm-bindgen | `crates/bs-wasm/` → `ui/src/engine/wasm/pkg/` |
| Fallback engine in the UI | TypeScript port of the engine (every part type, the same device equations, event location, truncation-error steps, the MCU language and a Rhai subset), used only when the WASM engine cannot load | `ui/src/engine/js/` |
| Accurate / vendor-model runs | ngspice shared library, loaded at runtime | `crates/bs-ngspice/` |
| Part standard | `.bspart` files, JSON Schema | `crates/bs-parts/`, `docs/BSPART.md`, `parts/` |
| UI | TypeScript + Preact + Vite, Canvas2D renderer | `ui/` |
| Example circuits | `.bsc` files | `examples/` |
| Model catalog | generated JSON index of SPICE model files | `tools/model-index/` → `ui/public/catalog/` |

The live view runs the engine as WASM inside the webview (zero IPC, also runs in a plain browser for tests and screenshots). The **Simulate** button runs the native engine (and ngspice when a vendor model needs it) through a Tauri command, in a worker thread, and streams results back.

## Circuit file: `.bsc` (JSON, version 1)

`"bsc"` is the format version, the number 1 (`1.0` is read as 1, from 0.8.0 also by the engine and `bspice app`). Any other value, and a part without an id or with a repeated id, is refused by the app, the engine and the CLI alike with `E_PARSE` ("Unsupported .bsc version").

What 1.x promises about this format, how a change is versioned and the frozen test corpus: [COMPATIBILITY.md](COMPATIBILITY.md).

```json
{
  "bsc": 1,
  "name": "Buck, 12 V to 5 V",
  "category": "Switching converters",
  "description": "One line: what to watch.",
  "sim": { "dt": 1e-7, "speed": 1e-4, "vRange": 15, "simulate": { "stop": 0.01, "maxStep": 1e-7 } },
  "parts": [
    { "id": "R1", "type": "res", "pins": [[10, 4], [10, 8]], "p": { "r": 1000 } },
    { "id": "M1", "type": "nmos", "variant": "power", "pins": [[20, 4], [16, 6], [20, 8]], "p": { "vto": 2, "kp": 5, "bodyDiode": true } }
  ],
  "wires": [[10, 4, 20, 4]],
  "labels": [{ "name": "VOUT", "at": [30, 4] }],
  "probes": [{ "label": "V out", "kind": "v", "at": [30, 4] }, { "label": "I L1", "kind": "i", "part": "L1" }]
}
```

- Optional top-level keys (v1 additions):
  - `"power": [{ "net": "VCC", "at": [x, y], "style": "bar|arrow|gnd|chassis", "rot": 0-3, "mirror": false, "v": 5 }]`: power flags; same net name = same net, globally. A flag with a voltage `v` (number or text like "-3.3V", any sign) is also an ideal DC source from its net to the main ground: while netlisting, `circuit.rs` adds one `vdc` part `PWR_<net>` per such net (its second pin on a private point joined to ground by a label), so the live view, Simulate, the SPICE export and every analysis treat it as a source; the JS fallback engine does the same (`ui/src/engine/powerSource.ts`). Flags of one net share the source; two voltages on one net is an error naming both flags; another source on the net is the usual `E_VSRC_LOOP`. A flag without `v`, and a ground flag, stay pure names (files without `v` netlist exactly as before).
  - `"globals": [{ "name": "SDA", "at": [x, y] }]`: global labels (across sheets). Plain `labels` stay local to their sheet.
  - `"graphics": [{ "kind": "text|line|rect|circle|arc|polyline", "at": [x, y], "to"?: [x, y], "pts"?: [[x, y]...], "text"?: "...", "size"?: 1 }]`: no electrical meaning (notes, frames, imported decorations). Coordinates may be fractional.
  - `"sheets": [{ "id": "S1", "name": "Power", "file": "power.bsc" | "doc": {…embedded .bsc…}, "at": [x, y], "size": [w, h], "pins": [{ "name": "VIN", "side": "l", "offset": 2 }] }]`: hierarchical sheets; inside the child, `"ports": [{ "name": "VIN", "at": [x, y] }]` connect to the parent sheet pin of the same name. The engine flattens with instance prefixes (`S1/R3`). A sheet `file` is read only from inside the folder of the circuit that was opened: a path relative to the parent file's folder, a subfolder is fine. A path with a drive, share or root is refused and not read, and so is one that climbs out of that folder with `..` or leaves it through a link (the folder is resolved with links followed before any read or write, in the engine and in the desktop commands `read_sheet_text` and `write_sheet_text`), and so is a sheet file over 64 MB.
- A current probe (`"kind": "i"`) reads the current into a part's pin: pin 0 of a multi-pin part unless it has
  `"pin": k` (the index in the part's pin order in DEVICES.md, e.g. `{ "label": "I b", "kind": "i", "part": "Q1", "pin": 1 }`
  is the base current of an npn). A two-pin part's current is the current into its first pin.
- A **quantity probe** (`"kind": "q"`, from 1.0.0) shows a physical quantity of a part: `{ "label": "rpm M1", "kind": "q", "part": "M1", "q": "rpm", "value": true }` reads readout `q` of `part` (a motor's `rpm`, `angle`, `torque`, `back_emf`; a relay's `state`; a thermistor's `T`; the keys of each type are in docs/DEVICES_EXT.md, "Physical quantities per type"). On the canvas it sits on the part (a small square at the body's top right corner, its tag outside the body, the live value beside the name when `value` is true); in the scope, Simulate, the Measurements panel and the agent tools it is the engine signal `@M1[rpm]` in the readout's unit. Renaming the part renames the probe's `part`, deleting the part deletes the probe. A `"q"` probe without `part` or `q` is read as before 1.0.0 (a current probe of its part). An app older than 1.0.0 opens such a file and shows the probe as the part's current probe (its kind rule: a probe with `part` and no `at` reads the part's current); the keys stay in the file.
- A probe may carry `"name"` (the user's own name, shown in place of the automatic one `label` in every view; absent means the automatic name, and `label` stays its id) and `"color"` (its trace colour, stored when the probe is made; a probe without one, from an older file, gets the colour it showed). A voltage and a current probe made together share a `"pair"` value. Optional `"tag"` (dragged tag position), `"scope"` (pane index) and `"value"` are layout only.
- Coordinates are integer **grid units** (1 unit = 20 world px at zoom 1).
- `pins` lists each terminal's grid point **in the order given in `docs/DEVICES.md`** for that type. Connectivity comes from geometry: pins and wire endpoints on the same grid point are one net; labels with the same name join nets; `gnd` parts join net 0. Wires join only at endpoints (the editor splits wires at T-junctions).
- `logic` (optional, UI only, the engines ignore it) holds the logic analyzer's protocol decoders, so a circuit opens with them: `"logic": { "decoders": [{ "kind": "uart", "ch": { "line": "U1.out0" }, "uart": { "baud": 9600, "bits": 8, "parity": "none", "stop": 1, "invert": false, "msbFirst": false } }, { "kind": "i2c", "ch": { "scl": "SCL", "sda": "SDA" } }, { "kind": "spi", "ch": { "clk": "U1.out1", "mosi": "U1.out2", "miso": "", "cs": "U1.out0" }, "spi": { "cpol": 0, "cpha": 0, "bits": 8, "msbFirst": true, "csActiveLow": true } }] }`. Since 0.4.1 also `{ "kind": "can", "ch": { "line": "U1.RX" }, "can": { "rate": 500000, "samplePoint": 0.7 } }`, `{ "kind": "onewire", "ch": { "line": "BUS" }, "onewire": { "overdrive": false } }`, `{ "kind": "pwm", "ch": { "line": "U1.PWM" }, "pwm": { "activeLow": false } }` and `{ "kind": "manchester", "ch": { "line": "MAN" }, "manchester": { "rate": 10000, "convention": "ieee", "bits": 8, "msbFirst": true } }` (`convention` `ieee` or `thomas`; `rate: 0` finds it from the shortest pulse). `ch` names Logic tab channels by role (UART, CAN, 1-Wire, PWM and Manchester `line`; I2C `scl`, `sda`; SPI `clk`, `mosi`, `miso`, `cs`): a device channel (`U1.out0`, `U1.TX`) or the label of a probe with `"logic": true` (a net thresholded at the probe's `thr` volts). `baud: 0` finds the rate from the shortest pulse. Settings left out take these defaults; unknown kinds are skipped. The Logic tab writes the key as one undo step per change (the `doc` op, key `logic`), and agents set it the same way. Channel names, colours and buses are not saved.
- `sim.temp` (0.9.0, °C, a number or text) is the circuit temperature: `bs_engine::temperature::apply` hands it to every part whose model depends on it, the ngspice netlist gets `.temp`, and without it each part keeps its own default (27 °C semiconductors, 25 °C references and op-amp drift). An unusable value gives `W_TEMP`.
- `sim.simulate` sets the transient defaults the Analysis panel opens with: `stop`, `maxStep`, and optionally `method` (`trap` | `gear` | `be`) and `uic` (`true`: start from initial conditions, no operating point, like a power-up from 0 V).
- `sim.tf` sets the `.tf` analysis' defaults: `source` (the input source) and `output` (the output net, or `OUT,REF` for a difference). The call's `--source` / `--output` wins, then the file, then the defaults: the first independent source, and the net `OUT`, else the first probe's net, else the only non-ground net. A present but bad value is `E_PARAM`; `--out csv` is `E_FORMAT` (a transfer function is one row of numbers, not a waveform).
- `sim.four` sets the `.four` analysis' defaults: `freq` (the fundamental, Hz; also `f0`), `node` (the signal to analyse; also `output` / `signal`), `harmonics` (1 to 50), `grid` (points per period), `periods` and `settle`, and optionally the transient's `stop` / `maxStep`. The call's options win, then the file, then the defaults: the first source that sets a frequency, the same net rule as `sim.tf`, 9 harmonics, 200 grid points per period, 1 period and no settling guard; the transient falls back to `sim.simulate` and then to the analysis' plan (three run-up periods at four points per grid interval). A present but bad value is `E_PARAM`; `--out csv` is `E_FORMAT`.
- `sim.failure` (introduced with the failure report in 1.2.0; `temperature`, `rateSpread` and `structure` extended it in the same release) is the saved failure-analysis setup: `{missionHours, analysis?, maxDepth?, temperature?, rateSpread?, structure?}`. The report's `failure` section reads it and runs the FMEA (stage 1 single faults, stage 2 cascades) and the first-order probability over `missionHours` (stage 3); the `fmea` tool and `bspice app fmea` take the same fields as arguments. `analysis` defaults to `op`; `maxDepth` defaults to 3 and 0 gives stage 1 alone; `temperature` (degC) scales the estimate's rates by the Arrhenius factor with the table's activation energy per kind; `rateSpread` (1 = off) is the declared input bracket factor; `structure` (`{groups: [{parts, k?}]}`) declares parallel (`k` omitted) and k-of-n groups in series with the unnamed parts. Without the block the section says how to add one.
- `sim.sens` sets the `.sens` analysis' defaults: `output` (the output net, `OUT,REF` for a difference) and `param` (the row filter: a list of `R1`, `R1.r` or `r` entries). The call's `--output` / `--param` wins, then the file, then the same net rule as `sim.tf`. A present but bad value is `E_PARAM`; `--out csv` writes the sensitivity table.
- `p` holds parameters in SI units, plain numbers. Unknown keys are kept and ignored.
- `sliders` (optional, UI only, the engines ignore it) remembers the inspector slider range per parameter key: `"sliders": { "v": { "min": -12, "max": 12, "log": false } }`. `log` applies only when `min` and `max` are on the same side of zero. It belongs to that part until the part is deleted: it is kept when the slider moves, through Undo and Redo, in the file and in a copied or duplicated part, and a newly placed part has none (the default range). Setting it in the Inspector marks the circuit edited but adds no undo step (state/circuit.ts `view`, editor/sliderKeep.ts). Older versions read it the same way, and the engines, the SPICE export and `bspice verify` never read it.
- `card` (optional, UI only, the engines ignore it, from 1.2.0) is the part's pinned live values card on the schematic: `"card": { "dx": 4, "dy": -3, "fold": true }`, the card's top-left corner from the centre of the part's body in grid units, and `fold` when it shows as one line. Like `sliders` it is the part's own view setting: setting, moving or removing it adds no undo step, it stays through Undo and Redo, and copy / paste and delete + Undo carry it (`ui/src/editor/pinCards.ts`, `sliderKeep.ts`).
- `variant` selects the symbol drawing (and for op-amps the pin count). It never changes physics unless DEVICES.md lists the change.
- `bypass` (optional, from 0.9.0) leaves a part out of the simulation while it stays in the drawing, the file, the parts list and the BOM: `"bypass": "open"` is the part not fitted (exactly the circuit with the part deleted: its pins stay where they are wired, a net only it held floats and the floating-net diagnostics name it, "R5 is bypassed (open), so net X floats"); `"bypass": "short"` is a wire from its first pin to its second, for a part with exactly two pins (exactly the circuit with that wire drawn instead of the part; the two nets become one, named by the usual rules). Absent or `null` means in the circuit. While netlisting, `circuit.rs` (`take_bypassed`) removes the part and, for a short, adds the wire, before anything else reads the parts, so the live view, Simulate (own engine and the ngspice deck), the SPICE export (a `* R5 bypassed (open: left out)` comment instead of the card), `bspice verify`, the report, tolerance runs, parameter steps and the agent API all see the same circuit, to the last bit. A bypassed part draws no power, has no stress or rating warnings and is not in the energy ledger; its live readings and current probes say "bypassed" instead of a number. Every bypassed part gets one note, `W_BYPASSED`. Any other value, `"short"` on a part without two pins, and a bypassed ground symbol are refused with `E_PARAM` and the part stays in the circuit. The editor, `bspice app` and the agent API set it with the `bypass` op (`{op:'bypass', ids, mode:'open'|'short'|null}`, docs/AGENT_API.md), one undo step for a whole selection. Older versions open such a file and keep the key (unknown keys survive); they simulate the part as if it were not bypassed.

## Engine API (`bs-engine`)

```rust
pub fn load(json: &str) -> Result<Circuit, Vec<Diag>>;          // parse + netlist + validate
pub struct Live;                                                  // live transient
impl Live {
    pub fn new(c: &Circuit) -> Result<Live, Vec<Diag>>;         // includes DC operating point
    pub fn advance(&mut self, sim_seconds: f64, max_wall_ms: f64) -> Report; // steps until either limit
    pub fn frame(&self) -> &Frame;                               // latest node voltages + part pin currents
    pub fn set_param(&mut self, part: &str, key: &str, value: f64) -> Result<(), Diag>;
    pub fn edit(&mut self, c: &Circuit) -> Result<(), Vec<Diag>>; // topology edit, keeps state where nets survive
}
pub mod analysis {                                                // used by Simulate (native) and WASM
    pub fn op(c: &Circuit) -> Result<OpResult, Vec<Diag>>;
    pub fn tran(c: &Circuit, stop: f64, max_step: f64) -> Result<Waves, Vec<Diag>>;
    pub fn ac(c: &Circuit, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<AcResult, Vec<Diag>>;
    pub fn dc_sweep(c: &Circuit, source: &str, start: f64, stop: f64, step: f64) -> Result<Waves, Vec<Diag>>;
}
```

`Frame` = `{ t, node_v: Vec<f64> (index = net id), pin_i: Vec<Vec<f64>> (per part, per pin, current INTO the part), net_of_point: map grid point -> net }`.
The UI computes wire currents from pin currents with the tree method (`wireCurrents`). A power flag with a voltage, a ground, a net label and a sheet port bring or take what the parts on their net do not balance.

## Diagnostics: no vague errors, ever

Never "Convergence failed". Every problem is a `Diag`:

```rust
pub struct Diag {
    pub severity: Severity,        // Error | Warning
    pub code: &'static str,        // E_FLOATING_NET, E_VSRC_LOOP, E_NEWTON, ...
    pub message: String,           // one direct sentence naming the thing: "Net N4 (C1 pin 2, R3 pin 1) has no DC path to ground."
    pub fix: String,               // one short action: "Add a resistor to ground or connect C1."
    pub parts: Vec<String>,        // ids to highlight
    pub at: Vec<[i32; 2]>,         // grid points to highlight
    pub time: Option<f64>,         // simulation time when it happened
}
```

Required codes (detect **before** solving where possible):

| Code | Meaning |
|---|---|
| `E_NO_GROUND` | no main ground part in the circuit (isolated grounds alone are not enough) |
| `E_FLOATING_NET` | a net with no DC path to ground (only caps / current sources / nothing) |
| `E_UNCONNECTED_PIN` (warning) | a pin touching nothing |
| `W_FLOATING_INPUT` (warning) | an input nothing sets: a logic input, transistor gate, amplifier input, enable or MCU input whose net has no DC path to ground, a source or a driving output (an open switch, a capacitor, another input or an open-drain output with no pull-up is not a path). One per part, `parts: [id]`, `at` the floating pins. Pin roles: `crates/bs-engine/src/pin_roles.rs` |
| `E_VSRC_LOOP` | a loop made only of voltage sources and/or inductors |
| `E_VSRC_SHORT` | a voltage source with both pins on the same net |
| `E_ISRC_OPEN` | a current source with no path (series with caps or open) |
| `E_PARAM` | invalid parameter value (names part, key, value, allowed range) |
| `W_PARAM` (warning) | parameters that are valid one by one but do not fit together, so the part runs differently than written: a vpwl repeat time `r` outside its points, a vpulse whose rise + width + fall is longer than its period (says what to change) |
| `W_ISO_TIED` (warning) | an isolated ground domain is wired to the main ground or to another domain (SYMBOLS.md rule 3a) |
| `E_SINGULAR` | matrix singular: names the net or source the bad row belongs to |
| `E_NEWTON` | Newton did not converge: names the device(s) with the largest update, their pin voltages, time and step |
| `E_TIMESTEP` | step fell below minimum: names the device driving it and the time |
| `E_MODEL` | model missing or unsupported construct (names file, line, construct) |
| `E_NUMERIC` | a result is not a finite number (a model overflowed, e.g. a parameter near 1e308 / 1e-308): names the part and pin, or the net; op, tran and live stop instead of returning NaN |

Before reporting `E_NEWTON` the engine must have tried: voltage limiting, step halving down to 1e-15 s, gmin stepping and source stepping (for the DC point).

## AI agent integration (first-class, same as a user)

An AI agent must be able to read and write circuits, parts and symbols, run simulations, and have the user watch it happen in the app. Nothing an agent does is hidden or special-cased.

| Piece | What | Where |
|---|---|---|
| Plain files | `.bsc` circuits and `.bspart` parts are readable JSON with stable ids and JSON Schemas (`docs/schema/bsc.schema.json`, `docs/schema/bspart.schema.json`). An agent can write them with any tool. | `docs/schema/` |
| `bspice` CLI | `bspice validate f.bsc` (prints Diags as JSON), `bspice op f.bsc`, `bspice tran f.bsc --stop 10m --max-step 1u --out waves.csv\|json`, `bspice ac …`, `bspice render f.bsc --png out.png` (schematic picture), `bspice parts list\|show\|new --template ldo`, and also `tf`, `four`, `sens`, `noise`, `pz`, `loopgain`, `report`, `import`, `verify` and `app` (the full list: docs/AGENT_API.md, The shell commands). Exit code 0 = OK, 1 = Diags with errors, 2 = usage error. | `crates/bs-cli/` |
| MCP server | `bspice mcp` speaks Model Context Protocol over stdio: 47 tools, among them `open_circuit`, `get_circuit`, `add_part`, `add_wire`, `set_param`, `delete`, `run_live`, `simulate`, `tolerance`, `fmea`, `measure`, `get_measurements`, `get_waveform`, `screenshot`, `list_parts`, `create_part`, `list_examples` (each one with its arguments: docs/AGENT_API.md). When the desktop app is running, the MCP server forwards to it so the user sees every change live; otherwise it works on files headlessly. | `crates/bs-cli/src/mcp.rs` |
| Control API | the desktop app listens on `127.0.0.1:47800` (WebSocket, JSON-RPC 2.0, token in `%USERPROFILE%/.bspice/agent-token` on Windows, `~/.config/BetterSPICE/agent-token` elsewhere), same method names as the MCP tools. | `src-tauri/src/agent_api.rs` |
| Live reload | the app watches open files; an external write reloads the circuit in place and shows what changed. | `src-tauri`, `ui/src/shell/` |
| Shared view | the AI drives the **same view the user sees**: `view_focus(parts\|points)`, `view_set(zoom, center)`, `select(ids)`, `open_panel(name)`, `set_mode(schematic\|analysis\|split)`, `show_trace(probe)`, `annotate(at, text)` (a pinned note on the canvas), `screenshot()` (returns exactly the user's pixels). While an AI is acting, a top bar reads "Following AI: <name> · <current action>" with a **Take over** button (Esc); the AI's pointer is drawn on the canvas as a labelled cursor moving to whatever it touches, so the user sees each step as it happens. The user can turn off "Follow AI" to keep their own view while edits still appear. | `ui/src/shell/agent-presence`, `src-tauri/src/agent_api.rs` |
| Two-way sync | one document model, one edit API: user edits and AI edits are the same operations (`add_part`, `move`, `set_param`, …). The control API pushes events to subscribed agents (`circuit.changed` with the op list, `selection.changed`, `view.changed`, `sim.state`, `sim.diags`, throttled `sim.frame`), so the AI always sees what the user just did, and the user's view updates on every AI op. Efficient: ops are small JSON patches, not whole files; batched ops (`apply([...ops])`) land as one undo step. | `ui/src/state/circuit.ts`, `src-tauri/src/agent_api.rs` |
| Activity panel | every edit and run is logged with author `user` or `ai:<name>`, time and a one-line summary; clicking an entry highlights the parts it touched. Parts last edited by an AI carry a small `AI` badge in the inspector. | `ui/src/panels/activity` |

## Draft parts and model assignment

- **Draft first, choose later.** Every family has a generic draft part on a hotkey: R resistor, C capacitor, L inductor, D diode, Q BJT (Shift+Q PNP), M MOSFET (Shift+M P-channel), J JFET, U op-amp, K relay, S switch, V source, A AC source, I current source, B power block, X subcircuit/IC, G ground, W wire, P probe. Drafts simulate with sensible default parameters immediately.
- **Three tiers, all with real physics.** *Basic*: every family offers its common variants (diode: standard, zener, Schottky, LED, TVS, varactor; BJT: NPN, PNP, Darlington; MOSFET: N/P enhancement, depletion, power with body diode; op-amp: ideal, general purpose, rail-to-rail, comparator; capacitor: ideal, electrolytic with ESR, ceramic; inductor: ideal, with DCR and saturation; relay: SPST, SPDT, DPDT, latching; …) and shows only the 2–4 most important fields (e.g. zener: Vz, Zz, Pmax) prefilled with typical values. *Quick model*: the datasheet basics listed below. *Advanced*: every parameter for a proper simulation. Switching tier never loses values: basic fields map onto the full model.
- **Assign model.** Double-click a part (or right-click → Assign model…) opens the model picker filtered to compatible parts (same kind, compatible pin count/pinout): library models (vendor SPICE, `.bspart`), with search, manufacturer/dialect filters and a preview of key specs. Choosing one sets `part.model` (+ pin map) and fills the characteristics; the symbol may switch variant (e.g. 3-pin → 5-pin op-amp) with wires kept attached.
- **Quick model.** In the same dialog, the "Quick" tab takes datasheet basics per kind and fits model params: diode (Vf @ If, Vbr, Ir, trr/Cj), zener (Vz @ Iz, Zz), LED (Vf @ If, colour), BJT (hFE @ Ic, Vce(sat), Vbe(on), fT), MOSFET (Vth, Rds(on) @ Vgs, Id max, Ciss/Qg, body diode Vf), op-amp (GBW, slew, Vos, rails, Iq), relay (coil V/R, pick/drop, contact form), inductor (L, DCR, Isat), capacitor (C, ESR, ESL), switch (Ron). The "Advanced" tab exposes every raw parameter of the device model. Both can be saved as a `.bspart`.
- The fitting functions live in `crates/bs-parts` (`quick_model(kind, fields) -> params`), shared by the UI (via bs-wasm), the CLI and the MCP tools, so a user and an AI get identical models.
- **Categories** come from one taxonomy file, `docs/CATEGORIES.md` (+ `ui/public/catalog/categories.json`), used by the library tree, examples, templates, LCSC mapping and importers.

## Verification against SPICE (must pass before anything is called "working")

Every circuit in the verification suite runs through **our engine** and through **ngspice** (same netlist, exported by `bspice export-spice`), and the results are compared point by point.

| Class | Devices | Required agreement with ngspice |
|---|---|---|
| Exact | res, cap, ind, sources, switch, diode (level 1 + bv/rs), npn/pnp (Gummel-Poon subset), nmos/pmos (level 1), jfet, vcvs, vccs, ccvs, cccs, xfmr (coupled L), xfmr_wdg (windings and taps, saturating core: docs/TRANSFORMER.md) | op point: every node within 1e-6 V or 1e-6 relative; transient: max error ≤ 0.1 % of signal range after interpolation to common time points; AC: magnitude ≤ 0.01 dB, phase ≤ 0.1° |
| Vendor model | any `.lib` / `.sub` model | runs **in ngspice** (our accurate path), so it matches by construction; our side checks that the model was converted and pin-mapped correctly by comparing against a direct ngspice run of the vendor file |
| Approximate | power blocks (`reg`), controller ICs, mixed-signal blocks, opamp macromodel | compared against a reference transistor-level or vendor SPICE circuit; the measured error (ripple, Vout, loop response) is shown in the inspector and the report as "approximate ±x %" |

**Where ngspice is wrong.** An "exact" device follows ngspice's source except where ngspice's answer was shown wrong against a reference independent of both simulators. The sidecar then lists the signal under `knownDifferences` (signal, analysis, an absolute bound just above the measured difference, and the proof in `why`; a sweep is split so that only the range where ngspice is wrong carries the bound) and `bspice verify` prints it as `PASS!`, never as a plain pass. A signal beyond its bound fails. The one case so far is the level-2 MOSFET with `vmax` below its threshold (docs/DEVICES.md, "Deliberate differences from ngspice"); golden operating points are kept in `tests/circuits/semi/deliberate.json` next to the ngspice numbers.

To make "Exact" possible the engine uses ngspice's model equations, default parameter values, integration method (trapezoidal, same LTE control) and tolerances (reltol 1e-3, vntol 1e-6, abstol 1e-12) for those devices. Tolerances in the comparison are tightened by running both with reltol 1e-6 for the suite.

Tools: `bspice export-spice f.bsc` (ngspice netlist), `bspice verify <dir>` (runs both, compares, writes `verification/report.html` with overlay plots and a pass/fail table), suite in `verification/circuits/` (one circuit per device and per analysis, plus the examples).

## Reports

`bspice report f.bsc [--html|--pdf]` and the app's **File → Generate report**: schematic picture, part list with parameters and sources of each model, operating point table, every probe's waveform with measurements (min, max, mean, RMS, p-p, frequency, rise time, ripple), analysis results (Bode with margins, FFT, step results), diagnostics, engine versions and the verification status of each device class used. Self-contained HTML (print to PDF).

## UI rules

- Tokens and look: colours from `ui/src/styles/tokens.css` only, Barlow only, radii 0 / 2px / pill, hairlines, no shadows, tabular figures.
- Code (the `ctrl` block editor, Console) is the one place a monospace face is allowed: JetBrains Mono.
- **No clipped or overlapping text anywhere.** Every panel must pass `tools/ui-audit` (detects overflow, ellipsis, overlap) at 1920×1080 and 1440×900.
- Every action has a hotkey, a menu entry and a command-palette entry.
