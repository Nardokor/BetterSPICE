//! Live-view stand-ins for Cadence-encrypted vendor models, built from datasheet values.
//!
//! A Cadence-encrypted model cannot be measured in ngspice and is never opened, decrypted or run. Its live-view
//! record is built from the datasheet key figures of the part: `encrypted_facts.json` holds, per catalog id, one
//! number with its unit, document, page and md line (numbers only, no datasheet text). `EncryptedFamily` maps the
//! catalog pin names onto an existing engine block and sets the block's parameters from those numbers:
//!
//! * gate drivers -> `gatedrv` (half-bridge, high-side bootstrap, low-side),
//! * TVS / ESD clamps and Schottky / zener diodes -> `diode`, or a `multi` of anti-series diodes for a bilateral clamp,
//! * voltage references -> `vref` variant `shunt`, or `reg` variant `ref` (series),
//! * power MOSFETs -> `nmos` variant `power` and a `diode` from source to drain, outside the drain resistance,
//! * a tri-state buffer -> `gate` variant `tri_buf_p`,
//! * linear regulators -> `ldo` (`encrypted/ldo.rs`), whose figures are measured on the finished record in the engine,
//! * converters with the switch inside -> `buckic` or `boostic` (`encrypted/converter.rs`), measured the same way,
//! * voltage detectors with a sense and a delay pin -> two `comparator` blocks in a `multi` (`encrypted/detector.rs`).
//!
//! Every key figure is measured on the finished record in the live engine, at the datasheet's own test condition and 25 C
//! (`encrypted/bench.rs` and the benches of the regulators, converters, detectors and eFuses). A figure is never compared
//! with the number the record was built from: the first version did, and a body diode of 0.85 V came out at 1.98 V. The
//! worst residual over its family limit is
//! `err`, `limit` is 1.0 and `over_limit` is `err > 1.0`, as in the other families. A key figure the datasheet text
//! does not give is never guessed: it stays at the engine default and is named in `detail` (and in the short `how`
//! as assumed). The short `how` is the sentence the live view shows, built with [`HowText`](super::HowText) from
//! the source, up to five key figures, the assumed figures and what is not modelled; `detail` keeps the full rows,
//! limits, residuals and pin maps and is not shown to users. A part whose pin set does not map onto an engine block
//! gets no record and stays encrypted.
//!
//! The same family also builds nominal inductors for the Murata encrypted two-terminal library (`port1` / `port2`
//! pins) from the maker's inductance code in the part number: `ind` with the nominal value only, class `functional`,
//! `built_from_datasheet` false, and no ESR, ESL or DCR. A part number without an unambiguous value code (Wurth
//! optocouplers and transformer order numbers, for example) stays open.

use super::*;
use std::collections::HashMap;
use std::sync::OnceLock;

mod bench;
mod controller;
mod converter;
mod detector;
mod driver;
mod efuse;
mod ldo;
mod lowside;
mod mosfet;
mod small;
mod terminator;
mod two_lead;
use converter::fit_converter;
use ldo::fit_ldo;

#[cfg(not(test))]
const FACTS_JSON: &str = include_str!("encrypted_facts.json");

/// The facts file. The tests read it when they run, so new figures need no new build.
fn facts_json() -> std::borrow::Cow<'static, str> {
    #[cfg(not(test))]
    return FACTS_JSON.into();
    #[cfg(test)]
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/equiv_multi/encrypted_facts.json")).expect("facts file").into()
}

/// Family limits of the datasheet checks (relative residuals; the worst ratio is `err`).
const LIM_UVLO: f64 = 0.01;
const LIM_HYS: f64 = 0.10;
const LIM_DRIVE: f64 = 0.15;
const LIM_TPD: f64 = 0.15;
const LIM_DEAD: f64 = 0.15;
const LIM_VTH: f64 = 0.10;
const LIM_VOUT: f64 = 0.01;
const LIM_IREF: f64 = 0.10;
const LIM_ILIM: f64 = 0.15;
const LIM_IQ: f64 = 0.25;
const LIM_LNR: f64 = 0.10;
const LIM_VF: f64 = 0.10;
const LIM_VCLAMP: f64 = 0.10;
const LIM_VBRK: f64 = 0.10;
const LIM_CAP: f64 = 0.10;
const LIM_LEAK: f64 = 0.50;
const LIM_RDS: f64 = 0.35;
const LIM_GM: f64 = 0.35;
const LIM_VSD: f64 = 0.10;
const LIM_DELAY: f64 = 0.20;
/// Datasheet breakdown current of the TVS / ESD clamps (VBR is specified at 1 mA).
const IBRK: f64 = 1e-3;
/// Thermal voltage at 25 C, the temperature of the datasheet typicals.
const VT25: f64 = 0.025692579;

// ---------------------------------------------------------------------------------------------------- facts file

#[derive(Clone, Debug, Default)]
struct PartFacts {
    family: String,
    doc: String,
    /// page of each value key (its md line is in the JSON for audit)
    key_pages: HashMap<String, u32>,
    values: HashMap<String, f64>,
    missing: Vec<String>,
}

impl PartFacts {
    fn v(&self, key: &str) -> Option<f64> {
        self.values.get(key).copied()
    }
    fn pages(&self, keys: &[&str]) -> Vec<u32> {
        let mut p: Vec<u32> = keys.iter().filter_map(|k| self.key_pages.get(*k).copied()).collect();
        p.sort_unstable();
        p.dedup();
        p
    }
}

fn page_list(p: &[u32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let mut j = i;
        while j + 1 < p.len() && p[j + 1] == p[j] + 1 {
            j += 1;
        }
        if j == i {
            out.push(format!("{}", p[i]));
        } else if j == i + 1 {
            out.push(format!("{}, {}", p[i], p[j]));
        } else {
            out.push(format!("{}-{}", p[i], p[j]));
        }
        i = j + 1;
    }
    out.join(", ")
}

fn facts() -> &'static HashMap<String, PartFacts> {
    static FACTS: OnceLock<HashMap<String, PartFacts>> = OnceLock::new();
    FACTS.get_or_init(|| {
        let mut map = HashMap::new();
        let Ok(v) = serde_json::from_str::<Value>(&facts_json()) else { return map };
        let Some(parts) = v.get("parts").and_then(|p| p.as_object()) else { return map };
        for (id, p) in parts {
            let mut values = HashMap::new();
            let mut key_pages = HashMap::new();
            if let Some(vs) = p.get("values").and_then(|x| x.as_object()) {
                for (k, x) in vs {
                    if let Some(n) = x.get("v").and_then(|n| n.as_f64()) {
                        values.insert(k.clone(), n);
                    }
                    if let Some(pg) = x.get("page").and_then(|n| n.as_u64()) {
                        key_pages.insert(k.clone(), pg as u32);
                    }
                }
            }
            let missing = p
                .get("missing")
                .and_then(|m| m.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            map.insert(
                id.clone(),
                PartFacts {
                    family: p.get("family").and_then(|x| x.as_str()).unwrap_or("").into(),
                    doc: p.get("doc").and_then(|x| x.as_str()).unwrap_or("").into(),
                    key_pages,
                    values,
                    missing,
                },
            );
        }
        map
    })
}

// ---------------------------------------------------------------------------------------------------- helpers

/// A figure for the text: three or four significant digits, trailing zeros trimmed (8.9, 0.0198, 155, 2.5).
fn n3(x: f64) -> String {
    let a = x.abs();
    let s = if a == 0.0 {
        "0".to_string()
    } else if a >= 100.0 {
        format!("{x:.1}")
    } else if a >= 1.0 {
        format!("{x:.3}")
    } else {
        format!("{x:.4}")
    };
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" {
        "0".to_string()
    } else {
        t.to_string()
    }
}

/// A voltage for the short user text: millivolts below 1 V (`50 mV`, `800 mV`), volts from 1 V (`1.8 V`).
fn mv(v: f64) -> String {
    if v.abs() < 1.0 {
        format!("{} mV", n3(v * 1e3))
    } else {
        format!("{} V", n3(v))
    }
}

/// A current for the short user text: A from 1 A, mA from 1 mA, uA from 1 uA, nA below (`1.16 A`, `1.9 mA`, `180 uA`,
/// `420 nA`).
fn amp(a: f64) -> String {
    let x = a.abs();
    if x >= 1.0 {
        format!("{} A", n3(a))
    } else if x >= 1e-3 {
        format!("{} mA", n3(a * 1e3))
    } else if x >= 1e-6 {
        format!("{} uA", n3(a * 1e6))
    } else {
        format!("{} nA", n3(a * 1e9))
    }
}

/// A time for the short user text: ms from 1 ms, microseconds below (`495 us`, `1 ms`).
fn dur(t: f64) -> String {
    if t.abs() >= 1e-3 {
        format!("{} ms", n3(t * 1e3))
    } else {
        format!("{} us", n3(t * 1e6))
    }
}

/// A resistance for the short user text: mOhm below 1 ohm, ohm from 1 ohm (`23 mOhm`, `5 ohm`).
fn ohm(r: f64) -> String {
    if r.abs() >= 1.0 {
        format!("{} ohm", n3(r))
    } else {
        format!("{} mOhm", n3(r * 1e3))
    }
}

/// A datasheet limit is no typical value: the record gets a value this far inside it, and the check is one-sided.
const INSIDE: f64 = 0.95;
/// Resolution of a one-sided check.
const LIM_BOUND: f64 = 0.005;

/// How far `got` lies above a datasheet maximum; 0 inside it.
fn at_most(got: f64, max: f64) -> f64 {
    (got / max - 1.0).max(0.0)
}

/// How far `got` lies below a datasheet minimum; 0 inside it.
fn at_least(got: f64, min: f64) -> f64 {
    (1.0 - got / min).max(0.0)
}

/// A relative residual between the record's value and a datasheet figure.
fn rel(used: f64, ds: f64) -> f64 {
    if ds.abs() > 0.0 {
        ((used - ds) / ds).abs()
    } else {
        0.0
    }
}

/// Adds a line to `bad` when a real part is out of its limit, or when `encrypted/checked.json` names another number of
/// checked figures or a lower error ceiling: a figure that drops out of the list is seen.
#[cfg(test)]
fn note_checked(id: &str, o: &EquivOut, bad: &mut Vec<String>) {
    static WANT: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let want = WANT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/equiv_multi/encrypted/checked.json");
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
    });
    let last = o.detail.rsplit("; ").next().unwrap_or("");
    let n = last.rsplit(", ").next().and_then(|t| t.split(' ').next()).and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    println!("CHECKED {id} {} {n} {:.4}", o.mpn, o.err);
    let w = &want[id];
    if o.over_limit || w[0].as_u64() != Some(n) || !w[1].as_f64().is_some_and(|top| o.err <= top) {
        bad.push(format!("{} {id}: err {:.4}, {last}; expected {w}", o.mpn, o.err));
    }
}

/// A user text longer than its box, or with a bracket.
#[cfg(test)]
fn note_text(o: &EquivOut, bad: &mut Vec<String>) {
    if o.how.chars().count() > 240 || o.how.contains('(') {
        bad.push(format!("{} text: {}", o.mpn, o.how));
    }
}

