//! Linear regulators built from datasheet values: the engine's `ldo` block, alone or in a `multi` record.
//!
//! The pins decide the shape:
//!
//! | pins | record |
//! |---|---|
//! | IN, GND, OUT | `fixed3` |
//! | with EN | `en5`; a noise-reduction pin or a second ground takes the NC slot, else NC sits on GND |
//! | with a feedback pin, reference known | `adj5`, ADJ = the feedback pin |
//! | with SENSE, output fixed | `adj5`, ADJ = SENSE and the reference = the output |
//! | FEEDBACK, SENSE and VTAP | `adj5` plus the divider from SENSE to VTAP |
//! | VSET | `adj5` whose feedback a `bsrc` scales between the two outputs |
//! | EN_REF | `adj5` whose feedback a `bsrc` moves by the reference pin: the output follows that pin |
//! | a high-side switch with a current sense output | `adj5` that never regulates, so only its dropout and its limit are left |
//! | EN1, EN2, VOUT1, VOUT2 | the shape above once per output, both on the shared IN and GND |
//!
//! Around the block: an active-low enable (`bsrc`, the enable mirrored at its threshold), a RESET or power-fail output
//! (a `comparator` with the hysteresis closes a `vswitch`, with its pull-up), a current sense output CSO (a `bsrc` sends the
//! output current over the datasheet ratio into it, and its voltage limits the output current), and 1 mohm ties between pins of one name (IN_0, IN_1). A pin with
//! no function here stays open and is named in the record's text.
//!
//! Every figure of the datasheet is measured on the finished record in the live engine at the datasheet's own condition
//! ([`bench`]), so a parameter the block ignores or two that add up show as a residual. The checks used to compare each
//! figure with itself: `rout` did nothing on an adjustable part and a line regulation spoiled the PSRR, both at residual 0.

use super::*;

pub(super) const LIM_LDO_VOUT: f64 = 0.01;
pub(super) const LIM_LDO_VDO: f64 = 0.15;
pub(super) const LIM_LDO_ILIM: f64 = 0.15;
pub(super) const LIM_LDO_REG: f64 = 0.002;
pub(super) const LIM_LDO_PSRR_DB: f64 = 3.0;
pub(super) const LIM_LDO_IQ: f64 = 0.25;
/// Enable, VSET and RESET thresholds: the regulator limits list no such entry; 10 %, this block's own limit.
pub(super) const LIM_LDO_VEN: f64 = 0.10;

const IN_NAMES: &[&str] = &["IN", "VIN", "I", "P_I", "P_IN", "INPUT", "VCC"];
const OUT_NAMES: &[&str] = &["OUT", "VOUT", "Q", "P_Q", "OUTPUT", "P_OUT", "VOUTLDO"];
const GND_NAMES: &[&str] = &["GND", "VSS", "P_GND", "GROUND", "VGNDPIN_OUT"];
const EN_NAMES: &[&str] = &["EN", "CE", "VEN", "ON_OFF", "SD_N", "SHDNB", "SHDWN", "SHUTDOWN", "INH", "P_EN", "EN_REF", "VP"];
const FB_NAMES: &[&str] = &["FB", "ADJ", "VA", "P_ADJ", "SENSE_ADJ", "VSET_FB", "FEEDBACK", "NR_FB"];
const NR_NAMES: &[&str] = &["NR", "NR_FB", "BYPASS", "BP", "BYP", "FB"];
const RO_NAMES: &[&str] = &["RO", "P_RO", "PF", "PG", "RESET"];

/// What a pin the record leaves open does, as the user text names it. An NC pin or a thermal pad has no function.
fn open_function(name: &str) -> Option<&'static str> {
    Some(match name {
        "D" | "P_D" | "DELAY" => "reset delay",
        "DT" => "reset delay select",
        "RO" | "P_RO" => "reset output",
        "WDI" | "WM1" | "WM2" => "watchdog",
        "WKU" => "wake-up output",
        "P_FLAG" | "P_MON" | "SI" | "SO" => "voltage monitor",
        "RADJ" => "reset adjust",
        "ERROR" | "ERROR_N" | "ERROR_BAR" | "EF" => "error flag",
        "DE" => "diagnostic enable",
        "CS" => "channel select",
        "CSO" | "P_CSO" => "current sense output",
        "STO" => "status output",
        "P_NR" => "noise filter",
        "50MV" | "100MV" | "200MV" | "400MV" | "800MV" | "1P6V" | "SNS" => "output setting pins",
        "SS" => "soft-start pin",
        "PG" => "power good",
        "BIAS" => "BIAS supply",
        "TRACK" => "tracking",
        _ => return None,
    })
}

/// Subckt pins of a regulator by role. The first pin of a name is the one the block uses; the others are tied to it.
#[derive(Clone, Debug, Default)]
struct Roles {
    n: usize,
    inp: Vec<usize>,
    out: Vec<usize>,
    gnd: Vec<usize>,
    en: Option<usize>,
    /// enable active low
    en_low: bool,
    fb: Option<usize>,
    sense: Option<usize>,
    vtap: Option<usize>,
    vsel: Option<usize>,
    ro: Option<usize>,
    cso: Option<usize>,
    /// output feedback pin: a fraction of the output
    ofb: Option<usize>,
}

/// `IN_0` -> `IN`: numbered pins of one node.
fn base(n: &str) -> &str {
    match n.rsplit_once('_') {
        Some((b, d)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) => b,
        _ => n,
    }
}

/// Current sense output: its ratio and its voltage at the current limit, as wide as the datasheet's own tolerance.
const LIM_CSO: f64 = 0.05;
/// How far the feedback moves per volt of CSO over its limit.
const CSO_GAIN: f64 = 5.0;

/// Limit of the pull-up at the reset output.
const LIM_PULL: f64 = 0.10;

/// How the record regulates.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// output fixed inside the part
    Fixed,
    /// feedback pin against the reference, the user's divider
    Adj,
    /// output fixed, regulated at the SENSE pin
    Sense,
    /// feedback pin plus the divider from SENSE to VTAP
    Tap,
    /// two outputs, chosen by VSET
    Vset,
    /// the feedback, or the output, follows the voltage at the EN_REF pin
    Track,
    /// no regulation: a switch with a current limit
    Switch,
}

/// The conditions and figures [`bench`] measures the record against.
#[derive(Clone, Debug)]
struct Want {
    kind: Kind,
    /// the output at the bench: the fixed output, or the reference for an adjustable part (feedback on OUT)
    vout: f64,
    vout_hi: Option<f64>,
    vin: f64,
    ven: f64,
    /// the datasheet gives only this high level: the part is on (active low: off) from here
    ven_high: Option<f64>,
    ilim: Option<f64>,
    vdo: Option<(f64, f64)>,
    /// the current limit is a datasheet minimum, the dropout a maximum
    bound: (bool, bool),
    iq: Option<f64>,
    /// (change of the output, over this input range, around this input)
    line: Option<(f64, f64, f64)>,
    /// (fall of the output, over this load change)
    load: Option<(f64, f64)>,
    psrr: Option<(f64, f64)>,
    /// reset threshold and hysteresis, `None` where the datasheet gives no hysteresis
    reset: Option<(f64, Option<f64>)>,
    /// pull-up at the reset output
    r_ro: Option<f64>,
    /// output over the voltage at the output feedback pin
    fb_ratio: Option<f64>,
    /// largest difference between output and reference pin
    track: Option<f64>,
    /// current sense output: output current over sense current, its voltage at the current limit, the resistor of that row
    cso: Option<(f64, f64, f64)>,
}

