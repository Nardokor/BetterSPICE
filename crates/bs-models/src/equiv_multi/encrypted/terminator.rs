//! Memory termination regulators, built from datasheet values: an output that sources and sinks current and holds half of
//! a sense input, or a reference input, and a small buffered copy of that voltage.
//!
//! The record is a `multi` of controlled sources: the output draws its source current from the LDO input and sends its sink
//! current to the power ground, each up to its datasheet limit. A `comparator` gives the undervoltage lockout, a second one the
//! power-good window. Every figure is measured on the finished record in the live engine ([`bench`]).

use super::bench::{cross, dc, into, put, ramp, res, wave, Checks, Rig};
use super::ldo::El;
use super::*;

const LIM_OUT: f64 = 0.01;
const LIM_DIS: f64 = 0.15;
const LIM_LEVEL: f64 = 0.10;
/// Volts at the input per ampere of the output: 10 mV at 1 A.
const GM: f64 = 100.0;

#[derive(Clone, Debug)]
struct Roles {
    n: usize,
    vin: usize,
    ldoin: usize,
    out: usize,
    sns: usize,
    vref: usize,
    /// the input the output is taken from
    set: usize,
    gnd: Vec<usize>,
    pgnd: usize,
    /// enable of the output, and of the whole part
    s3: usize,
    s5: Option<usize>,
    pg: Option<usize>,
}

fn roles(up: &[String]) -> Option<Roles> {
    let one = |names: &[&str]| names.iter().find_map(|a| up.iter().position(|n| n == a));
    let gnd: Vec<usize> = up.iter().enumerate().filter(|(_, n)| ["GND", "PGND", "VTTGND", "CS_GND"].contains(&n.as_str())).map(|(k, _)| k).collect();
    Some(Roles {
        n: up.len(),
        vin: one(&["VDD", "VIN", "V5IN"])?,
        ldoin: one(&["VLDOIN"])?,
        out: one(&["VTT", "VO"])?,
        sns: one(&["VTTSNS", "VOSNS"])?,
        vref: one(&["VTTREF", "REFOUT"])?,
        set: one(&["VDDQSNS", "REFIN"])?,
        pgnd: one(&["VTTGND", "PGND", "GND"])?,
        gnd: (!gnd.is_empty()).then_some(gnd)?,
        s3: one(&["S3", "EN"])?,
        s5: one(&["S5"]),
        pg: one(&["PGOOD"]),
    })
}

/// SI units. A pair with `true` is a datasheet minimum or maximum.
#[derive(Clone, Debug, Default)]
struct Want {
    vin: f64,
    /// voltage of the sense or reference input, and the output over it
    set: f64,
    k: f64,
    /// largest difference between output and reference, at this current either way
    tol: Option<(f64, f64)>,
    source: Option<(f64, bool)>,
    sink: Option<(f64, bool)>,
    /// least current of the reference output, or its limit
    iref: Option<(f64, bool)>,
    iq: Option<f64>,
    standby: Option<f64>,
    uvlo: Option<(f64, f64)>,
    high: f64,
    low: f64,
    /// (resistance, or 0; current, or 0; output voltage of the test)
    dis: Option<(f64, f64, f64)>,
    /// good within this fraction, bad outside that one
    pg: Option<(f64, f64)>,
}

fn bound(got: Option<f64>, (x, min): (f64, bool), lim: f64) -> (Option<f64>, f64) {
    if min {
        (got.map(|g| at_least(g, x)), LIM_BOUND)
    } else {
        (got.map(|g| rel(g, x)), lim)
    }
}

