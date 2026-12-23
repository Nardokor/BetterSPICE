//! Voltage detectors with a separate sense pin and a delay capacitor pin, built from datasheet values: a `multi` of two
//! `comparator` blocks and the parts of the block diagram around them.
//!
//! The first comparator reads the sense pin against the detect voltage. Its output charges the delay pin through the
//! delay resistance, or a switch discharges the pin. The second one reads the delay pin against half the supply and drives
//! the output. As for the regulators every figure is measured on the finished record in the live engine ([`bench`]).

use super::ldo::{bench_circuit, El, Point};
use super::*;

const LIM_SUPPLY: f64 = 0.25;
const LIM_OUT: f64 = 0.15;
const LIM_RES: f64 = 0.10;
/// Leakage of the output transistor that is off.
const LIM_LEAK: f64 = 0.10;
const LIM_VTCD: f64 = 0.05;
const LIM_TIME: f64 = 0.20;

/// The output currents of the tables, low side: one per volt of supply from 1 V to 6 V.
const IOL: [&str; 6] = ["iol1", "iol2", "iol3", "iol4", "iol5", "iol6"];

#[derive(Clone, Debug)]
struct Want {
    vth: f64,
    hys: f64,
    /// the datasheet gives only a maximum hysteresis
    hys_max: Option<f64>,
    /// supply current: detecting, released at 1 V, released at 6 V
    iq: [f64; 3],
    iol: Vec<f64>,
    /// high-side current at 1 V and 6 V; `None` for an open-drain output
    ioh: Option<(f64, f64)>,
    r_sen: f64,
    /// leakage of the output transistor that is off, at 6 V
    leak: f64,
    r_dly: f64,
    /// current the delay pin sinks at 0.5 V, supply 1 V
    i_cd: f64,
    /// delay pin threshold at 1 V and 6 V
    vtcd: (f64, f64),
    tdf0: f64,
    tdr0: f64,
    /// (capacitor, release delay)
    tdr: (f64, f64),
}

