# Example circuit generators (`examples/_src/`)

The source of the example circuits. Each numbered `.mjs` file exports a default function that receives `def` and calls it once per example with a slug, a category, a name and the parts, wires and notes. `node tools/validate-examples/build-examples.mjs` runs every generator, checks each circuit, writes `examples/<category>/<slug>.bsc` and `examples/index.json`, and mirrors the result to `ui/public/examples/`. A file without a default export is a standalone generator that writes its own circuit (`tps54202-buck-adjustable.mjs`). The helpers whose names start with an underscore are shared layout code: `_lay.mjs` places parts on a grid and takes the net of each pin, then `_route.mjs` draws the wires. `_h.mjs`, `_n.mjs` and `_ex1.mjs` give hand layouts. `_hier.mjs` makes hierarchical sheets. The checks that the descriptions' figures are true are in `98-dk-claims.mjs` and `99-fb-claims.mjs`, which `tools/validate-examples/behave.mjs` merges.

## Files

| File | What it does |
|---|---|
| `01-basics.mjs` | Basic circuits: voltage divider and other passive networks. |
| `02-filters.mjs` | First filter examples. |
| `03-diodes.mjs` | Diode circuits: rectifiers, clamps and similar. |
| `04-chargepumps.mjs` | Charge pump circuits. |
| `05-converters.mjs` | Switching converters. |
| `06-regulators.mjs` | Linear regulators. |
| `07-opamp.mjs` | Op-amp circuits on the internal supply rails. |
| `08-oscillators.mjs` | Oscillators. |
| `09-digital-control.mjs` | Digital control circuits. |
| `10-transistor.mjs` | Transistor amplifiers, with the symbol pin offsets in comments. |
| `11-power.mjs` | Power and drive circuits with MOSFETs and BJTs. |
| `12-digital.mjs` | Digital and mixed-signal circuits. |
| `13-sensors.mjs` | Sensor circuits. |
| `14-batteries-tlines.mjs` | Batteries and charging, and transmission lines. |
| `15-electromech.mjs` | Electromechanical circuits with relays. |
| `16-mixed.mjs` | Mixed-signal blocks: phase detector, VCO, divider, filter, soft start. |
| `17-interface.mjs` | Interface circuits: RS-485 and CAN. |
| `18-sensors-displays.mjs` | Sensors and displays. |
| `19-protection-timing.mjs` | Protection and timing circuits with voltage-controlled switches. |
| `20-power-drives-misc.mjs` | Timing, power management, drives and audio circuits. |
| `21-controllers.mjs` | Controller IC examples: boost, buck, PFC and LLC half bridge. |
| `22-tlines.mjs` | Controlled-impedance transmission lines. |
| `30-comb-logic.mjs` | Combinational logic with truth-table sweeps. |
| `30-filters-passive.mjs` | Passive filters. |
| `30b-comb-logic2.mjs` | More combinational logic: selectors, decoders, converters, ALU. |
| `31-diodes.mjs` | More diode circuits. |
| `31-latches-ff.mjs` | Latches and flip-flops. |
| `32-counters.mjs` | Counters and registers. |
| `32-opamp.mjs` | More op-amp circuits. |
| `33-state-machines.mjs` | State machines built with the `fsm` block, and a gate-level traffic light. |
| `33-transistors.mjs` | More transistor amplifiers. |
| `34-logic-families.mjs` | Logic families built at transistor level. |
| `34-oscillators.mjs` | More oscillators. |
| `35-converters.mjs` | Data converters (ADC, DAC, sample and hold). |
| `35-regulators.mjs` | More linear regulators. |
| `36-pll-clocking.mjs` | PLL, phase detectors and clock conditioning. |
| `36-switching.mjs` | More switching converters. |
| `37-control.mjs` | Control systems with electrical analogies and a PID block. |
| `37-protection-battery.mjs` | Protection and battery circuits. |
| `38-power-drives.mjs` | More power and drive circuits. |
| `38-sensors.mjs` | Sensor front ends driven by replayed stimuli. |
| `39-interfaces.mjs` | Interface and communication circuits, including open-drain buses. |
| `39-rf.mjs` | RF circuits. |
| `40-relays-switches.mjs` | Relays, load switches and driver arrays. |
| `40-tlines-more.mjs` | More transmission line circuits. |
| `41-filters-basics-more.mjs` | More filters and basic circuits. |
| `41-led-drivers.mjs` | LED drivers: constant current, PWM dimming, flashers, colour mixing. |
| `42-displays.mjs` | Multiplexed displays, keypads and addressable LEDs driven by control blocks. |
| `43-motors.mjs` | Motor drives with DC and stepper motor models. |
| `44-audio.mjs` | Audio circuits: buffers, mixers, effects, class D, crossover. |
| `45-hobby.mjs` | Hobby circuits around the 555 timer, a decade counter, comparators and an SCR. |
| `46-mcu.mjs` | Microcontroller examples written in the MCU language. |
| `47-opamp-more.mjs` | More op-amp circuits. |
| `48-opamp-more2.mjs` | More op-amp circuits, part 2. |
| `49-opamp-more3.mjs` | More op-amp circuits, part 3. |
| `50-discrete-regulators.mjs` | Discrete regulator built from MOSFETs, diodes, inductors and an op-amp loop. |
| `51-discrete-regulators2.mjs` | Discrete regulators: more buck variants and the boost family. |
| `52-discrete-regulators3.mjs` | Discrete regulators: inverting and buck-boost, isolated topologies, interleaving. |
| `53-discrete-regulators4.mjs` | Discrete regulators: transients, lockout, peak-current flyback, ripple injection. |
| `55-gate-level.mjs` | Gate-level logic from discrete transistors and diodes, and blocks built from gates. |
| `56-discrete-dacs.mjs` | Discrete DACs: ladders, strings, current steering, filtered PWM. |
| `57-discrete-adcs.mjs` | Discrete ADCs: SAR, flash, pipeline, single slope, sigma-delta. |
| `58-gates-and-converters-more.mjs` | More gate-level circuits and two more converters. |
| `59-opamp-more4.mjs` | More op-amp circuits, part 4. |
| `60-pitfalls-drive.mjs` | Gate drive and switching circuits shown the right way next to the usual mistake. |
| `60-vendor-regulators.mjs` | Switching regulators around a real vendor controller model with a discrete power stage. |
| `61-pitfalls-analog.mjs` | Analog circuits that are usually built wrong. |
| `62-pitfalls-power.mjs` | Power path, protection and supply basics that are usually built wrong. |
| `63-pitfalls-analog2.mjs` | Sensing and analog front ends that are usually built wrong. |
| `64-pitfalls-digital.mjs` | Digital and interface circuits that are usually built wrong. |
| `65-pitfalls-misc.mjs` | Sensing, power path and parasitics pitfalls. |
| `66-mcu-more.mjs` | More microcontroller examples: DAC sine, servo, stepper, thermostat. |
| `67-noise-pz.mjs` | Two circuits that open on the noise and pole-zero analyses. |
| `68-loop-gain.mjs` | An op-amp driving a capacitive load that opens on the loop gain analysis. |
| `70-ex1-sensors.mjs` | Sensor circuits for part types that had few examples. |
| `71-ex1-power.mjs` | Power, protection and passive part examples. |
| `72-ex1-parts.mjs` | Controlled sources, sensors and protection parts. |
| `73-ex1-more.mjs` | Clamps, protection, rectification and switching parts. |
| `75-ex1-ac.mjs` | Mains phase control and JFET current sources. |
| `76-ex1-r2a.head` | The header comment and pin notes of `76-ex1-r2a.mjs`. |
| `76-ex1-r2a.mjs` | Supervisors and overcurrent protection blocks, hand placed. |
| `76-ex1-r2c.mjs` | Constant-current diodes, current-controlled sources, a bidirectional current-sense amplifier. |
| `76-ex1-r2e.mjs` | Smart-switch sense output, current monitor, OTA filter, gas sensor fan control, IGBT, boost ICs. |
| `77-ex1-r2b.mjs` | Battery protection and linear charge controllers. |
| `77-ex1-r2d.mjs` | Dual-gang potentiometers, resonators, resistor networks, an off-line switcher IC. |
| `77-ex1-r2f.mjs` | Gas sensor and IGBT examples. |
| `78-ex1-r3a-power.mjs` | Soft-start and under-voltage lockout blocks, and a Li-ion charger with a temperature window. |
| `78-ex1-r3a-protect1.mjs` | Protection: varistor, polymer fuse, gas discharge tube, TVS array. |
| `78-ex1-r3a-protect2.mjs` | Protection: common-mode chokes, a TVS array, a mains input module. |
| `78-ex1-r3a-sensors1.mjs` | Analog, bridge, Hall and current Hall sensors. |
| `78-ex1-r3a-sensors2.mjs` | Light and sound sensors. |
| `78-ex1-r3a-sensors2b.mjs` | Electret microphone and photodiode circuits. |
| `78-ex1-r3a-sensors3.mjs` | Phototransistor, PIR and PTC circuits. |
| `78-ex1-r3a-sensors4.mjs` | Temperature and strain sensors. |
| `78-ex1-r3a-sensors5.mjs` | Peltier modules and ultrasonic range sensors. |
| `79-ex1-r3a.mjs` | RF: SAW filters, attenuators, gain blocks, antennas, baluns. |
| `79-ex1-r3b.mjs` | Oscillator modules and dividers. |
| `79-ex1-r3c.mjs` | Audio power amplifier modules. |
| `79-ex1-r3d.mjs` | Buck IC sequencing, Darlington array, dual diodes, JFET circuits, triac burst fire, gyrator. |
| `80-logic-types.mjs` | The plain logic part types (gates, SR latch, D latch, T and JK flip-flops) in practical circuits. |
| `81-logic-more.mjs` | More circuits around the plain logic part types and a 4-bit counter. |
| `82-hardware.mjs` | Board-level circuits with connectors, jumpers, test points, mounting holes, fiducials. |
| `83-actuators-sensors.mjs` | Dual 555, solenoid, IR receiver and touch sensor circuits. |
| `84-digipot-motor.mjs` | Digital potentiometer circuits. |
| `85-bldc.mjs` | Brushless motor circuits with Hall sensors. |
| `86-ex2-mcu-chips.mjs` | Microcontroller programs that talk to chip and display parts. |
| `87-ex2-r3c.mjs` | Encoder, servo and other microcontroller-driven examples. |
| `88-ex2-r3a.mjs` | Data acquisition and converter parts. |
| `88-ex2-r3d.mjs` | Addressable LEDs, seven-segment and matrix displays. |
| `89-ex2-r3b.mjs` | Gate drive, dead time, relays and bridges. |
| `90-offline-flyback-mcu-12v-24v.src.json` | The drawn circuit of the off-line flyback example: parts, wires, labels, probes and setup. |
| `90-offline-flyback-mcu.mjs` | Off-line flyback from 230 V AC to 12 V and 24 V with a microcontroller closing the loop. Adds the texts to the stored drawing. |
| `91-ex4a-audio.mjs` | Audio circuits, hand placed. |
| `91-ex4a-batteries.mjs` | Battery and charging circuits. |
| `91-ex4a-power.mjs` | Power management circuits. |
| `91-ex4a-protection.mjs` | Protection circuits. |
| `91-ex4a-rf.mjs` | RF circuits. |
| `91-ex4a-sensors.mjs` | Sensor circuits. |
| `92-ex4b-a.mjs` | Basic circuits, hand placed. |
| `92-ex4b-b.mjs` | Active filters (Sallen-Key sections). |
| `92-ex4b-c.mjs` | Op-amp circuits. |
| `92-ex4b-d.mjs` | Control systems. |
| `92-ex4b-e.mjs` | Diode circuits. |
| `92-ex4b-f.mjs` | Linear regulators with the `ldo` part. |
| `92-ex4b-g.mjs` | Transistor amplifiers. |
| `92-ex4b-h.mjs` | Charge pumps. |
| `92-ex4b-i.mjs` | Switching converters. |
| `92-ex4b-j.mjs` | Two discrete regulator variants, a phase-shift network, a parallel resonant tank, an emitter bypass comparison. |
| `92-ex4b-k.mjs` | A battery under a load pulse. |
| `93-dataforte-pedals.mjs` | Three guitar pedals with values from the Dataforte Audio plugins: RAT, Bad Monkey and Harmonic Percolator. |
| `94-loss-model.mjs` | Loss models: a buck converter and an IGBT inverter leg whose losses come from datasheet figures. |
| `98-dk-claims.mjs` | Numeric checks of the figures in some example descriptions, each against a hand calculation. Defines no circuits. |
| `99-fb-claims.mjs` | Numeric checks for corrected circuits, each against a hand calculation. Defines no circuits. |
| `_an.mjs` | Helpers for the 47 to 59 generators: `sch()` with a text note under the circuit, and shared device sets. |
| `_blocks.mjs` | Small reusable blocks on top of `_lay.mjs`: sweep inputs, LED rows, adders and multiplexers. |
| `_ex.mjs` | Helpers for the pitfall examples: `sch()` plus `S.off(dx, dy)` to place variants side by side. |
| `_ex1.mjs` | Hand-layout helper: parts at explicit positions and wires between named pins. |
| `_ex2.mjs` | Hand-layout helper for the logic half of the later examples: horizontal sources, lamps and rail stubs. |
| `_ex4b.mjs` | Shared pieces for the 92 generators: simulation blocks and a switch driven from a piecewise-linear source. |
| `_h.mjs` | Layout helpers shared by the example sources: `vert` and `horz`. |
| `_hgates.mjs` | Gate-level helpers for the hierarchical form of the older `_lay.mjs` examples. |
| `_hier.mjs` | Hierarchical sheets for big generated examples (`hsch`). |
| `_k.mjs` | Shared helpers for the 30 to 39 analog and power generators. |
| `_lay.mjs` | Net-driven layout: parts placed on a grid with the net of each pin, wires drawn at `L.done()`. |
| `_models.mjs` | Parameter sets reused by the examples, taken from the part library or common SPICE models. |
| `_n.mjs` | Wired-schematic helper that places parts on a coarse cell grid and lays the wires out at the end. |
| `_place.mjs` | Placement pass for net-driven layouts: docks sources in a column on the left and collapses empty channels. |
| `_r3a.mjs` | Helpers on top of the hand-layout helper, such as a vertical resistor with an LED to ground. |
| `_reg.mjs` | Helpers for the discrete switching regulator examples: power stage, error amplifier, sawtooth and comparator. |
| `_route.mjs` | Wire router for `_lay.mjs`: orthogonal wires, ground stubs, label stubs for rails and long runs. |
| `_vendor.json` | For each vendor part used by the vendor regulator examples: library file, model name, model id and pin list. Written by `tools/validate-examples/vendor-pick.py`. |
| `_vendor.mjs` | Places a real vendor controller model as a `subckt` part, using `_vendor.json`. |
| `_vh.mjs` | Parameter sets and measurement helpers for the vendor regulator examples. |
| `_vnotes.mjs` | The notes of the vendor regulator examples, put on the sheets by `tools/validate-examples/vendor-notes.mjs`. |
| `_x2-offsets.json` | Per-example position offsets that nudge the automatic placement of parts. |
| `_x2.mjs` | `withLay` as in `_lay.mjs` plus those per-part position offsets. |
| `tps54202-buck-adjustable.mjs` | Standalone generator: a synchronous buck, 12 V to 5 V at 2 A, with the feedback set by a potentiometer you can turn while it runs. |
| `transformers.mjs` | Switching supplies around the transformer with windings: flyback, forward, push-pull and half bridge. |
