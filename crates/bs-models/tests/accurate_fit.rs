//! Accurate-only transistor `.model` cards: the `accurate` family measures the vendor card in ngspice and fits it
//! onto MOS level 3, VDMOS or Gummel-Poon from the measured curves.
//!
//! Discrete cards are measured and stored at the vendor's own size (the `.subckt` / `M` line of the vendor file, the
//! card's `W`/`L`, or the header note). Process cards are measured and fitted at six geometries and the record carries
//! the real `w`, `l`, `tox`, `ld`, `cgso`, `cgdo` so the live part follows the user's `W`/`L`. The bench limits are
//! the existing ones (`MAX_MOS_RMS` 35 % and `MAX_RDS_ERR` 35 %; BJT `hfe_1m`, `vbe_1m`, `ic_ib100u_5v` within 35 %).
//! Every fit is a model-params record (`class: "approx"`) with a short `how` (at most 240 characters, no model
//! parameter names) and the long `detail`, plus the plausibility gate on the vendor `Rds(on)` and on-current.
use bs_models::catalog::{default_search_dirs, Catalog};
use bs_models::convert::convert;
use bs_models::deck::{closure_full, Deck};
use bs_models::equiv::{EquivJob, EquivOut};
use bs_models::equiv_multi::{try_model_families, PinRig};
use bs_models::ng::Mode;
use bs_models::parse::{DefRef, Library};
use std::path::PathBuf;
use std::time::Duration;

fn catalog_dir() -> PathBuf {
    match std::env::var("BSPICE_CATALOG") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/public/catalog"),
    }
}

fn entry(cat: &Catalog, kind: &str, mpn: &str) -> (bs_models::catalog::Entry, PathBuf) {
    let e = cat
        .entries(kind)
        .unwrap_or_else(|e| panic!("catalog kind {kind}: {e}"))
        .into_iter()
        .find(|e| e.mpn.eq_ignore_ascii_case(mpn))
        .unwrap_or_else(|| panic!("{mpn} ({kind}) is not in the catalog at {}", catalog_dir().display()));
    let p = cat.path_of(&e).unwrap_or_else(|| panic!("{mpn}: model file not found"));
    assert!(p.is_file(), "{mpn}: model file {} is missing (set BSPICE_MODELS)", p.display());
    (e, p)
}

/// The family on one card, raw text first and the converted deck when the raw text does not run (as the automatic
/// run does; a raw text that kills ngspice is retried on a fresh worker, so a card whose raw text fails is passed
/// `only = Some(Mode::Native)`).
fn fit_with(cat: &Catalog, kind: &str, mpn: &str, only: Option<Mode>) -> (Option<EquivOut>, Option<String>) {
    let (e, path) = entry(cat, kind, mpn);
    let job = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path: path.clone(), line: e.line, native_only: false, mode: "accurate".into() };
    let mut lib = Library::with_search(default_search_dirs());
    lib.load_file(&path);
    let fid = lib.file_index(&path).expect("model file indexed");
    let def = lib.at_line(fid, e.line).or_else(|| lib.find_model(&e.mpn, Some(fid)).map(DefRef::Model)).expect("model at the catalog line");
    let name = match def {
        DefRef::Model(i) => lib.models[i].name.clone(),
        DefRef::Subckt(i) => lib.subckts[i].name.clone(),
    };
    let raw = closure_full(&mut lib, def);
    let dialect = lib.files[fid].features.dialect().to_string();
    let conv = convert(&lib, &raw, &dialect);
    let mut modes = Vec::new();
    match only {
        Some(m) => modes.push(m),
        None => {
            if conv.required().is_none() {
                modes.push(Mode::Ltpsa);
            }
            if conv.unsupported().is_none() {
                modes.push(Mode::Native);
            }
        }
    }
    let mut why: Option<String> = None;
    let mut over: Vec<EquivOut> = Vec::new();
    for mode in modes {
        let (d, model) = match mode {
            Mode::Ltpsa => (&raw, name.clone()),
            Mode::Native => (&conv.deck, conv.native_name(&name).to_string()),
        };
        let mut rig = PinRig { deck: d, mode, model, nodes: vec![], timeout: Duration::from_secs(90), dead: false, params: vec![] };
        match try_model_families(&job, &mut rig, &[]) {
            Ok(t) => {
                if let Some(c) = t.chosen {
                    return (Some(c), why);
                }
                over.extend(t.over);
                if let Some(w) = t.why {
                    why = Some(w);
                }
            }
            Err(f) => {
                why = Some(format!("ngspice: {}", f.message.chars().take(200).collect::<String>()));
                if rig.dead {
                    break;
                }
            }
        }
    }
    over.sort_by(|a, b| (a.err / a.limit.max(1e-12)).partial_cmp(&(b.err / b.limit.max(1e-12))).unwrap_or(std::cmp::Ordering::Equal));
    (over.into_iter().next(), why)
}

