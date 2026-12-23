//! A loss-model part goes to ngspice as its ideal switch: the same currents and voltages as this engine, no losses.
use bs_engine::{analysis, export};

/// A 400 V leg with dead time into an RL load, as MOSFETs, IGBTs and P-channel on top: load current and switch node.
#[test]
fn a_loss_model_leg_runs_the_same_in_ngspice() {
    bs_ngspice::require_ngspice!();
    let gate = |id: &str, a: &str, b: &str, delay: f64, v1: f64, v2: f64| {
        format!(r#"{{"id":"{id}","type":"vpulse","pins":[{a},{b}],"p":{{"v1":{v1},"v2":{v2},"delay":{delay},"rise":1e-8,"fall":1e-8,"width":4.8e-6,"period":1e-5}}}}"#)
    };
    let p = r#""loss_model":1,"lm_ron":0.06,"lm_vce":1.5,"lm_rd":0.02,"lm_vf":1.6,"lm_itest":20,"lm_vtest":400,"fwd":1"#;
    for (hi, lo) in [("nmos", "nmos"), ("igbt", "igbt"), ("pmos", "nmos")] {
        let top = if hi == "pmos" {
            format!(r#"{{"id":"HI","type":"pmos","variant":"power","pins":[[8,10],[4,2],[0,0]],"p":{{{p},"vto":-3}}}},{}"#, gate("VG1", "[4,2]", "[0,0]", 0.0, 0.0, -12.0))
        } else {
            format!(r#"{{"id":"HI","type":"{hi}","pins":[[0,0],[4,2],[8,10]],"p":{{{p}}}}},{}"#, gate("VG1", "[4,2]", "[8,10]", 0.0, 0.0, 12.0))
        };
        let json = format!(
            r#"{{"bsc":1,"name":"leg","parts":[
            {{"id":"VIN","type":"vdc","pins":[[0,0],[0,20]],"p":{{"v":400}}}},{top},
            {{"id":"LO","type":"{lo}","pins":[[8,10],[4,12],[0,20]],"p":{{{p}}}}},{},
            {{"id":"L1","type":"ind","pins":[[8,10],[14,10]],"p":{{"l":1e-4}}}},
            {{"id":"R1","type":"res","pins":[[14,10],[0,20]],"p":{{"r":10}}}},
            {{"id":"G","type":"gnd","pins":[[0,20]]}}],"wires":[],"labels":[{{"name":"SW","at":[8,10]}},{{"name":"OUT","at":[14,10]}}]}}"#,
            gate("VG2", "[4,12]", "[0,20]", 5e-6, 0.0, 12.0)
        );
        let c = bs_engine::load(&json).unwrap_or_else(|d| panic!("{d:#?}"));
        let w = analysis::tran(&c, 1e-4, 2e-8).unwrap();
        let ng = bs_ngspice::run_netlist(&export::to_spice_deck(&c, &[".tran 20n 100u 0 20n"]), &["time", "v(OUT)", "v(SW)"]).unwrap_or_else(|e| panic!("{hi}: {e:?}"));
        let mean = |t: &[f64], v: &[f64]| {
            let k = t.iter().position(|&x| x >= 5e-5).unwrap();
            t[k..].windows(2).zip(v[k..].windows(2)).map(|(t, v)| 0.5 * (t[1] - t[0]) * (v[0] + v[1])).sum::<f64>() / (t[t.len() - 1] - t[k])
        };
        for (k, name) in [(1, "V(OUT)"), (2, "V(SW)")] {
            let (a, b) = (mean(&w.t, &w.get(name).unwrap().values), mean(&ng[0].1, &ng[k].1));
            assert!((a - b).abs() < 2e-3 * b.abs(), "{hi} {name}: engine {a}, ngspice {b}");
        }
        // the drop of the lower switch or its diode late in the off half, where nothing moves any more
        let at = |t: &[f64], v: &[f64], x: f64| {
            let k = t.iter().position(|&y| y >= x).unwrap();
            v[k - 1] + (v[k] - v[k - 1]) * (x - t[k - 1]) / (t[k] - t[k - 1])
        };
        let (a, b) = (at(&w.t, &w.get("V(SW)").unwrap().values, 9.8e-5), at(&ng[0].1, &ng[2].1, 9.8e-5));
        assert!((a - b).abs() < 0.02, "{hi} low drop: engine {a}, ngspice {b}");
    }
}
