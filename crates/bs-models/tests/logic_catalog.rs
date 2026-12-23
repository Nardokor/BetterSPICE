//! Catalogue logic parts whose live block depends on which model text and which supply the bench uses.

use bs_models::catalog::Catalog;
use bs_models::equiv::{EquivJob, EquivOut, EquivWorker};
use bs_models::deck::closure_full;
use bs_models::equiv_multi::{families, Family, PinRig};
use bs_models::parse::{DefRef, Library};
use bs_models::ng::Mode;
use std::path::PathBuf;

fn catalog_dir() -> PathBuf {
    match std::env::var("BSPICE_CATALOG") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/public/catalog"),
    }
}

fn fit(cat: &Catalog, id: &str) -> EquivOut {
    let e = cat.entries("logic").expect("logic catalog").into_iter().find(|e| e.id == id).unwrap_or_else(|| panic!("{id} is not in the catalog"));
    let path = cat.path_of(&e).unwrap_or_else(|| panic!("{}: model file not found", e.mpn));
    let mut w = EquivWorker::new(vec![]);
    w.run(&EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path, line: e.line as usize, native_only: false, mode: "multi".into() })
}

/// 74HC595A has tri-state outputs, so the benches run its converted text, which the register bench cannot follow. The
/// raw text still proves the register.
#[test]
fn a_tri_state_shift_register_is_fitted_from_the_raw_text() {
    bs_ngspice::require_ngspice!();
    let cat = Catalog::open(&catalog_dir()).unwrap_or_else(|e| panic!("catalog: {e}"));
    let o = fit(&cat, "c8fc4967b8510bb1");
    assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
    assert_eq!(o.equiv.as_ref().unwrap()["variant"].as_str(), Some("sr8_clr_lat_oe_qs"), "{}", o.how);
}

/// SN74AUP1G58 is a 1.8 V family part, but its model has no supply pins and switches at 5 V levels. The part runs as the
/// vendor's own gate, exact and proven on input pulses; the truth table family alone reads it at 5 V.
#[test]
fn a_gate_model_without_supply_pins_is_also_read_at_5_v() {
    bs_ngspice::require_ngspice!();
    let cat = Catalog::open(&catalog_dir()).unwrap_or_else(|e| panic!("catalog: {e}"));
    let id = "daff2fffed88219a";
    let o = fit(&cat, id);
    assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{} {}", o.reason, o.how);
    assert!(o.how.contains("input pulse check") && !o.over_limit, "{} {}", o.how, o.detail);

    let e = cat.entries("logic").expect("logic catalog").into_iter().find(|e| e.id == id).unwrap();
    let path = cat.path_of(&e).unwrap();
    let mut lib = Library::with_search(vec![]);
    lib.load_file(&path);
    let file = lib.file_index(&path).unwrap();
    let def = lib.at_line(file, e.line as usize).unwrap();
    let deck = closure_full(&mut lib, def);
    let DefRef::Subckt(k) = def else { panic!("not a subcircuit") };
    let (model, pins) = (lib.subckts[k].name.clone(), lib.subckts[k].pins.clone());
    let mut rig = PinRig { deck: &deck, mode: Mode::Ltpsa, model, nodes: vec!["0".into(); pins.len()], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
    let job = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path, line: e.line as usize, native_only: false, mode: "multi".into() };
    let mut fits = families().iter().filter(|f| f.name() != "network" && f.applies(&job, &pins)).filter_map(|f| f.fit(&job, &mut rig, &pins, &mut None).ok().flatten());
    let gate = fits.next().expect("a truth table");
    assert_eq!(gate.family, "gate", "{}", gate.how);
    let e = gate.equiv.as_ref().unwrap();
    assert_eq!((e["variant"].as_str(), e["p"]["vcc"].as_f64()), (Some("lut3x1"), Some(5.0)), "{e}");
}