fn fit(cat: &Catalog, kind: &str, mpn: &str) -> (Option<EquivOut>, Option<String>) {
    fit_with(cat, kind, mpn, None)
}

/// The checks every kept fit passes: a model-params `approx` record, the bench limit normalised to 1, the short
/// user text and the long detail, the plausibility gate.
fn assert_fit<'a>(o: &'a EquivOut, kind: &str, what: &str) -> &'a serde_json::Value {
    assert_eq!(o.status, "fit", "{kind} {}: {}", o.mpn, o.how);
    assert_eq!(o.family, "accurate", "{kind} {}: {}", o.mpn, o.how);
    assert_eq!(o.limit, 1.0, "{}: the transistor-bench limit must be normalised to 1", o.mpn);
    assert!(o.err > 0.0 && o.err.is_finite(), "{}: err {}", o.mpn, o.err);
    assert_eq!(o.over_limit, o.err > 1.0, "{}: over_limit {} vs err {}", o.mpn, o.over_limit, o.err);
    let rec = o.params.as_ref().unwrap_or_else(|| panic!("{}: no model-params record", o.mpn));
    assert_eq!(rec["type"].as_str(), Some(kind), "{}: {}", o.mpn, rec);
    assert_eq!(rec["class"].as_str(), Some("approx"), "{}: {}", o.mpn, rec);
    assert!(rec["params"].is_object(), "{}: no parameters: {}", o.mpn, rec);
    assert_eq!(rec["note"].as_str(), Some(o.how.as_str()), "{}: note must be the short how", o.mpn);
    let detail = rec["detail"].as_str().unwrap_or_else(|| panic!("{}: no detail", o.mpn));
    assert!(detail.len() > 60, "{}: detail too short: {detail}", o.mpn);
    assert_eq!(detail, o.detail.as_str(), "{}: EquivOut.detail must be the record detail", o.mpn);
    // the user text follows the shared rule: at most 240 characters, no model parameter name, no bracket, no
    // semicolon chain (the same check the other families' texts pass)
    let problems = bs_models::equiv_multi::how_problems(&o.how);
    assert!(problems.is_empty(), "{}: {:?}: {}", o.mpn, problems, o.how);
    assert!(o.how.contains(what), "{}: `{}` should name {what}", o.mpn, o.how);
    if o.over_limit {
        assert!(o.how.contains("over the fit limits"), "{}: {}", o.mpn, o.how);
    }
    assert!(rec["gate"].is_object(), "{}: no plausibility gate: {}", o.mpn, rec);
    rec
}

