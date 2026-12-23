//! Robustness: odd circuits and odd numbers must end in a clear Diag, never a panic, a hang or a
//! result that silently holds NaN / infinite values. Every device type the engine lists in
//! `capabilities()` (every modelled variant) is run with its defaults and with out-of-range
//! parameters (0, negative, 1e308, 1e-308, "nan", "inf").
mod common;
use bs_engine::params::{pin_counts, specs};
use bs_engine::*;
use common::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Failures found so far (printed by the watchdog too, so a hang does not hide them).
static BAD: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Location of the last panic (the panic hook records it; catch_unwind only returns the message).
static PANIC_AT: Mutex<String> = Mutex::new(String::new());

/// Watchdog: a case that makes no progress for `secs` is a hang (the process exits with the case name).
/// The guard it returns stops the thread when the test ends: a finished test keeps its last progress value
/// forever, and its watchdog must not read that as a hang. Without the guard a test that passed in seconds
/// fired at its next check once the whole target had run past twice `secs`: live_with_odd_steps_and_params_
/// stays_bounded exited the process with 3 at its 600 s check as soon as the hot-swap block's odd-parameter
/// sweep made the target run that long.
fn watchdog(secs: u64) -> (Arc<AtomicUsize>, Arc<Mutex<String>>, WatchdogGuard) {
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut p) = PANIC_AT.lock() {
            *p = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        }
    }));
    let progress = Arc::new(AtomicUsize::new(0));
    let last = Arc::new(Mutex::new(String::new()));
    let done = Arc::new(AtomicBool::new(false));
    let (p, l, d) = (progress.clone(), last.clone(), done.clone());
    std::thread::spawn(move || {
        let mut seen = usize::MAX;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(secs));
            let now = p.load(Ordering::SeqCst);
            if watchdog_fires(now, seen, d.load(Ordering::SeqCst)) {
                eprintln!("failures so far:
{}", BAD.lock().map(|b| b.join("
")).unwrap_or_default());
                eprintln!("HANG in {}", l.lock().unwrap());
                std::process::exit(3);
            }
            seen = now;
        }
    });
    (progress, last, WatchdogGuard { done })
}

/// Does a watchdog check fire? Only for the same progress as its previous check while the test runs.
fn watchdog_fires(now: usize, seen: usize, done: bool) -> bool {
    !done && now == seen
}

/// Stops the watchdog thread when its test returns (also when it unwinds after a panic).
struct WatchdogGuard {
    done: Arc<AtomicBool>,
}

