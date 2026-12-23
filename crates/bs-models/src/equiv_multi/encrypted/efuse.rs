//! eFuses with several supply pins, built from datasheet values: `loadsw` `efuse` in a `multi` that ties the pins of one
//! node together, draws the supply current and opens the switch above the overvoltage lockout.
//!
//! As for the regulators every figure is measured on the finished record in the live engine ([`bench`]).

use super::ldo::{bench_circuit, El, Point};
use super::*;

const LIM_RON: f64 = 0.10;
const LIM_VON: f64 = 0.02;
const LIM_SLEW: f64 = 0.50;
const LIM_OVP: f64 = 0.02;

#[derive(Clone, Debug)]
struct Roles {
    n: usize,
    vin: Vec<usize>,
    out: Vec<usize>,
    gnd: Vec<usize>,
    en: usize,
    ilim: usize,
    /// overvoltage lockout pin
    ovlo: Option<usize>,
}

/// The pins of the eFuse; `None` for another pin set. Pins of one node carry a number: `IN0`, `OUT_7`, `GND_1`.
fn roles(up: &[String]) -> Option<Roles> {
    let base = |n: &str| n.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('_').to_string();
    let all = |name: &str| -> Vec<usize> { up.iter().enumerate().filter(|(_, n)| base(n) == name).map(|(k, _)| k).collect() };
    let one = |names: &[&str]| up.iter().position(|n| names.contains(&n.as_str()));
    let r = Roles { n: up.len(), vin: all("IN"), out: all("OUT"), gnd: all("GND"), en: one(&["EN_UVLO", "EN_UVP", "EN"])?, ilim: one(&["ILIM"])?, ovlo: one(&["OVCSEL_OVLO", "OVLO"]) };
    (!r.vin.is_empty() && !r.out.is_empty() && !r.gnd.is_empty()).then_some(r)
}

#[derive(Clone, Debug)]
struct Want {
    /// the supply the datasheet measures at
    vin: f64,
    ron: f64,
    von: f64,
    /// turn-off threshold
    voff: Option<f64>,
    iq: Option<f64>,
    /// (R_ILIM, limit)
    ilim: Vec<(f64, f64)>,
    slew: Option<f64>,
    ovp: Option<f64>,
    /// threshold of the lockout pin
    vovlo: Option<f64>,
}

