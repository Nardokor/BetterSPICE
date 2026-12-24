//! The convergence doctor (doctor.rs): a run that fails to converge is retried with a ladder of settings, the first that
//! works is used and named, and a run that converges is never touched.
use bs_engine::analysis::{op_with, tran_with, Method, SimOptions};
use bs_engine::doctor;
use bs_engine::*;

fn verif(name: &str) -> Circuit {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/circuits").join(name);
    load_path(&p).unwrap_or_else(|d| panic!("{name}: {d:#?}"))
}

/// Two Newton iterations are too few for a diode at the operating point: the plain run stops with E_NEWTON.
fn starved(c: &Circuit, rescue: bool) -> SimOptions {
    SimOptions { itl_dc: 3, itl_tran: 3, rescue, ..SimOptions::for_circuit(c) }
}

#[test]
fn operating_point_fails_without_the_doctor_and_passes_with_it() {
    let c = verif("diode_ac.bsc");
    let e = op_with(&c, &starved(&c, false)).unwrap_err();
    assert_eq!(e[0].code, codes::E_NEWTON, "{e:?}");
    let r = op_with(&c, &starved(&c, true)).unwrap_or_else(|d| panic!("{d:#?}"));
    let n = r.diags.iter().find(|d| d.code == codes::W_CONVERGENCE_AIDS).expect("a note");
    assert!(n.message.contains("a slower, finer DC solve and more Newton iterations") && n.message.contains("The result is from that run"), "{}", n.message);
    // the answer is the one a run with enough iterations gives
    let good = op_with(&c, &SimOptions::for_circuit(&c)).unwrap();
    for (a, b) in r.node_v.iter().zip(&good.node_v) {
        assert!((a - b).abs() <= 1e-9 * (1.0 + b.abs()), "{a} against {b}");
    }
}

#[test]
fn transient_fails_without_the_doctor_and_passes_with_it() {
    let c = verif("cmc_curve_100k.bsc");
    let (stop, ms) = (c.file.sim.simulate.as_ref().and_then(|s| s.stop).unwrap(), c.file.sim.simulate.as_ref().and_then(|s| s.max_step).unwrap_or(1e-6));
    let o = |rescue| SimOptions { itl_tran: 1, rescue, ..SimOptions::for_circuit(&c) };
    let e = tran_with(&c, stop, ms, &o(false)).unwrap_err();
    assert!(doctor::is_convergence_failure(&e), "{e:?}");
    let w = tran_with(&c, stop, ms, &o(true)).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(w.diags.iter().any(|d| d.code == codes::W_CONVERGENCE_AIDS), "{:?}", w.diags);
}

#[test]
fn a_run_that_converges_is_not_touched() {
    let c = verif("diode_ac.bsc");
    let o = SimOptions::for_circuit(&c);
    let (stop, ms) = (1e-3, 1e-5);
    let on = tran_with(&c, stop, ms, &SimOptions { rescue: true, ..o.clone() }).unwrap();
    let off = tran_with(&c, stop, ms, &SimOptions { rescue: false, ..o }).unwrap();
    assert_eq!(on.t, off.t);
    for (a, b) in on.series.iter().zip(&off.series) {
        assert_eq!(a.values, b.values, "{}", a.name);
    }
    assert!(!on.diags.iter().any(|d| d.code == codes::W_CONVERGENCE_AIDS));
}

