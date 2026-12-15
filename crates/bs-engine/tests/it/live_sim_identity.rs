//! The live view at Simulate's step gives Simulate's numbers to the last bit (the live accuracy figure, section 3.1).
//! The live engine runs with the document's `sim.dt` and `set_dt` both at Simulate's max step, a scope row on every
//! step; every Simulate time point the live run also has is compared bit for bit, every node voltage and every pin
//! current of a two-pin part. `compare` (the figure's check) leaves out the points within 3 max steps of the stop, as
//! the figure does; `stepwise` (LV-ID2's check) compares every step up to and including the stop: the live run takes
//! the Setup's stop as its stop breakpoint (live.rs first_step) and lands on it as Simulate does.
//! The diode and LED examples differed (V(RECTIFIER) 6.6e-8 of its range): their max step is 1 / 25 of the stop time,
//! Simulate's first step min(stop / 100, max step) / 100 = 0.5 us and the live view's max step / 100 = 2 us; Newton then
//! ended at other last digits at the first shared point (2 us) and every point after it differed.
use bs_engine::*;

struct Run {
    t: Vec<f64>,
    s: Vec<(String, Vec<f64>)>,
}

fn doc(path: &str, dt: Option<f64>) -> Circuit {
    doc_until(path, dt, None)
}

/// The example with the live step `dt` and the Setup's stop time `stop` (when given).
fn doc_until(path: &str, dt: Option<f64>, stop: Option<f64>) -> Circuit {
    let p = format!("{}/../../examples/{}", env!("CARGO_MANIFEST_DIR"), path);
    let txt = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"));
    let mut v: serde_json::Value = serde_json::from_str(&txt).unwrap();
    if let Some(dt) = dt {
        v["sim"]["dt"] = serde_json::json!(dt);
    }
    if let Some(stop) = stop {
        v["sim"]["simulate"]["stop"] = serde_json::json!(stop);
    }
    load(&v.to_string()).unwrap_or_else(|d| panic!("{path}: {d:#?}"))
}

fn times(c: &Circuit) -> (f64, f64) {
    let s = c.file.sim.simulate.as_ref();
    let stop = s.and_then(|s| s.stop).unwrap_or(5e-3);
    let ms = s.and_then(|s| s.max_step).unwrap_or(stop / 1000.0);
    (stop, ms)
}

fn live(c: &Circuit, dt: f64, stop: f64, names: &[String]) -> Run {
    let nets: Vec<i32> = names.iter().filter_map(|n| n.strip_prefix("V(").and_then(|n| n.strip_suffix(')'))).map(|n| c.nets.iter().position(|x| x.name == n).unwrap() as i32).collect();
    let parts: Vec<u32> = names.iter().filter_map(|n| n.strip_prefix("I(").and_then(|n| n.strip_suffix(')'))).map(|n| c.parts.iter().position(|p| p.id == n).unwrap() as u32).collect();
    let mut l = Live::new(c).unwrap_or_else(|d| panic!("{d:#?}"));
    l.set_dt(dt);
    l.set_steps_per_ms(1.0);
    l.set_sampler(&nets, &parts, 1e-300);
    let w = 1 + nets.len() + parts.len();
    let f = l.frame();
    let mut rows = vec![f.t];
    rows.extend(nets.iter().map(|&k| f.node_v[k as usize]));
    rows.extend(parts.iter().map(|&k| f.pin_i[k as usize][0]));
    let mut t = 0.0;
    while t < stop {
        let r = l.advance(stop / 200.0, 1e9);
        assert!(!r.stopped, "{:#?}", r.diags);
        t = r.t;
        let mut b = vec![0.0; l.sampled_len()];
        l.take_samples(&mut b);
        rows.extend(b);
    }
    let n = rows.len() / w;
    let col = |j: usize| (0..n).map(|k| rows[k * w + j]).collect::<Vec<f64>>();
    Run { t: col(0), s: names.iter().enumerate().map(|(j, nm)| (nm.clone(), col(1 + j))).collect() }
}

struct Cmp {
    signals: usize,
    differ: usize,
    matched: usize,
    unmatched: usize,
}

