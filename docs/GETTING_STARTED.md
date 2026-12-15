# Getting started (developer setup)

This page is for building and testing BetterSPICE from source. To use the app, read [QUICK_START.md](QUICK_START.md).

Everything here was run on the build machine (Windows 11) on 2026-10-18. Commands are PowerShell unless they say
otherwise.

## 1. Prerequisites

| Tool | Version used | Needed for |
|---|---|---|
| Node.js | 24 (20+ works) | the UI, tests |
| Rust (stable, MSVC) | 1.98 with the `wasm32-unknown-unknown` target | engine, CLI, desktop app, WASM |
| `wasm-bindgen-cli` | must equal the `wasm-bindgen` version pinned in `crates/bs-wasm/Cargo.toml` | WASM build (`scripts/build-wasm.ps1` installs it with cargo when it is missing) |
| 7-Zip | any, at `C:\Program Files\7-Zip\7z.exe` | `scripts/fetch-ngspice.ps1` |
| Google Chrome | any recent | e2e tests, UI audit, QA scripts (puppeteer-core drives the installed Chrome) |
| VS Code | optional | the workspace with tasks and launch configs |

```powershell
rustup target add wasm32-unknown-unknown
cd ui; npm install
```

## 2. Open the project in VS Code

Open `BetterSPICE.code-workspace` (File > Open Workspace from File…). It has tasks (Terminal > Run Task…):

| Task | What it does |
|---|---|
| **UI: dev server (browser)** | `npm run dev` in `ui/`, then http://localhost:5173 |
| **App: run desktop (tauri dev)** | the desktop app with hot reload |
| App: build desktop installer (tauri build) | release installer (`target/release/bundle/nsis/BetterSPICE_<version>_x64-setup.exe`) |
| App: build desktop debug exe | debug exe without an installer |
| Rust: build bspice CLI / (debug) | `cargo build -p bs-cli [--release]` |
| Engine: build WASM | `scripts/build-wasm.ps1` |
| ngspice: fetch DLL | `scripts/fetch-ngspice.ps1` |
| Agent: browser relay (bspice serve) | lets an AI agent drive the browser UI |
| Rust: test all | `cargo test --workspace` |
| Examples: validate all | `bspice validate examples` |
| UI: audit (clipped text) | `node tools/ui-audit/audit.mjs` |

Launch configs (Run and Debug): **Desktop app (Tauri, debug native)**, **UI in Chrome**, **bspice CLI: validate examples**.

## 3. Run the UI in a browser

```powershell
cd ui
npm run dev            # http://localhost:5173
```

`npm run dev` first runs `scripts/ensure-wasm.mjs`, which rebuilds the WASM engine when any engine source is newer
than `ui/src/engine/wasm/pkg` (a few minutes the first time). If the WASM build fails, the UI still starts on the
slower JS engine and the status bar shows `Engine Live MNA · JS`.

A production build: `npm run build` (typecheck + `vite build` into `ui/dist`), served with `npx vite preview`.

The browser UI has everything except native file dialogs (files are opened through the browser's picker and saved
as downloads), the user library on disk (it uses IndexedDB instead) and ngspice. **Simulate** (F5) runs our own
engine in the browser.

## 4. Run the desktop app

VS Code task **App: run desktop (tauri dev)**, or:

```powershell
cd ui
$env:TAURI_APP_PATH = "../src-tauri"
npm run tauri dev
```

This starts the Vite dev server and opens the BetterSPICE window. The desktop app adds native open / save dialogs,
recent files, live reload when an open file changes on disk, the user parts library in
`%APPDATA%\BetterSPICE\parts\`, the AI control API on `ws://127.0.0.1:47800`, and **Simulate** through the native
engine and ngspice (vendor models).

Installer: VS Code task **App: build desktop installer (tauri build)**.

## 5. ngspice (accurate runs, verification)

```powershell
powershell -ExecutionPolicy Bypass -File scripts/fetch-ngspice.ps1
```

This downloads the official ngspice-47 DLL package from SourceForge into `vendor/ngspice/bin/` (gitignored). It is
found automatically from the repo, or set `BSPICE_NGSPICE` to the DLL or its folder. The status bar shows
"Accurate ngspice 47 ready" when it is available.

### Installer

`node ui/node_modules/@tauri-apps/cli/tauri.js build --config src-tauri/tauri.bundle.json` (from the repository
root) builds `target/release/bundle/nsis/BetterSPICE_<version>_x64-setup.exe` with ngspice (`vendor/ngspice/bin`, run
`scripts/fetch-ngspice.ps1` first) and `bspice.exe` next to `betterspice.exe`; `scripts/prepare-bundle.mjs` builds
bspice and stops when ngspice is missing. Vendor model files (`library/raw`) are not bundled: catalog models whose
file is not installed report the missing model library when simulated.

## 6. The `bspice` command line

```powershell
cargo build -p bs-cli --release          # target\release\bspice.exe
$b = "target\release\bspice.exe"
```

