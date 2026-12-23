# bs-engine semiconductor equations (`crates/bs-engine/src/devices/semi/`)

The semiconductor models ported from ngspice (BSD-3-Clause): defaults, temperature scaling, the load and the convergence test of each device. `devices/semi.rs` wraps them as parts. `tests/semi_models.rs` and `verification/` compare them with ngspice. `diode.rs`, `bjt.rs` and `jfet.rs` also give the Faust export's view of their device (`dk`, `dk_cap`, `dk_caps`: the parameters at the device temperature and the capacitances at a bias, for `export_faust/dk.rs`).

## Files

| File | What it does |
|---|---|
| `bjt.rs` | Bipolar transistor, ngspice Gummel-Poon, with quasi-saturation and bias-dependent base resistance. |
| `bsim3.rs` | MOSFET level 7, 8 and 49, BSIM3v3.1 and 3.2: current, charges and junctions in dual numbers. |
| `datasheet.rs` | Datasheet figures that set model parameters: LED forward voltage at a test current, an IV curve, a MOSFET's on-resistance at a gate voltage. |
| `diode.rs` | Junction diode, ngspice level 1, with breakdown, junction capacitance, transit time and temperature. |
| `jfet.rs` | Junction FET, ngspice level 1 with the Sydney University B parameter. |
| `mos.rs` | MOSFET levels 1 (Shichman-Hodges), 2 (Grove-Frohman) and 3 (semi-empirical) with the Meyer capacitances. |
| `vdmos.rs` | Vertical power MOSFET, ngspice VDMOS, the LTspice-compatible model most vendor power MOSFET cards use. |
