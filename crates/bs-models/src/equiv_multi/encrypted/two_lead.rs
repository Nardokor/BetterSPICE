//! Zener diodes, rectifiers and Schottky diodes whose datasheet gives limits: the forward voltage, the zener impedance and
//! the leakage as a maximum, the reverse voltage as a minimum.
//!
//! | figures | record |
//! |---|---|
//! | forward voltage at up to five currents, reverse voltage, capacitance | one `diode` |
//! | zener voltage and impedance at the test current | a `diode` for the forward side beside one that breaks down, with the impedance in series |
//!
//! A limit is no typical value: the record sits 5 % inside it and the check is one-sided. The leads come from the pin names,
//! or from `pin_a` and `pin_k` where the catalogue only numbers them.

use super::bench::{put, Checks, Rig};
use super::*;

const LIM_VZ: f64 = 0.01;

/// The figures the bench measures, SI units.
#[derive(Clone, Debug, Default)]
struct Want {
    /// (current, largest forward voltage)
    vf: Vec<(f64, f64)>,
    /// reverse voltage it must stand
    vrrm: Option<f64>,
    /// (voltage, largest leakage)
    leak: Option<(f64, f64)>,
    /// (current, zener voltage)
    vz: Option<(f64, f64)>,
    /// (current, largest impedance): at the test current and at the knee
    zz: Vec<(&'static str, f64, f64)>,
    /// (reverse bias, capacitance)
    cj: Option<(f64, f64)>,
}

fn bench(equiv: &Value, a: usize, k: usize, n: usize, w: &Want) -> Checks {
    let rig = Rig::new(equiv, n, &[(a, "a"), (k, "0")]);
    let at = |i: f64| rig.op(&[super::bench::into("IT", i, "a")]).and_then(|p| p.v("a"));
    let mut c = Checks::new();
    for &(i, v) in &w.vf {
        put(&mut c, "forward voltage", at(i).map(|g| at_most(g, v)), LIM_BOUND);
    }
    if let Some((_, v)) = w.vf.first() {
        // it does conduct: not under half the limit
        put(&mut c, "forward voltage, low side", at(w.vf[0].0).map(|g| at_least(g, 0.5 * v)), LIM_BOUND);
    }
    if let Some(v) = w.vrrm {
        put(&mut c, "reverse voltage", at(-1e-3).map(|g| at_least(-g, v)), LIM_BOUND);
    }
    if let Some((v, i)) = w.leak {
        let got = rig.op(&[super::bench::dc("VR", -v, "a")]).and_then(|p| p.i("VR")).map(|g| g.abs());
        put(&mut c, "leakage", got.map(|g| at_most(g, i)), LIM_BOUND);
    }
    if let Some((i, v)) = w.vz {
        put(&mut c, "zener voltage", at(-i).map(|g| rel(-g, v)), LIM_VZ);
    }
    for &(name, i, z) in &w.zz {
        put(&mut c, name, at(-1.05 * i).zip(at(-0.95 * i)).map(|(b, a)| at_most((a - b) / (0.1 * i), z)), LIM_BOUND);
    }
    if let Some((v, x)) = w.cj {
        put(&mut c, "capacitance", rig.cap("a", -v, x, &[]).map(|g| rel(g, x)), LIM_CAP);
    }
    c
}

pub(super) fn fit_two_lead(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let lead = |key: &str, names: &[&str]| f.v(key).map(|k| k as usize - 1).filter(|&k| k < up.len()).or_else(|| find_named(&up, names));
    let (a, k) = (lead("pin_a", &["A", "ANODE", "ANO"])?, lead("pin_k", &["K", "CATHODE", "CATH"])?);
    let mut used: Vec<&'static str> = Vec::new();
    let mut w = Want::default();
    for (i, v) in [("if1", "vf1"), ("if2", "vf2"), ("if3", "vf3"), ("if4", "vf4"), ("if5", "vf5")] {
        if let (Some(x), Some(y)) = (f.v(i), f.v(v)) {
            w.vf.push((x, y));
            used.extend([i, v]);
        }
    }
    w.vf.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut pair = |i: &'static str, v: &'static str| {
        let r = f.v(i).zip(f.v(v));
        if r.is_some() {
            used.extend([i, v]);
        }
        r
    };
    w.leak = pair("vr", "ir");
    w.vz = pair("izt", "vz");
    w.zz.extend(pair("izt", "zzt").map(|(i, z)| ("impedance", i, z)));
    w.zz.extend(pair("izk", "zzk").map(|(i, z)| ("impedance at the knee", i, z)));
    w.cj = pair("cj_v", "cj");
    w.vrrm = f.v("vrrm");
    if w.vrrm.is_some() {
        used.push("vrrm");
    }
    let &(i0, v0) = w.vf.first()?;
    // IS from the lowest row; the largest series resistance that keeps every other row inside
    let (v0, rs) = (INSIDE * v0, w.vf[1..].iter().map(|&(i, v)| (INSIDE * v - INSIDE * v0 - VT25 * (i / i0).ln()) / (i - i0)).fold(f64::INFINITY, f64::min));
    let rs = if rs.is_finite() { rs.max(0.0) } else { 0.0 };
    let is = i0 / ((v0 - i0 * rs) / VT25).exp();
    let mut p = json!({ "is": is, "n": 1, "rs": rs, "tnom": 25 });
    if let Some(v) = w.vrrm {
        p["bv"] = json!(v / INSIDE);
    }
    if let Some((v, c)) = w.cj {
        // the block's own junction law: 1 V and 0.5
        p["cj0"] = json!(c * (1.0 + v).sqrt());
    }
    let n = up.len();
    let equiv = if let Some((iz, vz)) = w.vz {
        // the breakdown itself has the impedance VT / I; the rest stands in series
        let rz = w.zz.iter().map(|&(_, i, z)| INSIDE * z - VT25 / i).fold(f64::INFINITY, f64::min);
        let rz = if rz.is_finite() { rz.max(1e-3) } else { 1.0 };
        let z = json!({ "is": 1e-18, "n": 1, "bv": vz - iz * rz, "ibv": iz, "tnom": 25 });
        json!({ "type": "multi", "nodes": 1, "p": {}, "units": [
            { "type": "diode", "p": p, "pins": [a, k] },
            { "type": "diode", "p": z, "pins": [a, n] },
            { "type": "res", "p": { "r": rz }, "pins": [n, k] },
        ] })
    } else {
        diode_equiv(p, vec![a, k])
    };
    let checks = bench(&equiv, a, k, n, &w);
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    let mut figs: Vec<String> = Vec::new();
    if let Some((i, v)) = w.vz {
        figs.push(format!("zener voltage {} V at {}", n3(v), amp(i)));
    }
    for &(name, i, z) in &w.zz {
        figs.push(format!("{name} up to {} at {}", ohm(z), amp(i)));
    }
    if let Some(v) = w.vrrm {
        figs.push(format!("reverse voltage {} V", n3(v)));
    }
    for &(i, v) in &w.vf {
        figs.push(format!("forward drop up to {} at {}", mv(v), amp(i)));
    }
    if let Some((v, c)) = w.cj {
        figs.push(format!("capacitance {} pF at {} V", n3(c * 1e12), n3(v)));
    }
    for t in &figs {
        user.figure(t.clone());
    }
    if w.cj.is_none() {
        user.assumed("capacitance 0");
    }
    let detail = format!(
        "built from datasheet values ({}) for a diode: {}; a limit is met with 5 % to spare; anode pin {}, cathode pin {}{}",
        doc_text(f, &used),
        figs.join("; "),
        pins[a].trim(),
        pins[k].trim(),
        missing_text(&f.missing)
    );
    Some(make(job, "datasheet-diode", equiv, &checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(c: &Checks, name: &str) -> f64 {
        c.iter().filter(|x| x.0 == name).map(|x| x.1 / x.2).fold(f64::NAN, f64::max)
    }

    #[test]
    fn the_bench_finds_a_wrong_figure_of_a_zener() {
        let w = Want { vf: vec![(0.01, 0.9)], leak: Some((2.0, 5e-6)), vz: Some((0.02, 5.1)), zz: vec![("impedance", 0.02, 17.0)], ..Default::default() };
        let rec = |bv: f64, rz: f64, is: f64| {
            json!({ "type": "multi", "nodes": 1, "p": {}, "units": [
                { "type": "diode", "p": { "is": is, "n": 1, "tnom": 25 }, "pins": [0, 1] },
                { "type": "diode", "p": { "is": 1e-18, "n": 1, "bv": bv, "ibv": 0.02, "tnom": 25 }, "pins": [0, 2] },
                { "type": "res", "p": { "r": rz }, "pins": [2, 1] },
            ] })
        };
        let is = 0.01 / (0.855 / VT25).exp();
        let c = bench(&rec(4.82, 14.0, is), 0, 1, 2, &w);
        assert!(c.len() == 5 && c.iter().all(|x| x.1 <= x.2), "{c:?}");
        for (bv, rz, is, name) in [(5.1, 14.0, is, "zener voltage"), (4.7, 20.0, is, "impedance"), (4.82, 14.0, is * 1e-2, "forward voltage"), (4.82, 14.0, 1e-5, "leakage")] {
            assert!(over(&bench(&rec(bv, rz, is), 0, 1, 2, &w), name) > 1.0, "{name}");
        }
        // and the leads swapped
        assert!(over(&bench(&rec(4.82, 14.0, is), 1, 0, 2, &w), "zener voltage") > 1.0);
    }

    #[test]
    fn the_bench_finds_a_wrong_figure_of_a_rectifier() {
        let w = Want { vf: vec![(5.0, 0.47), (10.0, 0.56)], vrrm: Some(35.0), leak: Some((35.0, 2e-3)), cj: Some((4.0, 1.1e-10)), ..Default::default() };
        let good = json!({ "is": 2e-6, "n": 1, "rs": 0.0135, "bv": 36.8, "cj0": 1.1e-10 * 5f64.sqrt(), "tnom": 25 });
        let c = bench(&diode_equiv(good.clone(), vec![0, 1]), 0, 1, 2, &w);
        assert!(c.iter().all(|x| x.1 <= x.2), "{c:?}");
        for (k, v, name) in [("rs", 0.03, "forward voltage"), ("bv", 30.0, "reverse voltage"), ("is", 0.01, "leakage"), ("cj0", 1.1e-10, "capacitance")] {
            let mut p = good.clone();
            p[k] = json!(v);
            assert!(over(&bench(&diode_equiv(p, vec![0, 1]), 0, 1, 2, &w), name) > 1.0, "{name}");
        }
    }
}