/// Live at Simulate's max step against Simulate on Simulate's points up to 3 max steps before the stop; prints each
/// difference and each Simulate point the live run does not have.
fn compare(path: &str) -> Cmp {
    let c0 = doc(path, None);
    let (stop, ms) = times(&c0);
    let c = doc(path, Some(ms));
    let sim = analysis::tran(&c0, stop, ms).unwrap_or_else(|d| panic!("{path}: {d:#?}"));
    let two: Vec<String> = c0.parts.iter().filter(|p| p.pins.len() == 2 && p.kind != "gnd").map(|p| format!("I({})", p.id)).collect();
    let names: Vec<String> = sim.series.iter().map(|s| s.name.clone()).filter(|n| (n.starts_with("V(") && !n.starts_with("V(N@")) || two.contains(n)).collect();
    let lv = live(&c, ms, stop, &names);
    let (mut bad, mut matched, mut unmatched) = (0, 0, 0);
    let mut first = true;
    for (nm, lvv) in &lv.s {
        let sv = &sim.series.iter().find(|s| &s.name == nm).unwrap().values;
        let mut j = 0;
        let mut worst: Option<(f64, f64, f64)> = None;
        for (k, &t) in sim.t.iter().enumerate() {
            if t > stop - 3.0 * ms {
                break;
            }
            while j + 1 < lv.t.len() && lv.t[j] < t {
                j += 1;
            }
            if lv.t[j] != t {
                if first {
                    unmatched += 1;
                    eprintln!("{path}: Simulate point {k} t = {t:e} has no live point (live {:e})", lv.t[j]);
                }
                continue;
            }
            if first {
                matched += 1;
            }
            if lvv[j].to_bits() != sv[k].to_bits() && worst.is_none() {
                worst = Some((t, sv[k], lvv[j]));
            }
        }
        first = false;
        if let Some((t, a, b)) = worst {
            bad += 1;
            eprintln!("{path}: {nm} first differs at t = {t:e}: Simulate {a:e}, live {b:e}");
        }
    }
    Cmp { signals: lv.s.len(), differ: bad, matched, unmatched }
}

#[test]
fn diode_and_led_examples_live_equals_simulate() {
    for path in ["diode-circuits/schottky-vs-silicon-drop.bsc", "diode-circuits/led-colors-forward-voltage.bsc"] {
        let r = compare(path);
        assert!(r.signals >= 7 && r.matched >= 29, "{path}: {} signals on {} points", r.signals, r.matched);
        assert_eq!(r.unmatched, 0, "{path}: {} of Simulate's points have no live point at the same time", r.unmatched);
        assert_eq!(r.differ, 0, "{path}: {} of {} signals differ between live and Simulate", r.differ, r.signals);
    }
}

/// The other examples whose max step is above a hundredth of their Setup's stop time: they started with a different
/// first step too (their values matched only because they settle in one Newton iteration, or did not share points).
#[test]
fn coarse_step_examples_live_equals_simulate() {
    for path in [
        "basics/wheatstone-bridge-null-detector.bsc",
        "led-drivers/led-current-shared-resistor-versus-one-per-led.bsc",
        "led-drivers/led-strip-series-parallel-12v.bsc",
        "led-drivers/lm317-constant-current-led-source.bsc",
        "sensors/lm35-temperature-gain-stage.bsc",
        "sensors/load-cell-instrumentation-amplifier.bsc",
        "sensors/ntc-bridge-amplifier.bsc",
        "sensors/quarter-bridge-nonlinearity-half-bridge.bsc",
        "sensors/thermistor-divider-linearising-parallel-resistor.bsc",
        "sensors/thermistor-linearisation-lut.bsc",
        "transistor-amplifiers/bjt-bias-fixed-vs-divider.bsc",
        "transistor-amplifiers/bjt-switch-base-resistor-forced-beta-saturation.bsc",
    ] {
        let r = compare(path);
        assert!(r.signals > 0 && r.matched >= 10, "{path}: {} signals on {} points", r.signals, r.matched);
        assert_eq!(r.unmatched, 0, "{path}: {} of Simulate's points have no live point at the same time", r.unmatched);
        assert_eq!(r.differ, 0, "{path}: {} of {} signals differ between live and Simulate", r.differ, r.signals);
    }
}

