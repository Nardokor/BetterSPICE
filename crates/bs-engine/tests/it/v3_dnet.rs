//! The digital network `dnet` (devices/dnet.rs) against ngspice's XSPICE cells: event times measured on ngspice 47 with
//! the same bridges, delays and stimulus (`.tran 5n 22u`), and the live view's edit that keeps the stored bits.
use crate::common;
use bs_engine::analysis;
use common::*;

/// (time in us, level) each time `sig` arrives at 0, 1 or 2 V.
fn events(w: &bs_engine::types::Waves, sig: &str) -> Vec<(f64, i32)> {
    let s = wave(w, sig);
    let mut out: Vec<(f64, i32)> = vec![];
    for (t, v) in w.t.iter().zip(s.iter()) {
        let k = v.round();
        if (*v - k).abs() < 1e-3 && out.last().is_none_or(|e| e.1 != k as i32) {
            out.push((t * 1e6, k as i32));
        }
    }
    out
}

#[test]
fn flip_flops_and_latches_move_when_ngspices_do() {
    let head = "adc 0 0 1 2 1e-12 1e-12;adc 1 1 1 2 1e-12 1e-12;adc 2 2 1 2 1e-12 1e-12;adc 3 3 1 2 1e-12 1e-12;";
    let cells = "dff 0 1 2 3 > 4 5 100e-9 200e-9 300e-9 0 10e-9 20e-9;\
                 dlat 0 1 2 3 > 6 7 100e-9 150e-9 200e-9 300e-9 0 10e-9 20e-9;\
                 jkff 0 0 1 2 3 > 8 9 100e-9 200e-9 300e-9 0 10e-9 20e-9;\
                 srlat 2 3 1 - - > 10 11 100e-9 150e-9 200e-9 300e-9 0 10e-9 20e-9;";
    let dacs: String = (0..8).map(|k| format!("dac {} {} 0 2 1 1e-12 1e-12;", k + 4, k + 4)).collect();
    let p = serde_json::json!({ "net": format!("{head}{cells}{dacs}") }).to_string();
    let mut parts: Vec<(&str, &str, Vec<&str>, String)> = vec![
        ("VD", "vpwl", vec!["d", "0"], r#"{"points":[[0,0],[1e-6,0],[1.1e-6,3],[5e-6,3],[5.1e-6,0]]}"#.into()),
        ("VC", "vpwl", vec!["c", "0"], r#"{"points":[[0,0],[2e-6,0],[3e-6,3],[5e-6,3],[6e-6,0],[8e-6,0],[9e-6,3],[11e-6,3],[12e-6,0],[14e-6,0],[15e-6,3],[17e-6,3],[18e-6,0],[20e-6,0],[21e-6,3]]}"#.into()),
        ("VS", "vpwl", vec!["s", "0"], r#"{"points":[[0,0],[13e-6,0],[14e-6,3],[15e-6,3],[16e-6,0]]}"#.into()),
        ("VR", "vpwl", vec!["r", "0"], r#"{"points":[[0,0],[17e-6,0],[18e-6,3],[19e-6,3],[20e-6,0]]}"#.into()),
    ];
    let outs = ["o1", "on1", "o2", "on2", "o3", "on3", "o4", "on4"];
    let mut pins = vec!["d", "c", "s", "r"];
    pins.extend(outs);
    parts.push(("U1", "dnet", pins, p));
    let r: Vec<String> = (0..8).map(|k| format!("RL{k}")).collect();
    for (k, o) in outs.iter().enumerate() {
        parts.push((&r[k], "res", vec![o, "0"], r#"{"r":1e6}"#.into()));
    }
    let list: Vec<(&str, &str, &[&str], &str)> = parts.iter().map(|(a, b, c, d)| (*a, *b, c.as_slice(), d.as_str())).collect();
    let w = analysis::tran(&net(&list), 22e-6, 5e-9).unwrap();
    let want: [&[(f64, i32)]; 8] = [
        &[(0.0, 0), (2.778, 2), (8.788, 0), (13.878, 2), (17.988, 0)],
        &[(0.0, 2), (2.788, 0), (8.778, 2), (13.888, 0), (17.978, 2)],
        &[(0.0, 0), (2.828, 2), (5.158, 1), (5.188, 0), (13.878, 2), (15.558, 0)],
        &[(0.0, 2), (2.838, 0), (5.148, 1), (5.178, 2), (13.888, 0), (15.548, 2)],
        &[(0.0, 0), (2.778, 2), (17.988, 0)],
        &[(0.0, 2), (2.788, 0), (17.978, 2)],
        &[(0.0, 0), (14.828, 2), (15.458, 1)],
        &[(0.0, 2), (14.838, 0), (15.448, 1)],
    ];
    for (o, want) in outs.iter().zip(want) {
        let got = events(&w, &format!("V({o})"));
        assert_eq!(got.iter().map(|e| e.1).collect::<Vec<_>>(), want.iter().map(|e| e.1).collect::<Vec<_>>(), "{o}: {got:?}, ngspice {want:?}");
        for (g, n) in got.iter().zip(want) {
            // ngspice's own points are up to 10 ns apart
            assert!((g.0 - n.0).abs() < 0.012, "{o}: {got:?}, ngspice {want:?}");
        }
    }
}

#[test]
fn a_ring_of_inverters_runs_at_its_delays() {
    // three inverters of 20 ns up and 30 ns down: a period of 3 (20 + 30) ns
    let c = net(&[
        ("U1", "dnet", &["o"], r#"{"net":"inv 0 > 1 20e-9 30e-9;inv 1 > 2 20e-9 30e-9;inv 2 > 0 20e-9 30e-9;dac 0 0 0 2 1 1e-9 1e-9"}"#),
        ("RL", "res", &["o", "0"], r#"{"r":1000}"#),
    ]);
    let w = analysis::tran(&c, 2e-6, 5e-9).unwrap();
    let up: Vec<f64> = events(&w, "V(o)").into_iter().filter(|e| e.1 == 2 && e.0 > 0.2).map(|e| e.0).collect();
    assert!(up.len() > 8, "{up:?}");
    for p in up.windows(2) {
        assert!((p[1] - p[0] - 0.150).abs() < 1e-3, "{up:?}");
    }
}

#[test]
fn a_schmitt_input_holds_between_its_levels_as_ngspices_does() {
    // ngspice 47, adc_bridge(in_low=1.7 in_high=0.9): 0 at 1.3 V from the start, 1 at 1.7 V rising (61.8 us), still 1 at
    // 1.3 V on the way down, 0 at 0.9 V (265.4 us)
    let u = r#"{"net":"adc 0 0 1.7 0.9;dac 0 1 0 3 1"}"#;
    let c = net(&[
        ("VA", "vpwl", &["a", "0"], r#"{"points":[[0,1.3],[50e-6,1.3],[100e-6,3],[200e-6,1.3],[250e-6,1.3],[300e-6,0]]}"#),
        ("U1", "dnet", &["a", "o"], u),
        ("RL", "res", &["o", "0"], r#"{"r":1000}"#),
    ]);
    let w = analysis::tran(&c, 300e-6, 100e-9).unwrap();
    let got = events(&w, "V(o)");
    let turns: Vec<_> = got.iter().filter(|e| e.1 == 0 || e.1 == 3).collect();
    assert_eq!(turns.iter().map(|e| e.1).collect::<Vec<_>>(), [0, 3, 0], "{got:?}");
    assert!((turns[1].0 - 61.76).abs() < 0.2 && (turns[2].0 - 265.38).abs() < 0.2, "{got:?}");
}

#[test]
fn a_net_that_does_not_read_is_refused_by_name() {
    let r = net_unchecked(&[("U1", "dnet", &["a", "o"], r#"{"net":"adc 0 0 1 2;foo 0 > 1;dac 1 1 0 5 2.5"}"#), ("RL", "res", &["o", "0"], r#"{"r":1000}"#)]);
    let msg = match r {
        Ok(c) => analysis::op(&c).err().map(|d| d[0].message.clone()).unwrap_or_default(),
        Err(d) => d[0].message.clone(),
    };
    assert!(msg.contains("foo is not an element"), "{msg}");
}

#[test]
fn a_switch_with_hysteresis_switches_where_ngspices_does_and_goes_out_as_its_switch() {
    // ngspice 47, sw(vt=2 vh=0.5 ron=1 roff=1meg): on at 2.5 V rising, off at 1.5 V falling; at 2.2 V it stays as it starts
    let p = r#"{"von":2.5,"voff":1.5,"ron":1,"roff":1e6,"hold":1}"#;
    let c = net(&[
        ("VC", "vpwl", &["c", "0"], r#"{"points":[[0,0],[1e-4,5],[2e-4,0]]}"#),
        ("VD", "vdc", &["d", "0"], r#"{"v":1}"#),
        ("R1", "res", &["d", "a"], r#"{"r":1000}"#),
        ("S1", "vswitch", &["a", "0", "c", "0"], p),
        ("VM", "vdc", &["m", "0"], r#"{"v":2.2}"#),
        ("R2", "res", &["d", "e"], r#"{"r":1000}"#),
        ("S2", "vswitch", &["e", "0", "m", "0"], p),
        ("R3", "res", &["d", "f"], r#"{"r":1000}"#),
        ("S3", "vswitch", &["f", "0", "m", "0"], r#"{"von":2.5,"voff":1.5,"ron":1,"roff":1e6,"hold":1,"ic":1}"#),
    ]);
    let w = analysis::tran(&c, 2e-4, 1e-6).unwrap();
    let a = wave(&w, "V(a)");
    let at: Vec<f64> = (1..a.len()).filter(|&k| (a[k] > 0.5) != (a[k - 1] > 0.5)).map(|k| wave(&w, "V(c)")[k]).collect();
    assert_eq!(at.len(), 2, "{at:?}");
    assert!((at[0] - 2.5).abs() < 0.01 && (at[1] - 1.5).abs() < 0.01, "{at:?}");
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "e") - 0.999).abs() < 1e-4 && (v(&op, "f") - 0.001).abs() < 1e-4, "{} {}", v(&op, "e"), v(&op, "f"));
    let deck = bs_engine::export::to_spice(&c);
    assert!(deck.contains("sw(vt=2e0 vh=5e-1 ron=1e0 roff=1e6)"), "{deck}");
}