| Command | Example |
|---|---|
| Check circuits (diagnostics as JSON lines, exit 1 on errors) | `& $b validate examples` |
| Operating point (JSON) | `& $b op examples\basics\led-current-limit.bsc` |
| Transient | `& $b tran examples\basics\led-current-limit.bsc --stop 1m --max-step 10u --out waves.csv` |
| AC sweep | `& $b ac examples\filters\active-high-pass.bsc --fstart 10 --fstop 1meg --out ac.csv` |
| DC sweep | `& $b dc <file.bsc> --source V1 --start 0 --stop 5 --step 0.05` |
| Noise, poles and zeros, loop gain | `& $b noise <file.bsc> --output OUT`, `& $b pz <file.bsc> --output OUT`, `& $b loopgain <file.bsc> --at U1.in-` |
| Transfer function, DC sensitivity, Fourier | `& $b tf <file.bsc> --source V1 --output OUT`, `& $b sens <file.bsc> --output OUT --out csv`, `& $b four <file.bsc> --freq 1k` |
| Schematic picture | `& $b render <file.bsc> --png out.png` |
| HTML report | `& $b report <file.bsc> --html report.html` |
| Derating and smoke report | `& $b derate <file.bsc> --limit 80 --html derating.html` |
| Design checks for CI | `& $b test designs/ --junit test-results.xml` |
| Bill of materials | `& $b bom <file.bsc> --format csv --out bom.csv` |
| ngspice netlist | `& $b export-spice <file.bsc> -o out.cir` |
| EasyEDA Pro and KiCad export | `& $b export-easyeda <file.bsc> -o board.epro2`, `& $b export-kicad <file.bsc> -o board.kicad_sch` |
| Faust program and its check | `& $b export-faust <file.bsc> -o f.dsp`, `& $b verify-faust examples\audio` |
| Run a netlist in ngspice | `& $b ngspice out.cir [--analysis ".tran 1u 1m"] [--out csv]` (exit 1 when the netlist has no analysis card) |
| Engine vs ngspice | `& $b verify verification\circuits --html verification\report.html` (`--grid union\|ngspice`, `--all`, `--failures`) |
| Vendor models / approximate blocks | `& $b verify-vendor [--models <KiCad-Spice-Library>]`, `& $b verify-approx [--json out.json]`, `& $b verify-status` |
| Vendor model pipeline | `& $b models info LM358`, `& $b models import board.zip --out board.bspart`, `& $b models validate --kind opamp`, `& $b models generic --all --out <dir>`, `& $b models live-cover --catalog <dir>` |
| Transmission line calculator | `& $b tline-calc microstrip w=3m h=1.6m er=4.5` or `& $b tline-calc <file.bsc> --part T1` |
| Import KiCad / EasyEDA Pro | `& $b import "C:\path\board.kicad_sch" --out board.bsc --report report.json` |
| Parts | `& $b parts list`, `& $b parts show 1N4148`, `& $b parts new --template ldo -o my.bspart` |
| MCP server | `& $b mcp` |
| Drive the open window from the shell | `& $b app status`, `& $b app add-part res --at 10,0`, `& $b app help` (section 7) |
| Browser relay for agents | `& $b serve [--port 47800]` |
| Usage and version | `& $b help`, `& $b version` |

Numbers take SI suffixes (`10m`, `1u`, `4.7k`, `1meg`). Exit codes: 0 OK, 1 diagnostics with errors, 2 usage error.
A value that is not a number (`--stop abc`, `--scale 0`, `--port 99999`) or an unknown option (`--stp`) is an error,
never a silent default. `bspice <command> --help` prints the usage. Files may start with a UTF-8 byte-order mark
(Notepad); folders, binary, UTF-16 and non-UTF-8 files are named as such in the error.

## 7. Connect Claude Code (MCP)

```powershell
cargo build -p bs-cli --release
claude mcp add bspice -- .\target\release\bspice.exe mcp
```

or add it to `.mcp.json`:

```json
{
  "mcpServers": {
    "bspice": {
      "command": ".\\target\\release\\bspice.exe",
      "args": ["mcp"],
      "env": { "BSPICE_AGENT_NAME": "claude" }
    }
  }
}
```

- With the **desktop app** running, the MCP server forwards every call to the app, so you watch the agent work
  ("Following AI: claude", its cursor, the Activity panel). Press **Esc** or **Take over** to stop it.
- With the **browser UI**: run `bspice serve` (task **Agent: browser relay**) and keep a UI tab open; the tab
  connects to `ws://127.0.0.1:47800/ui` by itself.
- With nothing running, the MCP server edits `.bsc` files headlessly (view tools such as `place_part` then answer
  with an error that explains it).