#[test]
fn the_ladder_has_its_rungs_in_order() {
    let o = SimOptions::default();
    let r = doctor::rungs(&o, 1e-6, true);
    let w: Vec<&str> = r.iter().map(|x| x.words.as_str()).collect();
    assert_eq!(w.len(), 10, "{w:?}");
    assert!(w[0].contains("slower, finer DC solve") && r[0].opts.patient && r[0].opts.itl_dc >= 400 && r[0].apply.is_null());
    assert!(w[1].contains("gmin of 1 nS") && r[1].opts.gmin == 1e-9, "{}", w[1]);
    assert!(w[2].contains("100 nS") && r[2].opts.gmin == 1e-7, "{}", w[2]);
    assert!(w[3].starts_with("Gear") && r[3].opts.method == Method::Gear && r[3].apply["method"] == "gear");
    assert!(w[4].contains("maximum step of 100 ns") && r[4].max_step == 1e-7 && r[4].apply["maxStep"] == 1e-7);
    assert!(r[5].opts.method == Method::Gear && r[5].max_step == 1e-7);
    assert!(r[6].opts.gmin == 1e-9 && r[6].opts.method == Method::Gear && r[6].max_step == 1e-7 && r[6].apply["gmin"] == 1e-9);
    // the last resort of the integration is backward Euler, and its words say it also damps real ringing
    assert!(w[7].starts_with("backward Euler") && w[7].contains("damps real ringing") && r[7].opts.method == Method::Euler && r[7].apply["method"] == "be");
    assert!(w[8].contains("short transient from rest") && r[8].opts.from_rest && r[8].apply.is_null() && r[..8].iter().all(|x| !x.opts.from_rest));
    assert!(w[9].contains("after a singular matrix") && r[9].opts.past_singular && r[9].apply.is_null() && r[..9].iter().all(|x| !x.opts.past_singular));
    // an operating point has no step or integration method to change
    assert_eq!(doctor::rungs(&o, 0.0, false).len(), 5);
    // Gear is not offered when it is already set, and a gmin already above a rung is skipped
    let g = SimOptions { method: Method::Gear, gmin: 1e-8, ..SimOptions::default() };
    let w: Vec<String> = doctor::rungs(&g, 1e-6, true).into_iter().map(|x| x.words).collect();
    assert!(!w.iter().any(|x| x.starts_with("Gear")) && !w.iter().any(|x| x.contains("1 nS")), "{w:?}");
}

#[test]
fn every_rung_changes_what_the_engine_runs_with() {
    // gmin from the setup is read (sim.simulate.gmin, what the Fix convergence button writes) and the run still works
    let json = r#"{"bsc":1,"name":"t","sim":{"simulate":{"stop":1e-3,"gmin":1e-9}},"parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},{"id":"GND1","type":"gnd","pins":[[0,4]]},
        {"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1e3}}],"wires":[],"labels":[]}"#;
    let c = load(json).unwrap();
    assert_eq!(SimOptions::for_circuit(&c).gmin, 1e-9);
    assert_eq!(SimOptions::default().gmin, 1e-12);
    assert!(op_with(&c, &SimOptions::for_circuit(&c)).is_ok());
    // Gear: the engine takes its first-order damped rule
    let c = verif("diode_ac.bsc");
    let g = tran_with(&c, 1e-3, 1e-5, &SimOptions { method: Method::Euler, ..SimOptions::for_circuit(&c) }).unwrap();
    let t = tran_with(&c, 1e-3, 1e-5, &SimOptions::for_circuit(&c)).unwrap();
    assert!(g.t != t.t || g.series.iter().zip(&t.series).any(|(a, b)| a.values != b.values));
}

#[test]
fn the_live_view_starts_with_help_when_the_operating_point_needs_it() {
    let c = verif("diode_ac.bsc");
    assert!(Live::new_with(&c, &starved(&c, false)).is_err());
    let mut l = Live::new_with(&c, &starved(&c, true)).unwrap_or_else(|d| panic!("{d:#?}"));
    let rep = l.advance(1e-4, 1e4);
    assert!(!rep.stopped, "{:?}", rep.diags);
    assert!(rep.diags.iter().any(|d| d.code == codes::W_CONVERGENCE_AIDS), "{:?}", rep.diags);
}

#[test]
fn the_buzzer_runs_at_a_small_step_without_a_workaround() {
    // E_SINGULAR at 2 ns on the motional node: the truncation check cut the step to 6e-13 s, where the matrix is at round-off
    let c = load_file_in_tests("buzzer_small_step.bsc");
    let o = SimOptions { rescue: false, ..SimOptions::for_circuit(&c) };
    let w = tran_with(&c, 2e-4, 2e-7, &o).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(w.t.len() > 500);
    assert!(w.diags.iter().all(|d| !d.is_error()), "{:?}", w.diags);
}

fn load_file_in_tests(name: &str) -> Circuit {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/circuits").join(name);
    load_path(&p).unwrap_or_else(|d| panic!("{d:#?}"))
}

/// The LDO example with the ground of one load resistor removed (GND13): ngspice 3.30008 V out, gate 2.98891 V. The op-amp
/// was taken for converged on the wrong rail during source stepping, and no DC method found the operating point.
#[test]
fn the_ldo_without_its_load_finds_its_operating_point_without_help() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/linear-regulators/ldo-output-capacitor-esr-stability.bsc");
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    v["parts"].as_array_mut().unwrap().retain(|q| q["id"] != "GND13");
    let c = load(&v.to_string()).unwrap();
    let r = op_with(&c, &SimOptions { rescue: false, ..SimOptions::for_circuit(&c) }).unwrap_or_else(|d| panic!("{d:#?}"));
    let at = |n: &str| r.node_v[r.net_names.iter().position(|x| x == n).unwrap()];
    assert!((at("OUT_ESR_1R") - 3.30008).abs() < 1e-5 && (at("N@49,12") - 2.98891).abs() < 1e-5, "{} {}", at("OUT_ESR_1R"), at("N@49,12"));
}