/// One element of the bench circuit: id, type, parameters, nets.
pub(super) type El = (&'static str, &'static str, Value, Vec<&'static str>);

/// The record as a vendor part on `nets` (one per pin) among the elements of `els`; `0` is ground.
pub(super) fn bench_circuit(equiv: &Value, nets: &[String], els: &[El]) -> Option<bs_engine::Circuit> {
    let mut parts: Vec<Value> = Vec::new();
    let mut labels: Vec<Value> = Vec::new();
    let mut col = 0;
    let mut place = |id: &str, ty: &str, p: Value, nets: &[String]| {
        col += 8;
        let pins: Vec<[i32; 2]> = (0..nets.len()).map(|k| [col, 4 * k as i32]).collect();
        for (k, n) in nets.iter().enumerate() {
            if n == "0" {
                parts.push(json!({ "id": format!("G{col}_{k}"), "type": "gnd", "pins": [pins[k]] }));
            } else {
                labels.push(json!({ "name": n, "at": pins[k] }));
            }
        }
        parts.push(json!({ "id": id, "type": ty, "pins": pins, "p": p }));
    };
    let pinout: Vec<String> = (0..nets.len()).map(|k| format!("p{k}:l")).collect();
    place("U1", "subckt", json!({ "model": "X", "modelId": "x", "pinout": pinout.join(" "), "equiv": equiv }), nets);
    for (id, ty, p, ns) in els {
        place(id, ty, p.clone(), &ns.iter().map(|n| n.to_string()).collect::<Vec<_>>());
    }
    let c = bs_engine::load(&json!({ "bsc": 1, "name": "bench", "sim": { "temp": 25 }, "parts": parts, "wires": [], "labels": labels }).to_string()).ok()?;
    (!c.diags.iter().any(|d| d.severity == bs_engine::Severity::Error)).then_some(c)
}

struct Rig<'a> {
    equiv: &'a Value,
    r: &'a Roles,
    kind: Kind,
}

impl Rig<'_> {
    /// The record as a vendor part among the sources of `els`. Nets: `in`, `out`, `0`, `en`, `fb`, `vsel`, `ro`; an open pin
    /// gets a net of its own.
    fn circuit(&self, els: &[El]) -> Option<bs_engine::Circuit> {
        let mut nets: Vec<String> = (0..self.r.n).map(|k| format!("x{k}")).collect();
        for (ks, n) in [(&self.r.inp, "in"), (&self.r.out, "out"), (&self.r.gnd, "0")] {
            for &k in ks {
                nets[k] = n.into();
            }
        }
        let mut set = |k: Option<usize>, n: &str| {
            if let Some(k) = k {
                nets[k] = n.into();
            }
        };
        set(self.r.en, "en");
        set(self.r.sense, "out");
        set(self.r.vtap, "tap");
        set(self.r.fb, if self.kind == Kind::Tap { "tap" } else { "fb" });
        set(self.r.vsel, "vsel");
        set(self.r.ro, "ro");
        set(self.r.cso, "cso");
        set(self.r.ofb, "ofb");
        if self.r.cso.is_some() && !els.iter().any(|e| e.0 == "RCS") {
            let mut els = els.to_vec();
            els.push(("RCS", "res", json!({ "r": 1e-3 }), vec!["cso", "0"]));
            return bench_circuit(self.equiv, &nets, &els);
        }
        bench_circuit(self.equiv, &nets, els)
    }

    /// Operating point with the given sources; `fb` on OUT unless `fb_low`.
    fn op(&self, vin: f64, ven: f64, vsel: f64, fb_low: bool, mut els: Vec<El>) -> Option<Point> {
        els.push(("VIN", "vdc", json!({ "v": vin }), vec!["in", "0"]));
        els.push(("VEN", "vdc", json!({ "v": ven }), vec!["en", "0"]));
        els.push(("VSEL", "vdc", json!({ "v": vsel }), vec!["vsel", "0"]));
        els.push(("RFB", "res", json!({ "r": 1e-3 }), vec!["fb", if fb_low { "0" } else { "out" }]));
        els.push(("RRO", "res", json!({ "r": 1e5 }), vec!["ro", "pu"]));
        els.push(("VPU", "vdc", json!({ "v": 5.0 }), vec!["pu", "0"]));
        Some(Point(bs_engine::analysis::op(&self.circuit(&els)?).ok()?))
    }
}

pub(super) struct Point(pub(super) bs_engine::OpResult);

impl Point {
    pub(super) fn v(&self, net: &str) -> Option<f64> {
        self.0.net_names.iter().position(|n| n.eq_ignore_ascii_case(net)).map(|k| self.0.node_v[k]).filter(|v| v.is_finite())
    }
    /// current out of the + pin of a source
    pub(super) fn i(&self, id: &str) -> Option<f64> {
        self.0.part_ids.iter().position(|p| p == id).map(|k| -self.0.pin_i[k][0]).filter(|v| v.is_finite())
    }
}