#[test]
fn discrete_cards_are_measured_at_their_size() {
    bs_ngspice::require_ngspice!();
    let cat = Catalog::open(&catalog_dir()).unwrap_or_else(|e| panic!("catalog: {e}"));

    // 2SK3747: the vendor .subckt instantiates the card at W=228740u L=3u AD=228740p; the old bench measured the
    // ngspice default size and got 2.1e5 Ohm for a part whose Rds(on) is about 10.6 Ohm
    let (o, why) = fit(&cat, "nmos", "2SK3747");
    let o = o.unwrap_or_else(|| panic!("2SK3747: no fit ({why:?})"));
    let rec = assert_fit(&o, "nmos", "W 229 mm, L 3.00 um");
    assert_eq!(rec["params"]["level"].as_f64(), Some(3.0), "{}", o.how);
    // the record stores 4 significant digits (0.22874 -> 0.2287)
    assert!((rec["params"]["w"].as_f64().unwrap() - 0.22874).abs() < 1e-4, "{}", rec["params"]);
    assert!((rec["params"]["l"].as_f64().unwrap() - 3e-6).abs() < 1e-12, "{}", rec["params"]);
    assert!((rec["params"]["ad"].as_f64().unwrap() - 228740e-12).abs() < 1e-9, "{}", rec["params"]);
    assert_eq!(rec["sizes"].as_array().map(|a| a.len()), Some(1), "{}", rec["sizes"]);
    let rds = rec["gate"]["rds_on"].as_f64().unwrap();
    let ion = rec["gate"]["ion"].as_f64().unwrap();
    assert!((5.0..=20.0).contains(&rds), "2SK3747 Rds(on) must be a few ohms, got {rds}: {}", o.how);
    assert!(ion > 0.010, "2SK3747 on-current must be above 10 mA, got {ion}: {}", o.how);
    assert_eq!(rec["gate"]["fix"].as_bool(), Some(false), "{}", rec["gate"]);
    assert!(rec["gate"]["flags"].as_array().is_some_and(|a| a.is_empty()), "{}", rec["gate"]);

    // 2SK1058-MICROCAP: the Micro-Cap card carries W=20.8177M (milli) L=2U and a negative VTO; the raw text needs
    // the converted deck (its T_ABS={temp_abs} does not run raw), measured at the card's size
    let (o, why) = fit_with(&cat, "nmos", "2SK1058-MICROCAP", Some(Mode::Native));
    let o = o.unwrap_or_else(|| panic!("2SK1058-MICROCAP: no fit ({why:?})"));
    let rec = assert_fit(&o, "nmos", "W 20.8 mm, L 2.00 um");
    assert!((rec["params"]["w"].as_f64().unwrap() - 20.8177e-3).abs() < 1e-5, "{}", rec["params"]);
    assert!((rec["params"]["l"].as_f64().unwrap() - 2e-6).abs() < 1e-12, "{}", rec["params"]);
    let rds = rec["gate"]["rds_on"].as_f64().unwrap();
    assert!((0.05..=0.6).contains(&rds), "2SK1058 Rds(on) is about 0.24 Ohm, got {rds}: {}", o.how);
    assert_eq!(rec["gate"]["fix"].as_bool(), Some(false), "{}", rec["gate"]);

    // FDV301N_AB: a VDMOS card (a whole vertical device, no size): fitted onto the engine VDMOS
    let (o, why) = fit(&cat, "nmos", "FDV301N_AB");
    let o = o.unwrap_or_else(|| panic!("FDV301N_AB: no fit ({why:?})"));
    let rec = assert_fit(&o, "nmos", "on-resistance 2.07 Ohm");
    assert_eq!(rec["variant"].as_str(), Some("vdmos"), "{}", o.how);
    assert_eq!(rec["gate"]["fix"].as_bool(), Some(false), "{}", rec["gate"]);
    assert!(rec["gate"]["flags"].as_array().is_some_and(|a| a.is_empty()), "{}", rec["gate"]);

    // BD135_137_139: an NPN card from a vendor file that is not UTF-8; Gummel-Poon at its headline figures
    let (o, why) = fit(&cat, "npn", "BD135_137_139");
    let o = o.unwrap_or_else(|| panic!("BD135_137_139: no fit ({why:?})"));
    let rec = assert_fit(&o, "npn", "Current gain 182 at 1 mA");
    let hfe = rec["headline"]["hfe_1m_vendor"].as_f64().unwrap();
    assert!((120.0..=260.0).contains(&hfe), "BD135 hFE at 1 mA is about 180, got {hfe}: {}", o.how);
    assert!((rec["headline"]["vbe_1m_vendor"].as_f64().unwrap() - 0.575).abs() < 0.1, "{}", rec["headline"]);

    // 2SA1142: a PNP card, same record shape
    let (o, why) = fit(&cat, "pnp", "2SA1142");
    let o = o.unwrap_or_else(|| panic!("2SA1142: no fit ({why:?})"));
    let rec = assert_fit(&o, "pnp", "Current gain 197 at 1 mA");
    let hfe = rec["headline"]["hfe_1m_vendor"].as_f64().unwrap();
    assert!((120.0..=280.0).contains(&hfe), "2SA1142 hFE at 1 mA is about 197, got {hfe}: {}", o.how);
    assert_eq!(rec["type"].as_str(), Some("pnp"), "{}", rec["type"]);
}