impl Drop for WatchdogGuard {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

fn fail(bad: &mut Vec<String>, s: String) {
    if let Ok(mut b) = BAD.lock() {
        b.push(s.clone());
    }
    bad.push(s);
}

fn all_finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

#[test]
fn a_finished_test_stops_its_watchdog() {
    // A test that returned keeps its last progress value forever; its watchdog must not read that as a hang.
    // Without the guard, live_with_odd_steps_and_params_stays_bounded (a test that passed in seconds) exited
    // the process with 3 at its 600 s check once the hot-swap block's odd-parameter sweep ran the target that long.
    assert!(!watchdog_fires(17, 17, true), "a finished test is not a hang");
    assert!(watchdog_fires(17, 17, false), "the same progress twice while the test runs is a hang");
    assert!(!watchdog_fires(18, 17, false), "progress since the last check is alive");
    assert!(!watchdog_fires(0, usize::MAX, false), "the first check never fires");
}

/// Run op, a short transient and the live view; Err(text) when a result that claims success holds a
/// non-finite number, or when something panicked.
fn exercise(json: &str, stop: f64, max_step: f64) -> Result<(), String> {
    exercise_with(json, stop, max_step, true)
}

/// `live`: also run the live view (the odd-parameter sweep skips it: op and tran cover the models, and
/// 30 000 live runs cost minutes in a debug build).
fn exercise_with(json: &str, stop: f64, max_step: f64, live: bool) -> Result<(), String> {
    let json = json.to_string();
    let trace = std::env::var("ROBUST_TRACE").is_ok();
    let t_start = std::time::Instant::now();
    if trace {
        eprintln!("{json}");
    }
    let r = std::panic::catch_unwind(move || -> Result<(), String> {
        let c = match load(&json) {
            Ok(c) => c,
            Err(d) => {
                if d.is_empty() || d.iter().all(|x| !x.is_error()) {
                    return Err("load failed without an error diag".into());
                }
                return Ok(());
            }
        };
        let t_start = t_start;
        if trace {
            eprintln!("op at {:.2} s", t_start.elapsed().as_secs_f64());
        }
        match analysis::op(&c) {
            Ok(op) => {
                if !all_finite(&op.node_v) || !op.pin_i.iter().all(|p| all_finite(p)) {
                    return Err("op returned non-finite values without an error".into());
                }
            }
            Err(d) => {
                if !d.iter().any(|x| x.is_error()) {
                    return Err("op failed without an error diag".into());
                }
            }
        }
        if trace {
            eprintln!("tran {stop} {max_step} at {:.2} s", t_start.elapsed().as_secs_f64());
        }
        match analysis::tran(&c, stop, max_step) {
            Ok(w) => {
                if !all_finite(&w.t) {
                    return Err("tran time axis not finite".into());
                }
                for s in &w.series {
                    // a part's readout may overflow on such a parameter (gear 1e-308: rpm / gear), as long as a warning
                    // names the part (stress.rs check_waves)
                    if let Some((id, _)) = bs_engine::readouts::parse(&s.name) {
                        if !all_finite(&s.values) && !w.diags.iter().any(|d| d.code == "W_UNPHYSICAL" && d.parts.iter().any(|p| p == id)) {
                            return Err(format!("tran series {} holds non-finite values without a warning", s.name));
                        }
                        continue;
                    }
                    if !all_finite(&s.values) {
                        return Err(format!("tran series {} holds non-finite values without an error", s.name));
                    }
                }
            }
            Err(d) => {
                if !d.iter().any(|x| x.is_error()) {
                    return Err("tran failed without an error diag".into());
                }
            }
        }
        if trace {
            eprintln!("live at {:.2} s", t_start.elapsed().as_secs_f64());
        }
        if !live {
            return Ok(());
        }
        if let Ok(mut l) = Live::new(&c) {
            let rep = l.advance(stop, 2e3);
            if !rep.stopped {
                let f = l.frame();
                if !all_finite(&f.node_v) || !f.pin_i.iter().all(|p| all_finite(p)) {
                    return Err("live frame holds non-finite values while running".into());
                }
            } else if !rep.diags.iter().any(|d| d.is_error()) {
                return Err("live stopped without an error diag".into());
            }
        }
        Ok(())
    });
    match r {
        Ok(x) => x,
        Err(e) => Err(format!(
            "panic at {}: {}",
            PANIC_AT.lock().map(|p| p.clone()).unwrap_or_default(),
            e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
        )),
    }
}

/// One part of `ty`/`variant` with `n` pins, each pin on its own net, every net tied to a 5 V rail
/// or ground through 10 kOhm (so each pin sees a defined, non-trivial bias).
fn one_part(ty: &str, variant: &str, n: usize, p: Value) -> String {
    let mut parts = vec![
        json!({"id":"GND","type":"gnd","pins":[[0,0]]}),
        json!({"id":"VS","type":"vdc","pins":[[0,-4],[0,0]],"p":{"v":5}}),
    ];
    let mut pins = vec![];
    for k in 0..n {
        let x = 4 + 2 * k as i32;
        pins.push(json!([x, 2]));
        parts.push(json!({"id":format!("RB{k}"),"type":"res","pins":[[x, 2],[x, 6]],"p":{"r":1e4}}));
    }
    // the bottom resistor ends: even pins to the rail, odd pins to ground
    let mut rail = vec![];
    let mut gnd = vec![];
    for k in 0..n {
        let x = 4 + 2 * k as i32;
        if k % 2 == 0 {
            rail.push(json!({"name":"RAIL","at":[x, 6]}));
        } else {
            gnd.push(json!({"name":"GNDN","at":[x, 6]}));
        }
    }
    let mut labels: Vec<Value> = rail.into_iter().chain(gnd).collect();
    labels.push(json!({"name":"RAIL","at":[0,-4]}));
    labels.push(json!({"name":"GNDN","at":[0,0]}));
    let mut part = json!({"id":"X1","type":ty,"pins":pins,"p":p});
    if !variant.is_empty() {
        part["variant"] = json!(variant);
    }
    parts.push(part);
    json!({"bsc":1,"name":"robust","parts":parts,"wires":[],"labels":labels}).to_string()
}

fn sweep_targets() -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    for (ty, vs) in devices::capabilities() {
        if params::dynamic_pins(ty) || ty == "gnd" {
            continue;
        }
        let mut variants: Vec<String> = vs.iter().map(|s| s.to_string()).collect();
        variants.insert(0, String::new());
        for v in variants {
            let vo = if v.is_empty() { None } else { Some(v.as_str()) };
            let Some(&n) = pin_counts(ty, vo).first() else { continue };
            out.push((ty.to_string(), v, n));
        }
    }
    out
}

