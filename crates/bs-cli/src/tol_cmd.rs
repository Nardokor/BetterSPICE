//! Headless `tolerance` and `measure` tools, and the named measurements of `get_measurements`.
//! The maths lives in bs-engine (`tolerance`, `measure`). This file reads the arguments, loads the circuit and shapes the answer.

use std::path::Path;

use bs_engine::measure::{self, Data, MeasureDef};
use bs_engine::tolerance::{self, Base, Mode, Spec};
use bs_engine::types::{AcResult, AcSeries, OpResult, Series, Waves};
use serde_json::{json, Value};

use crate::hub::RpcError;

fn err(msg: impl Into<String>) -> RpcError {
    RpcError::new(-32010, msg)
}

/// The measurement definitions of a call (`measurements`), else the ones saved in the document.
pub fn defs_of(args: &Value, doc: &Value) -> Result<Vec<MeasureDef>, RpcError> {
    let v = args.get("measurements").filter(|v| !v.is_null()).or_else(|| doc.get("measurements")).cloned().unwrap_or(json!([]));
    serde_json::from_value::<Vec<MeasureDef>>(v).map_err(|e| err(format!("The measurements are not valid definitions: {e}. Each needs name and kind (see docs/AGENT_API.md, Measurements).")))
}

/// Engine data rebuilt from a stored `simulate` result.
pub enum Owned {
    Waves(Waves),
    Ac(AcResult),
    Op(OpResult),
}

impl Owned {
    pub fn data(&self) -> Data<'_> {
        match self {
            Owned::Waves(w) => Data::Waves(w),
            Owned::Ac(a) => Data::Ac(a),
            Owned::Op(o) => Data::Op(o),
        }
    }
}

/// The numbers of a stored column: a plain array (null = NaN), or a `{"$col": k}` marker whose column is moved out
/// of `cols` (and given back by [`give_back`]) so a run of gigabytes is not copied for a measurement.
fn nums(v: Option<&Value>, cols: &mut [Vec<f64>]) -> Vec<f64> {
    if let Some(k) = v.and_then(bs_cols::marker_of) {
        return cols.get_mut(k).map(std::mem::take).unwrap_or_default();
    }
    v.and_then(|x| x.as_array()).map(|a| a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default()
}

/// Puts a moved column back where [`nums`] took it from.
fn put_back(v: Option<&Value>, col: Vec<f64>, cols: &mut [Vec<f64>]) {
    if let Some(slot) = v.and_then(bs_cols::marker_of).and_then(|k| cols.get_mut(k)) {
        *slot = col;
    }
}

/// Engine data from a stored `simulate` result (`last`, whose column markers stand for `cols`, see mcp::Last).
/// Columns are moved out of `cols`: hand the data to [`give_back`] when done.
pub fn owned_from(last: &Value, cols: &mut [Vec<f64>]) -> Result<Owned, RpcError> {
    if let Some(f) = last.get("f") {
        let series = last["series"].as_array().cloned().unwrap_or_default();
        return Ok(Owned::Ac(AcResult {
            f: nums(Some(f), cols),
            series: series.iter().map(|s| AcSeries { name: s["name"].as_str().unwrap_or("").into(), mag_db: nums(s.get("mag_db"), cols), phase_deg: nums(s.get("phase_deg"), cols) }).collect(),
            diags: vec![],
        }));
    }
    if last.get("node_v").is_some() {
        return serde_json::from_value::<OpResult>(last.clone()).map(Owned::Op).map_err(|e| err(format!("The last operating point cannot be read back: {e}.")));
    }
    let series = last["series"].as_array().map(|a| a.as_slice()).unwrap_or_default();
    Ok(Owned::Waves(Waves {
        t: nums(last.get("t"), cols),
        series: series.iter().map(|s| Series { name: s["name"].as_str().unwrap_or("").into(), unit: s["unit"].as_str().unwrap_or("").into(), values: nums(s.get("values"), cols) }).collect(),
        x_name: last["x_name"].as_str().unwrap_or("time").into(),
        diags: vec![],
    }))
}

/// Returns the columns [`owned_from`] moved out of `cols`.
pub fn give_back(o: Owned, last: &Value, cols: &mut [Vec<f64>]) {
    let series = last["series"].as_array().map(|a| a.as_slice()).unwrap_or_default();
    match o {
        Owned::Waves(w) => {
            put_back(last.get("t"), w.t, cols);
            for (s, v) in series.iter().zip(w.series) {
                put_back(s.get("values"), v.values, cols);
            }
        }
        Owned::Ac(a) => {
            put_back(last.get("f"), a.f, cols);
            for (s, v) in series.iter().zip(a.series) {
                put_back(s.get("mag_db"), v.mag_db, cols);
                put_back(s.get("phase_deg"), v.phase_deg, cols);
            }
        }
        Owned::Op(_) => {}
    }
}

/// `{results: [{name, kind, value, unit, pass, ...}], allPass, diags}` on a stored result (`cols`: its columns, see
/// mcp::Last; given back afterwards, also when a measurement panics). `diags` are the measurements' Fourier guards
/// (`W_FOUR_WINDOW`, `W_FOUR_STEP`), each with its message, fix and one-click `apply`.
pub fn evaluate(defs: &[MeasureDef], last: &Value, cols: &mut [Vec<f64>]) -> Result<Value, RpcError> {
    let o = owned_from(last, cols)?;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure::eval_all_with_diags(defs, &o.data())));
    give_back(o, last, cols);
    let (results, diags) = r.unwrap_or_else(|p| std::panic::resume_unwind(p));
    // a value that could not be measured is no pass, with limits or without
    let all_pass = results.iter().all(|m| m.pass != Some(false) && m.value.is_some());
    Ok(json!({"results": results, "allPass": all_pass, "diags": diags}))
}

