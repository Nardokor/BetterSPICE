//! Dialect forms of the vendor networks the live view runs element by element: the converted deck must run in ngspice and keep the
//! vendor model's meaning, checked against a circuit of plain elements or a hand calculation.

use bs_models::convert::{convert, Converted};
use bs_models::deck::closure;
use bs_models::ng::{run, Mode, Plot};
use bs_models::Library;
use std::path::Path;
use std::time::Duration;

fn conv(text: &str, root: &str) -> Converted {
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/t.lib"), text);
    let r = lib.find(root).unwrap_or_else(|| panic!("{root} not parsed: {:?}", lib.diags));
    let d = closure(&lib, r);
    let dialect = lib.files[0].features.dialect();
    convert(&lib, &d, dialect)
}

fn ngrun(c: &Converted, bench: &[&str]) -> Plot {
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    let mut lines = vec!["* conv fixture".to_string()];
    lines.extend(c.deck.lines.iter().cloned());
    lines.extend(bench.iter().map(|s| s.to_string()));
    lines.push(".end".into());
    run(&lines, Mode::Ltpsa, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}\n{}", lines.join("\n")))
}

/// `ddt(x)` of a behavioural source: the current of a capacitor. ngspice's own function has no AC part.
#[test]
fn a_time_derivative_has_its_ac_part() {
    let c = conv(".SUBCKT QC a b\nG1 a b VALUE={DDT(2n*V(a,b))}\n.ENDS\n", "QC");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V1 in 0 dc 0 ac 1", "X1 in 0 QC", "C2 in2 0 2n", "V2 in2 0 dc 0 ac 1", ".ac dec 1 1k 1meg"]);
    let (i, want) = (p.cget("i(v1)").unwrap(), p.cget("i(v2)").unwrap());
    for (a, b) in i.iter().zip(want) {
        assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-6 * b.1.abs(), "{a:?} for {b:?}");
    }
}

/// A constant division by 2e-61 inside a behavioural expression: ngspice divides by 1e-32 there.
#[test]
fn a_division_by_a_tiny_constant_keeps_its_value() {
    let c = conv(".SUBCKT DV a b PARAMS: Q=1.60219E-19 VACT=1E-17\nE1 a b VALUE={V(a,b)*0+{1E-60/(Q*Q*850n*VACT)}}\n.ENDS\n", "DV");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a 0 DV", "R1 a 0 1k", ".op"]);
    let want = 1e-60 / (1.60219e-19 * 1.60219e-19 * 850e-9 * 1e-17);
    let got = p.get("v(a)").unwrap()[0];
    assert!((got / want - 1.0).abs() < 1e-9, "{got} for {want}");
}

/// An edge latch past its threshold at the operating point: its node had nothing but the hold capacitor ("singular matrix").
#[test]
fn an_edge_latch_has_an_operating_point_past_its_threshold() {
    let c = conv(".SUBCKT LT X REF S\nES S REF VALUE={IF(V(X) > 0.3, IF(STATE(1, V(X)) < 0.3, TIME, STATE(1, V(S))), STATE(1,V(S)))}\n.ENDS\n", "LT");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["VX x 0 1", "X1 x 0 s LT", ".op"]);
    assert!(p.get("v(s)").unwrap()[0].abs() < 1e-9);
}

/// A Koren pentode below cutoff (`EXP(EX*LOG(negative))`): the screen current is 0, as in his equation 3, and his own
/// expression above cutoff. ngspice stopped there: "-0.3 out of range for log".
#[test]
fn a_pentode_below_cutoff_has_no_screen_current() {
    let c = conv(".SUBCKT P2 2 3 4 PARAMS: MU=8 EX=1.35 KG2=4500\nG2 2 4 VALUE={(EXP(EX*(LOG((V(2,4)/MU)+V(3,4)))))/KG2}\n.ENDS\n", "P2");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V2 s 0 80", "VG g 0 0", "X1 s g 0 P2", ".dc VG -20 0 5"]);
    let i = p.get("i(v2)").unwrap();
    for (vg, i) in p.x.iter().zip(i) {
        let want = if vg + 10.0 > 0.0 { (vg + 10.0f64).powf(1.35) / 4500.0 } else { 0.0 };
        assert!((-i - want).abs() < 1e-6 * want + 1e-12, "{vg} V: {i} for {want}");
    }
}

/// A ground pin named `0` on a net of its own: 1 V over 1 kOhm to the pin and 1 kOhm on to ground is 0.5 V. ngspice tied the pin to ground.
#[test]
fn a_pin_named_0_is_not_the_circuit_ground() {
    let c = conv(".SUBCKT PZ 1 0\nR1 1 0 1k\n.ENDS\n", "PZ");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V1 a 0 1", "X1 a g PZ", "R2 g 0 1k", ".op"]);
    assert!((p.get("v(g)").unwrap()[0] - 0.5).abs() < 1e-6);
}

/// Assignments in brackets of their own further along a model card (`LEVEL=1 (VTO=0.4 LOT=0.025 DEV=0.002) KP=1m`).
#[test]
fn a_bracket_group_inside_a_model_card_is_read_as_its_assignments() {
    let c = conv(".SUBCKT SW d g s\nM1 d g s s ENH W=10u L=1u\n.MODEL ENH NMOS LEVEL=1\n+ (VTO=0.4 LOT=0.025 DEV=0.002) KP=1m\n+ LAMBDA = (0.01+0.01)\n.ENDS\n", "SW");
    let t = c.deck.text().to_ascii_lowercase();
    assert!(t.contains("vto=0.4 ") && !t.contains("lot"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["VD d 0 5", "VG g 0 1.4", "X1 d g 0 SW", ".op"]);
    // 1/2 KP W/L (1.4 - 0.4)^2 (1 + LAMBDA 5) = 5.5 mA
    let i = -p.get("i(vd)").unwrap()[0];
    assert!((i - 5.5e-3).abs() < 1e-6, "{i}");
}

/// PWR, PWRS and TABLE as PSpice defines them, in the vendor's own text: ngspice's PSpice mode gave 0 for a negative base and ran a table on past its ends.
#[test]
fn a_negative_power_and_a_tables_ends_read_as_pspice_defines_them() {
    let text = ".SUBCKT F a p s t\nE1 p 0 VALUE={PWR(V(a),1.5)}\nE2 s 0 VALUE={PWRS(V(a),1.5)}\nE3 t 0 VALUE={TABLE(V(a),-1,0,1,4)}\n.ENDS\n";
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/t.lib"), text);
    let raw = closure(&lib, lib.find("F").unwrap());
    let c = conv(text, "F");
    bs_ngspice::require_ngspice!();
    for deck in [&raw.lines, &c.deck.lines] {
        let mut lines = vec!["* fixture".to_string()];
        lines.extend(deck.iter().cloned());
        lines.extend(["VA a 0 0", "X1 a p s t F", "R1 p 0 1k", "R2 s 0 1k", "R3 t 0 1k", ".dc VA -2 2 1", ".end"].map(String::from));
        let p = run(&lines, Mode::Ltpsa, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}"));
        for (k, x) in [-2.0f64, -1.0, 0.0, 1.0, 2.0].into_iter().enumerate() {
            let m = x.abs().powf(1.5);
            for (n, want) in [("v(p)", m), ("v(s)", if x < 0.0 { -m } else { m }), ("v(t)", (2.0 * (x + 1.0)).clamp(0.0, 4.0))] {
                let got = p.get(n).unwrap()[k];
                assert!((got - want).abs() < 1e-6, "{n} at {x} V: {got} for {want}");
            }
        }
    }
}