/// Step by step, as LV-ID2 checks it: Simulate to `stop` = min(Setup stop, `cap` max steps) and the live run of the same
/// document with that stop in its Setup take the same steps with the same bits, every step up to and including the stop.
/// Returns the first difference (step, what) or None, and the number of steps compared.
fn stepwise(path: &str, cap: f64) -> (Option<String>, usize) {
    let c0 = doc_until(path, None, None);
    let (setup_stop, ms) = times(&c0);
    let stop = setup_stop.min(cap * ms);
    let c = doc_until(path, Some(ms), Some(stop));
    let sim = analysis::tran(&c0, stop, ms).unwrap_or_else(|d| panic!("{path}: {d:#?}"));
    let names: Vec<String> = sim.series.iter().map(|s| s.name.clone()).filter(|n| (n.starts_with("V(") && !n.starts_with("V(N@")) || c0.parts.iter().any(|p| p.pins.len() == 2 && p.kind != "gnd" && *n == format!("I({})", p.id))).collect();
    let lv = live(&c, ms, stop, &names);
    // the live rows start with the frame at t = 0; Simulate starts there too unless it starts with uic
    let off = if sim.t[0] == 0.0 { 0 } else { 1 };
    let n = sim.t.len();
    if sim.t[n - 1] != stop {
        eprintln!("{path}: Simulate ends at {:e}, stop {stop:e}, {n} points", sim.t[n - 1]);
    }
    for k in 0..n {
        let Some(&lt) = lv.t.get(k + off) else { return (Some(format!("step {k}: no live row")), k) };
        if lt.to_bits() != sim.t[k].to_bits() {
            return (Some(format!("step {k} of {n}: time live {lt:e} Simulate {:e} (stop {stop:e}, max step {ms:e})", sim.t[k])), k);
        }
        for (nm, v) in &lv.s {
            let sv = sim.series.iter().find(|s| &s.name == nm).unwrap().values[k];
            if v[k + off].to_bits() != sv.to_bits() {
                return (Some(format!("step {k} of {n}: {nm} at t = {lt:e}: live {:e} Simulate {sv:e}", v[k + off])), k);
            }
        }
    }
    (None, n)
}

/// The X2 / common-mode choke / Y capacitor mains filter (LV-ID2, 0.9.0 gate): Simulate shortens its last steps to land
/// on the stop time (its stop breakpoint, and after a switch event a tenth of the way to it); the live run had no stop
/// breakpoint and went on at its own steps, so the last 16 steps before the stop differed (step 8694 of 8710: live
/// 2.4981185e-3, Simulate 2.4981093e-3).
#[test]
fn mains_emi_filter_live_equals_simulate_up_to_the_stop() {
    let (bad, n) = stepwise("protection/mains-emi-filter-x2-cmc-y-capacitor-conducted-noise.bsc", 5000.0);
    assert!(bad.is_none(), "{}", bad.unwrap());
    assert!(n > 8000, "{n} steps");
}

/// Every example, step by step (LV-ID2's check over all of them, every node voltage and two-pin current instead of
/// LV-ID2's 6 and 2): `cargo test --test live_sim_identity all_examples -- --ignored`, sharded with LV_SHARD=k/n.
/// Documents whose live run differs from Simulate by design are left out as LV-ID2 leaves them out (lib.mjs
/// knownDifference: a Setup gmin, sim.start rest), and so are those Simulate refuses. Both run the Setup's
/// integration method (LV-SET1).
#[test]
#[ignore]
fn all_examples_live_equals_simulate_stepwise() {
    let root = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    fn walk(d: &std::path::Path, root: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if !name.starts_with('_') {
                    walk(&p, root, out);
                }
            } else if name.ends_with(".bsc") {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    walk(std::path::Path::new(&root), std::path::Path::new(&root), &mut files);
    files.sort();
    // floor: an empty or missing examples folder compared nothing and passed
    assert!(files.len() >= 500, "only {} examples under {root}: the folder is missing or empty", files.len());
    let (k, n) = std::env::var("LV_SHARD").ok().and_then(|s| s.split_once('/').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()))).unwrap_or((0, 1));
    let (mut same, mut bad, mut skip) = (0, Vec::new(), 0);
    for (i, f) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{root}/{f}")).unwrap()).unwrap();
        let s = &v["sim"]["simulate"];
        let known = !s["gmin"].is_null() || v["sim"]["start"].as_str() == Some("rest");
        let Ok(c0) = load(&v.to_string()) else {
            skip += 1;
            continue;
        };
        let (stop, ms) = times(&c0);
        if known || analysis::tran(&c0, stop.min(5000.0 * ms), ms).is_err() {
            skip += 1;
            continue;
        }
        let r = std::panic::catch_unwind(|| stepwise(f, 5000.0));
        match r {
            Ok((None, _)) => same += 1,
            Ok((Some(d), _)) => bad.push(format!("{f}: {d}")),
            Err(e) => bad.push(format!("{f}: live failed: {}", e.downcast_ref::<String>().map(|s| s.as_str()).unwrap_or("panic").chars().take(200).collect::<String>())),
        }
    }
    for b in &bad {
        eprintln!("DIFF {b}");
    }
    eprintln!("SHARD {k}/{n}: {same} identical, {} differ, {skip} not compared", bad.len());
    assert!(bad.is_empty());
    // floor: at least a tenth of this shard's examples were really compared (a loop that skipped them all passed)
    let share = files.len() / n;
    assert!(same >= share / 10 && same > 0, "only {same} of this shard's {share} examples were compared ({skip} skipped)");
}