type Checks = Vec<(&'static str, f64, f64)>;

/// [out, ground, supply, sense, delay] of the pins; `None` for another pin set.
fn roles(up: &[String]) -> Option<[usize; 5]> {
    let one = |names: &[&str]| find_named(up, names);
    let r = [one(&["VOUT", "OUT"])?, one(&["VSS", "GND"])?, one(&["VIN", "VDD"])?, one(&["VSEN", "SENSE"])?, one(&["CD", "CT"])?];
    (up.len() == 5).then_some(r)
}

/// Every figure of `w` measured on the record. A bench the engine cannot solve counts as ten limits.
fn bench(equiv: &Value, r: &[usize; 5], w: &Want) -> Checks {
    let mut nets = vec![String::new(); 5];
    for (k, n) in r.iter().zip(["out", "0", "in", "sen", "cd"]) {
        nets[*k] = n.into();
    }
    let dc = |id: &'static str, v: f64, net: &'static str| -> El { (id, "vdc", json!({ "v": v }), vec![net, "0"]) };
    let op = |els: &[El]| -> Option<Point> { bs_engine::analysis::op(&bench_circuit(equiv, &nets, els)?).ok().map(Point) };
    // an open-drain output has the 100 kohm pull-up of the datasheet's test circuits
    let pull = |els: &mut Vec<El>| {
        if w.ioh.is_none() {
            els.push(("RP", "res", json!({ "r": 1e5 }), vec!["in", "out"]));
        }
    };
    let mut c = Checks::new();
    let mut put = |name: &'static str, got: Option<f64>, lim: f64| c.push((name, got.map_or(10.0 * lim, f64::abs), lim));
    for (vin, k, want) in [(1.0, 0.9, w.iq[0]), (6.0, 0.9, w.iq[0]), (1.0, 1.1, w.iq[1]), (6.0, 1.1, w.iq[2])] {
        let els = [dc("VIN", vin, "in"), dc("VS", k * w.vth, "sen")];
        put("supply current", op(&els).and_then(|p| p.i("VIN")).map(|x| rel(x, want)), LIM_SUPPLY);
    }
    for (k, &i) in w.iol.iter().enumerate() {
        let els = [dc("VIN", k as f64 + 1.0, "in"), dc("VS", 0.0, "sen"), dc("VO", 0.5, "out")];
        put("output low current", op(&els).and_then(|p| p.i("VO")).map(|x| rel(x, i)), LIM_OUT);
    }
    if let Some((a, b)) = w.ioh {
        for (vin, i) in [(1.0, a), (6.0, b)] {
            let els = [dc("VIN", vin, "in"), dc("VS", 6.0, "sen"), dc("VO", vin - 0.5, "out")];
            put("output high current", op(&els).and_then(|p| p.i("VO")).map(|x| rel(-x, i)), LIM_OUT);
        }
    }
    // the transistor that is off, with 6 V across it
    let (vs, vo) = if w.ioh.is_some() { (0.0, 0.0) } else { (6.0, 6.0) };
    put("output leakage", op(&[dc("VIN", 6.0, "in"), dc("VS", vs, "sen"), dc("VO", vo, "out")]).and_then(|p| p.i("VO")).map(|x| rel(x.abs(), w.leak)), LIM_LEAK);
    put("sense resistance", op(&[dc("VIN", 0.0, "in"), dc("VS", 5.0, "sen")]).and_then(|p| p.i("VS")).map(|x| rel(5.0 / x, w.r_sen)), LIM_RES);
    let delay = |vin: f64, vs: f64, vcd: f64| vec![dc("VIN", vin, "in"), dc("VS", vs, "sen"), dc("VC", vcd, "cd")];
    put("delay resistance", op(&delay(5.0, 6.0, 0.0)).and_then(|p| p.i("VC")).map(|x| rel(-5.0 / x, w.r_dly)), LIM_RES);
    put("delay pin sink current", op(&delay(1.0, 0.0, 0.5)).and_then(|p| p.i("VC")).map(|x| rel(x, w.i_cd)), LIM_RES);
    for (vin, v) in [(1.0, w.vtcd.0), (6.0, w.vtcd.1)] {
        let high = |k: f64| {
            let mut els = delay(vin, 6.0, k * v);
            pull(&mut els);
            op(&els).and_then(|p| p.v("out")).map(|x| x > 0.5 * vin)
        };
        let ok = high(0.97) == Some(false) && high(1.03) == Some(true);
        put("delay pin threshold", Some(if ok { 0.03 } else { 1.0 }), LIM_VTCD);
    }
    let run = |vin: f64, sense: Value, cd: Option<f64>, stop: f64| -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
        let mut els = vec![dc("VIN", vin, "in"), ("VS", "vpulse", sense, vec!["sen", "0"])];
        if let Some(q) = cd {
            els.push(("CD", "cap", json!({ "c": q }), vec!["cd", "0"]));
        }
        pull(&mut els);
        let x = bs_engine::analysis::tran(&bench_circuit(equiv, &nets, &els)?, stop, stop / 2000.0).ok()?;
        let get = |n: &str| x.series.iter().find(|s| s.name.eq_ignore_ascii_case(n)).map(|s| s.values.clone());
        Some((x.t.clone(), get("V(sen)")?, get("V(out)")?))
    };
    // the sense voltage goes up and down once, slowly against the delays: where the output follows
    let t = 0.5;
    let tri = json!({ "v1": 0.85 * w.vth, "v2": 1.15 * w.vth, "delay": 0.0, "rise": t, "fall": t, "width": 1e-3, "period": 10.0 });
    let got = run(3.0, tri, None, 2.0 * t).and_then(|(_, s, o)| {
        let up = o.iter().position(|v| *v > 1.5)?;
        let down = up + o[up..].iter().position(|v| *v < 1.5)?;
        Some((s[up], s[down]))
    });
    put("detect voltage", got.map(|(_, d)| rel(d, w.vth)), LIM_SVTH);
    match w.hys_max {
        Some(m) => put("hysteresis", got.map(|(u, d)| if u > d { at_most(u - d, m) } else { 1.0 }), LIM_BOUND),
        None => put("hysteresis", got.map(|(u, d)| rel(u - d, w.hys)), LIM_SHYS),
    }
    // the sense voltage steps between 0 and 6 V at 6 V: the output at 0.6 V and 5.4 V
    let step = |v1: f64, v2: f64, at: f64| json!({ "v1": v1, "v2": v2, "delay": at, "rise": 1e-8, "fall": 1e-8, "width": 1e3, "period": 1e4 });
    let cross = |v1: f64, v2: f64, lvl: f64, cd: Option<f64>, span: f64| {
        let at = 0.05 * span;
        run(6.0, step(v1, v2, at), cd, span).and_then(|(x, _, o)| {
            let k = o.iter().zip(&x).position(|(v, q)| *q > at && if v2 > v1 { *v >= lvl } else { *v <= lvl })?;
            Some(x[k] - at)
        })
    };
    put("detect delay", cross(6.0, 0.0, 0.6, None, 4.0 * w.tdf0).map(|x| rel(x, w.tdf0)), LIM_TIME);
    put("release delay", cross(0.0, 6.0, 5.4, None, 4.0 * w.tdr0).map(|x| rel(x, w.tdr0)), LIM_TIME);
    put("release delay with a capacitor", cross(0.0, 6.0, 5.4, Some(w.tdr.0), 2.0 * w.tdr.1).map(|x| rel(x, w.tdr.1)), LIM_TIME);
    c
}