/// Every figure of `w` measured on the record in the live engine: (figure, residual, limit) with the residuals in the
/// limit's own measure. A bench the engine cannot solve counts as ten limits, so the record shows as out of limit.
fn bench(equiv: &Value, r: &Roles, w: &Want) -> Vec<(&'static str, f64, f64)> {
    let rig = Rig { equiv, r, kind: w.kind };
    let track = w.kind == Kind::Track;
    let (on, off) = if r.en_low { (0.0, 2.5 * w.ven) } else if track { (w.vout, 0.0) } else { (2.5 * w.ven, 0.0) };
    let load = |i: f64| -> Vec<El> { vec![("IL", "idc", json!({ "i": i }), vec!["0", "out"])] };
    let vout = |vin: f64, i: f64| rig.op(vin, on, 0.0, false, load(i)).and_then(|p| p.v("out"));
    let mut c: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut put = |name: &'static str, got: Option<f64>, lim: f64| c.push((name, got.map_or(10.0 * lim, f64::abs), lim));
    let small = 1e-4 * w.ilim.unwrap_or(0.6);
    let switch = w.kind == Kind::Switch;
    // where the output is held for the limit: 90 % of its value, 1 V under the input for a switch
    let hold = if switch { w.vin - 1.0 } else { 0.9 * w.vout };
    if !switch {
    put(if w.kind == Kind::Adj { "reference" } else { "output voltage" }, vout(w.vin, small).map(|v| rel(v, w.vout)), LIM_LDO_VOUT);
    }
    if let Some(k) = w.fb_ratio {
        put("output over feedback", rig.op(w.vin, on, 0.0, false, load(small)).and_then(|p| Some(rel(p.v("out")? / p.v("ofb")?, k))), LIM_CSO);
    }
    if let Some(hi) = w.vout_hi {
        let v = rig.op(w.vin.max(hi + 1.0), on, 2.5 * w.ven, false, load(small)).and_then(|p| p.v("out"));
        put("output voltage with VSET high", v.map(|v| rel(v, hi)), LIM_LDO_VOUT);
    }
    if let Some(max) = w.track {
        // at the reference voltage of the bench and at 60 % of it
        let d = [1.0, 0.6].map(|k| rig.op(w.vin, k * w.vout, 0.0, false, load(small)).and_then(|p| p.v("out")).map(|v| (v - k * w.vout).abs()));
        put("tracking", d[0].zip(d[1]).map(|(a, b)| at_most(a.max(b), max)), LIM_BOUND);
    }
    if let Some((ratio, vlim, rs)) = w.cso {
        let sense = |x: f64| ("RCS", "res", json!({ "r": x }), vec!["cso", "0"]);
        let i = 0.3 * w.ilim.unwrap_or(0.6);
        let mut els = load(i);
        els.push(sense(2.0 * ratio / i));
        let vin = if switch { w.vin } else { w.vin.max(w.vout + 1.5) };
        put("current sense ratio", rig.op(vin, on, 0.0, false, els).and_then(|p| p.v("cso")).map(|v| rel(v, 2.0)), LIM_CSO);
        let els = vec![("VO", "vdc", json!({ "v": hold }), vec!["out", "0"]), sense(rs)];
        put("sense voltage at the limit", rig.op(vin, on, 0.0, false, els).and_then(|p| p.v("cso")).map(|v| rel(v, vlim)), LIM_CSO);
    }
    if let Some(il) = w.ilim {
        // the output held at 90 % by a source
        let vin = if switch { w.vin } else { w.vin.max(0.9 * w.vout + 1.0 + 2.0 * w.vdo.map_or(0.3, |(vd, i)| vd / i * il)) };
        let i = rig.op(vin, on, 0.0, false, vec![("VO", "vdc", json!({ "v": hold }), vec!["out", "0"])]).and_then(|p| p.i("VO"));
        if w.bound.0 {
            put("current limit", i.map(|i| at_least(-i, il)), LIM_BOUND);
        } else {
            put("current limit", i.map(|i| rel(-i, il)), LIM_LDO_ILIM);
        }
    }
    if let Some((vd, i)) = w.vdo {
        // below regulation: the input at the output voltage, or the feedback held low
        let low = matches!(w.kind, Kind::Adj);
        let vin = if low { 5.0 } else if switch { w.vin } else { w.vout };
        let d = rig.op(vin, on, 0.0, low, load(i)).and_then(|p| Some(p.v("in")? - p.v("out")?));
        if w.bound.1 {
            put("dropout", d.map(|d| at_most(d, vd)), LIM_BOUND);
        } else {
            put("dropout", d.map(|d| rel(d, vd)), LIM_LDO_VDO);
        }
    }
    if let Some(q) = w.iq {
        put("ground current", rig.op(w.vin, on, 0.0, false, vec![]).and_then(|p| p.i("VIN")).map(|i| rel(i, q)), LIM_LDO_IQ);
    }
    if let Some((dv, span, mid)) = w.line {
        let d = vout(mid + span / 2.0, small).zip(vout(mid - span / 2.0, small)).map(|(a, b)| a - b);
        put("line regulation", d.map(|d| (d - dv) / w.vout), LIM_LDO_REG);
    }
    if let Some((dv, di)) = w.load {
        let d = vout(w.vin.max(w.vout + 1.5), small).zip(vout(w.vin.max(w.vout + 1.5), small + di)).map(|(a, b)| a - b);
        put("load regulation", d.map(|d| (d - dv) / w.vout), LIM_LDO_REG);
    }
    if let Some((db, f)) = w.psrr {
        let mut els = load(1e-2 * w.ilim.unwrap_or(0.6));
        els.push(("VIN", "vdc", json!({ "v": w.vin }), vec!["in", "0"]));
        els.push(("VEN", "vdc", json!({ "v": on }), vec!["en", "0"]));
        els.push(("VSEL", "vdc", json!({ "v": 0.0 }), vec!["vsel", "0"]));
        els.push(("RFB", "res", json!({ "r": 1e-3 }), vec!["fb", "out"]));
        let m = rig.circuit(&els).and_then(|c| bs_engine::analysis::ac(&c, "VIN", f, 1.1 * f, 10).ok()).and_then(|a| a.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)")).map(|s| s.mag_db[0]));
        // 3 dB, carried as 0.3 with 1.0 = 10 dB
        put("PSRR", m.map(|m| (-m - db) / 10.0), LIM_LDO_PSRR_DB / 10.0);
    }
    if r.en.is_some() {
        // on 5 % past the threshold, off 5 % before it
        let at_v = |v: f64| rig.op(w.vin, v, 0.0, false, load(small)).and_then(|p| p.v("out")).map(|x| x > 0.5 * if track && v > 0.0 { v } else { w.vout });
        let at = |k: f64| at_v(k * w.ven);
        let (a, b) = if r.en_low { (0.95, 1.05) } else { (1.05, 0.95) };
        let full = rig.op(w.vin, off, 0.0, false, load(small)).and_then(|p| p.v("out")).map(|v| v < 0.5 * w.vout);
        let ok = match w.ven_high {
            Some(v) => at_v(v) == Some(!r.en_low) && at_v(0.0) == Some(r.en_low),
            None => at(a) == Some(true) && at(b) == Some(false) && full == Some(true),
        };
        put("enable threshold", Some(if ok { 0.05 } else { 1.0 }), LIM_LDO_VEN);
    }
    if let Some((vr, hys)) = w.reset {
        // the output held by a source: up through the threshold and down again
        let (t, top) = (1e-2, 1.1 * vr + hys.unwrap_or(0.0));
        let els: Vec<El> = vec![
            ("VIN", "vdc", json!({ "v": w.vin.max(top) }), vec!["in", "0"]),
            ("VEN", "vdc", json!({ "v": off }), vec!["en", "0"]),
            ("RFB", "res", json!({ "r": 1e-3 }), vec!["fb", "out"]),
            ("VO", "vpulse", json!({ "v1": 0.9 * vr, "v2": top, "delay": 0, "rise": t, "fall": t, "width": 1e-3 * t, "period": 1e3 }), vec!["out", "0"]),
            ("RRO", "res", json!({ "r": 1e5 }), vec!["ro", "pu"]),
            ("VPU", "vdc", json!({ "v": 5.0 }), vec!["pu", "0"]),
        ];
        let got = rig.circuit(&els).and_then(|c| bs_engine::analysis::tran(&c, 2.01 * t, t / 2000.0).ok()).and_then(|x| {
            let of = |n: &str| x.series.iter().find(|s| s.name.eq_ignore_ascii_case(n)).map(|s| &s.values);
            let (o, r) = (of("V(out)")?, of("V(ro)")?);
            let up = (1..r.len()).find(|&k| r[k - 1] < 2.0 && r[k] >= 2.0)?;
            let down = (up + 1..r.len()).find(|&k| r[k - 1] > 2.0 && r[k] <= 2.0)?;
            Some((o[up], o[down]))
        });
        put("reset threshold", got.map(|g| rel(g.1, vr)), LIM_SVTH);
        if let Some(h) = hys {
            put("reset hysteresis", got.map(|g| rel(g.0 - g.1, h)), LIM_SHYS);
        }
    }
    if let Some(x) = w.r_ro {
        // the released output pulled down by two small currents
        let at = |i: f64| {
            let els: Vec<El> = vec![
                ("VIN", "vdc", json!({ "v": w.vin }), vec!["in", "0"]),
                ("VEN", "vdc", json!({ "v": on }), vec!["en", "0"]),
                ("RFB", "res", json!({ "r": 1e-3 }), vec!["fb", "out"]),
                ("IRO", "idc", json!({ "i": i }), vec!["0", "ro"]),
            ];
            Point(bs_engine::analysis::op(&rig.circuit(&els)?).ok()?).v("ro")
        };
        let i = 0.05 * w.vout / x;
        put("reset pull-up", at(i).zip(at(2.0 * i)).map(|(a, b)| rel((a - b) / i, x)), LIM_PULL);
    }
    c
}

