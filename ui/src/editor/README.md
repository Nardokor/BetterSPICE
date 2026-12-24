# Schematic editor (`ui/src/editor/`)

The schematic canvas and everything that edits a circuit document. `EditorCanvas.tsx` mounts the `Editor` class of `editor.ts` (Canvas2D renderer and interaction) and fills its parent. Every edit goes through `circuit.applyOps` in `../state/circuit.ts`, which applies the pure operations of `docops.ts`, so a mouse edit, a hotkey and an AI edit take the same path. `gl.ts` and `dotsgl.ts` draw wire colours and current dots on WebGL2 layers. `index.ts` is the public API: the shell mounts `EditorCanvas`, panels read `../state/circuit.ts` and `../state/sim.ts`. Symbols are in `symbols/`. `npm run dev` in `ui/` serves a harness at `/src/editor/dev.html` that mounts only the canvas. Many files are pure on purpose (no DOM, no signals) so the tests in `ui/tests` load them in Node.

## Files

| File | What it does |
|---|---|
| `EditorCanvas.tsx` | Preact component that mounts the editor canvas and fills its parent. |
| `OpToggle.tsx` | The "Show on schematic" switch of the operating point result. |
| `bspart.ts` | Turns a `.bspart` (see [BSPART.md](../../../docs/BSPART.md)) into a placeable part with its symbol and pin mapping. Failures throw with the exact reason. |
| `bypass.ts` | Bypassed parts: kept in the drawing, left out of the simulation as open or shorted. |
| `bypassCmd.ts` | The bypass command for a selection (Inspector toggle, menu, palette, hotkey) as one undo step. |
| `blit.ts` | Where the cached symbol layer lands in a frame (the whole-pixel copy offset and the view origin the wires and overlays are drawn at), and when a moving view draws everything on the Canvas2D layer. |
| `centring.ts` | Centres pasted groups, duplicates and parts being placed under the mouse pointer. |
| `cmc.ts` | Reads pasted text or CSV into the datasheet curve tables of a common-mode choke. |
| `damage.ts` | Decides whether a live frame changed anything the schematic can show, to skip redraws. |
| `demo.ts` | The default document: a bridge rectifier with an LDO (`bridgeLdoDoc`). |
| `dev.html` | Page of the editor-only dev harness. |
| `dev.tsx` | Dev harness script: mounts the canvas with query options such as `warm`, `sel`, `stress` and `lib`. |
| `diagtag.ts` | Short phrases shown on the canvas for diagnostics instead of the raw codes. |
| `docops.ts` | Pure document operations. Every edit is one of these ops and `applyOp` returns a new document. |
| `dotsgl.ts` | Current dots drawn on their own WebGL2 canvas above the schematic. |
| `editor.ts` | The `Editor` class: Canvas2D renderer, hit testing, mouse and key handling. |
| `energy.ts` | Energy view: where the power of a running circuit comes from and goes, as a pure meter class. |
| `export.ts` | Exports the schematic as PNG or SVG with the same renderer as the screen. |
| `extras.ts` | Non-part elements: power flags, global labels, sheet ports, hierarchical sheets and graphics. Layout, drawing, hit tests. |
| `floatLabel.ts` | The amber floating-input line of a part label, from the W_FLOATING_INPUT diagnostics. |
| `file.ts` | Open and save `.bsc` files: native dialogs on the desktop, file input and download in the browser. |
| `flatten.ts` | Hierarchy helpers: resolve a sheet path, flatten a hierarchical file for the live engine, map frames back. |
| `fuseState.ts` | Blown fuses and tripped breakers shown on the schematic. |
| `geometry.ts` | Part transforms, body boxes, current-dot paths and label placement that avoids overlap. |
| `gl.ts` | WebGL2 layer under the schematic: background, grid, wires coloured by node voltage, junction dots. |
| `index.ts` | Public API of the editor folder. |
| `inline.ts` | In-canvas text editor for net names, values and sheet names. Replaces `window.prompt`. |
| `keymap.ts` | Maps key presses by physical position so shortcuts work on layouts without Latin letters. |
| `keys.ts` | The editor key table that generates [HOTKEYS.md](../../../docs/HOTKEYS.md). Handlers are in `editor.ts`. |
| `legend.ts` | Voltage colour legend drawn in the canvas corner. |
| `legendScale.ts` | Pure scale of that legend: bar position of a voltage and its tick labels. |
| `looks.ts` | The live view looks: voltage colours on one absolute scale and current dot size and brightness. |
| `menu.ts` | Part context menu and the hand-off to the model dialog. |
| `minimap.ts` | Minimap overlay of the whole sheet, shown automatically on big sheets. |
| `modplace.ts` | Where a module box may stand: counts what it would sit on. |
| `modules.ts` | Module analysis: pins a selection would give, their guessed direction, ties inside a placed module. |
| `netname.ts` | One rule for user-facing net names in hover cards, probes, diagnostics and tables. A voltage probe with its automatic name follows its net's name (followNetProbes). |
| `noteops.ts` | Pure part of the text note editor: what an in-place edit writes to the file. |
| `opPlace.ts` | Places the operating point values beside nets and parts without overlap. |
| `oplabels.ts` | Operating point on the schematic: net voltages and part currents drawn beside them. |
| `overstress.ts` | Standing overstress warnings for the live view, with the codes and thresholds of `crates/bs-engine/src/stress.rs`. |
| `partSymbolEdit.ts` | "Edit symbol" of a placed part: opens its symbol in the symbol editor and saves it back as one undo step. |
| `pinCards.ts` | Pinned live values cards (O, part menu): the cards over the canvas, their leader lines, drag, fold and unpin, new-card placement and the export drawing. |
| `faultNotes.ts` | Failed parts of the live view: the hatch over the part and the note beside it with Put back in. |
| `rating.ts` | Package and rating notes kept on a part, outside the parameters the engines see. |
| `retype.ts` | Changes a part's type in place (for example DC source to sine) keeping pins, wires and values. |
| `signals.ts` | Signals shared with the shell: pick on schematic, hotkeys enabled, UI requests. |
| `sliderKeep.ts` | Per-part view settings saved in the `.bsc` that add no undo step: Inspector slider ranges and the pinned live values card. |
| `stress.ts` | Generator of large documents for performance work and frame-rate checks. |
| `svgctx.ts` | Canvas2D-compatible context that records drawing as SVG. |
| `textedit.ts` | In-place editor for text notes with a small format bar. |
| `userlib.ts` | The user parts library: `.bspart` parts and `.bssym` symbols made by the user or an agent, plus the repo parts. |
| `wireJoin.ts` | Reports which named nets a hand-drawn wire joined, so the editor can show it. |
| `xfmr.ts` | The multi-winding transformer `xfmr_wdg`: the definition that gives its pins, symbol and readouts. |

## Folders

| Folder | What it holds |
|---|---|
| `symbols/` | Symbol library: pin tables, drawings, the generic IC box and user symbols. |