fn num(a: &Value, keys: &[&str]) -> Result<Option<f64>, RpcError> {
    crate::sim::num_strict(a, keys, "tolerance").map_err(|d| err(format!("{} {}", d[0].message, d[0].fix)))
}

fn load(doc: &Value, path: Option<&Path>) -> Result<bs_engine::Circuit, RpcError> {
    let text = doc.to_string();
    let mut f = bs_engine::circuit::parse_file(&text).map_err(|d| err(first(&d)))?;
    if let Some(base) = path.and_then(|p| p.parent()) {
        let d = bs_engine::hier::resolve_sheet_files(&mut f, base, 0);
        if bs_engine::diag::has_errors(&d) {
            return Err(err(first(&d)));
        }
    }
    bs_engine::from_file(f).map_err(|d| err(first(&d)))
}

fn first(d: &[bs_engine::Diag]) -> String {
    d.iter().find(|x| x.severity == bs_engine::Severity::Error).or(d.first()).map(|x| format!("{} {}", x.message, x.fix).trim().to_string()).unwrap_or_else(|| "The circuit does not load.".into())
}

/// The `tolerance` tool on a document.
pub fn tolerance(doc: &Value, path: Option<&Path>, a: &Value, accurate: bool) -> Result<Value, RpcError> {
    let c = load(doc, path)?;
    let defs = defs_of(a, doc)?;
    let analysis = a.get("analysis").and_then(|v| v.as_str()).unwrap_or("tran").to_ascii_lowercase();
    let sim = c.file.sim.simulate.clone().unwrap_or_default();
    // The thd/thdn measurements' transient. An absent stop or step is sized from the definitions (`four_plan`'s rule:
    // the settling time plus the window plus three run-up periods, four points per grid interval); a stop that is
    // present but too short is refused here, before any run is spent on a window the Fourier core cannot read; a step
    // that is present but coarser than the guard's bound is a warning on the answer (the values exist, biased).
    let need = match analysis.as_str() {
        "tran" | "transient" => measure::fourier_need(&defs).map_err(|d| err(first(&d)))?,
        _ => None,
    };
    let base = match analysis.as_str() {
        "op" => Base::Op,
        "tran" | "transient" => {
            let stop = num(a, &["stop", "tstop"])?.or(sim.stop).or(need.map(|n| n.stop)).ok_or_else(|| err("The transient needs `stop` (for example 10m) or sim.simulate.stop in the circuit."))?;
            if let Some(n) = need {
                if stop + 1e-12 * n.min_stop < n.min_stop {
                    return Err(err(format!(
                        "The THD measurement's Fourier window needs a transient that runs to at least {} s. The stop time is {} s. Run the transient to at least {} s, or leave the stop out and it is sized from the measurements.",
                        n.min_stop, stop, n.min_stop
                    )));
                }
            }
            let max_step = num(a, &["maxStep", "max_step"])?.or(sim.max_step).unwrap_or_else(|| match need {
                Some(n) => n.max_step,
                None => bs_engine::autostep::default_max_step(&c, stop),
            });
            if !(stop > 0.0 && stop.is_finite() && max_step > 0.0 && max_step.is_finite()) {
                return Err(err("Transient stop and max step must be positive and finite."));
            }
            Base::Tran { stop, max_step }
        }
        "ac" => {
            let source = a
                .get("source")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| c.parts.iter().find(|p| ["vsin", "vdc", "vpulse", "isin", "idc"].contains(&p.kind.as_str())).map(|p| p.id.clone()))
                .ok_or_else(|| err("AC needs `source`, the input source id."))?;
            let f_start = num(a, &["fStart"])?.unwrap_or(1.0);
            let f_stop = num(a, &["fStop"])?.unwrap_or(1e6);
            let ppd = num(a, &["ptsPerDec", "ppd"])?.unwrap_or(20.0);
            if !(f_start > 0.0 && f_stop > f_start && f_stop.is_finite() && ppd >= 1.0) {
                return Err(err("AC needs 0 < fStart < fStop and ptsPerDec of at least 1."));
            }
            Base::Ac { source, f_start, f_stop, ppd: ppd.min(1e6) as u32 }
        }
        "dc" => {
            let source = a
                .get("source")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| c.parts.iter().find(|p| ["vdc", "idc"].contains(&p.kind.as_str())).map(|p| p.id.clone()))
                .ok_or_else(|| err("DC needs `source`, the swept source id."))?;
            let start = num(a, &["start"])?.ok_or_else(|| err("DC needs `start`."))?;
            let stop = num(a, &["stop"])?.ok_or_else(|| err("DC needs `stop`."))?;
            let step = num(a, &["step"])?.unwrap_or((stop - start) / 100.0);
            if step == 0.0 || !step.is_finite() || (stop - start) / step < 0.0 {
                return Err(err("The DC step must move from start to stop."));
            }
            Base::Dc { source, start, stop, step }
        }
        o => return Err(err(format!("Unknown analysis `{o}`. Use op, tran, ac or dc."))),
    };
    let mode = match a.get("mode").and_then(|v| v.as_str()).unwrap_or("mc").to_ascii_lowercase().as_str() {
        "mc" | "montecarlo" | "monte_carlo" => Mode::Mc,
        "worst" | "worstcase" | "worst_case" => Mode::Worst,
        o => return Err(err(format!("Unknown mode `{o}`. Use mc or worst."))),
    };
    let runs = num(a, &["runs", "n"])?.unwrap_or(200.0);
    if !(1.0..=tolerance::MAX_RUNS as f64).contains(&runs) {
        return Err(err(format!("`runs` must be between 1 and {}.", tolerance::MAX_RUNS)));
    }
    let seed = num(a, &["seed"])?.unwrap_or(1.0).max(0.0) as u64;
    // an empty `metric` is "the default" (the window's setup tab stores it that way), not a measurement called ``
    let metric = match a.get("metric").and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) => defs.iter().position(|d| d.name.eq_ignore_ascii_case(m)).ok_or_else(|| err(format!("There is no measurement named `{m}` to order the corners by.")))?,
        None => 0,
    };
    if tolerance::tol_parts(&c).is_empty() {
        return Err(err("No part has a tolerance. Resistors (1 %), capacitors (10 %) and inductors (20 %) have one by default. Other parts need `tol` (percent) set, for example set_param V1 tol 2."));
    }
    // a present step coarser than the thd/thdn guard's bound: the runs go ahead, the answer says the values are biased
    let mut fourier_diags: Vec<bs_engine::Diag> = Vec::new();
    if let (Some(n), Base::Tran { max_step, .. }) = (need, &base) {
        if *max_step > n.step_bound * (1.0 + 1e-9) {
            fourier_diags.push(
                bs_engine::Diag::warning(
                    bs_engine::diag::codes::W_FOUR_STEP,
                    format!(
                        "The transient is too coarse for the THD measurement. Max step is {} s, the window needs {} s or less.",
                        max_step, n.step_bound
                    ),
                    format!("Set the transient maximum step to {} s or less.", n.step_bound),
                )
                .with_apply(json!({ "maxStep": n.step_bound })),
            );
        }
    }
    let spec = Spec { base, mode, n: runs as usize, seed, metric, keep: false };
    let rep = tolerance::run(&c, &spec, &defs).map_err(|d| err(first(&d)))?;
    let mut out = tolerance::report_json(&rep);
    // the wrapper adds `mode` ("app" or "headless"): the tolerance mode is `tolMode`
    out["tolMode"] = out["mode"].take();
    out.as_object_mut().map(|o| o.remove("mode"));
    out["analysis"] = json!(analysis);
    out["seed"] = json!(seed);
    out["maxParallelRuns"] = json!(tolerance::MAX_JOBS);
    if !fourier_diags.is_empty() {
        out["diags"] = json!(fourier_diags);
    }
    if defs.is_empty() {
        out["note"] = json!("No measurements: pass `measurements` or save some with `measure` (save: true) to get statistics and yield.");
    }
    if accurate {
        out["note"] = json!("The circuit has vendor models. The built-in engine ran it with the fitted models of those parts, as a parameter step does.");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::mcp::Headless;
    use serde_json::{json, Value};

    fn divider() -> Value {
        json!({"bsc":1,"name":"div","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
            {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]})
    }

    fn rc_pulse() -> Value {
        json!({"bsc":1,"name":"rc","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,10]],"p":{"vlo":0,"vhi":1,"delay":0,"width":1,"period":2}},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
            {"id":"C1","type":"cap","pins":[[10,0],[10,10]],"p":{"c":1e-6}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]})
    }

    fn open(doc: Value) -> Headless {
        let mut h = Headless::default();
        h.call("open_circuit", &json!({"json": doc})).unwrap();
        h
    }

    /// A 1 kHz ±1 V square (20 ns edges) into 1 k with a 5 % resistor: the H3 measurement/Monte Carlo circuit.
    fn square_1k() -> Value {
        json!({"bsc":1,"name":"square","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,10]],"p":{"v1":-1,"v2":1,"delay":0,"rise":20e-9,"fall":20e-9,"width":0.5e-3,"period":1e-3}},
            {"id":"R1","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000,"tol":5}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[0,0,10,0],[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]})
    }

    /// The same square through a 1 k / 100 nF low-pass with 5 % / 10 % parts: the harmonic attenuation depends on R·C,
    /// so the tolerance moves the THD (a resistive divider would not: THD is scale-invariant).
    fn square_rc() -> Value {
        json!({"bsc":1,"name":"square-rc","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,10]],"p":{"v1":-1,"v2":1,"delay":0,"rise":20e-9,"fall":20e-9,"width":0.5e-3,"period":1e-3}},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000,"tol":5}},
            {"id":"C1","type":"cap","pins":[[10,0],[10,10]],"p":{"c":100e-9,"tol":10}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]})
    }

    fn thd_def(max: Option<f64>) -> Value {
        let mut d = json!({"name": "THD", "kind": "thd", "signal": "V(OUT)", "f0": 1000, "harmonics": 9});
        if let Some(m) = max {
            d["max"] = json!(m);
        }
        json!([d])
    }

    fn vout() -> Value {
        json!([{"name": "Vout", "kind": "final", "signal": "V(OUT)"}])
    }

    #[test]
    fn divider_monte_carlo_and_worst_case_match_the_analytic_values() {
        let mut h = open(divider());
        let w = h.call("tolerance", &json!({"analysis": "op", "mode": "worst", "measurements": vout()})).unwrap();
        let m = &w["measurements"][0];
        assert!((m["max"].as_f64().unwrap() - 10.0 * 1010.0 / 2000.0).abs() < 1e-9, "{m}");
        assert!((m["min"].as_f64().unwrap() - 10.0 * 990.0 / 2000.0).abs() < 1e-9, "{m}");
        assert_eq!(w["tolMode"], "worst");
        let a = h.call("tolerance", &json!({"analysis": "op", "runs": 200, "seed": 1, "measurements": vout()})).unwrap();
        // sigma of one draw (3-sigma cut) is 0.3289 of the tolerance: Vout sigma = 2.5 * 0.01 * 0.3289 * sqrt 2
        let want = 2.5 * 0.01 * 0.3289 * 2f64.sqrt();
        let got = a["measurements"][0]["sigma"].as_f64().unwrap();
        assert!((got / want - 1.0).abs() < 0.1, "sigma {got} vs {want}");
        assert_eq!(a["runs"], 200);
        let b = h.call("tolerance", &json!({"analysis": "op", "runs": 200, "seed": 1, "measurements": vout()})).unwrap();
        assert_eq!(a, b, "the same seed gives the same answer");
        let c = h.call("tolerance", &json!({"analysis": "op", "runs": 200, "seed": 2, "measurements": vout()})).unwrap();
        assert_ne!(a, c);
    }

    #[test]
    fn an_empty_metric_is_the_default_one() {
        let mut h = open(divider());
        let plain = h.call("tolerance", &json!({"analysis": "op", "mode": "worst", "measurements": vout()})).unwrap();
        for m in ["", "  "] {
            let r = h.call("tolerance", &json!({"analysis": "op", "mode": "worst", "metric": m, "measurements": vout()})).unwrap();
            assert_eq!(r, plain, "metric {m:?}");
        }
        let e = h.call("tolerance", &json!({"analysis": "op", "mode": "worst", "metric": "nope", "measurements": vout()})).unwrap_err();
        assert!(e.message.contains("no measurement named `nope`"), "{}", e.message);
    }

    #[test]
    fn a_circuit_without_toleranced_parts_is_refused_and_saved_measurements_are_used() {
        let mut d = divider();
        for p in d["parts"].as_array_mut().unwrap() {
            if p["type"] == "res" {
                p["p"]["tol"] = json!(0);
            }
        }
        let mut h = open(d);
        let e = h.call("tolerance", &json!({"analysis": "op"})).unwrap_err();
        assert!(e.message.contains("No part has a tolerance"), "{}", e.message);
        let mut h = open(divider());
        h.call("simulate", &json!({"analysis": "op"})).unwrap();
        let r = h.call("measure", &json!({"measurements": [{"name": "Vout", "kind": "final", "signal": "V(OUT)", "min": 4.9, "max": 5.1}], "save": true})).unwrap();
        assert_eq!(r["allPass"], true);
        // saved: the tolerance tool and get_measurements pick it up without arguments
        let t = h.call("tolerance", &json!({"analysis": "op", "runs": 20})).unwrap();
        assert_eq!(t["measurements"][0]["name"], "Vout");
        assert_eq!(t["yieldPct"], 100.0);
        let g = h.call("get_measurements", &json!({})).unwrap();
        assert_eq!(g["named"][0]["pass"], true);
        assert_eq!(g["allPass"], true);
    }

    #[test]
    fn measure_gives_the_rise_time_of_an_rc_step_and_pass_fail() {
        let mut h = open(rc_pulse());
        h.call("simulate", &json!({"analysis": "tran", "stop": "8m", "maxStep": "5u"})).unwrap();
        let tau_ln9 = 1e-3 * 9f64.ln();
        let defs = json!([
            {"name": "rise", "kind": "rise", "signal": "V(OUT)", "to": 0.008, "min": 2.0e-3, "max": 2.4e-3},
            {"name": "slow", "kind": "rise", "signal": "V(OUT)", "to": 0.008, "max": 1e-3},
            {"name": "over", "kind": "overshoot", "signal": "V(OUT)", "to": 0.008}
        ]);
        let r = h.call("measure", &json!({"measurements": defs})).unwrap();
        let v = r["results"][0]["value"].as_f64().unwrap();
        assert!((v / tau_ln9 - 1.0).abs() < 0.02, "{v} vs {tau_ln9}");
        assert_eq!(r["results"][0]["pass"], true);
        assert_eq!(r["results"][1]["pass"], false);
        assert_eq!(r["allPass"], false);
        assert!(r["results"][2]["value"].as_f64().unwrap() < 0.5, "no overshoot in a first order circuit");
        // no signal: the value is null with a note, and a limit fails
        let bad = h.call("measure", &json!({"measurements": [{"name": "x", "kind": "max", "signal": "V(NOPE)", "max": 1}]})).unwrap();
        assert!(bad["results"][0]["value"].is_null() && bad["results"][0]["note"].is_string());
        assert_eq!(bad["results"][0]["pass"], false);
    }

    /// Tolerance and the failure estimate run on the built-in engine: a vendor part with no live model stops them, by name.
    #[test]
    fn a_vendor_part_without_a_live_model_stops_the_run() {
        let mut h = open(json!({"bsc":1,"name":"t","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}}, {"id":"G1","type":"gnd","pins":[[0,4]]}, {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
            {"id":"X1","type":"subckt","pins":[[4,0],[0,4]],"p":{"pinout":"A:l B:r","pinmap":[0,1],"model":"MY","modelText":".subckt MY 1 2\nR1 1 2 1k\n.ends\n"}}],
            "wires":[],"labels":[{"name":"OUT","at":[4,0]}]}));
        let m = json!([{"name": "out", "kind": "final", "signal": "V(OUT)"}]);
        for mode in ["mc", "worst"] {
            let e = h.call("tolerance", &json!({"analysis": "op", "mode": mode, "runs": 4, "measurements": m})).unwrap_err();
            assert_eq!(e.message, "Tolerance cannot run X1 (MY): no live model. Assign a model that runs live, or take the part out.");
        }
        let e = h.call("fmea", &json!({"analysis": "op", "measurements": [{"name": "out", "kind": "value", "signal": "V(OUT)", "min": 2, "max": 3}]})).unwrap_err();
        assert!(e.message.contains("The failure estimate cannot run X1 (MY): no live model."), "{}", e.message);
    }

    #[test]
    fn tolerance_of_an_ac_corner_and_a_transient_work() {
        let mut d = rc_pulse();
        d["parts"][0] = json!({"id":"V1","type":"vsin","pins":[[0,0],[0,10]],"p":{"amp":1,"freq":1000}});
        let mut h = open(d);
        let r = h.call("tolerance", &json!({"analysis": "ac", "source": "V1", "fStart": 10, "fStop": "1meg", "ptsPerDec": 50, "runs": 30,
            "measurements": [{"name": "fc", "kind": "bw3db", "signal": "V(OUT)"}]})).unwrap();
        let nom = r["measurements"][0]["nominal"].as_f64().unwrap();
        assert!((nom / 159.15 - 1.0).abs() < 0.02, "{nom}");
        assert!(r["measurements"][0]["sigma"].as_f64().unwrap() > 0.0);
        let t = h.call("tolerance", &json!({"analysis": "tran", "stop": "2m", "maxStep": "20u", "runs": 10,
            "measurements": [{"name": "v", "kind": "final", "signal": "V(OUT)"}]})).unwrap();
        assert_eq!(t["failedRuns"], 0);
    }

    /// H3: the Monte Carlo of a thd measurement sizes its transient from the definition when no stop/step is given
    /// (four_plan's 4 ms and 1.25 µs at 1 kHz), reports the values in percent with a yield, refuses a stop that is
    /// present but too short before any run, and refuses an absent f0.
    #[test]
    fn a_thd_monte_carlo_sizes_the_transient_and_refuses_a_short_stop() {
        let mut h = open(square_rc());
        let r = h.call("tolerance", &json!({"analysis": "tran", "runs": 10, "seed": 1, "measurements": thd_def(Some(100.0))})).unwrap();
        let m = &r["measurements"][0];
        assert_eq!(m["name"], "THD");
        assert_eq!(m["unit"], "%");
        assert_eq!(m["count"], 10);
        let nom = m["nominal"].as_f64().unwrap_or_else(|| panic!("{m}"));
        assert!((5.0..80.0).contains(&nom), "the RC-filtered square's THD is a few tens of percent: {nom}");
        assert!(m["sigma"].as_f64().unwrap_or(0.0) > 0.0, "R and C move the harmonic attenuation: {m}");
        assert_eq!(r["yieldPct"], 100.0);
        assert!(r.get("diags").is_none(), "1.25 µs is inside the guard's bound: {r}");
        // a present-but-too-short stop: one error naming the 1 ms the window needs, not ten null measurements
        let e = h.call("tolerance", &json!({"analysis": "tran", "stop": "0.5m", "runs": 10, "measurements": thd_def(Some(100.0))})).unwrap_err();
        assert!(e.message.contains("at least 0.001 s") && e.message.contains("The stop time is"), "{}", e.message);
        // an absent f0: refused with the field it needs
        let e = h.call("tolerance", &json!({"analysis": "tran", "runs": 10, "measurements": [{"name": "THD", "kind": "thd", "signal": "V(OUT)"}]})).unwrap_err();
        assert!(e.message.contains("fundamental frequency f0"), "{}", e.message);
    }

    /// H3: `measure` answers the Fourier guards next to `results`/`allPass`: the window one carries `apply.stop`, the
    /// sampling one `apply.maxStep`, and the row's note has the text a table shows.
    #[test]
    fn measure_reports_the_fourier_guards() {
        let mut h = open(square_1k());
        h.call("simulate", &json!({"analysis": "tran", "stop": "0.8m", "maxStep": "1u"})).unwrap();
        let r = h.call("measure", &json!({"measurements": thd_def(None)})).unwrap();
        let note = r["results"][0]["note"].as_str().unwrap_or("");
        assert!(note.contains("must reach 0.001 s") && note.contains("raise the stop time"), "{note}");
        let ds = r["diags"].as_array().unwrap_or_else(|| panic!("{r}"));
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(ds[0]["code"], "W_FOUR_WINDOW");
        assert_eq!(ds[0]["severity"], "Warning");
        assert_eq!(ds[0]["apply"]["stop"].as_f64(), Some(0.001));
        // a run sampled every 20 µs (50 per period) is coarser than the 5.56 µs the default harmonics 9 need
        let mut h = open(square_1k());
        h.call("simulate", &json!({"analysis": "tran", "stop": "4m", "maxStep": "20u"})).unwrap();
        let r = h.call("measure", &json!({"measurements": thd_def(None)})).unwrap();
        assert!(r["results"][0]["value"].as_f64().is_some(), "{r}");
        let ds = r["diags"].as_array().cloned().unwrap_or_default();
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(ds[0]["code"], "W_FOUR_STEP");
        assert!((ds[0]["apply"]["maxStep"].as_f64().unwrap() - 1.0 / 180_000.0).abs() < 1e-12);
    }
}