/// LDO built from datasheet values (the shapes are in the module text).
///
/// Parameters: `vset` or `vref`; `vdo` = the dropout scaled to `ilim` from the datasheet dropout at its test current;
/// `ilim` (the typical, or a minimum flagged `ilim_min` and named as one); `iq`; `rout`, or `gm` = 1 / rout for `adj5`, from
/// the load regulation (mV over a current range, or %/mA); `lnr` (mV/V) and `vin_nom` from the line regulation (mV over a
/// VIN range, or %/V); `psrr_db` with its corner a decade and a half below the test frequency and `lnr_dc`; `ven_on` (typical, or the
/// high-level minimum flagged `ven_min`); `rdis` and `ren` large enough to stay out of a small quiescent current. A figure
/// the datasheet does not give stays at the engine default: `detail` names that default and `how` lists it as assumed.
/// Limits: output 1 %, dropout 15 %, current limit 15 %, regulation 0.2 % of the output, PSRR 3 dB, ground current 25 %,
/// thresholds 10 %.
pub(super) fn fit_ldo(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let Some([a, b]) = channels(&up) else {
        let mut x = build(job, pins, &up, f, 1.0)?;
        let equiv = if x.nodes == x.r.n && x.units.len() == 1 { x.units.remove(0) } else { json!({ "type": "multi", "nodes": x.nodes - x.r.n, "p": {}, "units": x.units }) };
        let checks = bench(&equiv, &x.r, &x.w);
        return Some(make(job, "datasheet-ldo", equiv, &checks, x.user, x.detail, true));
    };
    // two outputs: the second one's own nodes come after the first one's
    let (a, b) = (build(job, pins, &a, f, 2.0)?, build(job, pins, &b, f, 2.0)?);
    let (n, shift) = (a.r.n, a.nodes - a.r.n);
    let mut units = a.units;
    for mut u in b.units {
        for p in u["pins"].as_array_mut()? {
            let k = p.as_u64()? as usize;
            if k >= n {
                *p = json!(k + shift);
            }
        }
        units.push(u);
    }
    // an output left open still has a path to ground
    for r in [&a.r, &b.r] {
        units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [r.out[0], r.gnd[0]] }));
    }
    let equiv = json!({ "type": "multi", "nodes": shift + b.nodes - n, "p": {}, "units": units });
    let mut checks = bench(&equiv, &a.r, &a.w);
    checks.extend(bench(&equiv, &b.r, &b.w));
    let mut user = a.user;
    user.figure("two outputs");
    Some(make(job, "datasheet-ldo", equiv, &checks, user, format!("two outputs, supply current shared equally; first: {}; second: {}", a.detail, b.detail), true))
}

/// The pin names of a part with two outputs as each output sees them: `VOUT1` is `VOUT` for the first, and the other
/// output's pins carry no name it knows.
fn channels(up: &[String]) -> Option<[Vec<String>; 2]> {
    let names: Vec<&str> = up.iter().map(|n| n.strip_suffix("_P").unwrap_or(n)).collect();
    ["VOUT1", "VOUT2", "EN1", "EN2"].iter().all(|k| names.contains(k)).then(|| {
        ["1", "2"].map(|c| names.iter().map(|n| match n.strip_suffix(c) {
            Some(b) => b.to_string(),
            None if n.ends_with(['1', '2']) => "OTHER".into(),
            None if *n == format!("VOUT{c}FB") => "VOUTFB".into(),
            None if n.starts_with("VOUT") && n.ends_with("FB") => "OTHER".into(),
            None => n.to_string(),
        }).collect())
    })
}

/// One output of a regulator: the units, the nodes with the pins, what the bench needs, and the texts.
struct Built {
    units: Vec<Value>,
    nodes: usize,
    r: Roles,
    w: Want,
    user: HowText,
    detail: String,
}

