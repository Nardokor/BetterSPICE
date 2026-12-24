# Datasheet-built live parts (`crates/bs-models/src/equiv_multi/encrypted/`)

Support for `../encrypted.rs`: vendor models that are encrypted get a live part built from their datasheet. Every figure is measured on the finished record in the live engine at the datasheet's own test condition.

## Files

| File | What it does |
|---|---|
| `bench.rs` | Benches of the gate drivers, clamps, diodes, references, MOSFETs, buffers, load switches and supervisors. |
| `checked.json` | Per part: how many figures are checked and the largest error allowed. |
| `controller.rs` | Step-down controllers with the MOSFETs outside. |
| `converter.rs` | Step-down, step-up and module converters with the switch inside. |
| `detector.rs` | Voltage detectors with a sense pin and a delay capacitor pin. |
| `driver.rs` | Gate drivers with two inputs, a split output, a dead-time resistor or a three-level input. |
| `efuse.rs` | eFuses with several supply pins. |
| `ldo.rs` | Linear regulators. |
| `lowside.rs` | Current-mode controllers with one low-side gate output. |
| `mosfet.rs` | Two power MOSFETs in one package. |
| `small.rs` | A window comparator, a delay detector, isolated inputs, line drivers, a differential amplifier and a supply filter. |
| `terminator.rs` | Memory termination regulators that source and sink. |
| `two_lead.rs` | Zener diodes, rectifiers and Schottky diodes with datasheet limits. |
