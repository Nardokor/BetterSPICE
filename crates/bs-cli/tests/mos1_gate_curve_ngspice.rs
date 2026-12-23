//! The level 1 MOSFET with the VDMOS gate-drain curve and `rg` (devices/semi/mos.rs), switching a resistive load, against
//! ngspice on the exported deck, where the curve is a charge expression. Skipped when the ngspice DLL is missing.
#[path = "../../bs-engine/tests/common/mod.rs"]
mod common;
use bs_engine::analysis;
use common::*;

#[test]
fn a_switching_stage_matches_ngspice() {
    bs_ngspice::require_ngspice!();
    for sgn in [1.0, -1.0] {
        let (kind, vto) = if sgn > 0.0 { ("nmos:power", 3.0) } else { ("pmos:power", -3.0) };
        let c = net(&[
            ("VD", "vdc", &["r", "0"], &format!(r#"{{"v":{}}}"#, 24.0 * sgn)),
            ("RD", "res", &["r", "d"], r#"{"r":5}"#),
            ("VG", "vpulse", &["in", "0"], &format!(r#"{{"v1":0,"v2":{},"delay":1e-7,"rise":1e-8,"fall":1e-8,"width":1e-6,"period":1}}"#, 10.0 * sgn)),
            ("RI", "res", &["in", "g"], r#"{"r":20}"#),
            ("M1", kind, &["d", "g", "0"], &format!(r#"{{"vto":{vto},"kp":10,"lambda":0.01,"bodyDiode":1,"cgs":1e-9,"cgdmin":3e-11,"cgdmax":1.5e-9,"a":0.5,"rg":3,"cbd":1e-9,"pb":0.8,"mj":0.5}}"#)),
        ]);
        let w = analysis::tran(&c, 2.5e-6, 1e-9).unwrap_or_else(|d| panic!("{d:#?}"));
        let deck = bs_engine::export::to_spice_deck(&c, &[".tran 1n 2.5u 0 1n"]);
        let ng = bs_cli::ngspice::run_ngspice(&deck, None).unwrap_or_else(|d| panic!("{d:?}\n{deck}"));
        let at = |x: &[f64], v: &[f64], t: f64| {
            let k = x.partition_point(|&a| a < t).clamp(1, x.len() - 1);
            v[k - 1] + (v[k] - v[k - 1]) * (t - x[k - 1]) / (x[k] - x[k - 1])
        };
        for (n, full) in [("g", 10.0), ("d", 24.0)] {
            let name = format!("V({n})");
            let (e, g) = (wave(&w, &name), ng.get(&name.to_uppercase()).unwrap_or_else(|| panic!("no {name}\n{deck}")));
            let worst = (1..250).map(|k| k as f64 * 1e-8).map(|t| ((at(&w.t, e, t) - at(&ng.x, &g.values, t)).abs(), t)).fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a });
            println!("sign {sgn} {name}: worst {:.4} V at {:e} s", worst.0, worst.1);
            assert!(worst.0 < 0.01 * full, "sign {sgn} {name}: {} V apart at {} s\n{deck}", worst.0, worst.1);
        }
    }
}

/// A depletion part: the threshold against the direction of its channel, on at 0 V gate and off below it.
#[test]
fn a_depletion_part_matches_ngspice() {
    bs_ngspice::require_ngspice!();
    for sgn in [1.0, -1.0] {
        let kind = if sgn > 0.0 { "nmos:power" } else { "pmos:power" };
        let c = net(&[
            ("VD", "vdc", &["r", "0"], &format!(r#"{{"v":{}}}"#, 10.0 * sgn)),
            ("RD", "res", &["r", "d"], r#"{"r":10}"#),
            ("VG", "vdc", &["g", "0"], r#"{"v":0}"#),
            ("M1", kind, &["d", "g", "0"], &format!(r#"{{"vto":{},"kp":0.4,"lambda":0.01,"bodyDiode":1}}"#, -1.1 * sgn)),
        ]);
        let (from, to, step) = (-2.0 * sgn, 2.0 * sgn, 0.1 * sgn);
        let w = analysis::dc_sweep(&c, "VG", from, to, step).unwrap_or_else(|d| panic!("{d:#?}"));
        // at its default reltol ngspice stops 0.24 mV from the closed-form 1.879326 V at 0.9 V gate
        let deck = bs_engine::export::to_spice_deck(&c, &[".options reltol=1e-7", &format!(".dc VG {from} {to} {step}")]);
        let ng = bs_cli::ngspice::run_ngspice(&deck, None).unwrap_or_else(|d| panic!("{d:?}\n{deck}"));
        let (e, g) = (wave(&w, "V(d)"), ng.get("V(D)").unwrap_or_else(|| panic!("no V(d)\n{deck}")));
        assert_eq!((e.len(), e.len()), (g.values.len(), 41));
        for (k, (a, b)) in e.iter().zip(&g.values).enumerate() {
            assert!((a - b).abs() < 1e-4, "sign {sgn} step {k}: {a} V, ngspice {b} V\n{deck}");
        }
        // 0.24 A at 0 V gate, off at -2 V
        assert!((10.0 - e[20].abs() - 2.4).abs() < 0.3 && (10.0 - e[0].abs()) < 1e-3, "sign {sgn}: {} V and {} V", e[20], e[0]);
    }
}
