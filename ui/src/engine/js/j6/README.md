# JS engine ports, group J6 (`ui/src/engine/js/j6/`)

The last part types ported to the JS engine from the Rust devices: subcircuits, thyristors and surge parts, optocouplers, solid-state relays, signal blocks, analog front ends, interface ICs, board parts, sensors, motors, lamps, power ICs and controllers. `index.ts` exports the registry (`J6_DEVICES`, `J6_DISCRETE`, `J6_OVERRIDE`, `j6DcGroups`) that `../JsEngine.ts` reads. The six `reg-*.ts` files list the modules of each group, and the `common-*.ts` files hold shared pieces.

## Files

| File | What it does |
|---|---|
| `analog.ts` | Analog blocks: instrumentation amp, multiplier, audio amp, dual pot, bridge sensor, 556 timer, digipot. |
| `audio.ts` | Buzzer and speaker. |
| `bldc.ts` | The brushless DC motor. |
| `blocks.ts` | Mixed-signal blocks: ADC, sample and hold, filter, dead time, soft start, UVLO, OCP. |
| `board.ts` | Board parts: connectors, test points, mounting holes, fiducials, net ties, resistor networks. |
| `dnet.ts` | The digital network `dnet`: the gates, latches and flip-flops of a vendor logic model as one event-driven part (devices/dnet.rs). |
| `bsrc.ts` | The behavioural source (B, E and G VALUE and TABLE elements). A division's slopes are taken at the 1 nV floor (bsrc.rs F2::Div). |
| `chipx.ts` | Chip variants: USB UART, I2C and SPI devices. |
| `cmc.ts` | The common-mode choke characterised from datasheet curves. |
| `common-b.ts` | Shared pieces of group B: triac core and LED helpers. |
| `common-c.ts` | Shared pieces of group C: block I/O and relative voltages. |
| `common-f.ts` | Shared pieces of group F: coils, sensor and RF helpers. |
| `csa.ts` | The current-sense amplifier. |
| `ctrlx.ts` | Supervisor and charge controller. |
| `hsctl.ts` | Hot-swap and ideal-diode controllers of an external N-FET. |
| `iface.ts` | Interface ICs: level shifter, RS-485, RS-232, isolator. |
| `igbt.ts` | The IGBT. |
| `index.ts` | Registers the J6 part types. |
| `lamp.ts` | Incandescent and neon lamps. |
| `loadsw.ts` | Load switch, e-fuse and ideal diode ICs. |
| `mech.ts` | Encoder and solenoid. |
| `modules.ts` | Sensor modules, RF parts and other modules. |
| `opto.ts` | Optocouplers and opto-interrupters. |
| `power2.ts` | Boost IC, charger, battery protection, PSU module and offline converter. |
| `prot.ts` | Thyristors and surge parts: SCR, triac, diac, GDT, MOV and bidirectional TVS. |
| `reg-a.ts` | Module list of group A. |
| `reg-b.ts` | Module list of group B. |
| `reg-c.ts` | Module list of group C. |
| `reg-d.ts` | Module list of group D. |
| `reg-e.ts` | Module list of group E. |
| `reg-f.ts` | Module list of group F. |
| `sensors.ts` | Light and field sensors. |
| `ssr.ts` | Solid-state relays. |
| `subckt.ts` | The generic subcircuit and IC box. |
| `tcouple.ts` | The thermocouple. |
| `tline.ts` | Transmission lines with losses or a geometry, and the SPICE O/LTRA DC model (`ltra_dc = 1`, tline.rs dc_model). |
| `uc384x.ts` | The UC3842 and UC3843 PWM controller family. |
