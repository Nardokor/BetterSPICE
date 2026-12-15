#![no_main]
//! Target 9: the Altium schematic reader and its compound-file (OLE2 CFB) container: `.SchDoc` and `.PrjPcb`.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let files = bs_import::MemFiles::default();
    let opts = bs_import::Options { add_supplies: true, flat: false, schematic: None };
    // the container and record readers on their own
    let _ = bs_import::cfb::is_cfb(data);
    let _ = bs_import::altium::parse_props(data);
    let _ = bs_import::altium::records(data);
    let _ = bs_import::altium::schdoc_streams(data);
    let _ = bs_import::altium::pcbdoc_pad_nets(data);
    // a schematic and a project file through the full import pipeline
    let _ = bs_import::import("fuzz.SchDoc", data, &files, &opts);
    let _ = bs_import::import("fuzz.PrjPcb", data, &files, &opts);
});
