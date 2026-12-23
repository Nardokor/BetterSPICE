//! Datasheet parameters of the generic voltage reference, op-amp, comparator and regulator blocks (0.6.1). Every new key
//! is off until the part sets it (the default model is untouched) and each one moves the result as its datasheet line
//! says: the expected numbers are hand calculations (the formulas are written next to each check).
use crate::common;
use bs_engine::*;
use common::*;
use std::f64::consts::PI;

fn op_of(parts: &[(&str, &str, &[&str], &str)]) -> OpResult {
    analysis::op(&net(parts)).unwrap()
}
fn op_var(parts: &[(&str, &str, &[&str], &str)], vars: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, vars)).unwrap()
}

// ------------------------------------------------------------------------------------------------ series reference

#[test]
fn vref_tempco_moves_the_voltage() {
    // V = v (1 + tc dT + tc2 dT^2) with dT = temp - tnom, then the divider with the 0.1 ohm output resistance
    let go = |extra: &str| {
        let p = format!(r#"{{"v":2.5,"rout":0.1{extra}}}"#);
        v(&op_of(&[("U1", "vref", &["out", "0"], &p), ("RL", "res", &["out", "0"], r#"{"r":1000}"#)]), "out")
    };
    let base = go("");
    assert!((base - 2.5 * 1000.0 / 1000.1).abs() < 1e-12);
    // the keys at their defaults: the same bits as no keys
    assert_eq!(go(r#","tc":0,"tc2":0,"temp":25,"tnom":25"#).to_bits(), base.to_bits());
    let want = 2.5 * (1.0 + 1e-6 * (20.0 * 100.0 + (-0.5) * 100.0 * 100.0)) * 1000.0 / 1000.1;
    assert!((go(r#","tc":20,"tc2":-0.5,"temp":125"#) - want).abs() < 1e-12, "{} vs {want}", go(r#","tc":20,"tc2":-0.5,"temp":125"#));
    // below the model temperature the drift goes the other way
    let cold = 2.5 * (1.0 + 1e-6 * (20.0 * -50.0)) * 1000.0 / 1000.1;
    assert!((go(r#","tc":20,"temp":-25"#) - cold).abs() < 1e-12);
}

#[test]
fn vref_current_limit_caps_the_sourced_current() {
    // 10 ohm load on 2.5 V: 0.2475 A wanted; the limiter x / (1 + (x/ilim)^4)^(1/4) keeps it at ilim (50 mA)
    let go = |extra: &str| {
        let p = format!(r#"{{"v":2.5,"rout":0.1{extra}}}"#);
        v(&op_of(&[("U1", "vref", &["out", "0"], &p), ("RL", "res", &["out", "0"], r#"{"r":10}"#)]), "out") / 10.0
    };
    assert!((go("") - 2.5 / 10.1).abs() < 1e-12);
    let i = go(r#","ilim":0.05"#);
    // solve I = lim((2.5 - 10 I) / 0.1) by bisection
    let lim = |x: f64| x / (1.0 + (x / 0.05f64).powi(4)).sqrt().sqrt();
    let (mut a, mut b) = (0.0f64, 0.25f64);
    for _ in 0..200 {
        let m = 0.5 * (a + b);
        if lim((2.5 - 10.0 * m) / 0.1) > m {
            a = m
        } else {
            b = m
        }
    }
    assert!((i - a).abs() < 1e-9, "{i} vs {a}");
    assert!(i < 0.0501 && i > 0.049);
    // a load that draws less than the limit is not touched (2.5 V into 1 k)
    let p = r#"{"v":2.5,"rout":0.1,"ilim":0.05}"#;
    let light = v(&op_of(&[("U1", "vref", &["out", "0"], p), ("RL", "res", &["out", "0"], r#"{"r":1000}"#)]), "out");
    assert!((light - 2.5 * 1000.0 / 1000.1).abs() < 1e-6, "{light}");
}

fn ac_gain(c: &Circuit, name: &str, f: f64) -> f64 {
    let r = analysis::ac(c, "V1", f, f, 1).unwrap();
    r.series.iter().find(|s| s.name == name).unwrap().mag_db[0]
}

/// Output transfer of the loop reference with a capacitor C (ESR r) and a 1 k injection resistor, written out:
/// Zeq = 1 / ((1 + G) / rol + Yc), G = a0 / ((1 + s/wp1) (1 + s/wp2)), Yc = sC / (1 + s C r), out / V1 = Zeq / (1k + Zeq).
fn loop_ref(f: f64, c: f64, esr: f64, fu: f64, rol: f64, rout: f64, fp2: f64) -> f64 {
    let a0 = rol / rout - 1.0;
    let fp1 = fu / a0;
    let s = num(0.0, 2.0 * PI * f);
    let g = div(num(a0, 0.0), mul(add(num(1.0, 0.0), sc(s, 1.0 / (2.0 * PI * fp1))), add(num(1.0, 0.0), sc(s, 1.0 / (2.0 * PI * fp2)))));
    let yc = div(mul(s, num(c, 0.0)), add(num(1.0, 0.0), sc(mul(s, num(c, 0.0)), esr)));
    let zeq = div(num(1.0, 0.0), add(sc(add(num(1.0, 0.0), g), 1.0 / rol), yc));
    let t = div(zeq, add(num(1000.0, 0.0), zeq));
    20.0 * (t.0 * t.0 + t.1 * t.1).sqrt().log10()
}
// a minimal complex type: (re, im)
type Cx = (f64, f64);
fn num(re: f64, im: f64) -> Cx {
    (re, im)
}
fn add(a: Cx, b: Cx) -> Cx {
    (a.0 + b.0, a.1 + b.1)
}
fn mul(a: Cx, b: Cx) -> Cx {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn div(a: Cx, b: Cx) -> Cx {
    let d = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}
fn sc(a: Cx, k: f64) -> Cx {
    (a.0 * k, a.1 * k)
}

fn loop_circuit(c: f64, esr: f64, extra: &str) -> Circuit {
    let p = format!(r#"{{"v":2.5,"rout":0.1,"fu":1e6,"rol":100{extra}}}"#);
    let pc = format!(r#"{{"c":{c},"esr":{esr}}}"#);
    net(&[
        ("U1", "vref", &["out", "0"], &p),
        ("V1", "vsin", &["src", "0"], r#"{"amp":0,"freq":1000}"#),
        ("RI", "res", &["src", "out"], r#"{"r":1000}"#),
        ("C1", "cap", &["out", "0"], &pc),
    ])
}

#[test]
fn vref_buffer_loop_follows_its_transfer_function_and_rings_with_a_capacitor() {
    // the engine against the closed-form transfer, across the loop's crossover
    for &(c, esr) in &[(10e-9, 0.0), (1e-6, 0.0), (1e-6, 10.0), (100e-9, 1.0)] {
        let ckt = loop_circuit(c, esr, "");
        for &f in &[300.0, 3e3, 3e4, 1e5, 4e5, 3e6] {
            let got = ac_gain(&ckt, "V(out)", f);
            let want = loop_ref(f, c, esr, 1e6, 100.0, 0.1, 1e7);
            assert!((got - want).abs() < 1e-6, "C {c} esr {esr} f {f}: {got} dB vs {want} dB");
        }
    }
    // the datasheet story: no capacitor-ESR means peaking at the crossover (a phase margin of 3 degrees), 10 ohm ESR
    // damps it (81 degrees): the peak of the output impedance falls by more than 10 dB
    let peak = |c: f64, esr: f64| {
        let ckt = loop_circuit(c, esr, "");
        (0..60).map(|k| ac_gain(&ckt, "V(out)", 1e3 * 10f64.powf(k as f64 / 15.0))).fold(f64::NEG_INFINITY, f64::max)
    };
    let (bad, good) = (peak(1e-6, 0.0), peak(1e-6, 10.0));
    assert!(bad - good > 10.0, "{bad} vs {good}");
    // a load step rings with the bad capacitor (the peak overshoot) and not with the damped one
    let step = |esr: f64| {
        let pc = format!(r#"{{"c":1e-6,"esr":{esr}}}"#);
        let ckt = net(&[
            ("U1", "vref", &["out", "0"], r#"{"v":2.5,"rout":0.1,"fu":1e6,"rol":100}"#),
            ("V2", "vpulse", &["p", "0"], r#"{"v1":0,"v2":1,"delay":1e-5,"rise":1e-7,"fall":1e-7,"width":4e-4,"period":1e-3}"#),
            ("RI", "res", &["p", "out"], r#"{"r":1000}"#),
            ("C1", "cap", &["out", "0"], &pc),
        ]);
        let w = analysis::tran(&ckt, 3e-4, 1e-7).unwrap();
        let y = wave(&w, "V(out)");
        // swings after the step: count the sign changes of the deviation from the final value (settled mean)
        let fin = y[y.len() - 1];
        let dev: Vec<f64> = y.iter().map(|x| x - fin).collect();
        dev.windows(2).filter(|p| p[0] * p[1] < 0.0 && p[0].abs() + p[1].abs() > 1e-5).count()
    };
    assert!(step(0.0) >= 6, "ringing crossings {}", step(0.0));
    assert!(step(10.0) <= 2, "damped crossings {}", step(10.0));
}

#[test]
fn vref_loop_keeps_the_dc_output_exact_and_the_load_regulation() {
    // the loop does not change the DC numbers: 2.5 V behind 0.1 ohm
    let p = r#"{"v":2.5,"rout":0.1,"fu":1e6,"rol":100,"fp2":5e6}"#;
    let o = op_of(&[("U1", "vref", &["out", "0"], p), ("RL", "res", &["out", "0"], r#"{"r":250}"#)]);
    assert!((v(&o, "out") - 2.5 * 250.0 / 250.1).abs() < 1e-9, "{}", v(&o, "out"));
    let o = op_of(&[("U1", "vref", &["out", "0"], p)]);
    assert!((v(&o, "out") - 2.5).abs() < 1e-12);
}

#[test]
fn vref_noise_adds_its_density_at_the_output() {
    // 10 nV/rtHz behind 0.1 ohm into a 1 kohm load: V(out)^2 density = (en rL/(rL + rout))^2 + the resistors' thermal noise
    let run = |extra: &str| {
        let p = format!(r#"{{"v":2.5,"rout":0.1{extra}}}"#);
        let c = net(&[("U1", "vref", &["out", "0"], &p), ("RL", "res", &["out", "0"], r#"{"r":1000}"#), ("V1", "vdc", &["x", "0"], r#"{"v":0}"#), ("RX", "res", &["x", "out"], r#"{"r":1e9}"#)]);
        let o = analysis::SimOptions::for_circuit(&c);
        noise::noise(&c, "out", "V1", 10.0, 1e5, 4, &o).unwrap().onoise[0]
    };
    let (a, b) = (run(""), run(r#","en":10"#));
    let want = (a * a + (10e-9 * 1000.0 / 1000.1f64).powi(2)).sqrt();
    assert!((b - want).abs() / want < 1e-3, "{b} vs {want}");
    // with a 1/f corner of 100 Hz the density at 10 Hz is sqrt(1 + 100 / 10) times the white one
    let c1 = run(r#","en":10,"en_fc":100"#);
    let flick = (a * a + (10e-9 * 1000.0 / 1000.1f64).powi(2) * (1.0 + 100.0 / 10.0)).sqrt();
    assert!((c1 - flick).abs() / flick < 1e-3, "{c1} vs {flick}");
}

#[test]
fn vref_initial_accuracy_is_toleranced() {
    // `tol` on a reference (the datasheet initial accuracy) feeds the Tolerance analysis, which moves `v`
    let c = net(&[("U1", "vref", &["out", "0"], r#"{"v":2.5,"tol":0.2}"#), ("RL", "res", &["out", "0"], r#"{"r":1000}"#)]);
    let t = tolerance::tol_parts(&c);
    assert!(t.iter().any(|p| p.id == "U1" && p.key == "v" && (p.tol - 0.002).abs() < 1e-12), "{t:?}");
    // a reference without `tol` is exact
    let c = net(&[("U1", "vref", &["out", "0"], r#"{"v":2.5}"#)]);
    assert!(tolerance::tol_parts(&c).iter().all(|p| p.id != "U1"));
}

// ------------------------------------------------------------------------------------------------ shunt reference

fn shunt(extra: &str, vcc: f64, divider: bool) -> OpResult {
    let p = format!(r#"{{"v":2.5{extra}}}"#);
    let pv = format!(r#"{{"v":{vcc}}}"#);
    let mut parts: Vec<(&str, &str, &[&str], &str)> = vec![("V1", "vdc", &["in", "0"], &pv), ("R1", "res", &["in", "k"], r#"{"r":1000}"#), ("U1", "vref", &["k", "0", "r"], &p)];
    if divider {
        parts.push(("RA", "res", &["k", "r"], r#"{"r":10000}"#));
        parts.push(("RB", "res", &["r", "0"], r#"{"r":10000}"#));
    } else {
        parts.push(("RW", "res", &["k", "r"], r#"{"r":0.001}"#));
    }
    op_var(&parts, &[("U1", "shunt")])
}

#[test]
fn shunt_ref_pin_current_dynamic_impedance_and_headroom() {
    // regulation: ref - anode = 2.5 V, so V(k) = 2.5 + RA (2.5 / RB + iref) = 5 V + 10 k iref, plus Ik zka (the error amp gain)
    let base = v(&shunt("", 12.0, true), "k");
    assert!((base - 5.0).abs() < 0.01, "{base}");
    let i_r = v(&shunt(r#","iref":2e-6"#, 12.0, true), "k");
    assert!((i_r - base - 10000.0 * 2e-6).abs() < 2e-4, "iref moved k by {}", i_r - base);
    // zka: the ref pin sits Ik zka above the set voltage (Ik = 7 mA, zka 0.2 ohm: 1.4 mV, times the divider ratio 2)
    let z = v(&shunt(r#","zka":0.2"#, 12.0, true), "k");
    let ik = (12.0 - z) / 1000.0;
    assert!((z - (5.0 + 2.0 * ik * 0.2)).abs() < 2e-4 + 2.0 * 0.02 * ik, "{z} Ik {ik}");
    assert!(z - base > 1e-3);
    // headroom: with vkmin above the 2.5 V the ref-tied part settles at about vkmin instead of regulating at 2.5 V
    let tied = |extra: &str| v(&shunt(extra, 12.0, false), "k");
    assert!((tied("") - 2.5).abs() < 0.01);
    let hi = tied(r#","vkmin":3"#);
    assert!(hi > tied("") + 0.01 && hi < 3.1, "{hi}");
    // tempco: 100 ppm/degC over 100 degC: +1 %
    let hot = tied(r#","tc":100,"temp":125"#);
    assert!((hot - 2.5 * 1.01).abs() < 0.01, "{hot}");
    // cathode current limit: 9.5 mA would flow; at 5 mA the cathode rises to the supply minus the 5 mA drop
    let lim = shunt(r#","ilim":0.005"#, 12.0, false);
    let k = v(&lim, "k");
    assert!(k > 6.9 && k < 7.6, "{k}");
}

#[test]
fn shunt_loop_poles_peak_the_output_impedance_with_a_cathode_capacitor() {
    let make = |extra: &str| {
        let p = format!(r#"{{"v":2.5,"zka":0.2{extra}}}"#);
        net_var(
            &[
                ("U1", "vref", &["k", "0", "r"], &p),
                ("V1", "vsin", &["in", "0"], r#"{"amp":0,"freq":1000,"offset":12}"#),
                ("RS", "res", &["in", "k"], r#"{"r":1000}"#),
                ("RA", "res", &["k", "r"], r#"{"r":10000}"#),
                ("RB", "res", &["r", "0"], r#"{"r":10000}"#),
                ("C1", "cap", &["k", "0"], r#"{"c":1e-7}"#),
            ],
            &[("U1", "shunt")],
        )
    };
    let peak = |ckt: &Circuit| (0..48).map(|k| ac_gain(ckt, "V(k)", 1e3 * 10f64.powf(k as f64 / 12.0))).fold(f64::NEG_INFINITY, f64::max);
    let ideal = peak(&make(""));
    let poled = peak(&make(r#","fgm":1e5,"fp2":2e6"#));
    // an ideal gain stage only sees the cathode capacitor; two poles in the gain stage peak it by tens of dB
    assert!(poled - ideal > 6.0, "{poled} vs {ideal}");
}

// ------------------------------------------------------------------------------------------------ op-amp

fn follower(extra: &str, vs: f64, vcc: f64, rs: f64, rf: f64) -> OpResult {
    let p = format!(r#"{{"gain":1e5,"gbw":1e6,"slew":1e6,"rail":0.1,"rout":50{extra}}}"#);
    let (pv, pi) = (format!(r#"{{"v":{vcc}}}"#), format!(r#"{{"v":{vs}}}"#));
    let (prs, prf) = (format!(r#"{{"r":{rs}}}"#), format!(r#"{{"r":{rf}}}"#));
    op_var(
        &[
            ("U1", "opamp", &["ip", "in", "out", "vcc", "0"], &p),
            ("V1", "vdc", &["vcc", "0"], &pv),
            ("V2", "vdc", &["s", "0"], &pi),
            ("RS", "res", &["s", "ip"], &prs),
            ("RF", "res", &["out", "in"], &prf),
        ],
        &[("U1", "5pin")],
    )
}

#[test]
fn opamp_offset_drift_and_bias_currents() {
    // follower: vout = vin + vos_eff; vos_eff = vos + vos_tc 1e-6 (temp - tnom)
    let o = |extra: &str| v(&follower(extra, 2.0, 5.0, 1.0, 1.0), "out");
    let base = o("");
    assert!((base - 2.0).abs() < 1e-4, "{base}");
    let same = o(r#","vos":0,"vos_tc":0,"ib":0,"ios":0"#);
    assert_eq!(same.to_bits(), base.to_bits());
    let d = o(r#","vos":1e-3,"vos_tc":5,"temp":45"#) - base;
    assert!((d - (1e-3 + 5e-6 * 20.0)).abs() < 1e-6, "{d}");
    // bias: vout = vs - ibp Rs + ibn Rf; equal bias currents with equal resistors cancel, the offset current does not:
    // ibp - ibn = ios, vout = vs - ios R
    let r = 100e3;
    let ib = follower(r#","ib":100e-9"#, 2.0, 5.0, r, r);
    assert!((v(&ib, "out") - 2.0).abs() < 2e-5, "{}", v(&ib, "out"));
    let ios = follower(r#","ib":100e-9,"ios":20e-9"#, 2.0, 5.0, r, r);
    assert!((v(&ios, "out") - (2.0 - 20e-9 * r)).abs() < 2e-5, "{}", v(&ios, "out"));
    // the + input draws ib + ios / 2 = 110 nA from its source
    let src = -pin_current(&ios, "V2", 0);
    assert!((src - 110e-9).abs() < 2e-9, "{src}");
}

fn pin_current(o: &OpResult, part: &str, pin: usize) -> f64 {
    let k = o.part_ids.iter().position(|p| p == part).unwrap();
    o.pin_i[k][pin]
}

#[test]
fn opamp_cmrr_and_psrr_shift_the_offset() {
    let o = |extra: &str, vs: f64, vcc: f64| v(&follower(extra, vs, vcc, 1.0, 1.0), "out");
    let base = o("", 2.0, 5.0);
    // cmrr 80 dB: offset (vcm - mid-supply) / 1e4; vcm = 2.0, mid = 2.5
    let cm = o(r#","cmrr_db":80"#, 2.0, 5.0) - base;
    assert!((cm - (2.0 - 2.5) * 1e-4).abs() < 1e-7, "{cm}");
    // the same part at mid-supply common mode: no shift
    let mid = o(r#","cmrr_db":80"#, 2.5, 5.0) - o("", 2.5, 5.0);
    assert!(mid.abs() < 1e-7, "{mid}");
    // psrr 90 dB, offset given at 3 V: a 5 V supply shifts it by (5 - 3) 10^(-90/20)
    let ps = o(r#","psrr_db":90,"vs_nom":3"#, 2.0, 5.0) - base;
    assert!((ps - 2.0 * 10f64.powf(-4.5)).abs() < 1e-7, "{ps}");
}

#[test]
fn opamp_swing_short_circuit_current_and_input_range() {
    // swing: a follower of 5 V on a 5 V supply stops rail_hi below the + rail
    let top = |extra: &str| v(&follower(extra, 5.0, 5.0, 1.0, 1.0), "out");
    assert!((top("") - 4.9).abs() < 0.01, "{}", top(""));
    assert!((top(r#","rail_hi":0.3"#) - 4.7).abs() < 0.01, "{}", top(r#","rail_hi":0.3"#));
    assert!((top(r#","rail_hi":0.3,"rail_lo":0.05"#) - 4.7).abs() < 0.01);
    // the low side: input below the - rail
    let bot = |extra: &str| v(&follower(extra, -1.0, 5.0, 1.0, 1.0), "out");
    assert!((bot(r#","rail_lo":0.05"#) - 0.05).abs() < 0.01, "{}", bot(r#","rail_lo":0.05"#));
    // short-circuit current: 2 V follower into 10 ohm wants 0.2 A, isc 20 mA keeps the load current at 20 mA
    let load = |extra: &str| {
        let p = format!(r#"{{"gain":1e5,"gbw":1e6,"slew":1e6,"rail":0.1,"rout":50{extra}}}"#);
        let o = op_var(
            &[("U1", "opamp", &["ip", "in", "out", "vcc", "0"], &p), ("V1", "vdc", &["vcc", "0"], r#"{"v":5}"#), ("V2", "vdc", &["ip", "0"], r#"{"v":2}"#), ("RL", "res", &["out", "0"], r#"{"r":10}"#), ("RF", "res", &["out", "in"], r#"{"r":1}"#)],
            &[("U1", "5pin")],
        );
        v(&o, "out") / 10.0
    };
    // unlimited: the output stage swings to the rail (4.9 V) behind its 50 ohm and the 10 ohm load: 4.9 / 60
    assert!((load("") - 4.9 / 60.0).abs() < 0.002, "{}", load(""));
    let l = load(r#","isc":0.02"#);
    assert!(l < 0.0205 && l > 0.0185, "{l}");
    // input common-mode range: the gain collapses 1.5 V below the + rail (3.5 V): a follower of 4.5 V stalls near the edge (3.35 V), not at 4.5
    let inr = |extra: &str, vin: f64| v(&follower(extra, vin, 5.0, 1.0, 1.0), "out");
    assert!((inr(r#","icmr_hi":1.5"#, 2.0) - 2.0).abs() < 1e-3);
    assert!(inr(r#","icmr_hi":1.5"#, 4.5) < 4.0, "{}", inr(r#","icmr_hi":1.5"#, 4.5));
    assert!((inr("", 4.5) - 4.5).abs() < 1e-3);
}

fn ac_of(c: &Circuit, src: &str, name: &str, f: f64) -> f64 {
    let r = analysis::ac(c, src, f, f, 1).unwrap();
    r.series.iter().find(|s| s.name == name).unwrap().mag_db[0]
}

#[test]
fn opamp_phase_margin_places_the_second_pole_and_input_capacitance_loads_the_source() {
    // follower closed-loop |A / (1 + A)| with A = a0 / ((1 + s/wp1)(1 + s/wp2)), wp2 = gbw / tan(90 - pm)
    let a0 = 1e5f64;
    let gbw = 1e6f64;
    let model = |f: f64, fp2: Option<f64>| {
        let s = num(0.0, 2.0 * PI * f);
        let fp1 = gbw / a0;
        let mut a = div(num(a0, 0.0), add(num(1.0, 0.0), sc(s, 1.0 / (2.0 * PI * fp1))));
        if let Some(f2) = fp2 {
            a = div(a, add(num(1.0, 0.0), sc(s, 1.0 / (2.0 * PI * f2))));
        }
        let t = div(a, add(num(1.0, 0.0), a));
        20.0 * (t.0 * t.0 + t.1 * t.1).sqrt().log10()
    };
    let mk = |extra: &str| {
        let p = format!(r#"{{"gain":1e5,"gbw":1e6,"slew":1e6,"rail":0.1,"rout":50{extra}}}"#);
        net_var(
            &[
                ("U1", "opamp", &["ip", "in", "out", "vcc", "0"], &p),
                ("V1", "vsin", &["ip", "0"], r#"{"amp":0,"freq":1000,"offset":2.5}"#),
                ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#),
                ("RF", "res", &["out", "in"], r#"{"r":1}"#),
            ],
            &[("U1", "5pin")],
        )
    };
    let pm45 = mk(r#","pm":45"#);
    for &f in &[1e4, 3e5, 1e6, 3e6] {
        let want = model(f, Some(gbw / (90.0f64 - 45.0).to_radians().tan()));
        let got = ac_of(&pm45, "V1", "V(out)", f);
        // the second pole at gbw / tan(90 - 45) = gbw
        assert!((got - want).abs() < 0.02, "f {f}: {got} dB vs {want} dB");
    }
    // 45 degrees of phase margin peaks the follower near its crossover; a single pole (90) has none
    let peak = |c: &Circuit| (0..30).map(|k| ac_of(c, "V1", "V(out)", 1e5 * 10f64.powf(k as f64 / 15.0))).fold(f64::NEG_INFINITY, f64::max);
    assert!(peak(&pm45) > 1.0, "{}", peak(&pm45));
    assert!(peak(&mk("")) < 0.1, "{}", peak(&mk("")));
    // input capacitance: 100 pF from each input to the - rail with a 1 M source rolls the follower off at 1 / (2 pi R C)
    let cin = {
        let p = r#"{"gain":1e5,"gbw":1e9,"slew":1e9,"rail":0.1,"rout":50,"cin":100e-12}"#;
        net_var(
            &[("U1", "opamp", &["ip", "in", "out", "vcc", "0"], p), ("V1", "vsin", &["s", "0"], r#"{"amp":0,"freq":1000,"offset":2.5}"#), ("RS", "res", &["s", "ip"], r#"{"r":1e6}"#), ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#), ("RF", "res", &["out", "in"], r#"{"r":1}"#)],
            &[("U1", "5pin")],
        )
    };
    // at the corner 1 / (2 pi 1e6 100e-12) = 1.59 kHz the gain is -3 dB
    let g = ac_of(&cin, "V1", "V(out)", 1.0 / (2.0 * PI * 1e6 * 100e-12));
    assert!((g + 3.0103).abs() < 0.05, "{g}");
}

#[test]
fn opamp_noise_density_and_current_noise() {
    // follower: output noise density = en (white) beyond the model's own 0.13 nV/rtHz; a current noise adds in * Rs
    let run = |extra: &str, rs: f64| {
        let p = format!(r#"{{"gain":1e5,"gbw":1e6,"slew":1e6,"rail":0.1,"rout":50{extra}}}"#);
        let prs = format!(r#"{{"r":{rs}}}"#);
        let c = net_var(
            &[("U1", "opamp", &["ip", "in", "out", "vcc", "0"], &p), ("V1", "vdc", &["s", "0"], r#"{"v":2.5}"#), ("RS", "res", &["s", "ip"], &prs), ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#), ("RF", "res", &["out", "in"], r#"{"r":1}"#)],
            &[("U1", "5pin")],
        );
        let o = analysis::SimOptions::for_circuit(&c);
        noise::noise(&c, "out", "V1", 100.0, 1e4, 4, &o).unwrap().onoise[0]
    };
    let a = run("", 1.0);
    let b = run(r#","en":20"#, 1.0);
    let want = (a * a + (20e-9f64).powi(2)).sqrt();
    assert!((b - want).abs() / want < 2e-3, "{b} vs {want}");
    // 1 pA/rtHz into a 1 Mohm source: 1 uV/rtHz
    let a1 = run("", 1e6);
    let c = run(r#","inoise":1"#, 1e6);
    let want = (a1 * a1 + (1e-12f64 * 1e6).powi(2)).sqrt();
    assert!((c - want).abs() / want < 2e-3, "{c} vs {want}");
}

// ------------------------------------------------------------------------------------------------ comparator

fn comp_tran(extra: &str, vin_hi: f64) -> (Waves, Vec<f64>) {
    let p = format!(r#"{{"hyst":0,"tpd":1e-7{extra}}}"#);
    let c = net(&[
        ("U1", "comparator", &["ip", "in", "out", "vcc", "0"], &p),
        ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#),
        ("V4", "vdc", &["in", "0"], r#"{"v":2.5}"#),
        ("V2", "vpulse", &["ip", "0"], &format!(r#"{{"v1":2.0,"v2":{vin_hi},"delay":1e-6,"rise":1e-6,"fall":1e-6,"width":1e-5,"period":3e-5}}"#)),
        ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
    ]);
    let w = analysis::tran(&c, 3e-5, 1e-8).unwrap();
    let t = rising_crossings(&w, "V(out)", 2.5);
    (w, t)
}

#[test]
fn comparator_offset_shifts_the_switching_point() {
    // ip ramps 2.0 -> 3.0 V over 1 us from t = 1 us; the trip at in + threshold - vos; vos = +0.2 V trips at 2.3 V
    let (_, t0) = comp_tran("", 3.0);
    let (_, t1) = comp_tran(r#","vos":0.2"#, 3.0);
    assert!(!t0.is_empty() && !t1.is_empty());
    // trip voltage 2.5 (no offset) is reached 0.5 us into the ramp, 2.3 V is reached 0.3 us into it; the output midpoint
    // follows the trip by the transition time (the 50 % of the smoothstep edge: tpd / 2)
    assert!(t0[0] - t1[0] > 0.15e-6 && t0[0] - t1[0] < 0.25e-6, "{} {}", t0[0], t1[0]);
}

#[test]
fn comparator_rising_and_falling_times_differ() {
    let (_, up_fast) = comp_tran(r#","tpd":2e-8,"tpd_f":2e-7"#, 3.0);
    let (w, _) = comp_tran(r#","tpd":2e-8,"tpd_f":2e-7"#, 3.0);
    // time from 10 % to 90 % of the swing on each edge
    let y = wave(&w, "V(out)");
    let t = &w.t;
    let cross = |lvl: f64, rising: bool| -> f64 {
        for k in 1..y.len() {
            let hit = if rising { y[k - 1] < lvl && y[k] >= lvl } else { y[k - 1] > lvl && y[k] <= lvl };
            if hit {
                return t[k - 1] + (lvl - y[k - 1]) / (y[k] - y[k - 1]) * (t[k] - t[k - 1]);
            }
        }
        f64::NAN
    };
    let hi = y.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let rise = cross(0.9 * hi, true) - cross(0.1 * hi, true);
    let fall = cross(0.1 * hi, false) - cross(0.9 * hi, false);
    assert!(!up_fast.is_empty());
    assert!(fall > 3.0 * rise, "rise {rise} fall {fall}");
}

#[test]
fn comparator_output_resistance_and_supply_current_are_parameters() {
    let go = |extra: &str| {
        let p = format!(r#"{{"hyst":0,"tpd":1e-7{extra}}}"#);
        let o = op_of(&[
            ("U1", "comparator", &["ip", "in", "out", "vcc", "0"], &p),
            ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#),
            ("V4", "vdc", &["in", "0"], r#"{"v":2.5}"#),
            ("V2", "vdc", &["ip", "0"], r#"{"v":3}"#),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ]);
        (v(&o, "out"), -pin_current(&o, "V3", 0))
    };
    // output high into 100 ohm through rout: 5 100 / (100 + rout)
    let (v10, i10) = go("");
    assert!((v10 - 5.0 * 100.0 / 110.0).abs() < 1e-3, "{v10}");
    let (v50, i50) = go(r#","rout":50"#);
    assert!((v50 - 5.0 * 100.0 / 150.0).abs() < 1e-3, "{v50}");
    // the supply current: iq (default 100 uA) plus the load current; iq 1 mA adds 0.9 mA
    let (_, iq1) = go(r#","iq":1e-3"#);
    assert!((iq1 - i10 - 0.9e-3).abs() < 2e-5, "{iq1} {i10} {i50}");
}

// ------------------------------------------------------------------------------------------------ regulators

fn reg(kind: &str, extra: &str, vin: f64, load: f64) -> OpResult {
    let p = format!(r#"{{"kind":"{kind}","vset":3.3{extra}}}"#);
    let pv = format!(r#"{{"v":{vin}}}"#);
    let pl = format!(r#"{{"r":{load}}}"#);
    op_of(&[("V1", "vdc", &["in", "0"], &pv), ("U1", "reg", &["in", "out", "0"], &p), ("RL", "res", &["out", "0"], &pl)])
}

#[test]
fn regulator_line_regulation_tempco_and_reference_dropout() {
    let o = |extra: &str, vin: f64| v(&reg("ldo", extra, vin, 1e4), "out");
    // line regulation 2 mV/V around 5 V: 9 V in moves the output by +8 mV
    let base9 = o("", 9.0);
    let lnr = o(r#","lnr":2,"vin_nom":5"#, 9.0) - base9;
    assert!((lnr - 0.008).abs() < 1e-4, "{lnr}");
    let at_nom = o(r#","lnr":2,"vin_nom":5"#, 5.0) - o("", 5.0);
    assert!(at_nom.abs() < 1e-6, "{at_nom}");
    // tempco 50 ppm over +60 degC: +0.3 % of 3.3 V
    let tc = o(r#","tc":50,"temp":85"#, 9.0) - base9;
    assert!((tc - 3.3 * 50e-6 * 60.0).abs() < 2e-4, "{tc}");
    // a reference with a dropout set loses regulation when the input falls to vset + dropout (3.6 V)
    let r = |extra: &str, vin: f64| v(&reg("ref", extra, vin, 1e4), "out");
    let _ = ();
    assert!((r("", 3.0) - 3.3).abs() < 0.05, "{}", r("", 3.0));
    assert!(r(r#","vdo":0.3"#, 3.0) < 2.8, "{}", r(r#","vdo":0.3"#, 3.0));
    assert!((r(r#","vdo":0.3"#, 6.0) - 3.3).abs() < 0.01);
}

// ------------------------------------------------------------------------------------------------ 0.6.1 part 2

fn falling_crossings(w: &Waves, name: &str, level: f64) -> Vec<f64> {
    let y = wave(w, name);
    let mut out = Vec::new();
    for k in 1..y.len() {
        if y[k - 1] > level && y[k] <= level {
            out.push(w.t[k - 1] + (level - y[k - 1]) / (y[k] - y[k - 1]) * (w.t[k] - w.t[k - 1]));
        }
    }
    out
}

#[test]
fn comparator_delay_against_overdrive_curve() {
    // a 1 ns step to 2.5 V + overdrive: the output crosses 2.5 V after the curve delay plus half the transition time
    // (tpd 100 ns). The curve is log-log between (1 mV, 400 ns) and (100 mV, 100 ns): 10 mV is the midpoint, 200 ns.
    let go = |od: f64| {
        let p = r#"{"hyst":0,"tpd":1e-7,"tpd_od":[[1e-3,4e-7],[1e-1,1e-7]]}"#;
        let pv = format!(r#"{{"v1":2.0,"v2":{},"delay":1e-6,"rise":1e-9,"fall":1e-9,"width":2e-5,"period":1e-4}}"#, 2.5 + od);
        let c = net(&[
            ("U1", "comparator", &["ip", "in", "out", "vcc", "0"], p),
            ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#),
            ("V4", "vdc", &["in", "0"], r#"{"v":2.5}"#),
            ("V2", "vpulse", &["ip", "0"], &pv),
            ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
        ]);
        let w = analysis::tran(&c, 4e-6, 2e-9).unwrap();
        rising_crossings(&w, "V(out)", 2.5)[0] - 1e-6
    };
    let (t10, t100) = (go(0.01), go(0.1));
    assert!((t10 - (2e-7 + 5e-8)).abs() < 1.5e-8, "{t10}");
    assert!((t100 - (1e-7 + 5e-8)).abs() < 1.5e-8, "{t100}");
}

#[test]
fn vref_voltage_against_temperature_curve() {
    let curve = "[[-40,2.4985],[25,2.5],[85,2.499],[125,2.497]]";
    let go = |t: f64| {
        let p = format!(r#"{{"v":2.5,"rout":0.1,"temp":{t},"vt_curve":{curve}}}"#);
        v(&op_of(&[("U1", "vref", &["out", "0"], &p), ("RL", "res", &["out", "0"], r#"{"r":1000}"#)]), "out")
    };
    let k = 1000.0 / 1000.1;
    assert!((go(125.0) - 2.497 * k).abs() < 1e-9);
    assert!((go(25.0) - 2.5 * k).abs() < 1e-9);
    // between points: linear (55 C is halfway from 25 to 85)
    assert!((go(55.0) - 2.4995 * k).abs() < 1e-9);
}

fn gate_op(extra: &str, vin: f64) -> f64 {
    let p = format!(r#"{{"vdd":5{extra}}}"#);
    let pv = format!(r#"{{"v":{vin}}}"#);
    v(&op_of(&[("V1", "vdc", &["in", "0"], &pv), ("U1", "not", &["in", "out"], &p), ("RL", "res", &["out", "0"], r#"{"r":1e6}"#)]), "out")
}

#[test]
fn logic_output_levels_thresholds_delays_and_input_capacitance() {
    // VOH and VOL against the 1 Mohm load behind 50 ohm
    let k = 1e6 / (1e6 + 50.0);
    assert!((gate_op("", 0.0) - 5.0 * k).abs() < 1e-9);
    assert!((gate_op(r#","voh":4.2,"vol":0.3"#, 0.0) - 4.2 * k).abs() < 1e-9);
    assert!((gate_op(r#","voh":4.2,"vol":0.3"#, 5.0) - 0.3 * k).abs() < 1e-9);
    // 2.0 V is below the default threshold (2.5): reads low, output high; with vih / vil of 1.5 / 1.0 it reads high
    assert!(gate_op("", 2.0) > 4.9);
    assert!(gate_op(r#","vil":1.0,"vih":1.5"#, 2.0) < 0.1);
    // hysteresis: a triangle 0 -> 5 -> 0 over 10 us through vil 1.5 / vih 3.5: the output falls at 3.5 V (3.5 us) and
    // rises at 1.5 V on the way down (8.5 us)
    let c = net(&[
        ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"delay":0,"rise":5e-6,"fall":5e-6,"width":1e-9,"period":2e-5}"#),
        ("U1", "not", &["in", "out"], r#"{"vdd":5,"vil":1.5,"vih":3.5,"tpd":1e-8}"#),
    ]);
    let w = analysis::tran(&c, 1e-5, 1e-8).unwrap();
    let f = falling_crossings(&w, "V(out)", 2.5);
    let r = rising_crossings(&w, "V(out)", 2.5);
    assert!((f[0] - 3.5e-6).abs() < 6e-8, "{f:?}");
    assert!((r[0] - 8.5e-6).abs() < 6e-8, "{r:?}");
    // tPLH 20 ns, tPHL 200 ns: the 10 % to 90 % time of a smoothstep edge is 0.608 of its length
    let c = net(&[
        ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"delay":1e-6,"rise":1e-9,"fall":1e-9,"width":2e-6,"period":1e-5}"#),
        ("U1", "not", &["in", "out"], r#"{"vdd":5,"tpd":5e-8,"tplh":2e-8,"tphl":2e-7}"#),
    ]);
    let w = analysis::tran(&c, 6e-6, 1e-9).unwrap();
    let y = wave(&w, "V(out)");
    let cross = |lvl: f64, rising: bool| -> f64 {
        for k in 1..y.len() {
            let hit = if rising { y[k - 1] < lvl && y[k] >= lvl } else { y[k - 1] > lvl && y[k] <= lvl };
            if hit {
                return w.t[k - 1] + (lvl - y[k - 1]) / (y[k] - y[k - 1]) * (w.t[k] - w.t[k - 1]);
            }
        }
        f64::NAN
    };
    // the input rises at 1 us: the output falls (high to low, tPHL 200 ns); it rises again after 3 us (tPLH 20 ns)
    let fall = cross(0.1 * 5.0, false) - cross(0.9 * 5.0, false);
    let rise = cross(0.9 * 5.0, true) - cross(0.1 * 5.0, true);
    assert!((fall - 0.608 * 2e-7).abs() < 0.08 * 0.608 * 2e-7, "fall {fall}");
    assert!((rise - 0.608 * 2e-8).abs() < 0.08 * 0.608 * 2e-8, "rise {rise}");
    // input capacitance: 100 pF behind 1 Mohm: -3.01 dB at 1 / (2 pi R C)
    let c = net(&[
        ("V1", "vsin", &["s", "0"], r#"{"amp":0,"freq":1000}"#),
        ("RS", "res", &["s", "in"], r#"{"r":1e6}"#),
        ("U1", "not", &["in", "out"], r#"{"vdd":5,"cin":100e-12}"#),
    ]);
    let g = ac_of(&c, "V1", "V(in)", 1.0 / (2.0 * PI * 1e6 * 100e-12));
    assert!((g + 3.0103).abs() < 0.02, "{g}");
}

fn t555(extra: &str, vcc: f64, trig: &str, more: &[(&str, &str, &[&str], &str)]) -> OpResult {
    let p = format!("{{{extra}}}");
    let pv = format!(r#"{{"v":{vcc}}}"#);
    let pins = ["0", trig, "out", "vcc", "ctrl", "thr", "dis", "vcc"];
    let mut parts: Vec<(&str, &str, &[&str], &str)> = vec![
        ("VCC", "vdc", &["vcc", "0"], &pv),
        ("RL", "res", &["out", "0"], r#"{"r":1e6}"#),
        ("U1", "timer555", &pins, &p),
        ("CC", "cap", &["ctrl", "0"], r#"{"c":1e-8}"#),
    ];
    parts.extend_from_slice(more);
    op_of(&parts)
}

#[test]
fn timer555_levels_thresholds_and_pin_currents() {
    // trigger low: set, output high at vcc - 1.7 V (default) or the drop the part sets
    let hi = |extra: &str| v(&t555(extra, 9.0, "0", &[("RT", "res", &["thr", "0"], r#"{"r":1e3}"#)]), "out");
    assert!((hi("") - 7.3 * 1e6 / (1e6 + 10.0)).abs() < 2e-3, "{}", hi(""));
    assert!((hi(r#""voh_drop":1.0"#) - 8.0).abs() < 2e-3, "{}", hi(r#""voh_drop":1.0"#));
    // threshold above 2/3 vcc resets: the low level
    let lo = |extra: &str| v(&t555(extra, 9.0, "vcc", &[("RT", "res", &["thr", "vcc"], r#"{"r":1e3}"#)]), "out");
    assert!((lo("") - 0.1).abs() < 2e-3, "{}", lo(""));
    assert!((lo(r#""vol":0.35"#) - 0.35).abs() < 2e-3, "{}", lo(r#""vol":0.35"#));
    // threshold pin current: 1 V through 1 Mohm into a pin that takes 0.1 uA sits 0.1 V lower
    let thr = |extra: &str| v(&t555(extra, 9.0, "vcc", &[("V1", "vdc", &["a", "0"], r#"{"v":1}"#), ("RT", "res", &["a", "thr"], r#"{"r":1e6}"#)]), "thr");
    assert!((thr("") - 1.0).abs() < 1e-6);
    assert!((thr(r#""ithr":1e-7"#) - 0.9).abs() < 1e-4, "{}", thr(r#""ithr":1e-7"#));
    let tg = |extra: &str| v(&t555(extra, 9.0, "t", &[("V1", "vdc", &["a", "0"], r#"{"v":8}"#), ("RT", "res", &["a", "t"], r#"{"r":1e6}"#), ("RQ", "res", &["thr", "0"], r#"{"r":1e3}"#)]), "t");
    assert!((tg(r#""itrig":2e-7"#) - 7.8).abs() < 1e-3, "{}", tg(r#""itrig":2e-7"#));
}

#[test]
fn timer555_astable_period_follows_the_threshold_levels() {
    // trigger and threshold tied at the capacitor: between ktrig and kthr of the control voltage (6 V at 9 V)
    let per = |extra: &str| {
        let p = format!("{{{extra}}}");
        let c = net(&[
            ("VCC", "vdc", &["vcc", "0"], r#"{"v":9}"#),
            ("RA", "res", &["vcc", "dis"], r#"{"r":1000}"#),
            ("RB", "res", &["dis", "thr"], r#"{"r":10000}"#),
            ("C1", "cap", &["thr", "0"], r#"{"c":1e-7}"#),
            ("CC", "cap", &["ctrl", "0"], r#"{"c":1e-8}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
            ("U1", "timer555", &["0", "thr", "out", "vcc", "ctrl", "thr", "dis", "vcc"], &p),
        ]);
        let w = analysis::tran(&c, 20e-3, 2e-6).unwrap();
        let ups = rising_crossings(&w, "V(out)", 3.0);
        (ups[ups.len() - 1] - ups[1]) / (ups.len() - 2) as f64
    };
    // T = (RA + RB) C ln((Vcc - Vlo) / (Vcc - Vhi)) + RB C ln(Vhi / Vlo)
    let want = |hi: f64, lo: f64| 11000.0 * 1e-7 * ((9.0 - lo) / (9.0 - hi)).ln() + 10000.0 * 1e-7 * (hi / lo).ln();
    let d = per("");
    assert!((d - want(6.0, 3.0)).abs() / want(6.0, 3.0) < 0.03, "{d}");
    let m = per(r#""kthr":0.9,"ktrig":0.6"#);
    assert!((m - want(5.4, 3.6)).abs() / want(5.4, 3.6) < 0.03, "{m} vs {}", want(5.4, 3.6));
}

#[test]
fn ldo_output_capacitor_window_follows_the_loop_and_the_esr() {
    // the LDO loop is the reference loop: the same closed form with rout 0.05, the target held by its own lag node
    let mk = |c: f64, esr: f64| {
        let pc = format!(r#"{{"c":{c},"esr":{esr}}}"#);
        net(&[
            ("V2", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ldo","vset":3.3,"fu":1e6,"rol":100}"#),
            ("V1", "vsin", &["src", "0"], r#"{"amp":0,"freq":1000}"#),
            ("RI", "res", &["src", "out"], r#"{"r":1000}"#),
            ("C1", "cap", &["out", "0"], &pc),
        ])
    };
    for &(c, esr) in &[(1e-6, 0.0), (1e-6, 10.0), (10e-9, 0.0)] {
        let ckt = mk(c, esr);
        for &f in &[300.0, 3e3, 3e4, 1e5, 4e5, 3e6] {
            let got = ac_gain(&ckt, "V(out)", f);
            let want = loop_ref(f, c, esr, 1e6, 100.0, 0.05, 1e7);
            assert!((got - want).abs() < 0.01, "C {c} esr {esr} f {f}: {got} vs {want}");
        }
    }
    // the DC output is unchanged
    let o = op_of(&[("V2", "vdc", &["in", "0"], r#"{"v":5}"#), ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ldo","vset":3.3,"fu":1e6}"#), ("RL", "res", &["out", "0"], r#"{"r":33}"#)]);
    assert!((v(&o, "out") - 3.3 * 33.0 / 33.05).abs() < 1e-4, "{}", v(&o, "out"));
}

#[test]
fn regulator_soft_start_and_foldback() {
    // soft start: after the input comes up the output target ramps linearly over tss (1 ms)
    let run = |extra: &str| {
        let p = format!(r#"{{"kind":"buck","vset":3.3,"ripple":0,"eff":1{extra}}}"#);
        let c = net(&[
            ("V2", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"delay":1e-4,"rise":1e-6,"fall":1e-6,"width":1,"period":2}"#),
            ("U1", "reg", &["in", "out", "0"], &p),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ]);
        analysis::tran(&c, 2e-3, 5e-6).unwrap()
    };
    let fast = run("");
    let slow = run(r#","tss":1e-3"#);
    assert!(wave_at(&fast, "V(out)", 4e-4) > 3.2, "{}", wave_at(&fast, "V(out)", 4e-4));
    // the input crosses about 1 V at 1.2e-4; half the soft start later the output is about half of its final value
    let mid = wave_at(&slow, "V(out)", 1.2e-4 + 5e-4);
    assert!(mid > 1.4 && mid < 1.9, "{mid}");
    assert!(wave_at(&slow, "V(out)", 1.9e-3) > 3.2);
    // foldback: ilim 1 A folding to 0.2 A into a 1 ohm load: v = 0.2 + 0.8 v / 3.3 gives 0.264 V
    let load = |extra: &str| {
        let p = format!(r#"{{"kind":"ldo","vset":3.3,"ilim":1{extra}}}"#);
        v(&op_of(&[("V2", "vdc", &["in", "0"], r#"{"v":5}"#), ("U1", "reg", &["in", "out", "0"], &p), ("RL", "res", &["out", "0"], r#"{"r":1}"#)]), "out")
    };
    assert!((load("") - 1.0).abs() < 0.04, "{}", load(""));
    let f = load(r#","ifold":0.2"#);
    assert!((f - 0.2 / (1.0 - 0.8 / 3.3)).abs() < 0.01, "{f}");
}

// ------------------------------------------------------------------------------------------------ P1 audit round

#[test]
fn shunt_ikmin_moves_the_regulation_knee() {
    // the error amplifier's current knee: pos(x, ikmin) = x^2 / (2 ikmin) below ikmin, x - ikmin / 2 above, x = (ref - v) / zka.
    // Ref tied to the cathode, 3 V through 10 k: the cathode current is about 50 uA, far below 1 mA.
    let go = |extra: &str| {
        let p = format!(r#"{{"v":2.5,"zka":2{extra}}}"#);
        v(
            &op_var(
                &[("V1", "vdc", &["in", "0"], r#"{"v":3}"#), ("R1", "res", &["in", "k"], r#"{"r":10000}"#), ("RW", "res", &["k", "r"], r#"{"r":0.001}"#), ("U1", "vref", &["k", "0", "r"], &p)],
                &[("U1", "shunt")],
            ),
            "k",
        )
    };
    // the closed form: solve (3 - k) / 10k = pos(0.5 (k - 2.5), w) (+ the 1 nS leak) by bisection
    let solve = |w: f64| {
        let pos = |x: f64| if x <= 0.0 { 0.0 } else if x < w { x * x / (2.0 * w) } else { x - 0.5 * w };
        let (mut a, mut b) = (2.5f64, 3.0f64);
        for _ in 0..200 {
            let m = 0.5 * (a + b);
            let ik = pos(0.5 * (m - 2.5)) / (1.0 + (-(m - 1.0) / 0.1f64).exp()).max(1.0) + 1e-9 * m;
            if (3.0 - m) / 10000.0 > ik {
                a = m
            } else {
                b = m
            }
        }
        0.5 * (a + b)
    };
    let (d, k1) = (go(""), go(r#","ikmin":1e-3"#));
    assert!((d - solve(1e-5)).abs() < 2e-6, "{d} vs {}", solve(1e-5));
    // (the Newton stop is 1e-3 relative, so the knee case lands within 2e-4)
    assert!((k1 - solve(1e-3)).abs() < 3e-4, "{k1} vs {}", solve(1e-3));
    // with the knee at 1 mA the 50 uA current needs the ref pin above the set voltage by sqrt(2 w ik) zka: a larger error
    assert!(k1 - 2.5 > 3.0 * (d - 2.5), "{k1} {d}");
    // a part that sets ikmin at its default knee (1e-5) is the part without the key
    assert_eq!(go(r#","ikmin":1e-5"#).to_bits(), d.to_bits());
}

fn ldo_op(extra: &str, vin: f64, rl: f64) -> OpResult {
    let p = format!("{{{extra}}}");
    let pv = format!(r#"{{"v":{vin}}}"#);
    let pl = format!(r#"{{"r":{rl}}}"#);
    op_of(&[("V2", "vdc", &["in", "0"], &pv), ("U1", "ldo", &["in", "0", "out"], &p), ("RL", "res", &["out", "0"], &pl)])
}

#[test]
fn ext_ldo_line_regulation_tempco_accuracy_and_limits() {
    let o = |extra: &str, vin: f64| v(&ldo_op(extra, vin, 1e4), "out");
    let base = o("", 9.0);
    assert!((base - 3.3).abs() < 5e-3, "{base}");
    // the keys at their defaults are the part without them
    assert_eq!(o(r#""lnr":0,"tc":0,"tc2":0,"ifold":null"#, 9.0).to_bits(), base.to_bits());
    // line regulation 2 mV/V around 5 V
    let d = o(r#""lnr":2,"vin_nom":5"#, 9.0) - base;
    assert!((d - 0.008).abs() < 2e-4, "{d}");
    assert!((o(r#""lnr":2,"vin_nom":5"#, 5.0) - o("", 5.0)).abs() < 1e-5);
    // tempco: 50 ppm over +60 degC
    let t = o(r#""tc":50,"temp":85"#, 9.0) - base;
    assert!((t - 3.3 * 50e-6 * 60.0).abs() < 2e-4, "{t}");
    // accuracy: the Tolerance analysis lists `vset`
    let c = net(&[("U1", "ldo", &["in", "0", "out"], r#"{"vset":3.3,"tol":2}"#)]);
    assert!(tolerance::tol_parts(&c).iter().any(|p| p.id == "U1" && p.key == "vset" && (p.tol - 0.02).abs() < 1e-12));
    // foldback: ilim 1 A folding to 0.2 A into 1 ohm: v = 0.2 / (1 - 0.8 / 3.3) = 0.264 V; without it the 1 A limit gives 1.0 V
    let fb = |extra: &str| v(&ldo_op(&format!(r#""ilim":1{extra}"#), 5.0, 1.0), "out");
    assert!((fb("") - 1.0).abs() < 0.04, "{}", fb(""));
    let f = fb(r#","ifold":0.2"#);
    assert!((f - 0.2 / (1.0 - 0.8 / 3.3)).abs() < 0.01, "{f}");
}

#[test]
fn ext_ldo_psrr_soft_start_noise_and_output_capacitor_loop() {
    // PSRR: a 1 V step on the input moves the output by about psrr (40 dB = 10 mV) before the slow low-pass catches up
    let step = |extra: &str| {
        let p = format!(r#"{{{extra}}}"#);
        let c = net(&[
            ("V2", "vpulse", &["in", "0"], r#"{"v1":5,"v2":6,"delay":1e-5,"rise":1e-7,"fall":1e-7,"width":1,"period":2}"#),
            ("U1", "ldo", &["in", "0", "out"], &p),
            ("RL", "res", &["out", "0"], r#"{"r":1e4}"#),
        ]);
        let w = analysis::tran(&c, 1.2e-4, 5e-7).unwrap();
        wave_at(&w, "V(out)", 1.0e-4) - wave_at(&w, "V(out)", 5e-6)
    };
    let (plain, ps) = (step(""), step(r#""psrr_db":40"#));
    assert!(plain.abs() < 1e-3, "{plain}");
    assert!(ps > 6e-3 && ps < 10.1e-3, "{ps}");
    // soft start: after the input comes up the target ramps over tss (1 ms): halfway, about half of 3.3 V
    let run = |extra: &str| {
        let p = format!(r#"{{{extra}}}"#);
        let c = net(&[
            ("V2", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"delay":1e-4,"rise":1e-6,"fall":1e-6,"width":1,"period":2}"#),
            ("U1", "ldo", &["in", "0", "out"], &p),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ]);
        analysis::tran(&c, 2e-3, 5e-6).unwrap()
    };
    let (fast, slow) = (run(""), run(r#""tss":1e-3"#));
    assert!(wave_at(&fast, "V(out)", 4e-4) > 3.2, "{}", wave_at(&fast, "V(out)", 4e-4));
    let mid = wave_at(&slow, "V(out)", 1.2e-4 + 5e-4);
    assert!(mid > 1.4 && mid < 1.9, "{mid}");
    assert!(wave_at(&slow, "V(out)", 1.9e-3) > 3.2);
    // noise: 10 nV/rtHz behind 0.02 ohm into 1 kohm
    let nz = |extra: &str| {
        let p = format!(r#"{{{extra}}}"#);
        let c = net(&[
            ("V2", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "ldo", &["in", "0", "out"], &p),
            ("RL", "res", &["out", "0"], r#"{"r":1000}"#),
            ("V1", "vdc", &["x", "0"], r#"{"v":0}"#),
            ("RX", "res", &["x", "out"], r#"{"r":1e9}"#),
        ]);
        let o = analysis::SimOptions::for_circuit(&c);
        noise::noise(&c, "out", "V1", 10.0, 1e5, 4, &o).unwrap().onoise[0]
    };
    let (a, b) = (nz(""), nz(r#""en":10"#));
    let want = (a * a + (10e-9 * 1000.0 / 1000.02f64).powi(2)).sqrt();
    assert!((b - want).abs() / want < 2e-3, "{b} vs {want}");
    // the output-capacitor loop: the closed form of the reference loop with rout 0.02 (the default of this part)
    let mk = |c: f64, esr: f64| {
        let pc = format!(r#"{{"c":{c},"esr":{esr}}}"#);
        net(&[
            ("V2", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "ldo", &["in", "0", "out"], r#"{"fu":1e6,"rol":100}"#),
            ("V1", "vsin", &["src", "0"], r#"{"amp":0,"freq":1000}"#),
            ("RI", "res", &["src", "out"], r#"{"r":1000}"#),
            ("C1", "cap", &["out", "0"], &pc),
        ])
    };
    for &(c, esr) in &[(1e-6, 0.0), (1e-6, 10.0), (10e-9, 0.0)] {
        let ckt = mk(c, esr);
        for &f in &[300.0, 3e3, 3e4, 1e5, 4e5, 3e6] {
            let got = ac_gain(&ckt, "V(out)", f);
            let want = loop_ref(f, c, esr, 1e6, 100.0, 0.02, 1e7);
            assert!((got - want).abs() < 0.02, "C {c} esr {esr} f {f}: {got} vs {want}");
        }
    }
}

fn dac_out(extra: &str, code: u32) -> f64 {
    let p = format!(r#"{{"bits":4,"vref":3.2,"vhi":5{extra}}}"#);
    let pv: Vec<String> = (0..4).map(|k| format!(r#"{{"v":{}}}"#, if code >> k & 1 == 1 { 5 } else { 0 })).collect();
    let o = op_of(&[
        ("D0", "vdc", &["d0", "0"], &pv[0]),
        ("D1", "vdc", &["d1", "0"], &pv[1]),
        ("D2", "vdc", &["d2", "0"], &pv[2]),
        ("D3", "vdc", &["d3", "0"], &pv[3]),
        ("U1", "dac", &["d0", "d1", "d2", "d3", "out", "0"], &p),
        ("RL", "res", &["out", "0"], r#"{"r":1e9}"#),
    ]);
    v(&o, "out")
}

fn adc_code(extra: &str, vin: f64) -> u32 {
    let p = format!(r#"{{"bits":8,"vref":5.12,"vhi":5,"fs":0{extra}}}"#);
    let pv = format!(r#"{{"v":{vin}}}"#);
    let o = op_of(&[
        ("V1", "vdc", &["ain", "0"], &pv),
        ("U1", "adc", &["ain", "0", "b0", "b1", "b2", "b3", "b4", "b5", "b6", "b7", "0"], &p),
        ("R0", "res", &["b0", "0"], r#"{"r":1e6}"#),
        ("R1", "res", &["b1", "0"], r#"{"r":1e6}"#),
        ("R2", "res", &["b2", "0"], r#"{"r":1e6}"#),
        ("R3", "res", &["b3", "0"], r#"{"r":1e6}"#),
        ("R4", "res", &["b4", "0"], r#"{"r":1e6}"#),
        ("R5", "res", &["b5", "0"], r#"{"r":1e6}"#),
        ("R6", "res", &["b6", "0"], r#"{"r":1e6}"#),
        ("R7", "res", &["b7", "0"], r#"{"r":1e6}"#),
    ]);
    (0..8).map(|k| if v(&o, &format!("b{k}")) > 2.5 { 1u32 << k } else { 0 }).sum()
}

#[test]
fn converter_static_errors_offset_gain_inl_and_dnl() {
    let lsb = 3.2 / 16.0;
    // the ideal DAC and the keys at their defaults
    assert!((dac_out("", 8) - 8.0 * lsb).abs() < 1e-6);
    assert_eq!(dac_out(r#","ofs_lsb":0,"gain_err":0,"inl":0"#, 8).to_bits(), dac_out("", 8).to_bits());
    // offset 0.5 LSB, gain +1 %, INL bow 0.3 LSB: (code (1 + g) + off + inl sin(pi code / 16)) LSB
    let e = r#","ofs_lsb":0.5,"gain_err":1,"inl":0.3"#;
    for code in [0u32, 4, 8, 13] {
        let want = (code as f64 * 1.01 + 0.5 + 0.3 * (PI * code as f64 / 16.0).sin()) * lsb;
        assert!((dac_out(e, code) - want).abs() < 1e-6, "code {code}: {} vs {want}", dac_out(e, code));
    }
    // an INL curve (fractions of full scale, LSB): 1 LSB at mid-scale
    let c = r#","inl_curve":[[0,0],[0.5,1],[1,0]]"#;
    assert!((dac_out(c, 8) - 9.0 * lsb).abs() < 1e-6);
    assert!((dac_out(c, 4) - 4.5 * lsb).abs() < 1e-6);
    // DNL: a fixed code error of at most dnl / 2 LSB, the same on every run and different between codes
    let d = |code: u32| (dac_out(r#","dnl":0.8"#, code) - code as f64 * lsb) / lsb;
    for code in 0..16u32 {
        assert!(d(code).abs() <= 0.4 + 1e-9, "{code} {}", d(code));
    }
    assert_eq!(d(5).to_bits(), d(5).to_bits());
    assert!((d(3) - d(4)).abs() > 1e-3);
    // the ADC: 8 bits, 5.12 V, LSB 20 mV: 1.0 V is code 50
    assert_eq!(adc_code("", 1.0), 50);
    assert_eq!(adc_code(r#","ofs_lsb":2"#, 1.0), 52);
    assert_eq!(adc_code(r#","gain_err":2"#, 1.0), 51);
    // INL bow of 3 LSB at mid-scale: 2.56 V is code 128 + 3
    assert_eq!(adc_code(r#","inl":3"#, 2.56), 131);
    assert_eq!(adc_code(r#","inl_curve":[[0,0],[0.5,2],[1,0]]"#, 2.56), 130);
    assert_eq!(adc_code(r#","inl":3"#, 0.0), 0);
}

#[test]
fn solar_cell_temperature_shifts_isc_voc_and_pmax() {
    // open circuit: Voc per cell 0.6 V at 25 degC, -0.3 %/K; short circuit: Isc 0.1 A, +0.05 %/K
    let voc = |extra: &str| {
        let p = format!(r#"{{"isc":0.1,"voc":0.6,"rsh":1e9,"rs":0.001{extra}}}"#);
        v(&op_of(&[("U1", "solar", &["p", "0"], &p), ("RL", "res", &["p", "0"], r#"{"r":1e9}"#)]), "p")
    };
    let isc = |extra: &str| {
        let p = format!(r#"{{"isc":0.1,"voc":0.6,"rsh":1e9,"rs":0.001{extra}}}"#);
        let o = op_of(&[("U1", "solar", &["p", "0"], &p), ("RL", "res", &["p", "0"], r#"{"r":1e-3}"#)]);
        v(&o, "p") / 1e-3
    };
    let (v0, i0) = (voc(""), isc(""));
    assert!((v0 - 0.6).abs() < 1.5e-3, "{v0}");
    assert!((i0 - 0.1).abs() < 5e-4, "{i0}");
    // the keys at their defaults (temp = tnom): no change
    assert!((voc(r#","temp":25,"tnom":25,"tc_isc":0.05,"tc_voc":-0.3"#) - v0).abs() < 1e-9);
    // +40 K: Voc -12 % x 0.6 = 0.528, Isc +2 % = 0.102
    let hot = r#","temp":65,"tc_isc":0.05,"tc_voc":-0.3"#;
    assert!((voc(hot) - 0.6 * (1.0 - 0.003 * 40.0)).abs() < 2e-3, "{}", voc(hot));
    assert!((isc(hot) - 0.1 * (1.0 + 0.0005 * 40.0)).abs() < 5e-4, "{}", isc(hot));
    // Pmax moves the way a silicon cell's does: down by 0.2 to 0.5 %/K (the model gives it from the two coefficients)
    let pmax = |extra: &str| {
        (1..400)
            .map(|k| {
                let r = 0.05 * 1.03f64.powi(k as i32);
                let p = format!(r#"{{"isc":0.1,"voc":0.6,"rsh":1e9,"rs":0.01{extra}}}"#);
                let pl = format!(r#"{{"r":{r}}}"#);
                let o = op_of(&[("U1", "solar", &["p", "0"], &p), ("RL", "res", &["p", "0"], &pl)]);
                v(&o, "p").powi(2) / r
            })
            .fold(0.0, f64::max)
    };
    let tc = (pmax(hot) / pmax("") - 1.0) / 40.0;
    assert!(tc < -0.002 && tc > -0.005, "tc_pmax {tc}");
}

/// `fp2` and `fz2`: the open loop is a0 (1 + s/wz) / ((1 + s/wp1)(1 + s/wp2)), a negative `fz2` in the right half plane.
/// The gain-10 stage of the same part is checked against the written-out transfer.
#[test]
fn opamp_second_pole_and_its_zero_shape_the_loop() {
    let (a0, gbw) = (1e5f64, 1e6f64);
    let want = |f: f64, fp2: f64, fz2: Option<f64>, beta: f64| {
        let s = num(0.0, 2.0 * PI * f);
        let lin = |f0: f64| add(num(1.0, 0.0), sc(s, 1.0 / (2.0 * PI * f0)));
        let mut a = div(div(num(a0, 0.0), lin(gbw / a0)), lin(fp2));
        if let Some(z) = fz2 {
            a = mul(a, lin(z));
        }
        let t = div(a, add(num(1.0, 0.0), sc(a, beta)));
        20.0 * (t.0 * t.0 + t.1 * t.1).sqrt().log10()
    };
    for (fp2, fz2) in [(5e5, None), (1.5e6, Some(-1.8e6)), (4e5, Some(2.5e6))] {
        for (r1, beta) in [(1e12, 1.0), (1e3, 0.1)] {
            let z = fz2.map(|z: f64| format!(r#","fz2":{z}"#)).unwrap_or_default();
            let p = format!(r#"{{"gain":1e5,"gbw":1e6,"slew":1e8,"rout":0.001,"fp2":{fp2}{z}}}"#);
            let (pr1, prf) = (format!(r#"{{"r":{r1}}}"#), format!(r#"{{"r":{}}}"#, if beta < 1.0 { 9e3 } else { 1.0 }));
            let c = net_var(
                &[
                    ("U1", "opamp", &["ip", "in", "out", "vcc", "vee"], &p),
                    ("V1", "vsin", &["ip", "0"], r#"{"amp":0,"freq":1000}"#),
                    ("V3", "vdc", &["vcc", "0"], r#"{"v":5}"#),
                    ("V4", "vdc", &["vee", "0"], r#"{"v":-5}"#),
                    ("R1", "res", &["in", "0"], &pr1),
                    ("RF", "res", &["out", "in"], &prf),
                ],
                &[("U1", "5pin")],
            );
            for f in [1e4, 1e5, 4e5, 1e6, 3e6] {
                let (got, w) = (ac_of(&c, "V1", "V(out)", f), want(f, fp2, fz2, beta));
                assert!((got - w).abs() < 0.02, "fp2 {fp2} fz2 {fz2:?} beta {beta} f {f}: {got} dB, {w} dB written out");
            }
        }
    }
}

/// An instrumentation amplifier of op-amps with a low product and a fast slew: the operating point is the closed loop's.
/// Newton left the input op-amps on the positive rail with 0.2 V across their inputs, the output at 0 V, and stopped.
#[test]
fn a_slow_op_amp_with_a_fast_slew_does_not_stop_on_the_rail() {
    for vin in [-0.2, -0.1, 0.0, 0.1, 0.2] {
        for vs in [5.0, 12.0, 15.0] {
            let q = r#"{"gain":1e6,"gbw":17e3,"iq":0,"rout":1,"slew":1e8}"#;
            let (pp, pn, pi) = (format!(r#"{{"v":{vs}}}"#), format!(r#"{{"v":{}}}"#, -vs), format!(r#"{{"v":{vin}}}"#));
            let r = op_var(
                &[
                    ("VP", "vdc", &["vp", "0"], &pp),
                    ("VINP", "vdc", &["inp", "0"], &pi),
                    ("VINN", "vdc", &["inn", "0"], r#"{"v":0}"#),
                    ("VN", "vdc", &["vn", "0"], &pn),
                    ("VREF", "vdc", &["ref", "0"], r#"{"v":0}"#),
                    ("RL", "res", &["out", "0"], r#"{"r":1e4}"#),
                    ("U1", "opamp", &["inp", "p1", "o1", "vp", "vn"], q),
                    ("R1", "res", &["p1", "o1"], r#"{"r":21e3}"#),
                    ("U2", "opamp", &["inn", "p2", "o2", "vp", "vn"], q),
                    ("R2", "res", &["p2", "o2"], r#"{"r":21e3}"#),
                    ("E1", "vcvs", &["d", "ref", "o1", "o2"], r#"{"gain":5}"#),
                    ("U3", "opamp", &["d", "out", "out", "vp", "vn"], r#"{"gain":1e6,"gbw":1e6,"iq":3e-5,"rail":0.1,"rout":10,"slew":1e6}"#),
                ],
                &[("U1", "5pin"), ("U2", "5pin"), ("U3", "5pin")],
            );
            assert!((v(&r, "out") - 5.0 * vin).abs() < 1e-4 && (v(&r, "o1") - vin).abs() < 1e-5, "{vin} V on {vs} V: out {} o1 {}", v(&r, "out"), v(&r, "o1"));
        }
    }
}

/// `voh_drop` and `vol`: the push-pull output swings between v- + vol and v+ - voh_drop, and stays at v- unpowered.
#[test]
fn comparator_output_levels() {
    let go = |p: &str, vin: f64, vcc: f64| {
        let (pv, ps) = (format!(r#"{{"v":{vin}}}"#), format!(r#"{{"v":{vcc}}}"#));
        v(
            &op_of(&[
                ("U1", "comparator", &["ip", "in", "out", "vcc", "0"], p),
                ("V1", "vdc", &["ip", "0"], &pv),
                ("V2", "vdc", &["in", "0"], r#"{"v":1}"#),
                ("V3", "vdc", &["vcc", "0"], &ps),
                ("RL", "res", &["out", "0"], r#"{"r":1e6}"#),
            ]),
            "out",
        )
    };
    let k = 1e6 / (1e6 + 10.0);
    let p = r#"{"voh_drop":1.6,"vol":0.35}"#;
    // smax(5 - 1.6 - 0.35, 0, 0.05) adds 0.05^2 / (4 x 3.05) = 0.2 mV
    assert!((go(p, 2.0, 5.0) - 3.4 * k).abs() < 5e-4, "{}", go(p, 2.0, 5.0));
    assert!((go(p, 0.0, 5.0) - 0.35 * k).abs() < 1e-6);
    assert!(go(p, 0.0, 0.0).abs() < 1e-6, "no supply, no level: {}", go(p, 0.0, 0.0));
    // the keys at their defaults: the same bits as no keys
    assert_eq!(go(r#"{"voh_drop":0,"vol":0}"#, 2.0, 5.0).to_bits(), go("{}", 2.0, 5.0).to_bits());
}
