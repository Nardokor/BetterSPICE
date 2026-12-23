//! BSIM3v3 (devices/semi/bsim3.rs) against ngspice 47 on eight vendor cards: 0.18 um logic, VERSION 3.1 and 3.2, trench, 1500 V and gate driver MOSFETs (V14).
//! `tests/data/bsim3_ngspice.json`: per bias (Vg, Vd, Vb with the source at 0) the drain and bulk current, then the conductance and the capacitance
//! into gate, drain and bulk for a small signal on the gate and for one on the drain. A spare device stands last in each deck: ngspice gives the last
//! VERSION 3.1 device a junction capacitance that its own equations have at 0 without a perimeter, and an identical one before it none.
use crate::common;
use bs_engine::analysis;
use common::*;
use serde_json::Value;

#[test]
fn current_conductance_and_capacitance_are_ngspices() {
    let bad = differences(include_str!("../data/bsim3_ngspice.json"));
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
}

/// Every figure of a table that this engine gives otherwise.
pub fn differences(table: &str) -> Vec<String> {
    let cards: Vec<Value> = serde_json::from_str(table).unwrap();
    let mut bad = vec![];
    for c in &cards {
        let (name, ty, p) = (c["name"].as_str().unwrap(), c["type"].as_str().unwrap(), c["p"].to_string());
        let rows: Vec<Vec<f64>> = c["rows"].as_array().unwrap().iter().map(|r| r.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()).collect();
        // the largest of each column's kind: errors far below it are not of the model
        let top = |k: &[usize]| rows.iter().flat_map(|r| k.iter().map(|&i| r[i].abs())).fold(0.0, f64::max);
        let (gtop, ctop) = (top(&[5, 7, 9, 11, 13, 15]), top(&[6, 8, 10, 12, 14, 16]));
        for r in &rows {
            let src = |x: f64| format!(r#"{{"v":{x}}}"#);
            let n = net(&[
                ("VG", "vdc", &["gs", "0"], &src(r[0])),
                ("VD", "vdc", &["ds", "0"], &src(r[1])),
                ("VB", "vdc", &["bs", "0"], &src(r[2])),
                // the current into each pin as a voltage, 1 MV per ampere
                ("HG", "ccvs", &["ig", "0", "gs", "g"], r#"{"rt":1e6}"#),
                ("HD", "ccvs", &["id", "0", "ds", "d"], r#"{"rt":1e6}"#),
                ("HB", "ccvs", &["ib", "0", "bs", "b"], r#"{"rt":1e6}"#),
                ("M1", ty, &["d", "g", "0", "b"], &p),
            ]);
            let at = format!("{name} at {:?}", &r[..3]);
            let op = analysis::op(&n).unwrap_or_else(|e| panic!("{at}: {e:?}"));
            let mut check = |what: &str, got: f64, want: f64, floor: f64| {
                if (got - want).abs() > 2e-3 * want.abs() + floor {
                    bad.push(format!("{at}: {what} {got:.5e}, ngspice {want:.5e}"));
                }
            };
            let i = |s: &str| -op.pin_i[op.part_ids.iter().position(|k| k == s).unwrap()][0];
            check("Id", i("VD"), r[3], 1e-11);
            check("Ib", i("VB"), r[4], 1e-11);
            for (k, s) in ["VG", "VD"].iter().enumerate() {
                let ac = analysis::ac(&n, s, 1e4, 1e5, 1).unwrap_or_else(|e| panic!("{at}: {e:?}"));
                for (j, t) in ["V(ig)", "V(id)", "V(ib)"].iter().enumerate() {
                    let w = ac.series.iter().find(|x| x.name == *t).unwrap();
                    let (m, a) = (1e-6 * 10f64.powf(w.mag_db[0] / 20.0), w.phase_deg[0].to_radians());
                    let col = 5 + 6 * k + 2 * j;
                    // the phase of a large conductance rounds the small capacitance away on both sides
                    check(&format!("{t}/{s} S"), m * a.cos(), r[col], 1e-6 * gtop + 1e-11);
                    check(&format!("{t}/{s} F"), m * a.sin() / (2.0 * std::f64::consts::PI * 1e4), r[col + 1], 1e-3 * ctop + 1e-9 * m / 6.3e4);
                }
            }
        }
    }
    bad
}