/// Worst residual over the family limits: (worst ratio, worst residual, its figure, that figure's limit, count).
fn worst(checks: &[(&'static str, f64, f64)]) -> (f64, f64, &'static str, f64, usize) {
    let mut w = (0.0f64, 0.0f64, "", 0.0f64);
    for (name, r, lim) in checks {
        let ratio = if *lim > 0.0 { r.abs() / lim } else { 0.0 };
        if ratio > w.0 || (ratio == w.0 && r.abs() > w.1) {
            w = (ratio, r.abs(), name, *lim);
        }
    }
    (w.0, w.1, w.2, w.3, checks.len())
}

fn check_text(checks: &[(&'static str, f64, f64)]) -> String {
    let (ratio, r, name, lim, n) = worst(checks);
    let many = format!("{n} figure{} checked", if n == 1 { "" } else { "s" });
    if n == 0 {
        "no key figure to compare".into()
    } else if r <= 1e-12 {
        format!("residual 0, {many}")
    } else if r >= 1e-4 {
        format!("worst residual {:.2} % on the {} (limit {} % = {:.0} % of the limit), {many}", r * 100.0, name, n3(lim * 100.0), ratio * 100.0)
    } else {
        format!("worst residual {:.0} ppm on the {} (limit {} % = {:.1} % of the limit), {many}", r * 1e6, name, n3(lim * 100.0), ratio * 100.0)
    }
}

/// A figure the md does not give as a usable typical, named in `detail` (never guessed, never silently defaulted). For
/// a figure that has an engine default the caller names the default instead (see `defaults_text`).
fn missing_text(missing: &[String]) -> String {
    if missing.is_empty() {
        String::new()
    } else {
        format!("; no usable typical in the md (the block's own default then applies): {}", missing.join(", "))
    }
}

/// Name the engine default assumed for each missing figure that has one (no silent default on a headline figure such
/// as a UVLO, threshold, output voltage, current limit, quiescent current or delay); the remaining missing keys are
/// listed as figures with no usable typical. `defs`: (fact key, what it is, the engine default text).
fn defaults_text(missing: &[String], defs: &[(&str, &str, &str)]) -> String {
    let mut notes: Vec<String> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for m in missing {
        if let Some((_, label, dflt)) = defs.iter().find(|(k, _, _)| *k == m.as_str()) {
            notes.push(format!("{label}: the md gives no usable typical; the block default {dflt} assumed"));
        } else {
            rest.push(m.clone());
        }
    }
    if !rest.is_empty() {
        notes.push(format!("no usable typical in the md (the block's own default then applies): {}", rest.join(", ")));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!("; {}", notes.join("; "))
    }
}

fn doc_text(f: &PartFacts, keys: &[&str]) -> String {
    let pages = f.pages(keys);
    if pages.is_empty() {
        f.doc.clone()
    } else {
        format!("{} p. {}", f.doc, page_list(&pages))
    }
}

fn is_nc(name: &str) -> bool {
    let n = name.trim().to_ascii_uppercase();
    n == "NC" || n == "N.C." || n == "N/C" || (n.starts_with("NC") && n[2..].chars().all(|c| c.is_ascii_digit() || c == '_'))
}

fn upins(pins: &[String]) -> Vec<String> {
    pins.iter().map(|p| p.trim().to_ascii_uppercase()).collect()
}

fn find_named(up: &[String], names: &[&str]) -> Option<usize> {
    let hits: Vec<usize> = up.iter().enumerate().filter(|(_, n)| names.iter().any(|a| a.eq_ignore_ascii_case(n))).map(|(i, _)| i).collect();
    if hits.len() == 1 {
        Some(hits[0])
    } else {
        None
    }
}

/// Build the record from a residual/limit check list: `detail` is the full long text (with the residual appended),
/// `user` builds the short sentence the live view shows (`how`).
fn make(job: &EquivJob, family: &str, equiv: Value, checks: &[(&'static str, f64, f64)], user: HowText, mut detail: String, built_from_datasheet: bool) -> EquivOut {
    let (ratio, r, _name, _lim, _n) = worst(checks);
    // a residual under 1e-12 is floating-point noise on a figure that matches exactly: report err 0
    let ratio = if r <= 1e-12 { 0.0 } else { ratio };
    let over = ratio > 1.0 + 1e-9;
    #[cfg(test)]
    for (n, x, lim) in checks.iter().filter(|c| built_from_datasheet && c.1.abs() > c.2) {
        println!("OVER {} {n}: {x:.4} of {lim}", job.mpn);
    }
    detail.push_str("; ");
    detail.push_str(&check_text(checks));
    let how = user.how();
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: family.into(),
        equiv: Some(equiv),
        err: if built_from_datasheet { ratio } else { 0.0 },
        max: if built_from_datasheet { ratio } else { 0.0 },
        band: (0.0, 0.0),
        limit: if built_from_datasheet { 1.0 } else { 0.0 },
        over_limit: built_from_datasheet && over,
        built_from_datasheet,
        how,
        detail,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------------- gate drivers

const GD_ALIASES: &[(&str, &[&str])] = &[
    ("HIN", &["HIN", "HI", "INH", "IN_H", "HIN+", "PWMH"]),
    ("LIN", &["LIN", "LI", "INL", "IN_L", "LIN+", "PWML"]),
    ("IN", &["IN", "IN+", "INA", "INPUT", "PWM"]),
    ("VDD", &["VDD", "VCC", "VDDA"]),
    ("GND", &["GND", "VSS", "COM", "PGND", "AGND", "VEE", "0"]),
    ("HO", &["HO", "HG", "HDRV", "DH", "GH", "UG", "TG"]),
    ("HS", &["HS", "VS", "SW", "PH", "LX"]),
    ("LO", &["LO", "LG", "LDRV", "DL", "GL", "BG"]),
    ("VB", &["VB", "HB", "BST", "BOOT", "BOOST", "CB"]),
    ("OUT", &["OUT", "OUTA", "OUTPUT", "DRV", "GATE"]),
];
/// Pins a gate-driver record may leave open (extra inputs, shutdown, dead-time resistor, pad)
const GD_EXTRA: &[&str] = &["IN-", "INB", "IN_B", "IN_REF", "PILOT", "CTRL", "DTC", "VD", "EN", "ENB", "NSHDN", "RDT", "RT", "SKIP_N", "PWRPAD", "PAD", "EP", "DAP"];

fn pick_roles(up: &[String], roles: &[&str]) -> Option<(Vec<usize>, Vec<usize>)> {
    fn alias(role: &str) -> &'static [&'static str] {
        GD_ALIASES.iter().find(|(r, _)| *r == role).map(|(_, a)| *a).unwrap_or(&[])
    }
    let mut map = Vec::with_capacity(roles.len());
    for role in roles {
        let al = alias(role);
        let hits: Vec<usize> = up.iter().enumerate().filter(|(_, n)| al.contains(&n.as_str())).map(|(i, _)| i).collect();
        if hits.len() != 1 {
            return None;
        }
        map.push(hits[0]);
    }
    if map.iter().enumerate().any(|(i, a)| map[i + 1..].contains(a)) {
        return None; // a pin claimed by two roles (e.g. a single IN on a half bridge)
    }
    let mut extra = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if map.contains(&i) || is_nc(n) || GD_EXTRA.contains(&n.as_str()) {
            continue;
        }
        extra.push(i);
    }
    if !extra.is_empty() {
        return None;
    }
    let mapped: Vec<usize> = (0..up.len()).filter(|i| !map.contains(i) && !is_nc(&up[*i])).collect();
    Some((map, mapped))
}

const GD_HALF: &[&str] = &["HIN", "LIN", "VDD", "GND", "HO", "HS", "LO", "VB"];
const GD_HIGH: &[&str] = &["IN", "VDD", "GND", "HO", "HS", "VB"];
const GD_LOW: &[&str] = &["IN", "VDD", "GND", "OUT"];
/// Input hysteresis of a driver whose datasheet gives a threshold and no hysteresis (V).
const GD_VHYS: f64 = 0.1;
/// Level the block reads for a threshold that follows the supply (V).
const GD_LEVEL: f64 = 2.5;

fn fit_gatedrv(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let (variant, roles, map, extra): (&'static str, &'static [&'static str], Vec<usize>, Vec<usize>) =
        [("half_bridge", GD_HALF), ("high_boot", GD_HIGH), ("low", GD_LOW)]
            .into_iter()
            .find_map(|(v, roles)| pick_roles(&up, roles).map(|(m, e)| (v, roles, m, e)))?;

    // The block switches half a hysteresis above and below `vth`; the datasheets give the rising threshold. Its output is
    // 10 V / current behind the rail; the datasheets measure the peak current at their own supply. Its edges reach 10 % of
    // the output 0.98 ns after the delay.
    let mut w = bench::Driver { vdd: f.v("vdd_test").unwrap_or(12.0), half: f.v("drv_frac"), c: f.v("drv_c"), interlock: variant == "half_bridge" && f.v("interlock").is_some_and(|x| x > 0.5), ..Default::default() };
    let mut p = Map::new();
    let mut figs: Vec<String> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut fig = |key: &'static str, label: &str, unit: &str| -> Option<f64> {
        let v = f.v(key)?;
        figs.push(format!("{label} {} {unit}", n3(v)));
        used.push(key);
        Some(v)
    };
    w.uv = fig("vdd_uvlo", "VDD UVLO", "V");
    w.uv_hys = fig("vdd_hys", "VDD hysteresis", "V");
    if w.uv.is_some() {
        w.uv_off = fig("vdd_off", "VDD turn-off", "V");
    }
    if variant != "low" {
        w.vb_uv = fig("vb_uvlo", "HB UVLO", "V");
    }
    w.vth = fig("vth", "input threshold", "V");
    // a threshold that follows the supply: the guaranteed high level as a fraction of VDD
    let part_vdd = if w.vth.is_none() { fig("vth_vdd", "input threshold (high-level minimum)", "x VDD") } else { None };
    w.vth = w.vth.or(part_vdd.map(|x| x * w.vdd));
    w.vth_limit = part_vdd.is_some();
    w.vhys = fig("vhys", "input hysteresis", "V");
    w.src = fig("src_a", "source current", "A");
    w.snk = fig("snk_a", "sink current", "A");
    w.tpd = fig("tpd", "propagation delay", "ns").map(|x| x * 1e-9);
    w.tpd_off = w.tpd.and(fig("tpd_off", "turn-off delay", "ns")).map(|x| x * 1e-9);
    if variant == "half_bridge" {
        w.dt = fig("deadtime", "dead time", "ns").map(|x| x * 1e-9);
    }
    for (key, v) in [("vdd_uvlo", w.uv), ("vdd_hys", w.uv_hys), ("vb_uvlo", w.vb_uv), ("dt_min", w.dt)] {
        if let Some(v) = v {
            p.insert(key.into(), json!(v));
        }
    }
    if let Some(v) = w.vth {
        let h = w.vhys.unwrap_or(GD_VHYS);
        p.insert("vth".into(), json!(if part_vdd.is_some() { GD_LEVEL } else { v } - 0.5 * h));
        p.insert("vhys".into(), json!(h));
    } else if let Some(h) = w.vhys {
        p.insert("vhys".into(), json!(h));
    }
    for (key, v) in [("tpd", w.tpd), ("tpd_off", w.tpd_off)] {
        if let Some(v) = v {
            p.insert(key.into(), json!((v - 0.98e-9).max(0.0)));
        }
    }
    if w.interlock {
        p.insert("interlock".into(), json!(1));
    }
    let n = up.len();
    let record = |p: &Map<String, Value>| -> Value {
        let mut m = map.clone();
        let Some(x) = part_vdd else { return json!({ "type": "gatedrv", "variant": variant, "p": p, "pins": m }) };
        // the block switches at a fixed level: it reads the input less the moving threshold
        let (vdd, gnd) = (map[roles.iter().position(|r| *r == "VDD").unwrap()], map[roles.iter().position(|r| *r == "GND").unwrap()]);
        let mut units = Vec::new();
        for (k, _) in roles.iter().enumerate().filter(|(_, r)| r.ends_with("IN")) {
            let node = n + units.len() / 2;
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)-{}*v(3,1)+{GD_LEVEL}", INSIDE * x) }, "pins": [node, gnd, map[k], vdd] }));
            units.push(json!({ "type": "res", "p": { "r": 1e6 }, "pins": [map[k], gnd] }));
            m[k] = node;
        }
        let nodes = units.len() / 2;
        units.insert(0, json!({ "type": "gatedrv", "variant": variant, "p": p, "pins": m }));
        json!({ "type": "multi", "nodes": nodes, "p": {}, "units": units })
    };
    for (key, v, high) in [("src_a", w.src, true), ("snk_a", w.snk, false)] {
        let Some(want) = v else { continue };
        let mut x = want * 10.0 / (w.vdd * w.half.unwrap_or(1.0));
        if w.c.is_some() {
            // into a capacitor the peak stays below the current of the held output
            for _ in 0..3 {
                p.insert(key.into(), json!(x));
                x *= bench::driver_peak(&record(&p), n, variant, &map, &w, high).map_or(1.0, |g| (want / g).clamp(0.2, 5.0));
            }
        }
        p.insert(key.into(), json!(x));
    }
    let equiv = record(&p);
    let checks = bench::driver(&equiv, n, variant, &map, &w);
    let missing: Vec<String> = f.missing.iter().filter(|m| !(part_vdd.is_some() && *m == "vth")).cloned().collect();
    let mut detail = format!(
        "built from datasheet values ({}) for a {variant} gate driver: {}; pins [{}] = subckt {map:?}",
        doc_text(f, &used),
        figs.join(", "),
        roles.join(", ")
    );
    if !extra.is_empty() {
        let names: Vec<String> = extra.iter().map(|i| format!("{} (pin {})", up[*i], i)).collect();
        detail.push_str(&format!("; not modelled, left open: {}", names.join(", ")));
        if variant == "low" && extra.iter().any(|i| up[*i] == "IN-") {
            detail.push_str("; tie IN- to GND for the single-ended input");
        }
    }
    // a figure the md does not give stays at the engine default and the record names that default
    let defs: &[(&str, &str, &str, &str)] = &[
        ("vdd_uvlo", "VDD UVLO threshold", "VDD UVLO", "4.5 V"),
        ("vdd_hys", "VDD UVLO hysteresis", "VDD hysteresis", "0.3 V"),
        ("vb_uvlo", "HB UVLO threshold", "HB UVLO", "4.2 V"),
        ("vth", "input threshold", "input threshold", "1.65 V"),
        ("vhys", "input hysteresis", "input hysteresis", if w.vth.is_some() { "0.1 V" } else { "0.8 V" }),
        ("src_a", "source current", "source current", "2 A"),
        ("snk_a", "sink current", "sink current", "3 A"),
        ("tpd", "propagation delay", "delay", "20 ns"),
        ("deadtime", "dead time", "dead time", "0 s"),
    ];
    detail.push_str(&defaults_text(&missing, &defs.iter().map(|(k, label, _, d)| (*k, *label, *d)).collect::<Vec<_>>()));
    // the short user text: source of the values, at most five key figures, assumed figures, what is not modelled
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    if let Some(v) = f.v("vth") {
        user.figure(format!("threshold {} V", n3(v)));
    }
    if let Some(x) = part_vdd {
        user.figure(format!("input high from {} x VDD", n3(x)));
    }
    if let Some(v) = f.v("vhys") {
        user.figure(format!("hysteresis {}", mv(v)));
    }
    if let Some(v) = f.v("tpd") {
        user.figure(match f.v("tpd_off") {
            Some(o) => format!("delay {} ns on, {} ns off", n3(v), n3(o)),
            None => format!("delay {} ns", n3(v)),
        });
    }
    if variant != "low" {
        if let Some(v) = f.v("deadtime") {
            user.figure(format!("dead time {} ns", n3(v)));
        }
    }
    if let Some(v) = f.v("vdd_uvlo") {
        user.figure(format!("VDD UVLO {} V", n3(v)));
    }
    if let Some(v) = f.v("src_a") {
        user.figure(format!("source current {} A", n3(v)));
    }
    if let Some(v) = f.v("snk_a") {
        user.figure(format!("sink current {} A", n3(v)));
    }
    for (key, _, label, value) in defs {
        if missing.iter().any(|m| m == key) {
            // the long text keeps the engine default "0 s"; the short user text reads "0 ns" like the dead-time figure
            let shown = if *key == "deadtime" { "0 ns" } else { value };
            let mut s = format!("{label} {shown}");
            if *key == "vth" {
                s.push_str(", the datasheet gives no threshold");
            }
            user.assumed(s);
        }
    }
    if !extra.is_empty() {
        let mut s = extra.iter().map(|i| up[*i].clone()).collect::<Vec<_>>().join(", ");
        if variant == "low" && extra.iter().any(|i| up[*i] == "IN-") {
            s.push_str(", tie it to GND for a single-ended input");
        }
        user.not_modelled(s);
    }
    Some(make(job, "datasheet-gatedrv", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- diodes

fn diode_equiv(p: Value, pins: Vec<usize>) -> Value {
    json!({ "type": "diode", "p": p, "pins": pins })
}

fn fit_diode(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let n = up.len();
    let a = find_named(&up, &["A", "ANODE"]);
    let k = find_named(&up, &["K", "CATHODE"]);
    let mut used: Vec<&'static str> = Vec::new();

    // ---- Schottky / zener with named anode and cathode: VRRM, VF points, CJ
    if let (Some(a), Some(k)) = (a, k) {
        let vrr = f.v("vrr");
        let vf = f.v("vf")?;
        let i1 = f.v("if")?;
        let mut pts: Vec<(f64, f64, &'static str)> = vec![(i1, vf, "if")];
        if let (Some(i2), Some(v2)) = (f.v("if2"), f.v("vf2")) {
            pts.push((i2, v2, "if2"));
        }
        if let (Some(i3), Some(v3)) = (f.v("if3"), f.v("vf3")) {
            pts.push((i3, v3, "if3"));
        }
        pts.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let (ilo, vlo, _) = pts[0];
        let (ihi, vhi, _) = *pts.last().unwrap();
        let (is, rs) = if ihi > ilo * 1.001 {
            // two VF points: rs from the slope, IS from the low point (ideal factor 1, the engine's default)
            let rs = ((vhi - vlo) - VT25 * (ihi / ilo).ln()) / (ihi - ilo);
            let rs = rs.max(0.0);
            let is = ilo / ((vlo - ilo * rs) / VT25).exp();
            (is, rs)
        } else {
            // one VF point only: IS from it, RS left at the engine default 0 and reported missing
            (ilo / (vlo / VT25).exp(), 0.0)
        };
        if !(is.is_finite() && is > 0.0 && rs.is_finite() && rs >= 0.0) {
            return None;
        }
        let mut p = Map::new();
        p.insert("is".into(), json!(is));
        p.insert("n".into(), json!(1.0));
        p.insert("rs".into(), json!(rs));
        if let Some(v) = vrr {
            // a rating: the diode blocks at least this much
            p.insert("bv".into(), json!(v / INSIDE));
        }
        if let Some(c) = f.v("cj") {
            p.insert("cj0".into(), json!(c * 1e-12));
        }
        for &(_, _, name) in &pts {
            used.push(name);
        }
        if vrr.is_some() {
            used.push("vrr");
        }
        if f.v("cj").is_some() {
            used.push("cj");
        }
        p.insert("tnom".into(), json!(25));
        let equiv = diode_equiv(Value::Object(p), vec![a, k]);
        let rows: Vec<(f64, f64)> = pts.iter().map(|&(i, v, _)| (i, v)).collect();
        let checks = bench::diode(&equiv, a, k, n, &rows, vrr, f.v("cj").map(|c| c * 1e-12));
        let mut figs = format!("VRRM {} V, VF {} V at {} A", n3(vrr.unwrap_or(0.0)), n3(vf), n3(i1));
        if pts.len() > 1 {
            figs.push_str(&format!(" and {} V at {} A", n3(vhi), n3(ihi)));
        }
        if let Some(c) = f.v("cj") {
            figs.push_str(&format!(", CJ {} pF", n3(c)));
        }
        let mut detail = format!(
            "built from datasheet values ({}) for a diode: {figs}; diode IS {}, N 1 (ideal factor, not in the datasheet), RS {}",
            doc_text(f, &used),
            n3(is),
            n3(rs)
        );
        detail.push_str(&missing_text(&f.missing));
        if f.v("if2").is_none() && f.v("if3").is_none() {
            detail.push_str("; RS not determined (single VF point), left at 0");
        }
        let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
        if let Some(v) = vrr {
            user.figure(format!("reverse voltage {} V", n3(v)));
        }
        for (idx, &(i, v, _)) in pts.iter().enumerate() {
            if idx == 0 {
                user.figure(format!("forward drop {} V at {} A", n3(v), n3(i)));
            } else {
                user.figure(format!("{} V at {} A", n3(v), n3(i)));
            }
        }
        if f.v("cj").is_none() {
            user.assumed("capacitance 0");
        }
        if pts.len() == 1 {
            user.assumed("series resistance 0");
        }
        return Some(make(job, "datasheet-diode", equiv, &checks, user, detail, true));
    }

    // ---- TVS / ESD clamp: IN/GND pairs (or IO1/IO2 for a 2-pin bidirectional ESD diode)
    let ins: Vec<usize> = up.iter().enumerate().filter(|(_, s)| s.starts_with("IN") && !s.starts_with("INT")).map(|(i, _)| i).collect();
    let gnds: Vec<usize> = up.iter().enumerate().filter(|(_, s)| s.starts_with("GND")).map(|(i, _)| i).collect();
    let pairs: Vec<(usize, usize)> = if !ins.is_empty() && ins.len() == gnds.len() {
        ins.iter().copied().zip(gnds.iter().copied()).collect()
    } else if n == 2 && up.iter().all(|s| s.starts_with("IO")) {
        vec![(0, 1)]
    } else {
        return None;
    };
    let bidir = f.v("bidirectional").unwrap_or(0.0) > 0.5;
    let vbr = f.v("vbr")?;
    let vclamp = f.v("vclamp")?;
    let ipp = f.v("ipp")?;
    let cj = f.v("cj")?;
    let leak = f.v("leak_nA").filter(|x| *x > 0.0);
    let want = bench::Clamp { vbr, vclamp, ipp, cj: cj * 1e-12, cj_v: f.v("cj_v").unwrap_or(0.0), leak: f.v("vrwm").zip(leak).map(|(v, l)| (v, l * 1e-9)), bidir };
    used.extend(["vbr", "vclamp", "ipp", "cj"]);
    if want.leak.is_some() {
        used.push("leak_nA");
    }
    // pins of one node are one clamp: the first pair carries it, the others are tied to their first pin
    let (hot, cold): (Vec<usize>, Vec<usize>) = pairs.iter().copied().unzip();
    let record = |bv: f64, rs: f64, cj0: f64, is: f64| -> Value {
        let p = json!({ "bv": bv, "ibv": IBRK, "rs": rs, "cj0": cj0, "is": is, "tnom": 25 });
        let mut units: Vec<Value> = if bidir {
            vec![json!({ "type": "diode", "p": p, "pins": [n, hot[0]] }), json!({ "type": "diode", "p": p, "pins": [n, cold[0]] })]
        } else {
            vec![json!({ "type": "diode", "p": p, "pins": [cold[0], hot[0]] })]
        };
        for g in [&hot, &cold] {
            units.extend(g[1..].iter().map(|k| json!({ "type": "res", "p": { "r": 1e-5 }, "pins": [g[0], k] })));
        }
        if units.len() == 1 {
            return units.remove(0);
        }
        json!({ "type": "multi", "nodes": usize::from(bidir), "p": {}, "units": units })
    };
    // The breakdown, the clamp voltage, the capacitance and the leakage depend on each other in the finished part (the
    // forward drop of the second diode, the bias of the junction): measure, correct, repeat.
    let (mut bv, mut rs, mut cj0, mut is) = (vbr, ((vclamp - vbr) / ipp).max(0.0), if bidir { 2.0 * want.cj } else { want.cj }, want.leak.map_or(1e-14, |l| l.1));
    for _ in 0..5 {
        let [b, c, q, l] = bench::clamp_response(&record(bv, rs, cj0, is), n, &hot, &cold, &want);
        let (Some(b), Some(c), Some(q)) = (b, c, q) else { break };
        let db = vbr - b;
        bv += db;
        rs = (rs + (vclamp - c - db) / ipp / if bidir { 2.0 } else { 1.0 }).max(0.0);
        cj0 *= (want.cj / q).clamp(0.2, 5.0);
        if let (Some(l), Some((_, i))) = (l, want.leak) {
            is *= (i / l).clamp(0.2, 5.0);
        }
    }
    let equiv = record(bv, rs, cj0, is);
    let checks = bench::clamp(&equiv, n, &hot, &cold, &want);
    let mut figs = format!(
        "VBR {} V at 1 mA, VCLAMP {} V at {} A, CJ {} pF{}",
        n3(vbr),
        n3(vclamp),
        n3(ipp),
        n3(cj),
        f.v("vrwm").map(|v| format!(", standoff {} V", n3(v))).unwrap_or_default()
    );
    if let Some(l) = leak {
        figs.push_str(&format!(", leakage {} nA", n3(l)));
    }
    let shape = if bidir {
        format!("bidirectional clamp, one anti-series pair, {} IN/GND pin pair{}", pairs.len(), if pairs.len() == 1 { "" } else { "s" })
    } else if pairs.len() == 1 {
        "unidirectional clamp, 1 IN/GND pin pair".to_string()
    } else {
        format!("unidirectional clamp, {} IN/GND pin pairs", pairs.len())
    };
    let mut detail = format!("built from datasheet values ({}) for a {shape}: {figs}; BV {}, RS {}, CJ0 {} pF", doc_text(f, &used), n3(bv), n3(rs), n3(cj0 * 1e12));
    detail.push_str(&missing_text(&f.missing));
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(if bidir { "bidirectional" } else { "unidirectional" });
    user.figure(format!("breakdown {} V", n3(vbr)));
    user.figure(format!("clamp {} V at {} A", n3(vclamp), n3(ipp)));
    user.figure(format!("capacitance {} pF", n3(cj)));
    if let Some(v) = f.v("vrwm") {
        user.figure(format!("standoff {} V", n3(v)));
    }
    if let Some(m) = f.missing.first() {
        user.assumed(format!("{m}: the datasheet gives none"));
    }
    Some(make(job, "datasheet-diode", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- references

fn fit_reference(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let mut used: Vec<&'static str> = Vec::new();
    // engine defaults of the vref / reg ref blocks for a figure the md does not give
    let ref_missing = |missing: &[String]| -> String {
        defaults_text(missing, &[("iq", "quiescent current", "1 mA"), ("lnr", "line regulation", "0 mV/V"), ("rout", "output impedance", "50 mOhm"), ("ilim", "short-circuit current", "1 A")])
    };
    // ---- shunt: cathode / anode
    if let (Some(k), Some(a)) = (find_named(&up, &["CATHODE", "K"]), find_named(&up, &["ANODE", "A"])) {
        let v = f.v("vref")?;
        let r = f.v("rout");
        let mut p = Map::new();
        p.insert("v".into(), json!(v));
        used.push("vref");
        if let Some(r) = r {
            p.insert("zka".into(), json!(r));
            used.push("rout");
        }
        // the reference pin on the cathode: a fixed shunt reference, it only sinks
        let equiv = json!({ "type": "vref", "variant": "shunt", "p": Value::Object(p), "pins": [k, a, k] });
        let checks = bench::shunt(&equiv, up.len(), k, a, v, f.v("iz").unwrap_or(1e-3), r.map(|r| (r, f.v("zz_i").unwrap_or(1e-3))));
        let mut detail = format!(
            "built from datasheet values ({}) for a shunt reference: VZ {} V{}",
            doc_text(f, &used),
            n3(v),
            r.map(|r| format!(", dynamic impedance {} ohm", n3(r))).unwrap_or_default()
        );
        detail.push_str(&ref_missing(&f.missing));
        let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
        user.figure(format!("reference {} V", n3(v)));
        if let Some(r) = r {
            user.figure(format!("dynamic impedance {} ohm", n3(r)));
        }
        for (key, label, value) in [("iq", "quiescent current", "1 mA"), ("lnr", "line regulation", "0 mV/V"), ("rout", "output impedance", "50 mOhm"), ("ilim", "short-circuit current", "1 A")] {
            if f.missing.iter().any(|m| m == key) {
                user.assumed(format!("{label} {value}"));
            }
        }
        return Some(make(job, "datasheet-reference", equiv, &checks, user, detail, true));
    }
    // ---- series: input, force output, force ground (sense, enable, SS and FILT pins are not modelled)
    let inp = find_named(&up, &["VIN", "IN", "INPUT"]).or_else(|| up.iter().position(|n| n == "VIN"))?;
    let outp = find_named(&up, &["OUT_F", "OUT"]).or_else(|| find_named(&up, &["OUT_S"]))?;
    let gndp = find_named(&up, &["GND_F", "GND"]).or_else(|| find_named(&up, &["GND_S"]))?;
    let v = f.v("vref")?;
    let mut p = Map::new();
    p.insert("vset".into(), json!(v));
    used.push("vref");
    let mut figs = format!("VOUT {} V", n3(v));
    if let Some(r) = f.v("rout") {
        p.insert("rout".into(), json!(r));
        used.push("rout");
        figs.push_str(&format!(", output impedance {} ohm", n3(r)));
    }
    if let Some(il) = f.v("ilim") {
        p.insert("ilim".into(), json!(il));
        used.push("ilim");
        figs.push_str(&format!(", short-circuit current {} mA", n3(il * 1e3)));
    }
    if let Some(iq) = f.v("iq") {
        p.insert("iq".into(), json!(iq));
        used.push("iq");
        figs.push_str(&format!(", ground current {} mA", n3(iq * 1e3)));
    }
    if let Some(lnr) = f.v("lnr") {
        // engine `lnr` is in mV/V absolute (multiplied by 1e-3 in the Reg block); the datasheet gives ppm/V of VOUT
        let par = lnr * v * 1e3;
        p.insert("lnr".into(), json!(par));
        used.push("lnr");
        figs.push_str(&format!(", line regulation {} ppm/V", n3(lnr * 1e6)));
    }
    let mut unmodelled: Vec<String> = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if i == inp || i == outp || i == gndp || is_nc(n) {
            continue;
        }
        if n.starts_with("OUT_") || n.starts_with("GND_") || n == "EN" || n == "SS" || n == "FILT" {
            unmodelled.push(n.clone());
        }
    }
    let equiv = json!({ "type": "reg", "variant": "ref", "p": Value::Object(p), "pins": [inp, outp, gndp] });
    let vin = f.v("vin_nom").unwrap_or(v + 1.0);
    let want = bench::Series {
        vin,
        vout: v,
        rout: f.v("rout").map(|r| (r, f.v("rout_i").unwrap_or(1e-3))),
        ilim: f.v("ilim"),
        iq: f.v("iq"),
        lnr: f.v("lnr").map(|x| (x, v + f.v("lnr_head").unwrap_or(0.5), f.v("lnr_hi").unwrap_or(v + 2.0))),
    };
    let checks = bench::series(&equiv, up.len(), [inp, outp, gndp], &want);
    let mut detail = format!(
        "built from datasheet values ({}) for a series reference (reg ref block, force pins driven): {figs}; pins [VIN, OUT_F, GND_F] = subckt {inp},{outp},{gndp}",
        doc_text(f, &used)
    );
    if !unmodelled.is_empty() {
        detail.push_str(&format!("; not modelled: {}", unmodelled.join(", ")));
    }
    detail.push_str(&ref_missing(&f.missing));
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(format!("output {} V", n3(v)));
    if let Some(r) = f.v("rout") {
        user.figure(format!("output impedance {} ohm", n3(r)));
    }
    if let Some(il) = f.v("ilim") {
        user.figure(format!("short-circuit current {} mA", n3(il * 1e3)));
    }
    if let Some(iq) = f.v("iq") {
        user.figure(format!("ground current {} mA", n3(iq * 1e3)));
    }
    if let Some(lnr) = f.v("lnr") {
        user.figure(format!("line regulation {} ppm/V", n3(lnr * 1e6)));
    }
    for (key, label, value) in [("iq", "quiescent current", "1 mA"), ("lnr", "line regulation", "0 mV/V"), ("rout", "output impedance", "50 mOhm"), ("ilim", "short-circuit current", "1 A")] {
        if f.missing.iter().any(|m| m == key) {
            user.assumed(format!("{label} {value}"));
        }
    }
    for u in &unmodelled {
        user.not_modelled(u.clone());
    }
    Some(make(job, "datasheet-reference", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- power MOSFETs

fn fit_mosfet(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    // drain / gate / source by name; numeric pins from the datasheet's pin configuration (1 = Gate, ...)
    let (d, g, s) = if let (Some(d), Some(g), Some(s)) = (find_named(&up, &["D", "DRAIN"]), find_named(&up, &["G", "GATE"]), find_named(&up, &["S", "SOURCE"])) {
        (d, g, s)
    } else {
        let pg = f.v("pin_g")? as usize;
        let ps = f.v("pin_s")? as usize;
        let pd = f.v("pin_d")? as usize;
        let idx = |pin: usize| up.iter().position(|n| n == &pin.to_string());
        (idx(pd)?, idx(pg)?, idx(ps)?)
    };
    fit_mosfets(job, pins, f, &[Fet { dgs: [d, g, s], lead: None }])
}

/// The drain, gate and source pin of one MOSFET, and a second drain lead.
struct Fet {
    dgs: [usize; 3],
    lead: Option<usize>,
}

/// Equal MOSFETs in one package, each measured at every drain lead of the finished record.
fn fit_mosfets(job: &EquivJob, pins: &[String], f: &PartFacts, fets: &[Fet]) -> Option<EquivOut> {
    let up = upins(pins);
    let vto = f.v("vto")?;
    let rds1 = f.v("rds_on")?;
    let vgs1 = f.v("rds_vgs").unwrap_or(10.0);
    let rds2 = f.v("rds_on2");
    let vgs2 = f.v("rds_vgs2");
    let gm = f.v("gm");
    let gmid = f.v("gm_id");
    let mut used: Vec<&'static str> = vec!["vto", "rds_on"];
    let mut figs: Vec<String> = Vec::new();
    // The channel at the test currents: square law above `vt0`, which lies below the VGS(th) of the test by the drive its
    // current needs. The rest of the on-resistance is RD.
    let i_th = f.v("vto_id").unwrap_or(250e-6);
    let i_on = f.v("rds_id").unwrap_or(1e-3);
    let vt0 = |kp: f64| vto - (2.0 * i_th / kp).sqrt();
    let channel = |kp: f64, vgs: f64, i: f64| -> Option<f64> {
        let ov = vgs - vt0(kp);
        let q = ov * ov - 2.0 * i / kp;
        (ov > 0.0 && q >= 0.0).then(|| (ov - q.sqrt()) / i)
    };
    let mut rows = vec![(vgs1, i_on, rds1)];
    let kp = if let (Some(r2), Some(v2)) = (rds2, vgs2) {
        // KP from the two gate voltages: the step of the channel resistance falls as KP grows
        used.push("rds_on2");
        rows.push((v2, f.v("rds_id2").unwrap_or(i_on), r2));
        let want = r2 - rds1;
        if !(v2 > vto && vgs1 > v2 && want > 0.0) {
            return None;
        }
        let gap = |kp: f64| channel(kp, v2, rows[1].1).zip(channel(kp, vgs1, i_on)).map(|(a, b)| a - b);
        let (mut lo, mut hi) = (1e-4f64, 1e7f64);
        for _ in 0..200 {
            let m = (lo * hi).sqrt();
            if gap(m).is_none_or(|g| g > want) {
                lo = m;
            } else {
                hi = m;
            }
        }
        hi
    } else {
        let (gm, i) = (gm?, gmid?);
        gm * gm / (2.0 * i)
    };
    if !(kp.is_finite() && kp > 0.0 && i_th > 0.0) {
        return None;
    }
    let rd = (rds1 - channel(kp, vgs1, i_on)?).max(0.0);
    figs.push(format!("VGS(th) {} V at {}", n3(vto), amp(i_th)));
    for &(v, i, r) in &rows {
        figs.push(format!("Rds(on) {} ohm at {} V, {}", n3(r), n3(v), amp(i)));
    }
    let mut want = bench::Mos { vth: (vto, i_th), rds: rows, crss: f.v("crss"), coss: f.v("coss"), ..Default::default() };
    if let (Some(gm), Some(i)) = (gm, gmid) {
        want.gm = Some((gm, i, f.v("gm_vds").unwrap_or(10.0)));
        figs.push(format!("gm {} mS at {} mA", n3(gm * 1e3), n3(i * 1e3)));
        used.push("gm");
    }
    let mut p = Map::new();
    p.insert("vto".into(), json!(vt0(kp)));
    p.insert("kp".into(), json!(kp));
    p.insert("rd".into(), json!(rd));
    p.insert("bodyDiode".into(), json!(0.0));
    // the transistor's own junction lies behind RD: it is kept off, the body diode is a part of its own
    p.insert("is".into(), json!(1e-30));
    let mut caps_note = String::new();
    if let Some(ciss) = f.v("ciss") {
        used.push("ciss");
        want.ciss = Some((ciss, f.v("ciss_vds").unwrap_or(10.0)));
        figs.push(format!("Ciss {} pF", n3(ciss * 1e12)));
        if let (Some(crss), Some(coss)) = (f.v("crss"), f.v("coss")) {
            p.insert("cgs".into(), json!((ciss - crss).max(0.0)));
            p.insert("cgd".into(), json!(crss));
            let vds = f.v("ciss_vds").unwrap_or(10.0);
            p.extend(drain_junction((coss - crss).max(0.0), vds).map(|(k, v)| (k.to_string(), json!(v))));
            used.extend(["crss", "coss"]);
            figs.push(format!("Crss {} pF / Coss {} pF", n3(crss * 1e12), n3(coss * 1e12)));
        } else {
            p.insert("cgs".into(), json!(ciss));
            caps_note = "; the whole Ciss lies between gate and source (Crss and Coss are not given)".into();
        }
    }
    // body diode from source to drain: IS from VSD, breakdown at its test current
    let mut dio = Map::new();
    if let (Some(vsd), Some(i)) = (f.v("vsd"), f.v("vsd_i")) {
        dio.insert("is".into(), json!(i / (vsd / VT25).exp()));
        want.vsd = Some((vsd, i));
        used.push("vsd");
        figs.push(format!("body diode {} V at {} A", n3(vsd), n3(i)));
    }
    if let Some(vb) = f.v("vbr") {
        let i = f.v("vbr_id").unwrap_or(250e-6);
        dio.insert("bv".into(), json!(vb));
        dio.insert("ibv".into(), json!(i));
        want.vbr = Some((vb, i));
        used.push("vbr");
        figs.push(format!("V(BR)DSS {} V at {}", n3(vb), amp(i)));
    }
    let mut unmodelled: Vec<String> = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if fets.iter().any(|x| x.dgs.contains(&i) || x.lead == Some(i)) || is_nc(n) {
            continue;
        }
        let disp = pins.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(n);
        if n.starts_with("TJ") || n.starts_with("TC") || n.starts_with("TA") || n == "T_J" || n == "CASE" || n == "PAD" || n == "EP" {
            unmodelled.push(format!("thermal pin {disp}"));
        } else {
            unmodelled.push(format!("pin {disp}"));
        }
    }
    p.insert("tnom".into(), json!(25));
    if !dio.is_empty() {
        dio.insert("tnom".into(), json!(25));
    }
    let mut units = Vec::new();
    for x in fets {
        let [d, g, s] = x.dgs;
        units.push(json!({ "type": "nmos", "variant": "power", "p": p, "pins": [d, g, s] }));
        if !dio.is_empty() {
            units.push(json!({ "type": "diode", "p": dio, "pins": [s, d] }));
        }
        if let Some(lead) = x.lead {
            units.push(json!({ "type": "res", "p": { "r": 1e-5 }, "pins": [d, lead] }));
        }
    }
    let equiv = if units.len() == 1 { units.remove(0) } else { json!({ "type": "multi", "nodes": 0, "p": {}, "units": units }) };
    let mut checks = bench::Checks::new();
    for x in fets {
        let [d, g, s] = x.dgs;
        for drain in std::iter::once(d).chain(x.lead) {
            checks.extend(bench::mosfet(&equiv, up.len(), [drain, g, s], &want));
        }
    }
    let mut detail = format!(
        "built from datasheet values ({}) for a power MOSFET: {}; nmos power VTO {}, KP {}, RD {} ohm",
        doc_text(f, &used),
        figs.join(", "),
        n3(vt0(kp)),
        n3(kp),
        n3(rd)
    );
    if !unmodelled.is_empty() {
        detail.push_str(&format!("; not modelled: {}", unmodelled.join(", ")));
    }
    detail.push_str(&caps_note);
    detail.push_str(&missing_text(&f.missing));
    // the short user text: threshold, on-resistance, transconductance, body diode; assumed capacitance; what is not modelled
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(format!("threshold {} V", n3(vto)));
    user.figure(format!("on-resistance {} at {} V", ohm(rds1), n3(vgs1)));
    if let (Some(r2), Some(v2)) = (rds2, vgs2) {
        user.figure(format!("{} at {} V", ohm(r2), n3(v2)));
    }
    if let (Some(gm), Some(gmid)) = (gm, gmid) {
        user.figure(format!("transconductance {} mS at {} mA", n3(gm * 1e3), n3(gmid * 1e3)));
    }
    if let (Some(vsd), Some(isd)) = (f.v("vsd"), f.v("vsd_i")) {
        if vsd > 0.0 && isd > 0.0 {
            user.figure(format!("body diode {} V at {} A", n3(vsd), n3(isd)));
        }
    }
    let mut nm: Vec<String> = Vec::new();
    if let Some(vb) = f.v("vbr") {
        user.figure(format!("breakdown {} V", n3(vb)));
    }
    if f.v("ciss").is_none() {
        user.assumed("capacitance 0");
    } else if f.missing.iter().any(|m| matches!(m.as_str(), "crss" | "coss")) {
        user.assumed("reverse transfer and output capacitance 0");
    }
    if f.missing.iter().any(|m| m == "vsd") {
        nm.push("body diode".into());
    }
    if f.missing.iter().any(|m| m == "gm") {
        nm.push("transconductance".into());
    }
    let thermal = unmodelled.iter().filter(|u| u.starts_with("thermal pin")).count();
    let other = unmodelled.len() - thermal;
    if thermal > 0 {
        nm.push("thermal pins".into());
    }
    if other > 0 {
        nm.push(format!("{other} pins left open"));
    }
    for it in &nm {
        user.not_modelled(it.clone());
    }
    Some(make(job, "datasheet-mosfet", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- tri-state buffer

fn fit_tri(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    // SN74LVC125A: one buffer, A -> Y, OE active low. Only the LVC family and the '125 enable polarity map onto the
    // engine's tri_buf_p block (the '_p' form adds the VCC / GND pins).
    let mpn = job.mpn.to_ascii_uppercase();
    if !mpn.contains("LVC") || !(mpn.contains("125") || mpn.contains("1G125")) {
        return None;
    }
    let a = find_named(&up, &["A", "IN", "I"]).or_else(|| up.iter().position(|n| n == "A"))?;
    let oe = find_named(&up, &["OE", "NOE", "OE_N", "NOE_N", "N_OE"]).or_else(|| up.iter().position(|n| n == "OE" || n == "nOE"))?;
    let y = find_named(&up, &["Y", "OUT", "O"]).or_else(|| up.iter().position(|n| n == "Y"))?;
    let vcc = find_named(&up, &["VCC", "VDD", "V+"])?;
    let gnd = find_named(&up, &["GND", "VSS", "V-"])?;
    let mut p = Map::new();
    p.insert("family".into(), json!("lvc"));
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs = String::new();
    if let Some(tpd) = f.v("tpd") {
        p.insert("tpd".into(), json!(tpd * 1e-9));
        used.push("tpd");
        figs = format!(", tpd {} ns at 3.3 V", n3(tpd));
    }
    let io = [a, oe, y, vcc, gnd];
    let vtest = f.v("vcc_test").unwrap_or(3.3);
    let record = |p: &Map<String, Value>| json!({ "type": "gate", "variant": "tri_buf_p", "p": p, "pins": io });
    if let Some(t) = f.v("tpd").map(|t| t * 1e-9) {
        // the datasheet's delay ends in the middle of the output edge, the block's before it
        if let Some((u, d)) = bench::buffer_delay(&record(&p), up.len(), io, vtest, t) {
            p.insert("tpd".into(), json!((2.0 * t - 0.5 * (u + d)).max(0.0)));
        }
    }
    let equiv = record(&p);
    let checks = f.v("tpd").map_or(Vec::new(), |t| bench::buffer(&equiv, up.len(), io, vtest, t * 1e-9));
    let mut detail = format!(
        "built from datasheet values ({}) for a tri-state buffer (SN74LVC125A: A -> Y, OE active low, family lvc, powered block){figs}; pins [A, OE, Y, VCC, GND] = subckt {a},{oe},{y},{vcc},{gnd}",
        doc_text(f, &used)
    );
    detail.push_str(&missing_text(&f.missing));
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    if let Some(tpd) = f.v("tpd") {
        user.figure(format!("delay {} ns at 3.3 V", n3(tpd)));
    }
    Some(make(job, "datasheet-gate", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- part-number inductors

/// The Murata inductance code at the end of a two-terminal part number: 3 characters (XYZ = XY * 10^Z uH, XRY =
/// X.Y uH, RXY = 0.XY uH), then a tolerance letter (J 5 %, K 10 %, M 20 %, N 30 %), then 0-3 suffix characters.
/// Returns (inductance in uH, tolerance letter).
fn murata_code(mpn: &str) -> Option<(f64, char, String)> {
    let u = mpn.trim().to_ascii_uppercase();
    let b = u.as_bytes();
    for suf in 0..=3usize {
        if b.len() < suf + 4 {
            continue;
        }
        let ti = b.len() - suf - 1;
        let tol = b[ti] as char;
        if !matches!(tol, 'J' | 'K' | 'M' | 'N') {
            continue;
        }
        if !b[ti + 1..].iter().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let code = &u[ti - 3..ti];
        let cb = code.as_bytes();
        let v = if cb[1] == b'R' && cb[0].is_ascii_digit() && cb[2].is_ascii_digit() {
            format!("{}.{}", cb[0] as char, cb[2] as char).parse::<f64>().ok()
        } else if cb[0] == b'R' && cb[1].is_ascii_digit() && cb[2].is_ascii_digit() {
            format!("0.{}", &code[1..]).parse::<f64>().ok()
        } else if cb.iter().all(|c| c.is_ascii_digit()) {
            let xy: f64 = code[..2].parse().ok()?;
            let z: i32 = code[2..].parse().ok()?;
            Some(xy * 10f64.powi(z))
        } else {
            None
        };
        if let Some(v) = v {
            if (0.01..=10_000.0).contains(&v) {
                return Some((v, tol, format!("{code}{tol}")));
            }
        }
    }
    None
}

fn tol_pct(tol: char) -> &'static str {
    match tol {
        'J' => "±5 %",
        'K' => "±10 %",
        'M' => "±20 %",
        'N' => "±30 %",
        _ => "",
    }
}

fn fit_partnum(job: &EquivJob, pins: &[String]) -> Option<EquivOut> {
    // The Murata encrypted two-terminal library: pins named port1 / port2 and the maker's inductance code in the MPN.
    // No datasheet exists for these; only the nominal inductance from the part number is modelled (no ESR, ESL, DCR).
    let up = upins(pins);
    if up.len() != 2 || !up.iter().all(|n| n == "PORT1" || n == "PORT2") {
        return None;
    }
    let (uh, tol, code) = murata_code(&job.mpn)?;
    let l = uh * 1e-6;
    let equiv = json!({ "type": "ind", "p": { "l": l }, "pins": [0, 1] });
    let detail = format!(
        "nominal value from the part number: {} uH {} (code {code}); no ESR, ESL or DCR modelled (the part number gives the inductance and tolerance only)",
        n3(uh),
        tol_pct(tol),
    );
    let mut user = HowText::new("Built from the part number");
    user.figure(format!("{} uH", n3(uh)));
    user.figure(format!("tolerance {}", tol_pct(tol)));
    user.not_modelled("ESR, ESL or DCR");
    Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "partnum-inductor".into(),
        equiv: Some(equiv),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        limit: 0.0,
        over_limit: false,
        built_from_datasheet: false,
        class: Some("functional".into()),
        how: user.how(),
        detail,
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------------------------------- family

// ---------------------------------------------------------------------------------------------------- load switches / eFuses

/// The switch-template limits: on-resistance 10 %, enable threshold 2 %, hysteresis 20 %. No numeric limit is set for the rise
/// time, the current limit or the current-limit timeout: those stay documented engine block defaults (50 %, 15 %,
/// 50 %), as does the reset timeout of the supervisor (50 %).
const LIM_RON: f64 = 0.10;
const LIM_RISE: f64 = 0.50;
const LIM_VON: f64 = 0.02;
const LIM_TFLT: f64 = 0.50;
const LIM_SWHYS: f64 = 0.20;

/// The fraction of its rise time in which a smooth step, 3 x^2 - 2 x^3, reaches `y`.
fn smooth_time(y: f64) -> f64 {
    let (mut a, mut b) = (0.0f64, 1.0f64);
    for _ in 0..60 {
        let x = 0.5 * (a + b);
        if x * x * (3.0 - 2.0 * x) < y {
            a = x;
        } else {
            b = x;
        }
    }
    a
}

/// `loadsw` (VIN, VOUT, ON, GND) or `efuse` (VIN, VOUT, EN, ILIM, GND) built from datasheet values.
///
/// Modelled: Rds(on) -> ron, ON/EN threshold -> von, output rise/ramp time -> t_rise, output discharge -> qod,
/// eFuse current limit k_ilim = I_LIM * R_ILIM (the first current-limit row; the next rows are residuals; a
/// short-circuit current-limit row, IOS, is a different specification and is not used as a residual) and the
/// current-limit timeout -> t_flt. The engine block draws no supply current,
/// so a quiescent current is named in `how` as not modelled; the
/// datasheet output discharge resistance is named too (the block's QOD is 100 ohm). A part with a GATE drive or a
/// separate BIAS rail is an external-FET controller, not this block. A turn-on level the md gives only as a minimum
/// (`ven_min`), a maximum (`ven_max`) or a falling typical (`ven_fall`) is used for `von` and worded as such; it is
/// never presented as a typical ON threshold. A figure the md does not give stays at the engine default and the
/// record names that default.
fn fit_loadsw(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    if up.iter().any(|n| n == "GATE" || n == "FGATE" || n == "BGATE" || n == "BIAS") {
        return None;
    }
    let exact = |names: &[&str]| -> Option<usize> {
        let hits: Vec<usize> = up.iter().enumerate().filter(|(_, n)| names.iter().any(|a| a.eq_ignore_ascii_case(n))).map(|(i, _)| i).collect();
        if hits.len() == 1 { Some(hits[0]) } else { None }
    };
    // Power input: VIN, else IN, else the first IN-group pin (IN_0 ...). A smart high-side/distributor pin set with a
    // separate VD supply and an IN logic input (VD, IN, OUT, GND, no ON/EN) maps VD to VIN and IN to ON.
    let mut on_from_in = false;
    let mut vin = exact(&["VIN"]);
    if vin.is_none() {
        if let (Some(vd), Some(_)) = (exact(&["VD"]), exact(&["IN"])) {
            if exact(&["ON"]).is_none() && exact(&["EN"]).is_none() {
                vin = Some(vd);
                on_from_in = true;
            }
        }
    }
    if vin.is_none() {
        vin = exact(&["IN"]).or_else(|| up.iter().position(|n| n.starts_with("IN")));
    }
    let vout = exact(&["VOUT", "OUT"]).or_else(|| up.iter().position(|n| n.starts_with("OUT")))?;
    let gnd = exact(&["GND"])?;
    let vin = vin?;
    let on = if on_from_in {
        exact(&["IN"])?
    } else {
        exact(&["ON"])
            .or_else(|| exact(&["EN"]))
            .or_else(|| exact(&["EN_UVLO"]))
            .or_else(|| exact(&["SHDN_N"]))
            .or_else(|| exact(&["SHDN"]))
            .or_else(|| exact(&["CE"]))?
    };
    if vin == vout || vin == on || vout == on || gnd == vin || gnd == vout || gnd == on {
        return None;
    }
    let ilim = exact(&["ILIM"]).or_else(|| exact(&["ILIM_SET"])).or_else(|| exact(&["ILIM_LO"]));
    let variant = if ilim.is_some() { "efuse" } else { "loadsw" };
    let ron = f.v("ron")?;
    // turn-on level: a rising typical first; else a falling typical, a rising maximum or a high-level minimum, each
    // worded as what it is (never presented as a typical ON threshold)
    let (von, von_key): (f64, &'static str) = if let Some(v) = f.v("von") {
        (v, "von")
    } else if let Some(v) = f.v("ven_fall") {
        (v, "ven_fall")
    } else if let Some(v) = f.v("ven_max") {
        (v, "ven_max")
    } else if let Some(v) = f.v("ven_min") {
        (v, "ven_min")
    } else {
        return None;
    };

    // a falling typical with its hysteresis gives the rising threshold; without one it stands for both
    let hys = f.v("ven_hys");
    let von_ds = von;
    let von = if von_key == "ven_fall" { von + hys.unwrap_or(0.0) } else { von };
    let mid = f.v("vin_min").zip(f.v("vin_max")).map_or(5.0, |(a, b)| 0.5 * (a + b));
    let von_limit = matches!(von_key, "ven_max" | "ven_min");
    let mut want = bench::Switch { vin: f.v("vin_test").unwrap_or(mid), ron: (ron, f.v("ron_i").unwrap_or(0.1)), von, von_limit, hys, ..Default::default() };
    let mut p = Map::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    p.insert("ron".into(), json!(ron));
    used.push("ron");
    figs.push(format!("Rds(on) {} mOhm", n3(ron * 1e3)));
    p.insert("von".into(), json!(if von_limit { INSIDE * von } else { von }));
    used.push(von_key);
    match von_key {
        "ven_fall" => {
            let mut s = format!("ON/EN threshold {} V (enable falling typical; the md gives no rising row", n3(von_ds));
            if let (Some(lo), Some(hi)) = (f.v("ven_min"), f.v("ven_max")) {
                s.push_str(&format!("; falling minimum {} V, maximum {} V", n3(lo), n3(hi)));
            }
            s.push(')');
            figs.push(s);
        }
        "ven_max" => {
            let mut s = format!("ON/EN threshold {} V (rising maximum; the md gives no typical", n3(von));
            if let Some(lo) = f.v("ven_min") {
                s.push_str(&format!("; falling minimum {} V", n3(lo)));
            }
            s.push(')');
            figs.push(s);
        }
        "ven_min" => figs.push(format!("ON/EN threshold {} V (high-level minimum; the md gives no typical)", n3(von))),
        _ => figs.push(format!("ON/EN threshold {} V", n3(von))),
    }
    if let Some(h) = f.v("ven_hys") {
        let mut s = format!("enable hysteresis {} V", n3(h));
        if let (Some(lo), Some(hi)) = (f.v("ven_hys_min"), f.v("ven_hys_max")) {
            s.push_str(&format!(" (minimum {} V, maximum {} V)", n3(lo), n3(hi)));
        }
        p.insert("von_hys".into(), json!(h));
        used.push("ven_hys");
        figs.push(s);
    }
    if let Some(t) = f.v("t_rise") {
        // 10 % to 90 % of the output, or from the enable to the voltage the datasheet names; the eFuse ramp is linear, the
        // plain switch follows a smooth step
        let (a, b) = f.v("rise_v").map_or((0.1, 0.9), |v| (0.0, v / want.vin));
        let part = |y: f64| if variant == "efuse" { y } else { smooth_time(y) };
        p.insert("t_rise".into(), json!(t / (part(b) - part(a))));
        want.rise = Some((t, a, b));
        used.push("t_rise");
        figs.push(format!("output rise/ramp time {} us", n3(t * 1e6)));
        notes.push("the datasheet row is an output rise/ramp time (any dVdT/GATE-capacitor test condition is not modelled)".into());
    } else if f.v("slew_on").is_none() {
        notes.push("output rise time: the md gives no usable typical; the block default 1 ms assumed".into());
    }
    let qod_fact = f.v("qod");
    if qod_fact.is_none() {
        notes.push("output discharge: the md gives no usable typical; the block default on (100 ohm) assumed".into());
    }
    let qod = qod_fact.unwrap_or(1.0) > 0.5;
    p.insert("qod".into(), json!(if qod { 1.0 } else { 0.0 }));
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        used.push("vin_min");
        used.push("vin_max");
        figs.push(format!("input range {} - {} V", n3(a), n3(b)));
    }
    if let Some(iq) = f.v("iq") {
        notes.push(format!("quiescent current {} mA not modelled (the loadsw block draws no supply current)", n3(iq * 1e3)));
    }
    if let Some(rd) = f.v("rdis") {
        notes.push(format!("output discharge {} ohm not modelled (the block's QOD is 100 ohm)", n3(rd)));
    }
    if let Some(sl) = f.v("slew_on") {
        notes.push(format!("the datasheet gives a slew rate of {} V/us, not a rise time; t_rise stays at the engine default 1 ms", n3(sl)));
    }
    if variant == "efuse" {
        let il = f.v("ilim")?;
        let rl = f.v("r_ilim")?;
        let k = il * rl;
        p.insert("k_ilim".into(), json!(k));
        want.ilim.push((rl, il));
        used.push("ilim");
        used.push("r_ilim");
        let mut rows = format!("current limit {} A at R_ILIM = {} ohm (k_ilim = {} A*ohm", n3(il), n3(rl), n3(k));
        if let (Some(i2), Some(r2)) = (f.v("ilim2"), f.v("r_ilim2")) {
            want.ilim.push((r2, i2));
            used.push("ilim2");
            used.push("r_ilim2");
            rows.push_str(&format!("; {} A at {} ohm", n3(i2), n3(r2)));
        }
        if let (Some(i3), Some(r3)) = (f.v("ilim3"), f.v("r_ilim3")) {
            want.ilim.push((r3, i3));
            used.push("ilim3");
            used.push("r_ilim3");
            rows.push_str(&format!("; {} A at {} ohm", n3(i3), n3(r3)));
        }
        rows.push(')');
        figs.push(rows);
        if f.v("ilim_short").unwrap_or(0.0) > 0.5 {
            if f.v("ilim_ios").unwrap_or(0.0) > 0.5 {
                notes.push(format!(
                    "the md's current-limit rows are the OUT short-circuit current limit (IOS) rows; {} A is the typical at the EC-default RILIM = {} ohm and the other RILIM settings are the residual rows",
                    n3(il),
                    n3(rl)
                ));
            } else {
                notes.push("the md also gives OUT short-circuit current limit (IOS) rows; those are a different specification and are not used as current-limit residuals".into());
            }
        }
        if let Some(tf) = f.v("t_flt") {
            p.insert("t_flt".into(), json!(tf));
            want.t_flt = Some(tf);
            used.push("t_flt");
            figs.push(format!("current-limit timeout {} ms", n3(tf * 1e3)));
        } else {
            notes.push("current-limit timeout: the md gives no usable typical; the block default 1 ms assumed".into());
        }
    } else if let Some(il) = f.v("ilim") {
        used.push("ilim");
        let mut s = format!("current limit {} A", n3(il));
        if let (Some(lo), Some(hi)) = (f.v("ilim_min"), f.v("ilim_max")) {
            used.push("ilim_min");
            used.push("ilim_max");
            s.push_str(&format!(" (minimum {} A, maximum {} A)", n3(lo), n3(hi)));
        }
        p.insert("ilim".into(), json!(il));
        want.ilim.push((0.0, il));
        figs.push(s);
    }
    let mut map: Vec<usize> = vec![vin, vout, on];
    if let Some(il) = ilim {
        map.push(il);
    }
    map.push(gnd);
    // every other pin is left open and named: same-net power pins (IN_1, OUT_2), fault/monitor pins, thermal pads
    let mut extra: Vec<String> = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if map.contains(&i) || is_nc(n) {
            continue;
        }
        let disp = pins.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(n);
        extra.push(format!("{disp} (pin {i})"));
    }
    if !extra.is_empty() {
        notes.push(format!("not modelled, left open: {}", extra.join(", ")));
    }
    let pins_name = if variant == "efuse" { "[VIN, VOUT, EN, ILIM, GND]" } else { "[VIN, VOUT, ON, GND]" };
    let mut detail = format!(
        "built from datasheet values ({}) for {} ({} block): {}; pins {pins_name} = subckt {map:?}",
        doc_text(f, &used),
        if variant == "efuse" { "an eFuse" } else { "a load switch" },
        variant,
        figs.join(", ")
    );
    if !notes.is_empty() {
        detail.push_str(&format!("; {}", notes.join("; ")));
    }
    // any remaining missing key (t_rise was named above) is listed as a figure with no usable typical
    let rest: Vec<String> = f.missing.iter().filter(|m| m.as_str() != "t_rise").cloned().collect();
    if !rest.is_empty() {
        detail.push_str(&format!("; no usable typical in the md (the block's own default then applies): {}", rest.join(", ")));
    }
    // the short user text: on-resistance, turn-on threshold (worded as the datasheet gives it), rise time, the eFuse
    // current limit and timeout, input range; the assumed defaults; what is not modelled
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(format!("on-resistance {}", ohm(ron)));
    user.figure(match von_key {
        "ven_max" | "ven_min" => format!("on from {} V at the enable", n3(von)),
        "ven_fall" => format!("enable threshold {} V, falling typical", n3(von_ds)),
        _ => format!("enable threshold {} V", n3(von)),
    });
    if let Some(t) = f.v("t_rise") {
        user.figure(format!("rise time {}", dur(t)));
    }
    if let Some(h) = hys {
        user.figure(format!("enable hysteresis {}", mv(h)));
    }
    if let Some(il) = f.v("ilim") {
        user.figure(format!("current limit {}", amp(il)));
    }
    if variant == "efuse" {
        if let Some(tf) = f.v("t_flt") {
            user.figure(format!("current-limit timeout {}", dur(tf)));
        }
    }
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        user.figure(format!("input {} V to {} V", n3(a), n3(b)));
    }
    if f.v("t_rise").is_none() {
        user.assumed("rise time 1 ms");
    }
    if qod_fact.is_none() {
        user.assumed("output discharge 100 ohm");
    }
    if variant == "efuse" && f.v("t_flt").is_none() {
        user.assumed("current-limit timeout 1 ms");
    }
    let mut nm: Vec<String> = Vec::new();
    if let Some(iq) = f.v("iq") {
        nm.push(format!("quiescent current {}", amp(iq)));
    }
    if let Some(rd) = f.v("rdis") {
        nm.push(format!("output discharge {} ohm", n3(rd)));
    }
    if let Some(sl) = f.v("slew_on") {
        nm.push(format!("slew rate {} V/us", n3(sl)));
    }
    if f.v("ilim_short").unwrap_or(0.0) > 0.5 && f.v("ilim_ios").unwrap_or(0.0) < 0.5 {
        nm.push("short-circuit current limit".into());
    }
    if !extra.is_empty() {
        nm.push(format!("{} pins left open", extra.len()));
    }
    // each not-modelled item is pushed on its own so the 240-character trim keeps the first (most important) ones
    for it in &nm {
        user.not_modelled(it.clone());
    }
    let equiv = json!({ "type": "loadsw", "variant": variant, "p": Value::Object(p), "pins": map });
    let checks = bench::switch(&equiv, up.len(), [vin, vout, on, gnd], ilim, &want);
    Some(make(job, "datasheet-loadsw", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- supervisors

const LIM_SVTH: f64 = 0.02;
const LIM_SHYS: f64 = 0.20;
const LIM_SDELAY: f64 = 0.50;

/// `supervisor` variant `reset` (VIN, GND, OUT) built from datasheet values: reset threshold, hysteresis, reset
/// timeout, output configuration (open-drain / push-pull) and polarity. A watchdog/LDO/sequencer or a part with two
/// comparator outputs is not this 3-pin block and gets no record; the output configuration and polarity must be in the
/// md (they are electrical facts, not conventions).
fn fit_supervisor(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    if up.iter().any(|n| n == "WDI" || n == "WKU" || n == "OUTA" || n == "OUTB" || n.starts_with("FLAG")) {
        return None;
    }
    let vin = find_named(&up, &["VCC", "VIN", "VDD"])?;
    // a second ground pin (GND_1 / GND_2) is left open when the main GND pin is there
    let gnd = find_named(&up, &["GND", "VSS"]).or_else(|| find_named(&up, &["GND_1", "GND_2"]))?;
    let out = find_named(&up, &["RESET_N", "RESET", "RESET_B", "RO"])?;
    if vin == out {
        return None;
    }
    let vth = f.v("vth")?;
    let open_drain = f.v("open_drain")?; // 0 push-pull, 1 open-drain: the md must say; never assumed
    let active_high = f.v("active_high")?; // 0 active-low reset, 1 active-high
    let mut p = Map::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    p.insert("vth".into(), json!(vth));
    used.push("vth");
    figs.push(format!("reset threshold {} V", n3(vth)));
    if let Some(h) = f.v("hys") {
        p.insert("hys".into(), json!(h));
        used.push("hys");
        figs.push(format!("hysteresis {} mV", n3(h * 1e3)));
    }
    if let Some(d) = f.v("delay") {
        p.insert("delay".into(), json!(d));
        used.push("delay");
        figs.push(format!("reset timeout {} ms", n3(d * 1e3)));
    }
    p.insert("open_drain".into(), json!(open_drain));
    p.insert("active_high".into(), json!(active_high));
    let od = if open_drain > 0.5 { "open-drain" } else { "push-pull" };
    let pol = if active_high > 0.5 { "active-high" } else { "active-low" };
    figs.push(format!("{pol} {od} reset"));
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        used.push("vin_min");
        used.push("vin_max");
        figs.push(format!("VCC range {} - {} V", n3(a), n3(b)));
    }
    let mut notes: Vec<String> = Vec::new();
    let mut extra: Vec<String> = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if i == vin || i == gnd || i == out || is_nc(n) {
            continue;
        }
        let disp = pins.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(n);
        let what = match n.as_str() {
            "MR_N" | "MR" | "MR_B" => "manual reset",
            "PFI" => "power-fail input",
            "PFO_N" | "PFO" => "power-fail output",
            "LLO_N" | "LLO" => "low-line output",
            "GND_1" | "GND_2" => "ground",
            _ => "pin",
        };
        extra.push(format!("{disp} ({what}, pin {i})"));
    }
    if !extra.is_empty() {
        notes.push(format!("not modelled, left open: {}", extra.join(", ")));
    }
    if f.v("delay").is_none() {
        notes.push("reset timeout not given: the block's reset delay stays at its 0.2 ms default".into());
    }
    // engine defaults of the supervisor block for a figure the md does not give: hys = 0.01 x reset threshold
    let mut rest: Vec<String> = Vec::new();
    for m in &f.missing {
        match m.as_str() {
            "hys" => notes.push(format!("reset threshold hysteresis: the md gives no usable typical; the block default 0.01 x reset threshold = {} mV assumed", n3(0.01 * vth * 1e3))),
            "delay" => {}
            "vth" => notes.push("reset threshold: the md gives no usable typical; the block default 2.93 V assumed".into()),
            other => rest.push(other.to_string()),
        }
    }
    if !rest.is_empty() {
        notes.push(format!("no usable typical in the md (the block's own default then applies): {}", rest.join(", ")));
    }
    let mut detail = format!(
        "built from datasheet values ({}) for a reset supervisor: {}; pins [VIN, GND, OUT] = subckt {vin},{gnd},{out}",
        doc_text(f, &used),
        figs.join(", ")
    );
    if !notes.is_empty() {
        detail.push_str(&format!("; {}", notes.join("; ")));
    }
    // the short user text: reset threshold, hysteresis, timeout, output type and polarity, input range; the
    // assumed reset hysteresis; the pins left open
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(format!("reset threshold {} V", n3(vth)));
    if let Some(h) = f.v("hys") {
        user.figure(format!("hysteresis {}", mv(h)));
    }
    if let Some(d) = f.v("delay") {
        user.figure(format!("reset timeout {}", dur(d)));
    }
    user.figure(format!("{pol} {od} reset"));
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        user.figure(format!("input {} V to {} V", n3(a), n3(b)));
    }
    if f.v("hys").is_none() {
        user.assumed(format!("hysteresis {}", mv(0.01 * vth)));
    }
    if f.v("delay").is_none() {
        user.assumed("reset timeout 0.2 ms");
    }
    if f.v("vth").is_none() {
        user.assumed("reset threshold 2.93 V");
    }
    let mut nm: Vec<String> = Vec::new();
    for (i, n) in up.iter().enumerate() {
        if i == vin || i == gnd || i == out || is_nc(n) {
            continue;
        }
        let what = match n.as_str() {
            "MR_N" | "MR" | "MR_B" => "manual reset".to_string(),
            "PFI" => "power-fail input".to_string(),
            "PFO_N" | "PFO" => "power-fail output".to_string(),
            "LLO_N" | "LLO" => "low-line output".to_string(),
            "GND_1" | "GND_2" => "second ground".to_string(),
            _ => format!("pin {}", pins.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(n)),
        };
        nm.push(what);
    }
    for it in &nm {
        user.not_modelled(it.clone());
    }
    let equiv = json!({ "type": "supervisor", "variant": "reset", "p": Value::Object(p), "pins": [vin, gnd, out] });
    let checks = bench::supervisor(&equiv, up.len(), [vin, gnd, out], active_high > 0.5, vth, f.v("hys"), f.v("delay"));
    Some(make(job, "datasheet-supervisor", equiv, &checks, user, detail, true))
}

/// The datasheet-built stand-ins for Cadence-encrypted models (`equiv_multi::try_encrypted`).
pub struct EncryptedFamily;

impl DatasheetFamily for EncryptedFamily {
    fn name(&self) -> &'static str {
        "datasheet"
    }

    fn fit(&self, job: &EquivJob, pins: &[String]) -> Option<EquivOut> {
        if let Some(f) = facts().get(&job.id) {
            return match f.family.as_str() {
                "gatedrv" => fit_gatedrv(job, pins, f),
                "two_terminal" => fit_diode(job, pins, f),
                "two_lead" => two_lead::fit_two_lead(job, pins, f),
                "reference" => fit_reference(job, pins, f),
                "mosfet" => fit_mosfet(job, pins, f),
                "mosfet_pair" => mosfet::fit_mosfet_pair(job, pins, f),
                "tri_buffer" => fit_tri(job, pins, f),
                "loadsw" => fit_loadsw(job, pins, f),
                "supervisor" => fit_supervisor(job, pins, f),
                "ldo" => fit_ldo(job, pins, f),
                "efuse" => efuse::fit_efuse(job, pins, f),
                "buck" | "buck_module" | "boost" => fit_converter(job, pins, f),
                "controller" => controller::fit_controller(job, pins, f),
                "terminator" => terminator::fit_terminator(job, pins, f),
                "driver" => driver::fit_driver(job, pins, f),
                "lowside" => lowside::fit_lowside(job, pins, f),
                "small" => small::fit_small(job, pins, f),
                "detector" => detector::fit_detector(job, pins, f),
                _ => None,
            };
        }
        fit_partnum(job, pins)
    }
}

/// Whether the record declares exactly the internal nodes its units use. A spare one hangs in the air: the operating point
/// holds it with gmin, the AC analysis has nothing there and is singular.
#[cfg(test)]
fn nodes_match(equiv: &Value, npins: usize) -> bool {
    let Some(units) = equiv["units"].as_array() else { return true };
    let used: std::collections::BTreeSet<u64> = units.iter().flat_map(|u| u["pins"].as_array().unwrap()).filter_map(|k| k.as_u64()).filter(|&k| k >= npins as u64).collect();
    let want: std::collections::BTreeSet<u64> = (npins as u64..npins as u64 + equiv["nodes"].as_u64().unwrap()).collect();
    used == want
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equiv::{EquivJob, EquivOut};
    use crate::equiv_multi::DatasheetFamily;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1.0)
    }

    fn job(mpn: &str, kind: &str) -> EquivJob {
        EquivJob { id: format!("id-{mpn}"), mpn: mpn.into(), kind: kind.into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() }
    }

    /// A job for a real catalog id (the facts file is keyed by catalog id), so the tests run on the shipped facts.
    fn real_job(id: &str, mpn: &str, kind: &str) -> EquivJob {
        EquivJob { id: id.into(), mpn: mpn.into(), kind: kind.into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() }
    }

    fn real(id: &str, mpn: &str, pin_names: &[&str]) -> EquivOut {
        EncryptedFamily.fit(&real_job(id, mpn, "other"), &pins(pin_names)).unwrap_or_else(|| panic!("{mpn} ({id}): no record from the real facts"))
    }

    fn pf(family: &str, doc: &str, pairs: &[(&str, f64, u32)], missing: &[&str]) -> PartFacts {
        let mut values = HashMap::new();
        let mut key_pages = HashMap::new();
        for (k, v, p) in pairs {
            values.insert((*k).to_string(), *v);
            key_pages.insert((*k).to_string(), *p);
        }
        PartFacts { family: family.into(), doc: doc.into(), key_pages, values, missing: missing.iter().map(|s| s.to_string()).collect() }
    }

    fn pins(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn facts_file_is_numbers_with_document_page_and_line() {
        let f = facts();
        assert!(f.len() >= 40, "facts entries: {}", f.len());
        let allowed_missing = [
            "ovp", "dmax", "gm_ea", "lvl_shift", "r_hi", "ss95", "ilim_vreg5", "v_valley", "vdd_uvlo", "vdd_hys", "vb_uvlo", "src_a", "snk_a", "tpd", "deadtime", "vth", "vhys", "vbr", "vclamp", "ipp", "cj", "vrwm", "bidirectional", "vrr", "vf", "if", "vref", "rout", "ilim", "iq", "lnr", "vto", "rds_on", "gm", "ciss", "crss", "coss", "vsd", "ron", "t_rise", "von", "r_ilim", "hys", "delay", "open_drain", "active_high", "vset", "vdo", "psrr_db", "line_reg", "load_reg", "ven", "fsw", "ron_hs", "ron_ls", "ss_time", "l_int", "t_flt",
        ];
        let allowed_keys = [
            "vdd_uvlo", "vdd_hys", "vb_uvlo", "src_a", "snk_a", "tpd", "deadtime", "vth", "vhys", "vbr", "vclamp", "ipp", "cj", "vrwm", "bidirectional", "vrr", "vf", "if", "if2", "if3", "vf2", "vf3", "leak_nA", "vref", "rout", "ilim", "iq", "lnr", "vto", "rds_on", "rds_vgs", "rds_on2", "rds_vgs2", "gm", "gm_id", "ciss", "crss", "coss", "vsd", "vsd_i", "pin_g", "pin_s", "pin_d",
            "ron", "t_rise", "von", "ven_min", "ven_max", "ven_fall", "ven_hys", "ven_hys_min", "ven_hys_max", "r_ilim", "ilim2", "r_ilim2", "ilim3", "r_ilim3", "t_flt", "vin_min", "vin_max", "rdis", "qod", "slew_on", "hys", "delay", "open_drain", "active_high",
            "vset", "vdo", "i_vdo", "ilim_min", "ilim_max", "psrr_db", "line_reg", "line_dvin", "line_vmid", "line_pct_v", "load_reg", "load_di", "load_pct_ma", "ven", "ven_min",
            "vdd_off", "ilim_short", "ilim_ios",
            // regulators read from a PDF table (encrypted_figures.json)
            "vset_hi", "vdo_max", "psrr_f", "en_low", "vrst", "vrst_hys", "r_ro",
            // converters
            "fsw", "ilim_valley", "ilim_neg", "ron_hs", "ron_ls", "ss_time", "ss_rise", "i_en", "l_int",
            // eFuses with several supply pins
            "vin_nom", "slew", "ovp", "vovlo", "breaker", "ilim4", "r_ilim4", "phases",
            // test conditions (encrypted_conditions.json)
            "vto_id", "rds_id", "rds_id2", "gm_vds", "ciss_vds", "vbr_id", "vdd_test", "drv_frac", "drv_c", "tpd_off", "vth_vdd", "interlock", "cj_v", "rout_i", "lnr_head", "lnr_hi", "iz", "zz_i", "vcc_test",
            "vin_test", "ron_i", "rise_v",
            // voltage detectors
            "hys_max", "iq_det", "iq_rel", "iq_rel6", "iol1", "iol2", "iol3", "iol4", "iol5", "iol6", "ioh1", "ioh6", "r_sen", "i_leak", "r_dly", "i_cd", "vtcd1", "vtcd6", "tdf0", "tdr0", "cd_ref", "tdr_ref",
            // regulators that follow a pin, current sense outputs
            "vtrk", "trk_max", "vsw_nom", "fb_ratio", "cso_ratio", "cso_v", "cso_r",
            // diodes with datasheet limits, modules with a divider resistor inside
            "vf1", "if1", "vf4", "if4", "vf5", "if5", "vrrm", "vr", "ir", "vz", "izt", "zzt", "izk", "zzk", "pin_a", "pin_k", "r_int",
            // modules set by a control voltage, two converters in one part
            "gain", "vref_gain", "iq_both",
            // step-down controllers with the MOSFETs outside
            "vcc_nom", "b_vin", "b_vout", "b_vout2", "ton_ref", "ton_ref2", "fsw2", "ss95", "toff_min", "ton_min", "ven_off", "uvlo_on", "uvlo_off", "r_dh_src", "r_dh_snk", "r_dl_src", "r_dl_snk", "dt_h", "dt_l",
            "i_trip", "dcap", "iq_vin", "trip_top", "vref_o", "ilim_vref_o", "v_trip", "vocl", "pg_on", "pg_off", "vreg5", "ilim_vreg5", "vreg3", "ilim_vreg3", "boot_i", "boot_v", "vramp", "dmax", "dmax_min", "gbw", "aol_db", "vds_peak", "en_vdd", "blank",
            // termination regulators
            "v_set", "k_out", "trk_i", "i_src", "i_src_min", "i_snk", "i_snk_min", "i_ref", "i_ref_min", "iq_stby", "lvl_hi", "lvl_lo", "r_dis", "i_dis", "v_dis", "pg_in", "pg_out",
            // error amplifiers
            "gm_ea", "gm_ps", "bw3", "kpwm", "v_valley", "comp_lo", "comp_hi",
            // current limits and output stages of controllers
            "iq_off", "iq_on", "ref_dv", "ref_di", "ref_short", "vfb", "i_ea_src", "i_ea_snk", "comp_hi_min", "cs_gain", "cs_max", "cs_off", "tpd_cs", "r_hi", "r_lo", "osc_f", "osc_rt", "osc_ct", "osc_amp", "i_osc", "half",
            // gate drivers with a chain per output
            "open_lo", "open_hi", "r_hi_l", "r_lo_l", "pk_hi", "pk_lo", "pk_hi_l", "pk_lo_l", "td_on", "td_off", "td_on_l", "td_off_l", "rdt1", "td_r1", "dt_r1", "rdt2", "td_r2", "dt_r2", "v_rdt", "vb_hys", "iq_ch", "iq_sd", "en_hi", "en_hys",
            "boot_i2", "boot_v2", "boot_r", "inv_a", "inv_b",
            // low-side current-mode controllers
            "fb_ref", "cs_ref", "adj_v", "cs_ref2", "adj_clamp", "gm_cs", "gm_hs", "lvl_shift", "cs_amp", "cs_limit", "rt1", "f1", "rt2", "f2", "vcc_reg", "ilim_vcc", "uvlo_vin", "i_ss", "dim_on", "dim_off", "ov_on", "ov_off", "dis_on", "dis_off", "r_dd_hi", "r_dd_lo",
            "k_mon", "mon_clamp", "i_sw_lim", "iq_dim0", "dim_hi", "dim_lo",
            // small parts of one kind each
            "vol_max", "iol", "tpd_hl", "tpd_lh", "k_cd", "vol", "v_cd", "iq_v1", "iq_1", "iq_v2", "iq_2", "i_in", "r_sense", "vih", "vil", "i_lim", "voh_min", "vol_neg", "gain_db", "r_in", "bw", "voh", "r_out", "v_cm", "v_drop", "r_nr", "r_load", "i_led", "r_adj", "i_adj", "r_vref", "i_vref", "dim_hys", "v_led",
            "g_r1", "g_a1", "g_z1", "g_r2", "g_a2", "g_z2", "g_r3", "g_a3", "g_z3", "g_r4", "g_a4", "g_z4", "g_r5", "g_a5", "g_z5", "g_r6", "g_a6", "g_z6", "g_r7", "g_a7", "g_z7", "g_r8", "g_a8", "g_z8", "g_r9", "g_a9", "g_z9", "g_r10", "g_a10", "g_z10", "g_r11", "g_a11", "g_z11", "g_r12", "g_a12", "g_z12", "g_r13", "g_a13", "g_z13",
            // LED drivers with an analog adjust pin
            "adj_ratio", "adj_v1", "adj_i1", "adj_v2", "adj_i2", "adj_row", "vref_row",
            // the pins of a dual MOSFET
            "pin_d1", "pin_d1b", "pin_g1", "pin_s1", "pin_d2", "pin_d2b", "pin_g2", "pin_s2",
        ];
        let raw: Value = serde_json::from_str(&facts_json()).expect("facts json");
        // facts conventions: md lines are 1-based; the file names its source and carries no item name
        let about = raw["about"].as_str().expect("about");
        assert!(about.contains("1-based"), "about states the line convention: {about}");
        assert!(!about.contains("(V10)") && !about.contains("V10"), "no item name in the facts: {about}");
        let mut nvalues = 0;
        for (id, p) in raw["parts"].as_object().expect("parts") {
            assert!(!id.is_empty());
            let doc = p["doc"].as_str().expect("doc");
            assert!(doc.ends_with(".md") || doc.ends_with(".pdf"), "doc of {id}: {doc}");
            for (k, x) in p["values"].as_object().expect("values") {
                nvalues += 1;
                assert!(allowed_keys.contains(&k.as_str()), "{id}: key {k}");
                assert!(x["v"].is_number(), "{id}.{k} is not a number");
                assert!(x["page"].is_u64(), "{id}.{k} has no page: {}", x["page"]);
                assert!(x["line"].is_u64(), "{id}.{k} has no line");
                // md lines are 1-based: an editor line number, never 0
                assert!(x["line"].as_u64().unwrap() >= 1, "{id}.{k}: line {} is not 1-based", x["line"]);
                assert_eq!(x["doc"].as_str(), Some(doc), "{id}.{k} doc");
                let unit = x["unit"].as_str().expect("unit");
                assert!(unit.len() <= 6, "{id}.{k}: unit {unit:?} looks like text");
                // a value holds a number, a short unit, document, page and line only: no prose field
                for fld in x.as_object().unwrap().keys() {
                    assert!(["v", "unit", "doc", "page", "line"].contains(&fld.as_str()), "{id}.{k}: field {fld}");
                }
            }
            for m in p["missing"].as_array().expect("missing") {
                assert!(allowed_missing.contains(&m.as_str().unwrap_or("")), "{id}: missing key {m}");
            }
        }
        assert!(nvalues >= 200, "values: {nvalues}");
        // no datasheet prose: the only strings outside ids, part numbers, families, doc paths and short unit/key
        // names are absent -- the file has no free-text field at all
        for (id, p) in raw["parts"].as_object().expect("parts") {
            for fld in p.as_object().unwrap().keys() {
                assert!(["mpn", "family", "template", "doc", "pages", "values", "missing"].contains(&fld.as_str()), "{id}: field {fld}");
            }
            assert!(p["mpn"].as_str().map(|s| s.len() <= 40).unwrap_or(false), "{id}: mpn");
            assert!(p["doc"].as_str().map(|s| s.len() <= 60).unwrap_or(false), "{id}: doc");
        }
    }

    #[test]
    fn gate_driver_half_bridge_record() {
        let f = pf("gatedrv", "ti/UCC27712.md", &[
            ("vdd_uvlo", 8.9, 5), ("vdd_hys", 0.5, 5), ("vb_uvlo", 8.2, 5), ("vth", 2.0, 5), ("vhys", 0.8, 5),
            ("src_a", 1.8, 1), ("snk_a", 2.8, 1), ("tpd", 100.0, 1), ("interlock", 1.0, 1), ("deadtime", 150.0, 1),
        ], &[]);
        let j = job("UCC27712_TRANS", "opamp");
        let o = fit_gatedrv(&j, &pins(&["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"]), &f).expect("record");
        assert_eq!(o.status, "fit");
        assert_eq!(o.family, "datasheet-gatedrv");
        assert!(o.built_from_datasheet);
        assert!(!o.over_limit, "{}", o.detail);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "gatedrv");
        assert_eq!(e["variant"], "half_bridge");
        // engine pin order HIN, LIN, VDD, GND, HO, HS, LO, VB -> subckt HI, LI, VDD, COM, HO, HS, LO, HB
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 5, 6, 7, 4]));
        assert_eq!(e["p"]["vdd_uvlo"], 8.9);
        // the edge takes 0.98 ns to 10 %; the dead time runs from the other output, it is not added to the delay
        assert!((e["p"]["tpd"].as_f64().unwrap() - 99.02e-9).abs() < 1e-14);
        assert!((e["p"]["dt_min"].as_f64().unwrap() - 1.5e-7).abs() < 1e-16);
        assert!(e["p"].get("deadtime").is_none());
        // rising threshold 2.0 V with 0.8 V hysteresis; 1.8 A at the 12 V supply of the test
        assert!(close(e["p"]["vth"].as_f64().unwrap(), 1.6) && close(e["p"]["src_a"].as_f64().unwrap(), 1.5), "{e}");
        let how = o.detail;
        assert!(how.starts_with("built from datasheet values (ti/UCC27712.md p. 1, 5)"), "{how}");
        assert!(how.contains("VDD UVLO 8.9 V") && how.contains("dead time 150 ns"), "{how}");
        assert!(how.contains("worst residual"), "{how}");
    }

    #[test]
    fn gate_driver_low_side_and_missing_figures() {
        // UCC27517: IN+, IN-, GND, OUT, VDD: IN- is not modelled and is named; vth/vhys/tpd come from the facts
        let f = pf("gatedrv", "ti/UCC27517.md", &[
            ("vdd_uvlo", 4.2, 5), ("vdd_hys", 0.3, 5), ("src_a", 4.0, 1), ("snk_a", 4.0, 1), ("tpd", 13.0, 1), ("vth", 2.2, 5), ("vhys", 1.0, 5),
        ], &[]);
        let o = fit_gatedrv(&job("UCC27517_TRANS", "opamp"), &pins(&["IN+", "IN-", "GND", "OUT", "VDD"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "low");
        assert_eq!(e["pins"], json!([0, 4, 2, 3]));
        assert!(close(e["p"]["src_a"].as_f64().unwrap(), 4.0 / 1.2), "{e}");
        assert!(o.detail.contains("not modelled, left open: IN- (pin 1)"), "{}", o.detail);
        // missing figures are listed and NOT set (never guessed): LM5100B-like low with missing vth
        let g = pf("gatedrv", "ti/LM5100B.md", &[
            ("vdd_uvlo", 6.9, 7), ("vdd_hys", 0.5, 7), ("src_a", 2.0, 7), ("snk_a", 2.0, 7), ("tpd", 25.0, 1),
        ], &["vth"]);
        let o2 = fit_gatedrv(&job("LM5100B", "opamp"), &pins(&["HI", "LI", "VDD", "VSS", "HO", "HS", "LO", "HB"]), &g).expect("record");
        let e2 = o2.equiv.unwrap();
        assert!(e2["p"].get("vth").is_none(), "vth must not be guessed");
        // no silent default: the record names the engine default it assumes
        assert!(o2.detail.contains("input threshold: the md gives no usable typical; the block default 1.65 V assumed"), "{}", o2.detail);
    }

    #[test]
    fn gate_driver_without_a_clean_pin_map_has_no_record() {
        let f = pf("gatedrv", "ti/TPS51604.md", &[("tpd", 25.0, 1)], &["vdd_uvlo"]);
        // single PWM input half-bridge driver: no HIN/LIN pair, so no gatedrv variant
        assert!(fit_gatedrv(&job("TPS51604", "regulator"), &pins(&["PWM", "SW", "DRVH", "DRVL", "BST", "VDD", "PwrPAD", "SKIP_N", "GND"]), &f).is_none());
        // dual independent low-side driver (two inputs, two outputs)
        let g = pf("gatedrv", "ti/LM51102M.md", &[("tpd", 25.0, 1)], &[]);
        assert!(fit_gatedrv(&job("LM5110_2M", "regulator"), &pins(&["IN_A", "IN_B", "nSHDN", "IN_REF", "VCC", "OUT_A", "OUT_B", "VEE"]), &g).is_none());
        // split outputs P_OUT / N_OUT
        let h = pf("gatedrv", "ti/LM5114B.md", &[("tpd", 12.0, 1)], &[]);
        assert!(fit_gatedrv(&job("LM5114B", "regulator"), &pins(&["IN", "INB", "VDD", "P_OUT", "N_OUT", "VSS"]), &h).is_none());
    }

    #[test]
    fn tvs_unidirectional_pairs() {
        let f = pf("two_terminal", "ti/TVS0500.md", &[
            ("vbr", 7.9, 6), ("vclamp", 9.2, 3), ("ipp", 43.0, 3), ("cj", 155.0, 1), ("vrwm", 5.0, 3), ("leak_nA", 0.07, 3), ("bidirectional", 0.0, 3),
        ], &[]);
        let o = fit_diode(&job("TVS0500_TRANS", "other"), &pins(&["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "multi");
        assert_eq!(e["nodes"], 0);
        // one clamp on the first pair, the other pins of each node tied to it
        let units = e["units"].as_array().unwrap();
        assert_eq!(units.iter().map(|u| u["type"].as_str().unwrap()).collect::<Vec<_>>(), ["diode", "res", "res", "res", "res"]);
        assert_eq!(units[0]["pins"], json!([3, 0]));
        assert_eq!((&units[1]["pins"], &units[4]["pins"]), (&json!([0, 1]), &json!([3, 5])));
        assert!((units[0]["p"]["bv"].as_f64().unwrap() - 7.9).abs() < 0.1, "{}", units[0]);
        // the capacitance is that of the whole part, at the bias of the test (none given: 0 V)
        assert!((units[0]["p"]["cj0"].as_f64().unwrap() / 155e-12 - 1.0).abs() < 0.02, "{}", units[0]);
        assert!(o.detail.contains("unidirectional clamp, 3 IN/GND pin pairs"), "{}", o.detail);
        assert!(o.detail.starts_with("built from datasheet values (ti/TVS0500.md p. 1, 3, 6)"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
    }

    #[test]
    fn tvs_bidirectional_gives_an_antiseries_pair() {
        let f = pf("two_terminal", "ti/TVS0701.md", &[
            ("vbr", 10.0, 6), ("vclamp", 11.0, 3), ("ipp", 30.0, 3), ("cj", 77.0, 1), ("cj_v", 7.0, 6), ("vrwm", 7.0, 3), ("leak_nA", 0.25, 3), ("bidirectional", 1.0, 3),
        ], &[]);
        let o = fit_diode(&job("TVS0701_TRANS", "other"), &pins(&["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!((&e["type"], &e["nodes"]), (&json!("multi"), &json!(1)));
        let units = e["units"].as_array().unwrap();
        assert_eq!(units.len(), 8);
        assert_eq!((&units[0]["pins"], &units[1]["pins"]), (&json!([9, 0]), &json!([9, 4])));
        // the forward drop of the second diode is part of the 10 V, and 7 V of bias shrink the junction capacitance
        let p = &units[0]["p"];
        assert!(p["bv"].as_f64().unwrap() < 9.8 && p["cj0"].as_f64().unwrap() > 1.5 * 77e-12, "{p}");
        assert!(o.detail.contains("bidirectional clamp, one anti-series pair, 4 IN/GND pin pairs"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
    }

    #[test]
    fn tpd_bidirectional_esd_diode() {
        let f = pf("two_terminal", "ti/TPD1E01B04DPL.md", &[
            ("vbr", 6.4, 6), ("vclamp", 15.0, 1), ("ipp", 16.0, 1), ("cj", 0.19, 1), ("vrwm", 3.6, 6), ("bidirectional", 1.0, 1),
        ], &[]);
        let o = fit_diode(&job("TPD1E01B04DPL", "zener"), &pins(&["IO1", "IO2"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "multi");
        assert_eq!(e["nodes"], 1);
        let units = e["units"].as_array().unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0]["pins"], json!([2, 0]));
        assert_eq!(units[1]["pins"], json!([2, 1]));
        assert!((units[0]["p"]["cj0"].as_f64().unwrap() / 0.38e-12 - 1.0).abs() < 0.05, "{:?}", units[0]["p"]["cj0"]);
        assert!(o.detail.contains("bidirectional clamp, one anti-series pair"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
    }

    #[test]
    fn schottky_two_point_fit_and_intermediate_residual() {
        let f = pf("two_terminal", "ti/VB40100CE34W.md", &[
            ("vrr", 100.0, 2), ("if", 5.0, 2), ("vf", 0.47, 2), ("if2", 20.0, 2), ("vf2", 0.61, 2), ("if3", 10.0, 2), ("vf3", 0.54, 2),
        ], &["cj"]);
        let o = fit_diode(&job("VB40100C-E3/4W_1", "other"), &pins(&["A", "K"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "diode");
        assert_eq!(e["pins"], json!([0, 1]));
        let is = e["p"]["is"].as_f64().unwrap();
        let rs = e["p"]["rs"].as_f64().unwrap();
        assert_eq!(e["p"]["bv"], 100.0 / INSIDE);
        assert!(e["p"].get("cj0").is_none(), "cj missing must not be guessed");
        for (i, v) in [(5.0f64, 0.47f64), (20.0, 0.61)] {
            let model = VT25 * (i / is).ln() + i * rs;
            assert!((model - v).abs() < 1e-9, "VF fit at {i} A: {model} vs {v}");
        }
        // the intermediate 10 A point is the real residual: a few percent of the 10 % VF limit
        let model10 = VT25 * (10.0 / is).ln() + 10.0 * rs;
        let r10 = (model10 - 0.54).abs() / 0.54;
        assert!(r10 > 0.01 && r10 < 0.10, "10 A residual {r10}");
        assert!(o.err > 0.1 && o.err < 1.0, "err {} should be a fraction of the limit", o.err);
        assert!(!o.over_limit);
        assert!(o.detail.contains("no usable typical in the md (the block's own default then applies): cj"), "{}", o.detail);
    }

    #[test]
    fn a_wrong_key_figure_is_reported_over_limit_not_hidden() {
        // clamp far below VBR: RS clamps at 0 and the clamp residual misses its 10 % limit
        let f = pf("two_terminal", "ti/TVS0500.md", &[
            ("vbr", 7.9, 6), ("vclamp", 7.0, 3), ("ipp", 43.0, 3), ("cj", 155.0, 1), ("bidirectional", 0.0, 3),
        ], &[]);
        let o = fit_diode(&job("TVS0500_TRANS", "other"), &pins(&["IN", "GND"]), &f).expect("record");
        assert!(o.over_limit, "err {} must be over the limit: {}", o.err, o.detail);
        assert!(o.err > 1.0);
        assert!(o.detail.contains("clamp voltage"), "{}", o.detail);
    }

    #[test]
    fn reference_shunt_and_series() {
        // LM4040C25: 2-pin shunt, 2.5 V, 0.3 ohm
        let f = pf("reference", "ti/LM4040C25.md", &[("vref", 2.5, 4), ("rout", 0.3, 4)], &[]);
        let o = fit_reference(&job("LM4040C25_TRANS", "reference"), &pins(&["CATHODE", "ANODE"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "vref");
        assert_eq!((&e["variant"], &e["pins"]), (&json!("shunt"), &json!([0, 1, 0]))); // cathode, anode, reference on the cathode
        assert_eq!((&e["p"]["v"], &e["p"]["zka"]), (&json!(2.5), &json!(0.3)));
        assert!(!o.over_limit, "{}", o.detail);
        assert!(o.detail.contains("shunt reference: VZ 2.5 V"), "{}", o.detail);
        // REF6045: 8-pin series reference: force output / force ground, sense + EN + SS + FILT not modelled
        let g = pf("reference", "ti/REF6045.md", &[("vref", 4.5, 6), ("rout", 0.05, 5), ("ilim", 0.0105, 5)], &["iq", "lnr"]);
        let o2 = fit_reference(&job("REF6045", "reference"), &pins(&["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]), &g).expect("record");
        let e2 = o2.equiv.unwrap();
        assert_eq!(e2["type"], "reg");
        assert_eq!(e2["variant"], "ref");
        assert_eq!(e2["pins"], json!([0, 5, 6]));
        assert_eq!(e2["p"]["vset"], 4.5);
        assert_eq!(e2["p"]["rout"], 0.05);
        assert_eq!(e2["p"]["ilim"], 0.0105);
        assert!(e2["p"].get("iq").is_none() && e2["p"].get("lnr").is_none(), "missing figures must not be guessed");
        assert!(
            o2.detail.contains("quiescent current: the md gives no usable typical; the block default 1 mA assumed")
                && o2.detail.contains("line regulation: the md gives no usable typical; the block default 0 mV/V assumed"),
            "{}",
            o2.detail
        );
        assert!(o2.detail.contains("not modelled: EN, FILT, SS, OUT_S, GND_S"), "{}", o2.detail);
    }

    #[test]
    fn power_mosfet_from_two_rds_points_and_body_diode() {
        let f = pf("mosfet", "onsemi/NCV8411.md", &[
            ("vto", 1.8, 3), ("rds_on", 0.023, 3), ("rds_vgs", 10.0, 3), ("rds_on2", 0.028, 3), ("rds_vgs2", 5.0, 3),
            ("vsd", 0.8, 3), ("vsd_i", 5.0, 3), ("vbr", 46.0, 3),
        ], &["gm", "ciss", "crss", "coss"]);
        let o = fit_mosfet(&job("NCV8411", "other"), &pins(&["D", "G", "S", "Tj", "Tc", "Ta"]), &f).expect("record");
        let e = o.equiv.unwrap();
        // the transistor and its body diode, source to drain, outside RD
        let u = &e["units"];
        assert_eq!((&u[0]["type"], &u[0]["variant"], &u[0]["pins"]), (&json!("nmos"), &json!("power"), &json!([0, 1, 2])));
        assert_eq!((&u[1]["type"], &u[1]["pins"], &u[1]["p"]["bv"]), (&json!("diode"), &json!([2, 0]), &json!(46.0)));
        let is = u[1]["p"]["is"].as_f64().unwrap();
        assert!((VT25 * (5.0 / is).ln() - 0.8).abs() < 1e-9, "body diode at 5 A");
        assert_eq!(u[0]["p"]["bodyDiode"], 0.0);
        assert!(u[0]["p"]["vto"].as_f64().unwrap() < 1.8, "1.8 V is the gate voltage at the test current: {}", u[0]["p"]);
        assert!(o.detail.contains("V(BR)DSS 46 V at 250 uA") && o.how.contains("breakdown 46 V"), "{} {}", o.detail, o.how);
        assert!(o.detail.contains("thermal pin Tj, thermal pin Tc, thermal pin Ta"), "{}", o.detail);
        assert!(o.detail.contains("no usable typical in the md (the block's own default then applies): gm, ciss, crss, coss"), "{}", o.detail);
        assert!(!o.over_limit && o.err < 0.1, "{}", o.detail);
    }

    #[test]
    fn power_mosfet_numeric_pins_use_the_datasheet_pin_configuration() {
        // 2N7002: datasheet pin configuration 1 = Gate, 2 = Source, 3 = Drain; Rds(on) and gm give KP and RD
        let f = pf("mosfet", "ti/2N70020.md", &[
            ("vto", 2.0, 3), ("rds_on", 5.0, 3), ("rds_vgs", 10.0, 3), ("gm", 0.2, 3), ("gm_id", 0.2, 3), ("ciss", 6e-11, 3),
            ("vbr", 90.0, 3), ("pin_g", 1.0, 3), ("pin_s", 2.0, 3), ("pin_d", 3.0, 3),
        ], &["crss", "coss", "vsd"]);
        let o = fit_mosfet(&job("2N7002_0", "nmos"), &pins(&["1", "2", "3"]), &f).expect("record");
        let e = o.equiv.unwrap();
        // engine pins [d, g, s] = subckt pins [3, 1, 2] = indices [2, 0, 1]
        let u = &e["units"];
        assert_eq!((&u[0]["pins"], &u[1]["pins"]), (&json!([2, 0, 1]), &json!([1, 2])));
        let kp = u[0]["p"]["kp"].as_f64().unwrap();
        assert!(((2.0 * kp * 0.2).sqrt() - 0.2).abs() < 1e-9, "gm at 200 mA");
        assert!(u[1]["p"].get("is").is_none(), "VSD missing must not be guessed");
        assert_eq!(u[0]["p"]["cgs"], 6e-11);
        assert!(o.detail.contains("the whole Ciss lies between gate and source"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
        // numeric pins without a pin configuration in the datasheet: no record
        let g = pf("mosfet", "x.md", &[("vto", 2.0, 1), ("rds_on", 5.0, 1), ("rds_vgs", 10.0, 1)], &[]);
        assert!(fit_mosfet(&job("2N7002_0", "nmos"), &pins(&["1", "2", "3"]), &g).is_none());
    }

    #[test]
    fn tri_state_buffer_record() {
        let f = pf("tri_buffer", "ti/SN74LVC125ABUF.md", &[("tpd", 2.5, 6)], &[]);
        let o = fit_tri(&job("SN74LVC125A_BUF", "logic"), &pins(&["A", "OE", "Y", "VCC", "GND"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "gate");
        assert_eq!(e["variant"], "tri_buf_p");
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]));
        assert_eq!(e["p"]["family"], "lvc");
        // 2.5 ns to the middle of the output edge, which starts after the delay of the block
        assert!((e["p"]["tpd"].as_f64().unwrap() - 1.49e-9).abs() < 1e-11 && !o.over_limit, "{} {}", e["p"], o.detail);
        assert_eq!(o.family, "datasheet-gate");
        assert!(o.detail.contains("tri-state buffer"), "{}", o.detail);
        // an active-high '126 enable or a non-LVC family has no block here
        let g = pf("tri_buffer", "x.md", &[("tpd", 2.5, 1)], &[]);
        assert!(fit_tri(&job("SN74LVC126A", "logic"), &pins(&["A", "OE", "Y", "VCC", "GND"]), &g).is_none());
    }

    #[test]
    fn murata_part_number_gives_a_nominal_inductor() {
        // codes: 100M = 10 uH 20 %, 1R5N = 1.5 uH 30 %, R47M = 0.47 uH 20 %, 221M = 220 uH, 101J = 100 uH 5 %
        for (mpn, uh, tol) in [
            ("1217ASH100M", 10.0, "±20 %"),
            ("1217ASH1R5N", 1.5, "±30 %"),
            ("1217ASHR47N", 0.47, "±30 %"),
            ("LQH2HPH100MGR", 10.0, "±20 %"),
            ("LQH32MN100J23", 10.0, "±5 %"),
            ("DFE18SANR24ME0", 0.24, "±20 %"),
            ("MDH7045C221MA", 220.0, "±20 %"),
            ("MDH10060C102MB", 1000.0, "±20 %"),
            ("FCUL0530R36M", 0.36, "±20 %"),
            ("B1047AS101M", 100.0, "±20 %"),
        ] {
            let o = fit_partnum(&job(mpn, "other"), &pins(&["port1", "port2"])).unwrap_or_else(|| panic!("{mpn}"));
            assert_eq!(o.family, "partnum-inductor");
            assert_eq!(o.class.as_deref(), Some("functional"));
            assert!(!o.built_from_datasheet);
            assert_eq!(o.err, 0.0);
            assert_eq!(o.limit, 0.0);
            let e = o.equiv.unwrap();
            assert_eq!(e["type"], "ind");
            assert_eq!(e["pins"], json!([0, 1]));
            let l = e["p"]["l"].as_f64().unwrap();
            assert!((l - uh * 1e-6).abs() < 1e-12, "{mpn}: {l} vs {uh}uH");
            // nothing invented: the record carries only the inductance
            let keys: Vec<&str> = e["p"].as_object().unwrap().keys().map(|k| k.as_str()).collect();
            assert_eq!(keys, vec!["l"], "{mpn}: {keys:?}");
            assert!(o.detail.starts_with("nominal value from the part number:"), "{}", o.detail);
            assert!(o.detail.contains(tol), "{}", o.detail);
            assert!(o.detail.contains("no ESR, ESL or DCR modelled"), "{}", o.detail);
        }
        // the rule needs the Murata two-terminal pin names; other 2-pin encrypted parts are not touched
        assert!(fit_partnum(&job("1217ASH100M", "other"), &pins(&["1", "2"])).is_none());
        assert!(fit_partnum(&job("BAT54_UCC2897A", "other"), &pins(&["port1", "port2"])).is_none());
        assert!(fit_partnum(&job("CSD88537ND", "other"), &pins(&["1", "2", "3", "4", "5", "6", "7", "8"])).is_none());
        assert!(fit_partnum(&job("749010310", "other"), &pins(&["port1", "port2"])).is_none());
        assert!(fit_partnum(&job("OCPT_Series_214_140214247000", "other"), &pins(&["port1", "port2"])).is_none());
    }

    #[test]
    fn unknown_pin_sets_and_have_no_facts_stay_open() {
        // BAT54_UCC2897A: pins 1 / 3 give no anode / cathode polarity
        assert!(fit_diode(&job("BAT54_UCC2897A", "other"), &pins(&["1", "3"]), &pf("two_terminal", "ti/BAT54UCC2897A.md", &[("vrr", 30.0, 1)], &["vf", "if", "cj"])).is_none());
        // a part with no facts and no part-number code is not built
        let family = EncryptedFamily;
        let j = job("LM5105", "regulator");
        assert!(family.fit(&j, &pins(&["VDD", "HB", "HO", "HS", "RDT", "EN", "IN", "VSS", "LO"])).is_none());
        // the family name is the stage name; the record families carry "datasheet-" or "partnum-"
        assert_eq!(family.name(), "datasheet");
    }

    #[test]
    fn the_a_version_of_the_half_bridge_driver_has_its_own_current() {
        let o = real("9793d6e0e4ff5be6", "LM5100A_TRAN", &["Vdd", "HI", "LI", "Vss", "HB", "HO", "HS", "LO"]);
        // 3 A of the A version, a fifth more than what the block sets, as in every driver record
        let e = o.equiv.as_ref().unwrap();
        assert!(e["variant"] == "half_bridge" && close(e["p"]["src_a"].as_f64().unwrap(), 2.5) && close(e["p"]["snk_a"].as_f64().unwrap(), 2.5), "{e}");
        assert!(!o.over_limit, "{}", o.detail);
    }

    #[test]
    fn a_datasheet_limit_is_a_one_sided_check() {
        assert_eq!((at_most(0.7, 0.8), at_least(110.0, 100.0)), (0.0, 0.0));
        assert!((at_most(0.88, 0.8) - 0.1).abs() < 1e-12 && (at_least(90.0, 100.0) - 0.1).abs() < 1e-12);
    }

    #[test]
    fn load_switch_plain_record() {
        // NCV84140 pin set: VD supply, IN logic input, OUT power output, GND; CS/CS_EN/thermal pins left open
        let f = pf("loadsw", "onsemi/NCV84140.md", &[
            ("ron", 0.14, 4), ("von", 2.1, 4), ("iq", 0.0019, 4), ("slew_on", 0.27, 4), ("qod", 0.0, 0), ("vin_min", 4.0, 4), ("vin_max", 28.0, 4),
        ], &[]);
        let o = fit_loadsw(&job("NCV84140", "other"), &pins(&["VD", "IN", "CS", "CS_EN", "Tjunc", "TC", "TA", "OUT", "GND"]), &f).expect("record");
        assert_eq!(o.family, "datasheet-loadsw");
        assert!(o.built_from_datasheet);
        assert!(!o.over_limit, "{}", o.detail);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "loadsw");
        assert_eq!(e["variant"], "loadsw");
        // engine pins [VIN, VOUT, ON, GND] = subckt [VD, OUT, IN, GND]
        assert_eq!(e["pins"], json!([0, 7, 1, 8]));
        assert_eq!(e["p"]["ron"], 0.14);
        assert_eq!(e["p"]["von"], 2.1);
        assert_eq!(e["p"]["qod"], 0.0);
        assert!(e["p"].get("t_rise").is_none(), "slew rate only: no rise time to set");
        let how = &o.detail;
        assert!(how.starts_with("built from datasheet values (onsemi/NCV84140.md p. 4)"), "{how}");
        assert!(how.contains("load switch (loadsw block)"), "{how}");
        assert!(how.contains("quiescent current 1.9 mA not modelled"), "{how}");
        assert!(how.contains("slew rate of 0.27 V/us, not a rise time"), "{how}");
        assert!(how.contains("not modelled, left open: CS (pin 2), CS_EN (pin 3), Tjunc (pin 4), TC (pin 5), TA (pin 6)"), "{how}");
        assert!(how.contains("residual"), "{how}");
    }

    #[test]
    fn load_switch_plain_with_a_fixed_current_limit() {
        // TPS2530: 5 pins, fixed current limit (1 A) and a fault flag
        let f = pf("loadsw", "ti/TPS2530.md", &[
            ("ron", 0.097, 4), ("von", 2.0, 4), ("iq", 7.6e-5, 4), ("t_rise", 4.5e-4, 5), ("qod", 0.0, 0), ("ilim", 1.0, 4),
        ], &[]);
        let o = fit_loadsw(&job("TPS2530_TRANS", "other"), &pins(&["FLT_B", "EN", "IN", "OUT", "GND"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "loadsw");
        assert_eq!(e["pins"], json!([2, 3, 1, 4]));
        // 450 us from 10 % to 90 %, 0.608 of the block's smooth step
        assert!((e["p"]["t_rise"].as_f64().unwrap() / 4.5e-4 - 1.0 / 0.6084).abs() < 1e-3, "{:?}", e["p"]["t_rise"]);
        assert_eq!(e["p"]["ilim"], 1.0);
        assert!(!o.over_limit, "{}", o.detail);
        assert!(o.detail.contains("current limit 1 A") && !o.detail.contains("current limit 1 A not modelled"), "{}", o.detail);
        assert!(o.detail.contains("output rise/ramp time 450 us"), "{}", o.detail);
        assert!(o.detail.contains("not modelled, left open: FLT_B (pin 0)"), "{}", o.detail);
    }

    #[test]
    fn efuse_record_with_current_limit_rows_and_a_real_residual() {
        // TPS1653: power pins IN_0.. / OUT_0.., SHDN_N is the enable, ILIM sets the limit
        let f = pf("loadsw", "ti/TPS1653TOP.md", &[
            ("ron", 0.03044, 6), ("von", 2.0, 6), ("iq", 0.00138, 6), ("t_rise", 4.95e-4, 7),
            ("ilim", 0.6, 6), ("r_ilim", 30000.0, 6), ("ilim2", 2.0, 6), ("r_ilim2", 9000.0, 6), ("ilim3", 4.5, 6), ("r_ilim3", 4020.0, 6),
            ("t_flt", 0.162, 7), ("vin_min", 4.5, 6), ("vin_max", 58.0, 6), ("qod", 0.0, 0),
        ], &[]);
        let p = pins(&["dVdT", "EN_N", "FLT_N", "GND", "ILIM", "IMON", "IN_0", "IN_1", "IN_2", "MODE", "NC_0", "NC_1", "NC_2", "OUT_0", "OUT_1", "OUT_2", "P_IN", "PGOOD", "PowerPad", "SHDN_N", "UVLO"]);
        let o = fit_loadsw(&job("TPS1653_TOP", "other"), &p, &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "loadsw");
        assert_eq!(e["variant"], "efuse");
        // engine pins [VIN, VOUT, EN, ILIM, GND] = subckt [IN_0, OUT_0, SHDN_N, ILIM, GND]
        assert_eq!(e["pins"], json!([6, 13, 19, 4, 3]));
        assert_eq!(e["p"]["k_ilim"], 18000.0);
        assert!(close(e["p"]["t_flt"].as_f64().unwrap(), 0.162), "{:?}", e["p"]["t_flt"]);
        assert!(close(e["p"]["t_rise"].as_f64().unwrap(), 4.95e-4 / 0.8), "{:?}", e["p"]["t_rise"]);
        // R_ILIM 9 kOhm gives exactly 2 A; 4.02 kOhm gives 4.4776 A vs 4.5 A: the real residual
        assert!(o.err > 0.03, "err {} how {}", o.err, o.detail);
        assert!(!o.over_limit);
        let how = &o.detail;
        assert!(how.contains("current limit 0.6 A at R_ILIM = 30000 ohm (k_ilim = 18000 A*ohm; 2 A at 9000 ohm; 4.5 A at 4020 ohm)"), "{how}");
        assert!(how.contains("current-limit timeout 162 ms"), "{how}");
        assert!(how.contains("input range 4.5 - 58 V"), "{how}");
        assert!(how.contains("worst residual"), "{how}");
        assert!(how.contains("not modelled, left open: dVdT (pin 0), EN_N (pin 1), FLT_N (pin 2), IMON (pin 5)"), "{how}");
    }

    #[test]
    fn efuse_rows_give_a_small_residual_and_notes() {
        // TPS2511: ILIM_SET sets the limit; RDCHG 500 ohm; quiescent current given but not modelled
        let f = pf("loadsw", "ti/TPS2511.md", &[
            ("ron", 0.07, 5), ("von", 1.1, 5), ("iq", 1.8e-4, 5), ("t_rise", 0.001, 5),
            ("ilim", 1.16, 5), ("r_ilim", 44200.0, 5), ("ilim2", 2.3, 5), ("r_ilim2", 22100.0, 5), ("ilim3", 3.025, 5), ("r_ilim3", 16900.0, 5),
            ("rdis", 500.0, 5), ("qod", 1.0, 0),
        ], &[]);
        let o = fit_loadsw(&job("TPS2511", "other"), &pins(&["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "efuse");
        assert_eq!(e["pins"], json!([4, 6, 3, 5, 8]));
        assert!(close(e["p"]["k_ilim"].as_f64().unwrap(), 51272.0), "{:?}", e["p"]["k_ilim"]);
        assert!(o.err > 0.04 && !o.over_limit, "err {} how {}", o.err, o.detail);
        assert!(o.detail.contains("output discharge 500 ohm not modelled (the block's QOD is 100 ohm)"), "{}", o.detail);
        assert!(o.detail.contains("quiescent current 0.18 mA not modelled"), "{}", o.detail);
        assert!(o.detail.contains("not modelled, left open: PWPD (pin 0), DM (pin 1), DP (pin 2), CS_B (pin 7)"), "{}", o.detail);
    }

    #[test]
    fn load_switch_without_a_clean_pin_set_has_no_record() {
        // external-FET controller with a GATE pin (NCV459 has a GATE capacitor and a BIAS rail)
        let f = pf("loadsw", "onsemi/NCV459.md", &[("ron", 0.023, 3), ("von", 0.9, 3), ("t_rise", 0.0015, 3), ("qod", 1.0, 0)], &[]);
        assert!(fit_loadsw(&job("NCV459", "other"), &pins(&["BIAS", "IN", "EN", "GND", "OUT", "GATE"]), &f).is_none());
        // ideal-diode bridge controller: IN1/IN2, OUTP/OUTN, no GND
        let g = pf("loadsw", "ti/LM74680.md", &[("qod", 0.0, 0)], &["ron", "t_rise", "von"]);
        assert!(fit_loadsw(&job("LM74680", "other"), &pins(&["BG1", "BG2", "EN", "IN1", "IN2", "OUTN", "OUTP", "TG1", "TG2"]), &g).is_none());
        // USB charging-port controller with no power output pin
        let h = pf("loadsw", "ti/TPS2513A.md", &[("qod", 1.0, 0), ("vin_min", 4.5, 1), ("vin_max", 5.5, 1)], &["ron", "t_rise", "von"]);
        assert!(fit_loadsw(&job("TPS2513A_TRANS", "other"), &pins(&["DM1", "DM2", "DP1", "DP2", "GND", "IN"]), &h).is_none());
        // eFuse whose enable pin is VEN/UVLO or whose current limit needs IREF/IMON/ILIM: no single enable/limit
        let k = pf("loadsw", "ti/TPS25985X.md", &[("ron", 0.000582, 1), ("qod", 1.0, 0)], &["t_rise", "von", "ilim", "r_ilim"]);
        assert!(fit_loadsw(&job("TPS25985X_TRANS", "other"), &pins(&["CMPM", "CMPOUT", "CMPP", "DNC1", "DNC2", "dVdT", "FLTB", "GND", "ILIM", "IMON", "IREF", "ITIMER", "MODE", "PG", "SWEN", "TEMP", "VDD", "VEN/UVLO", "VIN_0", "VIN_1", "VIN_2", "VIN_3", "VOUT_0", "VOUT_1", "VOUT_2", "VOUT_3"]), &k).is_none());
        // numeric-pin smart low-side driver: no named power pins
        let m = pf("loadsw", "onsemi/NCV8402.md", &[("ron", 0.165, 1)], &["t_rise", "von"]);
        assert!(fit_loadsw(&job("NCV8402", "other"), &pins(&["1", "2", "3", "4", "5", "6"]), &m).is_none());
    }

    #[test]
    fn supervisor_reset_record() {
        // LM3724: reset threshold and timeout from the md, open-drain active-low output, MR and the second ground
        // pin left open
        let f = pf("supervisor", "ti/LM37244P63.md", &[
            ("vth", 4.63, 4), ("delay", 0.19, 5), ("open_drain", 1.0, 4), ("active_high", 0.0, 3), ("vin_min", 1.0, 4), ("vin_max", 5.5, 4),
        ], &["hys"]);
        let o = fit_supervisor(&job("LM3724_4P63_TRANS", "other"), &pins(&["RESET_N", "VCC", "MR_N", "GND_1", "GND"]), &f).expect("record");
        assert_eq!(o.family, "datasheet-supervisor");
        assert!(o.built_from_datasheet);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "supervisor");
        assert_eq!(e["variant"], "reset");
        // engine pins [VIN, GND, OUT] = subckt [VCC, GND, RESET_N]
        assert_eq!(e["pins"], json!([1, 4, 0]));
        assert_eq!(e["p"]["vth"], 4.63);
        assert!(close(e["p"]["delay"].as_f64().unwrap(), 0.19), "{:?}", e["p"]["delay"]);
        assert_eq!(e["p"]["open_drain"], 1.0);
        assert_eq!(e["p"]["active_high"], 0.0);
        assert!(e["p"].get("hys").is_none(), "hysteresis missing must not be guessed");
        assert!(!o.over_limit, "{}", o.detail);
        let how = &o.detail;
        assert!(how.starts_with("built from datasheet values (ti/LM37244P63.md"), "{how}");
        assert!(how.contains("reset threshold 4.63 V"), "{how}");
        assert!(how.contains("reset timeout 190 ms"), "{how}");
        assert!(how.contains("active-low open-drain reset"), "{how}");
        assert!(how.contains("VCC range 1 - 5.5 V"), "{how}");
        assert!(how.contains("not modelled, left open: MR_N (manual reset, pin 2), GND_1 (ground, pin 3)"), "{how}");
        assert!(how.contains("reset threshold hysteresis: the md gives no usable typical; the block default 0.01 x reset threshold = 46.3 mV assumed"), "{how}");
        assert!(how.contains("residual"), "{how}");
    }

    #[test]
    fn supervisor_without_configuration_or_a_single_reset_has_no_record() {
        // output configuration not in the md (the shared LM3704 datasheet lists both open-drain and push-pull but
        // does not tie them to the X/Y ordering codes): open_drain missing -> no record, never assumed push-pull
        let f = pf("supervisor", "ti/LM3704X2P32.md", &[
            ("vth", 2.32, 6), ("hys", 0.007424, 6), ("delay", 0.2, 6), ("active_high", 0.0, 6), ("vin_min", 1.0, 6), ("vin_max", 5.5, 6),
        ], &["open_drain"]);
        let lmp = pins(&["PFO_N", "RESET_N", "LLO_N", "VCC", "NC_0", "NC_1", "NC_2", "MR_N", "PFI", "GND"]);
        assert!(fit_supervisor(&job("LM3704X_2P32_TRANS", "other"), &lmp, &f).is_none());
        // a 2-output window comparator is not the 3-pin reset/window block
        let g = pf("supervisor", "ti/TPS3700.md", &[("active_high", 0.0, 1)], &["vth", "hys", "delay", "open_drain"]);
        assert!(fit_supervisor(&job("TPS3700_TRANS", "other"), &pins(&["VDD", "INA", "INB", "OUTA", "OUTB", "GND"]), &g).is_none());
        // an LDO with watchdog and reset: not a supervisor block
        let h = pf("supervisor", "onsemi/NCV8518C.md", &[("active_high", 0.0, 1)], &["vth", "hys", "delay", "open_drain"]);
        assert!(fit_supervisor(&job("NCV8518C", "other"), &pins(&["WKU", "GND", "D", "OUT", "IN", "EN", "WDI", "RO"]), &h).is_none());
        // a 3-flag power sequencer: no reset output
        let k = pf("supervisor", "ti/LM3880.md", &[("active_high", 0.0, 1)], &["vth", "hys", "delay", "open_drain"]);
        assert!(fit_supervisor(&job("LM3880_TRANS", "other"), &pins(&["EN", "VCC", "FLAG1", "FLAG2", "FLAG3", "GND"]), &k).is_none());
    }

    #[test]
    fn ldo_fixed_record() {
        // TLV1117LV18: fixed 1.8 V, dropout 570 mV at 1 A, current limit given only as a minimum (1.1 A), line/load
        // regulation in mV over a range, PSRR at 100 Hz, 50 uA quiescent current
        let f = pf("ldo", "ti/TLV1117LV18.md", &[
            ("vset", 1.8, 3), ("vdo", 0.57, 3), ("i_vdo", 1.0, 3), ("ilim_min", 1.1, 4), ("iq", 5e-5, 4), ("psrr_db", 65.0, 5),
            ("line_reg", 0.001, 5), ("line_dvin", 3.2, 5), ("line_vmid", 3.9, 5), ("load_reg", 0.001, 5), ("load_di", 1.0, 5),
            ("vin_min", 2.0, 2), ("vin_max", 5.5, 2),
        ], &[]);
        let o = fit_ldo(&job("TLV1117LV18", "regulator"), &pins(&["IN", "GND", "OUT"]), &f).expect("record");
        assert_eq!(o.family, "datasheet-ldo");
        assert!(o.built_from_datasheet);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "ldo");
        assert_eq!(e["variant"], "fixed3");
        assert_eq!(e["pins"], json!([0, 1, 2]));
        assert_eq!(e["p"]["vset"], 1.8);
        // a minimum: the block limits above it
        assert_eq!(e["p"]["ilim"], 1.1 / INSIDE);
        assert!(close(e["p"]["vdo"].as_f64().unwrap(), 0.57 * 1.1 / INSIDE), "{:?}", e["p"]["vdo"]);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 1e-3 / 3.2 * 1e3), "{:?}", e["p"]["lnr"]);
        assert_eq!(e["p"]["vin_nom"], 3.9);
        assert_eq!(e["p"]["rout"], 0.001);
        assert!(o.err <= 0.5 && !o.over_limit, "{} {}", o.err, o.detail);
        let how = &o.detail;
        assert!(how.starts_with("built from datasheet values (ti/TLV1117LV18.md p. 2-5)"), "{how}");
        assert!(how.contains("for a fixed-output LDO (fixed3 block)"), "{how}");
        assert!(how.contains("VOUT 1.8 V"), "{how}");
        assert!(how.contains("current limit 1.1 A minimum (no typical in the md; the block limits 5 % above it)"), "{how}");
        assert!(how.contains("dropout 570 mV at 1 A (scaled to ilim: "), "{how}");
        assert!(how.contains("line regulation 1 mV over a 3.2 V VIN range (0.3125 mV/V around 3.9 V)"), "{how}");
        assert!(how.contains("load regulation 1 mV over 1 A (1 mOhm)"), "{how}");
    }

    #[test]
    fn ldo_second_ground_and_enable_record() {
        // TPS78342: 5 pins EN, IN, OUT, GND_1, GND_2; GND_2 takes the NC slot; dropout 130 mV at 150 mA; current
        // limit 230 mA typical; VEN(HI) minimum 1.2 V; line/load regulation only as +-1 % (missing)
        let f = pf("ldo", "ti/TPS78342.md", &[
            ("vset", 4.2, 1), ("vdo", 0.13, 5), ("i_vdo", 0.15, 5), ("ilim", 0.23, 5), ("ven_min", 1.2, 5),
            ("vin_min", 2.2, 3), ("vin_max", 5.5, 3),
        ], &["iq", "psrr_db", "line_reg", "load_reg"]);
        let o = fit_ldo(&job("TPS78342_TRANS", "regulator"), &pins(&["EN", "IN", "OUT", "GND_1", "GND_2"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "en5");
        // engine pins [IN, GND, EN, NC, OUT] = subckt [IN=1, GND_1=3, EN=0, GND_2=4, OUT=2]
        assert_eq!(e["pins"], json!([1, 3, 0, 4, 2]));
        assert_eq!(e["p"]["vset"], 4.2);
        assert_eq!(e["p"]["ilim"], 0.23);
        assert!(close(e["p"]["vdo"].as_f64().unwrap(), 0.13 / 0.15 * 0.23), "{:?}", e["p"]["vdo"]);
        assert_eq!(e["p"]["ven_on"], INSIDE * 1.2);
        assert!(o.err <= 0.5 && !o.over_limit, "{} {}", o.err, o.detail);
        let how = &o.detail;
        assert!(how.contains("for a fixed-output LDO (en5 block)"), "{how}");
        assert!(how.contains("GND_2 (second ground, pin 4) is mapped to the block's NC pin"), "{how}");
        assert!(how.contains("enabled from 1.2 V (high-level minimum; the md gives no typical)"), "{how}");
        assert!(how.contains("quiescent current: the md gives no usable typical; the block default 50 uA assumed"), "{how}");
        assert!(
            how.contains("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db")
                && how.contains("line regulation: the md gives no usable typical; the block default 0 mV/V assumed")
                && how.contains("load regulation: the md gives no usable typical; the block default 20 mOhm output resistance assumed"),
            "{how}"
        );
    }

    #[test]
    fn ldo_adjustable_record() {
        // TPS78601: adjustable (FB in the NR_FB pin), 1.225 V reference, 260 uA ground current, current limit
        // only as a 2.4 A minimum, load regulation 7 mV over 1.5 A, enable high minimum 1.7 V
        let f = pf("ldo", "ti/TPS78601.md", &[
            ("vref", 1.225, 5), ("ilim_min", 2.4, 5), ("iq", 2.6e-4, 5), ("load_reg", 0.007, 5), ("load_di", 1.5, 5),
            ("ven_min", 1.7, 5), ("vin_min", 2.7, 3), ("vin_max", 5.5, 3),
        ], &["vdo", "psrr_db", "line_reg"]);
        let o = fit_ldo(&job("TPS78601", "regulator"), &pins(&["EN", "IN", "GND", "OUT", "NR_FB"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "adj5");
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]));
        assert_eq!(e["p"]["vref"], 1.225);
        assert_eq!(e["p"]["ilim"], 2.4 / INSIDE);
        assert!(e["p"].get("vdo").is_none(), "dropout missing must not be guessed");
        assert!(e["p"].get("lnr").is_none());
        // the feedback variant regulates by gm: `rout` did nothing there, so the load regulation was 0
        assert!(e["p"].get("rout").is_none());
        assert!(close(e["p"]["gm"].as_f64().unwrap(), 1.5 / 0.007), "{:?}", e["p"]["gm"]);
        assert_eq!(e["p"]["ven_on"], INSIDE * 1.7);
        assert!(o.err <= 0.5 && !o.over_limit, "{} {}", o.err, o.detail);
        let how = &o.detail;
        assert!(how.contains("for an adjustable LDO (adj5 block)"), "{how}");
        assert!(how.contains("reference 1.225 V (output set by the external divider)"), "{how}");
        assert!(how.contains("NR_FB is the feedback pin"), "{how}");
        assert!(how.contains("dropout voltage: the md gives no usable typical; the block default 0.3 V at ilim assumed"), "{how}");
        assert!(
            how.contains("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db")
                && how.contains("line regulation: the md gives no usable typical; the block default 0 mV/V assumed"),
            "{how}"
        );
    }

    #[test]
    fn ldo_enable_and_percent_regulation_record() {
        // TPS79318: fixed 1.8 V, current limit 285 mA minimum, line regulation 0.05 %/V and load regulation 5 mV
        // over 200 mA; PSRR row names another variant (TPS79328) so it stays missing; dropout/iq not given
        let f = pf("ldo", "ti/TPS79318.md", &[
            ("vset", 1.8, 5), ("ilim_min", 0.285, 5), ("line_pct_v", 0.05, 5), ("load_reg", 0.005, 5), ("load_di", 0.2, 5), ("ven_min", 2.0, 5),
        ], &["vdo", "iq", "psrr_db"]);
        let o = fit_ldo(&job("TPS79318", "regulator"), &pins(&["IN", "GND", "EN", "NR", "OUT"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "en5");
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]));
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 0.9), "{:?}", e["p"]["lnr"]);
        assert!(close(e["p"]["rout"].as_f64().unwrap(), 0.025), "{:?}", e["p"]["rout"]);
        assert_eq!(e["p"]["ven_on"], INSIDE * 2.0);
        assert!(o.err <= 0.5 && !o.over_limit, "{} {}", o.err, o.detail);
        let how = &o.detail;
        assert!(how.contains("NR (noise-reduction pin, pin 3) is mapped to the block's NC pin (no current)"), "{how}");
        assert!(how.contains("line regulation 0.05 %/V (0.9 mV/V at 1.8 V out)"), "{how}");
        assert!(how.contains("load regulation 5 mV over 0.2 A (25 mOhm)"), "{how}");
        assert!(
            how.contains("dropout voltage: the md gives no usable typical; the block default 0.3 V at ilim assumed")
                && how.contains("quiescent current: the md gives no usable typical; the block default 50 uA assumed")
                && how.contains("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db"),
            "{how}"
        );
    }

    #[test]
    fn ldo_typical_zero_load_regulation_reports_the_engine_minimum() {
        // NCV8774DT33: load regulation typical 0 mV (limits +-35 mV) -> the block's 1 mOhm minimum gives a small
        // real residual (0.35 mV on 3.3 V), reported rather than hidden
        let f = pf("ldo", "onsemi/NCV8774DT33.md", &[
            ("vset", 3.3, 3), ("ilim_min", 0.4, 4), ("iq", 1.8e-5, 3), ("psrr_db", 54.0, 4),
            ("line_reg", 0.0, 3), ("line_dvin", 23.5, 3), ("line_vmid", 16.25, 3), ("load_reg", 0.0, 3), ("load_di", 0.3499, 3),
        ], &["vdo"]);
        let o = fit_ldo(&job("NCV8774DT33", "regulator"), &pins(&["IN", "OUT", "GND"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "fixed3");
        assert_eq!(e["pins"], json!([0, 2, 1]));
        assert_eq!(e["p"]["rout"], 0.001);
        assert_eq!(e["p"]["lnr"], 0.0);
assert!(o.err > 0.04 && o.err < 0.6, "err {} how {}", o.err, o.detail);
        assert!(o.detail.contains("line regulation 0 mV over a 23.5 V VIN range (0 mV/V around 16.25 V)"), "{}", o.detail);
        assert_eq!(o.limit, 1.0);
    }

    #[test]
    fn ldo_without_facts_or_engine_variant_has_no_record() {
        // LP38692/3 adjustable: the matched md gives no reference voltage (only PSRR and an enable voltage)
        let f = pf("ldo", "ti/LP38692ADJ.md", &[("psrr_db", 55.0, 5), ("ven_min", 3.0, 5)], &["vref", "vdo", "ilim", "iq", "line_reg", "load_reg"]);
        assert!(fit_ldo(&job("LP38692_ADJ_TRANS", "regulator"), &pins(&["IN", "ADJ", "VEN", "OUT", "GND"]), &f).is_none());
        // TLV1117LV28: the 2.8 V output option is not stated in the matched (shared family) md -> vset missing
        let g = pf("ldo", "ti/TLV1117LV12.md", &[("ilim_min", 1.1, 4), ("iq", 5e-5, 4), ("load_reg", 0.001, 5), ("load_di", 1.0, 5)], &["vset", "vdo", "psrr_db", "line_reg"]);
        assert!(fit_ldo(&job("TLV1117LV28", "regulator"), &pins(&["IN", "GND", "OUT"]), &g).is_none());
        // a part with a VSET pin and no second output stays without a record of two outputs, one without a ground too
        let h = pf("ldo", "ti/TPS72710.md", &[("vset", 1.0, 3), ("ilim", 0.4, 5)], &[]);
        assert!(fit_ldo(&job("TPS72710", "regulator"), &pins(&["OUT", "EN", "IN"]), &h).is_none());
    }

    #[test]
    fn ldo_four_and_six_pin_records() {
        // four pins with EN: the block's NC pin sits on GND
        let h = pf("ldo", "ti/TPS72710.md", &[("vset", 1.0, 3), ("ilim", 0.4, 5), ("iq", 2.7e-5, 5), ("ven_min", 1.2, 5)], &["vdo", "psrr_db", "line_reg", "load_reg"]);
        let o = fit_ldo(&job("TPS72710", "regulator"), &pins(&["OUT", "GND", "EN", "IN"]), &h).expect("record");
        assert_eq!(o.equiv.as_ref().unwrap()["pins"], json!([3, 1, 2, 1, 0]));
        assert!(!o.over_limit, "{}", o.detail);
        // FB beside a thermal pad: the pad has no function and stays open
        let k = pf("ldo", "ti/TPS73501.md", &[("vref", 1.2, 5), ("ilim", 0.5, 5)], &["vdo", "iq", "psrr_db", "line_reg", "load_reg"]);
        let o = fit_ldo(&job("TPS73501", "regulator"), &pins(&["OUT", "NR_FB", "GND", "EN", "IN", "PWPD"]), &k).expect("record");
        assert_eq!(o.equiv.as_ref().unwrap()["pins"], json!([3, 4, 2, 0, 1]));
        assert!(!o.over_limit, "{}", o.detail);
    }

    // ---------------------------------------------------------------------------------------- real fixed records
    // The tests below run the shipped facts file by catalog id: every assertion is on a real record of the 57
    // datasheet-built stand-ins (and on the multi-part rows they come from).

    #[test]
    fn real_gate_driver_rows_are_tied_to_the_part_and_defaults_are_named() {
        // LM5100A/B/C and LM5101A/B/C share one electrical table (md 339-342): each part gets its own row:
        // LM5100B/C 5.4 V typ and 500 mV; LM5101A/B/C 1.8 V typ and 50 mV. The block turns on half a hysteresis above its vth.
        for (id, mpn, vth, vhys, p) in [
            ("385d38e7884910c1", "LM5100B", 5.4, 0.5, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
            ("92e137004f65f610", "LM5100C", 5.4, 0.5, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
            ("9b22c037b2cf03e1", "LM5101A", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"][..]),
            ("530ec7c2c61f8d89", "LM5101B", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"][..]),
            ("1fd3d6db12b393f7", "LM5101C", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
        ] {
            let o = real(id, mpn, p);
            let e = o.equiv.as_ref().unwrap();
            assert!(close(e["p"]["vth"].as_f64().unwrap(), vth - 0.5 * vhys), "{mpn}: vth {:?}", e["p"]["vth"]);
            assert!(close(e["p"]["vhys"].as_f64().unwrap(), vhys), "{mpn}: vhys {:?}", e["p"]["vhys"]);
            assert!(o.detail.contains(&format!("input threshold {} V", n3(vth))), "{mpn}: {}", o.detail);
            assert!(o.detail.contains(&format!("input hysteresis {} V", n3(vhys))), "{mpn}: {}", o.detail);
            assert!(o.detail.contains("dead time: the md gives no usable typical; the block default 0 s assumed"), "{mpn}: {}", o.detail);
            assert!(!o.over_limit, "{mpn}: {}", o.detail);
        }
        // LM5109B: the high-level threshold row gives max 2.2 V only; its 25 C typical 1.8 V sits on the line above
        let o = real("52cb4d2b53498773", "LM5109B_TRANS", &["VDD", "HI", "LI", "VSS", "HB", "HO", "HS", "LO"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vth"].as_f64().unwrap(), 1.75) && e["p"]["vhys"] == 0.1, "LM5109B {}", e["p"]);
        assert!(o.detail.contains("input threshold 1.8 V"), "{}", o.detail);
        assert!(o.detail.contains("input hysteresis: the md gives no usable typical; the block default 0.1 V assumed"), "{}", o.detail);
        assert!(o.how.contains("Assumed: input hysteresis 0.1 V, dead time 0 ns"), "{}", o.how);
        assert!(o.how.starts_with("Built from the datasheet, p. 1 and 5."), "{}", o.how);
        // LM5134A: the hysteresis value sits above the LM5134B row (LM5134A 0.9 V, not LM5134B 0.68 V); the turn-on
        // propagation delay row is OCR-garbled ("turnon roaation") and gives 17 ns at 25 C
        let o = real("91853ce4cbf7ced5", "LM5134A_TRANS", &["VDD", "PILOT", "OUT", "IN", "INB", "VSS"]);
        let e = o.equiv.as_ref().unwrap();
        let u = &e["units"];
        assert!(close(u[0]["p"]["vhys"].as_f64().unwrap(), 0.9), "LM5134A {}", u[0]);
        // the threshold follows the supply, 0.67 x VDD (md 301); 17 ns on, 12 ns off
        assert_eq!(u[1]["p"]["expr"], format!("v(2,1)-{}*v(3,1)+2.5", INSIDE * 0.67));
        assert!((u[0]["p"]["tpd"].as_f64().unwrap() - 16.02e-9).abs() < 1e-13 && (u[0]["p"]["tpd_off"].as_f64().unwrap() - 11.02e-9).abs() < 1e-13, "{}", u[0]);
        assert!(!o.detail.contains("input threshold: the md gives no usable typical"), "{}", o.detail);
        assert!(o.how.contains("Input high from 0.67 x VDD, hysteresis 900 mV, delay 17 ns on, 12 ns off"), "{}", o.how);
        assert!(!o.how.contains("the datasheet gives no threshold"), "{}", o.how);
        // UCD7138: VCC(ON) 3.80 V, VCC(OFF) 3.56 V, VCC(hys) 0.24 V (md 299-301); the block's turn-off is uvlo - hys
        let o = real("872d9f4642e8b71c", "UCD7138_TRANS", &["CTRL", "DTC", "GND", "IN", "OUT", "VCC", "VD"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vdd_uvlo"].as_f64().unwrap(), 3.8), "UCD7138 uvlo {:?}", e["p"]["vdd_uvlo"]);
        assert!(close(e["p"]["vdd_hys"].as_f64().unwrap(), 0.24), "UCD7138 hys {:?}", e["p"]["vdd_hys"]);
        assert!(o.detail.contains("VDD UVLO 3.8 V") && o.detail.contains("VDD hysteresis 0.24 V"), "{}", o.detail);
        assert!(o.detail.contains("VDD turn-off 3.56 V"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
        // UCC27712 also has a turn-off row: 8.9 - 0.5 = 8.4 V
        let o = real("f42c97e6dcc71543", "UCC27712_TRANS", &["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"]);
        assert!(o.detail.contains("VDD turn-off 8.4 V"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
    }

    #[test]
    fn real_ldo_feature_figures_and_defaults_are_named() {
        // TPS799L57 / TPS79901: quiescent current 40 uA typ (IGND row, md 288 / 309); PSRR 66 dB at 1 kHz (feature
        // bullet for TPS799L57, the VOUT = 2.85 V row for the adjustable TPS79901)
        let o = real("beba2a567145f255", "TPS799L57", &["IN", "EN", "GND", "NR", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 40e-6), "TPS799L57 iq {:?}", e["p"]["iq"]);
        assert_eq!(e["p"]["psrr_db"], 66.0);
        assert!(o.detail.contains("quiescent current 40 uA") && o.detail.contains("PSRR 66 dB"), "{}", o.detail);
        assert!(!o.detail.contains("quiescent current: the md gives no usable typical"), "{}", o.detail);
        let o = real("106496d57fa272cf", "TPS79901", &["IN", "GND", "EN", "FB", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 40e-6), "TPS79901 iq {:?}", e["p"]["iq"]);
        assert_eq!(e["p"]["psrr_db"], 66.0);
        // VDO 100 mV typ at 200 mA (the VOUT <= 3.3 V row of md 306; the part's PSRR row is at
        // 2.85 V), line regulation 0.02 %/V (md 304) and load regulation 0.002 %/mA (md 305). At ilim 0.4 A the
        // dropout scales to 0.2 V; the relative regulation is converted at the 1.193 V reference.
        assert!(close(e["p"]["vdo"].as_f64().unwrap(), 0.1 / 0.2 * 0.4), "TPS79901 vdo {:?}", e["p"]["vdo"]);
        assert!(o.detail.contains("dropout 100 mV at 0.2 A (scaled to ilim: 0.2 V at 0.4 A)"), "{}", o.detail);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 0.02e-2 * 1.193 * 1e3), "TPS79901 lnr {:?}", e["p"]["lnr"]);
        assert!(close(e["p"]["gm"].as_f64().unwrap(), 1e-3 / (0.002e-2 * 1.193)), "TPS79901 gm {:?}", e["p"]["gm"]);
        assert!(o.detail.contains("line regulation 0.02 %/V of VOUT (0.2386 mV/V at the 1.193 V reference)"), "{}", o.detail);
        assert!(o.detail.contains("load regulation 0.002 %/mA of VOUT (23.86 mOhm at the 1.193 V reference)"), "{}", o.detail);
        assert!(!o.detail.contains("no usable typical") && !o.detail.contains("assumed"), "TPS79901 has all its figures: {}", o.detail);
        assert!(o.how.contains("dropout 100 mV at 0.2 A") && !o.how.contains("Assumed:"), "{}", o.how);
        assert!(!o.over_limit, "{}", o.detail);
        // TPS78342: the no-load IQ row (IOUT = 0 mA, md 301) gives 420 nA typical. The row at IOUT = 150 mA
        // (md 302, 8 uA) is a full-load row and never the quiescent current; the 500 nA feature bullet (md 22) and
        // the 420 nA row agree within 1.2x, and the table row is the figure used.
        let o = real("e68b1b6d6da9ab11", "TPS78342_TRANS", &["EN", "IN", "OUT", "GND_1", "GND_2"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 420e-9), "TPS78342 iq {:?}", e["p"]["iq"]);
        assert!(o.detail.contains("quiescent current 0.42 uA"), "{}", o.detail);
        assert!(o.how.contains("quiescent current 420 nA"), "{}", o.how);
        assert!(!o.how.contains("500 nA") && !o.how.contains("0.5 uA"), "the feature-bullet 500 nA is not the row: {}", o.how);
        assert!(!o.detail.contains("quiescent current: the md gives no usable typical"), "{}", o.detail);
        // TPS79318: 170 uA typical at 25 C (md 111, the continuation line above the "Quiescent current (GND current)"
        // label row); the 220 uA maximum is on md 112. PSRR names TPS79328, dropout not given.
        let o = real("c29af8947662eea6", "TPS79318", &["IN", "GND", "EN", "NR", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 170e-6), "TPS79318 iq {:?}", e["p"]["iq"]);
        assert!(o.detail.contains("quiescent current 170 uA"), "{}", o.detail);
        assert!(!o.detail.contains("quiescent current: the md gives no usable typical"), "{}", o.detail);
        assert!(o.detail.contains("PSRR: the md gives no usable typical for this part"), "{}", o.detail);
        // TPS78001: dropout 200 mV at 150 mA from the feature bullet (md 20; the table gives max 250 mV only),
        // scaled to ilim 0.23 A; PSRR 20 dB at 100 Hz from the VOUT = 3.3 V row (adjustable part); quiescent current
        // 420 nA from the IOUT = 0 mA row (md 169), not the IOUT = 150 mA row (md 170, 5 uA)
        let o = real("2b3c857bc0d27d24", "TPS78001", &["IN", "GND", "EN", "FB", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vdo"].as_f64().unwrap(), 0.2 / 0.15 * 0.23), "TPS78001 vdo {:?}", e["p"]["vdo"]);
        assert!(o.detail.contains("dropout 200 mV at 0.15 A (scaled to ilim: 0.3067 V at 0.23 A)"), "{}", o.detail);
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 420e-9), "TPS78001 iq {:?}", e["p"]["iq"]);
        assert!(o.detail.contains("quiescent current 0.42 uA"), "{}", o.detail);
        assert!(o.how.contains("quiescent current 420 nA"), "{}", o.how);
        assert!(!o.how.contains("5 uA") && !o.detail.contains("quiescent current 5 uA"), "the full-load row is never iq: {}", o.detail);
        assert_eq!(e["p"]["psrr_db"], 20.0);
        assert!(o.detail.contains("load regulation: the md gives no usable typical; the block default 20 mOhm output resistance assumed"), "{}", o.detail);
        // TPS78601: PSRR 49 dB at 10 kHz from the feature bullet (the table row names TPS78630); dropout rows name
        // other parts only -> missing, the block default 0.3 V named; the printed line regulation of 5 %/V contradicts the
        // part's 2 % accuracy over the input range (a misprint), so it is not used
        let o = real("45d6dc85df58177b", "TPS78601", &["EN", "IN", "GND", "OUT", "NR_FB"]);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["p"]["psrr_db"], 49.0);
        assert!(o.detail.contains("PSRR 49 dB"), "{}", o.detail);
        assert!(e["p"]["lnr"].is_null(), "TPS78601 lnr {:?}", e["p"]["lnr"]);
        assert!(o.detail.contains("line regulation: the md gives no usable typical"), "{}", o.detail);
        assert!(o.detail.contains("dropout voltage: the md gives no usable typical; the block default 0.3 V at ilim assumed"), "{}", o.detail);
        assert!(o.how.contains("Assumed: dropout 0.3 V, line regulation 0 mV/V."), "{}", o.how);
        // NCV8774DT50: line regulation over the 5.0 V row's own condition, Vin = 6 V to 28 V (md 121): 22 V, 17.0 V
        let o = real("ee50a7de66d3017e", "NCV8774DT50", &["IN", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vin_nom"].as_f64().unwrap(), 17.0), "NCV8774DT50 vin_nom {:?}", e["p"]["vin_nom"]);
        assert!(o.detail.contains("line regulation 0 mV over a 22 V VIN range (0 mV/V around 17 V)"), "{}", o.detail);
        // NCV8774DT33 keeps the 3.3 V row: Vin = 4.5 V to 28 V, 23.5 V, midpoint 16.25 V
        let o = real("ca825ef1db1dd701", "NCV8774DT33", &["IN", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vin_nom"].as_f64().unwrap(), 16.25), "NCV8774DT33 vin_nom {:?}", e["p"]["vin_nom"]);
        assert!(o.detail.contains("line regulation 0 mV over a 23.5 V VIN range (0 mV/V around 16.25 V)"), "{}", o.detail);
        // TLV1117LV15: the vset fact cites the 1.5 V accuracy condition (md 232, page 5), not the "VIN = VOUT(nom) +
        // 1.5 V" test-condition header (md 227); TLV1117LV12 takes the 65 dB feature bullet (md 22)
        let o = real("8402b670a0bdc06f", "TLV1117LV15", &["IN", "GND", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vset"].as_f64().unwrap(), 1.5), "TLV1117LV15 vset {:?}", e["p"]["vset"]);
        let f = facts().get("8402b670a0bdc06f").expect("facts");
        assert_eq!(f.values.get("vset").copied(), Some(1.5));
        assert_eq!(f.key_pages.get("vset").copied(), Some(5), "TLV1117LV15 vset page (md 232)");
        assert!(o.err < 0.1 && !o.over_limit, "{} {}", o.err, o.detail);
        let o = real("a5cba0cedad362be", "TLV1117LV12", &["IN", "GND", "OUT"]);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["p"]["psrr_db"], 65.0);
        assert!(o.detail.contains("PSRR 65 dB"), "{}", o.detail);
    }

    #[test]
    fn real_loadsw_enable_thresholds_are_flagged_and_worded() {
        // NCV451: VIH minimum 0.8 V (md 79): flagged ven_min, worded as a minimum
        let o = real("1939ff3494d167e6", "NCV451", &["IN", "EN", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), INSIDE * 0.8), "NCV451 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 0.8 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        // 800 us and 8 uA (md 84 and 88); the text had lost the unit of the first and the name of the second
        assert!(o.detail.contains("output rise/ramp time 800 us") && o.how.contains("quiescent current 8 uA"), "{} {}", o.detail, o.how);
        assert!(!o.over_limit, "{}", o.detail);
        // NCV84140: input-high minimum 2.1 V (md 127); hysteresis 0.2 V typ (md 129); current limit 12 A (8-16 A) named
        let o = real("0c7329f514068dd5", "NCV84140", &["VD", "IN", "CS", "CS_EN", "Tjunc", "TC", "TA", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), INSIDE * 2.1), "NCV84140 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2.1 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        assert_eq!((&e["p"]["von_hys"], &e["p"]["ilim"]), (&json!(0.2), &json!(12.0)));
        assert!(o.detail.contains("current limit 12 A (minimum 8 A, maximum 16 A)") && !o.detail.contains("16 A) not modelled"), "{}", o.detail);
        assert!(o.how.contains("enable hysteresis 200 mV, current limit 12 A"), "{}", o.how);
        assert!(!o.over_limit, "{}", o.detail);
        // TPS2530: VIH minimum 2 V (md 134); fixed current limit 1 A (0.75-1.25 A, IOS row md 166) named in the real
        // record, not a synthetic fact; enable hysteresis 0.09 V (md 194)
        let o = real("7523507fb7228576", "TPS2530_TRANS", &["FLT_B", "EN", "IN", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), INSIDE * 2.0), "TPS2530 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        assert_eq!((&e["p"]["von_hys"], &e["p"]["ilim"]), (&json!(0.09), &json!(1.0)));
        assert!(o.detail.contains("current limit 1 A (minimum 0.75 A, maximum 1.25 A)") && !o.detail.contains("hysteresis 0.09 V not modelled"), "{}", o.detail);
        assert!(o.detail.contains("output rise/ramp time 450 us"), "{}", o.detail);
        assert!(o.how.contains("enable hysteresis 90 mV, current limit 1 A") && o.how.contains("Not modelled: quiescent current 76 uA"), "{}", o.how);
        assert!(!o.over_limit, "{}", o.detail);
        // TPS1653: SHDN rising maximum 2 V (md 146), falling minimum 0.8 V (md 145); I(OL) rows give the residuals
        let p = ["dVdT", "EN_N", "FLT_N", "GND", "ILIM", "IMON", "IN_0", "IN_1", "IN_2", "MODE", "NC_0", "NC_1", "NC_2", "OUT_0", "OUT_1", "OUT_2", "P_IN", "PGOOD", "PowerPad", "SHDN_N", "UVLO"];
        let o = real("affe67f4c693270a", "TPS1653_TOP", &p);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), INSIDE * 2.0), "TPS1653 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2 V (rising maximum; the md gives no typical; falling minimum 0.8 V)"), "{}", o.detail);
        assert_eq!(e["p"]["k_ilim"], 18000.0);
        assert!(!o.over_limit, "TPS1653 err {} how {}", o.err, o.detail);
        // TPS2511: VEN_TRIP falling typical 1.1 V (md 329; bounds 0.9-1.65 V) with hysteresis 100-300 mV (md 330);
        // the headline is the EC-default row RILIM_SET = 22.1 kOhm, 2.3 A typ (md 283; feature
        // md 32), the 44.2 kOhm (1.16 A, md 282) and 16.9 kOhm (3.025 A, md 284) rows are the residual rows. The
        // rows are the md's IOS OUT short-circuit current limit rows; k_ilim = 2.3 * 22100 = 50830 A*ohm.
        let o = real("77b32048b308025a", "TPS2511", &["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        // falling 1.1 V with 0.2 V hysteresis: on at 1.3 V
        assert!(close(e["p"]["von"].as_f64().unwrap(), 1.3) && e["p"]["von_hys"] == 0.2, "TPS2511 {}", e["p"]);
        assert!(o.detail.contains("ON/EN threshold 1.1 V (enable falling typical; the md gives no rising row; falling minimum 0.9 V, maximum 1.65 V)"), "{}", o.detail);
        assert!(o.detail.contains("enable hysteresis 0.2 V (minimum 0.1 V, maximum 0.3 V)"), "{}", o.detail);
        assert!(close(e["p"]["k_ilim"].as_f64().unwrap(), 50830.0), "TPS2511 k_ilim {:?}", e["p"]["k_ilim"]);
        assert!(o.detail.contains("current limit 2.3 A at R_ILIM = 22100 ohm (k_ilim = 50830 A*ohm; 1.16 A at 44200 ohm; 3.025 A at 16900 ohm)"), "{}", o.detail);
        assert!(o.detail.contains("the md's current-limit rows are the OUT short-circuit current limit (IOS) rows; 2.3 A is the typical at the EC-default RILIM = 22100 ohm and the other RILIM settings are the residual rows"), "{}", o.detail);
        assert!(!o.over_limit && o.err > 0.05, "TPS2511 err {} (0.86 % on the 44.2 kOhm row): {}", o.err, o.detail);
        // the short text has the headline figures
        assert!(o.how.contains("current limit 2.3 A") && o.how.contains("enable threshold 1.1 V, falling typical"), "{}", o.how);
        assert!(o.how.contains("enable hysteresis 200 mV") && !o.how.contains("Not modelled: enable hysteresis"), "{}", o.how);
        assert!(how_problems(&o.how).is_empty(), "{:?}", how_problems(&o.how));
        // TPS2543: rising logic threshold 1.35 V typ (md 355) is the ON threshold; the headline is the
        // EC-default row RILIM_HI = 20 kOhm, 2.51 A typ (md 363; feature "up to 3 A" is the 2.97 A at 16.9 kOhm row,
        // md 364, row 2); the 210 kOhm row (0.24 A, md 360) is row 3. k_ilim = 2.51 * 20000 = 50200 A*ohm.
        let p = ["IN", "DM_OUT", "DP_OUT", "ILIM_SEL", "EN", "CTL1", "CTL2", "CTL3", "STATUS_B", "DP_IN", "DM_IN", "OUT", "FAULT_B", "GND", "ILIM_HI", "ILIM_LO", "PWPD"];
        let o = real("8b14aa7d1ee5fe2f", "TPS2543_TRANS", &p);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 1.35), "TPS2543 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 1.35 V"), "{}", o.detail);
        assert!(close(e["p"]["k_ilim"].as_f64().unwrap(), 50200.0), "TPS2543 k_ilim {:?}", e["p"]["k_ilim"]);
        assert!(o.detail.contains("current limit 2.51 A at R_ILIM = 20000 ohm (k_ilim = 50200 A*ohm; 2.97 A at 16900 ohm; 0.24 A at 210000 ohm)"), "{}", o.detail);
        assert!(o.detail.contains("the md's current-limit rows are the OUT short-circuit current limit (IOS) rows; 2.51 A is the typical at the EC-default RILIM = 20000 ohm and the other RILIM settings are the residual rows"), "{}", o.detail);
        assert!(!o.over_limit, "TPS2543 err {}: {}", o.err, o.detail);
        assert!(o.how.contains("current limit 2.51 A") && o.how.contains("Not modelled: quiescent current 175 uA"), "{}", o.how);
        // TPS25942A: EN/UVLO rising typical 0.99 V (md 333); I(LIM) rows 1-3 are the current-limit rows (I(OS) and the
        // TPS25944-only I(FAULT) rows are not used)
        let p = ["DMODE", "dVdT", "EN_UVLO", "FLTb", "GND", "ILIM", "IMON", "IN0", "IN1", "IN2", "IN3", "IN4", "OUT0", "OUT1", "OUT2", "OUT3", "OUT4", "OVP", "PAD", "PGOOD", "PGTH"];
        let o = real("13dfb2b7ca803e2c", "TPS25942A_TRANS", &p);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 0.99), "TPS25942A von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 0.99 V (rising") == false, "a rising typical is not worded as a limit: {}", o.detail);
        assert!(o.detail.contains("ON/EN threshold 0.99 V,"), "{}", o.detail);
        assert!(close(e["p"]["k_ilim"].as_f64().unwrap(), 87000.0), "TPS25942A k_ilim {:?}", e["p"]["k_ilim"]);
        assert!(!o.over_limit && o.err > 0.06, "TPS25942A err {} how {}", o.err, o.detail);
        assert!(o.detail.contains("current-limit timeout: the md gives no usable typical; the block default 1 ms assumed"), "{}", o.detail);
        assert!(o.detail.contains("the md also gives OUT short-circuit current limit (IOS) rows; those are a different specification and are not used as current-limit residuals"), "{}", o.detail);
        assert!(o.how.contains("Not modelled: quiescent current 199 uA"), "{}", o.how);
    }

    #[test]
    fn real_reaudit_findings_d_to_f_are_extracted() {
        // REF6045/REF6050: ICC 0.83 mA typ at 25 C (md 349-350; the two parts share the row) and
        // line regulation 4 / 7 ppm/V typ (md 287 / md 289, the 25 C row of each variant group).
        let o = real("6fff0c15ce613b34", "REF6045", &["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 0.83e-3), "REF6045 iq {:?}", e["p"]["iq"]);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 4e-6 * 4.5 * 1e3), "REF6045 lnr {:?}", e["p"]["lnr"]);
        assert!(o.detail.contains("ground current 0.83 mA") && o.detail.contains("line regulation 4 ppm/V"), "{}", o.detail);
        assert!(!o.detail.contains("no usable typical") && !o.detail.contains("assumed"), "REF6045 has all its figures: {}", o.detail);
        assert!(!o.over_limit && o.detail.contains("worst residual"), "{}", o.detail);
        assert!(o.how.contains("ground current 0.83 mA") && o.how.contains("line regulation 4 ppm/V") && !o.how.contains("Assumed:"), "{}", o.how);
        let o = real("cd777b2e60a94998", "REF6050", &["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 0.83e-3), "REF6050 iq {:?}", e["p"]["iq"]);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 7e-6 * 5.0 * 1e3), "REF6050 lnr {:?}", e["p"]["lnr"]);
        assert!(o.detail.contains("line regulation 7 ppm/V") && o.how.contains("line regulation 7 ppm/V"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
        // 2N7002_0: inverse-diode VF 0.85 V typ at IF = 0.3 A (md 64); the body diode is set from
        // it (IS) and measured; vsd is no longer missing (crss and coss still are).
        let o = real("3fc170fa1c3c50d9", "2N7002_0", &["1", "2", "3"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["units"][1]["p"]["is"].as_f64().unwrap(), 0.3 / (0.85f64 / VT25).exp()), "2N7002 {e}");
        assert!(o.detail.contains("body diode 0.85 V at 0.3 A"), "{}", o.detail);
        let f = facts().get("3fc170fa1c3c50d9").expect("facts");
        assert!(!f.missing.iter().any(|m| m == "vsd"), "vsd is in the md: {:?}", f.missing);
        assert!(f.missing.iter().any(|m| m == "crss") && f.missing.iter().any(|m| m == "coss"));
        assert!(o.how.contains("body diode 0.85 V at 0.3 A") && !o.how.contains("Not modelled: body diode"), "{}", o.how);
        assert!(!o.over_limit, "{}", o.detail);
        // the plain load switch with an IOS-labelled fixed current limit keeps the old IOS note (TPS25942A has I(LIM)
        // rows plus I(OS) rows); the TPS2511/TPS2543 headline is an IOS row and is checked above
    }

    #[test]
    fn loadsw_limits_are_the_switch_template() {
        // the switch template: on-resistance 10 %, enable threshold 2 % (hysteresis 20 %)
        assert_eq!((LIM_RON, LIM_VON, LIM_SWHYS), (0.10, 0.02, 0.20));
        // supervisor: threshold 2 %, hysteresis 20 %; LDO: output 1 %, dropout 15 %, current limit 15 %, regulation
        // 0.2 %, PSRR 3 dB, ground current 25 %, and no enable limit (this engine block's documented 10 % default);
        // MOS: the existing 35 % limits
        assert_eq!((LIM_SVTH, LIM_SHYS), (0.02, 0.20));
        assert_eq!((ldo::LIM_LDO_VOUT, ldo::LIM_LDO_VDO), (0.01, 0.15));
        assert_eq!((ldo::LIM_LDO_ILIM, ldo::LIM_LDO_REG), (0.15, 0.002));
        assert_eq!((ldo::LIM_LDO_PSRR_DB, ldo::LIM_LDO_IQ, ldo::LIM_LDO_VEN), (3.0, 0.25, 0.10));
        assert_eq!((LIM_RDS, LIM_GM), (0.35, 0.35));
    }

    /// Every datasheet record's short `how` follows the user-text rule (at most 240 characters, no "md", "block",
    /// "residual", "facts", "usable typical", no brackets, no semicolons, no parameter names) and its long `detail`
    /// keeps the full rows and residuals. The pin names are the real catalog pins of the 57 shipped records.
    #[test]
    fn every_real_user_text_follows_the_rule_and_detail_keeps_the_long_text() {
        const REAL: &[(&str, &str, &[&str])] = &[
        ("3fc170fa1c3c50d9", "2N7002_0", &["1", "2", "3"]),
        ("146be19a722750de", "LM3724_4P63_TRANS", &["RESET_N", "VCC", "MR_N", "GND_1", "GND"]),
        ("5c04085b79436619", "LM4040C25_TRANS", &["CATHODE", "ANODE"]),
        ("4c15e462a1efa583", "CSD88537ND", &["1", "2", "3", "4", "5", "6", "7", "8"]),
        ("9793d6e0e4ff5be6", "LM5100A_TRAN", &["Vdd", "HI", "LI", "Vss", "HB", "HO", "HS", "LO"]),
        ("385d38e7884910c1", "LM5100B", &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"]),
        ("92e137004f65f610", "LM5100C", &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"]),
        ("9b22c037b2cf03e1", "LM5101A", &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"]),
        ("530ec7c2c61f8d89", "LM5101B", &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"]),
        ("1fd3d6db12b393f7", "LM5101C", &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"]),
        ("52cb4d2b53498773", "LM5109B_TRANS", &["VDD", "HI", "LI", "VSS", "HB", "HO", "HS", "LO"]),
        ("40a2db3b1d595557", "LM5112", &["IN", "IN_B", "IN_REF", "VCC", "OUT", "VEE"]),
        ("91853ce4cbf7ced5", "LM5134A_TRANS", &["VDD", "PILOT", "OUT", "IN", "INB", "VSS"]),
        ("1939ff3494d167e6", "NCV451", &["IN", "EN", "OUT", "GND"]),
        ("941fe5f72fb9ea47", "NCV8411", &["D", "G", "S", "Tj", "Tc", "Ta"]),
        ("0c7329f514068dd5", "NCV84140", &["VD", "IN", "CS", "CS_EN", "Tjunc", "TC", "TA", "OUT", "GND"]),
        ("ca825ef1db1dd701", "NCV8774DT33", &["IN", "OUT", "GND"]),
        ("ee50a7de66d3017e", "NCV8774DT50", &["IN", "OUT", "GND"]),
        ("6fff0c15ce613b34", "REF6045", &["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]),
        ("cd777b2e60a94998", "REF6050", &["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]),
        ("308090b2af53d8f5", "SN74LVC125A_BUF", &["A", "OE", "Y", "VCC", "GND"]),
        ("a5cba0cedad362be", "TLV1117LV12", &["IN", "GND", "OUT"]),
        ("8402b670a0bdc06f", "TLV1117LV15", &["IN", "GND", "OUT"]),
        ("27a21edd651bb405", "TLV1117LV18", &["IN", "GND", "OUT"]),
        ("2c0c829483df5351", "TLV1117LV25", &["IN", "GND", "OUT"]),
        ("78fe4f5f8ccdc7a0", "TLV1117LV33", &["IN", "GND", "OUT"]),
        ("b8363e4263152a15", "TPD1E01B04DPL", &["IO1", "IO2"]),
        ("704d37c1b81bc3e6", "TPD1E01B04DPY", &["IO1", "IO2"]),
        ("affe67f4c693270a", "TPS1653_TOP", &["dVdT", "EN_N", "FLT_N", "GND", "ILIM", "IMON", "IN_0", "IN_1", "IN_2", "MODE", "NC_0", "NC_1", "NC_2", "OUT_0", "OUT_1", "OUT_2", "P_IN", "PGOOD", "PowerPad", "SHDN_N", "UVLO"]),
        ("77b32048b308025a", "TPS2511", &["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"]),
        ("7523507fb7228576", "TPS2530_TRANS", &["FLT_B", "EN", "IN", "OUT", "GND"]),
        ("8b14aa7d1ee5fe2f", "TPS2543_TRANS", &["IN", "DM_OUT", "DP_OUT", "ILIM_SEL", "EN", "CTL1", "CTL2", "CTL3", "STATUS_B", "DP_IN", "DM_IN", "OUT", "FAULT_B", "GND", "ILIM_HI", "ILIM_LO", "PWPD"]),
        ("13dfb2b7ca803e2c", "TPS25942A_TRANS", &["DMODE", "dVdT", "EN_UVLO", "FLTb", "GND", "ILIM", "IMON", "IN0", "IN1", "IN2", "IN3", "IN4", "OUT0", "OUT1", "OUT2", "OUT3", "OUT4", "OVP", "PAD", "PGOOD", "PGTH"]),
        ("d856a02540bb6058", "TPS715A30", &["IN", "GND", "OUT"]),
        ("2b3c857bc0d27d24", "TPS78001", &["IN", "GND", "EN", "FB", "OUT"]),
        ("e68b1b6d6da9ab11", "TPS78342_TRANS", &["EN", "IN", "OUT", "GND_1", "GND_2"]),
        ("45d6dc85df58177b", "TPS78601", &["EN", "IN", "GND", "OUT", "NR_FB"]),
        ("c29af8947662eea6", "TPS79318", &["IN", "GND", "EN", "NR", "OUT"]),
        ("cf2f265c83cfee06", "TPS79333", &["IN", "GND", "EN", "NR", "OUT"]),
        ("77fbfe414a6fb072", "TPS793475", &["IN", "GND", "EN", "NR", "OUT"]),
        ("106496d57fa272cf", "TPS79901", &["IN", "GND", "EN", "FB", "OUT"]),
        ("beba2a567145f255", "TPS799L57", &["IN", "EN", "GND", "NR", "OUT"]),
        ("f20833dcc9dd37eb", "TVS0500_TRANS", &["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]),
        ("85bcb5dc4fa75ab2", "TVS0701_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("99e39734ad4a5f02", "TVS1400_TRANS", &["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]),
        ("f6580f69a88af8e2", "TVS1401_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("7c7b10d40e84f742", "TVS1800_TRANS", &["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]),
        ("a269311353e08607", "TVS1801_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("9826b1e3edc01164", "TVS2200_TRANS", &["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]),
        ("75285bf2fdf5afc7", "TVS2201_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("23871a9ef8910db9", "TVS2700_TRANS", &["IN_0", "IN_1", "IN_2", "GND_0", "GND_1", "GND_2", "PAD"]),
        ("99057f6a0c9efe1b", "TVS2701_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("9cac1491716eed04", "TVS3300_TRANS", &["IN", "GND"]),
        ("e04b877e397a2e99", "TVS3301_TRANS", &["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]),
        ("3482d7d143feb0aa", "UCC27517_TRANS", &["IN+", "IN-", "GND", "OUT", "VDD"]),
        ("169ac9be5226a3d2", "UCC27533_TRANS", &["GND", "IN+", "IN-", "OUT", "VDD"]),
        ("f42c97e6dcc71543", "UCC27712_TRANS", &["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"]),
        ("872d9f4642e8b71c", "UCD7138_TRANS", &["CTRL", "DTC", "GND", "IN", "OUT", "VCC", "VD"]),
        ("1d7e62d753b699f9", "VB40100C-E3/4W_1", &["A", "K"]),
        ];
        let mut seen = 0;
        for (id, mpn, pin_names) in REAL {
            let o = real(id, mpn, pin_names);
            let how = &o.how;
            assert!(how_problems(how).is_empty(), "{mpn}: {how:?}: {:?}", how_problems(how));
            assert!(how.chars().count() <= HOW_MAX, "{mpn}: {} characters: {how}", how.chars().count());
            assert!(how.starts_with("Built from the datasheet, p. "), "{mpn}: {how}");
            assert!(how.ends_with('.'), "{mpn}: {how}");
            assert!(o.detail.len() > how.len() && o.detail.contains("residual"), "{mpn}: detail keeps the long text: {}", o.detail);
            assert!(o.detail.contains("built from datasheet values ("), "{mpn}: detail keeps the source rows: {}", o.detail);
            // no engine parameter name of this record's equivalent appears in the short user text
            let mut keys: Vec<String> = Vec::new();
            if let Some(e) = &o.equiv {
                if let Some(p) = e.get("p").and_then(|p| p.as_object()) {
                    keys.extend(p.keys().cloned());
                }
                for u in e.get("units").and_then(|u| u.as_array()).into_iter().flatten() {
                    if let Some(p) = u.get("p").and_then(|p| p.as_object()) {
                        keys.extend(p.keys().cloned());
                    }
                }
            }
            let low = how.to_ascii_lowercase();
            let words: Vec<&str> = low.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').collect();
            for k in &keys {
                if k.contains('_') || k.chars().any(|c| c.is_ascii_uppercase()) {
                    assert!(!words.contains(&k.to_ascii_lowercase().as_str()), "{mpn}: parameter name {k} in {how}");
                }
            }
            seen += 1;
        }
        assert_eq!(seen, 59, "the 59 datasheet-built records");
    }
}
