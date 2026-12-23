# JS fallback part-type groups (`ui/tests/j6/`)

These files are the groups of node tests for the part types ported to the JS fallback engine (`ui/src/engine/js`). [js-fallback-j6.test.mjs](../js-fallback-j6.test.mjs) imports every group, and each group imports the shared helpers in `harness.mjs`. Each test runs a small circuit in the JS engine and in the WASM engine and compares every accepted step (node voltages and pin currents), and also checks a closed form where the part has one. The tests skip when no WASM package is found (`BSPICE_LIVE_PKG`, else `ui/src/engine/wasm/pkg`). Run all groups with `node --test ui/tests/js-fallback-j6.test.mjs`.

## Files

| File | What it does |
|---|---|
| `a.mjs` | Group A: the `uc384x` controller and the `subckt` kinds (equivalents, auto equivalents, open pins, n-port, multi), plus the engine changes they needed. |
| `b.mjs` | Group B: `scr`, `triac`, `diac`, `gdt`, `mov`, `crd`, bidirectional TVS, `opto`, `ssr`, `lamp` and `igbt`. |
| `c.mjs` | Group C: the blocks (`filter`, `adc`, `sh`, `deadtime`, `softstart`, `uvlo`, `ocp`) and the analog blocks (`mult`, `inamp`, `audioamp`, `bridge_sensor`, `pot_dual`, `timer556`, `digipot`). |
| `d.mjs` | Group D: `speaker`, `buzzer`, level shifters, `rs485`, `rs232`, `isolator`, `chip` and the current sense amplifier. |
| `e.mjs` | Group E: load switches, hot-swap and ideal-diode controllers, chargers, battery protection, boost ICs, power modules, thermocouple, encoder, solenoid, supervisors, charge controllers and BLDC. |
| `f.mjs` | Group F: board parts (common-mode choke with curve fit, resistor networks, strain gauge, ferrite, jumpers, net ties), sensors, modules and RF parts. |
| `g.mjs` | Group G: transmission lines with losses or a geometry (coax, microstrip, stripline, pair), against WASM and closed forms. |
| `harness.mjs` | Shared helpers: one vite server for the JS engine, the WASM package loader, circuit builders and step comparisons (`assertClose`, `at`, `rising`, `falling`). |
