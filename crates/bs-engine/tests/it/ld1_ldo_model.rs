//! LD1 (0.9.0 hunt): the regulator model against its documentation, ngspice on the export and datasheet behaviour.
//! - PSRR in AC: the documented 1 ms input average makes a high-pass, psrr x w tau / sqrt(1 + (w tau)^2), as the transient
//!   and ngspice on the export (`reg` kind ldo, `ldo` with psrr_db); it was flat at psrr down to 1 Hz (HH6).
//! - EN of `ldo`: a comparator at ven_on; the 50 mV sigmoid scaled the pass current, so a light load stayed in regulation
//!   (and PG high) with EN 0.4 V below the threshold.
//! - Soft start: PG compares OUT with the final value, not the ramp; the target is 0 while the input is down (it was the
//!   full target until the input first came up, so the output followed a rising input before the ramp).
//! - Quiescent current: `rdis` and `ren` set the resistances to ground at OUT and EN. The fixed 1 Mohm at OUT made a 0.42 uA
//!   regulator draw 3.7 uA.
//! - `lnr_dc`: a line regulation and a PSRR together keep the datasheet's PSRR at 1 kHz.
use crate::common;
use bs_engine::analysis;
use common::*;

/// The documented PSRR shape: psrr x w tau / sqrt(1 + (w tau)^2), tau = 1 ms, in dB.
fn psrr_db(psrr_db: f64, f: f64) -> f64 {
    let wt = 2.0 * std::f64::consts::PI * f * 1e-3;
    -psrr_db + 20.0 * (wt / (1.0 + wt * wt).sqrt()).log10()
}

fn ac_out(c: &bs_engine::Circuit) -> (Vec<f64>, Vec<f64>) {
    let r = analysis::ac(c, "V1", 1.0, 1e4, 1).unwrap_or_else(|d| panic!("{d:#?}"));
    let s = r.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)")).unwrap_or_else(|| panic!("{:?}", r.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
    (r.f.clone(), s.mag_db.clone())
}

#[test]
fn ldo_psrr_ac_is_the_documented_high_pass() {
    // ldo fixed3 (IN, GND, OUT) with psrr_db 60, 33 ohm load, 2.2 uF output
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "ldo", &["in", "0", "out"], r#"{"vset":3.3,"psrr_db":60}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":2.2e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":33}"#),
        ],
        &[("U1", "fixed3")],
    );
    let (f, m) = ac_out(&c);
    // 1 Hz .. 1 kHz: the output capacitor does not matter yet (rout 0.02 ohm), so the closed form holds within 0.2 dB
    // (before: -60.0 dB at every frequency)
    for (k, &fk) in f.iter().enumerate().filter(|(_, &fk)| fk <= 1e3) {
        let want = psrr_db(60.0, fk);
        assert!((m[k] - want).abs() < 0.2, "{fk} Hz: {} dB, want {want}", m[k]);
    }
    assert!(m[0] < -100.0, "1 Hz: {}", m[0]);
}

#[test]
fn reg_psrr_ac_is_the_documented_high_pass() {
    // reg kind ldo (psrr_db 60 by default) with 25 V of headroom: the smooth dropout corner's own line slope (w^2 / 4 / headroom^2,
    // -103 dB at 4 V of headroom) stays below -130 dB, so the PSRR path sets the response
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":30}"#),
        ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ldo","vset":5}"#),
        ("RL", "res", &["out", "0"], r#"{"r":100}"#),
    ]);
    let (f, m) = ac_out(&c);
    for (k, &fk) in f.iter().enumerate() {
        let want = psrr_db(60.0, fk);
        assert!((m[k] - want).abs() < 0.5, "{fk} Hz: {} dB, want {want}", m[k]);
    }
    // the pole-zero analysis still runs on a regulator (it holds the average: the lag is not a delay)
    let o = analysis::SimOptions::for_circuit(&c);
    assert!(bs_engine::pz::pz(&c, "out", "V1", &o).is_ok());
}