/// The record of one output. `up` are its pin names, `share` the number of outputs the supply current is for.
fn build(job: &EquivJob, pins: &[String], up: &[String], f: &PartFacts, share: f64) -> Option<Built> {
    let all = |names: &[&str]| -> Vec<usize> { up.iter().enumerate().filter(|(_, n)| names.contains(&base(n))).map(|(i, _)| i).collect() };
    let one = |names: &[&str]| -> Option<usize> {
        // the order of `names` is the preference: a part with NR and FB has its feedback on FB
        names.iter().find_map(|a| up.iter().position(|n| n == a))
    };
    let mut r = Roles { n: up.len(), inp: all(IN_NAMES), out: all(OUT_NAMES), gnd: all(GND_NAMES), en: one(EN_NAMES), en_low: f.v("en_low").is_some_and(|v| v > 0.5), ..Default::default() };
    let (inp, outp, gnd) = (*r.inp.first()?, *r.out.first()?, *r.gnd.first()?);
    if up.iter().any(|n| n == "TAB") && !r.gnd.iter().any(|&g| up[g] == "TAB") {
        r.gnd.push(up.iter().position(|n| n == "TAB")?);
    }
    let (vset, vref) = (f.v("vset"), f.v("vref"));
    let kind = match (vset, vref) {
        (Some(_), Some(_)) => {
            r.fb = one(FB_NAMES);
            r.sense = one(&["SENSE", "SNS"]);
            r.vtap = up.iter().position(|n| n.ends_with("VTAP"));
            if r.fb.is_none() || r.sense.is_none() || r.vtap.is_none() {
                return None; // a fixed output and a reference together need the tap divider
            }
            Kind::Tap
        }
        (None, Some(_)) => {
            r.fb = one(FB_NAMES);
            r.fb?;
            Kind::Adj
        }
        (None, None) if f.v("vsw_nom").is_some() => {
            r.ofb = one(&["VOUTFB", "VOUT_FB"]);
            Kind::Switch
        }
        (Some(_), None) if f.v("vset_hi").is_some() => {
            r.vsel = one(&["VSET", "VSET_FB"]);
            r.vsel?;
            Kind::Vset
        }
        (Some(_), None) => {
            r.sense = one(&["SENSE", "SNS"]);
            if r.sense.is_some() { Kind::Sense } else { Kind::Fixed }
        }
        (None, None) => {
            // no output of its own: the reference stands at the EN_REF pin
            f.v("vtrk")?;
            r.en.filter(|&k| up[k] == "EN_REF")?;
            r.fb = one(FB_NAMES);
            Kind::Track
        }
    };
    r.cso = one(&["CSO", "P_CSO"]).filter(|_| matches!(kind, Kind::Adj | Kind::Switch) && f.v("cso_ratio").is_some());
    r.ro = one(RO_NAMES).filter(|_| f.v("vrst").is_some());
    let adj = kind == Kind::Adj;
    let track = kind == Kind::Track;
    let vout = vset.or(vref).or(f.v("vtrk")).or(f.v("vsw_nom"))?;
    let switch = kind == Kind::Switch;
    // the voltage the block regulates at its feedback: the figures below are of the output and scale with it
    let vnode = if kind == Kind::Tap { vref? } else if switch { 1.0 } else { vout };
    let scale = if switch { 1.0 } else { vnode / vout };
    let gadj = kind != Kind::Fixed;
    let variant = if gadj { "adj5" } else if r.en.is_some() { "en5" } else { "fixed3" };

    let mut p = Map::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut w = Want { kind, vout, vout_hi: f.v("vset_hi"), vin: 0.0, ven: 1.0, ven_high: None, bound: (false, false), ilim: None, vdo: None, iq: None, line: None, load: None, psrr: None, reset: None, r_ro: f.v("r_ro"), track: None, cso: None, fb_ratio: r.ofb.and(f.v("fb_ratio")) };
    p.insert(if gadj { "vref" } else { "vset" }.into(), json!(vnode));
    if adj {
        used.push("vref");
        figs.push(format!("reference {} V (output set by the external divider)", n3(vout)));
    } else if switch {
        used.push("vsw_nom");
        figs.push(format!("high-side switch, measured at {} V", n3(vout)));
        if let Some(k) = w.fb_ratio {
            used.push("fb_ratio");
            figs.push(format!("output over output feedback {}", n3(k)));
        }
    } else if track {
        used.push("vtrk");
        figs.push(format!("output follows EN_REF, measured at {} V", n3(vout)));
        w.track = f.v("trk_max");
        if let Some(x) = w.track {
            used.push("trk_max");
            figs.push(format!("within {} mV of it", n3(x * 1e3)));
        }
    } else {
        used.push("vset");
        figs.push(format!("VOUT {} V", n3(vout)));
    }
    if kind == Kind::Tap {
        used.push("vref");
        figs.push(format!("reference {} V", n3(vnode)));
    }
    if let Some(hi) = w.vout_hi {
        used.push("vset_hi");
        figs.push(format!("VOUT {} V with VSET high", n3(hi)));
    }
    let ilim = f.v("ilim").or_else(|| f.v("ilim_min"));
    let ilim_min = f.v("ilim").is_none() && f.v("ilim_min").is_some();
    if let Some(il) = ilim {
        p.insert("ilim".into(), json!(if ilim_min { il / INSIDE } else { il }));
        w.ilim = Some(il);
        w.bound.0 = ilim_min;
        used.push(if ilim_min { "ilim_min" } else { "ilim" });
        figs.push(if ilim_min {
            format!("current limit {} A minimum (no typical in the md; the block limits 5 % above it)", n3(il))
        } else {
            format!("current limit {} A", n3(il))
        });
    }
    let vdo_max = f.v("vdo").is_none() && f.v("vdo_max").is_some();
    let vdo = f.v("vdo").or_else(|| f.v("vdo_max")).zip(f.v("i_vdo"));
    if let (Some((vd, iv)), Some(il)) = (vdo, ilim) {
        // the block takes the dropout at its own current limit
        let il = if ilim_min { il / INSIDE } else { il };
        let vdo_e = if vdo_max { INSIDE * vd } else { vd } / iv * il;
        p.insert("vdo".into(), json!(vdo_e));
        w.vdo = Some((vd, iv));
        w.bound.1 = vdo_max;
        used.push(if vdo_max { "vdo_max" } else { "vdo" });
        used.push("i_vdo");
        figs.push(format!("dropout {} mV at {} A{} (scaled to ilim: {} V at {} A)", n3(vd * 1e3), n3(iv), if vdo_max { " maximum" } else { "" }, n3(vdo_e), n3(il)));
    }
    // the bench input: the datasheet's midpoint, else 1 V above the output within the input range
    let clamp_in = |v: f64| v.max(f.v("vin_min").unwrap_or(0.0)).min(f.v("vin_max").unwrap_or(f64::MAX));
    w.vin = clamp_in(vout.max(w.vout_hi.unwrap_or(0.0)) + 1.0 + vdo.map_or(0.0, |(v, _)| v)).max(vout + 0.3);
    if let Some(q) = f.v("iq") {
        p.insert("iq".into(), json!(q / share));
        w.iq = Some(q / share);
        used.push("iq");
        figs.push(format!("quiescent current {} uA", n3(q * 1e6)));
        // OUT to ground inside the block is part of the quiescent current: 1 Mohm unless that passes 2 % of it
        let rd = vout.max(w.vout_hi.unwrap_or(0.0)) / (0.02 * q);
        if rd > 1e6 {
            p.insert("rdis".into(), json!(sig2(rd)));
        }
        // an adjustable part without an enable pin has the block's own at VIN
        if q < 20e-6 && (r.en.is_some() || gadj) {
            p.insert("ren".into(), json!(1e8));
        }
    }
    if let Some(db) = f.v("psrr_db") {
        p.insert("psrr_db".into(), json!(db));
        used.push("psrr_db");
        figs.push(format!("PSRR {} dB", n3(db)));
        match f.v("psrr_f") {
            Some(fr) => {
                p.insert("psrr_fc".into(), json!(sig2((fr / 30.0).min(159.0))));
                w.psrr = Some((db, fr));
                used.push("psrr_f");
                notes.push(format!("PSRR is given at {} Hz", n3(fr)));
            }
            None => {
                w.psrr = Some((db, 1e3));
                notes.push("PSRR is set at the datasheet's test frequency; the block's input-average corner stays at its default".into());
            }
        }
        p.insert("lnr_dc".into(), json!(1));
    }
    if switch {
        w.vin = vout;
    }
    // line regulation
    if let (Some(lr), Some(dv), Some(vm)) = (f.v("line_reg"), f.v("line_dvin"), f.v("line_vmid").or(Some(w.vin))) {
        if dv > 0.0 {
            let lnr = lr / dv;
            p.insert("lnr".into(), json!(lnr * scale * 1e3));
            p.insert("vin_nom".into(), json!(vm));
            w.line = Some((lr, dv, vm));
            w.vin = vm.max(w.vin);
            used.push("line_reg");
            used.push("line_dvin");
            used.push("line_vmid");
            figs.push(format!("line regulation {} mV over a {} V VIN range ({} mV/V around {} V)", n3(lr * 1e3), n3(dv), n3(lnr * 1e3), n3(vm)));
        }
    } else if let Some(pct) = f.v("line_pct_v") {
        // %/V of the output; an adjustable part is converted at its reference, the divider scales it to VOUT
        let lnr = pct * 1e-2 * vout;
        p.insert("lnr".into(), json!(lnr * scale * 1e3));
        p.insert("vin_nom".into(), json!(w.vin));
        w.line = Some((lnr, 1.0, w.vin + 0.5));
        used.push("line_pct_v");
        figs.push(if adj {
            format!("line regulation {} %/V of VOUT ({} mV/V at the {} V reference)", n3(pct), n3(lnr * 1e3), n3(vout))
        } else {
            format!("line regulation {} %/V ({} mV/V at {} V out)", n3(pct), n3(lnr * 1e3), n3(vout))
        });
    }
    if let (Some((lr, dv, _)), Some((db, fr))) = (w.line, w.psrr) {
        // the part of the line regulation left at the test frequency adds to the ripple: at most a tenth of it
        let room = 0.1 * 10f64.powf(-db / 20.0) * fr / (lr / dv);
        if lr > 0.0 && p.get("psrr_fc").and_then(Value::as_f64).is_some_and(|fc| fc > 4.0 * room) {
            p.insert("psrr_fc".into(), json!(sig2(room)));
        }
    }
    // load regulation, as the output resistance (1 mohm at least)
    let mut rout = None;
    if let (Some(lr), Some(di)) = (f.v("load_reg"), f.v("load_di")) {
        if di > 0.0 {
            let ro = (lr / di).max(1e-3);
            rout = Some(ro);
            w.load = Some((lr, di));
            used.push("load_reg");
            used.push("load_di");
            figs.push(format!("load regulation {} mV over {} A ({} mOhm)", n3(lr * 1e3), n3(di), n3(ro * 1e3)));
        }
    } else if let Some(pct) = f.v("load_pct_ma") {
        let ro = (pct * 1e-2 * vout / 1e-3).max(1e-3);
        rout = Some(ro);
        let di = vdo.map_or(0.4 * ilim.unwrap_or(0.6), |(_, i)| i).min(0.8 * ilim.unwrap_or(0.6));
        w.load = Some((pct * 1e-2 * vout * di * 1e3, di));
        used.push("load_pct_ma");
        figs.push(if adj {
            format!("load regulation {} %/mA of VOUT ({} mOhm at the {} V reference)", n3(pct), n3(ro * 1e3), n3(vout))
        } else {
            format!("load regulation {} %/mA ({} mOhm at {} V out)", n3(pct), n3(ro * 1e3), n3(vout))
        });
    }
    if gadj {
        // the feedback variant regulates by its error amplifier: R ohm at the feedback is gm = 1 / R
        p.insert("gm".into(), json!(1.0 / (rout.unwrap_or(0.02) * scale)));
    } else if let Some(ro) = rout {
        p.insert("rout".into(), json!(ro));
    }
    // enable threshold
    let ven_min = f.v("ven").is_none();
    if let Some(v) = f.v("ven").or_else(|| f.v("ven_min")) {
        w.ven = if ven_min { INSIDE * v } else { v };
        w.ven_high = ven_min.then_some(v);
        p.insert("ven_on".into(), json!(w.ven));
        used.push(if ven_min { "ven_min" } else { "ven" });
        figs.push(match (ven_min, r.en_low) {
            (true, false) => format!("enabled from {} V (high-level minimum; the md gives no typical)", n3(v)),
            (true, true) => format!("off above {} V at the active-low enable (high-level minimum; the md gives no typical)", n3(v)),
            (false, low) => format!("enable threshold {} V{}", n3(v), if low { ", active low" } else { "" }),
        });
    }
    if track {
        // the reference input draws next to nothing
        p.insert("ren".into(), json!(1e9));
    }
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        used.push("vin_min");
        used.push("vin_max");
        figs.push(format!("input range {} - {} V", n3(a), n3(b)));
    }

    // the record: the block, then what stands around it
    let mut units: Vec<Value> = Vec::new();
    let mut nodes = r.n;
    let mut node = || {
        nodes += 1;
        nodes - 1
    };
    let mut en_node = r.en.unwrap_or(inp);
    if let (Some(e), true) = (r.en, r.en_low) {
        // the enable mirrored at its threshold: on while EN is below it. EN keeps the 1 Mohm to ground the block has.
        en_node = node();
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("{}-v(2,3)", 2.0 * w.ven) }, "pins": [en_node, gnd, e, gnd] }));
        units.push(json!({ "type": "res", "p": { "r": 1e6 }, "pins": [e, gnd] }));
    }
    let mut extra_note = String::new();
    let mut map: Vec<usize> = match kind {
        Kind::Fixed if r.en.is_none() => vec![inp, gnd, outp],
        Kind::Fixed => {
            let nr = one(NR_NAMES).or_else(|| r.gnd.get(1).copied());
            if let Some(k) = nr {
                let name = pins[k].trim();
                extra_note = if r.gnd.contains(&k) {
                    format!("; {name} (second ground, pin {k}) is mapped to the block's NC pin")
                } else {
                    format!("; {name} (noise-reduction pin, pin {k}) is mapped to the block's NC pin (no current)")
                };
            }
            vec![inp, gnd, en_node, nr.unwrap_or(gnd), outp]
        }
        Kind::Track => {
            let (a, x, e) = (node(), r.fb.unwrap_or(outp), r.en?);
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,3)-v(4,3)+{vout}") }, "pins": [a, gnd, x, gnd, e] }));
            units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [x, gnd] }));
            vec![en_node, inp, gnd, outp, a]
        }
        Kind::Switch => {
            // the feedback stays under the reference: the pass element is fully on
            let x = node();
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": "0.9" }, "pins": [x, gnd] }));
            if let (Some(k), Some(q)) = (r.ofb, w.fb_ratio) {
                units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)/{q}") }, "pins": [k, gnd, outp] }));
            }
            r.fb = Some(x);
            vec![en_node, inp, gnd, outp, x]
        }
        Kind::Adj | Kind::Tap => vec![en_node, inp, gnd, outp, r.fb?],
        Kind::Sense => vec![en_node, inp, gnd, outp, r.sense?],
        Kind::Vset => {
            // feedback = OUT x low / (the output VSET asks for): the block then holds OUT at that output
            let a = node();
            let hi = w.vout_hi?;
            let sel = r.vsel?;
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,3)*{vout}/({vout}+({hi}-{vout})*limit((v(4,3)-{})/0.02+0.5,0,1))", w.ven) }, "pins": [a, gnd, outp, gnd, sel] }));
            units.push(json!({ "type": "res", "p": { "r": 1e8 }, "pins": [sel, gnd] }));
            vec![en_node, inp, gnd, outp, a]
        }
    };
    if let (Some(k), Some(ratio), Some(vlim), Some(rs), Some(fb)) = (r.cso, f.v("cso_ratio"), f.v("cso_v"), f.v("cso_r"), r.fb) {
        // the output current over 1 mohm; its share flows into CSO, and CSO above its limit raises the feedback
        let (o, a) = (node(), node());
        units.push(json!({ "type": "res", "p": { "r": 1e-3 }, "pins": [o, outp] }));
        units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("max(v(2,3),0)*{}", 1e3 / ratio) }, "pins": [inp, k, o, outp] }));
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)+{CSO_GAIN}*max(v(3,1)-{vlim},0)") }, "pins": [a, gnd, fb, k] }));
        units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [fb, gnd] }));
        units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [k, gnd] }));
        map[3] = o;
        map[4] = a;
        w.cso = Some((ratio, vlim, rs));
        used.extend(["cso_ratio", "cso_v", "cso_r"]);
        figs.push(format!("{} gives 1/{} of the output current and limits it at {} V", pins[k].trim(), n3(ratio), n3(vlim)));
    }
    if kind == Kind::Tap {
        // the divider at 2 % of the quiescent current; the datasheet gives its ratio only
        let total = sig2(vout / (0.02 * f.v("iq").unwrap_or(50e-6)));
        let (s, t) = (r.sense?, r.vtap?);
        units.push(json!({ "type": "res", "p": { "r": total * (1.0 - scale) }, "pins": [s, t] }));
        units.push(json!({ "type": "res", "p": { "r": total * scale }, "pins": [t, gnd] }));
        notes.push(format!("the divider at VTAP is {} Mohm in total, assumed", n3(total / 1e6)));
    }
    if let (Some(k), Some(vr)) = (r.ro, f.v("vrst")) {
        let hys = f.v("vrst_hys").unwrap_or(0.01 * vr);
        used.push("vrst");
        w.reset = Some((vr, f.v("vrst_hys")));
        // a comparator without a supply current of its own reads OUT; it closes the switch (100 ohm to ground) below the
        // threshold, and with no input the switch is closed
        // an adjustable part watches its feedback pin
        let mon = r.fb.filter(|_| adj).unwrap_or(outp);
        let (th, q) = (node(), node());
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("{}", vr + 0.5 * hys) }, "pins": [th, gnd] }));
        units.push(json!({ "type": "comparator", "p": { "hyst": hys, "iq": 0 }, "pins": [mon, th, q, inp, gnd] }));
        units.push(json!({ "type": "vswitch", "p": { "von": 0.6, "voff": 1.0, "ron": 100, "roff": 1e9 }, "pins": [k, gnd, q, gnd] }));
        figs.push(format!("{} low below {} V{}", pins[k].trim(), n3(vr), if f.v("vrst_hys").is_some() { format!(", {} mV hysteresis", n3(hys * 1e3)) } else { String::new() }));
        if f.v("vrst_hys").is_some() {
            used.push("vrst_hys");
        }
        if let Some(rp) = f.v("r_ro") {
            used.push("r_ro");
            units.push(json!({ "type": "res", "p": { "r": rp }, "pins": [k, outp] }));
            figs.push(format!("{} kOhm pull-up at {}", n3(rp / 1e3), pins[k].trim()));
        }
    }
    let mut tied: Vec<String> = Vec::new();
    for g in [&r.inp, &r.out, &r.gnd] {
        for &k in &g[1..] {
            if !map.contains(&k) {
                units.push(json!({ "type": "res", "p": { "r": 1e-3 }, "pins": [g[0], k] }));
                tied.push(pins[k].trim().to_string());
            }
        }
    }
    if !tied.is_empty() {
        extra_note.push_str(&format!("; {} tied to the first pin of the same name", tied.join(", ")));
    }
    units.insert(0, json!({ "type": "ldo", "variant": variant, "p": Value::Object(p), "pins": map }));

    // a figure the md does not give stays at the engine default and the record names that default
    let mut rest: Vec<String> = Vec::new();
    for m in &f.missing {
        match m.as_str() {
            "vdo" => notes.push("dropout voltage: the md gives no usable typical; the block default 0.3 V at ilim assumed".into()),
            "iq" => notes.push("quiescent current: the md gives no usable typical; the block default 50 uA assumed".into()),
            "line_reg" => notes.push("line regulation: the md gives no usable typical; the block default 0 mV/V assumed".into()),
            "load_reg" => notes.push("load regulation: the md gives no usable typical; the block default 20 mOhm output resistance assumed".into()),
            "psrr_db" => notes.push("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db".into()),
            "ilim" => notes.push("current limit: the md gives no usable typical; the block default 0.6 A assumed".into()),
            "ven" => notes.push("enable threshold: the md gives no usable typical; the block default 1.0 V assumed".into()),
            other => rest.push(other.to_string()),
        }
    }
    if !rest.is_empty() {
        notes.push(format!("no usable typical in the md (the block's own default then applies): {}", rest.join(", ")));
    }
    let mut open: Vec<&'static str> = Vec::new();
    for (k, n) in up.iter().enumerate() {
        if Some(k) != r.ro && Some(k) != r.cso {
            if let Some(what) = open_function(n) {
                if !open.contains(&what) {
                    open.push(what);
                }
            }
        }
    }
    if !open.is_empty() {
        notes.push(format!("pins left open: {}", open.join(", ")));
    }
    let (art, word) = if switch { ("a", "switched") } else if adj { ("an", "adjustable") } else if track { ("a", "tracking") } else { ("a", "fixed-output") };
    let mut detail = format!(
        "built from datasheet values ({}) for {art} {word} LDO ({variant} block): {}; pins [{}] = subckt {map:?}{extra_note}",
        doc_text(f, &used),
        figs.join("; "),
        if gadj { "EN, IN, GND, OUT, ADJ" } else if variant == "en5" { "IN, GND, EN, NC, OUT" } else { "IN, GND, OUT" }
    );
    if let (true, Some(ap)) = (adj, r.fb) {
        detail.push_str(&format!("; {} is the feedback pin", pins[ap].trim()));
    }
    if !notes.is_empty() {
        detail.push_str(&format!("; {}", notes.join("; ")));
    }

    // the short user text
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(match (adj, w.vout_hi) {
        _ if track => "output follows EN_REF".into(),
        _ if switch => "high-side switch".into(),
        (true, _) => format!("reference {} V", n3(vout)),
        (false, Some(hi)) => format!("output {} V, {} V with VSET high", n3(vout), n3(hi)),
        (false, None) => format!("output {} V", n3(vout)),
    });
    if let Some(il) = ilim {
        user.figure(format!("current limit {} A{}", n3(il), if ilim_min { " or more" } else { "" }));
    }
    if let (Some((vd, iv)), Some(_)) = (vdo, ilim) {
        user.figure(format!("dropout {}{} mV at {} A", if vdo_max { "up to " } else { "" }, n3(vd * 1e3), n3(iv)));
    }
    if let Some(q) = f.v("iq") {
        user.figure(format!("quiescent current {}", amp(q)));
    }
    if let Some((vr, _)) = w.reset {
        user.figure(format!("{} below {} V", if r.ro.is_some_and(|k| up[k] == "PG") { "power good low" } else { "reset" }, n3(vr)));
    }
    if let Some((ratio, vlim, _)) = w.cso {
        user.figure(format!("sense current 1/{} of the output current, limit at {} V", n3(ratio), n3(vlim)));
    }
    if let Some(db) = f.v("psrr_db") {
        user.figure(format!("PSRR {} dB", n3(db)));
    }
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        user.figure(format!("input {} V to {} V", n3(a), n3(b)));
    }
    if let Some(v) = f.v("ven").or_else(|| f.v("ven_min")) {
        user.figure(match (ven_min, r.en_low) {
            (true, false) => format!("on from {} V at the enable", n3(v)),
            (true, true) => format!("off from {} V at the enable", n3(v)),
            _ => format!("enable threshold {} V", n3(v)),
        });
    }
    for m in &f.missing {
        match m.as_str() {
            "vdo" => user.assumed("dropout 0.3 V"),
            "iq" => user.assumed("quiescent current 50 uA"),
            "line_reg" => user.assumed("line regulation 0 mV/V"),
            "load_reg" => user.assumed("load regulation 20 mOhm"),
            "psrr_db" => user.not_modelled("PSRR"),
            "ilim" => user.assumed("current limit 0.6 A"),
            "ven" => user.assumed("enable threshold 1.0 V"),
            _ => &mut user,
        };
    }
    for what in open {
        user.not_modelled(what);
    }
    if switch {
        // the bench has no net for a node inside the record
        r.fb = None;
    }
    Some(Built { units, nodes, r, w, user, detail })
}