fn bench(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let mut on = vec![(r.vin, "in"), (r.ldoin, "ldo"), (r.out, "out"), (r.sns, "out"), (r.vref, "ref"), (r.set, "set"), (r.s3, "s3")];
    on.extend(r.gnd.iter().map(|&k| (k, "0")));
    for (k, n) in [(r.s5, "s5"), (r.pg, "pg")] {
        if let Some(k) = k {
            on.push((k, n));
        }
    }
    let rig = Rig::new(equiv, r.n, &on);
    let vo = w.k * w.set;
    let ldo = 2.0 * vo;
    let hi = 1.5 * w.high;
    let set = |vin: f64, s3: f64, s5: f64, more: &[El]| {
        let mut e = vec![dc("VIN", vin, "in"), dc("VLDO", ldo, "ldo"), dc("VSET", w.set, "set"), dc("VS3", s3, "s3"), dc("VS5", s5, "s5"), res("RPG", 1e5, "pg", "pu"), dc("VPU", 3.0, "pu")];
        e.extend_from_slice(more);
        e
    };
    let op = |s3: f64, s5: f64, more: &[El]| rig.op(&set(w.vin, s3, s5, more));
    let mut c = Checks::new();
    put(&mut c, "reference output", op(hi, hi, &[]).and_then(|p| p.v("ref")).map(|v| rel(v, vo)), LIM_OUT);
    put(&mut c, "output", op(hi, hi, &[]).and_then(|p| p.v("out")).map(|v| rel(v, vo)), LIM_OUT);
    if let Some((tol, i)) = w.tol {
        let d = [i, -i].map(|i| op(hi, hi, &[into("IO", -i, "out")]).and_then(|p| Some((p.v("out")? - p.v("ref")?).abs())));
        put(&mut c, "output under load", d[0].zip(d[1]).map(|(a, b)| at_most(a.max(b), tol)), LIM_BOUND);
    }
    for (x, k, name) in [(w.source, 0.8, "source current limit"), (w.sink, 1.2, "sink current limit")] {
        if let Some(x) = x {
            let got = op(hi, hi, &[dc("VO", k * vo, "out")]).and_then(|p| p.i("VO")).map(f64::abs);
            let (g, lim) = bound(got, x, LIM_ILIM);
            put(&mut c, name, g, lim);
        }
    }
    if let Some(x) = w.iref {
        let got = op(hi, hi, &[dc("VR", 0.0, "ref"), dc("VO", vo, "out")]).and_then(|p| p.i("VR")).map(f64::abs);
        let (g, lim) = bound(got, x, LIM_ILIM);
        put(&mut c, "reference output current", g, lim);
    }
    if let Some(q) = w.iq {
        put(&mut c, "supply current", op(hi, hi, &[]).and_then(|p| p.i("VIN")).map(|i| rel(i, q)), LIM_IQ);
    }
    if let Some(q) = w.standby {
        put(&mut c, "standby current", op(0.0, hi, &[]).and_then(|p| p.i("VIN")).map(|i| rel(i, q)), LIM_IQ);
    }
    // the levels: on from the high one, off up to the low one. The output pulled to its 80 % by 1 kohm shows it
    let pull = [res("RO", 1e3, "out", "0")];
    // on means the full output: with 70 % of the current it can give. A light load is held by a half open output too
    let full = [into("IO", -0.7 * w.source.map_or(0.0, |x| x.0), "out")];
    let lit = |s3: f64, s5: f64| op(s3, s5, &full).and_then(|p| p.v("out")).map(|v| v > 0.9 * vo);
    let dark = |s3: f64, s5: f64| op(s3, s5, &pull).and_then(|p| p.v("out")).map(|v| v < 0.1 * vo);
    let mut ok = lit(w.high, w.high) == Some(true) && dark(w.low, hi) == Some(true);
    if r.s5.is_some() {
        let of = |s5: f64| op(0.0, s5, &[]).and_then(|p| p.v("ref"));
        ok &= of(w.high).is_some_and(|v| v > 0.9 * vo) && of(w.low).is_some_and(|v| v < 0.1 * vo);
    }
    put(&mut c, "enable levels", Some(if ok { 0.05 } else { 1.0 }), LIM_LEVEL);
    if let Some((up, down)) = w.uvlo {
        let t = 1e-2;
        let mut e = set(w.vin, hi, hi, &pull);
        e.retain(|x| x.0 != "VIN");
        e.push(ramp("VIN", "in", 0.5 * up, 1.3 * up, t));
        let got = rig.tran(&e, 2.01 * t, t / 1000.0).and_then(|x| {
            let (i, o) = (wave(&x, "in")?, wave(&x, "out")?);
            let a = cross(&x.t, o, 0.5 * vo, true, 0.0)?;
            let b = cross(&x.t, o, 0.5 * vo, false, a)?;
            Some((super::bench::at(&x.t, i, a)?, super::bench::at(&x.t, i, b)?))
        });
        put(&mut c, "lockout rising", got.map(|g| rel(g.0, up)), 2.0 * LIM_UVLO);
        put(&mut c, "lockout falling", got.map(|g| rel(g.1, down)), 2.0 * LIM_UVLO);
    }
    if let Some((ohm, amp, v)) = w.dis {
        let i = op(0.0, 0.0, &[dc("VO", v, "out")]).and_then(|p| p.i("VO")).map(f64::abs);
        put(&mut c, "discharge", i.map(|i| if ohm > 0.0 { rel(v / i, ohm) } else { rel(i, amp) }), LIM_DIS);
    }
    if let Some((good, bad)) = w.pg {
        // the output pushed away from its value and back
        let t = 1e-2;
        for (s, name) in [(-1.0, "power good, lower side"), (1.0, "power good, upper side")] {
            let mut e = set(w.vin, hi, hi, &[]);
            e.push(ramp("VO", "out", vo, vo * (1.0 + s * 1.5 * bad), t));
            let got = rig.tran(&e, 2.01 * t, t / 1000.0).and_then(|x| {
                let (o, p) = (wave(&x, "out")?, wave(&x, "pg")?);
                let a = cross(&x.t, p, 1.5, false, 0.0)?;
                let b = cross(&x.t, p, 1.5, true, a)?;
                let of = |t: f64| super::bench::at(&x.t, o, t).map(|v| (v / vo - 1.0).abs());
                Some((of(a)? - bad).abs().max((of(b)? - good).abs()))
            });
            put(&mut c, name, got, 0.02);
        }
    }
    c
}