/// review_fuzz: the ladder after a failed operating point ran every rung in full where no clock is read: 15 s for an
/// operating point and 31 s for a transient in the WebAssembly build, 13 s for the live view's start (native, which had no
/// budget at all). Now every ladder (op, tran, live start) ends within WORK_FACTOR times the failed run's DC iterations (at
/// least WORK_FLOOR), on every build, with the first error and a note of what was tried. The circuit has no operating
/// point: a source of 1 A + v^2 into 1 ohm (v = 1 + v^2 has no real root).
#[test]
fn a_hopeless_operating_point_ends_within_its_budget() {
    let c = load(
        r#"{"bsc":1,"name":"no solution","parts":[
            {"id":"B1","type":"bsrc","pins":[[0,4],[0,0],[0,0],[0,4]],"p":{"out":"i","expr":"1+v(2,3)^2"}},
            {"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1}},
            {"id":"G1","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[],"probes":[]}"#,
    )
    .unwrap();
    let no = SimOptions { rescue: false, ..SimOptions::for_circuit(&c) };
    let w0 = doctor::dc_work();
    assert_eq!(op_with(&c, &no).unwrap_err()[0].code, codes::E_NEWTON);
    let first = doctor::dc_work() - w0;
    let most = first + (doctor::WORK_FACTOR * first).max(doctor::WORK_FLOOR);
    let aids = |e: &[Diag]| e[0].code == codes::E_NEWTON && e.iter().any(|d| d.code == codes::W_CONVERGENCE_AIDS);
    let w0 = doctor::dc_work();
    let e = op_with(&c, &SimOptions::for_circuit(&c)).unwrap_err();
    let used = doctor::dc_work() - w0;
    assert!(aids(&e) && used <= most, "op: {used} DC iterations (budget {most}), {e:?}");
    let w0 = doctor::dc_work();
    let e = tran_with(&c, 2e-5, 1e-6, &SimOptions::for_circuit(&c)).unwrap_err();
    let used = doctor::dc_work() - w0;
    assert!(aids(&e) && used <= most, "tran: {used} DC iterations (budget {most}), {e:?}");
    let w0 = doctor::dc_work();
    let e = Live::new(&c).err().expect("the live view cannot start either");
    let used = doctor::dc_work() - w0;
    assert!(aids(&e) && used <= most, "live: {used} DC iterations (budget {most}), {e:?}");
    eprintln!("first {first}, budget {most}");
}

/// V = tanh(V) + 0.1 through a wire of 1 nOhm: at 0 V the loop gain is just 1 and the matrix is singular, also with 100 nS on every node.
/// The capacitor carries the loop away from there, so a transient from rest arrives at the solution.
#[test]
fn a_loop_that_is_singular_at_rest_has_an_operating_point_by_a_short_transient() {
    let doc = r#"{"bsc":1,"parts":[
        {"id":"B1","type":"bsrc","pins":[[0,0],[2,0],[4,0]],"p":{"expr":"tanh(v(2))+0.1","ns":0,"out":"v"}},
        {"id":"R1","type":"res","pins":[[6,0],[8,0]],"p":{"r":1e-9}},{"id":"C1","type":"cap","pins":[[10,0],[12,0]],"p":{"c":1e-6}},
        {"id":"G1","type":"gnd","pins":[[2,0]]},{"id":"G2","type":"gnd","pins":[[12,0]]}],
        "wires":[],"labels":[{"name":"a","at":[0,0]},{"name":"b","at":[4,0]},{"name":"a","at":[6,0]},{"name":"b","at":[8,0]},{"name":"b","at":[10,0]}],
        "sim":{"dt":1e-6}}"#;
    let c = load(doc).unwrap_or_else(|d| panic!("{d:#?}"));
    let r = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    let k = r.net_names.iter().position(|n| n == "a").unwrap();
    let v = r.node_v[k];
    // a DC solution, not the end of the transient
    assert!((v - v.tanh() - 0.1).abs() < 1e-9 && v > 0.0, "{v}");
    assert_eq!(r.method, "transient");
    assert!(r.diags.len() == 1 && r.diags[0].message.contains("a short transient from rest"), "{:?}", r.diags);
    let mut l = Live::new(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!((l.frame().node_v[k] - v).abs() < 1e-9, "{:?}", l.frame().node_v);
    let rep = l.advance(1e-5, 1e4);
    assert!(!rep.stopped && (l.frame().node_v[k] - v).abs() < 1e-6, "{:?}", rep.diags);
}

/// The same loop without the capacitor: a transient from rest stays at the singular point, the solution is not singular.
#[test]
fn a_matrix_that_is_singular_at_the_first_iterate_only_has_an_operating_point() {
    let doc = r#"{"bsc":1,"parts":[
        {"id":"B1","type":"bsrc","pins":[[0,0],[2,0],[4,0]],"p":{"expr":"tanh(v(2))+0.1","ns":0,"out":"v"}},
        {"id":"R1","type":"res","pins":[[6,0],[8,0]],"p":{"r":1e-9}},{"id":"G1","type":"gnd","pins":[[2,0]]}],
        "wires":[],"labels":[{"name":"a","at":[0,0]},{"name":"b","at":[4,0]},{"name":"a","at":[6,0]},{"name":"b","at":[8,0]}],"sim":{"dt":1e-6}}"#;
    let c = load(doc).unwrap_or_else(|d| panic!("{d:#?}"));
    let r = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    let v = r.node_v[r.net_names.iter().position(|n| n == "a").unwrap()];
    assert!((v - v.tanh() - 0.1).abs() < 1e-9 && v > 0.0, "{v}");
    assert!(r.diags.len() == 1 && r.diags[0].message.contains("goes on after a singular matrix"), "{:?}", r.diags);
}

