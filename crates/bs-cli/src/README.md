# Command line source (`crates/bs-cli/src/`)

`main.rs` parses the command line, checks every option against a per-command list (a typo such as `--stp` is an error) and dispatches to `cmd_*` functions or to the modules below. `lib.rs` exports the modules that the desktop app shares. The MCP server (`mcp.rs`) and `bspice app` (`app_cmd.rs`) both call `Session::call_tool`, which forwards to the running app through the hub (`hub.rs`) or runs headless with the document layer and `sim.rs`. The document layer itself (`doc.rs`, `reroute.rs`, `symbols.rs` and `symbols_golden.json`) is the `bs-doc` crate. `lib.rs` re-exports its three modules, so `crate::doc` and `bs_cli::doc` are unchanged. Test with `cargo test -p bs-cli`.

## Files

| File | What it does |
|---|---|
| `add_defaults.json` | Generated id prefix, default variant, parameters and pins per part type, for a part added without them. The document layer in `crates/bs-doc/src/doc.rs` reads it. |
| `app_cmd.rs` | `bspice app ...`: drives the running window from a shell, one command per MCP tool. |
| `bom.rs` | `bspice bom` and the MCP `get_bom` tool: the bill of materials, one row per group of identical parts, the sheets flattened with their designators, the parts that are not real left out by the written rule of its module docs (gnd, labels, probes, net ties, ideal sources), and the part number / manufacturer / package from the shipped `parts/` library. |
| `diag.rs` | Diagnostics as JSON in the shape of `bs_engine::Diag`, and `ToolError`, a plain-message error. |
| `drawing.rs` | The drawing-quality gate for agents: library symbols, wires instead of label ties, no shorts. |
| `examples.rs` | Finds and lists the example circuits. |
| `export_easyeda.rs` | `bspice export-easyeda`: writes the circuit as an EasyEDA Pro V3 project (one component per part with its designator, value, part numbers and pins at the circuit's points, the wires and net ports, one page per sheet instance, the `BS.*` attributes a re-import needs). The reader in `bs-import` is its reference. |
| `fsx.rs` | Text file reading and writing with clear errors, shared by the CLI, MCP and the app. |
| `hub.rs` | The agent control API core (JSON-RPC 2.0 over a local WebSocket), shared by the app and the relay. |
| `import_cmd.rs` | `bspice import`: schematics and netlists to `.bsc` with an import report. |
| `kicad_export.rs` | `bspice export-kicad`: writes the circuit as a KiCad 9/10 schematic and its `.kicad_pro` project (one symbol per part, a stub and net label on every pin, ground symbols, the symbol map, the designator/reference mapping and the row layout), and compares the file with the netlist KiCad's own `kicad-cli` writes for it (`Exported::compare`). |
| `lib.rs` | Library root: the shared modules. |
| `main.rs` | The `bspice` program: argument parsing and command dispatch. |
| `mcp.rs` | `bspice mcp`: the MCP server over stdio, with the tool list, the dispatch, file uploads (`content`/`base64` + `name` decoded into a private temp directory with a 20 MiB cap, the plain-name and extension rules), the task support (`params.task`, `tasks/get`, `tasks/result`, `tasks/cancel`: one worker thread per task, a shared stdout writer, ttl and concurrency limits) and MCP elicitation in both deliveries (the old eras' stdin reader thread and pending-request map, the client capability, `Session::elicit`, and the missing-circuit / overwrite / app-edit questions, in the 2026-07-28 era the `tools/call` reply is the `InputRequiredResult` and the retry's `params.inputResponses` carries the answers, so no request is sent and nothing waits). |
| `mcp_apps.rs` | MCP Apps: the `ui://betterspice/view` page (`../assets/mcp-app.html`), its tool `_meta`, the view data a tool result carries for a client that declares the extension, the card's app-only `open_in_app` (starts the desktop app beside bspice with the card's circuit), and the background card of a `tolerance` run (Working and Done views, app-only `task_state`, `task_cancel`, `task_start`). |
| `mcp_skills.rs` | Serves the agent skills through the MCP skills extension, with a SHA-256 for each file. |
| `model_import.rs` | `bspice models import` and the MCP `import_model` tool: the pile, the record, the symbol and the `.bspart` of a maker's model file, then `--out` / `--save` / `--place`. One code path for the CLI and the MCP tool. |
| `model_symbol.rs` | What a catalog model draws beyond its generated box: `lookup` (its LTspice symbol, else the resistors of a passive network), `for_id` for the desktop library and Assign model, `attach` for `add_part`. |
| `models_cmd.rs` | `bspice models ...`: the vendor model pipeline from `bs-models`, and `models import` (routed to `model_import.rs`). |
| `ngloop.rs` | Loop gain in ngspice by double injection, for vendor-model circuits and as a reference for the engine. |
| `ngnoise.rs` | ngspice `.noise` and `.pz` on a circuit's deck, for vendor-model circuits and as a reference. |
| `ngspice.rs` | `run_ngspice`: runs a netlist in ngspice and returns the vectors in engine shapes. |
| `param_kinds.json` | Generated list of numeric parameters per part type and the keys that hold text. The document layer in `crates/bs-doc/src/doc.rs` reads it. |
| `parts_cmd.rs` | `bspice parts list`, `show`, `new`, `quick` and the matching MCP tools. |
| `placement.rs` | Placement rules for a catalog model added headless, the same as the app applies (including its LTspice symbol and the resistors of a passive network). |
| `probenames.rs` | Maps a probe's own and automatic names to engine signal names for the agent tools. |
| `problem_report.rs` | `bspice report-problem` and the MCP `report_problem` tool: the report Help > Report a problem sends, its preview, and the send. |
| `relay.rs` | `bspice serve`: the control API relay for the browser UI in dev mode. |
| `render.rs` | Headless schematic picture as PNG, drawn with `tiny-skia`. |
| `report.rs` | `bspice report`: the schematic picture plus the verification report. |
| `sim.rs` | The engine adapter: JSON in, JSON out, used by the CLI, MCP and the app's `simulate`. A command-line run parses its document once (`parse_run`), checks it, asks the vendor question on the same model and loads it from there, and the analysis runs on the loaded circuit without cloning it (`simulate_circuit` on a `&Circuit`). On the four large measured decks that made `bspice op` 1.53x to 2.00x faster: chain-20000 351.6 ms to 177.1 ms, ladder-10000 303.7 ms to 151.9 ms, chain-5000 87.9 ms to 48.3 ms and mesh-64 370.7 ms to 242.7 ms. `SimOutput` is the result as a value or as JSON text. |
| `tempsweep.rs` | Temperature sweeps and corners for the analysis commands and `temp_sweep`. |
| `test_cmd.rs` | `bspice test`: simulates each circuit, judges its saved named measurements and writes JUnit XML for CI. |
| `textout.rs` | Pretty JSON and CSV result text built in parallel pieces, byte for byte the serial output. The operating point, transient, AC and DC results are also written straight from the typed result (`op_text`, `waves_text`, `ac_text`), the same bytes without a `serde_json::Value` tree. |
| `threads.rs` | The Threads setting applied to the engine's parallel jobs and ngspice's OpenMP threads. |
| `tol_cmd.rs` | Headless `tolerance` and `measure` tools and the named measurements. |