/// Two significant digits: a value of our own choosing, not a figure.
fn sig2(x: f64) -> f64 {
    let e = 10f64.powf(x.abs().log10().floor() - 1.0);
    (x / e).round() * e
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles(names: &[&str]) -> Roles {
        let p = |n: &str| names.iter().position(|x| *x == n);
        Roles { n: names.len(), inp: vec![p("IN").unwrap()], out: vec![p("OUT").unwrap()], gnd: vec![p("GND").unwrap()], en: p("EN"), fb: p("FB"), ..Default::default() }
    }

    fn residual(c: &[(&'static str, f64, f64)], name: &str) -> f64 {
        c.iter().find(|x| x.0 == name).map(|x| x.1 / x.2).unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn bench_finds_a_parameter_the_block_ignores() {
        // the shape of the adjustable records before: `rout` on adj5 does nothing, so a load regulation of 10 mV over 1 A on a
        // 1.2 V reference was claimed and never happened. The old check compared the figure with itself.
        let r = roles(&["EN", "IN", "GND", "OUT", "FB"]);
        let w = Want { kind: Kind::Adj, vout: 1.2, vout_hi: None, vin: 2.7, ven: 1.0, ven_high: None, bound: (false, false), ilim: Some(2.0), vdo: Some((0.2, 1.0)), iq: Some(1e-4), line: None, load: Some((0.01, 1.0)), psrr: None, reset: None, r_ro: None, track: None, cso: None, fb_ratio: None };
        let rec = |k: &str, v: f64| {
            let mut p = json!({ "vref": 1.2, "ilim": 2.0, "vdo": 0.4, "iq": 1e-4, "ven_on": 1.0 });
            p[k] = json!(v);
            json!({ "type": "ldo", "variant": "adj5", "p": p, "pins": [0, 1, 2, 3, 4] })
        };
        let c = bench(&rec("rout", 0.01), &r, &w);
        assert!(residual(&c, "load regulation") > 3.0, "{c:?}");
        let c = bench(&rec("gm", 100.0), &r, &w);
        assert!(residual(&c, "load regulation") < 0.1, "{c:?}");
        for n in ["reference", "current limit", "dropout", "ground current", "enable threshold"] {
            assert!(residual(&c, n) < 0.6, "{n}: {c:?}");
        }
    }

    #[test]
    fn bench_finds_two_figures_that_spoil_each_other() {
        // line regulation 0.6 mV/V and PSRR 82 dB at 1 kHz: together on the direct input the output rejects 63 dB
        let r = roles(&["IN", "GND", "OUT"]);
        let w = Want { kind: Kind::Fixed, vout: 3.0, vout_hi: None, vin: 4.0, ven: 1.0, ven_high: None, bound: (false, false), ilim: Some(0.5), vdo: None, iq: Some(4e-7), line: Some((0.6e-3, 1.0, 4.5)), load: None, psrr: Some((82.0, 1e3)), reset: None, r_ro: None, track: None, cso: None, fb_ratio: None };
        let rec = |dc: u8, rdis: f64| json!({ "type": "ldo", "variant": "fixed3", "p": { "vset": 3.0, "ilim": 0.5, "iq": 4e-7, "lnr": 0.6, "vin_nom": 4, "psrr_db": 82, "psrr_fc": 33, "lnr_dc": dc, "rdis": rdis }, "pins": [0, 1, 2] });
        let c = bench(&rec(0, 1e6), &r, &w);
        assert!(residual(&c, "PSRR") > 5.0, "{c:?}");
        // and 1 Mohm at OUT on a 0.4 uA part
        assert!(residual(&c, "ground current") > 10.0, "{c:?}");
        let c = bench(&rec(1, 1e9), &r, &w);
        assert!(c.iter().all(|x| x.1 / x.2 < 0.5), "{c:?}");
    }

    #[test]
    fn the_bench_sees_a_reset_without_hysteresis() {
        // the first version of the reset output: a smooth switch, which goes up and comes down at one voltage
        let mut r = roles(&["IN", "GND", "EN", "NC", "OUT", "RO"]);
        r.ro = Some(5);
        let ldo = json!({ "type": "ldo", "variant": "en5", "p": { "vset": 5.0, "vdo": 0.3, "ilim": 0.5, "ven_on": 1.0 }, "pins": [0, 1, 2, 3, 4] });
        let old = json!({ "type": "multi", "nodes": 0, "p": {}, "units": [ldo, { "type": "vswitch", "p": { "von": -4.6, "voff": -4.7, "ron": 100, "roff": 1e9 }, "pins": [5, 1, 1, 4] }] });
        let w = Want { kind: Kind::Fixed, vout: 5.0, vout_hi: None, vin: 6.0, ven: 1.0, ven_high: None, bound: (false, false), ilim: Some(0.5), vdo: None, iq: None, line: None, load: None, psrr: None, reset: Some((4.6, Some(0.1))), r_ro: Some(3e4), track: None, cso: None, fb_ratio: None };
        let c = bench(&old, &r, &w);
        assert!(residual(&c, "reset hysteresis") > 1.0 && residual(&c, "reset pull-up") > 1.0, "{c:?}");
    }

    /// A record of the shapes with a `bsrc`, one expression replaced: the bench must see it.
    fn planted(id: &str, mpn: &str, names: &[&str], from: &str, to: &str, name: &str) {
        let pins: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let job = EquivJob { id: id.into(), mpn: mpn.into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        let x = build(&job, &pins, &upins(&pins), facts().get(id).unwrap(), 1.0).unwrap();
        let rec = json!({ "type": "multi", "nodes": x.nodes - x.r.n, "p": {}, "units": x.units });
        assert!(residual(&bench(&rec, &x.r, &x.w), name) <= 1.0, "{mpn} {name}");
        let t = rec.to_string();
        assert!(t.contains(from), "{from} in {t}");
        let c = bench(&serde_json::from_str(&t.replace(from, to)).unwrap(), &x.r, &x.w);
        assert!(residual(&c, name) > 1.0, "{mpn} {name}: {c:?}");
    }

    #[test]
    fn the_bench_sees_a_wrong_tracking_output_and_a_wrong_sense_current() {
        let trk = ["VIN", "EN_REF", "GND", "ADJ", "VOUT"];
        planted("c0778c4997a80df8", "NCV8182C", &trk, "-v(4,3)+5", "-v(4,3)+4.98", "tracking");
        let cso = ["P_IN", "P_EN", "P_GND", "P_OUT", "P_ADJ", "P_CSO"];
        planted("b0981d4204fca64f", "NCV47700", &cso, "max(v(2,3),0)*10", "max(v(2,3),0)*11", "current sense ratio");
        planted("b0981d4204fca64f", "NCV47700", &cso, "v(3,1)-2.55", "v(3,1)-2.3", "sense voltage at the limit");
    }

    #[test]
    fn the_bench_sees_a_wrong_high_side_switch() {
        let pins = ["VIN", "DE", "EN", "GND", "VOUT", "CSO", "VOUTFB", "EF"];
        let id = "790388ad245baae8";
        planted(id, "NCV47722", &pins, "v(2,1)/6", "v(2,1)/7", "output over feedback");
        planted(id, "NCV47722", &pins, "v(3,1)-2.55", "v(3,1)-2.3", "sense voltage at the limit");
        // the pass element regulates in place of being on
        planted(id, "NCV47722", &pins, "\"expr\":\"0.9\"", "\"expr\":\"1.2\"", "dropout");
    }

    #[test]
    fn a_record_the_engine_cannot_solve_is_out_of_limit() {
        let r = roles(&["IN", "GND", "OUT"]);
        let w = Want { kind: Kind::Fixed, vout: 3.0, vout_hi: None, vin: 4.0, ven: 1.0, ven_high: None, bound: (false, false), ilim: None, vdo: None, iq: None, line: None, load: None, psrr: None, reset: None, r_ro: None, track: None, cso: None, fb_ratio: None };
        let c = bench(&json!({ "type": "ldo", "variant": "nosuch", "p": {}, "pins": [0, 1, 2] }), &r, &w);
        assert!(residual(&c, "output voltage") > 5.0, "{c:?}");
    }

    /// Pins of a real part in catalogue order, from the catalogue id.
    fn real(id: &str, mpn: &str, names: &[&str]) -> EquivOut {
        let job = EquivJob { id: id.into(), mpn: mpn.into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        let pins: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        fit_ldo(&job, &pins, facts().get(id).unwrap_or_else(|| panic!("{mpn}: no facts"))).unwrap_or_else(|| panic!("{mpn}: no record"))
    }

    #[test]
    fn every_regulator_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        // all parts of tools/model-index/encrypted_figures.json, each figure measured on the finished record
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "ldo") {
            for (id, p) in g["parts"].as_object().unwrap() {
                let pins: Vec<&str> = p["pins"].as_str().unwrap().split(' ').collect();
                let o = real(id, p["mpn"].as_str().unwrap(), &pins);
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{}: {}", o.mpn, o.equiv.as_ref().unwrap());
                super::super::note_checked(id, &o, &mut bad);
            }
        }
        assert!(n >= 216, "{n} parts");
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn the_shapes_of_real_parts() {
        // enable active low: on at 0 V, off above 1.7 V, so EN is mirrored for the block
        let o = real("314746db09a39c7e", "TPS77033", &["OUT", "GND", "IN", "EN"]);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["type"], "multi");
        assert_eq!(e["units"][0]["pins"], json!([2, 1, 4, 1, 0]));
        assert_eq!(e["units"][1]["type"], "bsrc");
        // two outputs by VSET
        let o = real("39091f74b03403f2", "TPS728330180", &["OUT", "VSET", "EN", "GND", "IN", "PWPD"]);
        assert!(o.how.contains("Output 3.3 V, 1.8 V with VSET high"), "{}", o.how);
        // SENSE regulates: the block's ADJ pin sits on it
        let o = real("a480777eca689c25", "LP2989A_3P3_TRANS", &["IN", "NC", "SD_N", "SENSE", "ERROR_N", "BYPASS", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("adj5"), &json!([2, 0, 7, 6, 3])));
        assert_eq!(e["p"]["vref"], 3.3);
        assert!(o.how.contains("Not modelled: error flag"), "{}", o.how);
        // the tap divider: VTAP holds the reference, 1.235 V of 5 V
        let o = real("0d31f437b1a2d638", "LP2951_N_5P0_TRANS", &["VTAP", "FB", "IN", "SHUTDOWN", "ERROR_BAR", "SENSE", "OUT", "GND"]);
        let u = o.equiv.as_ref().unwrap()["units"].as_array().unwrap().clone();
        let r: Vec<f64> = u.iter().filter(|x| x["type"] == "res" && x["pins"].as_array().unwrap().contains(&json!(0))).map(|x| x["p"]["r"].as_f64().unwrap()).collect();
        assert_eq!(r.len(), 2);
        assert!((r[1] / (r[0] + r[1]) - 1.235 / 5.0).abs() < 1e-9, "{r:?}");
        // reset output with its 20 kohm pull-up
        let o = real("aa8f90add8fb8dc7", "NCV4299A50", &["I", "INH", "SI", "RADJ", "D", "GND", "RO", "SO", "Q"]);
        let u = o.equiv.as_ref().unwrap()["units"].as_array().unwrap().clone();
        assert!(u.iter().any(|x| x["type"] == "comparator" && x["pins"][0] == 8) && u.iter().any(|x| x["type"] == "vswitch" && x["pins"][0] == 6), "{u:?}");
        assert!(u.iter().any(|x| x["type"] == "res" && x["p"]["r"] == 2e4), "{u:?}");
        assert!(o.how.contains("reset below 4.64 V"), "{}", o.how);
        // double pins are one node
        let o = real("05d2e38d68f0c812", "TPS7A8101", &["OUT_0", "OUT_1", "FB", "GND", "EN", "NR", "IN_0", "IN_1"]);
        let u = o.equiv.as_ref().unwrap()["units"].as_array().unwrap().clone();
        assert_eq!(u[0]["pins"], json!([4, 6, 3, 0, 2]));
        assert_eq!(u.iter().filter(|x| x["type"] == "res").count(), 2);
    }
}
