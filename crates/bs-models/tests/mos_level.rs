//! A BSIM3v3 power MOSFET numbered LEVEL=8 (LTspice, onsemi's PSpice library) or LEVEL=7 (PSpice) in the mode Simulate runs vendor text in, where 8 is
//! BSIM4: CPH6444 had 69 Ohm at 4 V on the gate there instead of 95 mOhm (datasheet: 81 mOhm typical). That mode also loses the parameters before LEVEL=7 or 8.
use bs_models::convert::convert;
use bs_models::deck::closure;
use bs_models::ng::{run, Mode};
use bs_models::parse::Library;
use std::path::Path;
use std::time::Duration;

fn part(level: u32, last: bool) -> String {
    let (first, end) = if last { (String::new(), format!(" LEVEL={level}")) } else { (format!("LEVEL={level}"), String::new()) };
    format!(
        ".subckt PWR 1 2 3 params: rb=15m\nM1 1 4 3 5 MP W=1 L=1u\nRG 2 4 14\nRB 3 5 {{rb}}\n.model MP NMOS ({first}\n+ VERSION=3.2 TOX=7e-8 VTH0=2.5 K1=3.9 K2=-0.04\n+ NLX=4.7e-7 U0=620 UA=7.9e-9 VSAT=1.75e5 RDSW=400{end})\n.ends\n"
    )
}

/// The drain current at 4 V on the gate and 0.1 V on the drain.
fn current(deck: &[String], mode: Mode) -> f64 {
    let mut l = vec!["* level".to_string()];
    l.extend(deck.iter().cloned());
    l.extend(["vg g 0 4", "vd d 0 0.1", "x1 d g 0 PWR", ".dc vd 0.1 0.2 0.1", ".end"].map(String::from));
    -run(&l, mode, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}\n{}", l.join("\n"))).get("i(vd)").unwrap()[0]
}

#[test]
fn a_bsim3_card_is_bsim3_whatever_its_number() {
    bs_ngspice::require_ngspice!();
    let named: Vec<String> = part(49, false).lines().map(String::from).collect();
    let want = current(&named, Mode::Native);
    assert!(want > 0.1, "{want}");
    for (level, last) in [(7, false), (8, false), (49, false), (7, true), (8, true), (49, true)] {
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/t.lib"), &part(level, last));
        assert_eq!(lib.files[0].features.dialect(), "pspice");
        let raw = closure(&lib, lib.find("PWR").unwrap());
        let conv = convert(&lib, &raw, "pspice").deck;
        for (what, lines, mode) in [("vendor text", &raw.lines, Mode::Ltpsa), ("converted", &conv.lines, Mode::Ltpsa), ("converted, native", &conv.lines, Mode::Native)] {
            let got = current(lines, mode);
            assert!((got / want - 1.0).abs() < 1e-6, "LEVEL={level}, last {last}, {what}: {got} A, BSIM3v3 {want} A");
        }
    }
}

/// A 90 nm NMOS of the shape of a public LEVEL=7 card whose LEVEL stands after most of its parameters. ngspice's PSpice mode lost all of those: the
/// device kept the default threshold, mobility and doping, and the vendor card had 944 ohm for 378.
#[test]
fn the_parameters_before_the_level_count() {
    bs_ngspice::require_ngspice!();
    let card = |level: &str| {
        format!(
            ".model n90 nmos mobmod = 1 capmod = 2 vth0 = 0.26 nch = 9.7e+17 nlx = 4.8e-08 k1 = 0.395 k2 = 0.01 dvt0 = 1 dvt1 = 0.4\n+ ua = -6e-10 ub = 8e-19 vsat = 1.1e+05 rdsw = 180 nfactor = 1.5 lint = 1.5e-08 elm = 5 {level} cj = 0.0015 xj = 4e-08\n+ tox = 2.5e-09 u0 = 1.8e-02\n"
        )
    };
    let ohm = |deck: &[String], mode: Mode| {
        let mut l = vec!["* n90".to_string()];
        l.extend(deck.iter().cloned());
        l.extend(["vg g 0 1.46", "vd d 0 0.05", "m1 d g 0 0 n90 w=3.5u l=0.35u", ".dc vd 0.05 0.1 0.05", ".end"].map(String::from));
        -0.05 / run(&l, mode, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}\n{}", l.join("\n"))).get("i(vd)").unwrap()[0]
    };
    let named: Vec<String> = card("level = 49").lines().map(String::from).collect();
    let want = ohm(&named, Mode::Native);
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/n90.lib"), &card("level = 7"));
    let raw = closure(&lib, lib.find("n90").unwrap());
    let conv = convert(&lib, &raw, "pspice").deck;
    for (what, lines, mode) in [("vendor text", &raw.lines, Mode::Ltpsa), ("converted", &conv.lines, Mode::Ltpsa), ("converted, native", &conv.lines, Mode::Native)] {
        let got = ohm(lines, mode);
        assert!((got / want - 1.0).abs() < 1e-6, "{what}: {got} ohm, LEVEL=49 {want} ohm");
    }
}
