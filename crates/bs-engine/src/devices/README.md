# bs-engine device models (`crates/bs-engine/src/devices/`)

One file per family of device models. `mod.rs` is the factory: `build` turns a part into a `Device` and `capabilities` lists the types and variants the engine models. The core parts (passives, sources, semiconductors, logic, blocks) are here, `semi/` holds the ngspice-derived junction and MOSFET equations, and `ext/` holds the extension set described in `docs/DEVICES_EXT.md`. A part type the factory does not own is asked of `ext` first, so the core tables stay untouched. Each model implements the `Device` trait of `device.rs`. Device behaviour is tested in `crates/bs-engine/tests`.

## Files

| File | What it does |
|---|---|
| `blocks.rs` | Mixed-signal building blocks: adc, dac, sample and hold, vco, pfd, divider, pid, filter, lut, deadtime, softstart, uvlo and ocp. |
| `dnet.rs` | The digital network `dnet`: the gates, latches and flip-flops of a vendor logic model as one event-driven part. |
| `bsrc.rs` | The behavioural source `bsrc`: SPICE `B` sources and `E` or `G` sources with a `VALUE` expression or a `TABLE`. |
| `ctrl.rs` | The `ctrl` part: a programmable controller running Rhai code with MCU-style peripherals (built when the `script` feature is on). |
| `curve.rs` | Curve-shaped part parameters: `[x, y]` pairs interpolated linearly or in log scale, as the Inspector's curve editor shows. |
| `fsm.rs` | `fsm`, the state machine block like LTspice `.machine`. |
| `ics.rs` | Analog IC macromodels: opamp, comparator, voltage reference, `reg` power blocks and the 555 timer. |
| `ind_matrix.rs` | Coupled inductors given as a full inductance matrix. |
| `liveguard.rs` | The live-edit guard for extension devices whose `update` applies only some parameters in place. |
| `logic.rs` | Behavioural logic gates, `dff`, `counter4` and the sequential parts `jkff`, `tff`, `dlatch` and `srlatch`. |
| `mixed.rs` | The `pwmgen` analog PWM modulator and the construction of `ctrl`. |
| `mod.rs` | The device factory `build`, `capabilities`, and the lists of linear parts. |
| `msig.rs` | Shared pieces for the mixed-signal blocks: inputs with hysteresis, push-pull outputs, smooth diodes, timers and parameter helpers. |
| `passive.rs` | Passive parts: resistor, pot, capacitor, inductor, transformer, switches, fuse and ground, with the isolated-ground barrier. |
| `passive_x.rs` | Passives with datasheet parameters beyond the value: temperature coefficients, parasitics, bias curves, saturation. Built only when a part sets one of them. |
| `poly.rs` | POLY controlled sources (SPICE `E`, `G`, `F`, `H` with `POLY(n)` coefficients). |
| `loss.rs` | Loss model of MOSFET, IGBT and diode (`loss_model` = 1): an ideal switch whose conduction and switching losses come from the datasheet figures. Formulas and their source in the header. |
| `selfheat.rs` | Junction self-heating: Tj = Ta + P Rth with a thermal time constant, wrapped around a part only when it sets a thermal resistance. |
| `semi.rs` | Semiconductor part wrappers: diode, LED, BJT, MOSFET, JFET and the behavioural IGBT, built on the equations in `semi/`. |
| `sources.rs` | Independent and controlled sources and the waveform shapes. |
| `subckt.rs` | The generic subcircuit or IC: no model, a vendor model run in accurate mode, or a behavioural equivalent. |
| `wireseg.rs` | `wireseg`: a length of round wire as its series resistance and self-inductance. |
| `xfmr_wdg.rs` | `xfmr_wdg`: a transformer with any number of windings and taps for switching supplies. |

## Folders

| Folder | What it holds |
|---|---|
| `ext/` | The extension devices: electromechanical parts, ICs, sensors, MCU, transmission lines. |
| `semi/` | The ngspice-derived equations of the diode, BJT, JFET, MOSFET and VDMOS. |