#[test]
fn process_cards_follow_the_user_size_over_six_sizes() {
    bs_ngspice::require_ngspice!();
    let cat = Catalog::open(&catalog_dir()).unwrap_or_else(|e| panic!("catalog: {e}"));

    // BSIM3_180nm_N: a BSIM3 process card (LMIN = LMAX = 0.18 um on the card); six sizes, one level-3 set, the
    // record carries the real geometry and RD/RS scale with 1/W
    let (o, why) = fit(&cat, "nmos", "BSIM3_180nm_N");
    let o = o.unwrap_or_else(|| panic!("BSIM3_180nm_N: no fit ({why:?})"));
    let rec = assert_fit(&o, "nmos", "L 180 nm, W 1.80 um over six sizes");
    assert_eq!(rec["gate"]["applies"].as_bool(), Some(false), "a process card has no discrete gate: {}", rec["gate"]);
    assert_eq!(rec["params"]["level"].as_f64(), Some(3.0), "{}", o.how);
    assert!((rec["params"]["w"].as_f64().unwrap() - 1.8e-6).abs() < 1e-12, "{}", rec["params"]);
    assert!((rec["params"]["l"].as_f64().unwrap() - 1.8e-7).abs() < 1e-14, "{}", rec["params"]);
    for k in ["tox", "ld", "cgso", "cgdo"] {
        assert!(rec["params"][k].as_f64().is_some_and(|v| v > 0.0), "the record must carry the real {k}: {}", rec["params"]);
    }
    let sizes = rec["sizes"].as_array().unwrap();
    assert_eq!(sizes.len(), 6, "{}", rec["sizes"]);
    let lw: Vec<(f64, f64)> = sizes.iter().map(|s| (s["l"].as_f64().unwrap(), s["w"].as_f64().unwrap())).collect();
    let want = [(1.8e-7, 1.8e-6), (1.8e-7, 1.8e-5), (3.6e-7, 3.6e-6), (3.6e-7, 3.6e-5), (1.8e-6, 1.8e-5), (1.8e-6, 1.8e-4)];
    for (got, want) in lw.iter().zip(want.iter()) {
        assert!((got.0 / want.0 - 1.0).abs() < 1e-6 && (got.1 / want.1 - 1.0).abs() < 1e-6, "size {got:?}, want {want:?}");
    }
    // the same level-3 set holds at every size: all within the 35 % limits, the worst one reported in fit_err
    for s in sizes {
        assert!(s["rms"].as_f64().unwrap() <= 0.35, "{s}");
        assert!(s["rds_err"].as_f64().unwrap() <= 0.35, "{s}");
    }
    let worst = sizes.iter().map(|s| s["rms"].as_f64().unwrap()).fold(0.0_f64, f64::max);
    assert!((rec["fit_err"]["rms"].as_f64().unwrap() - worst).abs() < 1e-6, "fit_err must report the worst size: {}", rec["fit_err"]);
    assert!(o.err <= 1.0 && !o.over_limit, "{}", o.how);
    // the part follows W: ten times the width, ten times the current and one tenth of the series resistance
    let (i0, i1) = (sizes[0]["ion_vendor"].as_f64().unwrap(), sizes[1]["ion_vendor"].as_f64().unwrap());
    assert!((i1 / i0 - 10.0).abs() < 0.5, "the vendor current must follow W (10x): {i0} -> {i1}");
    let (r0, r1) = (sizes[0]["rds_model"].as_f64().unwrap(), sizes[1]["rds_model"].as_f64().unwrap());
    assert!((r0 / r1 - 10.0).abs() < 1.0, "RD/RS must scale with 1/W: {r0} -> {r1}");
    let hl = &rec["headline"];
    assert!(hl["rds_on_vendor"].as_f64().unwrap() > 100.0 && hl["ion_vendor"].as_f64().unwrap() > 0.0, "{hl}");
    assert!(hl["vth_vendor"].as_f64().unwrap() > 0.0 && hl["vth_vendor"].as_f64().unwrap() < 1.0, "BSIM3 180 nm Vth: {hl}");

    // N.1: a BSIM3 card of the 035.L library; its card uses `.param`s of the corner section above it (TT) and
    // LMIN/LMAX = 1.2 um / 20 um
    let (o, why) = fit(&cat, "nmos", "N.1");
    let o = o.unwrap_or_else(|| panic!("N.1: no fit ({why:?})"));
    let rec = assert_fit(&o, "nmos", "L 1.20 um, W 12.0 um over six sizes");
    assert_eq!(rec["gate"]["applies"].as_bool(), Some(false), "{}", rec["gate"]);
    let sizes = rec["sizes"].as_array().unwrap();
    assert_eq!(sizes.len(), 6, "{}", rec["sizes"]);
    let ls: Vec<f64> = sizes.iter().map(|s| s["l"].as_f64().unwrap()).collect();
    assert!((ls[0] - 1.197e-6).abs() < 1e-9 && (ls[2] - 2.394e-6).abs() < 1e-9 && (ls[4] - 11.97e-6).abs() < 1e-9, "{ls:?}");
    assert!((sizes[4]["w"].as_f64().unwrap() / sizes[4]["l"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{}", sizes[4]);
    assert!((sizes[5]["w"].as_f64().unwrap() / sizes[5]["l"].as_f64().unwrap() - 100.0).abs() < 1e-6, "{}", sizes[5]);
    for s in sizes {
        assert!(s["rms"].as_f64().unwrap() <= 0.35 && s["rds_err"].as_f64().unwrap() <= 0.35, "{s}");
    }
    assert!(o.err <= 1.0 && !o.over_limit, "{}", o.how);
    assert!(rec["detail"].as_str().unwrap().contains("LMIN = 1.20e-6 (card)"), "{}", rec["detail"]);
    assert!(rec["detail"].as_str().unwrap().contains("RD/RS scale with 1/W"), "{}", rec["detail"]);
}

#[test]
fn a_non_transistor_accurate_only_card_is_not_this_family() {
    // a diode card: the family applies to MOS / BJT cards only (no card is read, no bench runs; a dummy deck is
    // enough for the family call because `applies` is false)
    let cat = Catalog::open(&catalog_dir()).unwrap_or_else(|e| panic!("catalog: {e}"));
    let (e, path) = entry(&cat, "schottky", "BAS70H");
    let deck = Deck::default();
    for (kind, mode) in [("schottky", "accurate"), ("nmos", "multi")] {
        let job = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: kind.into(), path: path.clone(), line: e.line, native_only: false, mode: mode.into() };
        let mut rig = PinRig { deck: &deck, mode: Mode::Ltpsa, model: "X".into(), nodes: vec![], timeout: Duration::from_secs(1), dead: false, params: vec![] };
        let t = try_model_families(&job, &mut rig, &[]).expect("no bench runs for a job the family does not serve");
        assert!(t.chosen.is_none() && t.over.is_empty(), "{kind} {mode}: {:?}", t.chosen.map(|o| o.family));
    }
}

#[test]
fn a_mos_card_with_no_size_anywhere_is_not_live() {
    // a level-1 NMOS part number with no W/L on an instance line, on the card or in the header text, and no geometry
    // range: the family refuses it with the reason (no default size, no ngspice run)
    let deck = Deck { lines: vec![".model 2SK9999 NMOS (level=1 vto=2 kp=1e-3)".into()], ..Default::default() };
    let job = EquivJob { id: "none".into(), mpn: "2SK9999".into(), kind: "nmos".into(), path: PathBuf::from("nonexistent-2sk9999.lib"), line: 1, native_only: false, mode: "accurate".into() };
    let mut rig = PinRig { deck: &deck, mode: Mode::Ltpsa, model: "2SK9999".into(), nodes: vec![], timeout: Duration::from_secs(1), dead: false, params: vec![] };
    let t = try_model_families(&job, &mut rig, &[]).expect("a card without a size runs no bench");
    assert!(t.chosen.is_none() && t.over.is_empty(), "{:?}", t.chosen.map(|o| o.family));
    assert_eq!(t.why.as_deref(), Some("the card needs W and L"), "the reason must name the missing size: {:?}", t.why);
}