type Checks = Vec<(&'static str, f64, f64)>;

/// Every figure of `w` measured on the record. A bench the engine cannot solve counts as ten limits.
fn bench(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let mut nets: Vec<String> = (0..r.n).map(|k| format!("x{k}")).collect();
    for (ks, n) in [(&r.vin, "in"), (&r.out, "out"), (&r.gnd, "0")] {
        for &k in ks {
            nets[k] = n.into();
        }
    }
    nets[r.en] = "en".into();
    nets[r.ilim] = "ilim".into();
    if let Some(k) = r.ovlo {
        nets[k] = "ovl".into();
    }
    let (r_mid, i_mid) = w.ilim[w.ilim.len() / 2];
    let dc = |id: &'static str, v: f64, net: &'static str| -> El { (id, "vdc", json!({ "v": v }), vec![net, "0"]) };
    let stage = |vin: f64, ven: f64, rl: f64, x: El| -> Vec<El> { vec![dc("VIN", vin, "in"), dc("VEN", ven, "en"), ("RL", "res", json!({ "r": rl }), vec!["ilim", "0"]), dc("VOL", 0.0, "ovl"), x] };
    let op = |els: &[El]| -> Option<Point> { bs_engine::analysis::op(&bench_circuit(equiv, &nets, els)?).ok().map(Point) };
    let load = |i: f64| -> El { ("IL", "idc", json!({ "i": i }), vec!["0", "out"]) };
    let von = 1.5 * w.von;
    let mut c = Checks::new();
    let mut put = |name: &'static str, got: Option<f64>, lim: f64| c.push((name, got.map_or(10.0 * lim, f64::abs), lim));
    let i = 0.4 * i_mid;
    put("on-resistance", op(&stage(w.vin, von, r_mid, load(i))).and_then(|p| Some(rel((p.v("in")? - p.v("out")?) / i, w.ron))), LIM_RON);
    for &(rl, il) in &w.ilim {
        // the output held 1 V under the input
        put("current limit", op(&stage(w.vin, von, rl, dc("VO", w.vin - 1.0, "out"))).and_then(|p| p.i("VO")).map(|x| rel(-x, il)), LIM_ILIM);
    }
    if let Some(q) = w.iq {
        put("supply current", op(&stage(w.vin, von, r_mid, ("RO", "res", json!({ "r": 1e9 }), vec!["out", "0"]))).and_then(|p| p.i("VIN")).map(|x| rel(x, q)), LIM_IQ);
    }
    let on = |vin: f64, ven: f64| op(&stage(vin, ven, r_mid, ("RO", "res", json!({ "r": 1e4 }), vec!["out", "0"]))).and_then(|p| p.v("out")).map(|v| v > 0.5 * vin);
    let ok = on(w.vin, 1.01 * w.von) == Some(true) && on(w.vin, 0.99 * w.von) == Some(false);
    put("enable threshold", Some(if ok { 0.01 } else { 1.0 }), LIM_VON);
    let wave = |els: &[El], stop: f64| -> Option<bs_engine::Waves> { bs_engine::analysis::tran(&bench_circuit(equiv, &nets, els)?, stop, stop / 1000.0).ok() };
    let ramp = |v1: f64, v2: f64, delay: f64, rise: f64, hold: f64| -> El {
        ("VEN", "vpulse", json!({ "v1": v1, "v2": v2, "delay": delay, "rise": rise, "fall": rise, "width": hold, "period": 1e3 }), vec!["en", "0"])
    };
    let light: El = ("RO", "res", json!({ "r": 1e3 }), vec!["out", "0"]);
    if let Some(v) = w.voff {
        // the enable falls slowly from 1.5 to 0 thresholds: where the output leaves the input
        let t = 0.1;
        let mut els = stage(w.vin, von, r_mid, light.clone());
        els.retain(|e| e.0 != "VEN");
        els.push(ramp(von, 0.0, 0.0, t, 1.0));
        let got = wave(&els, t).and_then(|x| {
            let o = &x.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)"))?.values;
            let k = o.iter().rposition(|y| *y > 0.95 * w.vin)?;
            Some(von * (1.0 - x.t[k] / t))
        });
        put("turn-off threshold", got.map(|g| rel(g, v)), LIM_VON);
    }
    if let Some(s) = w.slew {
        let t = w.vin / s;
        let mut els = stage(w.vin, von, r_mid, light.clone());
        els.retain(|e| e.0 != "VEN");
        els.push(ramp(0.0, von, 0.1 * t, 1e-6, 1.0));
        let got = wave(&els, 2.5 * t).and_then(|x| {
            let o = &x.series.iter().find(|q| q.name.eq_ignore_ascii_case("V(out)"))?.values;
            let at = |k: f64| o.iter().position(|y| *y >= k * w.vin).map(|j| x.t[j]);
            Some(0.8 * w.vin / (at(0.9)? - at(0.1)?))
        });
        put("slew rate", got.map(|g| rel(g, s)), LIM_SLEW);
    }
    if let Some(v) = w.ovp {
        let ok = on(0.985 * v, von) == Some(true) && on(1.015 * v, von) == Some(false);
        put("overvoltage lockout", Some(if ok { 0.015 } else { 1.0 }), LIM_OVP);
    }
    if let Some(v) = w.vovlo {
        let at = |x: f64| {
            let mut els = stage(w.vin, von, r_mid, light.clone());
            els.retain(|e| e.0 != "VOL");
            els.push(dc("VOL", x, "ovl"));
            op(&els).and_then(|p| p.v("out")).map(|o| o > 0.5 * w.vin)
        };
        let ok = at(0.985 * v) == Some(true) && at(1.015 * v) == Some(false);
        put("lockout pin threshold", Some(if ok { 0.015 } else { 1.0 }), LIM_OVP);
    }
    c
}