/// The record of `w` on the pins `r` of a five-pin part.
fn record(r: &[usize; 5], w: &Want) -> Value {
    let [out, gnd, vin, sen, cd] = *r;
    // sense comparator output, its reference, the scaled delay voltage, the state of the output, the output transistors. The
    // transistors stand behind 10 mohm: the circuit check takes a current source on an open pin for a fault, and here the
    // leakage carries it
    let (ok, vr, x, q, tr) = (5, 6, 7, 8, 9);
    let cmp = |hyst: f64, rise: f64, fall: f64, pins: [usize; 5]| json!({ "type": "comparator", "p": { "hyst": hyst, "tpd": rise, "tpd_f": fall, "iq": 0 }, "pins": pins });
    let src = |kind: &str, expr: String, pins: Vec<usize>| json!({ "type": "bsrc", "p": { "out": kind, "expr": expr }, "pins": pins });
    let low: Vec<String> = w.iol.iter().enumerate().map(|(k, i)| format!("{},{i}", k + 1)).collect();
    // the share of the output transistor that is on, from the state at half its edge
    let on = "limit((v(3,1)/max(v(2,1),0.1)-0.5)*50+0.5,0,1)";
    // the off transistor's leakage as a resistance. The one from the supply is part of the detecting supply current
    let r_leak = 6.0 / w.leak;
    let own = if w.ioh.is_some() { format!("-v(0,1)/{r_leak}*(1-limit(v(2,1)/max(v(0,1),0.1),0,1))") } else { String::new() };
    let [qd, q1, q6] = w.iq;
    let mut units = vec![
        src("v", format!("{}", w.vth + 0.5 * w.hys), vec![vr, gnd]),
        cmp(w.hys, 1e-7, 1e-7, [sen, vr, ok, vin, gnd]),
        json!({ "type": "res", "p": { "r": w.r_dly }, "pins": [ok, cd] }),
        json!({ "type": "vswitch", "p": { "von": 0.6, "voff": 0.4, "ron": 0.5 / w.i_cd, "roff": 1e12 }, "pins": [cd, gnd, vin, ok] }),
        // delay voltage over supply, 0 at the middle of the thresholds 0.5 and 0.02; released it stays above the low one
        src("v", "max(v(3,1)/max(v(2,1),0.1),0.04*limit(v(4,1)/max(v(2,1),0.1),0,1))-0.26".into(), vec![x, gnd, vin, cd, ok]),
        cmp(0.48, 2.0 * w.tdr0, 2.0 * w.tdf0, [x, gnd, q, vin, gnd]),
        src("i", format!("v(0,1)*2*pwl(v(2,1),0,0,{})*(1-{on})", low.join(",")), vec![tr, gnd, vin, q]),
        src("i", format!("limit(v(0,1),0,1)*({qd}+({}+{}*(v(0,1)-1))*limit(v(2,1)/max(v(0,1),0.1),0,1){own})", q1 - qd, (q6 - q1) / 5.0), vec![vin, gnd, ok]),
        json!({ "type": "res", "p": { "r": w.r_sen }, "pins": [sen, gnd] }),
        json!({ "type": "res", "p": { "r": r_leak }, "pins": if w.ioh.is_some() { [vin, tr] } else { [tr, gnd] } }),
        json!({ "type": "res", "p": { "r": 0.01 }, "pins": [tr, out] }),
    ];
    if let Some((a, b)) = w.ioh {
        // pins: supply, output, ground, state
        let on = on.replace("v(3,1)", "v(3,2)").replace("v(2,1)", "v(0,2)");
        units.push(src("i", format!("v(0,1)*2*pwl(v(0,2),0,0,1,{a},6,{b})*{on}"), vec![vin, tr, gnd, q]));
    }
    json!({ "type": "multi", "nodes": 5, "p": {}, "units": units })
}

