# Inspector (`ui/src/panels/inspector/`)

The right-hand Inspector. `Inspector.tsx` shows the selected part: header, live V, I and P, parameter fields with units and sliders, the model picker and specialised editors. The parameter definitions are plain data: `params.ts` lists them per part type (`PARAMS`, `paramDefs`) and pulls in `devparams.ts`, `devparams-x.ts`, `ext-params.ts`, `p2-params.ts`, `passive-params.ts` and `xfmr-params.ts`, with `paramHints.ts` and `groups.ts` for presentation. Edits go through `state/circuit.ts` as ops. `ParamInput.tsx` and `ParamSlider.tsx` are the shared fields. The Code tab for `ctrl` and `mcu` parts is `CodeTab.tsx` with the debugger in `McuDebug.tsx`. Tests: the `ui/tests` files named for the pure modules, for example `curve-editor.test.mjs` and `mcu-export.test.mjs`, run with `node --test`.

## Files

| File | What it does |
|---|---|
| `BlockTables.tsx` | Editors for table-driven blocks (filter coefficients and similar) in the PWL table look. |
| `BypassToggle.tsx` | The Simulation row: In circuit, Bypassed open, Bypassed short, for the whole selection. |
| `CmcCurves.tsx` | Paste or import the impedance and inductance curves of a common-mode choke. |
| `CodeTab.tsx` | The Code tab for `ctrl` and `mcu` parts: editor, line numbers, colouring, error underlines. |
| `CurveEditor.tsx` | The shared editor for curve-shaped part parameters (bias derating, saturation, Rds(on) against temperature). |
| `FuncGen.tsx` | Editor for function generator sources with waveform buttons and a live preview. |
| `FuseBox.tsx` | State of a fuse, breaker or resettable fuse, with Replace and Reset. |
| `GateCapsHint.tsx` | The line under a generic MOSFET or IGBT model about its gate capacitances, and the Set from rating menu. |
| `Inspector.tsx` | The Inspector component for the selection. |
| `LiveValues.tsx` | Everything the simulation knows about one part, refreshed with the readouts. |
| `McuDebug.tsx` | The MCU debugger in the Code tab: breakpoints, Continue, Pause, Step, where it stopped. |
| `ParamInput.tsx` | One numeric parameter field: engineering notation, unit, standard values menu. |
| `ParamSlider.tsx` | Live slider for a numeric parameter, linear or logarithmic, remembered per part. |
| `PartRating.tsx` | A part's package and ratings. |
| `PowerFlagFields.tsx` | Fields of a selected power flag: net name and voltage. |
| `ProbeName.tsx` | The Name field of a probe. |
| `PwlEditor.tsx` | PWL source points as a table, with Edit as text. |
| `WireFields.tsx` | Fields of the plain wire: length, size, material, temperature, resistance and inductance. |
| `XfmrEditor.tsx` | Editor of the multi-winding transformer: templates, windings, taps, magnetising side. |
| `basicDefaults.ts` | Typical values for a basic variant from `bs-parts`, cached per type and variant. |
| `curve.ts` | Pure side of the curve editor: reading and writing pasted tables, checking and sampling. |
| `devparams-x.ts` | SPICE model parameters of diodes, BJTs, MOSFETs and JFETs beyond `devparams.ts`. |
| `devparams.ts` | Parameter fields of the core devices: semiconductors, analog ICs, power blocks, logic, mixed-signal blocks, fuses. |
| `ext-params.ts` | Parameter fields of the extension types (see [DEVICES_EXT.md](../../../../docs/DEVICES_EXT.md)). |
| `ext-readouts.ts` | Names and units of the engine's extra readouts shown in Live values. |
| `gateCaps.ts` | The text of the gate capacitance line. |
| `groups.ts` | Headings over parameter fields and the default a changed value returns to. |
| `inspector-extra.css` | Styles of field headings, the reset button and key hints. |
| `liveRows.ts` | The Live values rows of a part (device quantities, power, pins, engine readouts), shared with the pinned live values cards. |
| `loss-params.ts` | Fields of the loss model of MOSFET, IGBT and diode. |
| `mcuBreakpoints.ts` | Moves breakpoints with the code after an edit. |
| `mcuDebug.css` | Styles of the debugger: gutter marks, stopped line, debug bar. |
| `mcuExport.ts` | Exports an `mcu` program as an Arduino sketch or an STM32 HAL `main.c` skeleton. |
| `mcuPinInfo.ts` | The pin map and hover text of an `mcu` part in the Code tab. |
| `mculang.ts` | The MCU language in the Code tab: colouring, syntax list and templates. |
| `mosPresets.ts` | "Set from rating": VDMOS values for a voltage and current class, each fitted to a named datasheet. |
| `nudge.ts` | Keyboard nudging of a value: one step, Shift ten steps, Ctrl a tenth. |
| `p2-params.ts` | Fields for junction self-heating, tolerance keys and polynomial coefficients. |
| `paramHints.ts` | Standard values, linear steps and refused values for common part types. |
| `params.ts` | Parameter definitions per part type (`ParamDef`, `PARAMS`, `paramDefs`). |
| `passive-params.ts` | Datasheet parameters of resistors, capacitors and inductors beyond the plain value. |
| `rhai.ts` | A small Rhai tokenizer for syntax colouring in the `ctrl` editor. |
| `sliderRange.ts` | The range of an Inspector slider, stored on the part. |
| `tline.tsx` | Inspector fields of transmission lines with a cross-section picker. |
| `xfmr-params.ts` | Numeric fields of the multi-winding transformer apart from the windings. |