fn en_out(en: f64, rl: f64) -> (f64, f64) {
    let (e, r) = (format!(r#"{{"v":{en}}}"#), format!(r#"{{"r":{rl}}}"#));
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vdc", &["en", "0"], &e),
            ("U1", "ldo", &["in", "out", "en", "pg", "0"], r#"{"vset":3.3}"#),
            ("RL", "res", &["out", "0"], &r),
            ("RP", "res", &["pg", "in"], r#"{"r":10000}"#),
        ],
        &[("U1", "en_pg")],
    );
    let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    (v(&op, "out"), v(&op, "pg"))
}

#[test]
fn ldo_enable_switches_at_ven_on() {
    // a light load (33 uA): EN 0.6 V was in regulation with PG high, EN 0.9 V too (datasheet: shut down below VEN)
    for en in [0.0, 0.6, 0.9, 0.98] {
        for rl in [1e5, 100.0] {
            let (o, pg) = en_out(en, rl);
            assert!(o < 0.01, "EN {en} V, RL {rl}: OUT {o}");
            assert!(pg < 0.1, "EN {en} V, RL {rl}: PG {pg}");
        }
    }
    for en in [1.01, 1.1, 5.0] {
        let (o, pg) = en_out(en, 100.0);
        assert!(close(o, 3.3, 2e-3), "EN {en} V: OUT {o}");
        assert!(pg > 4.9, "EN {en} V: PG {pg}");
    }
}

#[test]
fn ldo_soft_start_pg_waits_for_the_final_value() {
    // input 0 -> 5 V at 100 .. 110 us, tss 1 ms, 100 ohm + 1 uF, PG pulled up to IN
    let c = net_var(
        &[
            ("V1", "vpwl", &["in", "0"], r#"{"points":[[0,0],[1e-4,0],[1.1e-4,5]]}"#),
            ("U1", "ldo", &["in", "out", "in", "pg", "0"], r#"{"vset":3.3,"tss":1e-3}"#),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-6}"#),
            ("RP", "res", &["pg", "in"], r#"{"r":10000}"#),
        ],
        &[("U1", "en_pg")],
    );
    let w = analysis::tran(&c, 2e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let (out, pg) = (wave(&w, "V(out)"), wave(&w, "V(pg)"));
    // PG goes high only once OUT is above 0.92 x 3.3 V (ngspice on the export: 1.0385 ms at 3.090 V; before: 121 us at
    // 1.2 V, PG followed 0.92 x the ramp)
    let k = (1..w.t.len()).find(|&k| w.t[k] > 1.2e-4 && pg[k] > 2.5).expect("PG never high");
    assert!(out[k] > 0.92 * 3.3 - 0.02, "PG high at {} s with OUT {}", w.t[k], out[k]);
    assert!(w.t[k] > 0.9e-3 && w.t[k] < 1.1e-3, "PG high at {} s", w.t[k]);
    // the output follows the ramp from 0 (ngspice: 0.322 V at 200 us; before: 1.67 V at 105 us, following the input)
    let mx = (0..w.t.len()).filter(|&k| w.t[k] < 2e-4).map(|k| out[k]).fold(0.0, f64::max);
    assert!(mx < 0.35, "OUT before 200 us: {mx}");
}

#[test]
fn reg_soft_start_ramps_from_zero() {
    // reg kind ldo, input ramping 0 -> 5 V over 2 ms, tss 1 ms: before the input comes up the target is 0 (before: the
    // full target, so OUT followed the input to 0.154 V at 0.75 V and fell back when the ramp started)
    let c = net(&[
        ("V1", "vpwl", &["in", "0"], r#"{"points":[[0,0],[2e-3,5]]}"#),
        ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ldo","vset":3.3,"tss":1e-3}"#),
        ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ("CO", "cap", &["out", "0"], r#"{"c":1e-6}"#),
    ]);
    let w = analysis::tran(&c, 4e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = wave(&w, "V(out)");
    let mx = (0..w.t.len()).filter(|&k| w.t[k] < 3.1e-4).map(|k| out[k]).fold(0.0, f64::max);
    assert!(mx < 0.01, "OUT before the input is up: {mx}");
    let end = wave_at(&w, "V(out)", 3.9e-3);
    assert!((end - 3.3).abs() < 0.02, "OUT at the end {end}");
}

#[test]
fn ldo_enable_crossing_lands_the_step() {
    // EN tied to an input ramping 0 -> 5 V over 5 ms, 10 uF + 33 ohm, 25 us max step: the 1 mV wide enable switches the
    // output within one step; without the EN event a 25 us trapezoid step across it rang OUT 0.3 V above IN
    let c = net_var(
        &[
            ("V1", "vpwl", &["in", "0"], r#"{"points":[[0,0],[5e-3,5],[1e-2,5]]}"#),
            ("U1", "ldo", &["in", "out", "in", "pg", "0"], r#"{"vset":3.3,"vdo":0.3,"ilim":0.6}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-5,"esr":0.05}"#),
            ("RL", "res", &["out", "0"], r#"{"r":33}"#),
            ("RP", "res", &["pg", "in"], r#"{"r":10000}"#),
        ],
        &[("U1", "en_pg")],
    );
    let w = analysis::tran(&c, 1e-2, 2.5e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let (vi, vo) = (wave(&w, "V(in)"), wave(&w, "V(out)"));
    let worst = (0..w.t.len()).map(|k| vo[k] - vi[k]).fold(f64::MIN, f64::max);
    assert!(worst < 0.01, "OUT above IN by {worst}");
    // off below EN 1 V (= IN here), on above
    assert!(wave_at(&w, "V(out)", 0.95e-3) < 0.01);
    assert!(wave_at(&w, "V(out)", 1.2e-3) > 0.8);
}

#[test]
fn ldo_quiescent_current_is_iq_with_rdis_and_ren_set() {
    // iq 0.42 uA, 3.3 V out, no load. Before the two keys the 1 Mohm at OUT added 3.3 uA to the input current and the
    // 1 Mohm at EN drew 5 uA from the enable source, whatever the parameters said.
    let run = |p: &str| {
        let c = net_var(
            &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("VE", "vdc", &["en", "0"], r#"{"v":5}"#), ("U1", "ldo", &["in", "0", "en", "nc", "out"], p), ("CO", "cap", &["out", "0"], r#"{"c":1e-6}"#)],
            &[("U1", "en5")],
        );
        let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(close(v(&op, "out"), 3.3, 1e-3), "OUT {}", v(&op, "out"));
        let i = |id: &str| -op.pin_i[op.part_ids.iter().position(|p| p == id).unwrap()][0];
        (i("V1"), i("VE"))
    };
    let (iin, ien) = run(r#"{"vset":3.3,"iq":0.42e-6,"rdis":1e9,"ren":1e9}"#);
    assert!((iin - 0.42e-6).abs() < 0.02e-6, "input current {iin}");
    // 5 nA through `ren` plus the solver's 1 nS at a source
    assert!(ien < 1.1e-8, "enable current {ien}");
    // a load of 5 uA at OUT comes from IN as well: 3.5 uA of 5.42 did
    let (iin, _) = run(r#"{"vset":3.3,"iq":0.42e-6,"rdis":660e3,"ren":1e9}"#);
    assert!((iin - 5.42e-6).abs() < 0.03e-6, "input current at 5 uA {iin}");
    // unset: 1 Mohm each, 3.3 uA at OUT (1.9 of them from IN, the block's sink takes its share from REF)
    let (iin, ien) = run(r#"{"vset":3.3,"iq":0.42e-6}"#);
    assert!(iin > 2e-6, "input current {iin}");
    assert!((ien - 5e-6).abs() < 0.05e-6, "enable current {ien}");
}

#[test]
fn ldo_line_regulation_and_psrr_are_both_the_datasheet_figure() {
    // 0.6 mV/V (0.02 %/V of 3 V) and 82 dB at 1 kHz: added on the direct input they gave 63 dB at every frequency
    let run = |dc: u8| {
        let p = format!(r#"{{"vset":3.0,"lnr":0.6,"vin_nom":4,"psrr_db":82,"psrr_fc":33,"lnr_dc":{dc}}}"#);
        let ckt = |vin: &str| {
            net_var(
                &[("V1", "vdc", &["in", "0"], vin), ("U1", "ldo", &["in", "0", "out"], &p), ("RL", "res", &["out", "0"], r#"{"r":300}"#)],
                &[("U1", "fixed3")],
            )
        };
        let (f, m) = ac_out(&ckt(r#"{"v":4}"#));
        let at = |fk: f64| m[f.iter().position(|&x| (x / fk - 1.0).abs() < 0.05).unwrap()];
        let o = |vin: &str| v(&analysis::op(&ckt(vin)).unwrap(), "out");
        (at(1e3), at(1.0), o(r#"{"v":5}"#) - o(r#"{"v":4}"#))
    };
    let (k1, _, dv) = run(0);
    assert!((k1 + 63.3).abs() < 0.5, "without lnr_dc: {k1} dB");
    assert!((dv - 0.6e-3).abs() < 1e-5, "{dv}");
    let (k1, one, dv) = run(1);
    assert!((k1 + 82.0).abs() < 1.0, "with lnr_dc: {k1} dB");
    // at 1 Hz the output follows the line regulation, 0.6 mV/V
    assert!((one + 64.4).abs() < 0.5, "1 Hz: {one} dB");
    assert!((dv - 0.6e-3).abs() < 1e-5, "{dv}");
}
