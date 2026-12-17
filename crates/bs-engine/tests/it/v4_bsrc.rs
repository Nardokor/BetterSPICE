//! The behavioural source `bsrc` (devices/bsrc.rs): SPICE B sources and E / G VALUE expressions of vendor networks.
//! Each case against an outside reference: the engine's own linear parts for linear expressions, Kirchhoff's law at the
//! solution of a nonlinear one, the closed form of a time function (V4).
use crate::common;
use bs_engine::analysis;
use common::*;

#[test]
fn a_linear_expression_is_the_linear_controlled_source() {
    // G: 1 mS * v(c) into 1 kOhm, E: 3 * v(c)
    for (ty, p, q) in [
        ("bsrc", r#"{"out":"i","expr":"1e-3*v(2,3)"}"#, ("vccs", r#"{"gm":1e-3}"#)),
        ("bsrc", r#"{"out":"v","expr":"3*v(2)-0.5"}"#, ("vcvs", r#"{"gain":3}"#)),
    ] {
        let b = net(&[("V1", "vdc", &["c", "0"], r#"{"v":1.7}"#), ("B1", ty, &["o", "0", "c", "0"], p), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
        let r = net(&[("V1", "vdc", &["c", "0"], r#"{"v":1.7}"#), ("E1", q.0, &["o", "0", "c", "0"], q.1), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
        let (ob, or) = (analysis::op(&b).unwrap(), analysis::op(&r).unwrap());
        let off = if q.0 == "vcvs" { -0.5 } else { 0.0 };
        // the engine's vccs is SPICE's G: gm v flows from + through the source to -, as a B source's I=
        let want = v(&or, "o") + off;
        assert!((v(&ob, "o") - want).abs() < 1e-9, "{p}: {} vs {want}", v(&ob, "o"));
    }
}

#[test]
fn a_tube_law_meets_kirchhoff_at_its_operating_point() {
    // a vacuum diode i = uramp(v)^1.5 / 2133.33 fed from 50 V through 10 kOhm (EZ80-style rectifier models)
    let c = net(&[("V1", "vdc", &["in", "0"], r#"{"v":50}"#), ("R1", "res", &["in", "a"], r#"{"r":10000}"#), ("B1", "bsrc", &["a", "0", "a", "0"], r#"{"out":"i","expr":"uramp(v(2,3))^1.5/2133.33"}"#)]);
    let op = analysis::op(&c).unwrap();
    let va = v(&op, "a");
    let (ir, ib) = ((50.0 - va) / 1e4, va.max(0.0).powf(1.5) / 2133.33);
    assert!(va > 1.0 && va < 50.0, "{va}");
    // to the Newton tolerance (reltol 1e-3 on the step, the solution far closer)
    assert!((ir - ib).abs() <= 1e-6 * ir.abs(), "R1 {ir} A, tube {ib} A at {va} V");
}

#[test]
fn a_sensed_current_controls_the_output() {
    // V = 100 Ohm * i(sense) with the sense branch in series with 1 kOhm from 2 V
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":2}"#),
        ("R1", "res", &["in", "s"], r#"{"r":1000}"#),
        ("H1", "bsrc", &["o", "0", "s", "0"], r#"{"out":"v","ns":1,"expr":"100*i(0)+tanh(i(0)*1000)"}"#),
        ("RL", "res", &["o", "0"], r#"{"r":50}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    let i: f64 = 2.0 / 1000.0;
    let want = 100.0 * i + (i * 1000.0).tanh();
    assert!((v(&op, "o") - want).abs() < 1e-9, "{} vs {want}", v(&op, "o"));
}

#[test]
fn time_runs_as_the_transient_time() {
    let b = net(&[("B1", "bsrc", &["o", "0"], r#"{"out":"v","expr":"2*sin(6283.185307179586*time)+0.25"}"#), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
    let w = analysis::tran(&b, 2e-3, 1e-6).unwrap();
    for t in [0.1e-3, 0.37e-3, 1.05e-3, 1.8e-3] {
        let want = 2.0 * (6283.185307179586_f64 * t).sin() + 0.25;
        assert!((wave_at(&w, "V(o)", t) - want).abs() < 2e-3, "{t}: {} vs {want}", wave_at(&w, "V(o)", t));
    }
    // at the DC point time is 0
    assert!((v(&analysis::op(&b).unwrap(), "o") - 0.25).abs() < 1e-12);
}

#[test]
fn the_small_signal_gain_is_the_slope_at_the_operating_point() {
    // E = 0.1 v^2 at v = 2 V: slope 0.4, against a linear vcvs of gain 0.4
    let mk = |e: (&str, &str)| net(&[("V1", "vdc", &["c", "0"], r#"{"v":2}"#), ("E1", e.0, &["o", "0", "c", "0"], e.1), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
    let a = analysis::ac(&mk(("bsrc", r#"{"out":"v","expr":"0.1*v(2)^2"}"#)), "V1", 1e3, 1e6, 3).unwrap();
    let b = analysis::ac(&mk(("vcvs", r#"{"gain":0.4}"#)), "V1", 1e3, 1e6, 3).unwrap();
    let (sa, sb) = (a.get("V(o)").unwrap(), b.get("V(o)").unwrap());
    for k in 0..sa.mag_db.len() {
        assert!((sa.mag_db[k] - sb.mag_db[k]).abs() < 1e-9, "{} vs {}", sa.mag_db[k], sb.mag_db[k]);
    }
}

#[test]
fn a_bad_expression_is_a_parameter_error_not_a_panic() {
    let r = net_unchecked(&[("B1", "bsrc", &["o", "0"], r#"{"out":"v","expr":"2*foo(time)"}"#), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
    let msg = match r {
        Ok(c) => analysis::op(&c).err().map(|d| d[0].message.clone()).unwrap_or_default(),
        Err(d) => d[0].message.clone(),
    };
    assert!(msg.contains("foo"), "{msg}");
}

/// A network package whose unit holds a box pin against the circuit ground inside the model (a vcvs `pins [1, 2, 0, 2]`
/// of a 2-pin box: ground = pin 2; V4's records have B sources `V(PF) = ...` and ripple sources so). The structure check
/// indexed the part's nets with the ground marker and panicked (a panic stops the WASM live view); it loads and solves,
/// as its parts drawn flat would: V(out) = 2 V(in).
#[test]
fn a_network_unit_with_a_voltage_branch_on_the_ground_loads() {
    let rec = r#"{"type":"multi","p":{},"units":[{"type":"vcvs","p":{"gain":2},"pins":[1,2,0,2]},{"type":"res","p":{"r":1000},"pins":[0,2]}]}"#;
    let xp = format!(r#"{{"pinout":"IN:l OUT:r","model":"T","equiv":{rec}}}"#);
    let c = net(&[("V1", "vdc", &["a", "0"], r#"{"v":1.5}"#), ("X1", "subckt", &["a", "o"], xp.as_str()), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "o") - 3.0).abs() < 1e-9, "{}", v(&op, "o"));
}

/// A division whose divisor is 0 V at the first Newton iterate (`v(a,b)/v(x)` with x held up by a current
/// source) converges. Numerator and divisor are both 0 at the first iterate (0/0); the value is ngspice's PTdivide and
/// the slopes are bounded (1e9), so the matrix is not read as singular; x is then 1 A into 1 Ohm = 1 V. (Vishay's
/// voltage-driven NTC has this shape: a conductance `V(RP,RN)/V(AOUT)` whose carrier AOUT starts at 0 V.)
#[test]
fn a_division_by_a_divisor_that_starts_at_zero_converges() {
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":2}"#),
        ("R1", "res", &["in", "a"], r#"{"r":1000}"#),
        ("I1", "idc", &["x", "0"], r#"{"i":1}"#),
        ("R2", "res", &["x", "0"], r#"{"r":1}"#),
        ("B1", "bsrc", &["a", "b", "a", "b", "x"], r#"{"out":"i","expr":"v(2,3)/v(4)"}"#),
        ("RB", "res", &["b", "0"], r#"{"r":1e6}"#),
    ]);
    let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    // x: 1 A into 1 Ohm. At the solution: (Va - Vb)/Vx = Vb/1e6 and (2 - Va)/1000 = Vb/1e6, with Vx = 1 V
    let vb = 2.0 / 1.001001;
    assert!((v(&op, "x") - 1.0).abs() < 1e-6, "V(x) = {}", v(&op, "x"));
    assert!((v(&op, "b") - vb).abs() < 1e-5, "V(b) = {} (want {vb})", v(&op, "b"));
    assert!((v(&op, "a") - vb * 1.000001).abs() < 1e-5, "V(a) = {} (want {})", v(&op, "a"), vb * 1.000001);
}