#[test]
fn every_device_with_defaults_runs_or_reports() {
    let (progress, last, _wd) = watchdog(300);
    let mut bad = Vec::new();
    let targets = sweep_targets();
    for (ty, v, n) in &targets {
        progress.fetch_add(1, Ordering::SeqCst);
        *last.lock().unwrap() = format!("{ty}/{v} defaults");
        let j = one_part(ty, v, *n, json!({}));
        if let Err(e) = exercise(&j, 2e-5, 2e-7) {
            fail(&mut bad, format!("{ty}/{v}: {e}"));
        }
    }
    println!("{} device variants", targets.len());
    eprintln!("{}", bad.join("\n"));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn every_device_with_odd_params_runs_or_reports() {
    // a case whose DC point fails runs the whole gmin / source / pseudo-transient ladder: up to ~40 s in a
    // debug build on a busy machine; a hang is a case that does not end at all
    let (progress, last, _wd) = watchdog(300);
    // "nan" and "-inf" take the same path as "inf" (refused by check_part); the defaults test runs the live view
    let weird = [json!(0), json!(-1), json!(1e308), json!(1e-308), json!("inf")];
    let mut bad = Vec::new();
    let mut runs = 0;
    let only = std::env::var("ROBUST_ONLY").ok();
    // the whole sweep is ~21 000 cases (about 11 min in a debug build): by default every 6th case runs,
    // a different sixth for each weird value, plus every case that once failed (REGRESS);
    // ROBUST_FULL=1 runs all of them
    let full = std::env::var("ROBUST_FULL").is_ok() || only.is_some();
    const REGRESS: &[(&str, &str)] = &[
        ("vfunc", "freq"), ("ifunc", "freq"), ("pwmgen", "freq"), ("pid", "out_min"), ("pid", "out_max"), ("deadtime", "vhi"),
        ("sw", "positions"), ("amux", "ron"), ("amux", "ron_vdd"), ("softstart", "tss"), ("tline", "h"), ("tline_diff", "w"),
        ("tline_diff", "h"), ("tline_diff", "s"), ("tline_diff", "t"),
    ];
    let mut case = 0usize;
    for (ty, v, n) in sweep_targets() {
        if only.as_ref().is_some_and(|o| !format!("{ty}/{v}").contains(o.as_str())) {
            continue;
        }
        for s in specs(&ty) {
            for w in &weird {
                case += 1;
                if !full && case % 6 != 0 && !REGRESS.iter().any(|(t, k)| *t == ty && *k == s.key) {
                    continue;
                }
                progress.fetch_add(1, Ordering::SeqCst);
                *last.lock().unwrap() = format!("{ty}/{v} {} = {w}", s.key);
                let j = one_part(&ty, &v, n, json!({ s.key: w }));
                runs += 1;
                // short stop: a 1 ps edge (t_rise = 1e-308 is raised to 1 ps) in this fixture can make a real
                // relaxation oscillation at ~500 GHz (an eFuse whose GND pin floats on 10k), which the engine
                // resolves faithfully at 1e5 steps per ns
                let t0 = std::time::Instant::now();
                if let Err(e) = exercise_with(&j, 2e-8, 1e-9, false) {
                    fail(&mut bad, format!("{ty}/{v} {} = {w}: {e}", s.key));
                }
                if t0.elapsed().as_secs_f64() > 2.0 {
                    println!("slow: {ty}/{v} {} = {w}: {:.1} s", s.key, t0.elapsed().as_secs_f64());
                }
            }
        }
    }
    println!("{runs} odd-parameter runs");
    eprintln!("{}", bad.join("\n"));
    assert!(bad.is_empty(), "{} failures:\n{}", bad.len(), bad.join("\n"));
}

fn diag_codes(r: Result<Circuit, Vec<Diag>>) -> Vec<String> {
    match r {
        Ok(c) => c.diags.iter().map(|d| d.code.to_string()).collect(),
        Err(d) => d.iter().map(|d| d.code.to_string()).collect(),
    }
}

#[test]
fn topology_errors_are_named_before_solving() {
    // no ground
    let j = json!({"bsc":1,"name":"t","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
        {"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}],"wires":[]}).to_string();
    assert!(diag_codes(load(&j)).iter().any(|c| c == "E_NO_GROUND"));
    // shorted source
    let r = net_unchecked(&[("V1", "vdc", &["a", "a"], r#"{"v":5}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]);
    assert!(diag_codes(r).iter().any(|c| c == "E_VSRC_SHORT"));
    // two sources in parallel, an inductor across a source
    let r = net_unchecked(&[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("V2", "vdc", &["a", "0"], r#"{"v":3}"#)]);
    assert!(diag_codes(r).iter().any(|c| c == "E_VSRC_LOOP"));
    let r = net_unchecked(&[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("L1", "ind", &["a", "0"], r#"{"l":1e-3}"#)]);
    assert!(diag_codes(r).iter().any(|c| c == "E_VSRC_LOOP"));
    // a loop of inductors only, driven through a resistor: legal for transient? the DC point is singular
    let r = net_unchecked(&[
        ("V1", "vdc", &["a", "0"], r#"{"v":5}"#),
        ("R1", "res", &["a", "b"], r#"{"r":10}"#),
        ("L1", "ind", &["b", "c"], r#"{"l":1e-3}"#),
        ("L2", "ind", &["c", "b"], r#"{"l":1e-3}"#),
        ("R2", "res", &["c", "0"], r#"{"r":10}"#),
    ]);
    assert!(diag_codes(r).iter().any(|c| c == "E_VSRC_LOOP"));
    // current source into a capacitor only
    let r = net_unchecked(&[("I1", "idc", &["a", "0"], r#"{"i":1e-3}"#), ("C1", "cap", &["a", "0"], r#"{"c":1e-6}"#)]);
    let codes = diag_codes(r);
    assert!(codes.iter().any(|c| c == "E_ISRC_OPEN" || c == "E_FLOATING_NET"), "{codes:?}");
}

#[test]
fn odd_circuits_never_panic_hang_or_nan() {
    let (progress, last, _wd) = watchdog(300);
    type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);
    let cases: Vec<(&str, Vec<P>)> = vec![
        ("floating cap node", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("C1", "cap", &["a", "f"], r#"{"c":1e-9}"#), ("C2", "cap", &["f", "g"], r#"{"c":1e-9}"#)]),
        ("zero ohm", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "0"], r#"{"r":0}"#)]),
        ("1e-300 ohm", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "0"], r#"{"r":1e-300}"#)]),
        ("1e300 ohm", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "b"], r#"{"r":1e300}"#), ("C1", "cap", &["b", "0"], r#"{"c":1e-9}"#)]),
        ("1e300 volt", vec![("V1", "vdc", &["a", "0"], r#"{"v":1e300}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]),
        ("nan volt", vec![("V1", "vdc", &["a", "0"], r#"{"v":"nan"}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]),
        ("inf cap", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "b"], r#"{"r":1}"#), ("C1", "cap", &["b", "0"], r#"{"c":"inf"}"#)]),
        ("1e-300 cap", vec![("V1", "vpulse", &["a", "0"], r#"{"v1":0,"v2":5,"rise":1e-9,"fall":1e-9,"width":1e-6,"period":2e-6}"#), ("R1", "res", &["a", "b"], r#"{"r":1}"#), ("C1", "cap", &["b", "0"], r#"{"c":1e-300}"#)]),
        ("1e300 ind", vec![("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "b"], r#"{"r":1}"#), ("L1", "ind", &["b", "0"], r#"{"l":1e300}"#)]),
        ("1e-300 ind", vec![("V1", "vsin", &["a", "0"], r#"{"amp":5,"freq":1e3}"#), ("R1", "res", &["a", "b"], r#"{"r":1}"#), ("L1", "ind", &["b", "0"], r#"{"l":1e-300}"#)]),
        ("diode across ideal source", vec![("V1", "vdc", &["a", "0"], r#"{"v":100}"#), ("D1", "diode", &["a", "0"], "{}")]),
        ("reverse huge diode", vec![("V1", "vdc", &["0", "a"], r#"{"v":1e6}"#), ("D1", "diode", &["a", "0"], "{}")]),
        ("led straight on 1 kV", vec![("V1", "vdc", &["a", "0"], r#"{"v":1000}"#), ("D1", "led", &["a", "0"], "{}")]),
        ("mosfet gate on ideal pulse", vec![
            ("V1", "vdc", &["d", "0"], r#"{"v":12}"#),
            ("VG", "vpulse", &["g", "0"], r#"{"v1":0,"v2":10,"rise":1e-15,"fall":1e-15,"width":1e-7,"period":2e-7}"#),
            ("M1", "nmos", &["d", "g", "0"], "{}"),
        ]),
        ("current source into diode", vec![("I1", "idc", &["0", "a"], r#"{"i":1e3}"#), ("D1", "diode", &["a", "0"], "{}")]),
        ("current source into open-ish resistor", vec![("I1", "idc", &["0", "a"], r#"{"i":1}"#), ("R1", "res", &["a", "0"], r#"{"r":1e300}"#)]),
        ("opamp no feedback", vec![("V1", "vdc", &["p", "0"], r#"{"v":1e-3}"#), ("U1", "opamp", &["p", "0", "o"], "{}"), ("R1", "res", &["o", "0"], r#"{"r":1e3}"#)]),
        ("opamp positive feedback", vec![("V1", "vdc", &["n", "0"], r#"{"v":1}"#), ("U1", "opamp", &["o", "n", "o"], "{}"), ("R1", "res", &["o", "0"], r#"{"r":1e3}"#)]),
        ("vcvs gain 1e300", vec![("V1", "vdc", &["a", "0"], r#"{"v":1}"#), ("E1", "vcvs", &["o", "0", "a", "0"], r#"{"gain":1e300}"#), ("R1", "res", &["o", "0"], r#"{"r":1}"#)]),
        ("vcvs loop gain 1", vec![("V1", "vdc", &["a", "0"], r#"{"v":1}"#), ("E1", "vcvs", &["o", "0", "o", "0"], r#"{"gain":1}"#), ("R1", "res", &["o", "a"], r#"{"r":1}"#)]),
        ("xfmr shorted secondary", vec![("V1", "vsin", &["a", "0"], r#"{"amp":10,"freq":50}"#), ("T1", "xfmr", &["a", "0", "s", "s"], "{}")]),
        ("pulse with zero edges and period", vec![("V1", "vpulse", &["a", "0"], r#"{"v1":0,"v2":5,"rise":0,"fall":0,"width":0,"period":0}"#), ("R1", "res", &["a", "b"], r#"{"r":1e3}"#), ("C1", "cap", &["b", "0"], r#"{"c":1e-9}"#)]),
        ("sine with 1e300 Hz", vec![("V1", "vsin", &["a", "0"], r#"{"amp":1,"freq":1e300}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]),
        ("pwl with one point and reversed times", vec![("V1", "vpwl", &["a", "0"], r#"{"points":[[1e-6,1],[0,2],[1e-6,3]]}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]),
        ("pwl empty", vec![("V1", "vpwl", &["a", "0"], r#"{"points":[]}"#), ("R1", "res", &["a", "0"], r#"{"r":1}"#)]),
        ("switch toggling an inductor", vec![
            ("V1", "vdc", &["a", "0"], r#"{"v":5}"#),
            ("L1", "ind", &["a", "b"], r#"{"l":1e-3}"#),
            ("S1", "switch", &["b", "0"], r#"{"closed":1}"#),
        ]),
    ];
    let mut bad = Vec::new();
    for (name, parts) in &cases {
        progress.fetch_add(1, Ordering::SeqCst);
        *last.lock().unwrap() = name.to_string();
        let c = match net_unchecked(parts) {
            Ok(c) => c,
            Err(d) => {
                if !d.iter().any(|x| x.is_error()) {
                    fail(&mut bad, format!("{name}: load failed without an error"));
                }
                continue;
            }
        };
        let json = serde_json::to_string(&c.file).unwrap();
        for (stop, ms) in [(1e-5, 1e-7), (1e-3, 0.0), (1e-9, 1e-15)] {
            if let Err(e) = exercise(&json, stop, ms) {
                fail(&mut bad, format!("{name} (stop {stop}, max step {ms}): {e}"));
            }
        }
    }
    eprintln!("{}", bad.join("\n"));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn odd_analysis_arguments_give_diags() {
    let c = net(&[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("R1", "res", &["a", "b"], r#"{"r":1e3}"#), ("C1", "cap", &["b", "0"], r#"{"c":1e-9}"#)]);
    for (stop, ms) in [(0.0, 1e-6), (-1.0, 1e-6), (f64::NAN, 1e-6), (f64::INFINITY, 1e-6), (1e-3, f64::NAN), (1e-3, -1.0), (1e-3, f64::INFINITY), (1e3, 1e-15), (1e-3, 1e-300)] {
        match analysis::tran(&c, stop, ms) {
            Ok(w) => {
                assert!(w.series.iter().all(|s| all_finite(&s.values)), "stop {stop} ms {ms}");
                assert!(*w.t.last().unwrap() >= stop * (1.0 - 1e-9), "stop {stop} ms {ms}: ended at {}", w.t.last().unwrap());
            }
            Err(d) => assert!(d.iter().any(|x| x.is_error()), "stop {stop} ms {ms}: {d:?}"),
        }
    }
    for (a, b, n) in [(0.0, 1e6, 10), (-1.0, 1e6, 10), (1e6, 1.0, 10), (f64::NAN, 1e6, 10), (1.0, f64::INFINITY, 10), (1.0, 1e6, 0), (1e-300, 1e300, 1000)] {
        match analysis::ac(&c, "V1", a, b, n) {
            Ok(r) => assert!(r.series.iter().all(|s| s.mag_db.iter().chain(&s.phase_deg).all(|x| x.is_finite())), "ac {a} {b} {n}"),
            Err(d) => assert!(d.iter().any(|x| x.is_error()), "ac {a} {b} {n}"),
        }
    }
    for (a, b, s) in [(0.0, 5.0, 0.0), (0.0, 5.0, -1.0), (0.0, 5.0, f64::NAN), (5.0, 0.0, 1.0), (0.0, 1e300, 1e-300), (f64::NAN, 1.0, 0.1)] {
        match analysis::dc_sweep(&c, "V1", a, b, s) {
            Ok(w) => assert!(w.series.iter().all(|x| all_finite(&x.values)), "dc {a} {b} {s}"),
            Err(d) => assert!(d.iter().any(|x| x.is_error()), "dc {a} {b} {s}"),
        }
    }
}

#[test]
fn live_with_odd_steps_and_params_stays_bounded() {
    let (progress, last, _wd) = watchdog(300);
    let c = net(&[
        ("V1", "vsin", &["a", "0"], r#"{"amp":5,"freq":1e3}"#),
        ("R1", "res", &["a", "b"], r#"{"r":1e3}"#),
        ("C1", "cap", &["b", "0"], r#"{"c":1e-6}"#),
        ("D1", "diode", &["b", "0"], "{}"),
    ]);
    for dt in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-300, 1e300, 1e-15] {
        for (sim, wall) in [(1e-3, 50.0), (f64::NAN, 50.0), (f64::INFINITY, 50.0), (-1.0, 50.0), (1e-3, f64::NAN), (1e-3, 0.0), (1e300, 50.0)] {
            progress.fetch_add(1, Ordering::SeqCst);
            *last.lock().unwrap() = format!("live dt {dt} advance({sim}, {wall})");
            let mut l = Live::new(&c).unwrap();
            l.set_dt(dt);
            let t0 = std::time::Instant::now();
            let rep = l.advance(sim, wall);
            let el = t0.elapsed().as_secs_f64();
            // generous: a loaded machine (parallel workspace tests) stretches wall time; a hang is caught by the watchdog
            assert!(el < 120.0, "dt {dt} advance({sim}, {wall}) took {el} s");
            if !rep.stopped {
                assert!(all_finite(&l.frame().node_v), "dt {dt} advance({sim}, {wall})");
                assert!(rep.t.is_finite());
            } else {
                assert!(rep.diags.iter().any(|d| d.is_error()));
            }
        }
    }
    // odd parameter edits: refused with a diag, or applied and still finite
    for (part, key, v) in [("R1", "r", 0.0), ("R1", "r", f64::NAN), ("R1", "r", -5.0), ("C1", "c", f64::INFINITY), ("V1", "amp", f64::NAN), ("V1", "freq", 1e300), ("D1", "is", 0.0), ("D1", "n", f64::NAN), ("R9", "r", 1.0), ("R1", "zzz", 1.0)] {
        progress.fetch_add(1, Ordering::SeqCst);
        *last.lock().unwrap() = format!("set_param {part}.{key} = {v}");
        let mut l = Live::new(&c).unwrap();
        l.advance(1e-4, 50.0);
        match l.set_param(part, key, v) {
            Ok(()) => {
                let rep = l.advance(1e-4, 50.0);
                if !rep.stopped {
                    assert!(all_finite(&l.frame().node_v), "{part}.{key} = {v}: non-finite frame");
                } else {
                    assert!(rep.diags.iter().any(|d| d.is_error()), "{part}.{key} = {v}");
                }
            }
            Err(d) => assert!(d.is_error() && !d.message.is_empty(), "{part}.{key} = {v}"),
        }
    }
}

/// Every part the library offers (ui/public/catalog/taxonomy.json) either builds in the engine (the same
/// crate the WASM build runs) or is refused with an error naming it; and `capabilities()` (which the
/// library uses to tag parts "symbol only") lists exactly the ones that build.
#[test]
fn every_library_part_builds_or_is_refused_by_name() {
    let tax: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/public/catalog/taxonomy.json")).unwrap()).unwrap();
    let caps = devices::capabilities();
    let mut seen = std::collections::BTreeSet::new();
    let (mut built, mut refused, mut bad) = (Vec::new(), Vec::new(), Vec::new());
    for f in tax["families"].as_array().unwrap() {
        for sc in f["subcategories"].as_array().unwrap() {
            for p in sc["parts"].as_array().unwrap() {
                let ty = p["type"].as_str().unwrap().to_string();
                let v = p["variant"].as_str().unwrap_or("").to_string();
                if !seen.insert((ty.clone(), v.clone())) || params::dynamic_pins(&ty) {
                    continue;
                }
                let vo = if v.is_empty() { None } else { Some(v.as_str()) };
                let n = pin_counts(&ty, vo).first().copied().unwrap_or(2);
                let j = one_part(&ty, &v, n, json!({}));
                let claimed = caps.iter().any(|(t, vs)| *t == ty && (vs.is_empty() || v.is_empty() || vs.contains(&v.as_str())));
                let names_x1 = |d: &[Diag]| d.iter().any(|x| x.is_error() && (x.parts.iter().any(|id| id == "X1") || x.message.contains("X1")));
                match load(&j) {
                    Ok(c) => match engine::Engine::new(&c) {
                        Ok(_) => {
                            built.push(format!("{ty}/{v}"));
                            // supply-current placeholders (pins open until a model is assigned, W_NO_MODEL style) and
                            // mechanical parts have no physics: capabilities() leaves them out on purpose
                            let placeholder = matches!(ty.as_str(), "display" | "tp" | "mhole" | "fiducial");
                            if !claimed && !placeholder {
                                bad.push(format!("{ty}/{v} builds but capabilities() does not list it (the library tags it symbol only)"));
                            }
                        }
                        Err(d) => {
                            if !names_x1(&d) {
                                bad.push(format!("{ty}/{v}: refused without naming X1: {d:?}"));
                            }
                            if claimed {
                                bad.push(format!("{ty}/{v}: capabilities() lists it but it does not build: {}", d[0].message));
                            }
                            refused.push(format!("{ty}/{v}: {}", d[0].message));
                        }
                    },
                    Err(d) => {
                        if !names_x1(&d) {
                            bad.push(format!("{ty}/{v}: load failed without naming X1: {:?}", d.iter().filter(|x| x.is_error()).collect::<Vec<_>>()));
                        }
                        let first = d.iter().find(|x| x.is_error()).map(|x| x.message.clone()).unwrap_or_default();
                        if claimed {
                            bad.push(format!("{ty}/{v}: capabilities() lists it but it does not load: {first}"));
                        }
                        refused.push(format!("{ty}/{v}: {first}"));
                    }
                }
            }
        }
    }
    println!("{} library parts build, {} refused:\n{}", built.len(), refused.len(), refused.join("\n"));
    eprintln!("{}", bad.join("\n"));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `npn` / `pnp` variant `prebias` is the transistor with R1 (base series) and R2 (base-emitter), like
/// the same circuit drawn with discrete resistors (it used to simulate as a bare transistor), in op,
/// transient and the SPICE export.
#[test]
fn prebias_transistor_matches_discrete_resistors() {
    for (kind, vcc, vin) in [("npn", 5.0, 3.3), ("pnp", -5.0, -3.3)] {
        let (sc, si) = (format!(r#"{{"v":{vcc}}}"#), format!(r#"{{"v":{vin}}}"#));
        let pre = net_var(
            &[
                ("VCC", "vdc", &["vcc", "0"], &sc),
                ("VIN", "vdc", &["in", "0"], &si),
                ("RL", "res", &["vcc", "c"], r#"{"r":1000}"#),
                ("Q1", kind, &["c", "in", "0"], r#"{"r1":4700,"r2":47000}"#),
            ],
            &[("Q1", "prebias")],
        );
        let disc = net(&[
            ("VCC", "vdc", &["vcc", "0"], &sc),
            ("VIN", "vdc", &["in", "0"], &si),
            ("RL", "res", &["vcc", "c"], r#"{"r":1000}"#),
            ("R1", "res", &["in", "bi"], r#"{"r":4700}"#),
            ("R2", "res", &["bi", "0"], r#"{"r":47000}"#),
            ("Q1", kind, &["c", "bi", "0"], "{}"),
        ]);
        let (a, b) = (analysis::op(&pre).unwrap(), analysis::op(&disc).unwrap());
        assert!((v(&a, "c") - v(&b, "c")).abs() < 1e-9, "{kind}: {} vs {}", v(&a, "c"), v(&b, "c"));
        assert!(v(&a, "c").abs() < 0.3, "{kind} saturates: {}", v(&a, "c"));
        // base pin current = current through R1; emitter = collector + base
        let q = a.part_ids.iter().position(|p| p == "Q1").unwrap();
        let ib_disc = (vin - v(&b, "bi")) / 4700.0;
        assert!((a.pin_i[q][1] - ib_disc).abs() < 1e-9 * (1.0 + ib_disc.abs()), "{kind}: ib {} vs {ib_disc}", a.pin_i[q][1]);
        assert!(a.pin_i[q].iter().sum::<f64>().abs() < 1e-12, "{kind}: KCL {:?}", a.pin_i[q]);
        let spice = to_spice(&pre);
        assert!(spice.contains("RQ1_R1") && spice.contains("RQ1_R2") && spice.contains(" Q1_bi 0 "), "{spice}");
    }
}