/// A comparator whose negative supply is not wired yet. The patient gmin stepping went up and down at one point until the work of
/// the whole ladder was used up (271 710 iterations, no operating point). Now each failure ends nearer to the last solution, and
/// it passes the point: 73 358 iterations, 71 710 of them the first run's.
#[test]
fn patient_gmin_stepping_gets_past_a_hard_point_without_going_round() {
    let doc = r#"{"bsc":1,"name":"open supply","parts":[
        {"id":"V1","type":"vdc","pins":[[0,1],[0,2]],"p":{"v":-1.5}},{"id":"G1","type":"gnd","pins":[[0,2]]},
        {"id":"VP","type":"vdc","pins":[[4,1],[4,2]],"p":{"v":5}},{"id":"G2","type":"gnd","pins":[[4,2]]},
        {"id":"R1","type":"res","pins":[[8,1],[10,1]],"p":{"r":10000}},
        {"id":"U1","type":"comparator","pins":[[8,1],[0,1],[10,1],[4,1],[12,4]],"p":{"hyst":0}}],
        "wires":[],"labels":[{"name":"out","at":[10,1]}],"sim":{"dt":1e-6}}"#;
    let c = load(doc).unwrap_or_else(|d| panic!("{d:#?}"));
    let w0 = doctor::dc_work();
    let l = Live::new(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    let used = doctor::dc_work() - w0;
    assert!(used < 100_000, "{used} DC iterations");
    let f = l.frame();
    let out = f.node_v[f.net_names.iter().position(|n| n == "out").unwrap()];
    // in+ follows the output through R1 and in- is at -1.5 V: the output is high, at the positive supply without a load
    assert!((out - 5.0).abs() < 1e-3, "{out}");
}
