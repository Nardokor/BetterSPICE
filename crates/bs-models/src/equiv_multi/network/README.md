# Vendor network checks (`crates/bs-models/src/equiv_multi/network/`)

Support for `../network.rs`.

## Files

| File | What it does |
|---|---|
| `held.rs` | Sweeps every pin against one reference pin with the other pins at fixed voltages, for vendor models without an operating point with open pins. |
| `supplied.rs` | Compares an amplifier or another part with known supply pins on its supplies, every other pin swept, an amplifier also with its loop closed, when the vendor model has no single state with its supply pins open. |
| `islands.rs` | Leaves out the parts of a network that reach no pin and no ground. |
