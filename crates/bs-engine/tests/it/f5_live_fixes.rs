//! Beta fixes of the live engine (Phase 3, F5): D44 the first step from setDt's exact max step, D46 the step after a
//! value edit, D48 the LDO's monotone source / sink split, D30 the note for a Setup method or gmin the live view does
//! not use.
use bs_engine::*;
use bs_engine::math::CrMath as _;

fn rc(r: f64, extra_sim: &str) -> Circuit {
    let json = format!(
        r#"{{"bsc":1,"sim":{{"dt":1e-6{extra_sim}}},"parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},
          {{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{{"r":{r}}}}},{{"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{{"c":1e-6}}}},
          {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[[0,4,4,4]]}}"#
    );
    load(&json).unwrap_or_else(|d| panic!("{d:#?}"))
}

/// D44: the max step given before the first step sets the first step as Simulate's does (min(tstop / 100, tstep) / 10
/// / 10 with no breakpoint), not the document's sim.dt as serde_json parsed it.
#[test]
fn first_step_comes_from_the_max_step_set_before_it() {
    let c = rc(1000.0, r#","start":"rest""#);
    let mut l = Live::new(&c).unwrap();
    let ms = 9.999999999999999e-6;
    l.set_dt(ms);
    l.advance(1e-12, 1e9);
    assert_eq!(l.frame().t.to_bits(), (ms / 10.0 / 10.0).to_bits(), "first step {}", l.frame().t);
}

/// D46: an RC whose time constant becomes 10 live steps (R 1 k -> 10 ohm) follows the closed form after the edit:
/// v(t) = 5 + (v0 - 5) exp(-t / tau). Before, the step after the edit was the full live step at order 1 with no
/// truncation check, 1.05 % of the range off 3 us after the edit.
#[test]
fn value_edit_restarts_the_step() {
    let c = rc(1000.0, r#","start":"rest""#);
    let out = c.net_at([4, 0]).unwrap();
    let mut l = Live::new(&c).unwrap();
    while l.frame().t < 7.3e-4 {
        l.advance(7.3e-4 - l.frame().t, 1e9);
    }
    let (te, v0) = (l.frame().t, l.frame().node_v[out]);
    l.set_param("R1", "r", 10.0).unwrap();
    let tau = 10.0 * 1e-6;
    let mut worst = 0.0f64;
    while l.frame().t < te + 3e-5 {
        l.advance(1e-6, 1e9);
        let t = l.frame().t - te;
        let want = 5.0 + (v0 - 5.0) * (-t / tau).cr_exp();
        worst = worst.max((l.frame().node_v[out] - want).abs() / (5.0 - v0));
    }
    assert!(worst < 2e-3, "largest difference from the closed form {worst:.2e} of the step");
}

/// D48: the LM317 example with R1 = 1234.5 ohm and C1 charged above the new set point comes down into regulation:
/// Simulate and the live view both stalled at a 1e-12 s step there (E_TIMESTEP) before.
#[test]
fn ldo_enters_regulation_from_above() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/linear-regulators/lm317-adjustable-regulator.bsc");
    let mut d: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for p in d["parts"].as_array_mut().unwrap() {
        if p["id"] == "R1" {
            p["p"]["r"] = serde_json::json!(1234.5);
        }
        if p["id"] == "C1" {
            p["p"]["ic"] = serde_json::json!(5.03);
        }
    }
    let c = load(&d.to_string()).unwrap();
    let w = analysis::tran(&c, 0.04, 2e-4).unwrap_or_else(|e| panic!("{e:#?}"));
    let out = w.series.iter().find(|s| s.name == "V(OUT)").unwrap();
    // V(OUT) = 1.25 (1 + 720 / 1234.5) + 50 uA * 720 = 2.015 V
    let v = *out.values.last().unwrap();
    assert!((v - 2.015).abs() < 0.02, "V(OUT) at 40 ms {v}");
    // 216 points with the fix (200 max steps plus the corners); the monotone split alone came through in 917,597 steps of
    // down to 3 fs
    assert!(w.t.len() < 2000, "{} points", w.t.len());
    // the live view the same way: from the example's start, R1 edited at 6.33 ms
    let mut d2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    d2["sim"]["dt"] = serde_json::json!(1e-4);
    let c2 = load(&d2.to_string()).unwrap();
    let mut l = Live::new(&c2).unwrap();
    l.advance(6.33e-3, 1e9);
    l.set_param("R1", "r", 1234.5).unwrap();
    let r = l.advance(0.03, 2e5);
    assert!(!r.stopped && !r.budget_hit, "live: {} steps, t = {}, {:#?}", r.steps, r.t, r.diags);
}

/// D30: a Setup gmin the live view does not use is said at load.
#[test]
fn setup_note_names_the_method_and_gmin() {
    let gear = rc(1000.0, r#","simulate":{"method":"gear","gmin":1e-9}"#);
    let n = Live::setup_note(&gear).expect("a note");
    assert_eq!(n.code, "W_LIVE_SETUP");
    assert!(n.message.contains("Gear") && n.message.contains("gmin"), "{}", n.message);
    assert!(Live::setup_note(&rc(1000.0, r#","simulate":{"method":"trap"}"#)).is_none());
    assert!(Live::setup_note(&rc(1000.0, "")).is_none());
}
