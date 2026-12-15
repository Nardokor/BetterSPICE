#![no_main]
//! Target 8: EasyEDA Pro V3 projects (`.epro2`: zip of project2.json and `.epru` append-only log documents).
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let files = bs_import::MemFiles::default();
    let opts = bs_import::Options { add_supplies: true, flat: false, schematic: None };
    // the log reader on its own: it also sees input that is not a zip
    let text = String::from_utf8_lossy(data);
    let _ = bs_import::easyeda_v3::parse_epru(&text);
    // the whole project: zip, log replay, V2 model, netlist, matcher, emission
    let _ = bs_import::import("fuzz.epro2", data, &files, &opts);
    if let Ok(entries) = bs_import::zip::read(data) {
        if let Ok(p) = bs_import::easyeda_v3::project_from_zip(&entries) {
            let _ = bs_import::easyeda::to_ir(&p, "fuzz.epro2", "easyeda-v3", None);
        }
    }
});
