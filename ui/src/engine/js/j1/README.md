# JS engine ports, group J1 (`ui/src/engine/js/j1/`)

Part types ported to the JS engine from the Rust devices, each in its own file so the shared registry in `../devices.ts` stays unchanged: the logic chips, relays, analog multiplexers, mixed-signal blocks and PWM controllers. `index.ts` exports `J1_DEVICES`, `J1_DISCRETE` and `j1DcGroups`, which `../JsEngine.ts` reads. `common.ts` has the shared pieces (thresholds, supplied outputs, parameter reads).

## Files

| File | What it does |
|---|---|
| `amux.ts` | Analog switches and multiplexers (`devices/ext/amux.rs`). |
| `blocks.ts` | The `vco` and `pid` mixed-signal blocks. |
| `common.ts` | Shared pieces of the J1 ports: thresholds, level outputs, soft diode, leak, event timing, parameter reads. |
| `index.ts` | Registers the J1 part types. |
| `logic.ts` | The 74xx and 4000 logic packages. |
| `pwmctl.ts` | PWM controllers (`pwmctl`) and LED controllers (`ledctl`). |
| `relay.ts` | `relay` and `relay_latch` with coil inductance and datasheet timing. |
| `bsimfet.ts` | A MOSFET on a BSIM3v3 card, around the equations of `../bsim3.ts`. |
| `vdmos.ts` | The vertical power MOSFET `VDMOS`. |
