# Extended device types (contract, part coverage)

Extends `docs/DEVICES.md` with every type a PCB schematic needs (see `docs/PART_COVERAGE.md` for the LCSC category matrix and `docs/CATEGORIES.md` for the taxonomy). Same rules as DEVICES.md: pin order is fixed per type and variant, pin currents are reported **into** the part, params are SI plain numbers, a missing key takes its default. Pin positions live in `ui/src/editor/symbols/ext-pins.ts` (SYMBOLS.md picks them up).

Where a type already appears in DEVICES.md (the electromechanical seed: `relay`, `relay_latch`, `ssr`, `sw`, `amux`, `opto`, and `fuse`, `pot`, `battery`, `xfmr`), this file is the **precise** spec and wins on detail; it never changes a seed pin order.

## 0. Conventions for every extended type

### 0.1 Tiers

Every type lists its parameters with a tier letter:

- **B** (Basic): the 2–4 fields shown on a freshly placed draft part, prefilled with the typical default. The part simulates with only these.
- **Q** (Quick): datasheet basics. The Quick tab asks for datasheet quantities (named in the type's *Quick fields* list) and `bs-parts::quick_model(kind, fields)` maps them to params; the mapping is given per type.
- **A** (Advanced): every remaining raw parameter.

Switching tier never loses values: Basic and Quick only write params, Advanced shows all of them.

### 0.2 Simulation level

Each type is one of:

| level | meaning |
|---|---|
| **exact** | built from exact-class primitives (R, C, L, K, diode, BJT, MOSFET, switch) with ngspice equations. Not every such type is exported to ngspice yet: 0.2.1 lists what `bspice export-spice` writes for each type |
| **behavioural** | event / state-machine or algebraic model in the engine (`crates/bs-engine/src/devices/ext`); exported to ngspice as a B-source / XSPICE equivalent where one exists, else marked "accurate-only on our engine" |
| **pass-through** | no physics: pins are plain net nodes (connectors, test points, mounting holes); `mate` joining rules below |
| **placeholder** | no functional model: supply current between named supply pins, high-impedance inputs with ESD clamps, outputs idle (released). Used for memories, complex digital ICs, RF modules until a model is assigned |

### 0.2.1 What goes to ngspice, per type

Measured on every type and variant of the part catalog with `bspice export-spice` (0.8.0 beta). `bspice verify` compares
the first group point by point (the exact class of `bs-verify`, `EXACT_TYPES`). The second is exported as an equivalent
network or behavioural source with the limits named, and `verify --all` treats a circuit with one of them as approximate
class: its own circuits in `verification/params` (`p3_*`, `px_*`) check it. The third is left out of the deck with the
comment `approximate-class model, not exported`, and `bspice verify` reports a circuit with such a part as a SKIP that
names the part, never as a pass.

- **Exported with the engine's own equations** (41): `res`, `cap`, `ind`, `pot`, `xfmr`, `xfmr_wdg`, `cmc`, `switch`, `vswitch`, `vdc`, `vsin`, `vpulse`, `vpwl`, `idc`, `isin`, `vcvs`, `vccs`, `ccvs`, `cccs`, `diode`, `led`, `npn`, `pnp`, `nmos`, `pmos`, `njf`, `pjf`, `tline`, `tline_diff`, `not`, `and`, `or`, `nand`, `nor`, `xor`, `dff`, `jkff`, `tff`, `dlatch`, `srlatch`, `counter4`.
- **Exported as an equivalent with stated limits** (25): `battery`, `cap` (variant supercap: ESR, slow branch and leakage), `cap3`, `comparator` (`tpd_od` is not exported), `deadtime`, `ferrite` (at zero DC bias, the engine derates L and Rp with the DC current), `fuse` (at its cold resistance, ngspice never blows it), `pptc` (at its untripped resistance, ngspice never trips it), `gnd` (variant iso, the isolated-ground barrier), `ifunc`, `vfunc`, `vsquare`, `igbt`, `ldo` (every variant but adj3 and adj5, which are not exported), `mov` (the energy account stays in the engine), `opamp`, `pwmgen`, `reg` (every kind, the ripple of the switching kinds and 1/f noise are not exported), `sw` (at the lever position the file holds), `timer555`, `timer556`, `vref`, `wireseg`, `xtal` (no start-up kick), `resonator` (no start-up kick).
- **Not exported** (109): `adc`, `amux`, `antenna`, `asensor`, `attenuator`, `audioamp`, `balun`, `batprot`, `bldc`, `boostic`, `bridge`, `bridge_sensor`, `buckic`, `buzzer`, `can`, `charger`, `chgctl`, `chip`, `conn`, `crd`, `csa`, `ctrl`, `dac`, `darr`, `dcmotor`, `diac`, `digipot`, `diode2`, `display`, `divider`, `encoder`, `esd`, `fiducial`, `filter`, `fsm`, `gas`, `gate`, `gatedrv`, `gdt`, `hall`, `hbridge`, `hbridge2`, `inamp`, `irrx`, `isense_hall`, `isolator`, `jumper`, `lamp`, `ldr`, `led_bar`, `led_rgb`, `ledctl`, `ledmatrix`, `loadsw`, `logic`, `lut`, `lvlshift`, `mcu`, `mhole`, `mic`, `mult`, `net_tie`, `ntc`, `ocp`, `offline`, `opto`, `ota`, `peltier`, `pfd`, `photodiode`, `phototr`, `pid`, `pir`, `pot_dual`, `psu_module`, `ptc`, `pwmctl`, `relay`, `relay_latch`, `rfamp`, `rnet`, `rs232`, `rs485`, `rtd`, `saw`, `scr`, `seg7`, `seg7x4`, `servo`, `sh`, `softstart`, `solar`, `solenoid`, `speaker`, `ssr`, `stepdrv`, `stepper`, `strain`, `supervisor`, `tcouple`, `touch`, `tp`, `triac`, `ultrasonic`, `uvlo`, `vco`, `ws2812`, `xfmr_multi`, `xo`. Of these, `conn`, `fiducial`, `mhole`, `net_tie` and `tp` are pass-through (no element, nothing to export). These are built from exact primitives in the engine but have no export yet: `pot_dual`, `rnet`, `xfmr_multi`, `jumper`, `strain`, `bridge`, `diode2`, `esd`, `darr`, `led_rgb`, `led_bar`, `seg7`, `seg7x4`, `ledmatrix`, `photodiode`, `solar`, `bridge_sensor`, `antenna`, `saw`, `balun`, `attenuator`. A vendor `subckt` part is not in these lists: it goes to ngspice with its own model file (Simulate and `verify --all`, APPROX against the vendor model).

### 0.3 Shared physics building blocks

These are referenced by many types; the engine implements each once.

- **Contact** `contact(ron, roff)`: resistor that is `ron` when closed, `roff` when open. A state change is an engine breakpoint; the resistance changes over `t_edge` = 1 µs (log-linear in R) so Newton never sees a step. With `bounce` > 0 every *closing* is followed by three bounce openings inside the window `[t_close, t_close + bounce]`: open over 10–25 %, 45–55 % and 75–80 % of the window. Openings do not bounce.
- **Armature** `a ∈ [0, 1]`: mechanical position of a relay actuator. It moves linearly from 0 to 1 in `t_up` while driven and from 1 to 0 in `t_dn` when released (A1 and A2 give both from the datasheet times). Contacts derive from `a`. A contact makes at the end of the travel that closes it: NO contacts when `a` reaches 1, NC contacts when `a` reaches 0. It breaks early in the travel that opens it: NC contacts when `a` rises above 0.4, NO contacts when `a` falls below 0.95. A form-C pole therefore breaks before it makes, as real form-C contacts do. A relay with only one contact form (form A or form B) switches it at the travel ends both ways.
- **Thermal node** `T`: `cth · dT/dt = P_self − (T − t_amb)/rth`, with `t_amb` (default = circuit temperature `sim.temp`, 25 °C) a live-editable param. `P_self` is the part's own dissipation. The state is the self-heating rise T − t_amb: a circuit started at rest (`sim.start: "rest"`, every new document) begins at t_amb, and a `t_amb` change moves T at once (only the self-heating has the time constant). State is kept across `Live::edit`.
- **Optical input** `light`: optical parts (LDR, photodiode, phototransistor, solar cell, IR receiver, light sensors) take illuminance `lux` (live slider) **plus** an optional `link` = id of an `led` / `opto`-style emitter part in the same circuit: `lux_total = lux + link_gain · I(link)` with `link_gain` (default 1e5 lx/A, i.e. 10 mA → 1000 lx). This lets an LED drive an LDR or a phototransistor without an opto package.
- **Digital input** `din(v, family)`: logic level from the input voltage using the family's VIL / VIH with hysteresis (Schmitt variants) or a mid-band snap at (VIL + VIH)/2 otherwise. Input load: `cin` (3.5 pF) to the IC's ground pin, leakage 1 µA max, ESD clamp diodes (`is` 1e-14, n 1) to the supply and ground pins unless the family is "tolerant" (`lvc`, `ttl`).
- **Digital output** `dout(level)`: push-pull source tied to the IC's **own supply pins**: high = supply pin through `rout_h`, low = ground pin through `rout_l`, edges are linear ramps of `tr`. Output current is drawn from / returned to the supply pins (KCL holds: the supply pin carries what the outputs source plus the quiescent `icc`). Open-drain outputs have no high side. Tri-state = both sides off (`roff` 1e9).
- **Supply pins**: an IC with VCC / VDD / VIN / GND / VSS pins draws `icc` (quiescent) between them. Below `vmin` (the family minimum) outputs go high-impedance and a Warning `W_SUPPLY` names the part and its supply voltage.
- **Readouts** (`Frame.extra[part]`): every behavioural type reports named live values (listed per type, e.g. `rpm`, `angle`, `T`, `state`). The editor shows them next to the symbol and the inspector lists them.
- **Readouts are signals** (1.0.0). Each readout is a signal named `@ID[key]` (the ngspice spelling of a device's internal quantity): `@M1[rpm]`, `@K1[state]`, `@TH1[T]`. It is a series of its own in a transient and a DC sweep (after the node voltages and the pin currents, in part order), a value of the operating point (`readouts: [{name, unit, value}]` in `bspice op` and the agent result), and it works wherever a signal name does: `bspice tran --probes "@M1[rpm]"`, `get_waveform`, `measure`, the Measurements panel. In the app a **quantity probe** (`"kind": "q"`, `part`, `q`, docs/ARCHITECTURE.md) shows one on the canvas beside its part with its live value, plots it on the scope and in Simulate, and names it "rpm M1": right-click the part → **Probe a physical quantity…**, or click a row of the part's **Live values** in the Inspector. The live view, the scope and Simulate read the same number (the engine asks the part, `Device::readouts`, after every accepted step). Units come from `crates/bs-engine/src/readouts.rs` (`unit`), which the UI mirrors (`ui/tests/physical-signals.test.mjs` compares them); a readout without a unit is a pure number (a state 0 or 1, a fraction 0 to 1, a count).
- **Physical quantities per type** (key, unit):

| type | quantities |
|---|---|
| `dcmotor` (brushed, gear, fan, vibration) | `rpm` (rpm, output shaft), `angle` (°, output shaft, counted on: 720 after two turns), `torque` (N·m, on the output shaft: kt i − b w, times the gear ratio), `back_emf` (V, ke w), `p_mech` (W), `eff` (0 to 1) |
| `stepper` | `angle` (°, output shaft), `rpm`, `step` (motor full steps), `torque` (N·m, windings and detent, at the output shaft) |
| `bldc` | `rpm`, `angle` (°), `torque` (N·m) |
| `servo` | `angle` (°), `target` (°) |
| `solenoid` | `x` (mm, plunger travel), `state` (pulled in), `force` (N, the coil's pull ½ i² dL/dx), `speed` (m/s, plunger) |
| `relay`, `relay_latch` | `state` (operated / set), `a` (armature 0 to 1), `i_coil` (A, `relay`) |
| `encoder` | `pos` (detents), `angle` (°) |
| `buzzer` | `spl` (0 to 1), `f` (Hz) |
| `speaker` | `p` (W, real input power over 20 ms), `spl` (0 to 1) |
| `ntc`, `ptc`, `rtd` | `T` (°C), `r` (Ω); `pptc` also `tripped` |
| `fuse` | `w` (melting I²t used, 0 to 1), `blown`; a thermal cut-off also `temp` (°C) |
| `tcouple` | `emf` (V) |
| `lamp` | `T` (K, filament), `p` (W) |
| any part with self-heating (`rth_ja`) | `tj` (°C) |
- **Interaction**: types marked *clickable* react to a click on the symbol in the live view (toggle, press-and-hold, step a knob). A click is an edit op `set_param(part, 'state', …)`, so an AI can do the same.

### 0.4 New diagnostic codes

| code | severity | when |
|---|---|---|
| `W_RATING` | Warning | a part exceeds a rating it was given (contact current, fuse voltage, coil voltage > 1.5 × nominal, motor stall time, Vce > BVceo…); names the part, the quantity, value and limit |
| `W_FUSE_BLOWN` | Warning | a fuse / breaker opened: "F1 blew at t = 12.3 ms (I = 3.1 A, I²t = 0.69 A²s)"; fix: "Click F1 to replace it, or raise irated" |
| `W_LATCH_MARGIN` | Warning | a latching relay switched on a pulse shorter than its datasheet minimum `pulse_min` |
| `W_LATCH_BOTH` | Warning | both coils of a dual-coil latching relay energised at once |
| `W_SUPPLY` | Warning | an IC's supply is below its minimum or above its absolute maximum |
| `W_UART` | Warning | a USB-UART bridge (`chip:usb_uart`) received a frame whose stop bit is low (baud mismatch), or more than 4096 bytes waited to be sent |
| `W_NO_MODEL` | Warning | a placeholder part has no functional model (it only loads its supply) |
| `W_TIMING` | Warning | a part was driven faster than its datasheet timing allows and ignored the input (an HD44780 write while its busy flag is set) |

### 0.5 Logic families (used by every digital type with a `family` param)

| family | Vcc range | VIL / VIH | rout_h / rout_l (Ω, at 5 V) | tr | tpd (typ) | icc | notes |
|---|---|---|---|---|---|---|---|
| `hc` (default) | 2–6 V | 0.3 / 0.7 · Vcc | 50 / 40 | 6 ns | 9 ns | 2 µA | CMOS, clamps to Vcc |
| `hct` | 4.5–5.5 V | 0.8 / 2.0 V | 50 / 40 | 6 ns | 12 ns | 2 µA | TTL-compatible inputs |
| `ahc` | 2–5.5 V | 0.3 / 0.7 · Vcc | 25 / 20 | 3 ns | 5 ns | 2 µA | |
| `lvc` | 1.65–5.5 V | 0.35 / 0.65 · Vcc (≥ 2.7 V: 0.8 / 2.0 V) | 15 / 12 | 2 ns | 4 ns | 1 µA | inputs 5 V tolerant (no Vcc clamp) |
| `cd4000` | 3–18 V | 0.3 / 0.7 · Vdd | 500 · 5/Vdd | 50 ns · 5/Vdd | 100 ns · 5/Vdd | 1 µA | CD4xxx series; a part with supply pins reads Vdd from them at every accepted point |
| `ls` | 4.75–5.25 V | 0.8 / 2.0 V | 100 (VOH = Vcc − 1.5 V: a one-way pull-up, an external pull-up resistor lifts the output above it) / 25 | 8 ns | 10 ns | 4 mA | input low current −0.4 mA, tolerant |

Each digital type also takes `tpd` (overrides the family value), `tr` (overrides the family's edge time; a truth-table record fitted from measured edges writes it when the vendor model's edge differs from the family's), `vcc` (only for parts **without** supply pins, default 5) and `schmitt` (0/1, hysteresis 0.15 · Vcc around the thresholds).

A truth-table unit (`gate` variant `lut<NI>x<NO>`) runs the recorded table: `tt` (hex, little-endian: bit e·NO + o is output o at input pattern e), `zt` (the same shape; 1 = that output is released at that pattern, so a tri-state or open-collector part keeps its high-impedance states; a released output is not delayed separately) and `tr` (edge time). A released output (`zt`) goes high-impedance.

---

# A. Priority types (implemented first by the engine)

## A1. `relay` — electromechanical relay (refines the DEVICES.md seed)

| variant | pins (in order) |
|---|---|
| `spdt` (default, 1 form C) | coil+, coil−, com, no, nc |
| `spst_no` (1 form A) | coil+, coil−, com, no |
| `spst_nc` (1 form B) | coil+, coil−, com, nc |
| `dpst_no` (2 form A) | coil+, coil−, com1, no1, com2, no2 |
| `dpdt` (2 form C) | coil+, coil−, com1, no1, nc1, com2, no2, nc2 |
| `4pdt` | coil+, coil−, com1, no1, nc1, … com4, no4, nc4 |
| `reed` | coil+, coil−, com, no (same physics, fast defaults below) |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `vcoil` | 5 | V | B | nominal coil voltage |
| `rcoil` | 70 | Ω | B | coil resistance |
| `ron` | 0.05 | Ω | B | contact resistance |
| `t_op` | 5e-3 | s | B | datasheet operate time: from rated voltage `vcoil` applied to the coil until the last contact has switched (NO closed, or NC open for form B), bounce not included |
| `t_rel` | 3e-3 | s | Q | datasheet release time: from coil power removed, with nothing across the coil, until the last contact has switched (NC closed, or NO open for form A), bounce not included |
| `vpick` | 0.75 · vcoil | V | Q | must-operate voltage |
| `vdrop` | 0.1 · vcoil | V | Q | must-release voltage |
| `lcoil` | 0.05 | H | A | coil inductance (armature open) |
| `lcoil_closed` | 1.5 · lcoil | H | A | coil inductance with the armature closed (L follows `a` linearly) |
| `roff` | 1e9 | Ω | A | open contact |
| `bounce` | 0 | s | A | contact bounce window (reed default 0.2e-3, power relay realistic 1e-3) |
| `diode` | 0 | 0/1 | Q | built-in coil suppression diode (cathode at coil+): makes the coil polarised |
| `polar` | 0 | 0/1 | A | polarised (magnet-biased) coil: only current coil+ → coil− operates |
| `imax` | 10 | A | Q | contact current rating (W_RATING) |
| `vmax` | 250 | V | A | contact voltage rating (W_RATING) |
| `state` | 0 | 0/1 | A | initial armature position (0 released) |

Reed defaults: `rcoil` 500, `vcoil` 5, `t_op` 0.5e-3, `t_rel` 0.1e-3, `ron` 0.15, `imax` 0.5, `lcoil` 5e-3.

**Physics (behavioural, coil exact).** The coil is `rcoil` in series with `L(a) = lcoil + (lcoil_closed − lcoil)·a` between coil+ and coil− (exact R + L, the L change is a param update at the armature breakpoints). Pick and drop are judged on coil **current**: `ipick = vpick/rcoil`, `idrop = vdrop/rcoil`, using |i| (or signed i when `polar` or `diode`). The armature target is 1 while |i| ≥ ipick, 0 while |i| ≤ idrop, unchanged in between (hysteresis).

Timing. `t_op` and `t_rel` are the datasheet definitions (Omron, Panasonic and TE relay terminology): the operate time runs from rated voltage applied to the coil until the last output circuit has switched, the release time from coil power removed (no suppression part across the coil) until the last output circuit has switched, both without bounce. At rated voltage the coil current reaches ipick after `t_rise = (lcoil/rcoil) · ln(vcoil/(vcoil − vpick))` (datasheet `rcoil`, open-armature `lcoil`, 0.99 ms for the defaults). The armature then travels for `t_up = t_op − t_rise`, at least 0.1 · t_op (a coil with a longer L/R rise than 0.9 · t_op closes later than `t_op`). A disconnected coil loses its current at once, so the armature falls for `t_dn = t_rel`. With the contacts of 0.3 a coil step at rated voltage gives, after the step: NC opens at t_rise + 0.4 · t_up, NO closes at t_op (plus bounce). Coil power removed gives, after the drop: NO opens at 0.05 · t_rel, NC recloses at t_rel. A form A relay (spst_no, dpst_no, reed) opens its NO contact at t_rel and a form B relay (spst_nc) opens its NC contact at t_op. A coil pulse shorter than the travel time reverses the armature mid-way (no NO closure). All poles move together.

Everything else comes from the circuit. A lower drive voltage or a hot coil (`tc_coil`) makes the current rise to ipick later, so the contact closes later than `t_op`, and a higher drive closes it earlier, as real relays do. A source that steps the coil to 0 V keeps the coil shorted, so the current first decays through L/R to idrop before the `t_rel` travel starts. The suppression diode is a standard diode (is 1e-12, n 1.8) in parallel with the coil. Release with a diode is slower for the same reason: the current decays through L/R, and this emerges from the circuit, not from a param.

Readouts: `state` (0/1), `a`, `i_coil`. Clickable: no (drive the coil). W_RATING when contact current > imax or coil voltage > 1.5 · vcoil.

Quick fields (datasheet "Coil data" and "Contact data"): nominal voltage → `vcoil`; coil resistance → `rcoil` (or nominal power P → `rcoil = vcoil²/P`); must-operate voltage → `vpick`; must-release voltage → `vdrop`; operate / release time (maximum or typical, at rated voltage, without diode) → `t_op` / `t_rel`; contact resistance → `ron`; rated load current → `imax`; contact form (1A / 1B / 1C / 2A / 2C) → variant.

## A2. `relay_latch` — bistable latching relay

| variant | pins (in order) |
|---|---|
| `single_coil` (default, SPDT) | coil+, coil−, com, no, nc |
| `single_coil_2p` (DPDT) | coil+, coil−, com1, no1, nc1, com2, no2, nc2 |
| `dual_coil` (SPDT) | set+, set−, reset+, reset−, com, no, nc |
| `dual_coil_2p` (DPDT) | set+, set−, reset+, reset−, com1, no1, nc1, com2, no2, nc2 |

"Set" = com–no closed (a = 1). "Reset" = com–nc closed (a = 0).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `vcoil` | 5 | V | B | nominal set / reset voltage |
| `rcoil` | 125 | Ω | B | resistance of each coil |
| `t_op` | 3e-3 | s | B | datasheet set / reset time: from rated voltage applied to the set (reset) coil until NO (NC) has closed, bounce not included |
| `pulse_min` | 10e-3 | s | B | datasheet minimum pulse width (W_LATCH_MARGIN) |
| `state` | 0 | 0/1 | B | initial state (0 reset) |
| `vpick` | 0.75 · vcoil | V | Q | must set / must reset voltage |
| `ron` | 0.05 | Ω | Q | contact resistance |
| `lcoil` | 0.03 | H | A | coil inductance |
| `roff` | 1e9 | Ω | A | |
| `bounce` | 0 | s | A | |
| `imax` | 2 | A | Q | contact rating |

**Physics (behavioural, coils exact R + L).** `ipick = vpick/rcoil`. Single coil: current coil+ → coil− ≥ ipick drives `a` toward 1 (set), current ≤ −ipick drives toward 0 (reset); |i| < ipick: no drive. Dual coil: set current (set+ → set−) ≥ ipick drives toward 1, reset current ≥ ipick toward 0; currents of the wrong polarity do nothing (polarised magnet). While driven `a` travels over the full range in `t_op − t_rise` (at least 0.1 · t_op), with `t_rise = (lcoil/rcoil) · ln(vcoil/(vcoil − vpick))` the current rise to ipick at rated voltage, so a set pulse at rated voltage closes NO and a reset pulse closes NC `t_op` after the coil step (the datasheet set and reset time). **When the drive stops** with `a` mid-travel, the permanent magnet finishes the move to the nearer end: `a ≥ 0.5` continues to 1, `a < 0.5` falls back to 0 (so a too-short pulse does not switch, a just-long-enough one does). With no coil current the state is held indefinitely. If a pulse switched the relay but lasted less than `pulse_min`: `W_LATCH_MARGIN` "K2 set on a 4.1 ms pulse. Datasheet minimum is 10 ms". Both coils driven at once: no movement and `W_LATCH_BOTH`. Contacts per 0.3 (set: NC opens at a = 0.4, NO closes at a = 1, reset: NO opens at a = 0.95, NC closes at a = 0).

Readouts: `state`, `a`. Clickable: yes (manual toggle, like the test lever on real latching relays).

Quick fields: set / reset voltage → `vcoil`; coil resistance → `rcoil`; set time → `t_op`; minimum pulse width → `pulse_min`; contact resistance → `ron`; coil type (single / dual) and contact form → variant.

## A3. `ssr` — solid-state relay

Pins (all variants): in+, in−, out1, out2.

| variant | output | physics |
|---|---|---|
| `dc` (default) | MOSFET, out1 = drain (+), out2 = source (−) | on: `ron`; off: `roff`; reverse: body diode (is 1e-12, n 1.3) out2 → out1 |
| `ac` | triac (out1 = MT2, out2 = MT1), zero-cross | turns on only when the input is on **and** \|v_out\| < `vzc`; once on, conducts (on-state drop `vtm` + `ron`, both polarities) until \|i\| < `ih` **and** the input is off; from 0.9.0 it turns off at the current zero whatever the step (checked at 20 µs, 100 µs and 300 µs on a 26 Ω load) |
| `photomos` | two series MOSFETs (AC/DC, AQY21x-class) | on: `ron` both polarities; off: `roff` |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `if_on` | 5e-3 | A | B | input current that turns the output on (datasheet "LED operate current", max) |
| `ron` | 0.1 | Ω | B | on resistance (ac: dynamic resistance above vtm) |
| `vf` | 1.2 | V | Q | input LED forward voltage at 10 mA |
| `if_off` | 0.4 · if_on | A | A | input current below which the output turns off |
| `t_on` | 1e-4 | s | Q | turn-on delay (dc / photomos; ac waits for zero cross) |
| `t_off` | 1e-4 | s | Q | turn-off delay |
| `vtm` | 1.0 | V | Q | ac on-state voltage (at low current) |
| `ih` | 50e-3 | A | A | ac holding current |
| `vzc` | 15 | V | A | ac zero-cross window |
| `roff` | 1e7 | Ω | A | off-state leakage (ac default 1e6: snubber leakage) |
| `imax` | 2 | A | Q | load current rating |

Input: an LED diode (n 2, `is` fitted so that V(10 mA) = vf) between in+ and in−. On / off by input current with hysteresis `if_on` / `if_off`, delays `t_on` / `t_off`. Readouts: `state`.

Quick fields: input trigger current, input forward voltage, load voltage, load current, on-resistance or on-state voltage drop, turn-on / turn-off time, zero-cross yes/no → variant.

## A4. `sw` — mechanical switches (refines the DEVICES.md seed)

| variant | pins (in order) | behaviour |
|---|---|---|
| `spst` (default) | com, a | latching toggle |
| `spdt` | com, a, b | state 0: com–a, 1: com–b |
| `toggle`, `slide` | com, a, b | as spdt (toggle lever / slide symbol) |
| `dpst` | com1, a1, com2, a2 | both poles together |
| `dpdt` | com1, a1, b1, com2, a2, b2 | both poles together |
| `push_no` | com, a | momentary: closed while pressed |
| `push_nc` | com, a | momentary: open while pressed |
| `tact4` | a1, a2, b1, b2 | tactile 6×6 / 12×12: a1–a2 always joined, b1–b2 always joined; pressed joins a to b |
| `micro` | com, nc, no | momentary SPDT (micro / limit switch): released com–nc, pressed com–no |
| `reed` | com, a | normally open, closed while "magnet present" (click toggles; `b_field` param optional) |
| `dip1`, `dip2`, `dip3`, `dip4`, `dip5`, `dip6`, `dip8`, `dip10` | com1, a1, com2, a2, … | n independent SPST; `state` is a bit mask (bit k = switch k+1 on) |
| `rotary` | com, p1 … p8 | single pole, `positions` (2–8) used; state 0…positions−1 joins com–p(state+1); break-before-make |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `state` | 0 | – | B | position / bit mask |
| `ron` | 0.02 | Ω | B | contact resistance |
| `roff` | 1e9 | Ω | A | |
| `bounce` | 0 | s | Q | bounce window on closing (tactile realistic 2e-3) |
| `positions` | 8 | – | B (rotary) | number of rotary positions |
| `b_close` | 1e-3 | T | A (reed) | field that closes a reed switch when `b_field` ≥ it (release at 0.6 ×) |
| `b_field` | 0 | T | A (reed) | applied field (live) |
| `imax` | 0.05 / 3 | A | Q | rating: tact/push/dip 0.05, others 3 (W_RATING) |
| `t_break` | 1e-3 | s | A | break-before-make gap for spdt / rotary transitions |

Physics: contacts per 0.3. Clickable: toggles, cycles (rotary), holds while pressed (push_*, tact4, micro); a DIP click toggles the switch under the pointer. Readouts: `state`.

Quick fields: contact rating (V, A), contact resistance, bounce time, positions, form (SPST / SPDT / DPDT, NO / NC, momentary / latching) → variant.

## A5. `encoder` — mechanical quadrature rotary encoder (EC11-class)

| variant | pins |
|---|---|
| `3pin` (default) | A, C, B |
| `5pin` | A, C, B, S1, S2 (push switch, NO) |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `ppr` | 20 | – | B | pulses per revolution per channel |
| `pos` | 0 | detents | B | shaft position (live) |
| `detents` | 20 | – | Q | detents per revolution |
| `rpm` | 0 | rpm | A | if ≠ 0 the shaft turns continuously (demo / test stimulus); sign = direction |
| `ron` | 2 | Ω | A | contact resistance |
| `roff` | 1e9 | Ω | A | |
| `bounce` | 0 | s | A | |
| `push` | 0 | 0/1 | A | push switch state (5pin) |

Physics: shaft angle θ (rad). Phase φ = frac(θ · ppr / 2π). A–C closed while φ ∈ [0.25, 0.75), B–C closed while frac(φ + 0.25) ∈ [0.25, 0.75); at a detent (φ = 0) both are open. One click or scroll step moves `pos` by ±1 detent and turns θ smoothly over 20 ms, so the A/B edges appear in the right order and time. S1–S2 is a push_no contact. Clickable: yes (left = CW, right = CCW, middle press = push). Readouts: `pos`, `angle`.

Quick fields: pulses per revolution, detents, switch yes/no → variant, contact rating.

## A6. `amux` — analog switches and multiplexers (refines the DEVICES.md seed)

| variant | pins (in order) | function |
|---|---|---|
| `1x8` (default, 4051) | Y0…Y7, Z, S0, S1, S2, EN, VDD, VSS, VEE | Z ↔ Y(S2 S1 S0) |
| `1x4` | Y0…Y3, Z, S0, S1, EN, VDD, VSS | Z ↔ Y(S1 S0) |
| `1x16` (4067) | Y0…Y15, Z, S0…S3, EN, VDD, VSS | Z ↔ Y(S3…S0) |
| `2x4` (4052) | X0…X3, Y0…Y3, X, Y, S0, S1, EN, VDD, VSS, VEE | X ↔ X(S1 S0) and Y ↔ Y(S1 S0) |
| `3x2` (4053) | X0, X1, Y0, Y1, Z0, Z1, X, Y, Z, S0, S1, S2, EN, VDD, VSS, VEE | X ↔ X(S0), Y ↔ Y(S1), Z ↔ Z(S2) |
| `spst_quad` (4066) | Y0, Z0, C0, Y1, Z1, C1, Y2, Z2, C2, Y3, Z3, C3, VDD, VSS | Yk ↔ Zk while Ck high |
| `spst` (TS5A3166-class) | NO, COM, IN, VDD, GND | COM ↔ NO while IN high (`nc` = 1 inverts) |
| `spdt` (TS5A3159-class) | NO, NC, COM, IN, VDD, GND | IN low: COM ↔ NC, high: COM ↔ NO |
| `dual_spdt` | NO1, NC1, COM1, IN1, NO2, NC2, COM2, IN2, VDD, GND | two independent SPDT |

EN is **active low** (`en_high` = 1 makes it active high); EN inactive opens every channel. VSS is the logic ground; **VEE** is the most negative analog rail (4051/4052/4053; tie to VSS for single supply). Variants without VEE use VSS as the analog rail.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `ron` | 100 | Ω | B | on resistance at the supply where it was specified |
| `family` | `hc` | – | B | logic thresholds (§0.5); `cd4000` for CD405x/4066 |
| `roff` | 1e9 | Ω | A | off resistance (leakage) |
| `ron_vdd` | 5 | V | Q | supply at which `ron` is specified; ron scales by (ron_vdd / (VDD − VEE))^0.8 |
| `ron_flat` | 0.3 | – | A | on-resistance rise at the rails: ron(v) = ron · (1 + ron_flat · (2(v − vmid)/(VDD − VEE))²) |
| `tsw` | 1e-7 | s | Q | switching time (ton/toff) |
| `t_bbm` | 1e-8 | s | A | break-before-make gap |
| `cs` | 5e-12 | F | A | channel capacitance (each Y/X/NO/NC pin to VSS) |
| `cd` | 25e-12 | F | A | common pin capacitance |
| `qinj` | 2e-12 | C | A | charge injected into the common pin at each switch event |
| `icc` | 1e-6 | A | A | supply current |
| `en_high` | 0 | 0/1 | A | EN polarity |
| `nc` | 0 | 0/1 | A | spst: normally closed |

Physics (behavioural): select and enable pins pass through `din` (§0.3, thresholds relative to VSS with the VDD supply); the decoded channel(s) are joined to the common pin by `contact(ron(v), roff)` with the transition per `tsw` and `t_bbm`. Signals outside [VEE, VDD] are clamped by ESD diodes. Supply current `icc` VDD → VSS. Readouts: `ch` (selected channel per section).

Quick fields: Ron (and the supply it is given at), supply range, ton/toff, charge injection, channel capacitance, logic family (CD4000 / HC / LV).

## A7. `opto` — optocouplers and opto-interrupters (refines the DEVICES.md seed)

| variant | pins (in order) |
|---|---|
| `transistor` (default, PC817 / EL357) | anode, cathode, collector, emitter |
| `transistor_b` (4N25 / 4N35, base brought out) | anode, cathode, collector, emitter, base |
| `darlington` (4N32 / TLP627) | anode, cathode, collector, emitter |
| `triac` (MOC3021 random phase) | anode, cathode, mt1, mt2 |
| `triac_zc` (MOC3041 zero cross) | anode, cathode, mt1, mt2 |
| `logic` (6N137 / HCPL-2601, open-collector, active low) | anode, cathode, vcc, out, gnd, en |
| `slot` (photo-interrupter, ITR9608) | anode, cathode, collector, emitter |
| `reflective` (TCRT5000 / ITR20001) | anode, cathode, collector, emitter |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `ctr` | 1.0 | A/A | B | current transfer ratio at `if_test` (100 %); darlington 5, slot 0.2, reflective 0.05 |
| `vf` | 1.2 | V | B | LED forward voltage at `if_test` |
| `if_test` | 10e-3 | A | Q | current at which ctr and vf are specified |
| `bf` | 300 | – | A | output transistor current gain (photocurrent = ctr · if / bf into its base) |
| `tr` | 4e-6 | s | Q | output rise/fall time (photocurrent low-pass τ = tr / 2.2); darlington 60e-6 |
| `iceo` | 1e-8 | A | A | dark current |
| `bvceo` | 70 | V | A | W_RATING |
| `ctr_exp` | 0 | – | A | CTR nonlinearity: ctr(if) = ctr · (if / if_test)^ctr_exp |
| `blocked` | 0 | 0/1 | B (slot) | slot interrupted (clickable) |
| `reflect` | 1 | 0…1 | B (reflective) | reflectance of the target (live slider) |
| `ift` | 10e-3 | A | B (triac) | LED trigger current |
| `ih` | 1e-4 | A | A (triac) | holding current |
| `vtm` | 1.8 | V | A (triac) | on-state voltage (at 100 mA) |
| `vinh` | 20 | V | A (triac_zc) | zero-cross inhibit voltage |
| `if_th` | 5e-3 | A | B (logic) | LED threshold for the logic output |
| `tp` | 50e-9 | s | A (logic) | propagation delay |

**Physics.** Input: LED diode (n 2, `is` fitted to vf @ if_test) anode → cathode, plus junction capacitance 30 pF. The LED current is low-pass filtered (τ = tr/2.2) into `if_f`.
- *transistor / transistor_b / slot / reflective*: the output is an NPN (Gummel-Poon subset, `is` 1e-14, `bf`, `br` 1, cjc 5 pF) whose base receives photocurrent `i_ph = ctr(if_f) · if_f / bf · k` with k = 1 (transistor), `(1 − blocked)` (slot), `reflect` (reflective), plus `iceo / bf`. Without a base pin the base is internal (open). Saturation, Vce(sat) ≈ 0.1–0.2 V and the speed-up from a base resistor (transistor_b) emerge from the BJT model.
- *darlington*: two NPNs in Darlington; photocurrent into the first base, `ctr` measured at the output.
- *triac / triac_zc*: output triac between mt1 and mt2 (§B thyristor model `triac` with igt replaced by the LED condition): fires when if_f ≥ ift (zc: only while |v(mt2) − v(mt1)| < vinh), stays on until |i| < ih; on-state = antiparallel diodes with drop `vtm` at 100 mA.
- *logic*: an open-collector output (NPN to gnd, `vce_sat` 0.4 V) on while if_f ≥ if_th **and** en is high (or open: 10 kΩ internal pull-up to vcc), after `tp`. vcc → gnd draws 7 mA.

Readouts: `if`, `ic` (or `state`). Clickable: slot (blocks / unblocks).

Quick fields: CTR (min / typ at IF and VCE), IF test current, VF at IF, VCE(sat), tr/tf, isolation voltage (info), BVCEO; triac: IFT, IH, VTM, zero cross yes/no.

## A8. `fuse` — fuses and breakers (refines the DEVICES.md entry)

Pins: a, b (two-pin, stretchable). Variants: none (legacy: instantaneous above `itrip`), `veryfast` (FF), `fast` (F), `slow` (T, time-lag), `breaker`, `thermal` (thermal cut-off, one-shot on temperature), `thermostat` (bimetal thermostat KSD301-class: opens at `t_open`, recloses at `t_close`).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `irated` | 1 | A | B | rated current In |
| `r` | 0.1 / irated^1.3 | Ω | Q | cold resistance (legacy default 0.01) |
| `itrip` | very fast 1.6, fast 1.9, slow 1.9, breaker 1.3 × irated | A | A | minimum fusing current: never blows below it (legacy key, legacy default 1) |
| `i2t` | very fast 0.15, fast 0.7, slow 6.5, breaker 20 × irated² | A²s | Q | melting I²t (adiabatic; the datasheet's nominal melting I²t at 10 In) |
| `k_body`, `tau_body` | slow 0.3, 200 s; others 0 | –, s | A | time-lag body node: share of the thermal resistance in the body, its time constant (0 = one node) |
| `vrated` | 250 | V rms | Q | voltage rating, AC rms (W_RATING when the peak across the open fuse exceeds vrated · √2) |
| `ibreak` | none | A | Q | breaking capacity (W_RATING when the current at the blow exceeds it) |
| `t_arc` | 0 (1 µs) | s | A | arcing time: the conductance falls over it after melting; readout `i2t_arc` (clearing I²t = melting + arcing) |
| `r_hot` | 4 | × | A | resistance ratio at the melting point |
| `roff` | 1e9 | Ω | A | blown |
| `imag` | 10 · irated | A | Q (breaker) | magnetic (instant) trip current |
| `t_open` | 98 | °C | B (thermal) | thermal cut-off temperature (uses `T` of a linked part or `t_amb`) |
| `t_close` | t_open − 15 | °C | B (thermostat) | reclosing temperature (normally-closed type; `no` = 1 inverts) |
| `link` | – | part id | A (thermal) | part whose temperature the thermal cut-off senses (e.g. a transformer or resistor with a thermal node) |
| `blown` | 0 | 0/1 | A | starts blown |
| `replaced` | 0 | count | A | Replace fuse / Reset breaker counts it up: a blown fuse closes again, cold |

**Physics (behavioural).** Element heating W (A²s): `dW/dt = i² − W/τ` with `τ = i2t / itrip²`; the fuse blows when W ≥ i2t, i.e. never below `itrip` in steady state, after t ≈ i2t / i² for large overloads (adiabatic). A time-lag fuse (`k_body` > 0) has a second node, its body: element `C1 dθ1/dt = i² − (θ1 − θ2)/(1 − k)`, body `C2 dθ2/dt = (θ1 − θ2)/(1 − k) − θ2/k`, `C1 = τ`, `C2 = tau_body / k`, W = C1 θ1, both integrated exactly between accepted points; the body is what holds a T fuse for minutes just above `itrip` while large overloads still melt it at its I²t. Resistance rises with heating: `r(W) = r · (1 + (r_hot − 1) · W / i2t)`. Blowing switches to `roff` over 1 µs (or `t_arc`) and issues `W_FUSE_BLOWN`. `breaker`: the same thermal element plus instant trip at |i| ≥ imag; resettable. Legacy (no variant): opens when |i| > itrip, as in DEVICES.md. **At the operating point** no fuse or breaker opens on its current: the point is the state at t = 0, so a fuse over its fusing current (or a breaker over `imag`) is shown closed and cold with a W_RATING warning and opens in the transient (an I²t fuse after its melting time), while a fuse that holds sits at its steady-state heating W = τ·i². The ngspice export writes a fuse as its cold resistor (`roff` when `blown` or a thermal cut-off is open) and never blows it, so it agrees with an overloaded fuse at the point (0.7.1). Readouts: `w` (fraction of i2t), `blown`.

**Datasheet check (0.7.0, tests/ext_fuse_datasheet.rs).** Defaults per family against the published opening-time limits: very fast vs Schurter SA 5x20 FF (1.2 In ≥ 60 min, 2 In 10 ms–2 s, 2.75 In 4–50 ms, 4 In 2–15 ms, 10 In ≤ 2 ms), fast vs IEC 60127-2 sheet 2 / Littelfuse 0217 (1.5 In ≥ 1 h, 2.1 In ≤ 30 min, 2.75 In 50 ms–2 s, 4 In 10–300 ms, 10 In ≤ 20 ms), slow vs IEC 60127-2 sheet 3 / Littelfuse 0218 (1.5 In ≥ 1 h, 2.1 In ≤ 120 s, 2.75 In 0.6–10 s, 4 In 0.15–3 s, 10 In 20–300 ms), breaker vs IEC 60898-1 (1.13 In ≥ 1 h, 1.45 In < 1 h, 2.55 In 1–60 s); and with the datasheet's melting I²t entered, the 0217 1 A and 0218 1 A average curves within a factor 1.6 and 2.5 from 2.1 In up. A UL 248-14 fuse (opens at 135 % within 1 h): set `itrip` ≈ 1.25 · irated. Before 0.7.0 every family used itrip = 1.5 In (a 1 A fast fuse blew at 1.6–1.85 A in under a second; the 0217 curve holds that for over 10⁴ s) and slow fuses i2t = 20 In² with one node (a 1 A slow fuse blew at 2.1 A after 6 s; the 0218 curve says 124 s).

**On the schematic.** A blown fuse, tripped breaker or tripped PPTC draws open: the element broken, a short flash when it goes, BLOWN / TRIPPED / OPEN over it (a dashed mark with the time when only a Simulate run saw it blow). Click a blown fuse or tripped breaker, its menu item, or the Inspector's Replace fuse / Reset breaker to put it back (`replaced` + 1, one undo step). One-time fuses stay open until replaced, breakers until reset; thermostats and PPTCs close again on their own.

Quick fields (fuse datasheet "Electrical characteristics"): rated current, rated voltage, cold resistance (or voltage drop at In), nominal melting I²t, speed (FF / F / T) → variant, breaking capacity → `ibreak`.

## A9. `pptc` — resettable PTC fuse (polyfuse)

Pins: a, b (two-pin, stretchable). Variants: none.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `ihold` | 0.5 | A | B | hold current at 25 °C |
| `itrip` | 1.0 | A | B | trip current at 25 °C |
| `r_min` | 0.15 | Ω | Q | initial resistance (min) |
| `rmax` | 1.8 · r_min (at most r1max) | Ω | Q | initial resistance (max) |
| `r1max` | 0.6 | Ω | Q | resistance 1 h after a trip (max) |
| `t_trip` | 0.1 | s | Q | time to trip at `i_ttrip` |
| `i_ttrip` | 8 · itrip | A | Q | current for `t_trip` |
| `vmax` | 15 | V | Q | W_RATING |
| `t_sw` | 125 | °C | A | switching temperature of the polymer |
| `r_rise` | 2.2 | × | A | resistance rise from 25 °C to just below t_sw |
| `pd` | – | W | Q | tripped power dissipation (typ); sets r_rise |
| `t_amb` | 25 | °C | A | |

**Physics (behavioural, thermal).** Thermal node per 0.3. Resistance: `log R(T) = log r_ref + s · (T − 25) + 5 · log(10) · σ((T − t_sw)/3 K)` (a gentle rise, `s = ln(r_rise) / (t_sw − 31)`, then a five-decade jump over ~10 K, σ = logistic), with `r_ref = (r_min + rmax)/2` until the first trip and `(rmax + r1max)/2` after it (a tripped polyfuse does not recover its initial resistance within a simulation; before 0.7.0 r_ref was `(r_min + r1max)/2` from the start, above the datasheet's initial Rmax). Derived thermal constants, from the 25 °C datasheet values (so the part derates with `t_amb`; before 0.7.0 they were taken at the part's own `t_amb`, which cancelled the derating): `rth = (t_sw − 31) / (((ihold + itrip)/2)² · r_ref · r_rise)`, `cth` such that heating from 25 °C to the switch at `i_ttrip` takes `t_trip` with the losses through `rth` included (`t_trip = cth ∫ dT / (i_ttrip² R(T) − (T − 25)/rth)`; before 0.7.0 the adiabatic value made it trip later); with `pd` given, `r_rise = pd (t_sw − 31) / ((t_sw − 25) ih² r_ref)`. Tripping, the low tripped current (P = (T − t_amb)/rth ≈ 0.5–1 W) and reset after the fault is removed all follow from the thermal loop; the device resets slowly as it cools. Readouts: `T`, `r`, `tripped` (R > 100 · r_ref).

**Datasheet check (Bourns MF-R050, tests/ext_fuse_datasheet.rs).** Initial R within Rmin–Rmax, holds Ihold and trips at Itrip at −40, 23, 60 and 85 °C (the derating table), time to trip on the typical curve (2.15 s at 2.5 A entered as `t_trip`; 1.93 and 3.61 A within a factor 1.4) and under the 4.0 s maximum, tripped dissipation at 30 V within 25 % of the 0.75 W typical, R after a trip and 10 min of cooling under R1max. Above the calibration current `i_ttrip` the heating power is scaled by f(x) = (1 + x^8)^(0.85/8) with x = |I| / `i_ttrip` (a hot zone forms and only part of the polymer heats), so the time to trip falls as about I^-2.7 like the datasheet curve instead of I^-2: the MF-R050 times to trip agree within 25 % from 1.9 A to 6.8 A (0.14 s typical at 6.75 A). Hold current, trip current and `t_trip` at `i_ttrip` are unchanged. Enter `t_trip` / `i_ttrip` at the fault current that matters.

Quick fields: Ihold, Itrip, Vmax, Imax (info), Rmin, Rmax, R1max, time to trip (s at A), Pd typ (info).
## A10. `ntc` — NTC thermistor

Pins: a, b (two-pin). Variants: `sensor` (default), `icl` (power NTC inrush-current limiter).

| param | default (sensor / icl) | unit | tier | meaning |
|---|---|---|---|---|
| `r25` | 10000 / 5 | Ω | B | resistance at `t_ref` |
| `beta` | 3950 / 2800 | K | B | B-constant (B25/50 or B25/85) |
| `t_amb` | 25 | °C | B | ambient temperature (live slider) |
| `dissipation` | 2e-3 / 0.012 | W/K | Q | dissipation constant δ (rth = 1/δ) |
| `tau` | 10 / 60 | s | Q | thermal time constant (cth = tau · δ) |
| `t_ref` | 25 | °C | A | |
| `sh_a`, `sh_b`, `sh_c` | 0 | – | A | Steinhart–Hart coefficients; used instead of beta when sh_b ≠ 0: 1/T = a + b·ln R + c·ln³R |
| `pmax` | 0.2 / 2.5 | W | A | W_RATING when the heat the part holds, delta (T - t_amb), exceeds it (steady dissipation rating: a short surge is not power, it is energy the thermal mass takes) |

Physics: `R(T) = r25 · exp(beta · (1/T − 1/T_ref))` (kelvin), thermal node per 0.3 with self-heating `P = v²/R`. Inrush limiting (icl) emerges: cold R limits the first surge, self-heating lowers R. Readouts: `T`, `r`.

Quick fields: R25, B-value (and its temperature pair), tolerance (info), dissipation constant, thermal time constant, max power.

## A11. `ptc` — PTC thermistor (ceramic switching and silicon linear)

Pins: a, b (two-pin). Variants: `switching` (default, ceramic BaTiO3 / PTC heater / overcurrent PTC), `linear` (silicon KTY81/82, KTY83).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `r25` | 100 (switching) / 1000 (linear) | Ω | B | resistance at 25 °C |
| `t_amb` | 25 | °C | B | |
| `t_c` | 80 | °C | B (switching) | reference (Curie / switching) temperature where R = 2 · r_min |
| `slope` | 0.15 | 1/K | Q (switching) | logarithmic slope above t_c: R rises by e per 1/slope K |
| `r_max_ratio` | 1e4 | × | A (switching) | ceiling R / r25 |
| `alpha` | 7.88e-3 | 1/K | Q (linear) | KTY: R = r25 · (1 + α ΔT + β ΔT²), ΔT = T − 25 °C |
| `beta2` | 1.937e-5 | 1/K² | Q (linear) | |
| `dissipation` | 5e-3 | W/K | Q | |
| `tau` | 20 | s | Q | |

Physics: switching: `R(T) = r25 · exp(−0.01·(T − 25))` below t_c (slight NTC region, r_min ≈ r25 at t_c), `R = 2·r_min·exp(slope·(T − t_c))` above, capped at r_max_ratio · r25; thermal node with self-heating (so a series PTC limits current, a PTC heater self-regulates). Linear: polynomial above, thermal node. Readouts: `T`, `r`.

## A12. `rtd` — platinum / nickel RTD

Pins: a, b (two-pin; 3/4-wire sensing is drawn with extra wires to the same pins). Variants: `pt100` (default), `pt1000`, `ni1000`.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `r0` | 100 / 1000 / 1000 | Ω | B | resistance at 0 °C |
| `t_amb` | 25 | °C | B | measured temperature (live) |
| `cvd_a` | 3.9083e-3 | 1/K | A | Callendar–Van Dusen A (Ni1000: 5.485e-3) |
| `cvd_b` | −5.775e-7 | 1/K² | A | (Ni1000: 6.65e-6) |
| `cvd_c` | −4.183e-12 | 1/K⁴ | A | below 0 °C only (Ni1000: 0) |
| `dissipation` | 2e-3 | W/K | A | self-heating |
| `tau` | 3 | s | A | |

Physics: `R = r0 · (1 + A·T + B·T² + C·(T − 100)·T³)` (C term below 0 °C), thermal node. Readouts: `T`, `r`.

## A13. `tcouple` — thermocouple

Pins: +, − (two-pin, vertical). Variants: `K` (default), `J`, `T`, `E`, `N`.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `t_hot` | 100 | °C | B | measuring-junction temperature (live) |
| `t_cold` | 25 | °C | B | reference (cold) junction temperature |
| `r` | 10 | Ω | A | loop resistance |

Physics: voltage source `E(t_hot) − E(t_cold)` (NIST ITS-90 reference polynomials for the type, mV → V) in series with `r`. Type K ≈ 41 µV/K near room temperature.

## A14. `xtal` — quartz crystal (Butterworth–Van Dyke)

| variant | pins (in order) |
|---|---|
| `2pin` (default, HC-49 / 2-pad SMD / 32.768 kHz tuning fork) | x1, x2 |
| `4pin` (3225 / 2520 / 2016 SMD, pads 1/3 crystal, 2/4 case) | x1, x2, case1, case2 |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `freq` | 16e6 | Hz | B | nominal frequency (at load capacitance `cl`) |
| `cl` | 18e-12 | F | B | load capacitance the frequency is specified at |
| `esr` | 40 | Ω | B | equivalent series resistance (motional R1) |
| `c0` | 3e-12 | F | Q | shunt capacitance |
| `cm` | 7e-15 | F | Q | motional capacitance C1 (32.768 kHz preset: 2.5e-15, esr 50e3, c0 1.2e-12, cl 12.5e-12) |
| `ppm` | 0 | ppm | A | frequency offset (tolerance / stability) |
| `drive_max` | 100e-6 | W | A | maximum drive level (W_RATING) |
| `i0` | 0 | A | A | initial motional current (start-up kick for the live view; 0 = noise start) |
| `ccase` | 0.5e-12 | F | A | each crystal pin to case (4pin) |

**Physics (exact).** BVD network between x1 and x2: `c0` in parallel with series `Lm, cm, esr`. `fs = freq·(1 + ppm·1e-6) / (1 + cm / (2·(c0 + cl)))` (so the crystal oscillates at `freq` when loaded with `cl`), `Lm = 1 / ((2π fs)² · cm)`. 4pin adds `ccase` from x1 and x2 to the case pins. Q = 1/(2π fs cm esr) is typically 10⁴–10⁵, so start-up takes thousands of cycles: the engine starts the motional branch with a half-sine EMF over the first half period that gives it the current `i0` (0, the default: 1 µA, a stand-in for noise), so a crystal oscillator starts in milliseconds as a real one does and the engine caps the step at 1/(40 fs) and integrates `Lm` and `cm` with the trapezoidal rule tuned to fs (see Time step and frequency accuracy). Readouts: `f_osc` (measured from zero crossings of the motional current), `p_drive`.

Quick fields: nominal frequency, load capacitance CL, ESR (max), shunt capacitance C0, motional capacitance C1 (if given), frequency tolerance and stability (ppm), drive level.

**Time step and frequency accuracy.** The part limits its own time step to `1/(40 fs)`: 1.5625 ns at 16 MHz, 6.25 ns at 4 MHz, 763 ns at 32.768 kHz. The motional branch is a very high-Q resonator (`Q = 1/(2π fs cm esr)`, 23 700 for the 16 MHz Pierce oscillator), and the plain trapezoidal rule turns an LC by `2·atan(ω h/2)` per step instead of `ω h`, `(ω h)²/12` slow: -204.4 ppm at a 500 ps step for the 16 MHz Pierce oscillator. So `Lm` and `cm` use the rule tuned to fs: `2/h` becomes `ω / tan(ω h/2)`, `ω = 2π fs`, and the series resonance turns by exactly `ω h` per step. The 16 MHz Pierce oscillator then reads -2.4 ppm from its analytic loaded resonance 15 999 924.44 Hz at a 500 ps request, -4.3 ppm at 200 ps and +14.2 ppm at the 1.5625 ns bound (-7.2, -9.1 and +9.4 ppm against ngspice-47), in 65 011 points and 0.2 s for the 500 ps run. Gear-2 and backward Euler steps use the plain rule. The frequency also follows the load capacitance the circuit draws: `cl` sets the frequency at which the part is specified, and the drawn C1 and C2 plus the board stray capacitance form the load the crystal sees. C1 = C2 = 33 pF against a part with `cl` 16 pF gives CL = 16.5 pF and a loaded resonance 4.7 ppm below the 16 MHz nominal, so match the drawn CL to the datasheet value; the Crystal load capacitors calculator works out the two capacitors for a part's `cl`.

## A15. `resonator` — ceramic resonator

| variant | pins (in order) |
|---|---|
| `2pin` | a, b |
| `3pin` (default, built-in load caps, CSTCE / CSTLS-G) | in, gnd, out |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `freq` | 8e6 | Hz | B | oscillation frequency |
| `rm` | 10 | Ω | Q | motional resistance |
| `c0` | 20e-12 | F | Q | shunt capacitance |
| `cm` | 2e-12 | F | A | motional capacitance |
| `cl_int` | 15e-12 | F | B (3pin) | each built-in load capacitor (in–gnd, out–gnd) |
| `tol` | 0.5 | % | A | information only (inspector, BOM); the simulation uses `freq` |

Physics (exact): BVD as `xtal` between a / in and b / out (`Lm` from `freq` with the internal or external load), 3pin adds `cl_int` from in and out to gnd. Q ≈ 1000 so start-up is fast.

## A16. `xo` — oscillator module (XO / TCXO / VCXO / MEMS)

IC box. Pins: `xo`, `tcxo`, `mems`: EN, GND, OUT, VDD (package order 1–4); `vcxo`: VC, GND, OUT, VDD.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `freq` | 25e6 | Hz | B | output frequency |
| `vdd_min` | 1.6 | V | Q | minimum supply |
| `idd` | 5e-3 | A | Q | supply current (at freq; scales with freq) |
| `ppm` | 0 | ppm | A | offset |
| `duty` | 0.5 | – | A | |
| `tr` | 2e-9 | s | Q | output edge time (xo / mems) |
| `rout` | 30 | Ω | A | output resistance |
| `startup` | 2e-3 | s | Q | start-up time after VDD / EN |
| `en_mode` | 1 | – | A | 1 = EN high enables, tri-state when low; 0 = EN ignored |
| `vpp` | 0.8 | V | B (tcxo) | clipped-sine amplitude (DC-coupled at VDD/2) |
| `pull` | 100 | ppm | B (vcxo) | pull range at VC = 0 / VDD (linear around VDD/2) |
| `jitter` | 0 | s rms | A | period jitter: each period gets a normal deviation of this rms (repeatable per part id) |

Physics (behavioural): when V(VDD) ≥ vdd_min and EN enabled, after `startup`, OUT is a square wave (xo, mems) with `tr` edges or a clipped sine (tcxo) through `rout`, referenced to VDD / GND; supply current `idd` plus the output load current. Edges are engine breakpoints. vcxo: `f = freq · (1 + pull·1e-6 · (V(VC) − VDD/2)/(VDD/2))`. Readouts: `f`.

## A17. `dcmotor` — brushed DC motor (and fans, vibration motors, gear motors)

Pins: +, − (two-pin, vertical, stretchable). Variants: `brushed` (default), `fan`, `vibration`, `gear`.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `v_rated` | 12 | V | B | rated voltage |
| `rpm_noload` | 3000 | rpm | B | no-load speed at v_rated, of the motor shaft (before the gear; the `rpm` readout is the output shaft) |
| `i_stall` | 1.0 | A | B | stall current at v_rated |
| `i_noload` | 0.05 | A | Q | no-load current at v_rated |
| `l` | 1e-3 | H | Q | armature inductance |
| `tau_mech` | 0.05 | s | Q | mechanical time constant (start-up to 63 %) |
| `t_load` | 0 | N·m | B | load torque (live slider; fan: load ∝ ω², see below) |
| `gear` | 1 | – | B (gear) | gear ratio (output speed = motor speed / gear; `t_load` acts on the output shaft). The `gear` variant's library preset is a TT gear motor: v_rated 6 V, rpm_noload 10 000 (motor), gear 48 (≈ 208 rpm out), i_stall 1.5 A, i_noload 0.15 A |
| `ripple` | 0 | – | A | commutation current ripple depth (0…0.3) |
| `segments` | 3 | – | A | commutator segments (ripple at segments·2·rpm/60 Hz) |
| `i_max` | 2 · i_stall | A | A | W_RATING (stalled too long: > 2 s at > 0.8 · i_stall) |

Derived (exact equations from the Basic / Quick fields): `R = v_rated / i_stall`, `ω0 = rpm_noload · 2π/60`, `ke = kt = (v_rated − i_noload·R) / ω0`, viscous friction `b = kt · i_noload / ω0`, inertia `J = tau_mech · (b + ke·kt/R)`.

**Physics (behavioural, electrical part exact).** `v = R·i + L·di/dt + ke·ω`, `J·dω/dt = kt·i − b·ω − T_load`, with `T_load = t_load · sign(ω)` (brushed / gear / vibration). A **fan** has no viscous friction: its no-load current is its rated current with the blades on, so the whole torque `kt·i_noload` at ω0 is the air load `(kt·i_noload)·(ω/ω0)²` (`b = 0`, `J = tau_mech · ke·kt/R`), and at `v_rated` a fan runs exactly `rpm_noload` at exactly `i_noload` (1.0.0; before, the friction `b` came on top and the default fan ran 2863 rpm at 93 mA). Reversing the voltage reverses the motor; the back-EMF is a real generator (spinning the motor via `rpm` forcing is not supported in Basic). `ripple` adds `i·ripple·sin(segments·2·θ)` to the back-EMF term. Readouts: `rpm` (output shaft), `torque`, `p_mech`, `eff`, `angle` (output shaft, degrees counted on), `back_emf` (ke·ω). The symbol rotates its rotor mark at the live speed.

Checks (`crates/bs-engine/tests/readout_signals.rs`, from the derived equations above): at `v_rated` with no load the speed is `rpm_noload` (the steady state solves to ω0 exactly) and the start-up is first order with time constant `tau_mech` (63.2 % one time constant after the step, 10 to 90 % rise `tau_mech · ln 9`); the stall current is `i_stall`; the angle is the integral of the speed.

Quick fields: rated voltage, no-load speed and current, rated (load) speed / torque / current (fits `b`, optional), stall torque and current, terminal resistance (overrides `R`), armature inductance, rotor inertia (overrides `J`), gear ratio.

## A18. `stepper` — stepper motor

| variant | pins (in order) |
|---|---|
| `bipolar` (default, 4 wire, NEMA 17) | a+, a−, b+, b− |
| `unipolar6` (6 wire) | a1, acom, a2, b1, bcom, b2 |
| `unipolar5` (5 wire, 28BYJ-48; common joined) | com, a1, b1, a2, b2 |

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `steps` | 200 | per rev | B | full steps per revolution (28BYJ-48: 32 with gear 63.68) |
| `r_phase` | 2.8 | Ω | B | winding resistance (unipolar: per half winding) |
| `i_rated` | 1.0 | A | B | rated phase current |
| `t_hold` | 0.4 | N·m | Q | holding torque (two phases at i_rated) |
| `l_phase` | 3e-3 | H | Q | winding inductance |
| `j` | 5.4e-6 | kg·m² | Q | rotor inertia |
| `t_detent` | 0.02 | N·m | A | detent torque |
| `b` | 1e-4 | N·m·s | A | viscous damping |
| `t_load` | 0 | N·m | B | load torque (live) |
| `gear` | 1 | – | Q | gear ratio |

**Physics (behavioural, windings exact R + L).** Two phases A, B; rotor electrical angle `θe = Nr·θ`, `Nr = steps/4`. Phase current: bipolar `iA = i(a+)`, unipolar `iA = i(a1) − i(a2)` (centre-tapped half windings each `r_phase`, `l_phase`, mutually coupled k = 0.99). `kt = t_hold / (√2 · i_rated)`. Back-EMF `eA = −kt·ω·sin θe`, `eB = kt·ω·cos θe` (per full winding; halves get half). Torque `T = kt·(−iA·sin θe + iB·cos θe) − t_detent·sin(4θe)`. `J·dω/dt = T − b·ω − t_load·sign(ω)`. Full / half / micro-stepping, resonance, missed steps at high rate and the current drop at speed (L/R) all emerge. Readouts: `angle` (deg, output shaft), `rpm`, `step` (rounded electrical position, in motor full steps), `torque` (N·m, `kt·(−iA·sin θe + iB·cos θe) − t_detent·sin(4θe)` times the gear ratio: the torque that turns the rotor, `J·dω/dt = T − b·ω − T_load`). One full step is `360 / steps` degrees (1.8° for 200 steps); two phases at `i_rated` hold `kt·√2·i_rated = t_hold` at the best angle.

Quick fields: step angle (1.8° → steps 200), rated current, phase resistance, phase inductance, holding torque, detent torque, rotor inertia, gear ratio, wiring (bipolar / unipolar 5 or 6 wire) → variant.

## A19. `servo` — RC hobby servo

Pins: sig, vcc, gnd (box). Variants: `analog` (default), `digital`, `continuous` (360°).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `range` | 180 | ° | B | travel for pw_min → pw_max |
| `speed` | 600 | °/s | B | slew rate at no load (0.1 s / 60°) |
| `pw_min` | 1e-3 | s | Q | pulse width at 0° |
| `pw_max` | 2e-3 | s | Q | pulse width at full range |
| `v_min` | 4.0 | V | Q | minimum supply |
| `i_idle` | 6e-3 | A | Q | idle supply current |
| `i_stall` | 0.8 | A | Q | stall current |
| `angle` | 90 | ° | A | initial angle |
| `vth` | 1.5 | V | A | signal threshold (3.3 V and 5 V logic both work) |
| `deadband` | 4e-6 | s | A | |

Physics (behavioural): measures each high pulse on sig (threshold vth, 10 kΩ input); target `= (pw − pw_min)/(pw_max − pw_min) · range` (continuous: speed ∝ (pw − 1.5 ms)); the horn moves toward the target at up to `speed · (V(vcc)/5 V)` with a P loop. Supply current from vcc to gnd: `i_idle + i_stall · min(1, |error| / 10°)` while moving (analog servos relax when pulses stop for > 25 ms; digital ones hold, drawing `i_idle + 0.1 · i_stall`). Below v_min it stops and W_SUPPLY. Readouts: `angle`, `target`.

## A20. `bldc` — brushless DC motor (3-phase, sensorless or Hall)

Pins: u, v, w [, ha, hb, hc, hvcc, hgnd] (box). Variants: `sensorless` (default), `hall` (adds the Hall outputs, open drain, powered from hvcc/hgnd).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `kv` | 1000 | rpm/V | B | velocity constant |
| `r_phase` | 0.1 | Ω | B | phase resistance (line-to-line / 2) |
| `poles` | 14 | – | B | magnet poles |
| `l_phase` | 20e-6 | H | Q | |
| `j` | 2e-6 | kg·m² | Q | |
| `t_load` | 0 | N·m | B | |
| `emf` | `trap` | – | A | back-EMF shape: `trap` or `sine` |

Physics: three star-connected phases R + L + back-EMF `e_k = ke·ω·f(θe − k·120°)`, torque = Σ e_k·i_k / ω; Hall outputs from θe (120° spacing). **`kv` as datasheets define it** (1.0.0): the no-load speed per volt of line-to-line back-EMF (peak). The line-to-line constant is `60/(2π·kv)` V per rad/s, and the phase constant `ke` is that over the line-to-line peak of the shape: `√3` for `sine`, `2·tanh(3·√3/2)/tanh(3) = 1.988` for `trap`. So a 1000 kv motor driven six-step from a 10 V bus runs about 10 000 rpm with no load (10 250 rpm trap, 10 800 rpm sine with a 180° six-step drive: its line-to-line voltage has a fundamental of 2√3/π · 10 = 11.0 V peak), and spun at 750 rpm a 200 kv motor shows 3.75 V line-to-line peak at its open terminals. Before 1.0.0 `ke` was `60/(2π·kv)` per phase, so the motor ran at about half the datasheet speed on a bus (√3 less on a sine drive). Readouts: `rpm`, `torque`, `angle`.

## A21. `solenoid` — linear solenoid, valve, lock

Pins: +, − (two-pin). Variants: `pull` (default), `push`, `valve`, `lock` (same physics, different symbol and readout label).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `v_rated` | 12 | V | B | |
| `r` | 24 | Ω | B | coil resistance |
| `stroke` | 5e-3 | m | B | travel |
| `l_out` | 20e-3 | H | Q | inductance, plunger out |
| `l_in` | 60e-3 | H | Q | inductance, plunger in |
| `t_move` | 10e-3 | s | Q | pull-in travel time at v_rated: from the moment the plunger starts to move (the coil current reaching `i_pull`) to full stroke |
| `i_pull` | 0.7 · v_rated / r | A | Q | pull-in current |
| `i_release` | 0.3 · v_rated / r | A | A | drop-out current (spring) |

**Physics (behavioural, coil exact).** Plunger position x ∈ [0, stroke]. Flux linkage `λ = L(x)·i`, `L(x) = l_out + (l_in − l_out)·x/stroke`; `v = r·i + dλ/dt = r·i + L·di/dt + i·L'·dx/dt`, which produces the characteristic current dip when the plunger moves. Force `F = ½ i² L'` against a spring with preload `F0 = ½ i_pull² L'` and stiffness set so that at full stroke the hold force equals `½ i_release² L'`. Mass from `t_move` (1.0.0): the mass for which the travel at `v_rated` (coil switched on at rest, the plunger starting when the current reaches `i_pull`, `(l_out/r)·ln(v_rated/(v_rated − r·i_pull))` after the switch-on, and arriving at full stroke) takes exactly `t_move`, solved at build time on the same equations (flux linkage, so the current dip while the plunger moves is in it; RK4, the mass scaled by (t_move/T)² until T = t_move). Before 1.0.0 the mass came from the force at full current, `m = F_net·t_move²/(2·stroke)`, and the default took 11.6 ms for a 10 ms `t_move`. End stops are inelastic. Readouts: `x` (mm), `state` (in / out), `force` (N, ½ i² dL/dx), `speed` (m/s).

## A22. `buzzer` — buzzers and sounders

Pins: +, − (two-pin, vertical). Variants: `magnetic` (default, passive electromagnetic transducer), `piezo` (passive piezo element), `active` (self-oscillating, magnetic), `active_piezo`.

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `f0` | 2700 / 4000 | Hz | B | resonant (or internal) frequency |
| `v_rated` | 5 | V | B | rated voltage (active) |
| `i_rated` | 30e-3 | A | B | rated current (active; magnetic: at rated square drive) |
| `r` | 16 | Ω | Q | magnetic: coil resistance |
| `l` | 1.5e-3 | H | A | magnetic: coil inductance |
| `c` | 20e-9 | F | Q | piezo: capacitance |
| `q` | 8 | – | A | mechanical Q of the resonance |
| `v_min` | 3 | V | A | active: minimum operating voltage |

Physics: *magnetic*: `r` + `l` in series with a motional parallel RLC tuned to `f0` with quality `q` (electrical equivalent of the diaphragm). *piezo*: BVD network (C0 = `c`, motional branch at f0, Q = q). *active / active_piezo*: polarised; reverse = open (internal diode); above v_min it draws `i_rated · (V/v_rated)` as a resistor with a 2 % ripple at f0 (the internal oscillator). All variants report `spl` (relative sound level from the AC current component near f0, 0…1) and `f` (dominant frequency); the app may play the tone.

## A23. `speaker` — moving-coil loudspeaker

Pins: +, − (two-pin, vertical).

| param | default | unit | tier | meaning |
|---|---|---|---|---|
| `z` | 8 | Ω | B | nominal impedance |
| `re` | 0.8 · z | Ω | Q | DC voice-coil resistance |
| `le` | 0.1e-3 | H | Q | voice-coil inductance |
| `fs` | 150 | Hz | B | resonance frequency |
| `qms` | 3 | – | A | mechanical Q |
| `qes` | 0.8 | – | A | electrical Q |
| `p_rated` | 1 | W | B | W_RATING |

Physics (exact network, Thiele–Small electrical equivalent): `re + le` in series with a parallel `Res ∥ Lces ∥ Cmes` where `Res = re·qms/qes`, `Lces = Res / (2π fs qms)`, `Cmes = qms / (2π fs Res)`. Readouts: `p` (real power), `spl` relative.

## A24. Electromechanical summary table

| type | variants | pins | key params | physics |
|---|---|---|---|---|
| `relay` | spdt, spst_no, spst_nc, dpst_no, dpdt, 4pdt, reed | coil+, coil−, per pole com, no [, nc] | vcoil, rcoil, ron, t_op | coil R + L, current pick/drop hysteresis, armature with break-before-make, bounce |
| `relay_latch` | single_coil, single_coil_2p, dual_coil, dual_coil_2p | coil± or set±, reset±, poles | vcoil, rcoil, t_op, pulse_min, state | bistable armature, magnet finishes the move, holds unpowered |
| `ssr` | dc, ac, photomos | in+, in−, out1, out2 | if_on, ron | LED input with hysteresis; MOSFET / zero-cross triac / bidirectional MOSFET output |
| `sw` | spst … rotary (20) | com, a [, b] per pole | state, ron | contacts, momentary / latching, bounce, break-before-make |
| `encoder` | 3pin, 5pin | A, C, B [, S1, S2] | ppr, pos | quadrature contacts from shaft angle |
| `amux` | 1x8, 1x4, 1x16, 2x4, 3x2, spst_quad, spst, spdt, dual_spdt | channels, common, selects, EN, supplies | ron, family | decoded selects, ron(v), clamps, charge injection |
| `opto` | transistor, transistor_b, darlington, triac, triac_zc, logic, slot, reflective | anode, cathode, outputs | ctr, vf | LED → filtered photocurrent → BJT base / triac trigger / logic |
| `fuse` | fast, slow, breaker, thermal | a, b | irated, i2t | I²t thermal melting with cooling, hot resistance, click to replace |
| `pptc` | – | a, b | ihold, itrip | polymer PTC thermal loop, trips and resets |
| `ntc`, `ptc`, `rtd`, `tcouple` | see above | a, b / +, − | r25, beta / r0 / type | R(T) with self-heating; thermocouple EMF |
| `xtal`, `resonator`, `xo` | see above | x1, x2 [, case] / in, gnd, out / EN, GND, OUT, VDD | freq, cl, esr | BVD exact; oscillator module behavioural |
| `dcmotor`, `stepper`, `servo`, `bldc`, `solenoid` | see above | | | electrical exact + mechanical ODE |
| `buzzer`, `speaker` | see above | +, − | f0 / z, fs | electrical equivalents of the transducers |

---

# B. All other extended types

Compact format, as in DEVICES.md. In the params column each key carries its default and tier, e.g. `r25` (10e3, B). Every type also lists its **Quick fields** (the datasheet quantities the Quick tab asks for). Pins are listed in order. For IC-box types the pin order is the **package pin order** ("pkg") where a de-facto standard package exists, so importers can map pin numbers directly; otherwise it is functional order ("fn").

## B1. Passives

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `pot` (existing) | `lin` (default), `log` (audio taper A), `rlog` (taper C), `trimmer`, `slide`, `rheostat` (symbol: wiper tied to b) | a, b, wiper | `r` (10e3, B), `pos` (0.5, B, live slider), `r_end` (0.005·r, A, end resistance), `pmax` (0.1, A) | exact: two resistors r·f(pos) and r·(1 − f(pos)), each plus r_end; f = pos (lin), (10^(2·pos) − 1)/99 (log), 1 − f_log(1 − pos) (rlog) | total resistance, taper, tolerance, power |
| `pot_dual` | `lin` (default), `log` | a1, b1, w1, a2, b2, w2 | as `pot`; one `pos` drives both gangs | exact, two ganged pots | as pot |
| `rnet` | `iso2`, `iso4` (default), `iso8` (independent R), `bus4`, `bus8` (common pin) | iso: a1, b1, a2, b2, … · bus: com, r1 … rn | `r` (10e3, B), `tol` (5 %, A, information only) | exact resistors | resistance, circuit (isolated / bussed), number of resistors |
| `ferrite` | – | a, b (two-pin) | `z100` (600, B, Ω at 100 MHz), `dcr` (0.15, B), `irated` (0.5, Q), `f_srf` (1e9, A) | exact: dcr + (L ∥ Rp ∥ Cp), L = z100/(2π·100 MHz), Rp = 1.5·z100, Cp = 1/((2π f_srf)²·L); L and Rp derate by 1/(1 + (i/irated)²) (DC bias) | impedance at 100 MHz, DCR, rated current |
| `cmc` (common-mode choke) | – | a1, b1, a2, b2 (winding k runs ak → bk, dots at ak) | `l` (1e-3, B, per winding), `k` (0.995, Q), `dcr` (0.05, B), `irated` (1, Q), optional tables `zcm`, `zdm`, `lidc` (fitted curves, [COMMON_MODE_CHOKE.md](COMMON_MODE_CHOKE.md)) | exact coupled inductors (CM impedance ≈ 2πf·l·(1 + k), DM ≈ 2πf·l·(1 − k)); with a table, a passive RLC network fitted to the curve | inductance, DCR, rated current, leakage inductance (→ k) |
| `cap` (existing), new variants | `ceramic`, `polarized` (aluminium electrolytic), `tantalum`, `polymer`, `film`, `supercap`, `trimmer`, `safety_x`, `safety_y` | a, b (a = + for polarised) | adds `esl` (0, A), `rleak` (inf, A), `dc_bias` (0, A; small-signal C(V) = c·(1 − dc_bias·(V/vrated)²) up to V = vrated, held at c·(1 − dc_bias) beyond it, charge its integral; at most 0.95; a `cbias` curve wins), `vrated` (50, Q), `cmin` (0) / `cmax` + `pos` (0.5, 0 to 1) (trimmer: C = cmin + pos·(cmax − cmin) when `cmax` is set, else `c`) | exact R-L-C (+ leakage); polarised: W_RATING on reverse voltage below −1 V; supercap adds a second R-C branch (`r2` 10·esr, `c2` 0.1·c) | C, tolerance, voltage, ESR, ripple current, leakage |
| `cap3` (feed-through / 3-terminal EMI filter) | – | in, out, gnd | `c` (100e-9, B), `l_thru` (2e-9, A), `rdc` (0.01, A) | exact: in–out = rdc + l_thru (split in two halves), c from the midpoint to gnd | capacitance, rated current, DC resistance |
| `ind` (existing), new variants | `power` (shielded / unshielded symbol), `rf`, `adjustable` | a, b | adds `isat` (inf, Q): small-signal L(i) = l/(1 + (i/isat)²), flux its integral l·isat·atan(i/isat), exported as `L='l/(1+(i/isat)^2)'` (a `lisat` curve wins), `srf` (A) | exact (saturation as a nonlinear inductor) | L, DCR, Isat, Irms, SRF |
| `xfmr_multi` | `ct` (centre-tapped secondary), `ct_pri`, `dual` (two secondaries), `flyback` (primary, aux, secondary), `current` (current-sense transformer 1:N) | ct: p1, p2, s1, sct, s2 · ct_pri: p1, pct, p2, s1, s2 · dual: p1, p2, s1, s2, s3, s4 · flyback: p1, p2, a1, a2, s1, s2 · current: p1, p2, s1, s2 | `lp` (1e-3, B), `ratio` (1, B; dual adds `ratio2`, flyback `ratio_aux`), `k` (0.999, Q; flyback 0.98), `rp` / `rs` (0, Q, DCR), `n` (100, B, current: secondary turns per primary turn) | exact coupled inductors (all windings mutually coupled with k); dots at p1, s1, a1, s3 | primary inductance, turns ratio(s), leakage inductance, DCR, isolation (info) |
| `jumper` | `open` (solder jumper, default open), `closed` (bridged), `3way` (centre pad joins a or b), `link0` (0 Ω link / wire bridge) | open / closed / link0: a, b · 3way: a, b, c | `state` (open 0 / closed 1; 3way 0 = c–a, 1 = c–b, B), `r` (1e-3, A) | contact(r, 1e12); clickable (toggle / cycle) | – |
| `net_tie` | `2` (default), `3` | 2: a, b · 3: a, b, c | – | pass-through: the netlister merges all pins into one net (no element, no current reading) | – |
| `strain` (strain gauge) | – | a, b (two-pin) | `r0` (350, B), `gf` (2.0, B), `strain` (0, B, µε, live) | exact: R = r0·(1 + gf·strain·1e-6) | nominal resistance, gauge factor |
| `peltier` (TEC module) | – | +, − (two-pin, vertical) | `r` (2, B), `seebeck` (0.05, Q, V/K), `rth` (1, A, K/W) | behavioural: v = r·i + seebeck·ΔT; ΔT from a thermal node driven by Peltier pumping seebeck·T·i − i²r/2 | Imax, Vmax, ΔTmax, Qmax |

## B2. Diodes, thyristors, protection

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `diode` (existing), new variants | `tvs_bi` (bidirectional TVS), `switching`, `fast` (fast recovery) | anode, cathode (tvs_bi: symmetric) | tvs_bi: `bv` (6.8, B), `rdyn` (0.5, B), `cj0` (100e-12, Q) | tvs_bi: no forward region; breakdown at ±bv with series rdyn (two anti-series junctions; physics change per variant) | VRWM, VBR @ IT, VC @ IPP, IPP, CJ |
| `bridge` (bridge rectifier) | – | ac1, ac2, +, − | `vf` (1.0, B, at `if_test`), `if_test` (1, Q), `irated` (2, B, average output current: W_RATING above it), `bv` (1000, A), `cj0` (20e-12, A) | exact: four diodes (is, n fitted to vf at if_test) | VF @ IF, IF(AV), VRRM, IFSM |
| `diode2` (dual diodes, SOT-23 / SOT-323) | `cc` (common cathode, BAV70 / BAT54C), `ca` (common anode, BAW56 / BAT54A), `series` (BAV99 / BAT54S), `dual` (isolated) | cc: a1, a2, k · ca: k1, k2, a · series: a, mid, k · dual: a1, k1, a2, k2 | as `diode` (`is`, `n`, `rs`, `bv`, `cj0`, `tt`); `kind` (`signal` / `schottky`, B) presets | exact, two diodes | as diode |
| `esd` (ESD / TVS arrays) | `1ch` (io, gnd), `2ch` (io1, io2, gnd), `4ch` (io1 … io4, gnd), `2ch_vbus` (io1, io2, vbus, gnd), `4ch_vbus` (io1 … io4, vbus, gnd), `usblc6` (pkg SOT-23-6: io1a, gnd, io2a, io2b, vbus, io1b) | per variant | `vrwm` (5, B), `vbr` (1.3·vrwm = 6.5, Q), `vc` (2.4·vrwm = 12, Q, at `ipp`), `ipp` (5, A), `cj` (1e-12, B) | exact: each io has steering diodes to vbus and gnd (or a TVS to gnd when there is no vbus); a TVS from vbus to gnd; `usblc6`: io1a ≡ io1b and io2a ≡ io2b are pass-through (the same net inside) | VRWM, VBR, VC @ IPP, line capacitance, channels |
| `crd` (current-regulating diode) | – | anode, cathode (two-pin) | `ip` (10e-3, B), `vk` (2.5, Q, knee), `vmax` (100, A) | behavioural: i = ip·tanh(1.3·v/vk)·(1 + v/1000) for v > 0; reverse = diode | IP @ VT, knee voltage, POV |
| `scr` | – | anode, cathode, gate | `igt` (200e-6, B), `ih` (5e-3, B), `vtm` (1.4, Q, at `itm`), `itm` (5, A), `vgt` (0.8, Q), `vdrm` (600, Q, breakover), `dvdt_crit` (50e6, A, V/s) | behavioural latch: gate–cathode is a diode with vgt at igt; turns on when i_gate ≥ igt with v_ak > 0, or v_ak > vdrm, or dv/dt > dvdt_crit; on-state is a diode-like drop with vtm at itm; turns off when i_a < ih | VDRM, IT(RMS), VTM @ ITM, IGT, VGT, IH |
| `triac` | – | mt1, mt2, gate | `igt` (10e-3, B), `ih` (15e-3, B), `ih_neg` (= `ih`, B; holding current with MT2 negative), `vtm` (1.5, Q), `itm` (10, A), `vgt` (1.0, Q), `vdrm` (600, Q), `quadrants` ("123", A; it triggers only in the quadrants listed, snubberless types not in Q4) | behavioural latch as `scr`, both polarities, gate current of either sign relative to mt1 | as scr |
| `diac` | `diac` (default, DB3), `sidac`, `tss` (thyristor surge suppressor) | a, b (two-pin) | `vbo` (32, B; sidac 120, tss 58), `dv` (6, Q, fold-back), `ih` (1e-4, A; sidac / tss 0.05), `ron` (5, A; sidac / tss 0.5) | behavioural: open (leakage) until \|v\| > vbo, then folds back to vbo − dv (diac) or ≈ 2 V (sidac, tss) with ron until \|i\| < ih | VBO, ΔV, IH, IPP |
| `mov` (varistor) | – | a, b (two-pin) | `v1ma` (470, B, varistor voltage at 1 mA), `alpha` (30, Q), `c` (100e-12, Q), `r_bulk` (1, A), `e_max` (10, Q, J) | behavioural: i = 1e-3·sign(v)·(\|v\|/v1ma)^alpha through r_bulk, plus c; absorbed energy is integrated, W_RATING above e_max | V1mA, max AC / DC voltage, clamping voltage @ Ip, energy, capacitance |
| `gdt` (gas discharge tube) | `2pin` (default), `3pin` (two gaps to a common electrode) | 2pin: a, b · 3pin: a, b, gnd | `v_spark` (90, B, DC spark-over), `v_arc` (15, Q), `v_glow` (0.7·v_spark = 63, A), `i_glow` (0.5, A), `i_hold` (0.1, A), `k_imp` (0.1, A; impulse spark-over rises by k_imp per decade of dv/dt above 100 V/s, dv/dt taken over the last 100 ns) | behavioural: open (1 pF, 1e10 Ω) until \|v\| > v_spark(dv/dt); glow (v_glow) below i_glow, arc (v_arc) above; extinguishes when \|i\| < i_hold; turn-on and turn-off take 1 µs, solved in steps of at most 20 ns | DC spark-over voltage, impulse spark-over, arc voltage, capacitance |
| `pptc`, `fuse` | see A8, A9 | | | | |

## B3. Transistors and switching ICs (additions)

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `npn` / `pnp` (existing), new variant | `prebias` (digital transistor DTC114 / MMUN2211) | c, b, e | adds `r1` (10e3, B, base series), `r2` (10e3, B, base–emitter; 0 = none) | exact: BJT plus the two resistors (physics change per variant) | R1, R2, hFE, VCE(sat) |
| `darr` (Darlington array) | `uln2003` (pkg DIP / SOIC-16), `uln2803` (pkg 18) | uln2003: in1 … in7, gnd, com, out7 … out1 · uln2803: in1 … in8, gnd, com, out8 … out1 | `rin` (2.7e3, A), `vce_sat` (0.9, B, at 200 mA), `imax` (0.5, B) | exact per channel: input resistor, Darlington (two NPN with 7.2 kΩ / 3 kΩ base-emitter resistors), collector resistance set so VCE(sat) = `vce_sat` at 200 mA (0.65 Ω by default), clamp diode out → com | VCE(sat) @ IC, IC max, input resistance |
| `loadsw` | `loadsw` (TPS22918-class: VIN, VOUT, ON, GND), `efuse` (TPS2595-class: VIN, VOUT, EN, ILIM, GND), `ideal_diode` (LM66100-class: IN, OUT, CE, GND), `hiside` (IN, OUT, ON, GND) | per variant (fn) | `ron` (0.03, B), `t_rise` (1e-3, B, output rise time: efuse a linear ramp, dV/dt = V(IN) / t_rise; the others a smoothstep), `ilim` (2, Q; efuse: ilim = `k_ilim`/R_ILIM, the value is unused; plain: when the part sets it, the current is clamped there, an unset one is no limit), `k_ilim` (1e5, A, A·Ω), `von` (1.0, Q, turn-on threshold: on above `von`, off below `von - von_hys`), `von_hys` (0, Q, enable hysteresis, V: 0 is a plain threshold; with `en_low` on below `von`, off above `von + von_hys`), `en_low` (0, A, 1: active-low enable), `von_ref` (0, A, 1: the ON / EN threshold is measured against VIN instead of GND — a gate input that turns the switch on when it stands `von` above the supply rail, the high-side switch of a half-bridge power stage; with `von_hys` the turn-off is `von - von_hys` above VIN), `iq` (10e-6, A), `qod` (1, A: quick output discharge 100 Ω when off) | behavioural: MOSFET with ron and controlled turn-on slew; efuse: current limit, then thermal shutdown after `t_flt` (1e-3, A); plain: current limit `ilim` when set; ideal_diode: on while V(IN) > V(OUT) + 20 mV, reverse blocking | Ron, voltage range, rise time, current limit, quiescent current |
| `hsctl` (controller of an external N-FET in a power path) | `hotswap` (LM25061 / LM25069 / LM5069 / LM5060-class), `ideal_diode` (LM5050-class) | VIN, GND, GATE, SENSE, OUT, EN, TIMER, PGD, FB, OVLO, PWR (fn; ideal_diode: VIN = VS, SENSE = IN, EN = OFF, PGD = nFGD; tie an absent pin to GND; PWR is not used) | defaults hotswap / ideal_diode: `ig_on` (20e-6 / 32e-6, Q, gate charge current), `ig_off` (2e-3 / 1, A, gate sink when off), `ig_flt` (80e-3 / 1, A, gate sink in a fault), `r_off` (1 / 1.5, A, sink resistance near zero), `vg_max` (12 / 18, Q, gate clamp above OUT / IN), `iq` (1e-3 / 100e-6, Q), `iq_off` (0, A), `v_en` (1.2 / 1.47, Q, enable / OFF threshold), `v_en_hys` (0.1 / 0.16, A), `v_por` (0, A, supply threshold). hotswap: `vcl` (0, Q, current-limit sense voltage, 0 is none), `k_cl` (0.05, A, limit amplifier gain, A/V), `v_ovlo` (0, A, 0 is none), `it_chg` (0, Q, timer charge current), `it_norm` (0, A), `it_dis` (6e-3, A), `v_timer` (2, Q, fault trip), `v_timer_rst` (0.3, A), `retry` (0, A, 1 restarts below `v_timer_rst`, 0 latches until EN falls), `timer_src` (0, A: 0 current limit, 1 V(SENSE) > V(OUT), 2 none), `i_sense` (0, A, SENSE bias), `pgd_src` (0, A: 0 FB, 1 SENSE - OUT, 2 none), `v_pgd` (0, Q), `pgd_low` (0, A), `r_pgd_on` (7.5, A), `r_pgd_off` (100e6, A). ideal_diode: `v_fwd` (0.02, Q, regulated forward drop), `k_fb` (0.05, A), `i_fb_max` (50e-6, A), `v_rev` (0.027, Q, reverse threshold), `v_rev_hys` (0.01, A), `v_fgd` (0, A, nFGD threshold, 0 is none), `v_fgd_hys` (0.095, A) | behavioural: a current source charges the gate up to the clamp; hotswap: the limit amplifier holds the shunt at `vcl`, the timer turns the gate off; ideal_diode: the loop holds the forward drop, the reverse comparator turns the FET off. The FET, shunt and capacitors are circuit parts. No power limit and no temperature | gate current, gate voltage, current-limit threshold, enable threshold, timer currents, forward and reverse thresholds |
| `hbridge2` (dual H-bridge motor driver) | `in_in` (DRV8833 / L9110 / L298-class: AIN1, AIN2, BIN1, BIN2, AOUT1, AOUT2, BOUT1, BOUT2, VM, GND, nSLEEP), `pwm_dir` (TB6612: AIN1, AIN2, PWMA, BIN1, BIN2, PWMB, STBY, AO1, AO2, BO1, BO2, VM, VCC, GND) | per variant (fn) | `ron` (0.36, B, high + low side), `ilim` (2, Q), `deadtime` (2e-7, A), `decay` ("slow", A) | behavioural switches per half-bridge (ron, body diodes), truth table per datasheet (IN1 IN2: 00 coast, 01 reverse, 10 forward, 11 brake); overcurrent protection: a switch current above `ilim` turns that bridge off (W_RATING once) and it retries after 1.6 ms (DRV8833 tOCR) | Ron (HS + LS), VM range, Iout, logic thresholds |
| `stepdrv` (step / dir stepper driver) | `a4988` (default), `drv8825` | EN, MS1, MS2, MS3, RST, SLP, STEP, DIR, VMOT, GND, 1A, 1B, 2A, 2B, VDD, VREF (fn; module pin order in PINOUTS.md) | `rsense` (0.1, Q), `ilim` (1.0, B; with VREF wired: ilim = VREF/(8·rsense) a4988, VREF/(5·rsense) drv8825), `ron` (0.4, B), `toff` (20e-6, A), `decay` ("mixed", A) | behavioural: each STEP rising edge moves the electrical angle by 90°/μ (μ from MS pins) in the DIR direction; target phase currents ilim·cos and ilim·sin regulated by a fixed-off-time chopper on two full bridges (ron, body diodes) into the motor windings; EN low = enabled, SLP or RST low = outputs off | current-limit formula, Rsense, Ron, microstep table, VMOT range |

## B4. Analog ICs (additions)

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `inamp` (instrumentation amp) | `rg` (default; AD620 / INA128 / INA333: gain set by Rg), `fixed` (gain param), `diff` (difference amp, INA105 / AD8276) | rg: in+, in−, rg1, rg2, ref, out, v+, v− · fixed / diff: in+, in−, ref, out, v+, v− (fn) | `rf` (24.7e3, Q; gain = 1 + 2·rf/Rg; INA128 25e3, INA333 50e3), `gain` (1, B, fixed / diff), `gbw` (1e6, B), `slew` (1.2e6, Q), `vos` (50e-6, Q), `cmrr_db` (100, A), `rail` (1.2, Q, output headroom), `iq` (1.3e-3, A) | behavioural with the real topology: internal buffers force V(rg1) = V(in+) and V(rg2) = V(in−) through rf each, so the external Rg sets the current exactly as in the datasheet; out = ref + gain·(V(in+) − V(in−)), with op-amp dynamics (gbw, slew, rails from v+ / v−) | gain equation, GBW, slew, Vos, CMRR, supply range, output swing |
| `csa` (current-sense amp) | `uni` (INA180 / INA181 / INA199: IN+, IN−, OUT, VS, GND), `bidir` (adds REF), `hs` (INA240 / INA186: IN+, IN−, OUT, VS, GND, REF1, REF2) | per variant (fn) | `gain` (50, B), `bw` (350e3, Q), `vos` (100e-6, Q), `vcm_max` (26, Q, W_RATING), `rail` (0.03, A), `ib` (75e-6, A, input bias into IN±) | behavioural: out = clamp(gain·(V(IN+) − V(IN−) − vos) + V(REF), rails) with the corner rounded over rail / 2 (≤ 20 mV), single-pole bw; the common mode can go up to vcm_max regardless of VS | gain, bandwidth, offset, common-mode range, supply |
| `isense_hall` (ACS712 / ACS724 / CC6900) | – | ip+, ip−, vcc, gnd, out, filt (SOIC-8: IP+ ×2 and IP− ×2 merge) | `sens` (0.185, B, V/A, ACS712-5B), `r_ip` (1.2e-3, Q), `bw` (80e3, Q), `vq` (0.5·vcc, A, ratiometric) | behavioural: ip+ → ip− is r_ip, isolated from the signal side; out = vq + sens·i_ip (ratiometric with vcc / 5 V), clamped to the rails; filt adds an external pole through an internal 1.7 kΩ | sensitivity, primary resistance, bandwidth, zero-current output, supply |
| `mult` (analog multiplier, AD633) | – | x1, x2, y1, y2, z, w, v+, v− (fn) | `scale` (10, A, V), `bw` (1e6, Q) | behavioural: W = (X1 − X2)(Y1 − Y2)/scale + Z, clamped to the rails, single pole | scale factor, bandwidth |
| `ota` (LM13700 / CA3080) | – | in+, in−, iabc, out, v+, v− | `rout` (1e7, A, output resistance at Iabc = 500 µA, the CA3080 data sheet condition; it scales as 1/Iabc and returns to mid-supply, so with Iabc = 0 the output leaks nothing) | behavioural: Iout = Iabc·tanh((V(in+) − V(in−))/(2·VT)); Iabc = current into iabc (the pin sits at V(v−) + 2·VBE); the output current fades out within 0.8 V of either rail (VOM ±14.2 V on ±15 V) | transconductance vs Iabc, Iabc max |
| `audioamp` | `btl` (class D / AB bridge-tied, PAM8302 / TPA2005: IN+, IN−, OUT+, OUT−, VDD, GND, SD), `se` (single-ended: IN, OUT, VDD, GND, SD), `lm386` (pkg DIP-8: GAIN1, IN−, IN+, GND, OUT, VS, BYP, GAIN8) | per variant | `gain` (20, B, V/V; lm386 from the gain pins), `pout` (2.5, Q, W into 4 Ω), `iq` (4e-3, Q), `eff` (0.85 class D / 0.5 AB, Q), `rail` (0.3, A), `fsw` (0, A; 0 = averaged, > 0 = emits PWM at fsw) | behavioural: out(s) = gain·vin around VDD/2, clipped at the rails minus rail; supply draws iq + Pout/(eff·VDD) (`btl`, class D; `se` and `lm386` are linear stages whose supply carries the output current); lm386: the gain pins are joined internally by 1.35 kΩ in series with the 150 Ω emitter resistance, gain = 2·15 kΩ/(150 Ω + 1.35 kΩ ∥ Z_ext) (open → 20, capacitor → 200); `btl` / `se`: SD is active low with a 300 kΩ internal pull-up (open = on; VIL 0.7 V, VIH 1.1 V above GND), shutdown = outputs high impedance (1 GΩ) with the output stage's body diodes to VDD and GND (0.6 V, 0.2 Ω), no power conversion, and 1/1000 of iq | gain, output power at THD, supply range, quiescent current, efficiency |

## B5. Power management (additions)

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `ldo` (LDO IC with real pins) | `fixed3` (IN, GND, OUT), `adj3` (pkg LM317 / AMS1117-ADJ: ADJ, OUT, IN), `en5` (pkg SOT-23-5 ME6211 / AP2112 / RT9013: IN, GND, EN, NC, OUT), `en_pg` (IN, OUT, EN, PG, GND), `neg3` (pkg 79xx: GND, IN, OUT), `ams1117` (pkg SOT-223: GND, OUT, IN; tab = OUT), `adj5` (pkg TO-247-5 / TO-263-5 MIC29752 / COS29752: EN, IN, GND, OUT, ADJ; ADJ referenced to GND) | per variant | `vset` (3.3, B), `vdo` (0.3, B, at ilim), `vdo0` (0, B: dropout at zero current; the pass element supplies I at headroom vdo0 + I (vdo − vdo0) / ilim; 0: the old shape I vdo / ilim), `ilim` (0.6, B), `iq` (50e-6, Q), `vref` (1.25, Q, adj3), `iadj` (50e-6, A), `ven_on` (1.0, Q), `psrr_db` (none, A: see the audit round below), `psrr_fc` (159.154943, A: the corner of the PSRR's input average; the default is the old 1 ms average), `rout` (0.02, A), `gm` (1e4, A, adj5: a load regulation of R ohm at the reference is gm = 1 / R), `rdis` (1e6, A: OUT to the reference pin inside the part), `ren` (1e6, A: EN to the reference pin, so an open EN is low), `lnr_dc` (0, A: 1 with `psrr_db` lets the line regulation act on the averaged input, so a ripple sees the PSRR alone), `neg` (0, A: a negative regulator, the output below the reference pin; neg3 implies it) | behavioural, the `reg` kind `ldo` model plus: EN threshold (a comparator: on above `ven_on`, off below, 1 mV wide; it was 50 mV wide and scaled the pass current, so a light load stayed in regulation with EN 0.4 V below the threshold, 0.9.0); adj3 regulates V(OUT) − V(ADJ) = vref with iadj out of ADJ, so the external divider sets Vout as in the datasheet; adj5 drives the pass current from the error vref − V(ADJ) (`gm`, 1e4 A/V; vref 1.24), so OUT = vref (1 + R1/R2) with the divider OUT → ADJ → GND, and current pushed into ADJ lowers it; its line regulation and PSRR act on the target like adj3's; PG open drain, released when OUT > 0.92·vset (the final value: during a soft start PG stays low until the ramp is within 8 % of vset, 0.9.0); neg3 negative regulator (implied by `neg` on en5, adj5 and adj3 as well, whose output then sits below the reference pin); the PSRR's input average has a corner `psrr_fc` (159.15 Hz, the 1 ms average): at and above it the rejection is `psrr_db`, below it it improves 20 dB per decade, so a flat curve gets a low corner and a 20 dB per decade one a corner above the measured band | output voltage (or Vref), dropout @ I and at no load, max current, quiescent current, enable threshold, PSRR (at and above the corner) |
| `buckic` (buck converter IC, integrated switch) | `async` (VIN, SW, GND, FB, EN, BST; MP1584 / LM2596 / XL1509-class, external catch diode), `sync` (VIN, SW, GND, FB, EN, BST, PG; TPS5430 / MP2315 / SY8089-class), `module` (same pins, averaged) | per variant (fn) | `vref` (0.8, B), `fsw` (5e5, B), `ilim` (3, B), `ron_hs` (0.1, Q), `ron_ls` (0.08, Q, sync), `ss_time` (1e-3, Q), `dmax` (0.95, A), `ven_on` (1.2, A), `iq` (0.5e-3, A), `ilim_neg` (0, A: 0 = no reverse inductor current, PFM / diode emulation; > 0 = forced-PWM sink limit, averaged `module` form) | behavioural peak-current-mode controller (`pwmctl` cmode internals, internal compensation) driving an internal high-side switch VIN → SW (ron_hs, body diode) and, for sync, a low-side switch SW → GND; the bootstrap needs a BST–SW capacitor (W if missing); regulates V(FB) = vref, so the external divider sets Vout; `module` uses the `reg` buck averaged model; the averaged form takes the I² loss of `ron_hs`, for `sync` of `ron_hs` and `ron_ls` weighted by the duty; `sync` and `module` hold SW one diode drop below ground when a load current flows with the part off | Vref (FB voltage), switching frequency, current limit, Ron HS / LS, soft-start, VIN range |
| `boostic` (boost converter IC) | `async` (pkg MT3608 order: SW, GND, FB, EN, VIN; SX1308 / XL6009-class), `sync` (TPS61023-class: SW, GND, FB, EN, VIN, VOUT) | per variant | `vref` (0.6, B), `fsw` (1.2e6, B), `ilim` (4, B), `ron` (0.08, Q), `dmax` (0.9, A), `ss_time` (1e-3, A) | behavioural current-mode controller with an internal low-side switch SW → GND that opens at `ilim` at any duty (sync: plus a SW → VOUT rectifier switch, both switches with their body diode, which carries the inductor current in the 10 ns dead time); external inductor, diode and caps | as buckic |
| `charger` (linear Li-ion charger) | `tp4056` (pkg SOP-8: TEMP, PROG, GND, VCC, BAT, STDBY, CHRG, CE), `mcp73831` (pkg SOT-23-5: STAT, VSS, VBAT, VDD, PROG) | per variant (pkg) | `vfloat` (4.2, B), `k_prog` (1200, B, V: Ichg = k_prog/R_PROG; mcp73831 1000), `i_term` (0.1, Q, × Ichg), `v_trickle` (2.9, Q), `vin_min` (4.0, A), `t_reg` (120, A, °C thermal regulation), `rth` (60 tp4056 / 230 mcp73831, A, K/W junction to ambient), `t_amb` (25, A) | behavioural CC/CV: trickle at 0.1·Ichg below v_trickle, CC at Ichg, CV at vfloat, terminates when I < i_term·Ichg (restarts below vfloat − 0.15 V; termination and recharge each hold for a 1 ms deglitch, so with no battery STAT flickers as on the real parts; BAT has 100 nF inside); Ichg comes from the **real** resistor on PROG (pin held at 1 V, its current measured); status pins are open drain (tp4056: CHRG low while charging, STDBY low when done; mcp73831: STAT low while charging, high-Z when done); TEMP (tp4056) stops charging outside 0.45–0.8·VCC unless tied to GND; thermal regulation folds the current back so that (VCC − BAT)·I ≤ (t_reg − t_amb)/rth | float voltage, charge-current formula, termination current, trickle threshold |
| `batprot` (Li-ion protection IC) | `dw01a` (pkg SOT-23-6) | OD, CS, OC, TD, VCC, GND | `v_oc` (4.25, B, overcharge), `v_od` (2.4, B, overdischarge), `v_ocp` (0.15, Q, overcurrent at CS), `t_oc` (80e-3, A), `t_od` (40e-3, A), `t_ocp` (10e-3, A), `v_sc` (1.35, A, short circuit) | behavioural: watches V(VCC) − V(GND) and V(CS) − V(GND); OD (discharge-FET gate) and OC (charge-FET gate) are push-pull to VCC / GND and go low after the delays; releases with hysteresis (+0.1 V; overcurrent when the load is removed) | thresholds and delays from the datasheet table |
| `psu_module` (board-mount power modules) | `acdc` (HLK-PM01 / IRM-05: L, N, V+, V−), `dcdc_iso` (B0505S / IB0505: VIN+, VIN−, VOUT+, VOUT−), `dcdc` (non-isolated: VIN, GND, VOUT, EN) | per variant (fn) | `vout` (5, B), `pout` (3, B), `eff` (0.75, Q), `vin_min` / `vin_max` (85 / 265 V AC or 4.5 / 5.5 V, Q), `rout` (0.05, A), `ripple` (0.05, A, V p-p), `fsw` (65e3, A) | behavioural, the `reg` kind `iso` / `buck` model (averaged; the `ripple` triangle at `fsw` is added when the max step is ≤ 0.1/fsw, as for `reg`; the output sources at most 1.5·`pout`/`vout` (over-current protection, datasheet 150–200 %: a start-up into output capacitors charges at that current); W_SUPPLY above `vin_max`, W_RATING when the output power averaged over 20 ms passes 1.1·`pout`); `acdc` rectifies \|v(L) − v(N)\| and draws input current through a hold-up capacitor model; isolated outputs have their own reference | output voltage, power, efficiency, input range, ripple, isolation (info) |
| `offline` (integrated off-line switcher, LNK304 / VIPer22A / TNY) | `buck` (LNK304 low-side buck: D, S, FB, BP), `flyback` (D, S, FB, VDD) | per variant (fn) | `ilim` (0.25, B), `fsw` (66e3, A, information only: the model is averaged), `vfb` (1.65, Q), `rds_on` (24, Q), `vdss` (700, A) | behavioural ON/OFF or current-mode control of an internal MOSFET D → S, self-supplied from D through the BP / VDD capacitor | current limit, frequency, feedback threshold, Rds(on) |

Existing power types (`reg`, `pwmctl`, `gatedrv`, `ledctl`, `chgctl`, `hbridge`, `supervisor`, `vref`) stay as in DEVICES.md.

## B6. Optoelectronics (additions)

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `led` (existing), new colours / variant | `color`: red, green, blue, yellow, orange, white, ir, uv, warm; variant `laser` (laser diode) | anode, cathode | typical vf at 20 mA per colour: red 2.0, green 3.1 (InGaN) / 2.1 (GaP), blue 3.1, white 3.1, ir 1.3, uv 3.4; laser: `ith` (30e-3, B), `slope` (0.8, Q, W/A) | exact diode, glow ∝ current; laser optical output ∝ (i − ith) | VF @ IF, IF max, colour / wavelength, luminous intensity |
| `led_rgb` | `cc` (default, common cathode), `ca` (common anode) | r, g, b, com | `vf_r` (2.0, B), `vf_g` (3.1, B), `vf_b` (3.1, B), `if_test` (20e-3, Q) | exact: three LEDs sharing com | VF per colour @ IF |
| `led_bar` (bar graph / LED array) | `4`, `8`, `10` (default) | a1, k1, a2, k2, … | `vf` (2.0, B), `color` (red, B) | exact LEDs | VF @ IF, segments |
| `seg7` (single-digit 7-segment display) | `cc` (default), `ca` | a, b, c, d, e, f, g, dp, com (pkg 5161AS: com on pins 3 and 8, merged) | `vf` (2.0, B), `color` (red, B), `if_test` (10e-3, Q) | exact: eight LEDs (segment pins are anodes for cc, cathodes for ca); the symbol lights each segment with its live current | VF @ IF, common anode / cathode, colour |
| `seg7x4` (multiplexed 4-digit display) | `cc` (default), `ca` | a, b, c, d, e, f, g, dp, d1, d2, d3, d4 | as seg7 | exact: 32 LEDs, segment pins shared, digit commons d1 … d4. The symbol draws the four digits (1 and 2 above its title, 3 and 4 below): segment j of digit k lights when segment pin j and common k both carry current (the segment current is shared among the digits in proportion to their commons' currents, exact when one digit is selected at a time), with the brightness averaged over the multiplex period (the time between two turn-ons of a digit, at least 48 frames) as the eye sees it, full at `if_test`. A digit lit a quarter of the time looks a quarter as bright | as seg7 |
| `ledmatrix` (8×8) | `row_anode` (default, 1088AS), `row_cathode` | r1 … r8, c1 … c8 | `vf` (2.0, B), `color` (red, B) | exact: 64 LEDs, LED (k, j) between row k and column j | VF @ IF |
| `ws2812` (addressable RGB LED) | `ws2812b` (default, pkg 5050-4), `sk6812_rgbw` (32 bits) | VDD, DOUT, GND, DIN | `i_led` (12e-3, B, per colour at 255), `t_th` (0.6e-6, A: a high time > t_th is a 1), `t_reset` (50e-6, A), `idd` (1e-3, A) | behavioural protocol: decodes DIN high times into bits, keeps the first 24 (GRB) / 32 bits, passes the rest on to DOUT with regenerated timing, latches after a low longer than t_reset; supply current idd + Σ colour·i_led/255; the symbol shows the latched colour | T0H / T1H / TRESET, LED current |
| `photodiode` | `pin` (default, BPW34), `ir` (IR-filtered), `uv` | anode, cathode (two-pin) | `s_lux` (5e-8, B, A/lx), `lux` (100, B, live), `i_dark` (2e-9, Q), `cj0` (70e-12, Q), `link` (–, A) | exact diode (is from i_dark) plus photocurrent s_lux·lux_total from cathode to anode (§0.3 optical input), junction capacitance cj(V) | light current @ illuminance or responsivity (A/W), dark current, capacitance |
| `phototr` (phototransistor) | `2pin` (default: collector, emitter), `3pin` (adds base) | collector, emitter [, base] | `s_lux` (1e-6, B, A/lx at VCE 5 V), `lux` (100, B, live), `bf` (500, A), `i_dark` (1e-7, Q), `tr` (15e-6, Q), `link` (–, A) | NPN with base photocurrent s_lux·lux_total/bf, low-pass tr | light current IL @ Ee or lux, dark current, VCE(sat), tr / tf |
| `ldr` (CdS photoresistor, GL5528) | – | a, b (two-pin) | `r10` (15e3, B, at 10 lx), `gamma` (0.7, B), `r_dark` (1e6, Q), `lux` (100, B, live), `t_rise` (20e-3, A), `t_fall` (30e-3, A), `link` (–, A) | behavioural resistor: R = min(r_dark, r10·(lux_total/10)^−gamma); log R follows with a first-order lag (t_fall when darkening) | R @ 10 lx, gamma, dark resistance, response time |
| `solar` (solar cell / panel) | – | +, − (two-pin, vertical) | `isc` (0.1, B, at 1000 W/m²), `voc` (0.6, B, per cell), `cells` (1, B), `g` (1000, B, W/m², live; with a link: lux/120), `rs` (0.1, A), `rsh` (1e3, A), `n` (1.3, A) | exact single-diode model: photocurrent isc·g/1000, one diode per cell (I0 from voc), rs, rsh | Isc, Voc, Pmax / Vmp / Imp, cells |
| `irrx` (IR receiver module, TSOP38238 / VS1838B) | – | OUT, GND, VS (pkg order) | `f0` (38e3, B), `carrier` (0, B, live: an f0 carrier is received), `link` (–, B: IR LED part id), `i_th` (1e-3, A: emitter current that counts as light), `n_min` (10, A, carrier cycles to detect), `t_gap` (300e-6, A), `code` (none, A: NEC code received at t = 10 ms, for stand-alone tests) | behavioural: active-low output (open collector with a 30 kΩ pull-up), low n_min / f0 after a carrier starts (live `carrier`, the `code` frame, or the linked emitter keyed within ±10 % of f0 above i_th; unmodulated light is ignored); released t_gap after the carrier stops | carrier frequency, supply range, output type |
| `lamp` | `lamp` (default, incandescent), `neon` | a, b (two-pin) | lamp: `v_rated` (12, B), `p_rated` (5, B), `tau` (0.05, A, filament); neon: `v_strike` (90, B), `v_maint` (60, B), `i_rated` (1e-3, A) | lamp: tungsten R(T) ∝ T^1.215 (R_cold ≈ R_hot/14 at 300 K against 2700 K rated) with a radiative thermal node, so it shows inrush; `tau` is the filament's time constant at the rated point, and since the loss is radiation (T⁴) it cools (T_hot/T)³ times slower near room temperature: a lamp that was hot takes seconds to tens of seconds to come back to its cold resistance (a lamp-stabilised Wien bridge driven to the rails stays below a gain of 3 that long); neon: off until \|v\| > v_strike, then v_maint + (\|v\| − v_maint)·ron until \|i\| < 10 µA; glow | rated V and W, or V and mA |
| `display` (display modules) | `hd44780` (16 pins: VSS, VDD, V0, RS, RW, E, D0 … D7, A, K), `oled_i2c` (GND, VCC, SCL, SDA), `oled_spi` (GND, VCC, D0, D1, RES, DC, CS), `tft_spi` (VCC, GND, CS, RESET, DC, SDI, SCK, LED, SDO), `epaper` (VCC, GND, DIN, CLK, CS, DC, RST, BUSY) | per variant (module order) | `idd` (1.5e-3 hd44780, 0.4e-3 OLED, 6e-3 TFT, 0.1e-3 e-paper; B), `vf_bl` (3.1, Q, backlight LED), `addr` (0x3C, A, OLED I2C address), `r_pull` (4.7e3, A, OLED I2C module pull-ups), `t_refresh` (2, A, e-paper refresh time) | behavioural controllers on the pins (Schmitt inputs located at their edges): hd44780: 40 k pull-ups on RS, RW, D0-D7, 8- or 4-bit writes latched on E falling, the instruction set with its execution times (37 µs, clear / home 1.52 ms; writes while busy are lost, W_TIMING), busy-flag / data reads, 2-line DDRAM and display shift, V0 loads 10 k to VDD, contrast from VDD − V0, readouts c0..c31 (the visible text, drawn on the symbol); oled: SSD1306 over I2C (address, ACK, Co / D/C control bytes) or 4-wire SPI, commands with their arguments, page / horizontal / vertical addressing, supply idd + 0.5 mA + 22 mA × lit × contrast with display and charge pump on; tft: ILI9341 sleep / display on, CASET / PASET / RAMWR RGB565 frame buffer (readouts mean r, g, b, pixels), backlight LEDs behind 10 Ω on LED; epaper: BUSY high 2 ms after RST, 10 ms after 0x12 and t_refresh after 0x20, RAM from 0x24 shown at each refresh (readout black), deep sleep 0x10; exact backlight LED on A–K | supply current, backlight VF / IF, bus timing |

## B7. Sensors (additions)

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `hall` | `switch` (default, unipolar, A3144 / SS441), `latch` (bipolar, US1881 / SS41), `omni` (\|B\|, AH180), `linear` (SS49E / A1324, analog out) | VCC, GND, OUT (pkg TO-92S order) | `b` (0, B, mT, live), `bop` (10, B, mT), `brp` (7, B, mT; latch −bop), `sens` (14, B, mV/mT, linear), `icc` (4e-3, Q), `od` (1, A: open-drain out; omni push-pull 0) | behavioural: digital output low (on) when B ≥ bop, released when B ≤ brp (latch: on at +bop, off at −bop); linear: out = VCC/2 + sens·B, ratiometric, clamped to 0.2 … VCC − 0.2 | BOP, BRP, sensitivity, quiescent output, supply current, output type |
| `asensor` (generic analog-output sensor) | `temp` (default; LM35 / TMP36 / MCP9700), `pressure` (MPX5010), `humidity` (HIH-4000), `light` (TEMT6000-style), `accel` (ADXL335, one axis), `generic` | VCC, GND, OUT (fn; package orders in PINOUTS.md) | `x` (25, B, the measurand, live; unit per variant: °C, kPa, %RH, lx, g, –), `sens` (0.01, B, V per unit), `offset` (0, B, V at x = 0; TMP36 0.5), `ratiometric` (0, Q; 1 = output scales with VCC/vcc_ref), `vcc_ref` (5, A), `rout` (100, A), `icc` (60e-6, Q), `tau` (0, A, response) | behavioural: out = clamp(offset + sens·x, 0.02, VCC − 0.02) (× VCC/vcc_ref if ratiometric) through rout, first-order lag tau; draws icc | sensitivity (mV per unit), output at a reference point, range, supply current |
| `bridge_sensor` (load cell, pressure bridge, Wheatstone sensor) | `loadcell` (default), `pressure` | exc+, exc−, out+, out− | `r_bridge` (350, B), `sens` (2, B, mV/V at full scale), `x` (0, B, fraction of full scale, live), `zero` (0, A, mV/V) | exact: four resistors r_bridge·(1 ± δ), δ = (sens·x + zero)·1e-3 | rated output (mV/V), input / output resistance, capacity |
| `gas` (MQ-series heated metal-oxide sensor) | `mq2` (default), `mq135`, `mq7` | h1, h2, a, b | `r_h` (33, B, heater), `ppm` (100, B, live), `r0`, `ppm0`, `k` (per variant from the datasheet curve, Q / A: mq2 (LPG) 10 kΩ at 574 ppm, k 0.45; mq135 (CO2) 76.6 kΩ at 117 ppm, k 0.361; mq7 (CO) 10 kΩ at 99 ppm, k 0.659), `tau_heat` (30, A, s) | behavioural: heater is an exact R; the sensing R between a and b = r0·(ppm/ppm0)^−k once the heater has warmed up (thermal node; a cold sensor reads high R) | heater voltage / resistance, Rs in clean air, sensitivity curve |
| `mic` | `electret` (default, 2-pin: out (drain), gnd), `mems_analog` (VDD, GND, OUT), `mems_pdm` (VDD, GND, CLK, DATA, LR) | per variant | `sens` (−42, B, dBV/Pa), `spl` (94, B, dB SPL test tone), `tone_f` (1e3, B), `i_d` (0.5e-3, Q, electret drain current), `sens_dbfs` (−26, A, PDM only: level of the 1 kHz tone in dBFS at 94 dB SPL), `vbias` (0.9, A, MEMS output bias) | electret: JFET current source i_d + v_sound / 2.2 kΩ (needs the external load resistor; into the datasheet's 2.2 kΩ the output is the rated sensitivity); mems_analog: out = vbias + v_sound through 200 Ω; v_sound = 10^(sens/20)·10^((spl − 94)/20)·√2·sin(2π·tone_f·t) | sensitivity, SNR (info), current consumption |
| `touch` (TTP223 capacitive touch IC) | `ttp223` (pkg SOT-23-6) | Q, VSS, I, AHLB, VDD, TOG | `touch` (0, B, clickable), `t_resp` (60e-3, A) | behavioural: touch state from the click (the pad pin I loads 10 pF); Q push-pull; AHLB low = active-high output; TOG high = toggle mode | output modes, response time |
| `pir` (PIR motion module, HC-SR501 / AM312) | – | VCC, OUT, GND | `motion` (0, B, clickable), `t_hold` (2, B, s), `icc` (65e-6, A) | behavioural: OUT = 3.3 V push-pull while motion is on and for t_hold after; high comes from the module's 3.3 V regulator: VCC − 0.2 V below VCC 3.5 V, 0 V with no supply | hold time, supply |
| `ultrasonic` (HC-SR04 module) | – | VCC, TRIG, ECHO, GND | `dist` (0.5, B, m, live), `icc` (2e-3, A) | behavioural: a TRIG high of ≥ 10 µs starts a burst; 0.25 ms later ECHO goes high for 2·dist/(343 m/s) | – |

Thermal, optical and position sensors in section A (`ntc`, `ptc`, `rtd`, `tcouple`, `encoder`) and B6 (`ldr`, `photodiode`, `phototr`) complete the group.

## B8. Logic and digital

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `gate` (single gate unit, IEEE shape, any input count) | `and2` `and3` `and4` `and8`, `nand2` `nand3` `nand4` `nand8`, `or2` `or3` `or4` `or8`, `nor2` `nor3` `nor4` `nor8`, `xor2`, `xnor2`, `buf`, `inv`, `buf_st`, `inv_st` (Schmitt), `tri_buf`, `tri_inv` (oe active low), truth-table units `lut<NI>x<NO>` (a table measured from a vendor part); each also with suffix `_p` = explicit supply pins | in1 … inN, out (buf / inv: in, out; tri: in, oe, out); `_p` appends VCC, GND | `family` (hc, B), `tpd` (from family, Q), `vcc` (5, B, only without `_p`), `od` (0, A, open drain) | behavioural per §0.5: din → logic → dout after tpd. Without `_p` the supply is the internal `vcc` (like the basic DEVICES.md gates); with `_p` the output stage is powered from the VCC / GND pins | family, VCC range, tpd, output current, thresholds |

| `logic` (whole 74xx / 4000-series package as an IC box, pins in **package order**) | `00` `02` `04` `08` `14` `32` `86` `125` `74` `138` `151` `157` `161` `164` `165` `244` `245` `573` `574` `595` `123` `4017` `4040` `4060` `4511` `1g00` `1g04` `1g08` `1g14` `1g32` `1g86` `1g125` | see "Logic package pin orders" below | `family` (hc, B; 4xxx parts default cd4000), `tpd` (Q) | behavioural function per the standard truth tables, powered from the package VCC / GND (VDD / VSS) pins | family, VCC range, tpd, IOH / IOL |
| `lvlshift` (level translators) | `1t45` (pkg SOT-23-6: VCCA, GND, A, B, DIR, VCCB), `2t45` (pkg SN74LVC2T45: VCCA, A1, A2, GND, DIR, B2, B1, VCCB), `txs2` (VCCA, VCCB, OE, GND, A1, A2, B1, B2), `txs8` (VCCA, VCCB, OE, GND, A1 … A8, B1 … B8) | per variant | `tpd` (5e-9, Q), `r_pu` (10e3, A, txs internal pull-ups), `family` (lvc, A) | 1t45 / 2t45: direction-controlled buffers (DIR high = A → B), each side powered by its own VCC; txs: auto-direction, each side has r_pu to its own VCC, whichever side is pulled low pulls the other side low through a pass FET (gate at VCCA), rising edges are sped up by one-shots (20 Ω source for 30 ns); OE low = high-Z | VCCA / VCCB range, data rate, tpd |

Sequential `gate` variants (used by the live-view equivalents of vendor flip-flops and latches, `bspice models equiv`; they have no library symbol): `ff_d` (pins d, clk), `ff_jk` (j, k, clk), `ff_jk2` / `ff_jk3` (j, j2, [j3], k, k2, [k3], clk: several J and K inputs, each ANDed) and `latch_d` (d, en), each followed by the optional suffixes `_s` (pin `set`), `_r` (pin `rst`), `_oe` (pin `oe`, outputs released while it is high), `_nq` (no `qn` output) and `_p` (VCC, GND last), in that order; then the outputs `q` and `qn`. Parameters besides those of `gate`: `neg` (1 = falling clock edge; latch transparent while `en` is low), `slow` (1 = set / reset active low), `jinv` / `kinv` (1 = J / K inverted), `jmask` / `kmask` (bit i = J / K input i inverted, for `ff_jk2` / `ff_jk3`). Set and reset together make both outputs high and keep the stored bit. A subcircuit whose `equiv.type` is `multi` runs several such units, each with its own `pins` map into the subcircuit's pins (`equiv.units`): a register or a dual flip-flop with a shared clock. With `equiv.nodes` = k the package has k internal nodes of its own: a unit pin `n + j` of an `n`-pin subcircuit is internal node j (the live-view equivalents of vendor diode networks, a series resistor or package inductance between a diode and a pin; `devices/subckt.rs` `Equiv::network`, the JS engine's `j6/subckt.ts` the same).

Counter and shift-register `gate` variants (live-view equivalents of vendor counters and shift registers, no library symbol): `cnt<N>` (N = 1 to 16 bits) with the optional suffixes `_dn` (second clock `dn`: `clk` counts up, `dn` counts down, the other clock must be high), `_ud` (direction pin `ud`, 1 = up), `_en` / `_en2` (count enables `en`, `en2`, all must enable), `_clr` (pin `clr`), `_ld` (pin `ld` and data pins `d0 ..`) and `_p` (VCC, GND last); pins in the order `clk dn ud en en2 clr ld d0.. q0..q<N-1>`. Parameters: `neg` (1 = falling clock edge), `mod` (modulus, default 2^N; 10 = decade), `inv` (mask over `ud en en2 clr ld`, bit 0 first: 1 = pin inverted, so 1 on `clr` makes it active low), `sclr` / `sld` (1 = clear / load act on the clock edge, else asynchronous: a load holds the counter at the data while it is active). Clear has priority over load, load over counting; a down count from 0 wraps to `mod` - 1. `sr<N>` (N = 2 to 32 stages) with `_ser2` (second serial input ANDed with `ser`), `_sl` (left serial input), `_m2` (mode pins `s0 s1`: 00 hold, 01 shift right, 10 shift left, 11 load), `_en` (clock inhibit, enabled when high), `_clr`, `_ld`, `_last` (only `q` and `qn` of the last stage) and `_p`; pins `clk en ser ser2 sl s0 s1 clr ld d0.. q0..` (with `_last`: `q qn`). Parameters `neg`, `inv` (bit 0 `en`, 1 `clr`, 2 `ld`), `sclr`, `sld`. A right shift moves stage k into stage k + 1 and `ser` into stage 0 (`q0`).

Round 7 additions to the counter and shift-register variants (74595 / 594 / 4094 / 597 / 195 / 199 / 166 / 4017): `cnt<N>_dec<M>` makes the outputs decoded: M outputs `q0 .. q<M-1>`, exactly one high (the count; N counter bits, `mod` defaults to M: 4017 is `cnt4_dec10_en_clr`, 4022 `cnt3_dec8_en_clr`). `sr<N>` gets `_lat` (output storage register: the outputs `q0 ..` are a register behind the shift register, clocked by pin `lclk`; the shift register itself is visible only through `qs`), `_lclr` (own clear `lclr` for the storage register, 594), `_oe` (output enable `oe` for the storage register, outputs released while disabled), `_qs` (serial output `qs` after the stage outputs: the last stage, ahead of the storage register), `_il` (input storage register for the parallel data, clocked by `lclk`, with `_last` and `_ld`: 597, the load takes the register, not the pins) and `_jk` (the first stage is a JK flip-flop: `ser` = J, pin `kb` = K-bar: 195 / 199). Pins in the order `clk en ser ser2 sl kb s0 s1 clr ld lclk lclr oe d0.. q0.. qs`. `inv` bits 3 `lclr`, 4 `oe`, 5 `kb` (the pin is K, not K-bar), 6 `lclk` (active low / falling edge). Parameters `lpost` (a storage clock together with a shift clock stores the shifted value; default: the value before the shift), `ltrans` (the storage register follows while its clock is active: 4094 strobe, 597-7 latch enable) and `inhl` (the clock inhibit does not stop a parallel load: 166).

Existing digital types (`not`, `and`, `or`, `nand`, `nor`, `xor`, `dff`, `counter4`) stay as in DEVICES.md.

### Logic package pin orders (`logic` variants)

Pin k in the list is package pin k (DIP / SOIC / TSSOP). Active-low names have an `n` prefix.

| variant | function | pins 1 … N |
|---|---|---|
| `00` | quad 2-input NAND | 1A, 1B, 1Y, 2A, 2B, 2Y, GND, 3Y, 3A, 3B, 4Y, 4A, 4B, VCC |
| `08` / `32` / `86` | quad 2-input AND / OR / XOR | as `00` |
| `02` | quad 2-input NOR | 1Y, 1A, 1B, 2Y, 2A, 2B, GND, 3A, 3B, 3Y, 4A, 4B, 4Y, VCC |
| `04` / `14` | hex inverter / hex Schmitt inverter | 1A, 1Y, 2A, 2Y, 3A, 3Y, GND, 4Y, 4A, 5Y, 5A, 6Y, 6A, VCC |
| `125` | quad tri-state buffer (nOE) | 1nOE, 1A, 1Y, 2nOE, 2A, 2Y, GND, 3Y, 3A, 3nOE, 4Y, 4A, 4nOE, VCC |
| `74` | dual D flip-flop with preset and clear | 1nCLR, 1D, 1CLK, 1nPRE, 1Q, 1nQ, GND, 2nQ, 2Q, 2nPRE, 2CLK, 2D, 2nCLR, VCC |
| `138` | 3-to-8 decoder | A, B, C, nG2A, nG2B, G1, nY7, GND, nY6, nY5, nY4, nY3, nY2, nY1, nY0, VCC |
| `151` | 8-to-1 multiplexer | D3, D2, D1, D0, Y, nW, nG, GND, C, B, A, D7, D6, D5, D4, VCC |
| `157` | quad 2-to-1 multiplexer | S, 1A, 1B, 1Y, 2A, 2B, 2Y, GND, 3Y, 3B, 3A, 4Y, 4B, 4A, nG, VCC |
| `161` | 4-bit synchronous counter | nCLR, CLK, A, B, C, D, ENP, GND, nLOAD, ENT, QD, QC, QB, QA, RCO, VCC |
| `164` | 8-bit SIPO shift register | A, B, QA, QB, QC, QD, GND, CLK, nCLR, QE, QF, QG, QH, VCC |
| `165` | 8-bit PISO shift register | SH_nLD, CLK, E, F, G, H, nQH, GND, QH, SER, A, B, C, D, CLK_INH, VCC |
| `244` | octal buffer, two nOE | 1nOE, 1A1, 2Y4, 1A2, 2Y3, 1A3, 2Y2, 1A4, 2Y1, GND, 2A1, 1Y4, 2A2, 1Y3, 2A3, 1Y2, 2A4, 1Y1, 2nOE, VCC |
| `245` | octal bus transceiver | DIR, A1, A2, A3, A4, A5, A6, A7, A8, GND, B8, B7, B6, B5, B4, B3, B2, B1, nOE, VCC |
| `573` | octal transparent latch | nOE, D1, D2, D3, D4, D5, D6, D7, D8, GND, LE, Q8, Q7, Q6, Q5, Q4, Q3, Q2, Q1, VCC |
| `574` | octal D flip-flop | nOE, D1, D2, D3, D4, D5, D6, D7, D8, GND, CLK, Q8, Q7, Q6, Q5, Q4, Q3, Q2, Q1, VCC |
| `595` | 8-bit shift register with output latch | QB, QC, QD, QE, QF, QG, QH, GND, QH', nSRCLR, SRCLK, RCLK, nOE, SER, QA, VCC |
| `123` | dual retriggerable monostable | 1nA, 1B, 1nCLR, 1nQ, 2Q, 2CEXT, 2REXT, GND, 2nA, 2B, 2nCLR, 2nQ, 1Q, 1CEXT, 1REXT, VCC |
| `4017` | decade counter / divider | Q5, Q1, Q0, Q2, Q6, Q7, Q3, VSS, Q8, Q4, Q9, CO, CLK_INH, CLK, RST, VDD |
| `4040` | 12-stage ripple counter | Q12, Q6, Q5, Q7, Q4, Q3, Q2, VSS, Q1, CLK, RST, Q9, Q8, Q10, Q11, VDD |
| `4060` | 14-stage counter with oscillator | Q12, Q13, Q14, Q6, Q5, Q7, Q4, VSS, PHO, PHOB, PHI, RST, Q9, Q8, Q10, VDD |
| `4511` | BCD to 7-segment latch / decoder / driver | B, C, nLT, nBL, LE, D, A, VSS, e, d, c, b, a, g, f, VDD |
| `1g00` / `1g08` / `1g32` / `1g86` | single gate, SOT-23-5 | A, B, GND, Y, VCC |
| `1g04` / `1g14` | single inverter, SOT-23-5 | NC, A, GND, Y, VCC |
| `1g125` | single tri-state buffer, SOT-23-5 | nOE, A, GND, Y, VCC |

Behaviour notes:

- `595`: shifts SER on SRCLK rising and copies the shift stage to the output latch on RCLK rising; nSRCLR clears the shift stage; nOE tri-states QA … QH (QH' is always driven).
- `165`: loads A … H while SH_nLD is low and shifts on CLK rising when CLK_INH is low; QH = last stage.
- `161`: counts on CLK rising when ENP = ENT = 1; RCO = ENT·(Q = 15); nLOAD is synchronous, nCLR asynchronous.
- `123`: the engine charges the real external CEXT through REXT and compares it with a threshold, so the pulse width (≈ 0.45·REXT·CEXT for HC, CEXT > 1 nF) follows the actual parts.
- `4060`: PHI → inverter → PHOB → inverter → PHO are real gates, so RC and crystal oscillators built from external parts oscillate.
- `4511`: latches the BCD input while LE is low and holds it when LE goes high; it blanks codes above 9, nLT lights every segment and nBL blanks the display. Outputs source up to 25 mA (rout_h 80 Ω at 5 V).

## B9. Interface

| type | variants | pins | params (default, tier) | physics | Quick fields |
|---|---|---|---|---|---|
| `rs485` (half-duplex transceiver, MAX485 / SP3485 / THVD1450) | – | RO, nRE, DE, DI, GND, A, B, VCC (pkg SOIC-8) | `vod` (2.0, B, differential output into 54 Ω: the source behind the two `rout` is vod·(54 + 2·rout)/54), `rout` (25, A), `vth` (0.2, Q, receiver threshold), `rin` (12e3, A, one unit load), `tpd` (50e-9, Q), `failsafe` (0, A) | behavioural: with DE high the driver sets A = VCC/2 ± vod/2 (per DI) through rout, otherwise high-Z; receiver: RO = (V(A) − V(B) > vth) while nRE is low (failsafe: an open line reads 1), otherwise high-Z; input bias network rin to VCC/2 | VOD, receiver threshold, input resistance, data rate |
| `can` (CAN transceiver) | `5v` (default, TJA1050 / MCP2551: TXD, GND, VCC, RXD, VREF, CANL, CANH, S), `3v3` (SN65HVD230: D, GND, VCC, R, VREF, CANL, CANH, RS) | per variant (pkg SOIC-8) | `v_dom` (2.0, B, CANH − CANL dominant into 60 Ω: the source behind the two 25 Ω lines is v_dom·110/60), `rin` (25e3, A), `vth` (0.7, Q), `tpd` (100e-9, Q) | behavioural: TXD low → dominant (CANH 3.5 V, CANL 1.5 V through 25 Ω); TXD high → recessive (both at 2.5 V through rin); RXD low while V(CANH) − V(CANL) > vth; S / RS high = standby / silent | dominant VOD, recessive voltage, threshold, loop delay |
| `rs232` (MAX232 / MAX3232 dual driver / receiver with charge pump) | `max232` (default, 5 V), `max3232` (3–5.5 V) | C1+, V+, C1−, C2+, C2−, V−, T2OUT, R2IN, R2OUT, T2IN, T1IN, R1OUT, R1IN, T1OUT, GND, VCC (pkg 16) | `v_pump` (2·VCC − 1, A), `rout_pump` (200, A), `rin` (5e3, A), `vth` (1.3, Q) | behavioural: V+ and V− follow ±v_pump (needs the four external pump capacitors; without them V± sag and a W is raised); drivers invert TIN to ±(V± − 1 V) through 300 Ω; receivers invert RIN (threshold vth, hysteresis 0.5 V, rin to GND) to CMOS levels | supply, output swing, data rate |
| `isolator` (digital isolator, ISO7721 / CA-IS3721 / Si86xx; I2C isolator ISO1540) | `2ch` (default; VCC1, INA, INB, GND1, GND2, OUTB, OUTA, VCC2; pkg SOIC-8), `4ch` (VCC1, GND1, INA, INB, INC, IND, EN2, GND2, OUTD, OUTC, OUTB, OUTA, VCC2), `i2c` (VCC1, SDA1, SCL1, GND1, GND2, SCL2, SDA2, VCC2) | per variant | `tpd` (10e-9, Q), `fail_high` (1, A), `icc` (1.5e-3, A, per side) | behavioural: side-2 outputs follow side-1 inputs after tpd, each side powered by its own VCC / GND; no galvanic path (≥ 1e12 Ω plus 1 pF across the barrier); i2c: bidirectional open drain with the ISO1540 low-level offset | channels and directions, tpd, supply |
| `chip` (IC: memories, I2C / SPI sensors, USB-UART bridges, RTCs, codecs, Ethernet PHYs, RF transceivers, FPGAs) | `eeprom` (24Cxx SOIC-8: A0, A1, A2, VSS, SDA, SCL, WP, VCC), `spi_flash` (W25Qxx SOIC-8: nCS, DO, nWP, GND, DI, CLK, nHOLD, VCC), `i2c_dev` (VDD, GND, SCL, SDA, INT, ADDR), `spi_dev` (VDD, GND, SCK, MOSI, MISO, CS, INT), `usb_uart` (CH340C SOP-16: GND, TXD, RXD, V3, UD+, UD−, NC1, NC2, CTS, DSR, RI, DCD, DTR, RTS, R232, VCC), `rtc` (DS3231-class: 32K, VCC, INT, RST, GND, VBAT, SDA, SCL), `generic` (pins from `pinout`) | per variant, or `pinout` ("name:side …", as `subckt`) | `idd` (1e-3, B), `title` (B), `pinout` (A), `pullups` ("", A: names of pins with internal 50 kΩ pull-ups); `i2c_dev` / `spi_dev`: `addr` (72 = 0x48, B, I2C), `regs` ("", B), `ro` ("", A), `size` (256 I2C / 128 SPI, A), `value` (0, B, live), `scale` (1, A), `value_reg` (unset = none, B), `value_bytes` (2, A), `int_above` (unset = never, A), `cpol` / `cpha` (0, A, SPI) | `eeprom`, `spi_flash`, `rtc` are functional (chip_mem.rs): `eeprom` = 24C02 I2C target at 0x50 + A2 A1 A0 (256 bytes, 8-byte page write, 5 ms write cycle NACKing its address, sequential read, WP high ignores writes); `spi_flash` = W25Q16-like mode-0 target (0x9F JEDEC ID EF 40 15, 0x03 read, 0x06 / 0x04 write enable / disable, 0x05 status BUSY / WEL, 0x02 page program 1 -> 0 with page wrap and 0.7 ms busy, 0x20 4 kB sector erase 45 ms; DO driven only while outputting); `rtc` = DS1307 time registers at 0x68 (BCD seconds, minutes, hours 24 h, day, date, month, year counting sim time; CH, bit 7 of the seconds, is set at power-up: writing the seconds starts the clock; RAM 0x08-0x3F; readouts seconds, minutes, hours); SDA open drain 50 Ω, thresholds 0.3 / 0.7 VCC. `usb_uart` is functional (chip_uart.rs), a CH340C / CP2102-class bridge whose USB side is the Console: TXD idles high and sends 8N1 frames at `baud` (push-pull from VCC, 50 Ω); RXD (50 kΩ pull-up, thresholds 0.3 / 0.4 VCC) is sampled mid-bit and the bytes it receives appear in the Console as lines (LF ends a line, CR is dropped, a partial line shows after 5 idle byte times, other control bytes as \xNN); `send` text (escapes \n \r \t \xNN) goes out on TXD at `send_at` and again whenever it changes while running; text typed in the Console input (shown when the circuit has a bridge) is sent with the `eol` ending; DTR# / RTS# are outputs, high until `dtr` / `rts` = 1 drives them low; CTS# / DSR# / RI# / DCD# have 50 kΩ pull-ups, and with `flow` = 1 TXD waits while CTS# is high; V3 is the internal 3.3 V regulator output when VCC is 5 V (decouple it; tie it to VCC at 3.3 V); below 2.5 V VCC nothing is sent or received; a low stop bit on RXD warns W_UART (baud mismatch); readouts rx_bytes, tx_bytes, tx_queued. Its parameters: `baud` (115200, B), `send` (empty, B), `send_at` (1e-3, A), `eol` (lf, A: lf, cr, crlf, none), `dtr` / `rts` (0, B), `flow` (0, A). `i2c_dev` and `spi_dev` are configurable register-map targets (chip_reg.rs): `regs` gives initial values as register=value pairs ("0x00=0x12 0x01=0x34", hex or decimal; unlisted registers are 0), `ro` lists read-only registers ("0x00 0x10-0x13": writes acknowledged and ignored), `size` registers (the pointer auto-increments and wraps there); a live reading `value` × `scale`, rounded (two's complement when negative), sits big-endian in `value_bytes` (1 or 2) read-only registers from `value_reg` and changes in place while running; INT is open drain, low while `value` ≥ `int_above`. `i2c_dev` is an I2C target at `addr` (ADDR high: `addr` + 1) that ACKs its address and NACKs every other: a write's first data byte sets the register pointer, the next bytes are written from it; a read returns the registers from the pointer (write the pointer, repeated START or STOP, read, as most sensors); SDA open drain 50 Ω (the bus needs pull-ups); it does not answer below VDD 1 V. `spi_dev` is an SPI target, CS active low, mode `cpol` / `cpha` (0 / 0 = mode 0): the first byte after CS falls is the command, bit 7 = 1 reads and 0 writes, bits 6..0 the first register; then data in (write) or out (read) with auto-increment; MISO is push-pull from VDD (50 Ω) while CS is low (0x00 during the command byte) and high impedance while CS is high, so several devices share MISO. Both: thresholds 0.3 / 0.7 VDD; readouts idd, vdd, ptr (register pointer) and reg_XX for registers 0x00..0x0F plus every listed one. `generic` is a generic IC box with documented behaviour: supply pins (names matching VCC, VDD, V3, VBAT, AVDD, DVDD, VIN, V+) draw idd to the ground pins (GND, VSS, AGND, DGND, V−); every other pin is a high-impedance input (ESD clamps to the supply / ground pin, 1 GΩ leak) with optional `pullups`; no W_NO_MODEL. Its inside can be drawn: double-click it (or right-click > Edit subcircuit) and it becomes a hierarchical sheet in place, one sheet pin per pin on the same grid point, a port per pin inside, opened in its own "↳" tab, as a blank Subcircuit / IC | supply current; i2c_dev / spi_dev: register contents |
| `mcu` (microcontroller, pin level, optional firmware) | `generic` (default, pins from the program's `pin` / `bus` declarations, else `pinout`); presets `atmega328p_tqfp32`, `attiny85_dip8`, `stm32f103c8_lqfp48` (more presets: importers pass `pinout`) | per preset or `pinout` | `gpio` ("PB0=out1 PB1=pwm:1000:0.25 PA0=in_pu" or {"PB0": "out1"}, B: pin modes in, in_pu, in_pd, out0, out1, od0, od1, pwm:<Hz>:<duty>), `pinmap` ({"PA0": "ain0", "PB1": "out0", …}, B), `code` ("", B: a program in the MCU language, docs/MCU_PERIPHERALS.md; or Rhai as `ctrl` with `pinmap`), `lang` ("auto", B: `auto`, `mcu` or `rhai`, the language of `code`; auto reads the code with comments and strings left out), `vdd` (3.3, A), `idd` (10e-3, B), `fs` (1e5, A), `rout` (25, A), `tr` (10e-9, A), `vbor` (1.8, A), `r_pull` (40e3, A), `tick` (1e-3, A: a `loop` pass that lets no time pass lasts this long), `rdac` (100, A: DAC output resistance), `imax` (25e-3, A: pin current that warns) | behavioural: supply pins draw idd (shared over the VDD pins; analog supplies 5 %, VBAT 1e-4); every IO has ESD clamps and a 1 GΩ leak and follows its `gpio` mode (unset: input, as after reset): Schmitt inputs (0.6 / 0.4 VDD) on the logic analyzer, 40 k pull-ups / downs, push-pull outputs from the MCU's own VDD pin behind rout, open drain, PWM on exact edges (readout <pin>_duty); below vbor or with NRST / RESET low (40 k pull-up) the outputs are released; with `code` + `pinmap` the `ctrl` engine drives the mapped pins (ain k inputs, out k push-pull, rout 25 Ω) and the rest keep their `gpio` modes; a program in the MCU language (no `fn`) runs instead with GPIO, ADC, DAC, PWM, UART, I2C, SPI and CAN at the pins (docs/MCU_PERIPHERALS.md; warnings W_MCU_PIN, W_MCU_BUS) | supply current, VDD range, IO drive |

The analog switches and multiplexers (`amux`) are in section A6.

## B10. Timing (additions)

| type | variants | pins | params (default, tier) | physics |
|---|---|---|---|---|
| `timer555` (existing) | – | – | adds `family` (`bipolar` NE555, `cmos` TLC555 / LMC555 with lower iq and rail-to-rail output, A) | DEVICES.md |
| `timer556` | – | DIS1, THR1, CTRL1, RST1, OUT1, TRIG1, GND, TRIG2, OUT2, RST2, CTRL2, THR2, DIS2, VCC (pkg 14) | as timer555 | two independent 555 cores on one supply |

Crystals, resonators and oscillator modules are in sections A14–A16.

## B11. Mixed-signal (additions)

| type | variants | pins | params (default, tier) | physics |
|---|---|---|---|---|
| `digipot` | `updown` (default, X9C103-class pkg DIP-8: nINC, U_nD, VH, VSS, VW, VL, nCS, VCC), `spi` (MCP4131 pkg: nCS, SCK, SDI_SDO, VSS, P0A, P0W, P0B, VDD), `i2c` (MCP4017-class: VDD, VSS, SCL, SDA, W, B) | per variant | `r` (10e3, B), `steps` (100 updown / 129 spi, B), `code` (50, B, wiper position, live), `r_w` (75, A, wiper resistance) | exact resistors (a pot with steps), wiper position from `code`; updown decodes nINC falling edges while nCS is low (U_nD high = up) and stores on nCS rising; spi decodes the 16-bit "write wiper 0" command; i2c (MCP4017 rheostat W–B, `steps` 128 by default) is a bit-level I2C target at `addr` (47 = 0101111, A): a write sets the wiper from the data byte (7 bits), a read returns it, the target ACKs by pulling SDA low through 100 Ω |

The existing blocks (`adc`, `dac`, `sh`, `vco`, `pfd`, `divider`, `pid`, `filter`, `fsm`, `lut`, `deadtime`) stay as in DEVICES.md. Real ADC / DAC ICs (ADS1115, MCP4725, MCP3008) map to `chip`, with the `adc` / `dac` block as optional behaviour (`behaviour: "adc"`, channels from the pinout).

## B12. Connectors, mechanical and board items (pass-through)

Every type in this group is **pass-through**: no element, each pin is a plain net node. These pins never raise E_UNCONNECTED_PIN (an unwired connector pin is normal) and never count as a DC path. **Mating:** connectors with the same non-empty `mate` param are joined pin by pin (pin k ↔ pin k, or as `mate_map` "1:2 2:1 …" says). This models a cable or a board-to-board link, with an optional `r_contact` (0 = ideal join).

| type | variants | pins | params |
|---|---|---|---|
| `conn` | `1xN` (default: header, socket, JST, screw terminal, FPC, pogo; `n` 1–40), `2xN` (IDC / box header, odd pins left and even right; `n` rows 1–40), `usb_c` (USB 2.0 receptacle: VBUS, GND, CC1, CC2, D+, D-, SBU1, SBU2, SHIELD), `usb_micro` (VBUS, D-, D+, ID, GND, SHIELD), `usb_a` (VBUS, D-, D+, GND, SHIELD), `barrel` (TIP, SLEEVE, SW), `trs` (T, R, S), `trs_sw` (T, R, S, TN, RN), `rj45` (1 … 8, SHIELD), `sma` (SIG, GND), `microsd` (DAT2, DAT3, CMD, VDD, CLK, VSS, DAT0, DAT1, CD, SHIELD), `bat_holder` (+, −), `banana` (P) | 1xN: 1 … n · 2xN: 1 … 2n · others as listed | `n` (4, B), `mate` ("", B), `mate_map` (A), `r_contact` (0, A), `title` (A) |
| `tp` (test point) | `pad` (default), `loop` | tp | `label` (A): if set, the test point also acts as a net label |
| `mhole` (mounting hole) | `pad` (default, plated, 1 pin), `np` (non-plated) | pad: mh · np: anchor (non-electrical) | – |
| `fiducial` | `global` (default), `local` | anchor (non-electrical) | – |

`jumper` and `net_tie` are in section B1. The **anchor** pin of `np` mounting holes and fiducials only fixes the part's position on the grid; the netlister and the engine ignore it (no net, no warning).

## B13. RF

| type | variants | pins | params (default, tier) | physics |
|---|---|---|---|---|
| `antenna` | `mono` (default: feed), `dipole` (feed+, feed−), `chip` (feed, gnd), `pcb` (feed, gnd) | per variant | `r_rad` (50, B), `x` (0, A, reactance at f0), `f0` (2.45e9, B) | exact: r_rad (plus an L or C giving x at f0) from feed to gnd (mono: to net 0), a load for RF drive tests |
| `saw` (SAW / ceramic band-pass filter) | – | IN, OUT, GND | `f0` (433.92e6, B), `bw` (1e6, B), `il_db` (2.5, Q), `z0` (50, A) | exact: coupled-resonator second-order band-pass designed from f0, bw and il_db in z0 |
| `balun` | `1:1` (default), `1:2`, `1:4` | UNBAL, GND, BAL+, BAL− | `ratio` (from variant), `lp` (200e-9, A), `k` (0.9999, A) | exact transformer (impedance ratio from the variant: turns ratio √2 for 1:2, 2 for 1:4) |
| `rfamp` (gain block / LNA) | – | IN, OUT, VCC, GND | `gain_db` (15, B, \|S21\| in 50 Ω), `f3db` (3e9, B), `p1db` (15, Q, dBm output), `nf_db` (2, A, info), `icc` (30e-3, Q), `z_in` (50, A), `z_out` (50, A), `vcc_min` (2.7, A) | behavioural: z_in to GND; output a Thevenin source behind z_out sized so \|S21\| = gain_db in a 50 Ω system; single pole at f3db; tanh compression scaled through its describing function so the output into 50 Ω is 1 dB compressed at p1db; gain fades out below 0.8·vcc_min; output current from VCC / to GND |
| `attenuator` | – | IN, OUT, GND | `atten_db` (10, B), `z0` (50, A) | exact pi network |

RF switches map to `amux` `spdt`; RF transceivers and modules map to `chip` / `mcu`.

## B14. Batteries (extends `battery`)

| type | variants | pins | params (default, tier) | physics |
|---|---|---|---|---|
| `battery` (existing), new variants | `liion` (default, 3.7 V nominal), `lifepo4` (3.2 V), `nimh` (1.2 V), `alkaline` (1.5 V, primary), `coin` (CR2032, 3.0 V, primary), `leadacid` (2.0 V per cell), `lipo_pack` | +, − | `capacity_ah` (2, B), `cells` (1, B), `soc` (0.8, B, live), `r` (0.05, Q; coin 15), `r1` (0.02, A), `c1` (2000, A, F), `v` (legacy: overrides the OCV when set) | behavioural: v = OCV(soc)·cells − i·r − v_RC (R1 ∥ C1 transient); soc integrates −i/(3600·capacity_ah); OCV tables per chemistry (Li-ion 3.0 V at 0 % … 4.2 V at 100 %); W_RATING below the cut-off; the legacy params keep the DEVICES.md behaviour |

Supercapacitors are a `cap` variant (B1).

## B16. Transmission lines (`tline`, `tline_diff`)

Controlled-impedance lines: PCB traces, wires and cables with a length, so unmatched terminations reflect
(Γ = (ZL − Z0)/(ZL + Z0)) and long lines delay and attenuate. The **variant is the cross section** and changes the
physics (the exception to the variant rule): `ideal` takes Z0 and the delay directly, every other variant computes
Z0, the effective permittivity, the delay and the per-length R, L, C, G from the geometry the user types. All
lengths in metres (the inspector accepts `3m` = 3 mm, `35u` = 35 µm, `10mil`).

| type | variants | pins | params (default, tier) | physics |
|---|---|---|---|---|
| `tline` (single line) | `ideal` (default), `microstrip`, `stripline`, `cpwg`, `wire`, `pair`, `coax`, `twisted` | A+, A−, B+, B− (A−, B−: the reference conductor) | `len` (1, B; 0.1 for PCB variants), `z0` (50, B, ideal), `vf` (0.66, B, ideal), `td` (0, B, ideal: delay, overrides len / vf), `r` (0, A, ideal: Ω/m), `g` (0, A, ideal: S/m), `w` (3e-3, B), `h` (1.6e-3, B), `t` (35e-6, B), `oz` (none, A: copper weight, overrides t), `s` (0.2e-3, B), `er` (4.5, B), `tand` (0.02, B), `d` (1e-3, B), `awg` (none, A: overrides d), `ins` (0, B), `dout` (2.95e-3, B), `tsh` (0.15e-3, A), `twist` (30, A), `ereff` (none, A), `rho` (1.72e-8, A), `floss` (1e8, A), `nseg` (0, A), `rref` (1e-3, A), `ltra_dc` (0, A: 1 = SPICE `O`/LTRA DC on the ideal variant with `r`, `g = 0`, `rref = 0`) | exact Branin delay sections (ngspice `T`); losses as lumped sections with skin and dielectric cells; exact lossy AC two-port |
| `tline_diff` (coupled pair) | `microstrip` (default, edge coupled), `stripline` (edge coupled), `twisted` (over ground), `wires` (parallel, over ground), `ideal` | A1, A2, B1, B2, refA, refB | `len` (0.1, B), `z0o` (50, B, ideal), `z0e` (70, B, ideal), `vf` (0.5, B, ideal), `vfo` (none, A), `vfe` (none, A), `r` (0, A: Ω/m per conductor), `w` (0.15e-3, B), `s` (0.2e-3, B: edge-to-edge gap; wires: centre spacing), `h` (0.1e-3, B), `t` (35e-6, B), `er` (4.2, B), `tand` (0.02, B), `d` (0.511e-3, B), `ins` (0.2e-3, B), `twist` (30, A), `ereff` (none, A), `rho` (1.72e-8, A), `floss` (1e8, A), `rref` (1e-3, A) | even / odd modes, each an exact delay line with its own Z0 and velocity: Zdiff = 2 Zodd, Zcm = Zeven / 2 |

### Geometry parameters per variant

| variant | parameters | formulas (crates/bs-engine/src/devices/ext/tline_geom.rs) |
|---|---|---|
| `ideal` | `z0`, `len` + `vf` or `td`, `r`, `g` | constant R and G per metre |
| `microstrip` | `w` trace width, `h` dielectric height, `t` (or `oz`) copper, `er`, `tand` | Hammerstad–Jensen 1980 with the thickness correction; R: ρ/(w t) + skin effect (strip + ground plane after Pucel 1968) |
| `stripline` | `w`, `h` height from the trace to **each** plane (b = 2h + t), `t`, `er`, `tand` | Wheeler 1978 (with thickness); Cohn's exact elliptic form for t = 0 as the check |
| `cpwg` | `w`, `s` gap to the side grounds, `h`, `t`, `er`, `tand` | conductor-backed CPW by conformal mapping (Wadell 3.4.3), zero thickness |
| `wire` | `d` (or `awg`) diameter, `h` height of the centre above the plane, `ins` insulation thickness, `er` insulation, `tand` | Z0 = η0/(2π √εeff) acosh(2h/d) |
| `pair` | `d`, `s` centre spacing, `ins`, `er`, `tand` | Z0 = η0/(π √εeff) acosh(s/d); proximity-effect skin loss |
| `coax` | `d` inner, `dout` dielectric diameter, `er`, `tand`, `tsh` shield thickness (DC) | Z0 = η0/(2π √er) ln(dout/d) (default RG-58: 52 Ω, VF 0.67) |
| `twisted` | `d`, `ins`, `er`, `ereff` (default 2.0, PE data cable), `twist` per metre, `s` (default d + 2 ins) | `pair` with the helix lengthening 1/cos θ, tan θ = π s twist (Lefferson 1971) |
| pair `microstrip` | `w`, `s` gap, `h`, `t`, `er`, `tand` | Kirschning–Jansen 1984 static even / odd Z0 and εeff (Garg–Bahl 1979 as the check) |
| pair `stripline` | `w`, `s`, `h`, `t`, `er`, `tand` | Cohn 1955 exact even / odd, thickness by the single-line Wheeler / Cohn ratio |
| pair `wires`, `twisted` | `d`, `s`, `h` height over ground, `ins`, `er`, `ereff`, `twist` | images: Zodd/even = v (L11 ∓ L12), L11 = μ0/2π acosh(2h/d), L12 = μ0/4π ln(1 + (2h/s)²) |

Insulated wires without `ereff` use a sleeve estimate of εeff (the log term of the insulation sees `er`, the rest
air); set `ereff` when the cable's velocity factor is known (εeff = 1/VF²).

### Model

- **Transient**: each lossless section is the method-of-characteristics (Branin) model of ngspice's `T`:
  v1(t) − Z0 i1(t) = v2(t − Td) + Z0 i2(t − Td) and the same with the ports swapped, with two branch-current
  unknowns, so the stamps are constant (linear device, the LU is reused). The incoming waves come from a history
  of accepted points, linearly interpolated; a slope change of an outgoing wave (a source corner, an arriving
  reflection) puts a breakpoint one delay later so edges land on time points; the step is limited to the section
  delay.
- **Losses**: N lossless sections (N = attenuation at `floss` / 0.0125 Np, 1…16; `nseg` overrides) with the
  series resistance and shunt conductance lumped between them (half at each end). Electrical mode: constant `r`,
  `g` (as LTRA). Geometry mode: conductor loss Rdc + (Rx ∥ Lx) with Rx = Rskin(floss)/0.9 and the corner at
  floss/3 (DC resistance exact, R at floss exact); dielectric loss as a series Rd–Cd shunt with the same corner (no
  DC leakage). `tline_diff` lumps the conductors' DC resistance at both ends.
- **DC**: the line is a wire: v1 = v2 + R_loop i1, i1 = −i2 per section. A− and B− (refA / refB) are tied by
  `rref` (1 mΩ; 0 = isolated ports as in SPICE), so a far-end reference without its own ground still has one.
  `ltra_dc = 1` selects SPICE's `O`/LTRA DC instead (the magnetics family maps `O` cards so): a series resistance
  `r len` from A+ to B+ only, and a current-controlled current source carrying that current into B− and out of A−
  (ngspice's LTRA reference conductor is an ideal current source, so its pins have no voltage relation of their
  own). A 2-wire loop behaves the same in both; the models differ on isolated / open reference pins. The line's
  internal nodes start at the O model's DC steady state, so a transient after the operating point starts settled.
- **AC**: the exact uniform-line two-port (v1 − P v2)/Zc = i1 + P i2 (and swapped), P = exp(−γ len),
  γ = √((R + jωL)(G + jωC)), Zc = √((R + jωL)/(G + jωC)), with R(f) = √(Rdc² + (ks √f)²) plus the skin
  reactance and G(f) = ωC tan δ_eff; per mode for the pair (`Device::ac_load`).
- **ngspice export** (`bspice export-spice`): lossless → `T … Z0= TD=`; constant `r` / `g` → `O … LTRA`
  with a `.model`; geometry losses → the same ladder of `T`, R, L, C; `tline_diff` → one `T` per mode with B
  sources forming the modal voltages and F sources returning the modal currents.
- **Calculator**: `bspice tline-calc <variant> [--diff] key=value …` / bs-wasm `tlineCalc(type, variant,
  paramsJson)` return Z0 (or Zdiff, Zodd, Zeven, Zcm), εeff, VF, delay per metre and total, L, C, R (DC and at
  floss), G and the loss in dB at floss; the inspector shows them live.
- Diagnostics: E_PARAM names the bad key (`dout = … must be more than the inner diameter d`, an unknown variant,
  `len` ≤ 0); warnings when a geometry is outside a formula's fitted range.

## B15. Type index

| group | types |
|---|---|
| A (priority) | relay, relay_latch, ssr, sw, encoder, amux, opto, fuse\*, pptc, ntc, ptc, rtd, tcouple, xtal, resonator, xo, dcmotor, stepper, servo, bldc, solenoid, buzzer, speaker |
| B1 passives | pot\*, pot_dual, rnet, ferrite, cmc, cap\*, cap3, ind\*, xfmr_multi, jumper, net_tie, strain, peltier |
| B2 protection | diode\*, bridge, diode2, esd, crd, scr, triac, diac, mov, gdt |
| B3 transistors and switching ICs | npn / pnp\*, darr, loadsw, hsctl, hbridge2, stepdrv |
| B4 analog | inamp, csa, isense_hall, mult, ota, audioamp |
| B5 power | ldo, buckic, boostic, charger, batprot, psu_module, offline |
| B6 opto | led\*, led_rgb, led_bar, seg7, seg7x4, ledmatrix, ws2812, photodiode, phototr, ldr, solar, irrx, lamp, display |
| B7 sensors | hall, asensor, bridge_sensor, gas, mic, touch, pir, ultrasonic |
| B8 logic | gate, logic, lvlshift |
| B9 interface | rs485, can, rs232, isolator, chip, mcu |
| B10–B11 | timer555\*, timer556, digipot |
| B12 connectors | conn, tp, mhole, fiducial |
| B13 RF | antenna, saw, balun, rfamp, attenuator |
| B14 | battery\* |
| B16 transmission lines | tline, tline_diff |

\* = an existing DEVICES.md type, extended here with variants or params (its pin order is unchanged).

## Datasheet parameters, P1 audit round (0.7.0)

**`ldo`** (all variants; the output-capacitor loop on the fixed-output variants only): `tol` (%, Tolerance analysis, key `vset`),
`lnr` (mV/V, 0) with `vin_nom` (V, vset + vdo + 1), `tc`, `tc2` (ppm/°C), `temp`, `tnom` (°C, 25), `psrr_db` (dB, none: the output
follows a quick input change by this ratio until the input's average catches up; before 0.7.0 the key was accepted
and ignored; the AC, noise and loop gain analyses see the same high-pass, psrr × jωτ / (1 + jωτ), as ngspice on
the export, since 0.9.0: they were flat at psrr down to 1 Hz; the pole-zero analysis still holds the average fixed), `psrr_fc`
(Hz, 159.154943: the corner of that average, τ = 1 / (2π `psrr_fc`); 159.15 Hz is the 1 ms average above, and the fit of the
catalog LDOs sets it per part: a flat PSRR curve gets a corner below 100 Hz, a 20 dB per decade curve one above the measured
band), `en`, `en_fc` (nV/√Hz, Hz: white and 1/f output noise in the Noise analysis), `tss` (s, 0: soft start, the target
ramps from 0 over this time after the input comes up, starting again at every power-up, and is 0 while the input is
down (below 1 V); before 0.9.0 the target was full until the input first came up, so the output followed a rising input
before the ramp), `ifold` (A, none: the limit falls from `ilim` to this as the output falls
to 0), `fu`, `rol`, `fp2` (Hz, Ω, Hz: the reference loop, so the output capacitor and its ESR decide between damping and ringing;
the closed form is the one of the `vref` loop), `vdo0` (V, 0: the dropout at zero current; the pass element supplies I at
headroom vdo0 + I (vdo − vdo0) / ilim, so `vdo` is reached at `ilim` and the old shape is `vdo0` 0), `neg` (0: a negative output
below the reference pin, on en5, adj5 and adj3; neg3 implies it). Dropout (`vdo` at `ilim`), quiescent current (`iq`) and the current limit already
existed. Exported to ngspice for the fixed variants since 0.7.0, with the PSRR corner and the zero-current dropout (`export_ics.rs`; `verification/params/p3_ldo_vdo_psrr.bsc`).

**`solar`**: `temp`, `tnom` (°C, 25), `tc_isc`, `tc_voc` (%/°C, 0). Isc and Voc move by their coefficients from `tnom` to `temp`, the diode's
ideality scales with the absolute temperature (the thermal voltage), and the dark current is solved again from the shifted Isc and
Voc, so the I-V curve, the fill factor and the maximum power move with temperature; the Pmax coefficient (about −0.4 %/°C for the usual
−0.3 and +0.05) follows and is not a separate entry. Nothing set: the cell as before.

**`timer556`**: the 12 keys of `timer555` (DEVICES.md) now have Inspector fields; both halves read them.

**Controllers and drivers** (`supervisor`, `gatedrv`, `hbridge`, `pwmctl`, `ledctl`, `chgctl`): the Inspector now has a labelled field with unit,
tooltip and the engine's default for every key `devices/ext/ctrl.rs` and `ctrl_pwm.rs` read: supervisor `vth hys vth_hi delay rout open_drain
active_high`; gatedrv `src_a snk_a tpd tpd_off vth vhys vdd_uvlo vdd_hys vb_uvlo deadtime dt_min interlock boot_diode iq`; hbridge `rds_on ilim deadtime vth vm_uvlo`;
pwmctl `vref fsw dmax dmin ea_gm ea_gain cs_gain cs_limit slope blanking ss_time uvlo_on uvlo_off deadtime gate_drive vclamp vramp ton toff_min vhys
fmin fmax zcd_th t_restart ton_auto dt_lo fsw_v iq`; ledctl `vcs fsw dmax dmin blanking ss_time uvlo_on uvlo_off deadtime gate_drive vclamp iq`; chgctl `ichg vfloat iterm
precharge vpre rsense`. No engine change.

**Relays and switches**: the audit lists no P1 gap. Coil voltage and resistance, pull-in and drop-out voltage, operate and release time,
contact resistance and bounce are all fields already (`relay`, `relay_latch`, `sw`, `ssr`). Left as P3: the coil's copper temperature coefficient and the
contact capacitance.

## ngspice export of the extension networks and the `ldo` (0.7.0)

Exported element for element by `bspice export-spice` and proven against the engine by `bspice verify verification/params` (the p3_* circuits): the supercapacitor (`cap` variant `supercap`: ESR and C, the slow branch `r2` / `c2`, `rleak`), the feed-through capacitor `cap3`, the ferrite bead (at zero DC bias: the engine derates L and Rp with the DC current, a netlist cannot), crystals and ceramic resonators (the Butterworth-Van Dyke network with case and load capacitors and their 1 nS leakage; the engine's start-up kick is not exported), the varistor `mov` (bulk resistance, power-law branch, capacitance; the energy account is the engine's) and the `ldo` fixed variants (`fixed3`, `en5`, `en_pg`, `neg3`, `ams1117`: all of `ldo_i`, including line regulation, the PSRR corner `psrr_fc` (its input average is an RC with τ = 1 / (2π `psrr_fc`)), the zero-current dropout `vdo0`, tempco, foldback, soft start, enable, power-good and the output-capacitor loop; the negative en5 variants with `neg`, verified by `verification/params/p3_ldo_vdo_psrr.bsc`, the `ref` PSRR path by `verification/params/p3_reg_ref_psrr.bsc`). Not exported, with the reason: the adjustable LDO variants `adj3` and `adj5` (the external divider closes the loop through a pin the model reads in a second set of coordinates), the relays, solid-state relays and switches (the operate / release timing is a mechanical state the netlist has no element for), the thermal parts with self-heating (a thermal node exists only in the engine), the motors, the MCU, the memories and the other behavioural chips.

The Inspector shows the keys the engine already read: the supercapacitor's `r2` (default 10 x ESR) and `c2` (default 0.1 x C), the unbuffered inverter's (`logic` variant `u04`) `gain`, `rout` and `icc`, and the BJT substrate connection `subs` (1 vertical, -1 lateral; empty: vertical for an NPN, lateral for a PNP).
