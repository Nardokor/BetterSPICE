# UI unit and regression tests (`ui/tests/`)

These are the UI's node tests. Each `*.test.mjs` file runs with `node --test ui/tests/<name>.test.mjs` and uses the `node:test` runner. Most load modules from `ui/src` through the hook in `ts-hooks.mjs`, which lets plain node read `.ts` files whose imports have no extension. The full set runs through `python tools/test/ui_tests.py quick|heavy|all` (the lists are in `tools/test/ui-tests.json`). Many files pin one fixed bug and name it in their first comment. Some need a built `bspice` (`BSPICE_BIN`) or a WASM package and print a skip when they are missing. `tol-band-hooks.mjs` and `web-env-hooks.mjs` are other module hooks, and `value-text-table.json` is a data table. The subfolder `fixtures/` holds input files and `j6/` holds the part-type parity checks (see [j6](j6/README.md)).

## Files

| File | What it does |
|---|---|
| `agent-api-takeover-hx3.test.mjs` | `docs/AGENT_API.md` documents both meanings of the error code -32001, including the Take over refusal. |
| `aliases.test.mjs` | Old catalog ids resolve to their keeper through alias chains, retired entries are reported, and cycles leave the id unchanged. |
| `analysis-panes.test.mjs` | The panes of the transient plot: currents on the right axis, automatic plan, placing a trace by its unit. |
| `analysis-view.test.mjs` | Analysis view options: hidden and removed traces, chosen colours and the pane layouts. |
| `app-exit.test.mjs` | File > Quit and Help > Open log folder exist, and Quit words the unsaved-work question like the window's close prompt. |
| `auto-step.test.mjs` | The Auto maximum step of a transient: rounding and the text it shows. |
| `autosave-failed-kept.test.mjs` | A crash copy that does not reopen stays kept when a later copy fails too: the kept copies are added to, never replaced. |
| `autosave-dup-tab.test.mjs` | A duplicated browser tab gets its own tab id, so two tabs never overwrite one autosave copy. |
| `autosave-two-tabs.test.mjs` | A second browser tab leaves the first one alone, and a stopped tab's autosave copy is recovered. |
| `axis-digits.test.mjs` | Axis tick labels and readout digits stay readable on a large value that moves by tiny amounts. |
| `axis-platform.test.mjs` | Axis ticks are the same on every platform even where `Math.pow` differs in the last bit. |
| `buck-ripple-label.test.mjs` | The Inspector says the ripple of an averaged converter block is a set value. |
| `calc-adv-analog.test.mjs` | The analog Advanced calculator models (op-amp, filter, divider, pads) against published tables and references. |
| `calc-adv-parts.test.mjs` | The LED driver, heatsink and dB budget Advanced models against references, and their placed circuits run through `bspice`. |
| `calc-adv-pcb.test.mjs` | The trace, via, impedance and wire Advanced models against IPC and other standards, and their placed circuits. |
| `calc-adv-power.test.mjs` | The buck and boost Advanced model against references, and the circuit its Verify tab places, simulated headless. |
| `calc-adv-timing.test.mjs` | The 555, time constant, LC, crystal and reactance Advanced models against references, and every circuit they place. |
| `calc-circuit.test.mjs` | The circuit calculators (filter, LC, reactance, time constant, pads, divider) against published filter tables. |
| `calc-db-zero.test.mjs` | The dB calculator shows a clean 0 where the exact answer is 0 dB, not floating point noise. |
| `calc-divider.test.mjs` | The divider's Solve mode: any three of Vs, R1, R2 and Vout give the fourth, checked against the closed form. |
| `calc-hunt-hf.test.mjs` | All calculators against independently worked outside references, with the fixes of a bug hunt. |
| `calc-led-count-hx3.test.mjs` | A huge LED count in the LED calculator is worked out quickly at a capped count with a warning. |
| `calc-parts.test.mjs` | The parts calculators (LED, 555, op-amp, buck, crystal, heatsink) against references and their placed circuits. |
| `calc-pcb.test.mjs` | The PCB and unit calculators (trace, via, impedance, wire, dB) and their circuit actions through headless `bspice`. |
| `calc-signed-zero.test.mjs` | A value that rounds to zero is shown without a minus sign (`signedFixed`). |
| `calc-via-pitch-hx3.test.mjs` | The via calculator's thermal pad with a pitch of 0 or below the via diameter gives a finite via count. |
| `clip-flag-turn.test.mjs` | Copy, paste and duplicate keep the turn and mirror of a power or ground flag. |
| `cmc-curve.test.mjs` | Reading a choke's datasheet tables: units, headers, delimiters, columns and refusals. |
| `compare-curves.test.mjs` | The Assign model dialog's compare curves: device equations against hand-computed points. |
| `compat-corpus.test.mjs` | The app's parse path opens every file saved by released versions and a save and reopen gives the same document. |
| `console-model.test.mjs` | The console model: levels, channels, search, grouping and text export. |
| `crash-restart-prompt.test.mjs` | After a run that ended without closing, the next start asks whether to reopen the circuits with their unsaved edits. |
| `csv-write.test.mjs` | The Analysis CSV text is byte-identical to the old export, and the pieces the desktop writes join to the same text. |
| `curve-editor.test.mjs` | The shared curve editor's pure side: reading pasted tables, units, percent columns, log axes and interpolation. |
| `damage.test.mjs` | The live frame damage check and the GPU dot pieces: which frames count as a visible change. |
| `dots-layer-hide.test.mjs` | The GPU current dot layer hides its canvas when emptied (zoomed out below the dot zoom), so the last dots cannot stay on screen frozen. |
| `datasheet-check.test.mjs` | The Checked against datasheet mark: only a model with a record is marked, and edited copies are not. |
| `datasheet-mismatch.test.mjs` | The datasheet-mismatch records are the tracked file, are same-vendor and lie outside the documented threshold. |
| `decimate-exact.test.mjs` | `rangeMinMax` gives exactly the extremes a scan of every sample gives, also at ragged block ends. |
| `decimate.test.mjs` | Pixel-column envelopes of zoomed-out plots cover only what the line through the samples covers. |
| `decoders-more.test.mjs` | CAN, 1-Wire, PWM and Manchester decoders of the logic analyzer on good and broken synthetic frames. |
| `decoders.test.mjs` | UART and the other protocol decoders, timing measurements and trigger patterns of the logic analyzer. |
| `derate-view.test.mjs` | The Derating tab's rows: sorting, counts and states. |
| `dev-server-library.test.mjs` | The dev server serves every `parts/library` file and the examples index as modules, in the app's mode and in the web app's mode. |
| `diagtag.test.mjs` | The note tag fill is darkened until white text reads at a contrast of 4.5 to 1. |
| `disk-change.test.mjs` | A file touched on disk never reloads, a real change reloads a clean tab, and unsaved edits stay with a notice. |
| `docs-cli-commands.test.mjs` | The docs name `bspice <command>` only for commands the command line really has. |
| `docs-themes.test.mjs` | Where the docs list the themes they list all five, in the order the theme key steps through. |
| `drag-ramp-spans.test.mjs` | The ramp span of a dragged slider value follows the real gap since the previous value. |
| `driver-held-keys.test.mjs` | No new default hotkey is a key a graphics driver holds as a global hotkey. |
| `duty-meter.test.mjs` | The duty and period readouts of the gate-drive models, in the Rust and JS engines. |
| `duty.test.mjs` | The duty cycle in % next to the period on PWM and square sources, in labels, the Inspector and Measurements. |
| `energy.test.mjs` | The Energy view's arithmetic: part roles, power signs, stored-energy formulas and the ledger. |
| `engv-text.test.mjs` | Part values written as engineering text ("10n", "100k") show on the schematic as the engine reads them. |
| `equiv.test.mjs` | Live-view equivalents of vendor subcircuits: the pin map is kept and the part is marked as an approximation. |
| `error-boundary.test.mjs` | A panel that throws shows Reload panel, its sibling keeps updating, and Reload mounts it again. |
| `estimate.test.mjs` | The runtime estimate and the faster-choice offer: steps times the measured step cost, part count when unmeasured. |
| `examples-text.test.mjs` | Notes on the example sheets have a sensible size in grid units and stay short. |
| `examples-drawing.test.mjs` | Every example passes the drawing check, which reads the stored turn of one-pin parts. |
| `examples-supplies.test.mjs` | Every example draws op-amps and comparators with V+ on top. |
| `export-name.test.mjs` | Export dialogs suggest the open file's own name, not the circuit's inner name. |
| `export-bom.test.mjs` | The bill of materials dialog turns the desktop BOM answer into shown columns, left-out counts and one warning line. |
| `export-schematic.test.mjs` | The file name the EasyEDA Pro and KiCad export offers. |
| `failure-setup.test.mjs` | The Failure estimate tab reads and writes sim.failure, and Reset tab gives the defaults. |
| `faust-link.test.mjs` | The Faust tab's link to the circuit: a slider follows its part and no other change, `circuitKey` sees every other change, and the Baxandall with P1 at 0.25 renders as `faustprobe --set P1=0.25` does (skipped without the WASM package or faustprobe, `BSPICE_FAUSTPROBE`). |
| `faust-play.test.mjs` | The Faust tab's audio: the test signals and a file's loop, the safety render that refuses a value that is not a number or beyond 1 kV, and in Chrome, on a page whose script policy refuses `blob:` modules, the player's AudioWorklet (faustwasm's shared module) matching `FaustOfflineProcessor`, the clamp at ±1, the swap of a program in place with its slider set by message, a swap on a live AudioContext keeping the slider, a file source and the circuit's sources one channel per input, and a live input: opened without the browser's voice processing, at its full scale, one channel or their mean, with Chrome's fake microphone (skipped without Chrome, `CHROME`). |
| `faust-render.test.mjs` | The Faust tab's Render: the relative RMS difference as `verify-faust` measures it, and every audio example `verify-faust` checks with its defaults, compiled by libfaust and rendered by faustwasm on the circuit's own sources (bs-wasm `faustDrive`), within 1e-6 of the export's model run in Rust. Against the transient analysis, the program is as far from it as the model (skipped without the WASM package). |
| `faust-compile.test.mjs` | The page's Faust compiler (`src/faust`) is the version the export is tested with, compiles every golden export with `-double` with the inputs and outputs its header announces, gives the export's live controls as sliders, and names the line of a compile error. |
| `js-dnet.test.mjs` | JS fallback against ngspice: the digital network, its flip-flop event times and gate rules. |
| `js-ind-matrix.test.mjs` | JS fallback against the Rust engine: coupled inductors with a full inductance matrix. |
| `ldo-ext.test.mjs` | The regulator and reference fields of the inspector, and the same options in the JS fallback, the loss, idle current and supply current of its averaged step-down converter, and the current limit of its step-up converter. |
| `live-fault.test.mjs` | Fail this part in the live view: the modes a part offers and the circuit the live engine runs. |
| `fail-rates.test.mjs` | The failure estimate's rates table: groups, share and rate edits, CSV import, Property, Fails at and hours. |
| `failure.test.mjs` | The Failure estimate views read the engine's FMEA report: table, filters, estimate per measurement, cascade chain. |
| `file-watch-event.test.mjs` | A late change event of a file watched before is ignored, and file name matching ignores case and slash direction. |
| `fit.test.mjs` | Vertical fit to the visible time window shared by the Analysis plot and the paused scope. |
| `floating-input-label.test.mjs` | A floating input shows as an amber line in its part label, and the label layout keeps room for it. |
| `flatnames.test.mjs` | Names that look like hierarchy paths stay apart in the flat document and agree with the CLI's flattening. |
| `flatten-sheet-id.test.mjs` | A sheet id with a slash, colon or backslash is left out of the app's flat circuit, as bs-engine's hier.rs leaves it out, and the sheet op refuses one (else "A/B" and B inside A shared parts and nets). |
| `fuse-label.test.mjs` | A fuse's value label and its double-click edit the same quantity (rating, opening temperature or trip current). |
| `fuse-pop.test.mjs` | A blown fuse, tripped breaker or tripped PPTC draws open with its word and a flash, in the editor and the JS engine. |
| `geometry-big-graphic.test.mjs` | A huge circle, long line or diagonal wire does not slow label placement, and labels still clear big graphics. |
| `golden-values.test.mjs` | The UI reader of value text (`engineValue`, `partNum`) reads every text in `tests/fixtures/values.json` to the same number as the Rust reader. |
| `measure-summary-agree.test.mjs` | The window's agent tools on the Sallen-Key example: the summary's -3 dB point is `bw3db`'s, `allPass` is never true on missing values, `at` reads an AC sweep. |
| `model-import-card.test.mjs` | The Model found card's figures from real `bspice models import` output. |
| `model-import-save.test.mjs` | What the Model found card saves and assigns, and how the part reaches a circuit. |
| `pan-blit.test.mjs` | Panning: the GPU wires are drawn at the origin the blitted symbol layer shows, to the device pixel, so wires do not slide against the pins (`editor/blit.ts`). |
| `parity-sources.test.mjs` | Audit item 1.6: the JS engine's sources and `engine/sourcewave.ts` give every sample of `tests/fixtures/parity-sources.json`, the file `devices/sources.rs` is checked against too. |
| `parity-measure.test.mjs` | Audit item 1.6: `panels/measure/measure.ts` (and the scope's `traceStats` for frequency and duty) give every value, unit and verdict of `tests/fixtures/parity-measure.json`, the file `measure.rs` is checked against too. |
| `parity-hier.test.mjs` | Audit item 1.6: `editor/flatten.ts` and `engine/topology.ts` give the nets of every document in `tests/fixtures/parity-hier.json`, the file `hier.rs` is checked against too. |
| `parity-docops.test.mjs` | Audit item 1.6: `editor/docops.ts` gives every document of `tests/fixtures/parity-docops.json`, the file `crates/bs-cli/tests/parity_docops.rs` reads for the headless `doc.rs`. |
| `parity-devices.test.mjs` | Audit item 1.6: every device type and variant the WASM engine lists in `capabilities()` runs on a reference circuit through the WASM and the JS engine, which must agree (`tests/fixtures/parity-devices.json`). `BSPICE_PARITY_ONLY`, `BSPICE_PARITY_SHARD`, `BSPICE_PARITY_REPORT` and `BSPICE_PARITY_DUMP` narrow, split and record a run. Needs the WASM package. |
| `guide-data.test.mjs` | The in-app guide's text handling: section ids, search over the manual's sections and entities in plain text. |
| `guide-fresh.test.mjs` | `ui/public/guide/guide.json` equals what the manual sources write now. |
| `h1-fuzz.test.mjs` | Turn, mirror and move of a whole document keeps what is connected to what, and the inverse restores it. |
| `h1-globals.test.mjs` | A global label joins nets across the root and a module and a net label of the same name does not. |
| `h1-modules.test.mjs` | Making a module from any selection leaves the flattened circuit connected exactly as before. Can run in shards. |
| `h1-wires.test.mjs` | Random wires drawn one by one give connectivity equal to an independent model. |
| `ratings-reach-analyses.test.mjs` | Derating and the failure estimate get the parts' ratings, flat, inside a sheet and for every shipped example. |
| `real-symbols.test.mjs` | A library part is drawn with its model's pin names (supply top, ground bottom, input left, output right, no-connect pins left out), takes an LTspice symbol's pins in the model's pin order, and the saved IC boxes of the examples keep every pin point. |
| `p23-assign-symbol.test.mjs` | P23: Assign model gives a part already on the sheet the LTspice symbol (pins at the symbol's points, wires following, one symbol shared by two parts) or the generated box again, and a generated box of a passive network draws its internal resistors with the partners on one row. |
| `ha-orient.test.mjs` | Every catalog type and variant at every turn and mirror: pins follow the orientation and four turns are the identity. |
| `ha-paste-spot.test.mjs` | The paste free-spot search joins nothing that was separate when a free spot is within reach. |
| `ha-sheet-flag.test.mjs` | A power flag with a voltage in a child sheet drives its global net after flattening, also for a sheet placed twice. |
| `ha-shell-src.test.mjs` | Edit > Mirror is enabled while a part is being placed and the Empty sheet hint reads keys from the registry. |
| `ha-symbol-ic.test.mjs` | The symbol editor's IC box generator on random pin lists passes the audit, and `parsePinList` reads the documented forms. |
| `ha-wire-join.test.mjs` | Hand-drawn wires on random parts build nets equal to an independent reference model of the join rule. |
| `ha-wizard-nc.test.mjs` | A relay's normally-closed contact is a device pin called `nc` and is not treated as not connected. |
| `ha-wizard-roundtrip.test.mjs` | Part Wizard round trip for every template: fill, build the `.bspart`, read it back, build again gives the same part. |
| `hc-example-notes.test.mjs` | The numbers an example's note quotes match what the circuit does, using a built `bspice`. |
| `hd-agent-api.test.mjs` | The tool schemas carry the arguments `docs/AGENT_API.md` names, and the window names every analysis on a wrong one. |
| `he-ui.test.mjs` | The curve editor reads its own examples, the Place menu has its rails, and toolbar hints follow rebound keys. |
| `held-keys.test.mjs` | Which commands lose their key to a globally held hotkey, and the once-per-start notice with its dismissal. |
| `help-map.test.mjs` | Every section the F1 help map points at exists in the guide, and every part type has an entry. |
| `hg-pwl-repeat.test.mjs` | Every pass of a repeating PWL source ends on its last point, as the first pass and ngspice do. |
| `hh-selfheat-ambient.test.mjs` | A self-heating regulator without an ambient value starts at its own device temperature, in both engines. |
| `hn1-wire-net.test.mjs` | Random hand-drawn wires: the editor's nets equal an independent union-find over the segments. |
| `hx1-hunt.test.mjs` | Regression tests for the schematic editor, label and panel bugs found in one hunt, one test per bug. |
| `hx1-quit.test.mjs` | Quit and closing the window with unsaved work: the unsaved tabs reach the close prompt and Save saves them. |
| `i4-vcvs-default.test.mjs` | A controlled source added or placed without a variant is the plain one-control source with the usual four pins. |
| `ic3-param-edges.test.mjs` | The JS fallback twins of the `ic3_param_edges.rs` fixes: gas curve check and live edit, crystal cm below c0 + cl, the ldo fine difference step and the inamp slew range floor. |
| `import-exts-hx3.test.mjs` | The file types File > Import offers, a dropped file and the importer accept are the same list, including `.eprj2`. |
| `interface-size.test.mjs` | View > Interface size: a stored value outside the seven steps (90 to 150 %) is 100 %, a step fits only while the window holds 1024 x 640 at that size, the size steps down and back up with the window, and the web app's CSS zoom rewrites media queries and vw / vh to mean what they mean at 100 %. |
| `inspector-nudge.test.mjs` | Keyboard nudging in the Inspector (step sizes with Shift and Ctrl), field headings and the reset rule. |
| `efuse-light-load.test.mjs` | An eFuse with almost no load stays on past its current-limit timeout. |
| `gatedrv-dead-time.test.mjs` | The gate driver's turn-off delay and least dead time in the JS engine. |
| `pwmctl-ton-auto.test.mjs` | `ton_auto`, `fsw_v` and `dt_lo` of `pwmctl` in the JS engine, with the numbers of the Rust tests. |
| `uc384x-half.test.mjs` | The toggle of the 50 % UC384x types in the JS engine. |
| `iso-two-grounds.test.mjs` | Isolating parts (isolated DC/DC, isolated gate driver) have two grounds, and older files keep their symbol. |
| `js-bjt-ise-multiplier.test.mjs` | The JS fallback BJT reads ISE and ISC above 1e-4 as multipliers of IS, as the Rust engine and ngspice do. |
| `js-dc-cycle-kcl.test.mjs` | A JS operating point that keeps switching still satisfies Kirchhoff's current law at the reported state. Which points get W_DC_CYCLE and which are settled, and the comparison of saved states. |
| `js-vr.test.mjs` | JS fallback against the Rust engine: the O/LTRA line at DC and a division by a value that starts at zero. |
| `js-fallback-f13.test.mjs` | JS fallback against closed forms: event location, source breakpoints, operating point rounds and the 555 astable. |
| `js-fallback-f15.test.mjs` | JS fallback step control: truncation-error estimate, accept and reject rule, growth limit and the trapezoidal guard. |
| `js-fallback-f17.test.mjs` | JS fallback MOSFET level 1 and Newton convergence against the Rust engine's rules. |
| `js-fallback-f5.test.mjs` | JS fallback against the Rust engine's rules: start at the operating point, comparator output and more. |
| `js-fallback-f9.test.mjs` | JS fallback against closed forms: trapezoidal capacitors and inductors with ESR and DCR, thermal voltage, Gummel-Poon BJT. |
| `js-fallback-fx2.test.mjs` | When the last gmin step fails the JS fallback keeps the gmin solution and reports it, as the WASM engine does. |
| `js-fallback-hm1.test.mjs` | JS fallback edits while running against the WASM engine, and the circuit's own continuity. |
| `js-fallback-hm2.test.mjs` | The JS fallback's Rhai subset against Rhai as `ctrl.rs` runs it: strings, strict variables and statements. |
| `js-fallback-j1.test.mjs` | Part types ported to the JS engine (vco, pid, amux, relay, logic chips, pwmctl, MOSFET levels) against closed forms. |
| `js-fallback-j2.test.mjs` | The MCU language and the I2C OLED display in the JS fallback live engine. |
| `js-fallback-j3.test.mjs` | DAC static errors and an MCU without a program in the JS live engine, against closed form and WASM. |
| `js-fallback-j4.test.mjs` | A group of part types in the JS engine (sw, LED arrays, pfd, divider, xo, bridge, gate driver, servo, stepper and more). |
| `js-fallback-j5.test.mjs` | Logic-analyzer channels of the PPTC and of the J4 ports in the JS engine against WASM. |
| `js-fallback-j6.test.mjs` | Part types the JS engine could not run before, each as a small circuit in both engines. |
| `js-gear.test.mjs` | The JS fallback reads the Setup integration method (trap, gear, be) the way Simulate does: gear examples match the Rust engine and the trap ringing guard runs only for trap. |
| `js-freq-phase.test.mjs` | The JS fallback keeps a source's phase when its frequency or period is edited while running. |
| `js-bsim3.test.mjs` | The BSIM3 MOSFET of the JS fallback engine against ngspice: currents, capacitances and the gate current on a ramp. |
| `js-mos-depletion.test.mjs` | A MOSFET with a negative threshold is on at 0 V gate and off below it in the JS engine, n and p channel. |
| `js-supply-current.test.mjs` | An LDO in the JS engine draws its `iq` and the whole output current from the supply. |
| `js-mos1-gate-curve.test.mjs` | The JS level 1 MOSFET charges its gate along the VDMOS gate-drain curve, n and p channel, with `rg` in series. |
| `js-mos-derivs.test.mjs` | The JS MOSFET levels 1 to 3 use the conductances of the Rust engine, which are the derivatives of the drain current. |
| `js-op-bldc-hall.test.mjs` | The bldc Hall sensors and their supply load the DC point in the JS engine, against the root of the supply equation. |
| `js-op-source-step.test.mjs` | When gmin stepping fails, the JS operating point steps the sources (then the pseudo-transient continuation), as the WASM engine does: an OTA in its output knee against the root of its equations. |
| `js-source-freq-range.test.mjs` | The JS engine refuses a source frequency above 1e15 Hz at load, with the WASM engine's wording. |
| `generic-tag.test.mjs` | The Generic tag: which live model gets one, its error figure and its sentence in the web and the desktop app. |
| `js-sparse-lu-f18.test.mjs` | The JS fallback's sparse LU gives the same bits as the dense LU over thousands of MNA-like matrices. |
| `js-triac-quadrants.test.mjs` | The JS fallback triac fires only in the trigger quadrants listed, for every quadrant and three lists, and has a holding current per direction. |
| `js-uic-start-state.test.mjs` | Stateful parts start at rest at a uic start: the battery protector's overdischarge fault, the charger controller's precharge state and an SCR's dv/dt trigger do not latch from the all-zero point, and the battery's polarisation network starts uncharged. |
| `key-nets.test.mjs` | Key nets for the empty scope's probe suggestions: output, labelled nets, rails, switching nodes and input. |
| `keybindings.test.mjs` | Rebinding keys: conflicts, clear, reset, only the differences are saved, and hints read from the registry. |
| `keyfigures.test.mjs` | Key figures: which rows a kind has, numbers as written, the source mark, and golden lines the Rust reader must match. |
| `kindsplit.test.mjs` | Library groups of zener, TVS and ESD models and AVX capacitor codes, each a real catalog entry. |
| `label-turn.test.mjs` | A net label's flag side follows a turn or mirror of the selection, and a move leaves it. |
| `lang-packs.test.mjs` | Language packs: a pack file's names, swapped texts, `{x}` fills and their order, English for any text a pack lacks, the zh-CN file format, the count against `en.json`. |
| `led-glow.test.mjs` | An LED's glow follows its current: visible when dim, a solid body with a halo at full current. |
| `live-keep.test.mjs` | A capacitor edited while the live view runs keeps its voltage and an inductor its current (JS engine). |
| `live-speed-text.test.mjs` | The live view says how fast it runs (circuit time per second and the multiple of the timebase) from one function that the toolbar, its tooltip and the banner share. |
| `live-legend-op.test.mjs` | The New look's voltage legend scale and the operating point label placement. |
| `live-native.test.mjs` | The native live engine's page side: reply format, exact float arguments and kept rows between calls. |
| `live-suite-killtree.test.mjs` | The live suite stops a timed-out item by killing the worker's whole process tree by PID. |
| `live-suite-rules-hm2.test.mjs` | Two rules of the live-versus-Simulate suite in closed form (a non-repeating pulse is a step, a DC-level move fails). |
| `load-bounds.test.mjs` | A circuit file or clipboard text with huge coordinates is refused at once, naming the part or wire. |
| `logic-saved.test.mjs` | Logic analyzer decoders saved in the circuit file round-trip, and partial values load with defaults. |
| `logic-view.test.mjs` | The logic analyzer's time window maths, search and export. |
| `looks.test.mjs` | The New live look: voltage colours and the current dot laws. |
| `loop-gain.test.mjs` | Loop-gain analysis in the UI: result shape, break point, setup defaults, CSV and what an agent reads. |
| `mcp-app-view.test.mjs` | The MCP App page reads the view data of a tool result and makes one plot pane per unit. |
| `mcu-code.test.mjs` | The editor-side MCU language detection and pin scan, with the same cases as the engine. |
| `mcu-debug.test.mjs` | MCU debugger breakpoints live on the part, are sorted and cleared, and move with their lines. |
| `mcu-export.test.mjs` | Export of an MCU program as an Arduino sketch or an STM32 HAL file. |
| `md1-network.test.mjs` | The JS fallback runs a multi-node vendor equivalent exactly as the same parts drawn flat. |
| `loss-model.test.mjs` | Loss model in the JS engine: energy per cycle times frequency, both current directions, step independence, defaults equal to Rust. |
| `measure-thd.test.mjs` | THD and THD+N measurements: the engine's Fourier core, units, limits, the noise band and refusals. |
| `measure-badge.test.mjs` | The Measurements badge: no PASS over a result with no data to judge. |
| `measure.test.mjs` | Named measurements on synthetic waveforms with the same expected numbers as the Rust tests. |
| `modules.test.mjs` | Modules (subcircuit sheets with named, directed pins): creating with chosen pins, pin ops and label ties. |
| `mos-presets.test.mjs` | The Set from rating presets of a generic N-channel MOSFET and the hint that names them. |
| `mosfet-caps.test.mjs` | A generic MOSFET or IGBT is placed with the capacitances of a real part of its class, and older parts keep theirs. |
| `net-label-pin.test.mjs` | Moving a net label leaves every other label's flag where it is, also after reopening. |
| `netlist-export-notes.test.mjs` | File > Export SPICE netlist through the WASM engine: the note of parts left out stays one comment line, whatever their ids and types hold. |
| `no-wasm-analyses.test.mjs` | With the WASM engine not loaded, AC, DC sweep, noise, pole-zero and loop gain say what is missing and why. |
| `noise-pz.test.mjs` | Noise and pole-zero analyses in the UI: band integration, result shapes, setup defaults and refusals. |
| `roles.test.mjs` | Part roles for the sensitivity table and what sets each transfer function figure. |
| `sens-result.test.mjs` | Sensitivity result: ranking, units, worst case, summary, CSV and the setup refusal. |
| `tf-result.test.mjs` | Transfer function result: gain, dB, resistances and CSV. |
| `noteops.test.mjs` | An in-place note edit writes one op list, so it is one undo step. |
| `open-bad-files.test.mjs` | A file that is not a circuit is refused in plain words, and a part of an unknown type opens with a note. |
| `open-into-blank-start.test.mjs` | File > Open replaces the untouched blank sheet of the start-up and keeps a sheet that has content. |
| `open-recent-only-opened.test.mjs` | A file that fails to open stays off the recent files list. |
| `osc-kick.test.mjs` | The start-up kick for balanced oscillators: when it is offered and where the pulse goes. |
| `overstress.test.mjs` | Standing overstress warnings: same codes and thresholds as the engine's `stress.rs`. |
| `p2-engine-gaps.test.mjs` | Inspector fields for self-heating, tolerance keys and POLY sources. |
| `p2-js-poly.test.mjs` | The JS fallback runs POLY sources with the numbers the Rust engine gives. |
| `p3-gap-fields.test.mjs` | Inspector fields for engine keys: supercapacitor slow branch, unbuffered inverter and BJT substrate. |
| `packed-worker.test.mjs` | A ticketed result still arrives byte for byte when the inflating worker cannot start. |
| `packed-z.test.mjs` | Compressed pieces of a big result inflate to the identical bytes, and a ticketed result arrives unchanged. |
| `packed.test.mjs` | The desktop's packed result buffers: header JSON, padding, f64 views, and a result fetched in pieces. |
| `param-text.test.mjs` | Engineering text for a numeric parameter is stored as the number, and text that is not a number is refused. |
| `params-js-parity.test.mjs` | The JS engine honours the datasheet keys of passives and sources with the Rust engine's numbers. |
| `params-semis.test.mjs` | The SPICE parameters the Inspector lists for semiconductors are keys the engine reads, each with unit and default. |
| `part-names.test.mjs` | A plain part number finds the vendor models, with the same rules and fixture as the Rust side. |
| `part-symbol.test.mjs` | A part's own symbol (Move pins) audits clean, keeps pins in place and goes back to the built-in symbol. |
| `paste-message.test.mjs` | Pasting text that is not a circuit says what the clipboard held. |
| `paste-wire.test.mjs` | Paste and placing centre on the mouse, and a hand-drawn wire goes exactly where it was drawn. |
| `physical-signals.test.mjs` | A quantity probe reads a part's readout live and as the engine series `@part[q]` in Simulate. |
| `pinclean.test.mjs` | Pin list cleanup of subcircuit headers: comments are not pins and real names are kept. |
| `pin-cards.test.mjs` | Pinned live values cards (P27): `part.card` adds no undo step, stays through Undo / Redo, delete + Undo, copy / paste and save. Capacitor energy and 555 Output rows. New cards placed clear of the others. |
| `pl-text-polish.test.mjs` | A POLY source shows POLY, tours name keys through `{key:command}` and tour prose has no semicolons. |
| `placement.test.mjs` | Pin-role placement rules shared with `bspice mcp`, checked against golden cases. |
| `power-flag-rename.test.mjs` | A power flag named after its voltage follows the voltage set in the Inspector, as one undo step. |
| `power-source-flag.test.mjs` | A power flag with a voltage is an ideal DC source: voltage text parsing, display and the net's flags. |
| `predictor.test.mjs` | The Newton predictor toggle is off by default and the run note shows the measured numbers. |
| `probe-names.test.mjs` | Custom probe names and colours carry over to every view and survive save, reopen and undo. |
| `probe-signals.test.mjs` | All signals plots exactly the circuit's probes, each matched to its engine signal, in probe order. |
| `probepair.test.mjs` | One probe with a chosen quantity (voltage, current or both) and the `.bsc` round trip of probes. |
| `rating.test.mjs` | A resistor's package and power rating: distinct package ids, positive ratings, and none when missing. |
| `readings-linear.test.mjs` | Live readings grow with the part count and not with its square. |
| `references.test.mjs` | Several kept reference runs in the Analysis view: names, colours and dropping the oldest. |
| `reopen-identical.test.mjs` | A file reopened and saved again is byte-identical to what was saved, wires included. |
| `report-options.test.mjs` | File > Generate report: section order, what the session has run, and the options given to the builder. |
| `report-plot-svg.test.mjs` | The browser report's waveform plot keeps a probe's colour and unit from the file inside their own attribute and text. |
| `report-problem.test.mjs` | Help > Report a problem and the update-check switch: diagnostics hold no circuit content unless ticked. |
| `report-send.test.mjs` | Report Send: the body holds only what the dialog shows, optional boxes start off and only Send sends. |
| `report-stats.test.mjs` | Report waveform statistics: mean and RMS are time-weighted on uneven steps. |
| `restore-no-false-change.test.mjs` | A restored tab shows no false "changed on disk" notice, and a real change between sessions is noticed. |
| `rotate-everything.test.mjs` | Every part type, variant, flag and graphic rotates, and four quarter turns put each back exactly. |
| `rotate-text.test.mjs` | Text inside a turned symbol stays upright and a turned flag's name clears its own line. |
| `run-memory.test.mjs` | The run notice's memory warning and the pre-run point count of an ngspice transient. |
| `run-step.test.mjs` | A Simulate run shows as numbered steps, each with its own progress, and never leaves a full bar behind. |
| `save-keeps-strings.test.mjs` | Save keeps the text typed inside strings in code. |
| `save-sheet-files-agent.test.mjs` | Every Save writes the modules kept in their own files: the agent's `save_circuit` too, and a Save as whose dialog returns on another tab saves its own tab's modules. |
| `scale-limits.test.mjs` | Min and max typed for a plot's y axis: reading the fields and the axis they set. |
| `seg7mux.test.mjs` | Four-digit seven-segment lighting: LED currents from pin currents and the persistence average. |
| `series-on-crossed-wire.test.mjs` | A part put in series on a wire at computed points (the diode quick fix's 330 Ω, the PCB calculators' series parts) keeps its pins off a wire that crosses there, so no net is joined. |
| `sim-summary-shape.test.mjs` | The window's `simulate` summary has the headless one's keys, on one circuit and the shape file both check. |
| `tab-bulk-close.test.mjs` | Right-click tab menu: Close other tabs, to the right and all, with one question (or none) for unsaved tabs. |
| `session-restore.test.mjs` | Start-up session restore: what is kept per tab and what a restart reopens. |
| `setup-check.test.mjs` | A setup the run would refuse is named before the run starts. |
| `share-codec.test.mjs` | Share links: encode and decode give back the same circuit for every example, and a cut link says what is wrong. |
| `share-save-copy.test.mjs` | Share > Save .bsc writes a whole copy (modules inside) and leaves the open circuit unsaved and on its own file. |
| `sheet-blank.test.mjs` | The Empty sheet hint shows only while nothing is drawn, and a sheet with only power flags is not blank. |
| `sheet-file-paths.test.mjs` | A module's own file is read, opened and saved only by a path inside the circuit's folder, never by a path with a drive, share or root or one that climbs out with `..`. |
| `slider-ramp.test.mjs` | A dragged slider ramps the live engine linearly over the run time since the previous value. |
| `slider-range-keep.test.mjs` | An Inspector slider's Min, Max and Log belong to the part and add no undo step. |
| `soft-range.test.mjs` | A far-out value such as 1e99 ohm warns under the field, and normal values do not. |
| `spectrum.test.mjs` | The live FFT tab: windows, FFT against a direct DFT, units, averaging, peaks and distortion figures. |
| `spice-elems.test.mjs` | Parts whose ids clean up to one ngspice element name are renamed by the exporter's rule. |
| `spice-names.test.mjs` | A source written with ngspice parameter names opens with BetterSPICE's names, as the engine reads them. |
| `suggest-feature.test.mjs` | Help > Suggest a feature: the body holds only the ticked parts and at most 3 pictures, a picture over 2 MB or of a wrong type is refused, only Send sends, and the report Worker takes the suggestion. |
| `temp-sweep.test.mjs` | Temperature step and corners of the parameter step: lists, ranges, limits and one circuit copy per temperature. |
| `thd-sweeps.test.mjs` | THD run plan, swept amplitudes, the sweeps' verdict and CSV, and the THD setup refusals. |
| `themes.test.mjs` | The Graphite, Slate and Gray themes meet WCAG AA, and the New look's colours follow the light canvas. |
| `time-left.test.mjs` | The progress line's numbers: percent held under 100 while working, and time left with the wrap-up. |
| `timebase-roll.test.mjs` | The timebase slider rolls past its ends into the next or previous unit. |
| `tip-fit.test.mjs` | The waveform hover card in a short plot: below or above the pointer, fewer rows, one line when very short. |
| `toast-plain.test.mjs` | The same toast is shown once, the internal author tag is hidden, and raw parser text becomes words. |
| `tol-band-hooks.mjs` | Module hook that lets node load the WASM live engine package, which uses Vite's `import.meta.glob`. |
| `tol-band.test.mjs` | The live tolerance band uses the engine's own worst-case corners, and nominal corners reproduce the nominal run. |
| `tolerance.test.mjs` | The pure side of Tolerance analysis: statistics, yield, sensitivity, histogram, CSV and reference helpers. |
| `tour-integrity.test.mjs` | The tours are data with unique shaped step ids, titles, bodies and wait texts for every Try-it step. |
| `trace-record.test.mjs` | The scope's recording: reads at any zoom cost a screenful, zooming loses no detail and memory stays bounded. |
| `trace-stats-uneven.test.mjs` | The mean of a fast logic signal in the scope statistics is time-weighted and independent of step spacing. |
| `tran-all-big.test.mjs` | A full transient past the JSON text limit (about 28 million values) gives every signal at every step, and `tranArrays` matches `tran` bit for bit. |
| `tran-frame.test.mjs` | The readouts' frame out of a finished transient: interpolated at the playhead, NaN when not saved. |
| `faust-node.mjs` | Loads libfaust in node for the Faust tests, as the Faust worker loads it. |
| `ts-hooks.mjs` | Module hook for the tests: lets plain node load `src/*.ts` files whose imports have no extension. |
| `turn-four.test.mjs` | Four quarter turns of a whole selection put every part, wire and label back where it was. |
| `ui-text-rules.test.mjs` | Scans every UI source file's text for the writing rules (no em dash, semicolon between words, exclamation mark). |
| `undo-analysis-kind.test.mjs` | Undo and Redo keep the analysis kind last chosen, since it is view bookkeeping and not an edit. |
| `update-go-back.test.mjs` | The Updates dialog offers Go back to the version before the last update, with the steps stated. |
| `updates-text-hx3.test.mjs` | The Updates dialog shows the update server's fragments as sentences with a capital and a full stop. |
| `utf8-sources.test.mjs` | Every file under `ui/src` decodes as UTF-8. |
| `v4-bsrc.test.mjs` | The JS behavioural source follows the Rust grammar and precedence and ngspice numbers, with exact derivatives. |
| `v4-comparator.test.mjs` | The JS comparator's open-drain output crosses its middle with the push-pull edge, and `tpd_od` is read at the overdrive. |
| `value-text-table.json` | How ngspice reads each value text as a resistor, capacitor, inductor and other value, shared with a Rust test. |
| `value-text.test.mjs` | Value text is read as ngspice reads it, against the shared table, in every place the UI shows a value. |
| `vcolor-standard.test.mjs` | The default voltage-colour value is `standard`, and an older saved name opens with the default. |
| `vite-server.mjs` | Vite's `createServer` for tests: each server gets a cache folder of its own, so test files can start together. |
| `view-memory.test.mjs` | The Analysis plot keeps its zoom per analysis tab and view mode, and a new run keeps it. |
| `voice-lint.test.mjs` | Runs the voice lint over the UI strings, generated pages, Rust messages, docs, examples, What's new, CODEBASE.md and the folder READMEs (zero hits), and checks that every source folder has a complete README.md. |
| `w2b-generic-params.test.mjs` | Datasheet fields of the generic voltage reference, op-amp, comparator and power block in the Inspector. |
| `w2b-js-parity.test.mjs` | The JS engine honours the datasheet keys of the generic reference, op-amp, comparator, 555, power block and gates. |
| `w3f-module-files.test.mjs` | Module files: a nested module is found next to the file that names it, and Save As never writes over another design's module file. |
| `w3f-sheet-depth.test.mjs` | Sheets nested more than 16 levels deep are left out with a diagnostic, as bspice does, and later sheets keep their own diagnostics. |
| `w3f-wizard-draft-tabs.test.mjs` | The Part Wizard keeps one draft per tab. |
| `wave-draw.test.mjs` | Column bands for many traces equal the one-column-at-a-time range. |
| `web-catalog.test.mjs` | The web build's catalog: every source's rows and our generic model data, never vendor model text. A not-allowed part places and runs through the page's model lookup. A scan of the built catalog and examples finds no vendor model definition line. |
| `web-claude.test.mjs` | Connect Claude: pairing codes and relay logic of the Worker side, and the tab side's result shaping. |
| `web-env-hooks.mjs` | Module hook for the web-catalog proof: loads the page's model lookup modules in node with the web build's `import.meta.env` and the symbol catalogue stubbed. |
| `web-files.test.mjs` | The web app's file handle store and its rules: recent list, tab handles and reload. |
| `web-links.test.mjs` | The web app's update check and short share links: version reading, the What's new link restriction, and which `vite:preloadError` payloads are a file that did not load. |
| `web-models-cards.test.mjs` | My models: which `.MODEL` cards become engine parts, with which parameters, and which are refused. |
| `web-models-parse.test.mjs` | The reader of the user's own model files: continuation lines, comments, encrypted blocks and a very long line. |
| `web-report-worker.test.mjs` | The bug report Worker run offline against a real SQLite database: what is stored and what is left out. |
| `web-share-delete.test.mjs` | A short share link can be deleted by the browser that made it, with the right key only. |
| `web-share-preview.test.mjs` | Bot detection and the share preview page of the Worker, and the tags in the web build's head. |
| `welcome-first.test.mjs` | Start order: the Welcome tutorial first, What's new after it closes. |
| `whatsnew.test.mjs` | What's new after an update: versions are read from the forms the app writes, shown once per version change. |
| `wizard-curves.test.mjs` | Part Wizard curves: units, pasted tables, point checks, digitizer calibration and fits. |
| `wizard-packages.test.mjs` | Which packages each kind of part offers, and that every package the table names exists. |
| `wizard-readnum.test.mjs` | Part Wizard field values: units as typed, PDF minus signs and decimal commas. |
| `wizard-state.test.mjs` | Part Wizard drafts: older drafts and bad input load without a crash. |
| `xfmr-wdg.test.mjs` | The transformer with windings and taps: pins, symbol, wires on definition change, templates and readouts. |
| `browser-stub.mjs` | Test harness that stands in for the browser. |
| `command-table.mjs` | The shell command registry for behaviour tests. |
| `export-netlist-hier.test.mjs` | File > Export SPICE netlist with sheets as subcircuits. |
| `js-smooth-step.test.mjs` | JS engine step control at a switching edge and the DC point of a script circuit. |
| `js-states-at-solution.test.mjs` | JS engine integration states against a closed form. |
| `js-step-control.test.mjs` | JS engine step control for a request shorter than the live step. |
| `wave-math-js.test.mjs` | The JS twin of the waveform math. |
| `wave-math-panel.test.mjs` | The Math panel expressions against closed forms. |
| `wave-math-rows.test.mjs` | Math rows: time axis, sliding RMS, names, undo, FFT range. |
| `wave-math-wasm.test.mjs` | Waveform math in the WASM engine. |
| `wheel-step.test.mjs` | The mouse wheel step scheme. |
| `wire-currents-flags.test.mjs` | Wire currents next to power flags, grounds, net labels and sheet ports, in both drawing directions. |

## Folders

| Folder | What it holds |
|---|---|
| `fixtures/` | Input files and data the tests read. |
| `j6/` | Part-type parity checks of the JS fallback engine against the WASM engine. |
| `needed-pins.test.mjs` | A part is drawn with all its pins when its symbol would leave out one it needs, a saved circuit's message names the pin, and the tool that measures the pins. |
