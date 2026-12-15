#![no_main]
//! Target 10: the Multisim reader: container unpacking (PKWARE DCL implode), Electronics Workbench XML and
//! the Multisim circuit model (`.ms11` .. `.ms14`).
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let files = bs_import::MemFiles::default();
    let opts = bs_import::Options { add_supplies: true, flat: false, schematic: None };
    // the container unpacker and the full import (unpack, XML, circuit model, SPICE templates, drawing)
    let _ = bs_import::multisim::is_container(data);
    let _ = bs_import::multisim::unpack(data);
    let _ = bs_import::import("fuzz.ms13", data, &files, &opts);
});
