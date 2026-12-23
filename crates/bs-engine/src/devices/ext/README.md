# bs-engine extension devices (`crates/bs-engine/src/devices/ext/`)

The extension devices of `docs/DEVICES_EXT.md`: relays, switches, thermal parts, motors, optocouplers, power and interface ICs, displays, sensors, an MCU with its own language, transmission lines and more. `mod.rs` is the entry the factory asks first, and every hook returns `None` for a type it does not own. `common.rs` holds the building blocks they share (smooth contacts, coils, LED junctions, parameter specs). `tables.rs` holds the pin tables, checked by `tests/ext_pins.rs` against the editor's. Most files have a test file named after them in `crates/bs-engine/tests` (`ext_*.rs`).

## Files

| File | What it does |
|---|---|
| `amux.rs` | `amux`: analog switches and multiplexers. |
| `analog.rs` | Real models for `darr`, `timer556`, `pot_dual`, `xfmr_multi`, `bridge_sensor`, `asensor`, `inamp`, `isense_hall`, `mult`, `audioamp` and `digipot`. |
| `audio.rs` | `buzzer` and `speaker` as equivalent networks, and active buzzers. |
| `board.rs` | Board-level parts: batteries by chemistry, supercapacitor, resistor networks, strain gauge, ferrite, three-terminal capacitor, common mode choke, jumpers, net ties, connectors, test points. |
| `chip_mem.rs` | Bus memory chips: I2C EEPROM, SPI flash and a real-time clock. |
| `chip_reg.rs` | Configurable register-map targets on the `chip` part: `i2c_dev` and `spi_dev`. |
| `chip_uart.rs` | `chip:usb_uart`: a USB-to-UART bridge with real 8N1 frames. |
| `cmc_curve.rs` | The common mode choke characterised from impedance and inductance curves, fitted to a passive RLC network. |
| `common.rs` | Shared building blocks: smooth contacts, R+L coils, LED junctions, thermal nodes, parameter specs and diagnostics. |
| `ctrl.rs` | Controller and driver ICs: `gatedrv`, `hbridge`, `supervisor`, `pwmctl`, `ledctl`, `chgctl`. |
| `ctrl_pwm.rs` | Switching controllers: `pwmctl` modes, `ledctl` and the linear `chgctl`. |
| `ctrl_uc.rs` | `uc384x`: the UC3842 and UC3843 family of peak-current-mode controllers, pin for pin. |
| `digital.rs` | Digital ICs on shared logic blocks: single gates and 74xx and 4000 packages. |
| `hsctl.rs` | External-FET power-path controllers: `hsctl` variant `hotswap` (hot-swap / in-rush controllers with a current-limit amplifier and fault timer, or a VDS fault comparator) and `ideal_diode` (ORing controllers). |
| `ic.rs` | `chip` placeholder ICs and the `csa` current-sense amplifier. |
| `iface.rs` | Interface ICs: level shifter, RS-485, CAN, RS-232 and isolators. |
| `leds.rs` | LED assemblies and lamps: RGB, bar, seven-segment, matrix, incandescent and neon. |
| `mcu.rs` | `mcu`: a pin-level microcontroller that runs a `ctrl` program on its pins. |
| `mcu_debug.rs` | The program debugger of the `mcu` part: breakpoints, stepping and the state the Code tab shows. |
| `mcu_lang.rs` | The MCU language: tokenizer and compiler to one instruction list per thread. |
| `mcu_run.rs` | The interpreter that runs a compiled MCU program against electrical pins and peripherals. |
| `mcu_syntax.rs` | The Arduino-flavoured surface of the MCU language, lowered to the line-based text `mcu_lang` compiles. |
| `mech.rs` | Actuators and knobs with mechanics: `solenoid`, `servo` and `encoder`. |
| `mod.rs` | Module list and the hooks the core factory calls: `build`, `pin_names`, `pin_counts`, `specs`, `check_part`, `dc_info`, `capabilities`. |
| `models_a.rs` | Table-driven analog, power and driver types: the `models-a` set with real physics. |
| `models_b.rs` | The `models-b` types: MCU GPIO, display, sensors and RF parts, with their pin tables. |
| `models_b_display.rs` | `display` modules: behavioural controllers on real pins (character LCD, OLED, TFT, e-paper). |
| `modules.rs` | Sensor modules and RF parts: `pir`, `ultrasonic`, `touch`, `mic`, `antenna`, `attenuator`, `balun`, `saw`, `peltier`, `gas`, `ota`. |
| `motors.rs` | Rotating machines solved with the circuit: `dcmotor`, `stepper` and `bldc`. |
| `opto.rs` | `opto`: optocouplers and opto-interrupters. |
| `osc.rs` | Frequency parts: `xtal`, `resonator` (exact BVD networks) and `xo` oscillator modules. |
| `placeholder.rs` | Placeholder models for extension types that have no functional model: supply draw, ESD clamps and a leak on each pin. |
| `power.rs` | Power ICs with real pins: `ldo`, `buckic`, `loadsw` and the `ws2812` LED. |
| `power2.rs` | More power and driver ICs: `boostic`, `charger`, `batprot`, `psu_module`, `hbridge2`, `stepdrv`. |
| `prot.rs` | Diodes, thyristors and protection parts: bridge, diode arrays, ESD, current regulator diode, SCR, triac, diac, varistor, gas discharge tube. |
| `relay.rs` | `relay` and `relay_latch` with coil dynamics and contact bounce. |
| `sensors.rs` | Light and field sensors: photodiode, phototransistor, LDR, solar cell and Hall sensor. |
| `ssr.rs` | `ssr`: the solid-state relay, and the triac output shared with `opto`. |
| `switch.rs` | `sw`: mechanical switches in every variant (SPST, SPDT, toggle, push, tact, micro, slide). |
| `tables.rs` | Pin tables generated from the editor's symbol data for extension types. |
| `thermal.rs` | Thermal parts: `fuse`, `pptc`, `ntc`, `ptc`, `rtd` and `tcouple`, with their thermal nodes. |
| `tline.rs` | `tline` and `tline_diff`: transmission lines with controlled impedance, in the time domain and in AC. |
| `tline_geom.rs` | Transmission-line geometry calculator: impedance, effective permittivity, delay and per-length R, L, C, G from the cross section. |
