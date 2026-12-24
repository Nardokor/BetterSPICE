# Importer source (`crates/bs-import/src/`)

The modules of `bs-import`. `lib.rs` has the entry points and the `Files` trait that lets a reader fetch sibling files (`DirFiles` reads a folder). The flow is: a reader (`kicad.rs`, `easyeda.rs`, `easyeda_v3.rs`, `altium.rs`, `ltspice.rs`, `multisim.rs`, `spice.rs`) fills `ir.rs`, `netlist.rs` builds nets, `matcher.rs` picks a device for each symbol (with `pinouts.rs`, `values.rs`, `symbols.rs`), `emit.rs` writes the document, `check.rs` verifies it against the source netlist and `report.rs` summarises the result. The container readers (`zip.rs`, `sqlite.rs`, `cfb.rs`, `dcl.rs`, `sexpr.rs`) are pure Rust so the crate also builds for WASM. See [IMPORT.md](../../../docs/IMPORT.md). Test with `cargo test -p bs-import`.

## Files

| File | What it does |
|---|---|
| `altium.rs` | Reads Altium `.SchDoc` schematics and `.PrjPcb` projects into the neutral schematic. |
| `cfb.rs` | Reads Microsoft Compound File Binary containers, the format of Altium files. |
| `check.rs` | Verifies the emitted document against the source netlist and rejoins nets that came apart. |
| `dcl.rs` | PKWARE DCL "explode" decompressor for the Multisim container. |
| `diag.rs` | Import diagnostics with file, sheet, reference and pin context. |
| `easyeda.rs` | Reads EasyEDA Pro V2 `.epro` zips and local `.eprj` SQLite projects. |
| `easyeda_v3.rs` | Reads EasyEDA Pro V3 `.epro2` projects by replaying their append-only record logs. |
| `emit.rs` | Builds the `.bsc` document with source geometry kept and parts placed on the source pins. |
| `ir.rs` | The neutral intermediate schematic shared by all readers. |
| `kicad.rs` | Reads KiCad `.kicad_sch` files, including hierarchical sheets. |
| `layout.rs` | Draws a netlist as a schematic with symbols, wires and ground symbols, for sources with no drawing. The maze router keeps its Dijkstra state in dense arrays, 12 bytes a state up to 12 M states (144 MB), and falls back to hash maps above that, with the same search and the same drawing. A netlist sheet is routed once, and a hinted (Multisim) placement is drawn again only while its part bodies still overlap after the pull-apart (at most six attempts). |
| `lib.rs` | Crate root: module list, the `Files` trait, `read_ir`, `read_circuit`, `import`, `import_ir`. A `.zip` is read as EasyEDA, Altium, LTspice (`read_ltspice_zip`: root `.asc` = the one no other `.asc` places as a block, i.e. a symbol whose `.asy` is `SymbolType BLOCK`, or a sheet name with no `.asy`, when several place no block, the one that places blocks first, then a sheet without a BLOCK symbol, then the shallowest, `--schematic` picks) or KiCad. |
| `local.rs` | Opens a file that a design names, only on this PC or on the PC of the project's own folder. `DirFiles` and the LTspice folders read through it. |
| `ltspice.rs` | Reads LTspice `.asc` schematics into the neutral schematic. A hierarchical block (`SymbolType BLOCK` `.asy`) whose `.asc` is among the files (folder, `.zip`, picked files) is read as a sub-sheet, nested blocks too: its ports (`FLAG` + `IOPIN`) join the block's pins by name, its other flag names are local (`0` and `$G_` names global), its parts are `<ref>_<block path>`. A block that uses a sheet already open (its own, directly or through another block), or has none, stays a box with a warning. A `.model` / `.subckt` from an include next to the schematic goes into the part (`Sim.ModelText`, via `def_closure`: the definition plus every definition it uses, at most 256 kB). LTspice's own library models stay references. |
| `ltspice_std.rs` | LTspice standard symbols as a table, used when no LTspice library is present. |
| `ltspice_std_table.rs` | The generated table of pin positions, order, names and default values for those symbols. |
| `matcher.rs` | Maps each source symbol to a BetterSPICE device, variant, parameters and pin map. |
| `modelsym.rs` | The LTspice symbol of a library model (`.asy` read at run time, never bundled): pins where the `.asy` has them, in the model's pin order. `symbol_from_asy` reads a maker's `.asy` in memory for `bspice models import`. |
| `multisim.rs` | Reads Multisim `.ms11` to `.ms14` design files. |
| `netlist.rs` | Geometric netlisting with union-find, following KiCad connection rules. |
| `oracle.rs` | Compares our netlist with the one `kicad-cli` exports, for the tests and the `kicad_oracle` example, and parses an LTspice netlist into pin membership, following the `.subckt` blocks of a hierarchical design into their X placements. |
| `pile.rs` | Sorts a pile of files a user drops (a maker's zip, a model, its `.asy`, a folder) into model / symbol / schematic / netlist / picture / datasheet, with the entry-name, unpack and size checks. `bspice models import` reads its pile with it. `bspice import` names the model door with it. `ImportError` is the plain-message refusal of a file or symbol. |
| `pinouts.rs` | Package pin tables that map source pin numbers to our pin names. |
| `report.rs` | The import report as JSON and a short human summary. |
| `sexpr.rs` | Minimal S-expression reader for KiCad files. |
| `spice.rs` | Reads SPICE netlists and maps each element to a part for `layout.rs`. |
| `sqlite.rs` | Minimal read-only SQLite reader for EasyEDA local projects. |
| `symbols.rs` | Pin geometry of our symbols, from `data/symbols.json` and a port of the editor IC box layout. |
| `values.rs` | Parses component values such as `4k7`, EIA codes and part numbers with an embedded value. |
| `zip.rs` | Minimal ZIP reader with size limits against zip bombs. |