/// The output of a memory supply that has a step-down controller too: units, nodes with the pins, checks, keys used, texts.
pub(super) struct Built {
    pub units: Vec<Value>,
    pub nodes: usize,
    pub used: Vec<&'static str>,
    pub figs: Vec<String>,
    r: Roles,
    w: Want,
}

impl Built {
    /// The figures of the termination output, measured on the whole record; the lockout is the controller's to show.
    pub(super) fn bench(&self, equiv: &Value) -> Checks {
        bench(equiv, &self.r, &Want { uvlo: None, ..self.w.clone() })
    }
}

/// Figures: `vin_nom`, `v_set` with `k_out` (output over that input), `trk_max` at `trk_i`, `i_src` or `i_src_min`, `i_snk` or
/// `i_snk_min`, `i_ref` or `i_ref_min`, `iq`, `iq_stby`, `uvlo_on`, `uvlo_off`, `lvl_hi`, `lvl_lo`, `r_dis` or `i_dis` at `v_dis`,
/// `pg_in`, `pg_out`.
pub(super) fn build(up: &[String], f: &PartFacts) -> Option<Built> {
    let r = roles(up)?;
    let mut used: Vec<&'static str> = Vec::new();
    let mut v = |k: &'static str| {
        let x = f.v(k);
        if x.is_some() {
            used.push(k);
        }
        x
    };
    let mut lim = |a: &'static str, b: &'static str| v(a).map(|x| (x, false)).or_else(|| v(b).map(|x| (x, true)));
    let (source, sink, iref) = (lim("i_src", "i_src_min"), lim("i_snk", "i_snk_min"), lim("i_ref", "i_ref_min"));
    let w = Want {
        vin: v("vin_nom")?,
        set: v("v_set")?,
        k: v("k_out")?,
        tol: v("trk_max").zip(v("trk_i")),
        source,
        sink,
        iref,
        iq: v("iq"),
        standby: v("iq_stby"),
        uvlo: v("uvlo_on").zip(v("uvlo_off")),
        high: v("lvl_hi")?,
        low: v("lvl_lo")?,
        dis: v("v_dis").map(|x| (v("r_dis").unwrap_or(0.0), v("i_dis").unwrap_or(0.0), x)),
        pg: r.pg.and(v("pg_in").zip(v("pg_out"))),
    };
    let gnd = r.gnd[0];
    let mut nodes = r.n;
    let mut node = || {
        nodes += 1;
        nodes - 1
    };
    let bs = |out: &str, expr: String, p: Vec<usize>| json!({ "type": "bsrc", "p": { "out": out, "expr": expr }, "pins": p });
    let load = |a: usize, b: usize, ohm: f64| json!({ "type": "res", "p": { "r": ohm }, "pins": [a, b] });
    let mut units: Vec<Value> = Vec::new();
    // the lockout: 1 V at `u` while the supply is there
    let (th, q, a5, a3) = (node(), node(), node(), node());
    let (on, off) = w.uvlo.unwrap_or((1.0, 0.9));
    units.push(bs("v", format!("{}", 0.5 * (on + off)), vec![th, gnd]));
    units.push(json!({ "type": "comparator", "p": { "hyst": on - off, "iq": 0 }, "pins": [r.vin, th, q, r.vin, gnd] }));
    let mid = 0.5 * (w.high + w.low);
    let k = 1.0 / (w.high - w.low);
    let lvl = |p: usize| format!("limit(2*{k}*(v({p},1)-{mid})+0.5,0,1)");
    let good = "limit(4*v(2,1)/max(v(3,1),0.1)-1.5,0,1)";
    // a5: the part is on; a3: its output too
    units.push(bs("v", format!("{good}*{}", lvl(4)), vec![a5, gnd, q, r.vin, r.s5.unwrap_or(r.s3)]));
    units.push(bs("v", format!("v(2,1)*{}", lvl(3)), vec![a3, gnd, a5, r.s3]));
    for p in [Some(r.s3), r.s5, Some(r.set), Some(r.sns)].into_iter().flatten() {
        units.push(load(p, gnd, 1e9));
    }
    let of = |x: Option<(f64, bool)>, d: f64| x.map_or(d, |(i, min)| if min { i / INSIDE } else { i });
    let (is, ik, ir) = (of(w.source, 3.0), of(w.sink, 3.0), of(w.iref, 0.01));
    let mut own = r.vin;
    if r.vref == r.vin {
        own = gnd;
    }
    // the reference copy: 0.1 ohm up to its current limit, from the supply
    units.push(bs("i", format!("limit(10*(v(2,3)*{}*v(4,3)-v(1,3)),-{ir},{ir})", w.k), vec![own, r.vref, r.set, gnd, a5]));
    units.push(load(r.vref, gnd, 1e6));
    // the output: from the LDO input up, to the power ground down
    units.push(bs("i", format!("limit({GM}*({}*v(2,3)-v(4,3)),0,{is})*v(5,3)*limit(v(0,1)/0.1,0,1)", w.k), vec![r.ldoin, r.out, r.set, gnd, r.sns, a3]));
    units.push(bs("i", format!("limit({GM}*(v(4,3)-{}*v(2,3)),0,{ik})*v(5,3)*limit(v(0,1)/0.1,0,1)", w.k), vec![r.out, r.pgnd, r.set, gnd, r.sns, a3]));
    units.push(load(r.out, gnd, 1e7));
    if let Some((ohm, amp, vt)) = w.dis {
        let g = if ohm > 0.0 { 1.0 / ohm } else { amp / vt };
        units.push(bs("i", format!("v(0,1)*{g}*(1-v(2,1))"), vec![r.out, gnd, a5]));
    }
    let (q0, q1) = (w.iq.unwrap_or(0.0), w.standby.unwrap_or(0.0));
    units.push(bs("i", format!("{q1}*v(2,1)+{}*v(3,1)", q0 - q1), vec![r.vin, gnd, a5, a3]));
    if let (Some(p), Some((gin, gout))) = (r.pg, w.pg) {
        // the distance from the reference against the window, 1 V per 100 %
        let (d, t, o) = (node(), node(), node());
        units.push(bs("v", format!("abs(v(2,1)-v(3,1))/max(v(3,1),0.01)+10*(1-v(4,1))"), vec![d, gnd, r.sns, r.vref, a3]));
        units.push(bs("v", format!("{}", 0.5 * (gin + gout)), vec![t, gnd]));
        units.push(json!({ "type": "comparator", "p": { "hyst": gout - gin, "iq": 0 }, "pins": [d, t, o, r.vin, gnd] }));
        units.push(json!({ "type": "vswitch", "p": { "von": 1.0, "voff": 0.6, "ron": 50, "roff": 1e9 }, "pins": [p, gnd, o, gnd] }));
    }
    for &g in &r.gnd[1..] {
        units.push(load(gnd, g, 1e-3));
    }
    let half = if (w.k - 0.5).abs() < 1e-9 { "half of VDDQSNS" } else { "REFIN" };
    let mut figs = vec![format!("output {half}")];
    for (x, t) in [(w.source, "source"), (w.sink, "sink")] {
        if let Some((i, min)) = x {
            figs.push(format!("{t} limit {}{}", amp(i), if min { " or more" } else { "" }));
        }
    }
    if let Some((t, i)) = w.tol {
        figs.push(format!("within {} at {}", mv(t), amp(i)));
    }
    if let Some(q) = w.iq {
        figs.push(format!("supply current {}", amp(q)));
    }
    if let Some((a, b)) = w.uvlo {
        figs.push(format!("lockout {} V and {} V", n3(a), n3(b)));
    }
    Some(Built { units, nodes, used, figs, r, w })
}

