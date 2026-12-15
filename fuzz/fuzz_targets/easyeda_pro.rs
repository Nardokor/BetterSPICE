#![no_main]
//! Target 7: the EasyEDA Pro reader: V2 project archives (`.epro`: zip of project.json and JSON-lines
//! `.esch` / `.esym`), local projects (`.eprj`: SQLite holding the same documents) and the JSON-lines parser.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let files = bs_import::MemFiles::default();
    let opts = bs_import::Options { add_supplies: true, flat: false, schematic: None };
    // full pipeline for a project archive and for a local SQLite project
    let _ = bs_import::import("fuzz.epro", data, &files, &opts);
    let _ = bs_import::import("fuzz.eprj", data, &files, &opts);
    // the reader itself, on the same bytes
    if let Ok(entries) = bs_import::zip::read(data) {
        if let Ok(p) = bs_import::easyeda::project_from_zip(&entries) {
            let _ = bs_import::easyeda::to_ir(&p, "fuzz.epro", "easyeda-v2", None);
        }
    }
    if let Ok(p) = bs_import::easyeda::project_from_eprj(data) {
        let _ = bs_import::easyeda::to_ir(&p, "fuzz.eprj", "easyeda-eprj", None);
    }
    // bare JSON-lines documents
    let text = String::from_utf8_lossy(data);
    let _ = bs_import::easyeda::lines(&text);
    let _ = bs_import::easyeda::parse_symbol(&text, "SYM", 2);
});