Tools: `open_circuit`, `get_circuit`, `apply`, `add_part`, `add_wire`, `set_param`, `delete`, `move`, `select`,
`view_focus`, `run_live`, `simulate`, `run_analysis`, `get_measurements`, `get_waveform`, `get_diags`,
`screenshot`, `create_symbol`, `create_part`, `place_part`, `parts_list`, `list_examples`, `open_example`,
`import_file`, `get_report`, `verify_circuit` and more. Reference: [AGENT_API.md](AGENT_API.md).

Check the whole chain: `node scripts/mcp-e2e.mjs` (desktop app running), `node scripts/mcp-e2e.mjs --headless`
(no app: also calls every tool with empty and malformed arguments) or `node tools/qa/ai-bridge.mjs [--bspice <exe>]
[--port 47816]` (starts `bspice serve` and a headless browser tab itself; needs `ui` built and served, see section 8).

If the app runs but the MCP server cannot use it (stale token, no window on the relay, another program on the port),
edits are refused with the reason and nothing is changed. Parts, symbol and example lookups still answer, with a note
("NOT in the BetterSPICE window: ..."). `BSPICE_HEADLESS=1` works on files on purpose.

### The same tools from the shell: `bspice app`

`bspice app` runs every MCP tool as a command, through the same code as `bspice mcp`, so a script or an agent
without MCP can drive the open window. Each tool `add_part` is the command `add-part`. Its arguments are flags
(`maxStep` is `--max-step`), points are `x,y`, lists repeat the flag or follow as words, and objects are JSON,
`@file` or `-` for stdin.

```powershell
& $b app status                                   # reachable? mode, app version, open circuit
& $b app add-part res --at 10,0 --p r=4.7k        # {"added":["R2"],"mode":"app",...}
& $b app add-wire --a 6,0 --b 10,0
& $b app apply --ops "@ops.json"
& $b app simulate tran --stop 10m --max-step 10u
& $b app get-waveform "V(OUT)" --max-points 200
& $b app screenshot -o shot.png
& $b app call set_mode --json '{"mode": "split"}'
& $b app watch --count 10                         # the window's events as JSON lines
Get-Content steps.txt | & $b app batch            # one command per line, one connection
& $b app add-part --help                          # usage, from the tool's schema
& $b app tools                                    # every tool with its argument schema
```

Results are JSON on stdout (`--pretty` indents them), errors go to stderr. Exit codes: 0 ok, 1 the tool failed,
2 bad arguments, 3 the window is needed but cannot be reached, 4 an edit refused because BetterSPICE runs but its
window cannot be reached. `--port N` picks the port (default `BSPICE_PORT`, else 47800), `--headless` works on files
only as `BSPICE_HEADLESS=1` does, and `--file x.bsc` opens a circuit headless first and saves every edit to it. A
batch keeps the headless circuit from line to line, so `open-circuit x.bsc` then `add-part res --at 0,0` edits
x.bsc.

## 8. Tests

| What | Command | Expected |
|---|---|---|
| Rust unit + integration tests | `cargo test --workspace --no-fail-fast` | all pass |
| Desktop commands (Tauri mock runtime, no window) | `cargo test -p betterspice` | all pass |
| CLI + MCP end to end | `cargo test -p bs-cli` | all pass |
| UI unit tests | `cd ui; node --test tests/*.test.mjs` | all pass |
| UI typecheck | `cd ui; npx tsc --noEmit -p .` | clean |
| Startup time (cold, headless Chrome) | `node tools/qa/startup.mjs --url <served ui> [--runs 5] [--list] [--profile]` | app ready in about 0.6 s |
| Desktop glue on a mocked Tauri IPC | `node tools/qa/desktop-shell.mjs --url <served ui>` | all checks pass |
| JS heap over repeated loads (leak check) | `node tools/qa/dk-leak.mjs --url <served ui>` | no growth over 5 rounds |
| Browser end-to-end | `node tools/e2e/run.mjs` (builds and serves the UI itself) | all pass |
| Clipped / overlapping text | `node tools/ui-audit/audit.mjs` | pass |
| Hotkey conflicts | `node tools/ui-audit/hotkeys.mjs <url> --check` | 0 conflicts |
| Examples | `bspice validate examples` | every example clean |
| Engine vs ngspice | `bspice verify verification/circuits` | 177/177 circuits, 2458/2458 signals |
| Datasheet parameters | `bspice verify verification/params` | all pass |

The desktop app writes what it cannot show anywhere else (control API start failure, watcher and settings errors) to
`%APPDATA%\BetterSPICE\betterspice.log`.

The QA scripts in `tools/qa/` (menus, parts, examples, features, AI) need a served build:

```powershell
cd ui; npx vite build; npx vite preview --port 4390
# in another terminal, from the repo root:
node tools/qa/menus.mjs
node tools/qa/parts.mjs
node tools/qa/examples.mjs --n 30
node tools/qa/features.mjs --kicad C:\path\board.kicad_sch --easyeda C:\path\project.eprj
node tools/qa/ai-bridge.mjs
```

Results go to `target/qa/`.