/// Voltage detector from datasheet values: `vth` (detect voltage), `hys` or `hys_max`, `open_drain`, the supply currents,
/// the output currents at 0.5 V, the sense and delay resistances, the delay pin and the delays.
pub(super) fn fit_detector(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let r = roles(&upins(pins))?;
    let od = f.v("open_drain")? > 0.5;
    let mut used: Vec<&'static str> = vec!["vth", "open_drain", "iq_det", "iq_rel", "iq_rel6", "r_sen", "i_leak", "r_dly", "i_cd", "vtcd1", "vtcd6", "tdf0", "tdr0", "cd_ref", "tdr_ref"];
    used.extend(IOL);
    let hys_max = f.v("hys").is_none();
    used.push(if hys_max { "hys_max" } else { "hys" });
    let w = Want {
        vth: f.v("vth")?,
        hys: f.v("hys").or_else(|| f.v("hys_max").map(|m| INSIDE * m))?,
        hys_max: if hys_max { f.v("hys_max") } else { None },
        iq: [f.v("iq_det")?, f.v("iq_rel")?, f.v("iq_rel6")?],
        iol: IOL.iter().map(|k| f.v(k)).collect::<Option<_>>()?,
        ioh: if od { None } else { Some((f.v("ioh1")?, f.v("ioh6")?)) },
        r_sen: f.v("r_sen")?,
        leak: f.v("i_leak")?,
        r_dly: f.v("r_dly")?,
        i_cd: f.v("i_cd")?,
        vtcd: (f.v("vtcd1")?, f.v("vtcd6")?),
        tdf0: f.v("tdf0")?,
        tdr0: f.v("tdr0")?,
        tdr: (f.v("cd_ref")?, f.v("tdr_ref")?),
    };
    if !od {
        used.extend(["ioh1", "ioh6"]);
    }
    let equiv = record(&r, &w);
    let checks = bench(&equiv, &r, &w);
    let kind = if od { "open-drain" } else { "push-pull" };
    let mut how = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    how.figure(format!("detect voltage {} V", n3(w.vth)));
    how.figure(format!("hysteresis {}{}", if hys_max { "at most " } else { "" }, mv(w.hys_max.unwrap_or(w.hys))));
    how.figure(format!("{kind} output"));
    how.figure(format!("release delay {} at 0.1 uF", dur(w.tdr.1)));
    how.not_modelled("detect delay with a capacitor");
    let detail = format!(
        "built from datasheet values ({}) for a voltage detector (comparator blocks): detect voltage {} V; hysteresis {} V{}; {kind} output; supply current {} detecting, {} released; sense resistance {} ohm; delay resistance {} ohm; the output is a resistance set by its current at 0.5 V; not modelled: detect delay with a capacitor",
        doc_text(f, &used),
        n3(w.vth),
        n3(w.hys_max.unwrap_or(w.hys)),
        if hys_max { " (the datasheet gives the maximum only)" } else { "" },
        amp(w.iq[0]),
        amp(w.iq[1]),
        n3(w.r_sen),
        n3(w.r_dly),
    );
    Some(make(job, "datasheet-supervisor", equiv, &checks, how, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(od: bool) -> Want {
        Want {
            vth: 2.5,
            hys: 0.125,
            hys_max: None,
            iq: [0.4e-6, 0.8e-6, 0.9e-6],
            iol: vec![0.7e-3, 1.6e-3, 2.0e-3, 2.3e-3, 2.4e-3, 2.5e-3],
            ioh: (!od).then_some((0.3e-3, 1.0e-3)),
            r_sen: 24e6,
            leak: 0.2e-6,
            r_dly: 2e6,
            i_cd: 200e-6,
            vtcd: (0.5, 3.0),
            tdf0: 30e-6,
            tdr0: 30e-6,
            tdr: (1e-7, 0.138),
        }
    }

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        let r = [0, 1, 2, 3, 4];
        for od in [false, true] {
            let w = want(od);
            let c = bench(&record(&r, &w), &r, &w);
            assert_eq!(c.len(), if od { 21 } else { 23 });
            assert!(c.iter().all(|x| x.1 <= 0.75 * x.2), "{c:?}");
        }
        let w = want(false);
        let bad: [(&str, fn(&mut Want)); 11] = [
            ("detect voltage", |w| w.vth = 2.6),
            ("hysteresis", |w| w.hys = 0.02),
            ("supply current", |w| w.iq[0] = 1e-6),
            ("output low current", |w| w.iol[2] = 1e-3),
            ("output high current", |w| w.ioh = Some((0.3e-3, 2e-3))),
            ("sense resistance", |w| w.r_sen = 1e7),
            ("output leakage", |w| w.leak = 1e-6),
            ("delay resistance", |w| w.r_dly = 1e6),
            ("delay pin sink current", |w| w.i_cd = 1e-4),
            ("detect delay", |w| w.tdf0 = 1e-4),
            ("release delay", |w| w.tdr0 = 1e-4),
        ];
        for (name, change) in bad {
            let mut x = want(false);
            change(&mut x);
            let c = bench(&record(&r, &x), &r, &w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{name}: {c:?}");
        }
    }

    /// The function table of the datasheet: a released output stays high when the delay pin is pulled to ground.
    #[test]
    fn a_grounded_delay_pin_does_not_reset_a_released_output() {
        let r = [0, 1, 2, 3, 4];
        let nets = ["out", "0", "in", "sen", "cd"].map(String::from);
        let els: Vec<El> = vec![
            ("VIN", "vdc", json!({ "v": 3.0 }), vec!["in", "0"]),
            ("VS", "vdc", json!({ "v": 4.0 }), vec!["sen", "0"]),
            ("VC", "vpulse", json!({ "v1": 3.0, "v2": 0.0, "delay": 1e-3, "rise": 1e-6, "fall": 1e-6, "width": 1.0, "period": 2.0 }), vec!["cd", "0"]),
        ];
        let x = bs_engine::analysis::tran(&bench_circuit(&record(&r, &want(false)), &nets, &els).unwrap(), 5e-3, 1e-5).unwrap();
        let o = &x.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)")).unwrap().values;
        assert!(o.iter().all(|v| *v > 2.9), "{:?}", o.iter().cloned().fold(f64::MAX, f64::min));
    }

    #[test]
    fn every_detector_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "detector") {
            for (id, p) in g["parts"].as_object().unwrap() {
                let mpn = p["mpn"].as_str().unwrap();
                let job = EquivJob { id: id.clone(), mpn: mpn.into(), kind: "other".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
                let pins: Vec<String> = p["pins"].as_str().unwrap().split(' ').map(String::from).collect();
                let o = fit_detector(&job, &pins, facts().get(id).unwrap()).unwrap_or_else(|| panic!("{mpn}: no record"));
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{mpn}: {}", o.equiv.as_ref().unwrap());
                if o.over_limit {
                    bad.push(format!("{mpn}: {}", o.detail));
                }
                assert!(o.how.chars().count() <= 240 && !o.how.contains('('), "{}", o.how);
            }
        }
        assert!(n >= 172, "{n} parts");
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }
}
