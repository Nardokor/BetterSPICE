//! Transmission lines (`tline`, `tline_diff`): reflections, DC, exact AC, modes.
use crate::common;
use bs_engine::analysis;
use common::*;

const STEP: &str = r#"{"v1":0,"v2":1,"delay":1e-9,"rise":1e-10,"fall":1e-10,"width":1,"period":2}"#;

/// Matched 50 Ohm source driving a 50 Ohm, 10 ns line into `load` (a res part or open).
fn reflect(load: Option<f64>) -> bs_engine::Waves {
    let mut parts: Vec<(&str, &str, &[&str], &str)> = vec![
        ("V1", "vpulse", &["S", "0"], STEP),
        ("RS", "res", &["S", "A"], r#"{"r":50}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"td":10e-9,"len":2}"#),
    ];
    let rl = load.map(|r| format!(r#"{{"r":{r}}}"#));
    if let Some(r) = rl.as_deref() {
        parts.push(("RL", "res", &["B", "0"], r));
    } else {
        parts.push(("RL", "res", &["B", "0"], r#"{"r":1e12}"#));
    }
    let c = net(&parts);
    analysis::tran(&c, 60e-9, 0.5e-9).unwrap()
}

#[test]
fn open_end_doubles_the_wave() {
    let w = reflect(None);
    // incident 0.5 V at A, arrives at B after 10 ns, doubled; back at A after 20 ns
    assert!((wave_at(&w, "V(A)", 5e-9) - 0.5).abs() < 1e-3);
    assert!(wave_at(&w, "V(B)", 10.5e-9).abs() < 1e-3, "{}", wave_at(&w, "V(B)", 10.5e-9));
    assert!((wave_at(&w, "V(B)", 15e-9) - 1.0).abs() < 1e-3);
    assert!((wave_at(&w, "V(A)", 18e-9) - 0.5).abs() < 1e-3);
    assert!((wave_at(&w, "V(A)", 25e-9) - 1.0).abs() < 1e-3);
    // the arriving edge is sharp: 10 %..90 % within 2x the source rise time
    let t10 = rising_crossings(&w, "V(B)", 0.1)[0];
    let t90 = rising_crossings(&w, "V(B)", 0.9)[0];
    assert!((t10 - 11.01e-9).abs() < 0.05e-9 && t90 - t10 < 0.2e-9, "t10 {t10} t90 {t90}");
}

#[test]
fn short_and_mismatched_loads() {
    for (rl, gamma) in [(1e-6, -1.0), (25.0, -1.0 / 3.0), (100.0, 1.0 / 3.0), (50.0, 0.0)] {
        let w = reflect(Some(rl));
        let vb = wave_at(&w, "V(B)", 15e-9);
        let va = wave_at(&w, "V(A)", 25e-9);
        assert!((vb - 0.5 * (1.0 + gamma)).abs() < 2e-3, "RL {rl}: V(B) {vb}");
        assert!((va - 0.5 * (1.0 + gamma)).abs() < 2e-3, "RL {rl}: V(A) {va}");
        // matched source: nothing more happens
        assert!((wave_at(&w, "V(A)", 55e-9) - va).abs() < 2e-3);
    }
}

#[test]
fn unmatched_source_rings_down_to_dc() {
    let c = net(&[
        ("V1", "vpulse", &["S", "0"], STEP),
        ("RS", "res", &["S", "A"], r#"{"r":10}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"td":5e-9,"len":1}"#),
        ("RL", "res", &["B", "0"], r#"{"r":1e9}"#),
    ]);
    let w = analysis::tran(&c, 400e-9, 0.5e-9).unwrap();
    // first arrival at B: 2 x 50/60 = 1.667 V, then -2/3 per round trip
    let v1 = wave_at(&w, "V(B)", 8e-9);
    assert!((v1 - 2.0 * 50.0 / 60.0).abs() < 2e-3, "{v1}");
    let v2 = wave_at(&w, "V(B)", 18e-9);
    let want2 = v1 + v1 * (-40.0 / 60.0);
    assert!((v2 - want2).abs() < 3e-3, "{v2} {want2}");
    assert!((wave_at(&w, "V(B)", 399e-9) - 1.0).abs() < 1e-3);
}

#[test]
fn dc_operating_point_is_a_wire_plus_loop_resistance() {
    let c = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
        ("RS", "res", &["S", "A"], r#"{"r":50}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"len":10,"r":1}"#),
        ("RL", "res", &["B", "0"], r#"{"r":40}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    // 50 + 10 + 40: V(B) = 0.4
    assert!((v(&op, "B") - 0.4).abs() < 1e-9, "{}", v(&op, "B"));
    assert!((v(&op, "A") - 0.5).abs() < 1e-9);
}

/// `ltra_dc = 1` is SPICE's `O`/LTRA DC: `r len` between A+ and B+, the return current carried from B- to A- by a
/// current source (ngspice's LTRA). The default line keeps its own 2-port DC limit.
#[test]
fn ltra_dc_is_spice_o_dc_on_open_reference_pins_and_the_default_line_is_unchanged() {
    const LTRA_DC: &str = r#"{"z0":48.00011684127858,"td":2.4000058420639289e-9,"r":0.25382,"g":0,"len":0.30480370641307,"rref":0,"ltra_dc":1}"#;
    const DEFAULT: &str = r#"{"z0":48.00011684127858,"td":2.4000058420639289e-9,"r":0.25382,"g":0,"len":0.30480370641307,"rref":0}"#;
    let r = 0.25382 * 0.30480370641307;
    // 1 V through 1 Ohm into A+; A- grounded; B+ grounded; B- through 1 GOhm to ground (the bench's pair 1-3, open):
    // with the O DC model i = 1 / (1 + r) and V(B-) = -i * 1 GOhm (the return current is a current source, so the
    // open reference pin lifts); the 2-port DC limit instead sends that current through the 1 GOhm path (~1 nA).
    let open_c = |p: &'static str| {
        net(&[
            ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
            ("RS", "res", &["S", "A"], r#"{"r":1}"#),
            ("T1", "tline", &["A", "0", "0", "Q"], p),
            ("RL", "res", &["Q", "0"], r#"{"r":1e9}"#),
        ])
    };
    let i = 1.0 / (1.0 + r);
    let op = analysis::op(&open_c(LTRA_DC)).unwrap();
    assert!((v(&op, "A") - (1.0 - i)).abs() < 1e-6, "V(A) {}", v(&op, "A"));
    assert!((v(&op, "Q") + i * 1e9).abs() < 1e-3 * i * 1e9, "V(Q) {} want {}", v(&op, "Q"), -i * 1e9);
    let op = analysis::op(&open_c(DEFAULT)).unwrap();
    let i0 = 1.0 - v(&op, "A");
    assert!(i0 > 0.0 && i0 < 1e-8, "default line current {i0}");
    assert!(v(&op, "Q").abs() < 2.0, "default V(Q) {}", v(&op, "Q"));
    // a 2-wire loop (load between B+ and B-) is identical in both models: i = 1 / (1 + r + 50)
    let want = 1.0 / (1.0 + r + 50.0);
    for p in [LTRA_DC, DEFAULT] {
        let c = net(&[
            ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
            ("RS", "res", &["S", "A"], r#"{"r":1}"#),
            ("T1", "tline", &["A", "0", "B", "0"], p),
            ("RL", "res", &["B", "0"], r#"{"r":50}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        let i = 1.0 - v(&op, "A");
        assert!((i - want).abs() < 1e-9, "loop i {i} want {want}");
        assert!((v(&op, "B") - 50.0 * want).abs() < 1e-7, "V(B) {}", v(&op, "B"));
    }
}

/// A transient after the operating point starts from the O DC model's steady state: the ladder's internal nodes
/// are at the steady voltage drops of a wire of resistance `r len` and its branch currents are +-i, so a two-wire
/// loop does not step at t = 0. Internal nodes on the wrong side of v(A+) put the first sample about `r len i` off.
#[test]
fn ltra_dc_starts_a_transient_at_the_dc_steady_state() {
    const LTRA_DC: &str = r#"{"z0":48.00011684127858,"td":2.4000058420639289e-9,"r":0.25382,"g":0,"len":0.30480370641307,"rref":0,"ltra_dc":1}"#;
    let r = 0.25382 * 0.30480370641307;
    let want_b = 50.0 / (51.0 + r);
    let c = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
        ("RS", "res", &["S", "A"], r#"{"r":1}"#),
        ("T1", "tline", &["A", "0", "B", "0"], LTRA_DC),
        ("RL", "res", &["B", "0"], r#"{"r":50}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "B") - want_b).abs() < 1e-9, "op V(B) {} want {want_b}", v(&op, "B"));
    let w = analysis::tran(&c, 2e-9, 0.05e-9).unwrap();
    for t in [0.0, 1e-9, 1.9e-9] {
        let b = wave_at(&w, "V(B)", t);
        assert!((b - want_b).abs() < 2e-4, "V(B) at {t}: {b} want {want_b}");
    }
}

/// `r = 0`: the O DC model is an ideal short from A+ to B+ with the return current from B- to A- (a two-wire loop
/// gives i = 1 / (1 + 50)); the zero-resistance ladder has no internal node at nseg = 1 and, at nseg = 2, a node
/// held at v(A+), so the DC matrix stays well posed.
#[test]
fn ltra_dc_with_zero_series_resistance_is_a_short_and_leaves_the_ladder_well_posed() {
    for nseg in ["1", "2"] {
        let p = format!(r#"{{"z0":50,"td":2e-9,"r":0,"g":0,"len":1,"rref":0,"ltra_dc":1,"nseg":{nseg}}}"#);
        // two-wire loop: i = 1 / 51, V(B) = 50 / 51
        let c = net(&[
            ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
            ("RS", "res", &["S", "A"], r#"{"r":1}"#),
            ("T1", "tline", &["A", "0", "B", "0"], p.as_str()),
            ("RL", "res", &["B", "0"], r#"{"r":50}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        assert!((v(&op, "B") - 50.0 / 51.0).abs() < 1e-9, "nseg {nseg}: V(B) {}", v(&op, "B"));
        // B- open through 1 GOhm: the return current of 1 A is a current source, so the open reference pin lifts
        let c = net(&[
            ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
            ("RS", "res", &["S", "A"], r#"{"r":1}"#),
            ("T1", "tline", &["A", "0", "0", "Q"], p.as_str()),
            ("RL", "res", &["Q", "0"], r#"{"r":1e9}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        assert!(v(&op, "A").abs() < 1e-6, "nseg {nseg}: V(A) {}", v(&op, "A"));
        assert!((v(&op, "Q") + 1e9).abs() < 1e-3 * 1e9, "nseg {nseg}: V(Q) {}", v(&op, "Q"));
    }
}

#[test]
fn lossy_line_settles_to_the_dc_divider() {
    let c = net(&[
        ("V1", "vpulse", &["S", "0"], STEP),
        ("RS", "res", &["S", "A"], r#"{"r":50}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"len":20,"vf":0.66,"r":1}"#),
        ("RL", "res", &["B", "0"], r#"{"r":50}"#),
    ]);
    let w = analysis::tran(&c, 2e-6, 1e-9).unwrap();
    // R len = 20 Ohm: final V(B) = 50 / 120
    assert!((wave_at(&w, "V(B)", 1.99e-6) - 50.0 / 120.0).abs() < 2e-3, "{}", wave_at(&w, "V(B)", 1.99e-6));
    // wavefront attenuated by about exp(-R len / (2 Z0)) = 0.819
    let td = 20.0 / (0.66 * 299_792_458.0);
    let vf = wave_at(&w, "V(B)", td + 5e-9);
    assert!((vf - 0.5 * (-0.2f64).exp()).abs() < 0.02, "{vf}");
}

#[test]
fn geometry_line_runs_and_its_delay_follows_the_calculator() {
    let c = net_var(
        &[
            ("V1", "vpulse", &["S", "0"], STEP),
            ("RS", "res", &["S", "A"], r#"{"r":50}"#),
            ("T1", "tline", &["A", "0", "B", "0"], r#"{"len":0.3}"#),
            ("RL", "res", &["B", "0"], r#"{"r":1e6}"#),
        ],
        &[("T1", "microstrip")],
    );
    let calc = bs_engine::devices::ext::tline_geom::calc("tline", Some("microstrip"), &c.part("T1").unwrap().p);
    let w = analysis::tran(&c, 20e-9, 0.1e-9).unwrap();
    let t50 = rising_crossings(&w, "V(B)", 0.5)[0];
    assert!((t50 - (1.05e-9 + calc.td)).abs() < 0.1e-9, "t50 {t50} td {}", calc.td);
    // settles to the source voltage (open end)
    assert!((wave_at(&w, "V(B)", 19.9e-9) - 1.0).abs() < 0.01);
}

#[test]
fn ac_is_the_exact_two_port() {
    // shorted lossless stub: Zin = j Z0 tan(beta l); RS = 50 -> |V(A)| = |Zin| / |50 + Zin|
    let c = net(&[
        ("V1", "vsin", &["S", "0"], r#"{"amp":1,"freq":1e6}"#),
        ("RS", "res", &["S", "A"], r#"{"r":50}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":75,"td":10e-9,"len":2}"#),
        ("RL", "res", &["B", "0"], r#"{"r":1e-3}"#),
    ]);
    let r = analysis::ac(&c, "V1", 1e6, 1e8, 50).unwrap();
    let s = r.series.iter().find(|s| s.name == "V(A)").unwrap();
    let mut worst: f64 = 0.0;
    for (k, &f) in r.f.iter().enumerate() {
        // exact: load 1 mOhm at the end, ZL -> Zin = Z0 (ZL + j Z0 t) / (Z0 + j ZL t)
        let t = (2.0 * std::f64::consts::PI * f * 10e-9).tan();
        let (z0, zl) = (75.0, 1e-3);
        let num = (zl, z0 * t);
        let den = (z0, zl * t);
        let d2 = den.0 * den.0 + den.1 * den.1;
        let zin = (z0 * (num.0 * den.0 + num.1 * den.1) / d2, z0 * (num.1 * den.0 - num.0 * den.1) / d2);
        let tot = (50.0 + zin.0, zin.1);
        let mag = (zin.0.hypot(zin.1) / tot.0.hypot(tot.1)).max(1e-300);
        let want = 20.0 * mag.log10();
        if want > -80.0 {
            worst = worst.max((s.mag_db[k] - want).abs());
        }
    }
    assert!(worst < 1e-3, "worst dB error {worst}");
    // quarter wave (f = 25 MHz) of a shorted stub is an open: V(A) = 1
    let k = r.f.iter().position(|&f| (f - 25e6).abs() / 25e6 < 0.03).unwrap();
    assert!(s.mag_db[k] > -0.5, "{}", s.mag_db[k]);
}

#[test]
fn a_line_inside_a_multi_record_is_the_same_exact_two_port_in_ac() {
    // A transmission line stored as the `multi` equivalent of a two-pin box: the package's AC must equal the same
    // line placed flat. The line's own small-signal stamp (`ac_load`) has to reach it through the wrapper; without
    // that the port equations fall back to the transient ones (v = Z0 i) and the line reads as a matched Z0.
    let flat = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":0,"ac_mag":1}"#),
        ("RS", "res", &["S", "A"], r#"{"r":1}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":75,"td":10e-9,"len":2,"rref":0}"#),
        ("RL", "res", &["B", "0"], r#"{"r":1e-3}"#),
    ]);
    let xp = r#"{"pinout":"A:l B:l","model":"EQUIV","equiv":{"type":"multi","p":{},"units":[{"type":"tline","p":{"z0":75,"td":10e-9,"len":2,"rref":0},"pins":[0,2,1,2]}]}}"#;
    let packed = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":0,"ac_mag":1}"#),
        ("RS", "res", &["S", "A"], r#"{"r":1}"#),
        ("X1", "subckt", &["A", "B"], xp),
        ("RL", "res", &["B", "0"], r#"{"r":1e-3}"#),
    ]);
    let a = analysis::ac(&flat, "V1", 1e3, 100e6, 20).unwrap();
    let b = analysis::ac(&packed, "V1", 1e3, 100e6, 20).unwrap();
    for name in ["V(A)", "V(B)"] {
        let (x, y) = (a.get(name).unwrap(), b.get(name).unwrap());
        for k in 0..x.mag_db.len() {
            assert!((x.mag_db[k] - y.mag_db[k]).abs() < 1e-6, "{name} at {} Hz: flat {} dB, package {} dB", a.f[k], x.mag_db[k], y.mag_db[k]);
            let d = (x.phase_deg[k] - y.phase_deg[k]).abs() % 360.0;
            assert!(d.min(360.0 - d) < 1e-4, "{name} at {} Hz: phase flat {} vs package {}", a.f[k], x.phase_deg[k], y.phase_deg[k]);
        }
    }
    // the shorted stub is not a 75 Ohm resistor: |V(A)| at 1 kHz is about 4.7 mV, not 0.987 V
    let va = 10f64.powf(a.get("V(A)").unwrap().mag_db[0] / 20.0);
    assert!(va < 0.02, "|V(A)| at 1 kHz = {va}");
}

#[test]
fn lossy_ac_matches_rlgc_theory() {
    // RG58-like geometry: AC insertion loss into a matched load follows exp(-alpha l)
    let c = net_var(
        &[
            ("V1", "vsin", &["S", "0"], r#"{"amp":1,"freq":1e6}"#),
            ("RS", "res", &["S", "A"], r#"{"r":50}"#),
            ("T1", "tline", &["A", "0", "B", "0"], r#"{"len":100}"#),
            ("RL", "res", &["B", "0"], r#"{"r":51.67}"#),
        ],
        &[("T1", "coax")],
    );
    let r = analysis::ac(&c, "V1", 1e5, 1e8, 10).unwrap();
    let ln = bs_engine::devices::ext::tline_geom::resolve(false, Some("coax"), &c.part("T1").unwrap().p).unwrap();
    let sa = r.series.iter().find(|s| s.name == "V(A)").unwrap();
    let sb = r.series.iter().find(|s| s.name == "V(B)").unwrap();
    for (k, &f) in r.f.iter().enumerate() {
        if f < 1e7 {
            continue; // below ~10 MHz Zc is complex and 51.67 Ohm is no longer a match
        }
        let a_db = 20.0 / std::f64::consts::LN_10 * ln.m.alpha(f) * 100.0;
        let got = sa.mag_db[k] - sb.mag_db[k];
        assert!((got - a_db).abs() < 0.05 * a_db + 0.05, "f {f}: {got} dB vs alpha l {a_db} dB");
    }
}

#[test]
fn transient_and_ac_agree_on_a_lossy_geometry_line() {
    // the transient ladder (cells fitted at floss) and the exact AC give the same 100 MHz loss to ~10 %
    let mk = |kind: &str| {
        net_var(
            &[
                ("V1", kind, &["S", "0"], r#"{"amp":1,"freq":1e8}"#),
                ("RS", "res", &["S", "A"], r#"{"r":51.67}"#),
                ("T1", "tline", &["A", "0", "B", "0"], r#"{"len":30}"#),
                ("RL", "res", &["B", "0"], r#"{"r":51.67}"#),
            ],
            &[("T1", "coax")],
        )
    };
    let c = mk("vsin");
    let r = analysis::ac(&c, "V1", 1e8, 1e8, 1).unwrap();
    let ac_db = r.series.iter().find(|s| s.name == "V(B)").unwrap().mag_db[0];
    let w = analysis::tran(&c, 400e-9, 0.2e-9).unwrap();
    let vb = wave(&w, "V(B)");
    let amp = w.t.iter().zip(vb).filter(|(t, _)| **t > 300e-9).map(|(_, v)| v.abs()).fold(0.0, f64::max);
    let tr_db = 20.0 * amp.log10();
    assert!((tr_db - ac_db).abs() < 1.0, "tran {tr_db} dB vs ac {ac_db} dB");
}

#[test]
fn diff_pair_odd_mode_matched_and_mismatched() {
    // differential drive +-1 V through 50 Ohm each, Zodd 50 (Zdiff 100), Zeven 70
    let mk = |rt: f64| {
        let rt = format!(r#"{{"r":{rt}}}"#);
        let c = net(&[
            ("VP", "vpulse", &["SP", "0"], STEP),
            ("VN", "vpulse", &["SN", "0"], r#"{"v1":0,"v2":-1,"delay":1e-9,"rise":1e-10,"fall":1e-10,"width":1,"period":2}"#),
            ("R1", "res", &["SP", "A1"], r#"{"r":50}"#),
            ("R2", "res", &["SN", "A2"], r#"{"r":50}"#),
            ("T1", "tline_diff", &["A1", "A2", "B1", "B2", "0", "0"], r#"{"z0o":50,"z0e":70,"len":1,"vf":0.5}"#),
            ("RT", "res", &["B1", "B2"], &rt),
        ]);
        analysis::tran(&c, 40e-9, 0.2e-9).unwrap()
    };
    let td = 1.0 / (0.5 * 299_792_458.0);
    let w = mk(100.0);
    let vd = |w: &bs_engine::Waves, t: f64| wave_at(w, "V(B1)", t) - wave_at(w, "V(B2)", t);
    let vda = |w: &bs_engine::Waves, t: f64| wave_at(w, "V(A1)", t) - wave_at(w, "V(A2)", t);
    // matched 100 Ohm: Vdiff = 1 V at both ends, no reflection
    assert!((vda(&w, 5e-9) - 1.0).abs() < 2e-3, "{}", vda(&w, 5e-9));
    assert!((vd(&w, td + 3e-9) - 1.0).abs() < 2e-3);
    assert!((vda(&w, 2.0 * td + 5e-9) - 1.0).abs() < 2e-3);
    // pure odd drive: B1 and B2 stay symmetric
    assert!((wave_at(&w, "V(B1)", td + 3e-9) + wave_at(&w, "V(B2)", td + 3e-9)).abs() < 2e-3);
    // 200 Ohm: Gamma = 1/3
    let w = mk(200.0);
    assert!((vd(&w, td + 3e-9) - 4.0 / 3.0).abs() < 3e-3, "{}", vd(&w, td + 3e-9));
    assert!((vda(&w, 2.0 * td + 5e-9) - 4.0 / 3.0).abs() < 3e-3);
}

#[test]
fn diff_pair_unbalanced_termination_converts_modes() {
    // drive only A1 (single-ended), terminate B1 to ground only: the even and odd modes
    // travel with different delays, B2 sees crosstalk
    let c = net(&[
        ("VP", "vpulse", &["SP", "0"], STEP),
        ("R1", "res", &["SP", "A1"], r#"{"r":50}"#),
        ("R2", "res", &["A2", "0"], r#"{"r":50}"#),
        ("T1", "tline_diff", &["A1", "A2", "B1", "B2", "0", "0"], r#"{"z0o":45,"z0e":60,"len":1,"vfo":0.55,"vfe":0.5}"#),
        ("RT1", "res", &["B1", "0"], r#"{"r":50}"#),
        ("RT2", "res", &["B2", "0"], r#"{"r":50}"#),
    ]);
    let w = analysis::tran(&c, 40e-9, 0.2e-9).unwrap();
    let to = 1.0 / (0.55 * 299_792_458.0);
    let te = 1.0 / (0.5 * 299_792_458.0);
    // far-end crosstalk on B2 appears between the odd and even arrivals
    let mid = 0.5 * (to + te) + 1.05e-9;
    assert!(wave_at(&w, "V(B2)", mid).abs() > 0.02, "{}", wave_at(&w, "V(B2)", mid));
    // before the first arrival nothing at the far end
    assert!(wave_at(&w, "V(B1)", to * 0.9).abs() < 1e-3);
}

#[test]
fn diff_pair_dc_and_ac() {
    let c = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":2}"#),
        ("R1", "res", &["S", "A1"], r#"{"r":10}"#),
        ("T1", "tline_diff", &["A1", "A2", "B1", "B2", "0", "0"], r#"{"z0o":50,"z0e":70,"len":1,"r":2}"#),
        ("R2", "res", &["A2", "0"], r#"{"r":10}"#),
        ("RT", "res", &["B1", "B2"], r#"{"r":76}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    // loop: 10 + 2 + 76 + 2 + 10 = 100 Ohm, 20 mA
    assert!((v(&op, "B1") - v(&op, "B2") - 76.0 * 0.02).abs() < 1e-6, "{} {}", v(&op, "B1"), v(&op, "B2"));
    let r = analysis::ac(&c, "V1", 1e3, 1e9, 5).unwrap();
    assert!(r.series.iter().all(|s| s.mag_db.iter().all(|x| x.is_finite())));
}

#[test]
fn live_view_runs_lines_and_survives_edits() {
    let c = net(&[
        ("V1", "vpulse", &["S", "0"], r#"{"v1":0,"v2":1,"delay":1e-9,"rise":1e-10,"fall":1e-10,"width":20e-9,"period":40e-9}"#),
        ("RS", "res", &["S", "A"], r#"{"r":20}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"td":2e-9,"len":0.4}"#),
        ("RL", "res", &["B", "0"], r#"{"r":1e6}"#),
    ]);
    let mut live = bs_engine::Live::new(&c).unwrap();
    live.set_steps_per_ms(1e4);
    let rep = live.advance(200e-9, 1000.0);
    assert!(!rep.stopped && rep.t > 199e-9, "{rep:?}");
    live.set_param("T1", "z0", 75.0).unwrap();
    let rep = live.advance(100e-9, 1000.0);
    assert!(!rep.stopped && rep.t > 299e-9, "{rep:?}");
    let f = live.frame();
    assert!(f.node_v.iter().all(|v| v.is_finite()));
}

#[test]
fn bad_parameters_are_named() {
    let r = net_unchecked(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
        ("T1", "tline", &["S", "0", "B", "0"], r#"{"z0":50,"len":-1}"#),
        ("RL", "res", &["B", "0"], r#"{"r":50}"#),
    ]);
    let d = r.err().expect("must fail");
    assert!(d.iter().any(|d| d.code == "E_PARAM" && d.message.contains("len")), "{d:#?}");
}

#[test]
fn spice_export_picks_t_ltra_or_modal_lines() {
    let c = net(&[
        ("V1", "vdc", &["S", "0"], r#"{"v":1}"#),
        ("T1", "tline", &["S", "0", "A", "0"], r#"{"z0":50,"td":1e-9,"len":0.2}"#),
        ("T2", "tline", &["A", "0", "B", "0"], r#"{"z0":75,"len":10,"r":0.2}"#),
        ("T3", "tline_diff", &["B", "0", "C", "D", "0", "0"], r#"{"z0o":50,"z0e":70,"len":0.5}"#),
        ("RL", "res", &["C", "D"], r#"{"r":100}"#),
        ("RG", "res", &["D", "0"], r#"{"r":100}"#),
    ]);
    let s = bs_engine::export::to_spice(&c);
    assert!(s.contains("TT1 S 0 A 0 Z0=5e1 TD=1e-9"), "{s}");
    assert!(s.contains("OT2 A 0 B 0 LTRA_T2") && s.contains(".model LTRA_T2 LTRA(R=2e-1"), "{s}");
    assert!(s.contains("TT3_E ") && s.contains("TT3_O ") && s.contains("BT3_EA ") && s.contains("FT3_OA2 "), "{s}");
}

#[test]
fn an_idle_short_line_does_not_slow_a_slow_circuit() {
    // 10 cm PCB trace in a 1 kHz RC circuit: the line is a wire at these time scales, so the step
    // is not held at its 0.6 ns delay and the result equals the circuit without the line
    let mk = |with_line: bool| {
        let mut parts: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V1", "vsin", &["S", "0"], r#"{"amp":1,"freq":1000}"#),
            ("R1", "res", &["S", "A"], r#"{"r":1000}"#),
            ("C1", "cap", &["B", "0"], r#"{"c":1e-7}"#),
        ];
        if with_line {
            parts.push(("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"td":0.6e-9,"len":0.1}"#));
        } else {
            parts.push(("RW", "res", &["A", "B"], r#"{"r":1e-6}"#));
        }
        net(&parts)
    };
    let a = analysis::tran(&mk(true), 3e-3, 1e-5).unwrap();
    let b = analysis::tran(&mk(false), 3e-3, 1e-5).unwrap();
    assert!(a.t.len() < 3 * b.t.len() + 50, "{} points with the line vs {} without", a.t.len(), b.t.len());
    for k in 1..30 {
        let t = k as f64 * 1e-4;
        let (va, vb) = (wave_at(&a, "V(B)", t), wave_at(&b, "V(B)", t));
        assert!((va - vb).abs() < 2e-3, "t {t}: {va} vs {vb}");
    }
    // an edge after a long idle time still travels at the line's speed: the limit returns while waves move
    let c = net(&[
        ("V1", "vpulse", &["S", "0"], r#"{"v1":0,"v2":1,"delay":1e-3,"rise":1e-10,"fall":1e-10,"width":1,"period":2}"#),
        ("RS", "res", &["S", "A"], r#"{"r":50}"#),
        ("T1", "tline", &["A", "0", "B", "0"], r#"{"z0":50,"td":5e-9,"len":1}"#),
        ("RL", "res", &["B", "0"], r#"{"r":1e9}"#),
    ]);
    let w = analysis::tran(&c, 1e-3 + 40e-9, 1e-4).unwrap();
    assert!(w.t.len() < 400, "{} points", w.t.len());
    for (t, want, n) in [(5e-9, 0.5, "V(A)"), (8e-9, 1.0, "V(B)"), (15e-9, 1.0, "V(A)")] {
        let got = wave_at(&w, n, 1e-3 + t);
        assert!((got - want).abs() < 0.02, "{n} at +{t}: {got}");
    }
}
