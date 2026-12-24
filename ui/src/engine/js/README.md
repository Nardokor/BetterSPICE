# JavaScript fallback engine (`ui/src/engine/js/`)

The TypeScript live engine used when the WASM engine is missing or fails (see `../index.ts`). `JsEngine.ts` is the engine: dense MNA, Newton with junction limiting and step halving, and the transient's integration method from the circuit's Setup (`sim.simulate.method`: trapezoidal, Gear-2 or backward Euler, as Simulate reads it). `devices.ts` holds the core device models and the registry `DEVICES`. The other part types are ported line for line from the Rust devices in `crates/bs-engine/src/devices/` and live in four registries, `j1/`, `j2/`, `j4/` and `j6/`. `JsEngine` looks a type up in `devices.ts` first, then in each registry (`J1_DEVICES`, `J2_DEVICES`, `J4_DEVICES`, `J6_DEVICES`). `solver.ts` is the LU solver, `rhai.ts` interprets the `ctrl` block scripts, `dioModel.ts` is the diode and `dutyMeter.ts` the duty readout. Tests: the `ui/tests/js-*` files, run with `node --test ui/tests/<name>.test.mjs`.

## Files

| File | What it does |
|---|---|
| `JsEngine.ts` | `JsEngine`: the live engine. Builds the topology, stamps devices, solves each step and reports diagnostics. |
| `devices.ts` | Device models for the JS engine (backward-Euler companion models, Newton for junctions) and the `DEVICES` registry. |
| `bsim3.ts` | The BSIM3v3 MOSFET equations of the Rust engine: size values, drain current, charges, junctions. |
| `cgdCurve.ts` | The VDMOS gate-drain capacitance curve and its charge, for the VDMOS and the level 1 to 3 MOSFET. |
| `dioModel.ts` | The junction diode of the Rust engine (ngspice level 1) for the JS `diode`. |
| `dutyMeter.ts` | Duty cycle and period of a switching output for the readouts. Does not change the solution. |
| `loss.ts` | The loss model in the JS engine: an ideal switch with conduction and switching losses, the twin of `loss.rs`. |
| `rhai.ts` | Small Rhai-subset interpreter for `ctrl` blocks. |
| `stateCompare.ts` | Copies and compares saved device states by value: bigints, typed arrays, NaN, and equal up to rounding. |
| `solver.ts` | LU with partial pivoting on a flat matrix, dense and sparse variants with the same results. |
| `wavemath.ts` | Waveform math for the JS engine, the twin of the Rust module. |

## Folders

| Folder | What it holds |
|---|---|
| `j1/` | Logic chips, relay, analog mux, PID, VCO, PWM controllers, power MOSFET. |
| `j2/` | MCU, displays, ctrl, state machine, DAC and LUT, WS2812, differential transmission line. |
| `j4/` | Switches, LED arrays, oscillators, drivers, bridges, buck IC, CAN, chip placeholders, servo, stepper. |
| `j6/` | Thyristors, optos, SSR, signal blocks, analog front ends, interface ICs, board parts, sensors, subcircuits. |
