//! Defaults and parameters against docs/DEVICES_EXT.md: every documented default is what runs,
//! and every accepted parameter does something.
use crate::common;
use bs_engine::*;
use common::*;

/// B1: `r_end` defaults to 0.005 r on each side (pot_dual already did): at pos = 0 the wiper is
/// 50 ohm from a, not on it. The SPICE export uses the same split.
#[test]
fn pot_r_end_default() {
    let c = net(&[("V1", "vdc", &["a", "0"], r#"{"v":10}"#), ("P1", "pot", &["a", "0", "w"], r#"{"r":10000,"pos":0}"#)]);
    let op = analysis::op(&c).unwrap();
    let want = 10.0 * 10050.0 / 10100.0;
    assert!((v(&op, "w") - want).abs() < 1e-9, "{} vs {want}", v(&op, "w"));
    let sp = to_spice(&c);
    assert!(sp.lines().any(|l| l.trim_end() == "RP1A a w 5e1"), "{sp}");
    // explicit r_end = 0 still gives an ideal pot
    let c = net(&[("V1", "vdc", &["a", "0"], r#"{"v":10}"#), ("P1", "pot", &["a", "0", "w"], r#"{"r":10000,"pos":0,"r_end":0}"#)]);
    assert!((v(&analysis::op(&c).unwrap(), "w") - 10.0).abs() < 1e-6);
}

fn sync_buck(ron_ls: &str) -> f64 {
    // ron_ls carries the current in the switching form (ripple = 1); the averaged one takes it into the loss only
    let p = if ron_ls.is_empty() { r#"{"ripple":1}"#.to_string() } else { format!(r#"{{"ripple":1,"ron_ls":{ron_ls}}}"#) };
    let c = net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
            ("U1", "buckic", &["vin", "sw", "0", "fb", "vin", "bst", "pg"], &p),
            ("CB", "cap", &["bst", "sw"], r#"{"c":1e-7}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":1e-5}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":2.2e-5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":2}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":52500}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
            ("RP", "res", &["pg", "out"], r#"{"r":1e5}"#),
        ],
        &[("U1", "sync")],
    );
    let w = analysis::tran(&c, 2e-4, 1e-7).unwrap_or_else(|d| panic!("{d:#?}"));
    avg_between(&w, "I(U1.SW)", 1.5e-4, 2e-4)
}

/// B5: `ron_ls` defaults to 0.08 ohm (was 0.05).
#[test]
fn buckic_ron_ls_default() {
    let (d, a, b) = (sync_buck(""), sync_buck("0.08"), sync_buck("0.05"));
    assert!((d - a).abs() <= 1e-9 * a.abs().max(1.0), "default {d} vs 0.08: {a}");
    assert!((d - b).abs() > 1e-6, "0.05 gives the same switch current {b}: ron_ls has no effect?");
}

fn psu(max_step: f64, p: &str) -> Waves {
    let c = net_var(
        &[("V1", "vdc", &["vin", "0"], r#"{"v":5}"#), ("U1", "psu_module", &["vin", "0", "out", "vin"], p), ("RL", "res", &["out", "0"], r#"{"r":10}"#)],
        &[("U1", "dcdc")],
    );
    analysis::tran(&c, 2e-4, max_step).unwrap_or_else(|d| panic!("{d:#?}"))
}

/// B5 psu_module: `ripple` (V p-p) at `fsw` shows when the step resolves it, averaged otherwise.
#[test]
fn psu_module_ripple_and_fsw() {
    let pp = |w: &Waves| {
        let s: Vec<f64> = w.t.iter().zip(wave(w, "V(out)")).filter(|(t, _)| **t > 5e-5).map(|(_, v)| *v).collect();
        s.iter().cloned().fold(f64::MIN, f64::max) - s.iter().cloned().fold(f64::MAX, f64::min)
    };
    let w = psu(1e-7, r#"{"vout":5,"ripple":0.1,"fsw":1e5}"#);
    let r = pp(&w);
    // 0.1 V p-p at the source behind rout = 0.05 into 10 ohm
    assert!((r - 0.1 * 10.0 / 10.05).abs() < 0.01, "ripple p-p {r}");
    let lvl = avg_between(&w, "V(out)", 5e-5, 2e-4) + 0.25 * r;
    let n = rising_crossings(&w, "V(out)", lvl).iter().filter(|t| **t > 5e-5).count();
    assert_eq!(n, 15, "fsw = 100 kHz over 150 us");
    // a coarse step: averaged, no ripple; the mean is the same
    let w2 = psu(1e-5, r#"{"vout":5,"ripple":0.1,"fsw":1e5}"#);
    assert!(pp(&w2) < 1e-6, "{}", pp(&w2));
    assert!((avg_between(&w, "V(out)", 5e-5, 2e-4) - avg_between(&w2, "V(out)", 5e-5, 2e-4)).abs() < 2e-3);
}

/// B5 psu_module: `pout` and `vin_max` are ratings: exceeding them warns.
#[test]
fn psu_module_pout_and_vin_max_warn() {
    let w = psu(1e-6, r#"{"vout":5,"pout":1}"#);
    // 2.5 W asked of a 1 W module: held at its over-current limit (1.5 x 0.2 A, 0.9 W), so the rating is exceeded in
    // current
    assert!(w.diags.iter().any(|d| d.code == "W_RATING" && (d.message.contains("output power") || d.message.contains("output current"))), "{:#?}", w.diags);
    let w = psu(1e-6, r#"{"vout":5,"pout":5}"#);
    assert!(w.diags.is_empty(), "{:#?}", w.diags);
    let c = net_var(
        &[("V1", "vdc", &["vin", "0"], r#"{"v":7}"#), ("U1", "psu_module", &["vin", "0", "out", "vin"], "{}"), ("RL", "res", &["out", "0"], r#"{"r":100}"#)],
        &[("U1", "dcdc")],
    );
    let w = analysis::tran(&c, 1e-4, 1e-6).unwrap();
    assert!(w.diags.iter().any(|d| d.code == "W_SUPPLY"), "{:#?}", w.diags);
}

fn xo_periods(jitter: f64) -> Vec<f64> {
    let p = format!(r#"{{"freq":1e6,"startup":1e-6,"jitter":{jitter}}}"#);
    let c = net_var(
        &[("V1", "vdc", &["vdd", "0"], r#"{"v":3.3}"#), ("U1", "xo", &["vdd", "0", "out", "vdd"], &p), ("RL", "res", &["out", "0"], r#"{"r":1e4}"#)],
        &[("U1", "xo")],
    );
    let w = analysis::tran(&c, 2.2e-4, 2e-8).unwrap_or_else(|d| panic!("{d:#?}"));
    let x = rising_crossings(&w, "V(out)", 1.65);
    x.windows(2).skip(2).map(|p| p[1] - p[0]).collect()
}

/// A16 xo: `jitter` is the rms period jitter (deterministic per part id).
#[test]
fn xo_jitter() {
    let clean = xo_periods(0.0);
    let sd = |p: &[f64]| {
        let m = p.iter().sum::<f64>() / p.len() as f64;
        ((p.iter().map(|x| (x - m) * (x - m)).sum::<f64>()) / p.len() as f64).sqrt()
    };
    assert!(sd(&clean) < 1e-11, "{}", sd(&clean));
    let j = xo_periods(5e-9);
    assert!(j.len() > 150);
    let s = sd(&j);
    assert!(s > 3.5e-9 && s < 6.5e-9, "period sd {s}");
    let mean = j.iter().sum::<f64>() / j.len() as f64;
    assert!((mean - 1e-6).abs() < 2e-9, "{mean}");
    // repeatable
    assert_eq!(j, xo_periods(5e-9));
}