/// eFuse from datasheet values: `vin_nom` (the supply of the tables), `ron`, `von`, `ven_fall`, `iq`, up to four rows of
/// `ilim` at `r_ilim`, `slew` (V/s), `ovp`. `breaker` 1: the part opens at the limit instead of holding it. The limit
/// constant is taken from the second row and checked on all of them.
pub(super) fn fit_efuse(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let r = roles(&up)?;
    let mut used: Vec<&'static str> = vec!["vin_nom", "ron", "von"];
    let rows: Vec<(f64, f64)> = [("ilim", "r_ilim"), ("ilim2", "r_ilim2"), ("ilim3", "r_ilim3"), ("ilim4", "r_ilim4")]
        .into_iter()
        .filter_map(|(a, b)| {
            let q = (f.v(b)?, f.v(a)?);
            used.extend([a, b]);
            Some(q)
        })
        .collect();
    let w = Want { vin: f.v("vin_nom")?, ron: f.v("ron")?, von: f.v("von")?, voff: f.v("ven_fall"), iq: f.v("iq"), ilim: rows, slew: f.v("slew"), ovp: f.v("ovp"), vovlo: r.ovlo.and(f.v("vovlo")) };
    let (rl, il) = *w.ilim.get(1).or(w.ilim.first())?;
    let mut p = Map::new();
    p.insert("ron".into(), json!(w.ron));
    p.insert("von".into(), json!(w.von));
    p.insert("k_ilim".into(), json!(il * rl));
    p.insert("qod".into(), json!(0));
    let mut user = vec![format!("on-resistance {}", ohm(w.ron)), format!("current limit {} at {} ohm", amp(il), n3(rl)), format!("enable threshold {} V", n3(w.von))];
    if let Some(v) = w.voff {
        used.push("ven_fall");
        p.insert("von_hys".into(), json!(w.von - v));
    }
    if let Some(s) = w.slew {
        used.push("slew");
        p.insert("t_rise".into(), json!(w.vin / s));
        user.push(format!("output slew {} V/ms", n3(s / 1e3)));
    }
    let (vin, out, gnd) = (r.vin[0], r.out[0], r.gnd[0]);
    let mut nodes = r.n;
    let mut units: Vec<Value> = Vec::new();
    let mut en = r.en;
    if let Some(v) = w.ovp {
        used.push("ovp");
        user.push(format!("overvoltage lockout {} V", n3(v)));
        en = nodes;
        nodes += 1;
        // the enable falls to zero within 2 mV above the lockout
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,3)*limit(({v}-v(4,3))*1000+1,0,1)") }, "pins": [en, gnd, r.en, gnd, vin] }));
        units.push(json!({ "type": "res", "p": { "r": 1e8 }, "pins": [r.en, gnd] }));
    }
    if let (Some(k), Some(v)) = (r.ovlo, w.vovlo) {
        used.push("vovlo");
        user.push(format!("overvoltage lockout from {} V at its pin", n3(v)));
        let e = nodes;
        nodes += 1;
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,3)*limit(({v}-v(4,3))*1000+1,0,1)") }, "pins": [e, gnd, en, gnd, k] }));
        units.push(json!({ "type": "res", "p": { "r": 1e8 }, "pins": [k, gnd] }));
        en = e;
    }
    units.insert(0, json!({ "type": "loadsw", "variant": "efuse", "p": Value::Object(p), "pins": [vin, out, en, r.ilim, gnd] }));
    if let Some(q) = w.iq {
        used.push("iq");
        user.push(format!("supply current {}", amp(q)));
        units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("{q}*limit(v(0,1),0,1)") }, "pins": [vin, gnd] }));
    }
    let mut tied: Vec<String> = Vec::new();
    for g in [&r.vin, &r.out, &r.gnd] {
        for &k in &g[1..] {
            units.push(json!({ "type": "res", "p": { "r": 1e-5 }, "pins": [g[0], k] }));
            tied.push(pins[k].trim().to_string());
        }
    }
    let equiv = json!({ "type": "multi", "nodes": nodes - r.n, "p": {}, "units": units });
    let checks = bench(&equiv, &r, &w);
    let mut how = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in &user {
        how.figure(t.clone());
    }
    how.assumed("current-limit timeout 1 ms");
    let mut open: Vec<&'static str> = Vec::new();
    if f.v("breaker").is_some_and(|b| b > 0.5) {
        used.push("breaker");
        open.push("circuit breaker response");
    }
    if f.missing.iter().any(|m| m == "ovp") {
        open.push("overvoltage lockout");
    }
    for n in &up {
        let what = match n.as_str() {
            "IMON" => "current monitor",
            "ITIMER" => "overcurrent timer",
            "NRETRY" | "RETRY_DLY" => "retry",
            "PG" => "power good",
            "FLT_N" => "fault flag",
            "LDSTRT" => "load handshake",
            "DVDT" => "slew setting",
            _ => continue,
        };
        if !open.contains(&what) {
            open.push(what);
        }
    }
    let limits: Vec<String> = w.ilim.iter().map(|(a, b)| format!("{} at {} ohm", amp(*b), n3(*a))).collect();
    let detail = format!(
        "built from datasheet values ({}) for an eFuse (loadsw efuse block): {}; current limits {}; {} tied to the first pin of the same node; not modelled: {}",
        doc_text(f, &used),
        user.join("; "),
        limits.join(", "),
        tied.join(", "),
        open.join(", ")
    );
    for what in open {
        how.not_modelled(what);
    }
    Some(make(job, "datasheet-loadsw", equiv, &checks, how, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_finds_a_wrong_figure_and_the_lockout_opens_the_switch() {
        let pins: Vec<String> = "DVDT EN_UVLO GND ILIM IN0 IN1 OUT0 OUT1".split(' ').map(String::from).collect();
        let r = roles(&pins).unwrap();
        assert_eq!((r.vin.as_slice(), r.out.as_slice(), r.en, r.ilim), (&[4, 5][..], &[6, 7][..], 1, 3));
        let w = Want { vin: 12.0, ron: 2.7e-3, von: 1.2, voff: Some(1.1), iq: None, ilim: vec![(300.0, 5.0)], slew: Some(7350.0), ovp: None, vovlo: None };
        let rec = |p: Value| json!({ "type": "multi", "nodes": 0, "p": {}, "units": [{ "type": "loadsw", "variant": "efuse", "p": p, "pins": [4, 6, 1, 3, 2] }] });
        let good = json!({ "ron": 2.7e-3, "von": 1.2, "von_hys": 0.1, "k_ilim": 1500, "qod": 0, "t_rise": 12.0 / 7350.0 });
        let c = bench(&rec(good.clone()), &r, &w);
        assert!(c.len() == 5 && c.iter().all(|x| x.1 <= 0.75 * x.2), "{c:?}");
        for (k, v, name) in [("ron", 4e-3, "on-resistance"), ("von", 1.3, "enable threshold"), ("von_hys", 0.0, "turn-off threshold"), ("k_ilim", 2000.0, "current limit"), ("t_rise", 1e-2, "slew rate")] {
            let mut p = good.clone();
            p[k] = json!(v);
            let c = bench(&rec(p), &r, &w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{name}: {c:?}");
        }
    }

    #[test]
    fn the_bench_sees_a_wrong_lockout_pin() {
        let pins: Vec<String> = "IN OUT EN ILIM GND OVLO".split(' ').map(String::from).collect();
        let r = roles(&pins).unwrap();
        let w = Want { vin: 12.0, ron: 0.09, von: 1.2, voff: None, iq: None, ilim: vec![(900.0, 1.0)], slew: None, ovp: None, vovlo: Some(1.2) };
        let rec = |v: f64| json!({ "type": "multi", "nodes": 1, "p": {}, "units": [
            { "type": "loadsw", "variant": "efuse", "p": { "ron": 0.09, "von": 1.2, "k_ilim": 900, "qod": 0 }, "pins": [0, 1, 6, 3, 4] },
            { "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,3)*limit(({v}-v(4,3))*1000+1,0,1)") }, "pins": [6, 4, 2, 4, 5] } ] });
        let hit = |v: f64| bench(&rec(v), &r, &w).iter().any(|x| x.0 == "lockout pin threshold" && x.1 > x.2);
        assert!(!hit(1.2) && hit(1.25) && hit(1.15));
    }

    #[test]
    fn every_efuse_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "efuse") {
            for (id, p) in g["parts"].as_object().unwrap() {
                let mpn = p["mpn"].as_str().unwrap();
                let job = EquivJob { id: id.clone(), mpn: mpn.into(), kind: "other".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
                let pins: Vec<String> = p["pins"].as_str().unwrap().split(' ').map(String::from).collect();
                let o = fit_efuse(&job, &pins, facts().get(id).unwrap()).unwrap_or_else(|| panic!("{mpn}: no record"));
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{mpn}: {}", o.equiv.as_ref().unwrap());
                super::super::note_checked(id, &o, &mut bad);
                assert!(o.how.chars().count() <= 240 && !o.how.contains('('), "{}", o.how);
            }
        }
        assert!(n >= 8, "{n} parts");
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }
}
