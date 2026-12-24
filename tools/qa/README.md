# QA scripts for the UI and the desktop app (`tools/qa/`)

This folder holds the end-to-end QA scripts. Most are Node scripts (`.mjs`) that drive the built UI in headless Chrome through `puppeteer-core` (`lib.mjs`, `qa-target.mjs`). The scripts whose names end in `-exe` drive the real desktop exe on a hidden Windows desktop: `real-exe.py` starts the exe and runs the Node script with `BS_CDP` set, and `real-exe-lib.mjs` connects to it. Start the UI first (`cd ui && npx vite build && npx vite preview --port 4390`), then run one script with `node tools/qa/<name>.mjs --url http://localhost:4390/`, or run them all with `node tools/qa/all.mjs`. The tier runner in [tools/test](../test/README.md) starts the suites that have a tier (`ui-suite.py`, `live/suite.mjs`, `part-battery/run.py`). Scripts named `hx*` and `ha-*` came from bug hunts and each pins one fixed bug.

## Files

| File | What it does |
|---|---|
| `ai-bridge.mjs` | Starts `bspice serve` on a private port, opens the UI with its agent relay pointed there and runs an MCP client against the app. |
| `all.mjs` | Runs every UI QA script against one running preview server and prints one result line per script. |
| `an-toolbar-exe.mjs` | Checks the Analysis toolbar row at the minimum and default window sizes: nothing outside the row, predictor chip fully shown. |
| `analysis-default-probes-exe.mjs` | A transient run from the live view opens the Analysis plot with exactly the circuit's probes, names and colours. |
| `analysis-zoom-memory-exe.mjs` | The Analysis plot keeps its zoom per analysis tab and view mode until the result is replaced. |
| `analysis.mjs` | Analyses plot only probed signals in the browser and desktop paths, plus progress, cancel, errors, cursors, CSV and PNG. |
| `app-start-time.mjs` | Measures app start and file open on the real exe for the performance tests P10 and P12. |
| `assign-certain.mjs` | Assign model puts a vendor part on a drawn symbol only when its pins are certain, else on the pointer with all its pins. Simulate judges what the app made. |
| `axis-digits-exe.mjs` | Axis tick labels and cursor readout digits on a signal near 15 V that moves by microvolts. |
| `bigdoc.mjs` | Times editor interactions (p50, p95, max, frame rate) on a large document or a stress ladder of generated parts. |
| `browser-mode.mjs` | Browser mode end to end: the app started with `--browser` on a hidden desktop and its page loaded in headless Chrome. |
| `bypass.mjs` | Bypass a part: Inspector toggle, menu, hotkey, undo, save and reopen, exports and live numbers against a hand calculation. |
| `calc-adv-exe.mjs` | Every calculator's Advanced view opens, full screen works, and the Verify in simulation buttons place, run and pass. |
| `calc-adv-negative.mjs` | Types -5 into every number field of every Advanced calculator and requires either acceptance or a message on the field. |
| `calc-bad-svg.mjs` | Feeds bad numbers (negative, zero, huge, NaN, text) to every calculator and requires valid SVG and no NaN text. |
| `calc-divider-exe.mjs` | The voltage divider calculator in the real exe: every solve mode, a load, an impossible input, series picking and placing. |
| `calc-hunt-hf.mjs` | Calculator window checks: typing keeps field values, narrow widths stay readable, the buck circuit's measurements pass. |
| `calc-proof.mjs` | Builds each circuit a calculator button places, checks it with the drawing gate, simulates it and compares the measurements. |
| `calc-sweep-hf.mjs` | Runs every calculator field with extreme values (0, 1e300, NaN, Infinity, empty, text) and looks for throws or hangs. |
| `calculators-exe.mjs` | Calculators in the real exe: picker, search, place as one undo step, analysis limits pass, live divider readout. |
| `close-box-exe.mjs` | The Save, Don't save and Cancel box shown when the window closes with unsaved work, driven through a test-dialog harness exe. |
| `close-box-exe.py` | Runs the four phases of `close-box-exe.mjs`, one app start each, on a shared scratch folder. |
| `desktop-shell.mjs` | Tests the desktop-shell glue (`desktop-shell.ts`, `bridge.ts`) against a mocked Tauri IPC in headless Chrome. |
| `dialog-esc.mjs` | Esc closes the guide panel, the Symbol editor and the tour chapter list, and focus returns to the schematic canvas. |
| `dk-leak.mjs` | Opens examples and a stress document repeatedly with forced garbage collection and prints the JS heap per round to spot leaks. |
| `dpi-scale-exe.mjs` | Display scaling of 125 % and 150 % on the real exe, using a harness exe that sets the WebView2 scale. |
| `dpi-scale-exe.py` | Runs `dpi-scale-exe.mjs` once per screen size and scale, one app start each. |
| `drop-files-exe.mjs` | Files dropped onto the real window from outside: circuits open in tabs, parts go to My parts, other files are refused with a note. |
| `editor.mjs` | Editor correctness: every example round-trips through open and serialize, and random edit fuzzing ends with an exact undo. |
| `energy.mjs` | Energy view: the loss ledger balances, screenshots of the bands, and canvas draw time with the view off and on. |
| `examples.mjs` | Opens a sample (or all) of the examples, runs each live and checks engine errors, finite probe traces and label overlaps. |
| `f1-tag-overlap.mjs` | Note and warning tags on the canvas stay clear of probe tags, operating point values, parts and duty readouts. |
| `features.mjs` | Walks through user features: analyses, model dialog, part wizard, logic analyzer, export, report and import, with screenshots. |
| `first-run-one-at-a-time.mjs` | On a fresh profile the Welcome card and the key notice never stack, and toasts do not cover a dialog header. |
| `gb-help.mjs` | F1 help proof: real mouse and real F1 over every mapped region, part type, dialog and view, in both themes. |
| `interface-size.mjs` | View > Interface size at 100, 120 and 150 % in a 1920 x 1080 window, web (the slider, CSS zoom) and desktop (webview zoom emulated): page = window, panels inside, click and right-click on R1, canvases fill their boxes and stay sharp, text larger, slider applied on release, step-down in a small window. `--dir` a built UI, `--shots` a folder for pictures, `--plain-zoom` for code without the slider. |
| `lang-pack-install-exe.mjs` | A language pack installed by `install-pack.ps1` while the real exe runs shows up in the Languages menu without a restart, applies, and is listed in the dialog. Started by `scripts/release/test_lang_packs.py --exe`. |
| `pin-cards.mjs` | Pinned live values cards (P27) with the real mouse and keys on `555-astable`: O pins three parts, each card dragged to a new spot, a part moved (its card follows), zoom, fold, unpin, the menu item, save and reopen, delete + Undo, copy / paste, Export image off by default and on. `--url` a dev server or `--dir` a built UI, `--shots` a folder for pictures. Through `real-exe.py` it drives the desktop exe. |
| `p23-shots.mjs` | Screenshots (dark theme) of a part before and after Assign model: the LTspice symbol on a generic box, and the internal resistors of a passive network in a generated box (P23). |
| `p13-preview.mjs` | Checks that Assign model and the library card show the symbol a model draws (P13). |
| `p13-shots.mjs` | Screenshots of a library part with its LTspice symbol and of a generated symbol with the no-connect pins left out (P13). |
| `ha-editor-keys.mjs` | Edit > Mirror works while a part is being placed, and the empty-sheet hint follows rebound keys. |
| `ha-paste-fuzz.mjs` | Random copy, paste and duplicate of selections in real examples never merges separate nets, and undo restores the document. |
| `ha-select-view.mjs` | Selection with the real mouse (box, add, toggle, all, Esc), wheel zoom around the pointer, pan, fit and overview click. |
| `ha-space-focus.mjs` | Space and the editor's letter keys never reach the schematic while any kind of control has the focus. |
| `ha-symbol-text.mjs` | Draws every catalog symbol at all four turns, mirrored and not, and checks that no text is mirrored or upside down. |
| `help-contact.mjs` | Help > Contact lists the four bspicesim.com addresses in order, Copy answers with a toast, and its Report a problem button opens that dialog. |
| `ha-undo-fuzz.mjs` | Random edit sequences followed by undo all and redo all must give back the starting and the final document exactly. |
| `harness-build.sh` | Builds the real-app harness exe at a commit with a private identifier, a fixed debug port and the test-dialogs feature. |
| `held-keys-exe.mjs` | Keys held by another program as global hotkeys: the start-up probe, the notice, and the marks in Keyboard shortcuts. |
| `hunt2-regressions.mjs` | Regression checks for bugs from a live-UI hunt, each driven like a user and compared with an outside reference. |
| `hx1-inspector-selects.mjs` | Function generator Levels and battery Chemistry selects show their whole choice text in the Inspector. |
| `hx1-menu-hints.mjs` | Right-click menus show the keys as currently bound, also after a rebind in Keyboard shortcuts. |
| `hx1-pick-busy.mjs` | Picking a vendor model from the library shows a busy row and pointer until the part is on the pointer. |
| `hx1-pick-race.mjs` | Clicking a second library row while the first model is still reading puts the last pick on the pointer. |
| `hx1-sheet-files.mjs` | A module kept in its own file is loaded for the live view and Simulate, using a stand-in sheet reader. |
| `hx1-symbol-replace.mjs` | Saving a symbol with an id that already exists warns first and replaces only on the second press. |
| `hx1-tour-timebase.mjs` | The tour step "Choose the timebase" waits for a real change of timebase before it shows Done. |
| `hx2-errors.mjs` | A failed run is worded by its error, not by an earlier warning (current source into an open resistor). |
| `hx2-fft-from.mjs` | FFT "Use data from" past the middle of the run is cut to the middle and the result names the cut. |
| `hx2-live-two-runs-exe.mjs` | Two runs that both plot their run so far each see their own signals in the real exe. |
| `hx2-loop-margin.mjs` | The loop-gain view's gain margin for a loop whose phase passes -180 degrees, against a hand calculation. |
| `hx2-measure.mjs` | The Measurements panel and its editor against hand calculations on the RC charge example. |
| `hx2-png-legend.mjs` | The PNG export of a plot carries the whole legend, also for a parameter step with many traces. |
| `png-legend-tran-exe.mjs` | The PNG of a transient plot carries the trace chips of its pane headers as its legend. |
| `hx2-progress.mjs` | The Simulate progress line tells the truth in the browser engine: no early time-left guess, a bar that only moves forward. |
| `hx2-two-runs-exe.mjs` | Two simultaneous runs with different run ids keep their own progress, and Cancel stops only its own run. |
| `hx3-adv-numbers.mjs` | Advanced calculator views against independent hand formulas and published forms, three input sets each. |
| `hx3-calc-defaults-valid.mjs` | No Advanced calculator field is marked wrong with its own default values, and op-amp input limits accept negatives. |
| `hx3-calc-narrow.mjs` | Advanced calculator views at laptop sizes and the minimum window: no table or card cuts off its content. |
| `hx3-calc-numbers.mjs` | Every Simple calculator against hand formulas with three input sets per formula. |
| `hx3-claude-dialog.mjs` | The Connect Claude dialog in the web app against a stand-in pairing server: Esc leaves it open, Deny and Allow answer. |
| `hx3-filter-labels.mjs` | The filter calculator measures the -3 dB point from the passband gain and labels it so in the window. |
| `hx4-deleted-open-file-exe.mjs` | The open file deleted on disk while the app has it open: a warning, the tab marked unsaved, Save writes it back. |
| `hx4-phone-notice.mjs` | The web app at a phone size: the notice, the viewer it opens, and Continue to the editor. |
| `inert-hook-proof.py` | Proves that the native-dialog test hook is an empty stub in a release build, with one JSON line per fact. |
| `key-bindings.mjs` | Help > Keyboard shortcuts: edit, clash handling, clear, reset, and that the keys and the hints really change. |
| `key-figures.mjs` | Key figures of vendor models in the Inspector, model dialog and library card: no NaN, float tails or clipped lines. |
| `keys.mjs` | A sample of hotkeys pressed on the canvas like a user, checking the effect of each. |
| `layout-min.mjs` | The window at its minimum size and in narrow tabs: no sideways scrolling, canvas at least 500 px wide at 1024 x 640. |
| `lib.mjs` | Shared harness: launches headless Chrome with `puppeteer-core` against a running UI and offers `launch`, `sleep`, `opt` and helpers. |
| `library-long-query.mjs` | A very long text pasted into the library search must show its result within 2 s instead of freezing the window. |
| `library-perf.mjs` | Library search over the whole catalog: shard load time, search latency per query, counts per chip, relevance cases. |
| `library-place.mjs` | Places a seeded sample of catalog models from the library and checks device type, pin count, pin map and model reference. |
| `needed-pins.mjs` | A vendor part whose symbol would leave out a pin it needs is drawn with all its pins: library, Assign model, Simulate on two supplies, live view |
| `live-draw-exe.mjs` | Live view drawing cost in the real exe: renderer and GPU CPU, draws per second, frame rate, compared across drawing modes. |
| `live-edit-rebuild-keep.mjs` | A capacitor given an ESR or ESL while the live view runs keeps the voltage it holds. |
| `live-freq-phase.mjs` | A source frequency edited while the live view runs keeps the waveform phase, with no step larger than its slope. |
| `live-native-exe.mjs` | The native live engine in the real exe against the WASM engine, circuit by circuit, comparing run hashes. |
| `live-native-soak-exe.mjs` | Long run of the native live engine: time keeps moving, no transport errors, memory and handles stay bounded. |
| `lo1-crash-prompt-exe.mjs` | The crash-restart prompt in the real app, in four phases that share a scratch folder. |
| `lo1-go-back-exe.mjs` | After an update the Updates dialog offers Go back to the previous version and lists the steps, with the update servers offline. |
| `lo1-web-checks.mjs` | The web app against the Worker run locally (never the live service), with screenshots. |
| `logfolder-export-exe.mjs` | Two desktop-only paths: Help > Open log folder (a recording explorer stand-in) and the SPICE export error for a circuit with no ground. |
| `mac-ngspice-check.sh` | On a Mac: the app's signature, the hardened runtime and entitlement of both executables, the signatures of ngspice and its code models, and `bspice ngspice` on a divider (2.5 V). Run by `codemagic.yaml` on the built and the installed app. |
| `mac-smoke.sh` | The macOS smoke test run right after the `.app` is built: version, validate, op, transient, verify and the app's control API. |
| `make-parallel-exe.py` | Copies a harness exe with distinct identifiers and debug ports so several UI lanes can run at the same time. |
| `mcp-app-check.mjs` | `bspice mcp` as an MCP Apps client: the view page is listed and read, tool results carry the circuit and plot, and a sandboxed frame draws them. |
| `menus.mjs` | Clicks every menu entry and toolbar button on a fresh page and records what visibly happened. |
| `p2-engine-gaps-shots.mjs` | Screenshots of the POLY symbols and the Inspector fields for self-heating, tolerance keys and POLY. |
| `panel-error-exe.mjs` | A panel that throws must not stop the rest of the window (the error boundary), using a test hook that makes a panel throw. |
| `parts.mjs` | Places parts from every library subcategory, wires them through net labels, runs live and records failures and symbol pictures. |
| `perf.mjs` | Live-view performance bench: throughput, frame rate and main-thread load on a small circuit, a converter and a stress document. |
| `physical-signals.mjs` | Quantity probes such as "rpm M1": live value, scope trace, Simulate trace and saved file, against the engine's own readout. |
| `plot-zero-height-exe.mjs` | A plot squeezed to zero height must not stop later window updates. |
| `power-flag-rename-exe.mjs` | A power flag named after its voltage follows the voltage set in the Inspector, with one undo step per slider drag. |
| `probe-follows-net.mjs` | A voltage probe with its automatic name follows its net label (placed, renamed, deleted, undone). A name the user or a calculator gave stays. |
| `probe-quantity.mjs` | One probe as voltage, current or both through the real UI, plus load and save of every example with probes unchanged. |
| `probe-suggest-longname.mjs` | A very long net label must not run unbroken across the scope's suggested-probes row. |
| `qa-target.mjs` | One `open` entry for scripts that run against a dev server (`lib.mjs`) or the real exe (`real-exe-lib.mjs`). |
| `real-exe-lib.mjs` | Node side of `real-exe.py`: connects `puppeteer-core` to the exe's WebView2 remote debugging port. |
| `real-exe-port.mjs` | Checks that the exe's control API is on its own free port and never port 1, also with `BSPICE_PORT=1` in the environment. |
| `real-exe.py` | Runs a Node QA script against the real exe on a hidden desktop and always stops the exe afterwards by job kill. |
| `real-keys-exe.mjs` | Hotkeys through the real Windows key path of the app, including browser accelerator keys such as Ctrl+Shift+C. |
| `real_exe_lib.py` | Python library that starts the exe on a private hidden desktop inside a kill-on-close job object. |
| `real_keys.py` | Posts a real key press (WM_KEYDOWN and WM_KEYUP) to the app's WebView2 window, with a hold time. |
| `report-bypass-temp.mjs` | The short browser report lists a bypassed part as left out and names the circuit temperature. |
| `report-progress.mjs` | File > Generate report shows a panel with step, bar, time and Cancel, then Report ready, using stand-in desktop commands. |
| `resize-blank.mjs` | The schematic canvas must not go blank while its window or pane is resized. |
| `space-rotate.mjs` | Space rotates the selection, the part being placed and a dragged part, Shift+Space turns back, Ctrl+R runs or pauses. |
| `startup.mjs` | Start-up bench in headless Chrome: first paint, load, app ready, engine ready and first catalog request, per run. |
| `symbol-save-toast.mjs` | Saving in the Symbol editor shows a toast "Saved <name> to My parts" with Place now. |
| `temp-sweep.mjs` | Temperature sweep and corners: Step tab fields, labelled traces per temperature, corner rows of an operating point. |
| `tolerance.mjs` | Tolerance analysis through the whole interaction: add a measurement, run 50 runs, read histogram, yield and sensitivity. |
| `tutorial-lib.mjs` | Shared helpers for the tour proofs: driving the app with real input, every Try-it driver, and the walk through a tour. |
| `tutorial.mjs` | Proof of the guided tours: every step done with the real mouse and keyboard, every Try-it completing from real app state. |
| `ui-suite.mjs` | Entry of the UI suite: one app start, every family of checks in the same page, one JSON line per check. |
| `ui-suite.py` | Runs `ui-suite.mjs` against the real exe on a hidden desktop, with tier, lane, family and id filters. |
| `update-local-exe.mjs` | The window side of `update-local-exe.py`: drives the Update pill and Updates dialog and reads what the app says. |
| `update-local-exe.py` | A full update cycle of the desktop app against a local test update server with a patch signed by a throwaway key. |
| `v1-duty-inspector.mjs` | The pulse source's duty cycle field and slider, the square sources' duty in %, the schematic label and Measurements column. |
| `v1-empty-run.mjs` | With an empty circuit, Run, Step and Simulate cannot start and say why, and the agent tools answer with the reason. |
| `v1-live-kick.mjs` | The start-up kick offer in the live view for a symmetric ring oscillator, and its frequency against Simulate. |
| `v1-probe-flicker.mjs` | The suggested probes in the empty scope never flicker: chips, order and boxes are sampled every animation frame. |
| `v100-ui-exe.mjs` | UI checks in the real exe: first-run note with update switch, Report a problem, the Datasheet checked filter, progress line. |
| `v3-mcp-bench-render.mjs` | Renders a PNG of each schematic as the app draws it, for the scorer `v3-mcp-bench-score.py`. |
| `v3-mcp-bench-score.py` | Scores what agents built for six schematic tasks with and without the BetterSPICE skill served over MCP. |
| `v3-mcp-skill-agent-check.py` | Checks the files and session transcript of a real Claude Code agent that ran the skill test prompt. |
| `v3-mcp-skill-client.py` | Acts as an MCP client with the Skills extension: lists skills, loads `SKILL.md`, checks size and hash, follows its recipe. |
| `v3-report-exe-run.py` | Tier wrapper for `v3-report-exe.mjs`: starts the report Worker locally and runs the exe script against it. |
| `v3-report-exe.mjs` | Help > Report a problem > Send in the real exe through `send_report`, checked through the owner API of the local Worker. |
| `v3-report-send.mjs` | Help > Report a problem > Send in the web app against the locally served report Worker, including a dead address. |
| `vendor-follower.cjs` | Runs a vendor op-amp voltage follower through an installed `bspice mcp` and prints the final output voltage. |
| `viewer-app-share.mjs` | From the full app to the viewer: Share link into the viewer, and Export interactive HTML opened from a file address. |
| `viewer-features.mjs` | Viewer features: Inspector edits and Revert, dock tabs, light theme, narrow window, Open file, vendor parts, single file. |
| `viewer-share.mjs` | Serves the viewer, opens share links for several examples and confirms each runs, bad links show an error, exported HTML runs. |
| `viewer-shots.mjs` | Takes review screenshots of the viewer, a broken link, the Share dialog and exported interactive HTML files. |
| `viewer-size.mjs` | Measures what the viewer downloads for its first paint, as raw, gzip and brotli bytes, and the template size. |
| `viewer-widths.mjs` | The viewer at many window widths: nothing in the bar or page runs off the right edge. |
| `virtuallist-follow.mjs` | The Console list follows its newest line without freezing the page when lines wrap to different heights. |
| `web-app.mjs` | QA of the hosted web build: library search, vendor-part messages, a placed part running live and in Simulate. |
| `web-files.mjs` | Files in the hosted web app: open and save in place, Save As, tabs across reload, recent files, file watch, download fallback. |
| `web-models.mjs` | My models in the hosted web build, through the real controls: file chooser, drop event and clicks. |
| `web-share-live.mjs` | Live short-link round trip on the hosted web app: make a short link and open it in a fresh tab. |
| `wizard-curves.mjs` | The Part Wizard Curves step: a pasted table and a digitized capacitance curve, then save, reopen, place and simulate. |
| `wizard-walk.mjs` | Every part type of the Part Wizard through every step, empty and filled, collecting page errors and bad text. |
| `import-multi-file.mjs` | File > Import with several files picked together in the web build. |
| `p17-hier-menu.mjs` | File > Export SPICE netlist with sheets as subcircuits. |

## Folders

| Folder | What it holds |
|---|---|
| `difftest/` | Seeded circuit generator for differential tests against ngspice. |
| `live/` | The live-view suite: live engine against Simulate, native against WASM, edits and accuracy. |
| `part-battery/` | One small circuit per part type, run live and in Simulate against hand values. |
| `ui-suite/` | Check families run by `ui-suite.mjs` in one app start. |
