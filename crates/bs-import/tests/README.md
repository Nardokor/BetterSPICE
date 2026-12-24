# Importer tests (`crates/bs-import/tests/`)

Integration tests for `bs-import`. Tests that need LTspice or a folder of the user's own projects skip themselves when it is absent: loudly, with a SKIPPED line (`loud_skip/mod.rs`), and as a failure under `BS_REQUIRE_ALL=1`. Run all with `cargo test -p bs-import`.

## Files

| File | What it checks |
|---|---|
| `altium.rs` | Altium import against the pad nets of the board each schematic was laid out on. |
| `big_netlist_hx3.rs` | A SPICE netlist laid out as one very long chain wraps into bands and stays inside the drawing limits. |
| `end_to_end.rs` | KiCad and a built EasyEDA project import, pass the check, load in the engine and solve an operating point. |
| `eprj_ports_hx3.rs` | EasyEDA local projects keep their power ports and net ports. |
| `fuzz_matcher.rs` | Random symbols go through netlist, matcher, emit and check without panic, hang or non-finite number. |
| `hostile.rs` | Small crafted hostile files are refused or imported in proportion to their size, and never panic. |
| `hostile_n1_altium.rs` | Altium wire and polyline records that state a vertex count without supplying coordinates: no vertices are invented, memory and time stay in proportion to the file, and a record's segments are the coordinates it supplies. |
| `hostile_n1_easyeda_v3.rs` | A small EasyEDA Pro V3 project (518 bytes deflated) whose unmatched symbol has two pins millions of grid rows apart imports as a box with memory in proportion to the file: the generic box slots one pin per grid row, and the 1e30 version of the same project built a 768 MB slot list. |
| `hostile_n1_easyeda_pro.rs` | A shown EasyEDA Pro net name shaped like a bus range with 64-bit extreme bounds (`D[-9223372036854775808..9223372036854775807]`) stays a plain label: no overflow panic and no 2^64-member expansion. Real ranges up to 4096 members still expand. |
| `hostile_n1_multisim.rs` | A Multisim design whose `&UNI` string holds a literal `_uc` followed by non-ASCII text imports without panicking, while real `_uc<n>` escapes still decode. |
| `import_text_hx3.rs` | What the importer says it reads (file types, messages) matches what it reads. |
| `layout_time.rs` | The medium `tools/netlist-golden` SPICE decks draw byte for byte as before (whole-document hashes) and import within a release-build time budget. The biggest deck is drawn in a single routing attempt and reports that attempt's failed nets (all ignored, the weekly tier runs them on a release build). |
| `ltspice.rs` | LTspice `.asc` import against LTspice example schematics (skipped without LTspice), plus zip import (root `.asc` detection, connections compared by pin with LTspice's own `top.net`), carried include models and hierarchical blocks (two levels, the same block placed twice, ports joined by name whatever the case, a sheet that uses itself or a cycle refused as a box), connections compared by pin with the reference netlist `hier.net` (no LTspice needed). |
| `logical_lines.rs` | A card split over `+` continuation lines imports exactly like the one-line card: a SPICE deck, an included `.lib`, an LTspice `.asc`/`.lib` model card and a `.tran` directive, also with a comment or a blank line between the card and its continuation. |
| `modelsym.rs` | A library model takes its LTspice symbol from an `.asy` (hand-written LT5400 fixture) with the pins at the `.asy` positions. A wrong pin count or name gives none. |
| `ltspice_std_hx3.rs` | Ordinary `.asc` files import with the built-in standard symbol table, without LTspice. |
| `matcher.rs` | One unit test per matching rule: device type, variant, parameters and pin landing. |
| `subckt_pins.rs` | A user's own subcircuit in an LTspice or KiCad project: every `.subckt` node gets the net of its symbol pin, in every pin order. A map with a mistake, or a library outside the project folder, connects nothing and warns. |
| `named_files.rs` | A file name in a project that leads to another computer or a device is not opened, names on this PC are read as before. Random library texts, pin maps and names never panic. |
| `netlist_multisim.rs` | SPICE netlists and Multisim designs import, draw with wires and simulate to the stated values. |
| `real_projects.rs` | The user's own KiCad and other projects import without check errors. Skipped when the folders are absent. |
| `kicad_net_rules.rs` | KiCad connection rules checked against `kicad-cli` netlists. |
| `kicad_thermistor.rs` | NTC thermistors import as the `ntc` part with R25 and B. |
| `pile.rs` | The pile sorter and the importer refusals that name the model import. |
| `loud_skip/` | The loud skip helper for tests that need an outside tool. |
| `subckt_files/` | Writes the LTspice and KiCad projects for the subcircuit pin tests here and in `bs-cli`. |

## Folders

| Folder | What it holds |
|---|---|
| `fixtures/` | `ltspice-proj/` is a small LTspice project (`.asc`, custom `.asy`, `.lib`, and LTspice's own netlist `top.net`) used for the zip and include tests. `ltspice-hier/` is a two-level block design (`top.asc`, block `stage` with a nested block `leaf`, each `.asc` + `.asy`, and the reference netlist `hier.net`) for the hierarchy tests. `ltspice-sym/` holds a hand-written LT5400 symbol for `modelsym.rs`. Small committed schematics: KiCad divider, an EasyEDA local project, Altium boards with pad net lists, Multisim samples. |