pub(super) fn fit_terminator(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let Built { units, nodes, used, figs, r, w } = build(&upins(pins), f)?;
    let equiv = json!({ "type": "multi", "nodes": nodes - r.n, "p": {}, "units": units });
    let checks = bench(&equiv, &r, &w);
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in &figs {
        user.figure(t.clone());
    }
    user.not_modelled("thermal shutdown");
    let detail = format!("built from datasheet values ({}) for a termination regulator: {}; 10 mV per ampere under load, assumed{}", doc_text(f, &used), figs.join("; "), missing_text(&f.missing));
    Some(make(job, "datasheet-terminator", equiv, &checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINS: &str = "EN GND PGND PGOOD REFIN REFOUT VIN VLDOIN VO VOSNS";

    fn facts_of(change: Option<(&str, f64)>) -> PartFacts {
        let rows = [
            ("vin_nom", 3.3), ("v_set", 0.9), ("k_out", 1.0), ("trk_max", 0.025), ("trk_i", 2.0), ("i_src", 3.8), ("i_snk", 3.6), ("i_ref", 0.04), ("iq", 7e-4), ("iq_stby", 2e-4), ("uvlo_on", 2.3), ("uvlo_off", 2.25),
            ("lvl_hi", 1.7), ("lvl_lo", 0.3), ("r_dis", 18.0), ("v_dis", 0.3), ("pg_in", 0.15), ("pg_out", 0.2),
        ];
        let mut values: HashMap<String, f64> = rows.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        if let Some((k, v)) = change {
            values.insert(k.into(), v);
        }
        PartFacts { family: "terminator".into(), doc: "ti/X.pdf".into(), values, ..Default::default() }
    }

    fn part(change: Option<(&str, f64)>) -> EquivOut {
        let pins: Vec<String> = PINS.split(' ').map(String::from).collect();
        let job = EquivJob { id: "x".into(), mpn: "X".into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        fit_terminator(&job, &pins, &facts_of(change)).unwrap()
    }

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        let up: Vec<String> = PINS.split(' ').map(String::from).collect();
        let r = roles(&up).unwrap();
        let w = Want {
            vin: 3.3, set: 0.9, k: 1.0, tol: Some((0.025, 2.0)), source: Some((3.8, false)), sink: Some((3.6, false)), iref: Some((0.04, false)), iq: Some(7e-4), standby: None, uvlo: Some((2.3, 2.25)), high: 1.7, low: 0.3,
            dis: Some((18.0, 0.0, 0.3)), pg: Some((0.15, 0.2)),
        };
        let c = bench(part(None).equiv.as_ref().unwrap(), &r, &w);
        assert!(c.len() == 13 && c.iter().all(|x| x.1 <= x.2), "{c:?}");
        for (k, v, name) in [
            ("k_out", 0.95, "output"), ("i_src", 2.8, "source current limit"), ("i_snk", 5.0, "sink current limit"), ("i_ref", 0.02, "reference output current"), ("iq", 1.2e-3, "supply current"), ("uvlo_on", 2.45, "lockout rising"),
            ("uvlo_off", 2.1, "lockout falling"), ("lvl_hi", 3.5, "enable levels"), ("r_dis", 30.0, "discharge"), ("pg_out", 0.3, "power good, lower side"),
        ] {
            let c = bench(part(Some((k, v))).equiv.as_ref().unwrap(), &r, &w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{k} {name}: {c:?}");
        }
    }
}
