# fuzz_targets

The ten cargo-fuzz targets (audit item 2.2). Each is a few lines: it feeds the bytes of one input to a reader and lets libFuzzer look for a panic, a hang or a memory blow-up. They are built from `../Cargo.toml`. How to run them is in [../README.md](../README.md).

| File | What it fuzzes |
|---|---|
| `model_parse.rs` | Target 1: the model and subckt parser of bs-models (`Library::load_text`, logical lines, model cards, subckt headers, parameters). |
| `spice_netlist.rs` | Target 2: the SPICE netlist importer of bs-import, from the parsed deck to the finished circuit. |
| `bsc_native.rs` | Target 3: the native `.bsc` file (`bs_engine::load` and `validate`). |
| `ltspice_asc.rs` | Target 4: the LTspice `.asc` importer and the `.asy` symbol reader. |
| `zip_archive.rs` | Target 5: the zip reader (names, entry limit) and the archive importers (`.epro`). |
| `kicad_sch.rs` | Target 6: the KiCad s-expression reader and the `.kicad_sch` importer. |
| `easyeda_pro.rs` | Target 7: the EasyEDA Pro reader: `.epro` project archives, `.eprj` SQLite local projects, JSON-lines documents. |
| `easyeda_v3.rs` | Target 8: the EasyEDA Pro V3 reader: `.epru` log documents and `.epro2` project archives. |
| `altium_cfb.rs` | Target 9: the Altium schematic reader and its OLE2 compound-file container (`.SchDoc`, `.PrjPcb`). |
| `multisim.rs` | Target 10: the Multisim reader: DCL container unpacking, Electronics Workbench XML, circuit model (`.ms11` to `.ms14`). |
