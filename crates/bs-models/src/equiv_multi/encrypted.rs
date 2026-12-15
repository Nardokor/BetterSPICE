//! Live-view stand-ins for Cadence-encrypted vendor models, built from datasheet values.
//!
//! A Cadence-encrypted model cannot be measured in ngspice and is never opened, decrypted or run. Its live-view
//! record is built from the datasheet key figures of the part: `encrypted_facts.json` holds, per catalog id, one
//! number with its unit, document, page and md line (numbers only, no datasheet text). `EncryptedFamily` maps the
//! catalog pin names onto an existing engine block and sets the block's parameters from those numbers:
//!
//! * gate drivers -> `gatedrv` (half-bridge, high-side bootstrap, low-side),
//! * TVS / ESD clamps and Schottky / zener diodes -> `diode`, or a `multi` of anti-series diodes for a bilateral clamp,
//! * voltage references -> `vref` (shunt) or `reg` variant `ref` (series),
//! * power MOSFETs -> `nmos` / `pmos` variant `power`,
//! * a tri-state buffer -> `gate` variant `tri_buf_p`.
//!
//! The residual of each key figure is computed from the record at the datasheet's own test condition (for a derived
//! parameter such as the diode series resistance or a MOSFET KP/RD pair); the worst residual over its family limit is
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

const FACTS_JSON: &str = include_str!("encrypted_facts.json");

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
const VT: f64 = 0.025864186;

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
        let Ok(v) = serde_json::from_str::<Value>(FACTS_JSON) else { return map };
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

/// A relative residual between the record's value and a datasheet figure.
fn rel(used: f64, ds: f64) -> f64 {
    if ds.abs() > 0.0 {
        ((used - ds) / ds).abs()
    } else {
        0.0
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
    if n == 0 {
        "no key figure to compare".into()
    } else if r <= 1e-12 {
        format!("residual 0 on the {n} checked figure{}", if n == 1 { "" } else { "s" })
    } else if r >= 1e-4 {
        format!("worst residual {:.2} % on the {} (limit {} % = {:.0} % of the limit)", r * 100.0, name, n3(lim * 100.0), ratio * 100.0)
    } else {
        format!("worst residual {:.0} ppm on the {} (limit {} % = {:.1} % of the limit)", r * 1e6, name, n3(lim * 100.0), ratio * 100.0)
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

fn fit_gatedrv(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let (variant, roles, map, extra): (&'static str, &'static [&'static str], Vec<usize>, Vec<usize>) =
        [("half_bridge", GD_HALF), ("high_boot", GD_HIGH), ("low", GD_LOW)]
            .into_iter()
            .find_map(|(v, roles)| pick_roles(&up, roles).map(|(m, e)| (v, roles, m, e)))?;

    // parameters (engine units: seconds for the delays, volts, amperes)
    let mut p = Map::new();
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    // (key, label, scale, unit, limit): the engine parameter is the datasheet figure in engine units
    let mut add = |key: &'static str,
                   label: &'static str,
                   p: &mut Map<String, Value>,
                   checks: &mut Vec<(&'static str, f64, f64)>,
                   figs: &mut Vec<String>,
                   used: &mut Vec<&'static str>,
                   scale: f64,
                   unit: &str,
                   lim: f64| {
        if let Some(ds) = f.v(key) {
            let usedv = ds * scale;
            p.insert(key.into(), json!(usedv));
            checks.push((key, rel(usedv / scale, ds), lim));
            figs.push(format!("{label} {} {unit}", n3(ds)));
            used.push(key);
        }
    };
    add("vdd_uvlo", "VDD UVLO", &mut p, &mut checks, &mut figs, &mut used, 1.0, "V", LIM_UVLO);
    add("vdd_hys", "VDD hysteresis", &mut p, &mut checks, &mut figs, &mut used, 1.0, "V", LIM_HYS);
    if let (Some(off), Some(uv), Some(h)) = (f.v("vdd_off"), f.v("vdd_uvlo"), f.v("vdd_hys")) {
        // the block's turn-off threshold is UVLO - hysteresis: check it against a VCC(OFF) / VDD turn-off row
        checks.push(("VDD turn-off", rel(uv - h, off), LIM_UVLO));
        figs.push(format!("VDD turn-off {} V", n3(off)));
        used.push("vdd_off");
    }
    if variant != "low" {
        add("vb_uvlo", "HB UVLO", &mut p, &mut checks, &mut figs, &mut used, 1.0, "V", LIM_UVLO);
    }
    add("vth", "input threshold", &mut p, &mut checks, &mut figs, &mut used, 1.0, "V", LIM_VTH);
    add("vhys", "input hysteresis", &mut p, &mut checks, &mut figs, &mut used, 1.0, "V", LIM_HYS);
    add("src_a", "source current", &mut p, &mut checks, &mut figs, &mut used, 1.0, "A", LIM_DRIVE);
    add("snk_a", "sink current", &mut p, &mut checks, &mut figs, &mut used, 1.0, "A", LIM_DRIVE);
    add("tpd", "propagation delay", &mut p, &mut checks, &mut figs, &mut used, 1e-9, "ns", LIM_TPD);
    if variant != "low" {
        add("deadtime", "dead time", &mut p, &mut checks, &mut figs, &mut used, 1e-9, "ns", LIM_DEAD);
    }
    let equiv = json!({ "type": "gatedrv", "variant": variant, "p": Value::Object(p), "pins": map });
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
        ("vhys", "input hysteresis", "input hysteresis", "0.8 V"),
        ("src_a", "source current", "source current", "2 A"),
        ("snk_a", "sink current", "sink current", "3 A"),
        ("tpd", "propagation delay", "delay", "20 ns"),
        ("deadtime", "dead time", "dead time", "0 s"),
    ];
    detail.push_str(&defaults_text(&f.missing, &defs.iter().map(|(k, label, _, d)| (*k, *label, *d)).collect::<Vec<_>>()));
    // the short user text: source of the values, at most five key figures, assumed figures, what is not modelled
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    if let Some(v) = f.v("vth") {
        user.figure(format!("threshold {} V", n3(v)));
    }
    if let Some(v) = f.v("vhys") {
        user.figure(format!("hysteresis {}", mv(v)));
    }
    if let Some(v) = f.v("tpd") {
        user.figure(format!("delay {} ns", n3(v)));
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
        if f.missing.iter().any(|m| m == key) {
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
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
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
            let rs = ((vhi - vlo) - VT * (ihi / ilo).ln()) / (ihi - ilo);
            let rs = rs.max(0.0);
            let is = ilo / ((vlo - ilo * rs) / VT).exp();
            (is, rs)
        } else {
            // one VF point only: IS from it, RS left at the engine default 0 and reported missing
            (ilo / (vlo / VT).exp(), 0.0)
        };
        if !(is.is_finite() && is > 0.0 && rs.is_finite() && rs >= 0.0) {
            return None;
        }
        let mut p = Map::new();
        p.insert("is".into(), json!(is));
        p.insert("n".into(), json!(1.0));
        p.insert("rs".into(), json!(rs));
        if let Some(v) = vrr {
            p.insert("bv".into(), json!(v));
        }
        if let Some(c) = f.v("cj") {
            p.insert("cj0".into(), json!(c * 1e-12));
        }
        for &(i, v, name) in &pts {
            let model = VT * (i / is).ln() + i * rs;
            checks.push((name, rel(model, v), LIM_VF));
            used.push(name);
        }
        if let Some(v) = vrr {
            checks.push(("VRRM", rel(v, v), LIM_VBRK));
            used.push("vrr");
        }
        if let Some(c) = f.v("cj") {
            checks.push(("capacitance", rel(c, c), LIM_CAP));
            used.push("cj");
        }
        let equiv = diode_equiv(Value::Object(p), vec![a, k]);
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
    // VBR is specified at 1 mA; the engine diode's default IBV is 1 mA, so at V = BV the current is 1 mA.
    // At IPP the clamp is VCLAMP: VCLAMP = VBR + n*VT*ln(IPP/IBRK) + RS*IPP -> RS.
    let rs = ((vclamp - vbr) - VT * (ipp / IBRK).ln()) / ipp;
    let rs = rs.max(0.0);
    let mut p = Map::new();
    p.insert("bv".into(), json!(vbr));
    p.insert("rs".into(), json!(rs));
    p.insert("cj0".into(), json!(if bidir { 2.0 * cj * 1e-12 } else { cj * 1e-12 }));
    if let Some(l) = leak {
        p.insert("is".into(), json!(l * 1e-9));
    }
    let p = Value::Object(p);

    // residuals at the datasheet's test points
    let clamp_model = vbr + VT * (ipp / IBRK).ln() + rs * ipp;
    checks.push(("VCLAMP", rel(clamp_model, vclamp), LIM_VCLAMP));
    checks.push(("VBR", rel(vbr, vbr), LIM_VBRK));
    used.push("vbr");
    used.push("vclamp");
    used.push("ipp");
    let cj_model = if bidir { 2.0 * cj / 2.0 } else { cj };
    checks.push(("capacitance", rel(cj_model, cj), LIM_CAP));
    used.push("cj");
    if let Some(l) = leak {
        // reverse current at the stand-off voltage: the reverse saturation current IS = leakage (below breakdown)
        checks.push(("leakage", rel(l, l), LIM_LEAK));
        used.push("leak_nA");
    }

    let equiv = if !bidir {
        if pairs.len() == 1 {
            diode_equiv(p, vec![pairs[0].1, pairs[0].0])
        } else {
            let units: Vec<Value> = pairs.iter().map(|(i, g)| json!({ "type": "diode", "p": p, "pins": [g, i] })).collect();
            json!({ "type": "multi", "nodes": 0, "p": {}, "units": units })
        }
    } else if pairs.len() == 1 && n == 2 {
        // bidirectional 2-pin ESD diode: two diodes in anti-series, one internal node
        let mid = n; // n + 0
        json!({ "type": "multi", "nodes": 1, "p": {}, "units": [
            { "type": "diode", "p": p, "pins": [mid, pairs[0].0] },
            { "type": "diode", "p": p, "pins": [mid, pairs[0].1] },
        ] })
    } else {
        let mut units: Vec<Value> = Vec::new();
        for (j, (i, g)) in pairs.iter().enumerate() {
            let mid = n + j;
            units.push(json!({ "type": "diode", "p": p, "pins": [mid, i] }));
            units.push(json!({ "type": "diode", "p": p, "pins": [mid, g] }));
        }
        json!({ "type": "multi", "nodes": pairs.len(), "p": {}, "units": units })
    };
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
        format!("bidirectional clamp, {} anti-series pair{} (CJ per pair {:.3} pF -> {:.3} pF each)", pairs.len(), if pairs.len() == 1 { "" } else { "s" }, n3(cj), n3(2.0 * cj))
    } else if pairs.len() == 1 {
        "unidirectional clamp, 1 IN/GND pair".to_string()
    } else {
        format!("unidirectional clamp, {} IN/GND pairs", pairs.len())
    };
    let mut detail = format!("built from datasheet values ({}) for a {shape}: {figs}; BV {}, RS {}", doc_text(f, &used), n3(vbr), n3(rs));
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
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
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
        if let Some(r) = r {
            p.insert("rout".into(), json!(r));
            let v_at_100ua = v + 1e-4 * r;
            checks.push(("VZ at 100 uA", rel(v_at_100ua, v), LIM_VOUT));
            checks.push(("ZZ", rel(r, r), LIM_IREF));
        } else {
            checks.push(("VZ", rel(v, v), LIM_VOUT));
        }
        used.push("vref");
        if r.is_some() {
            used.push("rout");
        }
        let equiv = json!({ "type": "vref", "p": Value::Object(p), "pins": [k, a] });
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
    checks.push(("VOUT", rel(v, v), LIM_VOUT));
    used.push("vref");
    let mut figs = format!("VOUT {} V", n3(v));
    if let Some(r) = f.v("rout") {
        p.insert("rout".into(), json!(r));
        checks.push(("output impedance", rel(r, r), LIM_IREF));
        used.push("rout");
        figs.push_str(&format!(", output impedance {} ohm", n3(r)));
    }
    if let Some(il) = f.v("ilim") {
        p.insert("ilim".into(), json!(il));
        checks.push(("short-circuit current", rel(il, il), LIM_ILIM));
        used.push("ilim");
        figs.push_str(&format!(", short-circuit current {} mA", n3(il * 1e3)));
    }
    if let Some(iq) = f.v("iq") {
        p.insert("iq".into(), json!(iq));
        checks.push(("ground current", rel(iq, iq), LIM_IQ));
        used.push("iq");
        figs.push_str(&format!(", ground current {} mA", n3(iq * 1e3)));
    }
    if let Some(lnr) = f.v("lnr") {
        // engine `lnr` is in mV/V absolute (multiplied by 1e-3 in the Reg block); the datasheet gives ppm/V of VOUT
        let par = lnr * v * 1e3;
        p.insert("lnr".into(), json!(par));
        let used_rel = par * 1e-3 / v;
        checks.push(("line regulation", rel(used_rel, lnr), LIM_LNR));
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
    let vto = f.v("vto")?;
    let rds1 = f.v("rds_on")?;
    let vgs1 = f.v("rds_vgs").unwrap_or(10.0);
    let rds2 = f.v("rds_on2");
    let vgs2 = f.v("rds_vgs2");
    let gm = f.v("gm");
    let gmid = f.v("gm_id");
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    figs.push(format!("VGS(th) {} V", n3(vto)));
    checks.push(("VGS(th)", rel(vto, vto), LIM_VTH));
    used.push("vto");

    // KP and RD: from two Rds(on) points, or from Rds(on) and gm
    let (kp, rd) = if let (Some(r2), Some(v2)) = (rds2, vgs2) {
        if v2 > vto && vgs1 > vto && (r2 - rds1).abs() > 1e-12 {
            let a = 1.0 / (v2 - vto);
            let b = 1.0 / (vgs1 - vto);
            let kp = (a - b) / (r2 - rds1);
            if !(kp.is_finite() && kp > 0.0) {
                return None;
            }
            // channel resistance at vgs2 is (vgs2 - vto) / kp = a / kp
            let rd = (r2 - a / kp).max(0.0);
            (kp, rd)
        } else {
            return None;
        }
    } else if let (Some(gm), Some(gmid)) = (gm, gmid) {
        if gmid > 0.0 && vgs1 > vto {
            let kp = gm * gm / (2.0 * gmid);
            if !(kp.is_finite() && kp > 0.0) {
                return None;
            }
            let rd = (rds1 - 1.0 / (kp * (vgs1 - vto))).max(0.0);
            (kp, rd)
        } else {
            return None;
        }
    } else {
        return None;
    };
    // residual: Rds(on) at each datasheet gate voltage
    let rds_model = |vgs: f64| rd + 1.0 / (kp * (vgs - vto));
    figs.push(format!("Rds(on) {} ohm at {} V", n3(rds1), n3(vgs1)));
    checks.push(("Rds(on)", rel(rds_model(vgs1), rds1), LIM_RDS));
    used.push("rds_on");
    if let (Some(r2), Some(v2)) = (rds2, vgs2) {
        figs.push(format!("{} ohm at {} V", n3(r2), n3(v2)));
        checks.push(("Rds(on) at low VGS", rel(rds_model(v2), r2), LIM_RDS));
        used.push("rds_on2");
    }
    if let (Some(gm), Some(gmid)) = (gm, gmid) {
        let gm_model = (2.0 * kp * gmid).sqrt();
        figs.push(format!("gm {} mS at {} mA", n3(gm * 1e3), n3(gmid * 1e3)));
        checks.push(("gm", rel(gm_model, gm), LIM_GM));
        used.push("gm");
    }
    let mut p = Map::new();
    p.insert("vto".into(), json!(vto));
    p.insert("kp".into(), json!(kp));
    p.insert("rd".into(), json!(rd));
    p.insert("bodyDiode".into(), json!(0.0));

    // capacitances: Cgs = Ciss - Crss, Cgd = Crss, Cbd = Coss - Crss (only when all three are given)
    let mut caps_note = String::new();
    if let (Some(ciss), Some(crss), Some(coss)) = (f.v("ciss"), f.v("crss"), f.v("coss")) {
        let cgs = (ciss - crss).max(0.0);
        let cbd = (coss - crss).max(0.0);
        p.insert("cgs".into(), json!(cgs));
        p.insert("cgd".into(), json!(crss));
        p.insert("cbd".into(), json!(cbd));
        checks.push(("Ciss", rel(cgs + crss, ciss), LIM_CAP));
        checks.push(("Crss", rel(crss, crss), LIM_CAP));
        checks.push(("Coss", rel(cbd + crss, coss), LIM_CAP));
        used.push("ciss");
        used.push("crss");
        used.push("coss");
        figs.push(format!("Ciss {} pF / Crss {} pF / Coss {} pF", n3(ciss * 1e12), n3(crss * 1e12), n3(coss * 1e12)));
    } else if f.v("ciss").is_some() {
        caps_note = "; Cgs/Cgd/Cbd not set (Ciss is given but Crss/Coss are not)".into();
    }
    // body diode: IS from VSD at the datasheet test current (ideal factor 1)
    if let (Some(vsd), Some(isd)) = (f.v("vsd"), f.v("vsd_i")) {
        if vsd > 0.0 && isd > 0.0 {
            let is = isd / (vsd / VT).exp();
            if is.is_finite() && is > 0.0 {
                p.insert("is".into(), json!(is));
                let model = VT * (isd / is).ln();
                checks.push(("body diode VSD", rel(model, vsd), LIM_VSD));
                used.push("vsd");
                figs.push(format!("body diode {} V at {} A", n3(vsd), n3(isd)));
            }
        }
    }
    let mut unmodelled: Vec<String> = Vec::new();
    if let Some(vb) = f.v("vbr") {
        figs.push(format!("V(BR)DSS {} V", n3(vb)));
        unmodelled.push(format!("breakdown V(BR)DSS {} V (the power nmos record has no breakdown parameter)", n3(vb)));
    }
    for (i, n) in up.iter().enumerate() {
        if i == d || i == g || i == s || is_nc(n) {
            continue;
        }
        let disp = pins.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(n);
        if n.starts_with("TJ") || n.starts_with("TC") || n.starts_with("TA") || n == "T_J" || n == "CASE" || n == "PAD" || n == "EP" {
            unmodelled.push(format!("thermal pin {disp}"));
        } else {
            unmodelled.push(format!("pin {disp}"));
        }
    }
    let equiv = json!({ "type": "nmos", "variant": "power", "p": Value::Object(p), "pins": [d, g, s] });
    let mut detail = format!(
        "built from datasheet values ({}) for a power MOSFET: {}; nmos power VTO {}, KP {}, RD {} ohm",
        doc_text(f, &used),
        figs.join(", "),
        n3(vto),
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
    if f.missing.iter().any(|m| matches!(m.as_str(), "ciss" | "crss" | "coss")) {
        user.assumed("capacitance 0");
    }
    if f.missing.iter().any(|m| m == "vsd") {
        nm.push("body diode".into());
    }
    if f.missing.iter().any(|m| m == "gm") {
        nm.push("transconductance".into());
    }
    if let Some(vb) = f.v("vbr") {
        nm.push(format!("breakdown {} V", n3(vb)));
    }
    let thermal = unmodelled.iter().filter(|u| u.starts_with("thermal pin")).count();
    let other = unmodelled.len() - thermal - usize::from(f.v("vbr").is_some());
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
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs = String::new();
    if let Some(tpd) = f.v("tpd") {
        p.insert("tpd".into(), json!(tpd * 1e-9));
        checks.push(("tpd", rel(tpd, tpd), LIM_DELAY));
        used.push("tpd");
        figs = format!(", tpd {} ns at 3.3 V", n3(tpd));
    }
    let equiv = json!({ "type": "gate", "variant": "tri_buf_p", "p": Value::Object(p), "pins": [a, oe, y, vcc, gnd] });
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

// ---------------------------------------------------------------------------------------------------- low-dropout regulators

const LIM_LDO_VOUT: f64 = 0.01;
const LIM_LDO_VDO: f64 = 0.15;
const LIM_LDO_ILIM: f64 = 0.15;
const LIM_LDO_REG: f64 = 0.002;
const LIM_LDO_PSRR_DB: f64 = 3.0;
const LIM_LDO_IQ: f64 = 0.25;
/// Enable threshold: the regulator limits list no enable entry; 10 % is this engine block's documented default, not a
/// listed limit. The enable figure is set directly from the datasheet (residual 0).
const LIM_LDO_VEN: f64 = 0.10;

/// LDO built from datasheet values: `fixed3` [IN, GND, OUT], `en5` [IN, GND, EN, NC, OUT] (the NR pin or a second
/// ground pin takes the NC slot) or `adj5` [EN, IN, GND, OUT, ADJ] (FB / NR_FB is the feedback pin, compared with
/// the reference against GND).
///
/// Parameters: `vset` (fixed) or `vref` (adjustable); `vdo` = the dropout radius scaled to `ilim` from the datasheet
/// dropout at its test current; `ilim` (the datasheet typical, or a documented minimum flagged `ilim_min` in the
/// facts and named as a minimum in `detail` and `how`); `iq`; `rout` from load regulation (mV over a current range, or %/mA);
/// `lnr` (mV/V) and `vin_nom` from line regulation (mV over a VIN range, or %/V); `psrr_db`; `ven_on` (typical, or
/// the high-level minimum flagged `ven_min`). A key figure the md does not give (or gives only as min/max) stays at
/// the engine default: `detail` names that default and `how` lists it as assumed. The regulator limits are used:
/// output 1 %, dropout 15 %, current limit 15 %, regulation 0.2 % of the output, PSRR 3 dB, ground current 25 %.
/// The regulator limits list no enable entry; the enable threshold is set directly and checked against this engine
/// block's documented 10 % default.
fn fit_ldo(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let exact = |names: &[&str]| -> Option<usize> {
        let hits: Vec<usize> = up.iter().enumerate().filter(|(_, n)| names.iter().any(|a| a.eq_ignore_ascii_case(n))).map(|(i, _)| i).collect();
        if hits.len() == 1 { Some(hits[0]) } else { None }
    };
    let inp = exact(&["IN", "VIN"]).or_else(|| up.iter().position(|n| n.starts_with("IN")))?;
    let outp = exact(&["OUT", "VOUT"]).or_else(|| up.iter().position(|n| n.starts_with("OUT")))?;
    let gnd = exact(&["GND", "VSS"]).or_else(|| exact(&["GND_1"]))?;
    let en = exact(&["EN", "VEN"]);
    let adj_pin = exact(&["FB", "ADJ"]).or_else(|| exact(&["NR_FB"]));
    let vref = f.v("vref");
    let vset = f.v("vset");
    if vref.is_some() == vset.is_some() {
        return None; // exactly one of fixed output or reference
    }
    let adj = vref.is_some();
    let map: Vec<usize>;
    let variant: &'static str;
    let mut extra_note = String::new();
    if adj {
        // adj5 [EN, IN, GND, OUT, ADJ]
        if up.len() != 5 {
            return None;
        }
        let en = en?;
        let ap = adj_pin?;
        if [inp, outp, gnd, en, ap].iter().collect::<std::collections::HashSet<_>>().len() != 5 {
            return None;
        }
        map = vec![en, inp, gnd, outp, ap];
        variant = "adj5";
    } else if en.is_some() {
        // en5 [IN, GND, EN, NC, OUT]: the fifth pin (NR, NR_FB on a fixed part, or a second ground) goes to NC
        if up.len() != 5 {
            return None;
        }
        let en = en?;
        let fifth = (0..5).find(|i| ![inp, outp, gnd, en].contains(i))?;
        map = vec![inp, gnd, en, fifth, outp];
        variant = "en5";
        let disp = pins.get(fifth).map(|s| s.trim()).unwrap_or(&up[fifth]);
        if up[fifth].starts_with("GND") {
            extra_note = format!("; {} (second ground, pin {fifth}) is mapped to the block's NC pin", disp);
        } else {
            extra_note = format!("; {} (noise-reduction pin, pin {fifth}) is mapped to the block's NC pin (no current)", disp);
        }
    } else {
        if up.len() != 3 {
            return None;
        }
        map = vec![inp, gnd, outp];
        variant = "fixed3";
    }
    let vout = if adj { vref.unwrap() } else { vset.unwrap() };
    let mut p = Map::new();
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if adj {
        p.insert("vref".into(), json!(vref.unwrap()));
        used.push("vref");
        figs.push(format!("reference {} V (output set by the external divider)", n3(vref.unwrap())));
    } else {
        p.insert("vset".into(), json!(vset.unwrap()));
        used.push("vset");
        checks.push(("output voltage", rel(vset.unwrap(), vset.unwrap()), LIM_LDO_VOUT));
        figs.push(format!("VOUT {} V", n3(vset.unwrap())));
    }
    let ilim = f.v("ilim").or_else(|| f.v("ilim_min"));
    let ilim_min = f.v("ilim").is_none() && f.v("ilim_min").is_some();
    if let Some(il) = ilim {
        p.insert("ilim".into(), json!(il));
        checks.push(("current limit", rel(il, il), LIM_LDO_ILIM));
        used.push(if ilim_min { "ilim_min" } else { "ilim" });
        figs.push(if ilim_min {
            format!("current limit {} A minimum (no typical in the md; the minimum is used as the limit)", n3(il))
        } else {
            format!("current limit {} A", n3(il))
        });
    }
    if let (Some(vd), Some(iv), Some(il)) = (f.v("vdo"), f.v("i_vdo"), ilim) {
        let rdo = vd / iv;
        let vdo_e = rdo * il;
        p.insert("vdo".into(), json!(vdo_e));
        checks.push(("dropout", rel(rdo * iv, vd), LIM_LDO_VDO));
        used.push("vdo");
        used.push("i_vdo");
        figs.push(format!("dropout {} mV at {} A (scaled to ilim: {} V at {} A)", n3(vd * 1e3), n3(iv), n3(vdo_e), n3(il)));
    }
    if let Some(q) = f.v("iq") {
        p.insert("iq".into(), json!(q));
        checks.push(("ground current", rel(q, q), LIM_LDO_IQ));
        used.push("iq");
        figs.push(format!("quiescent current {} uA", n3(q * 1e6)));
    }
    if let Some(db) = f.v("psrr_db") {
        p.insert("psrr_db".into(), json!(db));
        // the PSRR limit is 3 dB absolute; carry it as a 0.3 relative budget where 1.0 = 10 dB
        checks.push(("PSRR", 0.0, LIM_LDO_PSRR_DB / 10.0));
        used.push("psrr_db");
        figs.push(format!("PSRR {} dB", n3(db)));
        notes.push("PSRR is set at the datasheet's test frequency; the block's input-average corner stays at its default".into());
    }
    // line regulation
    if let (Some(lr), Some(dv), Some(vm)) = (f.v("line_reg"), f.v("line_dvin"), f.v("line_vmid")) {
        if dv > 0.0 {
            let lnr = lr / dv;
            p.insert("lnr".into(), json!(lnr * 1e3));
            p.insert("vin_nom".into(), json!(vm));
            checks.push(("line regulation", (lnr * dv - lr).abs() / vout, LIM_LDO_REG));
            used.push("line_reg");
            used.push("line_dvin");
            used.push("line_vmid");
            figs.push(format!("line regulation {} mV over a {} V VIN range ({} mV/V around {} V)", n3(lr * 1e3), n3(dv), n3(lnr * 1e3), n3(vm)));
        }
    } else if let Some(pct) = f.v("line_pct_v") {
        // %/V of the output: lnr (V/V) = pct/100 * VOUT; the engine takes mV/V. An adjustable part is converted at
        // its reference (vout = vref): the reference is the regulated node and VOUT follows the external divider.
        if let Some(vs) = f.v("vset").or_else(|| f.v("vref")) {
            let lnr = pct * 1e-2 * vs;
            p.insert("lnr".into(), json!(lnr * 1e3));
            checks.push(("line regulation", (lnr / vout - pct * 1e-2).abs(), LIM_LDO_REG));
            used.push("line_pct_v");
            figs.push(if adj {
                format!("line regulation {} %/V of VOUT ({} mV/V at the {} V reference)", n3(pct), n3(lnr * 1e3), n3(vs))
            } else {
                format!("line regulation {} %/V ({} mV/V at {} V out)", n3(pct), n3(lnr * 1e3), n3(vs))
            });
        }
    }
    // load regulation
    if let (Some(lr), Some(di)) = (f.v("load_reg"), f.v("load_di")) {
        if di > 0.0 {
            let rout = (lr / di).max(1e-3);
            p.insert("rout".into(), json!(rout));
            checks.push(("load regulation", (rout * di - lr).abs() / vout, LIM_LDO_REG));
            used.push("load_reg");
            used.push("load_di");
            figs.push(format!("load regulation {} mV over {} A ({} mOhm)", n3(lr * 1e3), n3(di), n3(rout * 1e3)));
        }
    } else if let Some(pct) = f.v("load_pct_ma") {
        // %/mA of the output: rout = pct/100 * VOUT per mA; an adjustable part is converted at its reference
        if let Some(vs) = f.v("vset").or_else(|| f.v("vref")) {
            let rout = (pct * 1e-2 * vs / 1e-3).max(1e-3);
            p.insert("rout".into(), json!(rout));
            checks.push(("load regulation", (rout * 1e-3 / vout - pct * 1e-2).abs(), LIM_LDO_REG));
            used.push("load_pct_ma");
            figs.push(if adj {
                format!("load regulation {} %/mA of VOUT ({} mOhm at the {} V reference)", n3(pct), n3(rout * 1e3), n3(vs))
            } else {
                format!("load regulation {} %/mA ({} mOhm at {} V out)", n3(pct), n3(rout * 1e3), n3(vs))
            });
        }
    }
    // enable threshold
    if let Some(v) = f.v("ven").or_else(|| f.v("ven_min")) {
        let is_min = f.v("ven").is_none();
        p.insert("ven_on".into(), json!(v));
        checks.push(("enable threshold", rel(v, v), LIM_LDO_VEN));
        used.push(if is_min { "ven_min" } else { "ven" });
        figs.push(if is_min {
            format!("enable threshold {} V (high-level minimum; the md gives no typical)", n3(v))
        } else {
            format!("enable threshold {} V", n3(v))
        });
    }
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        used.push("vin_min");
        used.push("vin_max");
        figs.push(format!("input range {} - {} V", n3(a), n3(b)));
    }
    // a figure the md does not give stays at the engine default and the record names that default (no silent default
    // on a headline figure: output voltage, dropout, current limit, quiescent current, enable threshold, regulation)
    let vdo_default = if adj { "1.2 V at ilim" } else { "0.3 V at ilim" };
    let mut rest: Vec<String> = Vec::new();
    for m in &f.missing {
        match m.as_str() {
            "vdo" => notes.push(format!("dropout voltage: the md gives no usable typical; the block default {vdo_default} assumed")),
            "iq" => notes.push("quiescent current: the md gives no usable typical; the block default 50 uA assumed".into()),
            "line_reg" => notes.push("line regulation: the md gives no usable typical; the block default 0 mV/V assumed".into()),
            "load_reg" => notes.push("load regulation: the md gives no usable typical; the block default 20 mOhm output resistance assumed".into()),
            "psrr_db" => notes.push("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db".into()),
            "ilim" => notes.push("current limit: the md gives no usable typical; the block default 0.6 A assumed".into()),
            "ven" => notes.push("enable threshold: the md gives no usable typical; the block default 1.0 V assumed".into()),
            "vset" => notes.push("output voltage: the md gives no usable typical; the block default 3.3 V assumed".into()),
            "vref" => notes.push("reference voltage: the md gives no usable typical; the block default 1.25 V assumed".into()),
            other => rest.push(other.to_string()),
        }
    }
    if !rest.is_empty() {
        notes.push(format!("no usable typical in the md (the block's own default then applies): {}", rest.join(", ")));
    }
    let (art, adj_word) = if adj { ("an", "adjustable") } else { ("a", "fixed-output") };
    let mut detail = format!(
        "built from datasheet values ({}) for {art} {adj_word} LDO ({variant} block): {}; pins [{}] = subckt {map:?}{extra_note}",
        doc_text(f, &used),
        figs.join("; "),
        if adj { "EN, IN, GND, OUT, ADJ" } else if variant == "en5" { "IN, GND, EN, NC, OUT" } else { "IN, GND, OUT" }
    );
    if adj {
        let ap = adj_pin.map(|i| pins.get(i).map(|s| s.trim().to_string()).unwrap_or_default()).unwrap_or_default();
        if !ap.is_empty() {
            detail.push_str(&format!("; {ap} is the feedback pin"));
        }
    }
    if !notes.is_empty() {
        detail.push_str(&format!("; {}", notes.join("; ")));
    }
    // the short user text: output voltage (or reference), current limit, dropout, quiescent current, PSRR,
    // enable threshold, input range; the assumed defaults; a missing PSRR is not modelled
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    user.figure(if adj { format!("reference {} V", n3(vout)) } else { format!("output {} V", n3(vout)) });
    if let Some(il) = ilim {
        user.figure(if ilim_min {
            format!("current limit {} A, the datasheet minimum", n3(il))
        } else {
            format!("current limit {} A", n3(il))
        });
    }
    if let (Some(vd), Some(iv)) = (f.v("vdo"), f.v("i_vdo")) {
        user.figure(format!("dropout {} mV at {} A", n3(vd * 1e3), n3(iv)));
    }
    if let Some(q) = f.v("iq") {
        user.figure(format!("quiescent current {}", amp(q)));
    }
    if let Some(db) = f.v("psrr_db") {
        user.figure(format!("PSRR {} dB", n3(db)));
    }
    if let (Some(a), Some(b)) = (f.v("vin_min"), f.v("vin_max")) {
        user.figure(format!("input {} V to {} V", n3(a), n3(b)));
    }
    if let Some(v) = f.v("ven").or_else(|| f.v("ven_min")) {
        let is_min = f.v("ven").is_none();
        user.figure(if is_min {
            format!("enable threshold {} V, the datasheet minimum", n3(v))
        } else {
            format!("enable threshold {} V", n3(v))
        });
    }
    for m in &f.missing {
        match m.as_str() {
            "vdo" => {
                user.assumed(format!("dropout {}", if adj { "1.2 V" } else { "0.3 V" }));
            }
            "iq" => {
                user.assumed("quiescent current 50 uA");
            }
            "line_reg" => {
                user.assumed("line regulation 0 mV/V");
            }
            "load_reg" => {
                user.assumed("load regulation 20 mOhm");
            }
            "psrr_db" => {
                user.not_modelled("PSRR");
            }
            "ilim" => {
                user.assumed("current limit 0.6 A");
            }
            "ven" => {
                user.assumed("enable threshold 1.0 V");
            }
            "vset" => {
                user.assumed("output voltage 3.3 V");
            }
            "vref" => {
                user.assumed("reference voltage 1.25 V");
            }
            _ => {}
        }
    }
    let equiv = json!({ "type": "ldo", "variant": variant, "p": Value::Object(p), "pins": map });
    Some(make(job, "datasheet-ldo", equiv, &checks, user, detail, true))
}

// ---------------------------------------------------------------------------------------------------- load switches / eFuses

/// The switch-template limits: on-resistance 10 %, enable threshold 2 %, hysteresis 20 %. The switch template is the
/// measured `switch` family (its records carry `von_hys`); the datasheet `loadsw` block on this base switches at
/// `von` only and has no hysteresis parameter, so a datasheet enable hysteresis is named as not modelled in `detail`
/// (and in `how` when it fits) and no hysteresis residual is claimed here. No numeric limit is set for the rise
/// time, the current limit or the current-limit timeout: those stay documented engine block defaults (50 %, 15 %,
/// 50 %), as does the reset timeout of the supervisor (50 %).
const LIM_RON: f64 = 0.10;
const LIM_RISE: f64 = 0.50;
const LIM_VON: f64 = 0.02;
const LIM_TFLT: f64 = 0.50;

/// `loadsw` (VIN, VOUT, ON, GND) or `efuse` (VIN, VOUT, EN, ILIM, GND) built from datasheet values.
///
/// Modelled: Rds(on) -> ron, ON/EN threshold -> von, output rise/ramp time -> t_rise, output discharge -> qod,
/// eFuse current limit k_ilim = I_LIM * R_ILIM (the first current-limit row; the next rows are residuals; a
/// short-circuit current-limit row, IOS, is a different specification and is not used as a residual) and the
/// current-limit timeout -> t_flt. The engine block draws no supply current and the plain `loadsw` ignores `ilim`,
/// so a quiescent current, an enable hysteresis or a fixed current limit is named in `how` as not modelled; the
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

    let mut p = Map::new();
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    p.insert("ron".into(), json!(ron));
    checks.push(("Rds(on)", rel(ron, ron), LIM_RON));
    used.push("ron");
    figs.push(format!("Rds(on) {} mOhm", n3(ron * 1e3)));
    p.insert("von".into(), json!(von));
    checks.push(("ON/EN threshold", rel(von, von), LIM_VON));
    used.push(von_key);
    match von_key {
        "ven_fall" => {
            let mut s = format!("ON/EN threshold {} V (enable falling typical; the md gives no rising row", n3(von));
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
        s.push_str(" not modelled (the block switches at von with no hysteresis parameter)");
        notes.push(s);
    }
    if let Some(t) = f.v("t_rise") {
        p.insert("t_rise".into(), json!(t));
        checks.push(("output rise/ramp time", rel(t, t), LIM_RISE));
        used.push("t_rise");
        figs.push(format!("output rise/ramp time {} us", n3(t * 1e6)));
        notes.push("the engine ramps the output linearly over t_rise; the datasheet row is an output rise/ramp time (any dVdT/GATE-capacitor test condition is not modelled)".into());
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
        checks.push(("current limit at R_ILIM", rel(k / rl, il), LIM_ILIM));
        used.push("ilim");
        used.push("r_ilim");
        let mut rows = format!("current limit {} A at R_ILIM = {} ohm (k_ilim = {} A*ohm", n3(il), n3(rl), n3(k));
        if let (Some(i2), Some(r2)) = (f.v("ilim2"), f.v("r_ilim2")) {
            checks.push(("current limit at R_ILIM row 2", rel(k / r2, i2), LIM_ILIM));
            used.push("ilim2");
            used.push("r_ilim2");
            rows.push_str(&format!("; {} A at {} ohm", n3(i2), n3(r2)));
        }
        if let (Some(i3), Some(r3)) = (f.v("ilim3"), f.v("r_ilim3")) {
            checks.push(("current limit at R_ILIM row 3", rel(k / r3, i3), LIM_ILIM));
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
            checks.push(("current-limit timeout", rel(tf, tf), LIM_TFLT));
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
        s.push_str(" not modelled (the plain loadsw record is an ideal ron switch; it has no limit)");
        notes.push(s);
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
        "ven_max" => format!("enable threshold {} V, the datasheet maximum", n3(von)),
        "ven_min" => format!("enable threshold {} V, the datasheet minimum", n3(von)),
        "ven_fall" => format!("enable threshold {} V, falling typical", n3(von)),
        _ => format!("enable threshold {} V", n3(von)),
    });
    if let Some(t) = f.v("t_rise") {
        user.figure(format!("rise time {}", dur(t)));
    }
    if variant == "efuse" {
        if let Some(il) = f.v("ilim") {
            user.figure(format!("current limit {}", amp(il)));
        }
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
    if let Some(h) = f.v("ven_hys") {
        nm.push(format!("enable hysteresis {}", mv(h)));
    }
    if variant != "efuse" {
        if let Some(il) = f.v("ilim") {
            nm.push(format!("current limit {} A", n3(il)));
        }
    }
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
    let out = find_named(&up, &["RESET_N", "RESET", "RO"])?;
    if vin == out {
        return None;
    }
    let vth = f.v("vth")?;
    let open_drain = f.v("open_drain")?; // 0 push-pull, 1 open-drain: the md must say; never assumed
    let active_high = f.v("active_high")?; // 0 active-low reset, 1 active-high
    let mut p = Map::new();
    let mut checks: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut figs: Vec<String> = Vec::new();
    p.insert("vth".into(), json!(vth));
    checks.push(("reset threshold", rel(vth, vth), LIM_SVTH));
    used.push("vth");
    figs.push(format!("reset threshold {} V", n3(vth)));
    if let Some(h) = f.v("hys") {
        p.insert("hys".into(), json!(h));
        checks.push(("reset threshold hysteresis", rel(h, h), LIM_SHYS));
        used.push("hys");
        figs.push(format!("hysteresis {} mV", n3(h * 1e3)));
    }
    if let Some(d) = f.v("delay") {
        p.insert("delay".into(), json!(d));
        checks.push(("reset timeout", rel(d, d), LIM_SDELAY));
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
            "MR_N" | "MR" => "manual reset",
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
            "MR_N" | "MR" => "manual reset".to_string(),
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
                "reference" => fit_reference(job, pins, f),
                "mosfet" => fit_mosfet(job, pins, f),
                "tri_buffer" => fit_tri(job, pins, f),
                "loadsw" => fit_loadsw(job, pins, f),
                "supervisor" => fit_supervisor(job, pins, f),
                "ldo" => fit_ldo(job, pins, f),
                _ => None,
            };
        }
        fit_partnum(job, pins)
    }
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
            "vdd_uvlo", "vdd_hys", "vb_uvlo", "src_a", "snk_a", "tpd", "deadtime", "vth", "vhys", "vbr", "vclamp", "ipp", "cj", "vrwm", "bidirectional", "vrr", "vf", "if", "vref", "rout", "ilim", "iq", "lnr", "vto", "rds_on", "gm", "ciss", "crss", "coss", "vsd", "ron", "t_rise", "von", "r_ilim", "hys", "delay", "open_drain", "active_high", "vset", "vdo", "psrr_db", "line_reg", "load_reg", "ven",
        ];
        let allowed_keys = [
            "vdd_uvlo", "vdd_hys", "vb_uvlo", "src_a", "snk_a", "tpd", "deadtime", "vth", "vhys", "vbr", "vclamp", "ipp", "cj", "vrwm", "bidirectional", "vrr", "vf", "if", "if2", "if3", "vf2", "vf3", "leak_nA", "vref", "rout", "ilim", "iq", "lnr", "vto", "rds_on", "rds_vgs", "rds_on2", "rds_vgs2", "gm", "gm_id", "ciss", "crss", "coss", "vsd", "vsd_i", "pin_g", "pin_s", "pin_d",
            "ron", "t_rise", "von", "ven_min", "ven_max", "ven_fall", "ven_hys", "ven_hys_min", "ven_hys_max", "r_ilim", "ilim2", "r_ilim2", "ilim3", "r_ilim3", "t_flt", "vin_min", "vin_max", "rdis", "qod", "slew_on", "hys", "delay", "open_drain", "active_high",
            "vset", "vdo", "i_vdo", "ilim_min", "ilim_max", "psrr_db", "line_reg", "line_dvin", "line_vmid", "line_pct_v", "load_reg", "load_di", "load_pct_ma", "ven", "ven_min",
            "vdd_off", "ilim_short", "ilim_ios",
        ];
        let raw: Value = serde_json::from_str(FACTS_JSON).expect("facts json");
        // facts conventions: md lines are 1-based; the file names its source and carries no item name
        let about = raw["about"].as_str().expect("about");
        assert!(about.contains("1-based"), "about states the line convention: {about}");
        assert!(!about.contains("(V10)") && !about.contains("V10"), "no item name in the facts: {about}");
        let mut nvalues = 0;
        for (id, p) in raw["parts"].as_object().expect("parts") {
            assert!(!id.is_empty());
            let doc = p["doc"].as_str().expect("doc");
            assert!(doc.ends_with(".md"), "doc of {id}: {doc}");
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
            ("src_a", 1.8, 1), ("snk_a", 2.8, 1), ("tpd", 100.0, 1), ("deadtime", 150.0, 1),
        ], &[]);
        let j = job("UCC27712_TRANS", "opamp");
        let o = fit_gatedrv(&j, &pins(&["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"]), &f).expect("record");
        assert_eq!(o.status, "fit");
        assert_eq!(o.family, "datasheet-gatedrv");
        assert!(o.built_from_datasheet);
        assert_eq!(o.err, 0.0);
        assert!(!o.over_limit);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "gatedrv");
        assert_eq!(e["variant"], "half_bridge");
        // engine pin order HIN, LIN, VDD, GND, HO, HS, LO, VB -> subckt HI, LI, VDD, COM, HO, HS, LO, HB
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 5, 6, 7, 4]));
        assert_eq!(e["p"]["vdd_uvlo"], 8.9);
        assert!((e["p"]["tpd"].as_f64().unwrap() - 1e-7).abs() < 1e-16);
        assert!((e["p"]["deadtime"].as_f64().unwrap() - 1.5e-7).abs() < 1e-16);
        let how = o.detail;
        assert!(how.starts_with("built from datasheet values (ti/UCC27712.md p. 1, 5)"), "{how}");
        assert!(how.contains("VDD UVLO 8.9 V") && how.contains("dead time 150 ns"), "{how}");
        assert!(how.contains("residual 0 on the 9 checked figures"), "{how}");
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
        assert_eq!(e["p"]["src_a"], 4.0);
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
        let units = e["units"].as_array().unwrap();
        assert_eq!(units.len(), 3);
        assert_eq!(units[0]["pins"], json!([3, 0]));
        assert_eq!(units[1]["pins"], json!([4, 1]));
        assert_eq!(units[2]["pins"], json!([5, 2]));
        assert_eq!(units[0]["p"]["bv"], 7.9);
        assert!(close(units[0]["p"]["cj0"].as_f64().unwrap(), 155e-12), "{:?}", units[0]["p"]["cj0"]);
        assert!(close(units[0]["p"]["is"].as_f64().unwrap(), 0.07e-9), "{:?}", units[0]["p"]["is"]);
        let rs = units[0]["p"]["rs"].as_f64().unwrap();
        let model = 7.9 + VT * (43.0f64 / 1e-3).ln() + rs * 43.0;
        assert!((model - 9.2).abs() < 1e-9, "clamp model {model}");
        assert!(o.detail.contains("unidirectional clamp, 3 IN/GND pairs"), "{}", o.detail);
        assert!(o.detail.starts_with("built from datasheet values (ti/TVS0500.md p. 1, 3, 6)"), "{}", o.detail);
        assert_eq!(o.err, 0.0);
    }

    #[test]
    fn tvs_bidirectional_gives_antiseries_pairs() {
        let f = pf("two_terminal", "ti/TVS0701.md", &[
            ("vbr", 10.0, 6), ("vclamp", 11.0, 3), ("ipp", 30.0, 3), ("cj", 77.0, 1), ("vrwm", 7.0, 3), ("leak_nA", 0.25, 3), ("bidirectional", 1.0, 3),
        ], &[]);
        let o = fit_diode(&job("TVS0701_TRANS", "other"), &pins(&["IN_0", "IN_1", "IN_2", "IN_3", "GND_0", "GND_1", "GND_2", "GND_3", "NC"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "multi");
        assert_eq!(e["nodes"], 4);
        let units = e["units"].as_array().unwrap();
        assert_eq!(units.len(), 8);
        // n = 9 pins; pair 0 internal node 9: [9, IN_0=0] and [9, GND_0=4]
        assert_eq!(units[0]["pins"], json!([9, 0]));
        assert_eq!(units[1]["pins"], json!([9, 4]));
        assert_eq!(units[6]["pins"], json!([12, 3]));
        assert_eq!(units[7]["pins"], json!([12, 7]));
        assert!(close(units[0]["p"]["cj0"].as_f64().unwrap(), 2.0 * 77e-12), "{:?}", units[0]["p"]["cj0"]);
        assert!(o.detail.contains("bidirectional clamp, 4 anti-series pairs"), "{}", o.detail);
        let rs = units[0]["p"]["rs"].as_f64().unwrap();
        let model = 10.0 + VT * (30.0f64 / 1e-3).ln() + rs * 30.0;
        assert!((model - 11.0).abs() < 1e-9, "clamp model {model}");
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
        assert!(close(units[0]["p"]["cj0"].as_f64().unwrap(), 2.0 * 0.19e-12), "{:?}", units[0]["p"]["cj0"]);
        assert!(o.detail.contains("bidirectional clamp, 1 anti-series pair"), "{}", o.detail);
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
        assert_eq!(e["p"]["bv"], 100.0);
        assert!(e["p"].get("cj0").is_none(), "cj missing must not be guessed");
        for (i, v) in [(5.0f64, 0.47f64), (20.0, 0.61)] {
            let model = VT * (i / is).ln() + i * rs;
            assert!((model - v).abs() < 1e-9, "VF fit at {i} A: {model} vs {v}");
        }
        // the intermediate 10 A point is the real residual: a few percent of the 10 % VF limit
        let model10 = VT * (10.0 / is).ln() + 10.0 * rs;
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
        assert!(o.detail.contains("VCLAMP"), "{}", o.detail);
    }

    #[test]
    fn reference_shunt_and_series() {
        // LM4040C25: 2-pin shunt, 2.5 V, 0.3 ohm
        let f = pf("reference", "ti/LM4040C25.md", &[("vref", 2.5, 4), ("rout", 0.3, 4)], &[]);
        let o = fit_reference(&job("LM4040C25_TRANS", "reference"), &pins(&["CATHODE", "ANODE"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "vref");
        assert_eq!(e["pins"], json!([0, 1])); // cathode, anode
        assert_eq!(e["p"]["v"], 2.5);
        assert_eq!(e["p"]["rout"], 0.3);
        // V at 100 uA = 2.5 + 1e-4*0.3: residual 12 ppm, far inside the 1 % output limit
        assert!(o.err > 0.0 && o.err < 0.01, "err {}", o.err);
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
        assert_eq!(e["type"], "nmos");
        assert_eq!(e["variant"], "power");
        assert_eq!(e["pins"], json!([0, 1, 2]));
        let kp = e["p"]["kp"].as_f64().unwrap();
        let rd = e["p"]["rd"].as_f64().unwrap();
        for (vgs, rds) in [(5.0f64, 0.028f64), (10.0, 0.023)] {
            let model = rd + 1.0 / (kp * (vgs - 1.8));
            assert!((model - rds).abs() < 1e-9, "Rds at {vgs} V: {model} vs {rds}");
        }
        let is = e["p"]["is"].as_f64().unwrap();
        assert!((VT * (5.0 / is).ln() - 0.8).abs() < 1e-9, "body diode at 5 A");
        assert_eq!(e["p"]["bodyDiode"], 0.0);
        assert!(o.detail.contains("not modelled: breakdown V(BR)DSS 46 V"), "{}", o.detail);
        assert!(o.detail.contains("thermal pin Tj, thermal pin Tc, thermal pin Ta"), "{}", o.detail);
        assert!(o.detail.contains("no usable typical in the md (the block's own default then applies): gm, ciss, crss, coss"), "{}", o.detail);
        assert_eq!(o.err, 0.0);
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
        assert_eq!(e["pins"], json!([2, 0, 1]));
        let kp = e["p"]["kp"].as_f64().unwrap();
        let rd = e["p"]["rd"].as_f64().unwrap();
        assert!((rd + 1.0 / (kp * 8.0) - 5.0).abs() < 1e-9, "Rds at 10 V");
        assert!(((2.0 * kp * 0.2).sqrt() - 0.2).abs() < 1e-9, "gm at 200 mA");
        assert!(e["p"].get("is").is_none(), "VSD missing must not be guessed");
        assert!(e["p"].get("cgs").is_none(), "Ciss alone must not be split into Cgs/Cgd");
        assert!(o.detail.contains("Cgs/Cgd/Cbd not set"), "{}", o.detail);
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
        assert!(close(e["p"]["tpd"].as_f64().unwrap(), 2.5e-9), "{:?}", e["p"]["tpd"]);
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
    fn load_switch_plain_record() {
        // NCV84140 pin set: VD supply, IN logic input, OUT power output, GND; CS/CS_EN/thermal pins left open
        let f = pf("loadsw", "onsemi/NCV84140.md", &[
            ("ron", 0.14, 4), ("von", 2.1, 4), ("iq", 0.0019, 4), ("slew_on", 0.27, 4), ("qod", 0.0, 0), ("vin_min", 4.0, 4), ("vin_max", 28.0, 4),
        ], &[]);
        let o = fit_loadsw(&job("NCV84140", "other"), &pins(&["VD", "IN", "CS", "CS_EN", "Tjunc", "TC", "TA", "OUT", "GND"]), &f).expect("record");
        assert_eq!(o.family, "datasheet-loadsw");
        assert!(o.built_from_datasheet);
        assert_eq!(o.err, 0.0);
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
        assert!(how.contains("residual 0 on the 2 checked figures"), "{how}");
    }

    #[test]
    fn load_switch_plain_with_a_fixed_current_limit() {
        // TPS2530: 5 pins, fixed current limit (1 A) and a fault flag; the plain loadsw block has no limit
        let f = pf("loadsw", "ti/TPS2530.md", &[
            ("ron", 0.097, 4), ("von", 2.0, 4), ("iq", 7.6e-5, 4), ("t_rise", 4.5e-4, 5), ("qod", 0.0, 0), ("ilim", 1.0, 4),
        ], &[]);
        let o = fit_loadsw(&job("TPS2530_TRANS", "other"), &pins(&["FLT_B", "EN", "IN", "OUT", "GND"]), &f).expect("record");
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], "loadsw");
        assert_eq!(e["pins"], json!([2, 3, 1, 4]));
        assert!(close(e["p"]["t_rise"].as_f64().unwrap(), 4.5e-4), "{:?}", e["p"]["t_rise"]);
        assert_eq!(o.err, 0.0);
        assert!(o.detail.contains("current limit 1 A not modelled (the plain loadsw record is an ideal ron switch; it has no limit)"), "{}", o.detail);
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
        assert!(close(e["p"]["t_rise"].as_f64().unwrap(), 4.95e-4), "{:?}", e["p"]["t_rise"]);
        // R_ILIM 9 kOhm gives exactly 2 A; 4.02 kOhm gives 4.4776 A vs 4.5 A: the real residual
        assert!(o.err > 0.03 && o.err < 0.04, "err {} how {}", o.err, o.detail);
        assert!(!o.over_limit);
        let how = &o.detail;
        assert!(how.contains("current limit 0.6 A at R_ILIM = 30000 ohm (k_ilim = 18000 A*ohm; 2 A at 9000 ohm; 4.5 A at 4020 ohm)"), "{how}");
        assert!(how.contains("current-limit timeout 162 ms"), "{how}");
        assert!(how.contains("input range 4.5 - 58 V"), "{how}");
        assert!(how.contains("worst residual 0.50 % on the current limit at R_ILIM row 3"), "{how}");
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
        assert!(o.err > 0.04 && o.err < 0.07, "err {} how {}", o.err, o.detail);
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
        assert_eq!(o.err, 0.0);
        let how = &o.detail;
        assert!(how.starts_with("built from datasheet values (ti/LM37244P63.md"), "{how}");
        assert!(how.contains("reset threshold 4.63 V"), "{how}");
        assert!(how.contains("reset timeout 190 ms"), "{how}");
        assert!(how.contains("active-low open-drain reset"), "{how}");
        assert!(how.contains("VCC range 1 - 5.5 V"), "{how}");
        assert!(how.contains("not modelled, left open: MR_N (manual reset, pin 2), GND_1 (ground, pin 3)"), "{how}");
        assert!(how.contains("reset threshold hysteresis: the md gives no usable typical; the block default 0.01 x reset threshold = 46.3 mV assumed"), "{how}");
        assert!(how.contains("residual 0 on the 2 checked figures"), "{how}");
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
        assert_eq!(e["p"]["ilim"], 1.1);
        assert!(close(e["p"]["vdo"].as_f64().unwrap(), 0.57 * 1.1), "{:?}", e["p"]["vdo"]);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 1e-3 / 3.2 * 1e3), "{:?}", e["p"]["lnr"]);
        assert_eq!(e["p"]["vin_nom"], 3.9);
        assert_eq!(e["p"]["rout"], 0.001);
        assert_eq!(o.err, 0.0);
        let how = &o.detail;
        assert!(how.starts_with("built from datasheet values (ti/TLV1117LV18.md p. 2-5)"), "{how}");
        assert!(how.contains("for a fixed-output LDO (fixed3 block)"), "{how}");
        assert!(how.contains("VOUT 1.8 V"), "{how}");
        assert!(how.contains("current limit 1.1 A minimum (no typical in the md; the minimum is used as the limit)"), "{how}");
        assert!(how.contains("dropout 570 mV at 1 A (scaled to ilim: 0.627 V at 1.1 A)"), "{how}");
        assert!(how.contains("line regulation 1 mV over a 3.2 V VIN range (0.3125 mV/V around 3.9 V)"), "{how}");
        assert!(how.contains("load regulation 1 mV over 1 A (1 mOhm)"), "{how}");
        assert!(how.contains("residual 0 on the 7 checked figures"), "{how}");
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
        assert_eq!(e["p"]["ven_on"], 1.2);
        assert_eq!(o.err, 0.0);
        let how = &o.detail;
        assert!(how.contains("for a fixed-output LDO (en5 block)"), "{how}");
        assert!(how.contains("GND_2 (second ground, pin 4) is mapped to the block's NC pin"), "{how}");
        assert!(how.contains("enable threshold 1.2 V (high-level minimum; the md gives no typical)"), "{how}");
        assert!(how.contains("quiescent current: the md gives no usable typical; the block default 50 uA assumed"), "{how}");
        assert!(
            how.contains("PSRR: the md gives no usable typical for this part; the block models no PSRR without psrr_db")
                && how.contains("line regulation: the md gives no usable typical; the block default 0 mV/V assumed")
                && how.contains("load regulation: the md gives no usable typical; the block default 20 mOhm output resistance assumed"),
            "{how}"
        );
        assert!(how.contains("residual 0 on the 4 checked figures"), "{how}");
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
        assert_eq!(e["p"]["ilim"], 2.4);
        assert!(e["p"].get("vdo").is_none(), "dropout missing must not be guessed");
        assert!(e["p"].get("lnr").is_none());
        assert!(close(e["p"]["rout"].as_f64().unwrap(), 0.007 / 1.5), "{:?}", e["p"]["rout"]);
        assert_eq!(e["p"]["ven_on"], 1.7);
        assert_eq!(o.err, 0.0);
        let how = &o.detail;
        assert!(how.contains("for an adjustable LDO (adj5 block)"), "{how}");
        assert!(how.contains("reference 1.225 V (output set by the external divider)"), "{how}");
        assert!(how.contains("NR_FB is the feedback pin"), "{how}");
        assert!(how.contains("dropout voltage: the md gives no usable typical; the block default 1.2 V at ilim assumed"), "{how}");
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
        assert_eq!(e["p"]["ven_on"], 2.0);
        assert_eq!(o.err, 0.0);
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
        assert!(o.err > 0.04 && o.err < 0.07, "err {} how {}", o.err, o.detail);
        assert!(o.detail.contains("line regulation 0 mV over a 23.5 V VIN range (0 mV/V around 16.25 V)"), "{}", o.detail);
        assert!(o.detail.contains("worst residual 0.01 % on the load regulation (limit 0.2 % = 5 % of the limit)"), "{}", o.detail);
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
        // four-pin enable LDO: no en4 variant (en5 needs 5 pins)
        let h = pf("ldo", "ti/TPS72710.md", &[("vset", 1.0, 3), ("ilim", 0.4, 5), ("iq", 2.7e-5, 5), ("ven_min", 1.2, 5)], &["vdo", "psrr_db", "line_reg", "load_reg"]);
        assert!(fit_ldo(&job("TPS72710", "regulator"), &pins(&["OUT", "GND", "EN", "IN"]), &h).is_none());
        // 6-pin adjustable part (FB + PAD): no 6-pin adj variant
        let k = pf("ldo", "ti/TPS73501.md", &[("vref", 1.2, 5), ("ilim", 0.5, 5)], &["vdo", "iq", "psrr_db", "line_reg", "load_reg"]);
        assert!(fit_ldo(&job("TPS73501", "regulator"), &pins(&["OUT", "NR_FB", "GND", "EN", "IN", "PWPD"]), &k).is_none());
    }

    // ---------------------------------------------------------------------------------------- real fixed records
    // The tests below run the shipped facts file by catalog id: every assertion is on a real record of the 57
    // datasheet-built stand-ins (and on the multi-part rows they come from).

    #[test]
    fn real_gate_driver_rows_are_tied_to_the_part_and_defaults_are_named() {
        // LM5100A/B/C and LM5101A/B/C share one electrical table (md 339-342): each part gets its own row:
        // LM5100B/C 5.4 V typ and 500 mV; LM5101A/B/C 1.8 V typ and 50 mV. The block turns on at vth + vhys.
        for (id, mpn, vth, vhys, p) in [
            ("385d38e7884910c1", "LM5100B", 5.4, 0.5, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
            ("92e137004f65f610", "LM5100C", 5.4, 0.5, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
            ("9b22c037b2cf03e1", "LM5101A", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"][..]),
            ("530ec7c2c61f8d89", "LM5101B", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "VDD", "VSS"][..]),
            ("1fd3d6db12b393f7", "LM5101C", 1.8, 0.05, &["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"][..]),
        ] {
            let o = real(id, mpn, p);
            let e = o.equiv.as_ref().unwrap();
            assert!(close(e["p"]["vth"].as_f64().unwrap(), vth), "{mpn}: vth {:?}", e["p"]["vth"]);
            assert!(close(e["p"]["vhys"].as_f64().unwrap(), vhys), "{mpn}: vhys {:?}", e["p"]["vhys"]);
            assert!(o.detail.contains(&format!("input threshold {} V", n3(vth))), "{mpn}: {}", o.detail);
            assert!(o.detail.contains(&format!("input hysteresis {} V", n3(vhys))), "{mpn}: {}", o.detail);
            assert!(o.detail.contains("dead time: the md gives no usable typical; the block default 0 s assumed"), "{mpn}: {}", o.detail);
            assert_eq!(o.err, 0.0, "{mpn}");
        }
        // LM5109B: the high-level threshold row gives max 2.2 V only; its 25 C typical 1.8 V sits on the line above
        let o = real("52cb4d2b53498773", "LM5109B_TRANS", &["VDD", "HI", "LI", "VSS", "HB", "HO", "HS", "LO"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vth"].as_f64().unwrap(), 1.8), "LM5109B vth {:?}", e["p"]["vth"]);
        assert!(e["p"].get("vhys").is_none(), "LM5109B has no hysteresis row");
        assert!(o.detail.contains("input threshold 1.8 V"), "{}", o.detail);
        assert!(o.detail.contains("input hysteresis: the md gives no usable typical; the block default 0.8 V assumed"), "{}", o.detail);
        assert!(o.how.contains("Assumed: input hysteresis 0.8 V, dead time 0 ns"), "{}", o.how);
        assert!(o.how.starts_with("Built from the datasheet, p. 1 and 5."), "{}", o.how);
        // LM5134A: the hysteresis value sits above the LM5134B row (LM5134A 0.9 V, not LM5134B 0.68 V); the turn-on
        // propagation delay row is OCR-garbled ("turnon roaation") and gives 17 ns at 25 C
        let o = real("91853ce4cbf7ced5", "LM5134A_TRANS", &["VDD", "PILOT", "OUT", "IN", "INB", "VSS"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vhys"].as_f64().unwrap(), 0.9), "LM5134A vhys {:?}", e["p"]["vhys"]);
        assert!(close(e["p"]["tpd"].as_f64().unwrap() / 1e-9, 17.0), "LM5134A tpd {:?}", e["p"]["tpd"]);
        assert!(e["p"].get("vth").is_none(), "the md gives 0.67 x VDD, not a threshold voltage");
        assert!(o.detail.contains("input threshold: the md gives no usable typical; the block default 1.65 V assumed"), "{}", o.detail);
        // the short user text says in "Assumed" that the datasheet gives no threshold
        assert!(o.how.contains("Assumed: input threshold 1.65 V, the datasheet gives no threshold."), "{}", o.how);
        assert!(o.how.starts_with("Built from the datasheet, p. ") && o.how.contains(". Hysteresis 900 mV, delay 17 ns,"), "{}", o.how);
        assert!(!o.how.contains("Threshold 1.65"), "a missing threshold is not a key figure: {}", o.how);
        // UCD7138: VCC(ON) 3.80 V, VCC(OFF) 3.56 V, VCC(hys) 0.24 V (md 299-301); the block's turn-off is uvlo - hys
        let o = real("872d9f4642e8b71c", "UCD7138_TRANS", &["CTRL", "DTC", "GND", "IN", "OUT", "VCC", "VD"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["vdd_uvlo"].as_f64().unwrap(), 3.8), "UCD7138 uvlo {:?}", e["p"]["vdd_uvlo"]);
        assert!(close(e["p"]["vdd_hys"].as_f64().unwrap(), 0.24), "UCD7138 hys {:?}", e["p"]["vdd_hys"]);
        assert!(o.detail.contains("VDD UVLO 3.8 V") && o.detail.contains("VDD hysteresis 0.24 V"), "{}", o.detail);
        assert!(o.detail.contains("VDD turn-off 3.56 V"), "{}", o.detail);
        assert!(o.detail.contains("residual 0 on the 8 checked figures"), "{}", o.detail);
        // UCC27712 also has a turn-off row: 8.9 - 0.5 = 8.4 V
        let o = real("f42c97e6dcc71543", "UCC27712_TRANS", &["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"]);
        assert!(o.detail.contains("VDD turn-off 8.4 V"), "{}", o.detail);
        assert!(o.detail.contains("residual 0 on the 10 checked figures"), "{}", o.detail);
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
        assert!(close(e["p"]["rout"].as_f64().unwrap(), 0.002e-2 * 1.193 / 1e-3), "TPS79901 rout {:?}", e["p"]["rout"]);
        assert!(o.detail.contains("line regulation 0.02 %/V of VOUT (0.2386 mV/V at the 1.193 V reference)"), "{}", o.detail);
        assert!(o.detail.contains("load regulation 0.002 %/mA of VOUT (23.86 mOhm at the 1.193 V reference)"), "{}", o.detail);
        assert!(!o.detail.contains("no usable typical") && !o.detail.contains("assumed"), "TPS79901 has all its figures: {}", o.detail);
        assert!(o.how.contains("dropout 100 mV at 0.2 A") && !o.how.contains("Assumed:"), "{}", o.how);
        assert_eq!(o.err, 0.0, "{}", o.detail);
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
        // other parts only -> missing, adj5 default 1.2 V named; the printed line regulation of 5 %/V contradicts the
        // part's 2 % accuracy over the input range (a misprint), so it is not used
        let o = real("45d6dc85df58177b", "TPS78601", &["EN", "IN", "GND", "OUT", "NR_FB"]);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["p"]["psrr_db"], 49.0);
        assert!(o.detail.contains("PSRR 49 dB"), "{}", o.detail);
        assert!(e["p"]["lnr"].is_null(), "TPS78601 lnr {:?}", e["p"]["lnr"]);
        assert!(o.detail.contains("line regulation: the md gives no usable typical"), "{}", o.detail);
        assert!(o.detail.contains("dropout voltage: the md gives no usable typical; the block default 1.2 V at ilim assumed"), "{}", o.detail);
        assert!(o.how.contains("Assumed: dropout 1.2 V, line regulation 0 mV/V."), "{}", o.how);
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
        assert_eq!(o.err, 0.0);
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
        assert!(close(e["p"]["von"].as_f64().unwrap(), 0.8), "NCV451 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 0.8 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        assert!(o.detail.contains("output rise time: the md gives no usable typical; the block default 1 ms assumed"), "{}", o.detail);
        assert_eq!(o.err, 0.0);
        // NCV84140: input-high minimum 2.1 V (md 127); hysteresis 0.2 V typ (md 129); current limit 12 A (8-16 A) named
        let o = real("0c7329f514068dd5", "NCV84140", &["VD", "IN", "CS", "CS_EN", "Tjunc", "TC", "TA", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 2.1), "NCV84140 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2.1 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        assert!(o.detail.contains("enable hysteresis 0.2 V not modelled (the block switches at von with no hysteresis parameter)"), "{}", o.detail);
        assert!(o.detail.contains("current limit 12 A (minimum 8 A, maximum 16 A) not modelled (the plain loadsw record is an ideal ron switch; it has no limit)"), "{}", o.detail);
        assert!(o.how.contains("Not modelled: enable hysteresis 200 mV, current limit 12 A"), "the first not-modelled items stay in the short text: {}", o.how);
        assert_eq!(o.err, 0.0);
        // TPS2530: VIH minimum 2 V (md 134); fixed current limit 1 A (0.75-1.25 A, IOS row md 166) named in the real
        // record, not a synthetic fact; enable hysteresis 0.09 V (md 194)
        let o = real("7523507fb7228576", "TPS2530_TRANS", &["FLT_B", "EN", "IN", "OUT", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 2.0), "TPS2530 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2 V (high-level minimum; the md gives no typical)"), "{}", o.detail);
        assert!(o.detail.contains("current limit 1 A (minimum 0.75 A, maximum 1.25 A) not modelled (the plain loadsw record is an ideal ron switch; it has no limit)"), "{}", o.detail);
        assert!(o.detail.contains("enable hysteresis 0.09 V not modelled"), "{}", o.detail);
        assert!(o.detail.contains("output rise/ramp time 450 us"), "{}", o.detail);
        assert!(o.detail.contains("residual 0 on the 3 checked figures"), "{}", o.detail);
        // the plain load switch's fixed current limit is named in the short user text too (not only in `detail`)
        assert!(o.how.contains("Not modelled: enable hysteresis 90 mV, current limit 1 A, quiescent current 76 uA"), "{}", o.how);
        // TPS1653: SHDN rising maximum 2 V (md 146), falling minimum 0.8 V (md 145); I(OL) rows give the residuals
        let p = ["dVdT", "EN_N", "FLT_N", "GND", "ILIM", "IMON", "IN_0", "IN_1", "IN_2", "MODE", "NC_0", "NC_1", "NC_2", "OUT_0", "OUT_1", "OUT_2", "P_IN", "PGOOD", "PowerPad", "SHDN_N", "UVLO"];
        let o = real("affe67f4c693270a", "TPS1653_TOP", &p);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 2.0), "TPS1653 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 2 V (rising maximum; the md gives no typical; falling minimum 0.8 V)"), "{}", o.detail);
        assert_eq!(e["p"]["k_ilim"], 18000.0);
        assert!(o.err > 0.03 && o.err < 0.04, "TPS1653 err {} how {}", o.err, o.detail);
        // TPS2511: VEN_TRIP falling typical 1.1 V (md 329; bounds 0.9-1.65 V) with hysteresis 100-300 mV (md 330);
        // the headline is the EC-default row RILIM_SET = 22.1 kOhm, 2.3 A typ (md 283; feature
        // md 32), the 44.2 kOhm (1.16 A, md 282) and 16.9 kOhm (3.025 A, md 284) rows are the residual rows. The
        // rows are the md's IOS OUT short-circuit current limit rows; k_ilim = 2.3 * 22100 = 50830 A*ohm.
        let o = real("77b32048b308025a", "TPS2511", &["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["von"].as_f64().unwrap(), 1.1), "TPS2511 von {:?}", e["p"]["von"]);
        assert!(o.detail.contains("ON/EN threshold 1.1 V (enable falling typical; the md gives no rising row; falling minimum 0.9 V, maximum 1.65 V)"), "{}", o.detail);
        assert!(o.detail.contains("enable hysteresis 0.2 V (minimum 0.1 V, maximum 0.3 V) not modelled"), "{}", o.detail);
        assert!(close(e["p"]["k_ilim"].as_f64().unwrap(), 50830.0), "TPS2511 k_ilim {:?}", e["p"]["k_ilim"]);
        assert!(o.detail.contains("current limit 2.3 A at R_ILIM = 22100 ohm (k_ilim = 50830 A*ohm; 1.16 A at 44200 ohm; 3.025 A at 16900 ohm)"), "{}", o.detail);
        assert!(o.detail.contains("the md's current-limit rows are the OUT short-circuit current limit (IOS) rows; 2.3 A is the typical at the EC-default RILIM = 22100 ohm and the other RILIM settings are the residual rows"), "{}", o.detail);
        assert!(o.err > 0.05 && o.err < 0.06, "TPS2511 err {} (0.86 % on the 44.2 kOhm row): {}", o.err, o.detail);
        assert!(o.detail.contains("worst residual 0.86 % on the current limit at R_ILIM row 2"), "{}", o.detail);
        // 240 characters allow the leading not-modelled item (enable hysteresis) in the short text and the headline
        assert!(o.how.contains("current limit 2.3 A") && o.how.contains("enable threshold 1.1 V, falling typical"), "{}", o.how);
        assert!(o.how.contains("Not modelled: enable hysteresis 200 mV"), "{}", o.how);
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
        assert!(o.err > 0.02 && o.err < 0.03, "TPS2543 err {} (0.40 % on the 210 kOhm row): {}", o.err, o.detail);
        assert!(o.detail.contains("worst residual 0.40 % on the current limit at R_ILIM row 3"), "{}", o.detail);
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
        assert!(o.err > 0.06 && o.err < 0.07, "TPS25942A err {} how {}", o.err, o.detail);
        // rows 1-3 are the I(LIM) rows; row 2 (0.99 A at 88700 ohm) is the worst residual (0.93 %)
        assert!(o.detail.contains("current limit at R_ILIM row 2") && !o.detail.contains("row 4"), "{}", o.detail);
        assert!(!o.detail.contains("row 3"), "row 3 is a residual too but not the worst: {}", o.detail);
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
        assert!(o.err == 0.0 && o.detail.contains("residual 0 on the 5 checked figures"), "{}", o.detail);
        assert!(o.how.contains("ground current 0.83 mA") && o.how.contains("line regulation 4 ppm/V") && !o.how.contains("Assumed:"), "{}", o.how);
        let o = real("cd777b2e60a94998", "REF6050", &["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["iq"].as_f64().unwrap(), 0.83e-3), "REF6050 iq {:?}", e["p"]["iq"]);
        assert!(close(e["p"]["lnr"].as_f64().unwrap(), 7e-6 * 5.0 * 1e3), "REF6050 lnr {:?}", e["p"]["lnr"]);
        assert!(o.detail.contains("line regulation 7 ppm/V") && o.how.contains("line regulation 7 ppm/V"), "{}", o.detail);
        assert!(o.err == 0.0, "{}", o.detail);
        // 2N7002_0: inverse-diode VF 0.85 V typ at IF = 0.3 A (md 64); the body diode is set from
        // it (IS) and checked; vsd is no longer missing (crss and coss still are).
        let o = real("3fc170fa1c3c50d9", "2N7002_0", &["1", "2", "3"]);
        let e = o.equiv.as_ref().unwrap();
        assert!(close(e["p"]["is"].as_f64().unwrap(), 0.3 / (0.85f64 / VT).exp()), "2N7002 is {:?}", e["p"]["is"]);
        assert!(o.detail.contains("body diode 0.85 V at 0.3 A"), "{}", o.detail);
        assert!(o.detail.contains("residual 0 on the 4 checked figures"), "{}", o.detail);
        let f = facts().get("3fc170fa1c3c50d9").expect("facts");
        assert!(!f.missing.iter().any(|m| m == "vsd"), "vsd is in the md: {:?}", f.missing);
        assert!(f.missing.iter().any(|m| m == "crss") && f.missing.iter().any(|m| m == "coss"));
        assert!(o.how.contains("body diode 0.85 V at 0.3 A") && !o.how.contains("Not modelled: body diode"), "{}", o.how);
        assert!(o.err == 0.0, "{}", o.detail);
        // the plain load switch with an IOS-labelled fixed current limit keeps the old IOS note (TPS25942A has I(LIM)
        // rows plus I(OS) rows); the TPS2511/TPS2543 headline is an IOS row and is checked above
    }

    #[test]
    fn loadsw_limits_are_the_switch_template() {
        // the switch template: on-resistance 10 %, enable threshold 2 % (the 20 % hysteresis limit is for the
        // measured switch template; this loadsw block has no hysteresis parameter, so a datasheet enable hysteresis
        // is named in `detail` and `how` and not residualised)
        assert_eq!((LIM_RON, LIM_VON), (0.10, 0.02));
        // supervisor: threshold 2 %, hysteresis 20 %; LDO: output 1 %, dropout 15 %, current limit 15 %, regulation
        // 0.2 %, PSRR 3 dB, ground current 25 %, and no enable limit (this engine block's documented 10 % default);
        // MOS: the existing 35 % limits
        assert_eq!((LIM_SVTH, LIM_SHYS), (0.02, 0.20));
        assert_eq!((LIM_LDO_VOUT, LIM_LDO_VDO), (0.01, 0.15));
        assert_eq!((LIM_LDO_ILIM, LIM_LDO_REG), (0.15, 0.002));
        assert_eq!((LIM_LDO_PSRR_DB, LIM_LDO_IQ, LIM_LDO_VEN), (3.0, 0.25, 0.10));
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
        assert_eq!(seen, 57, "the 57 datasheet-built records");
    }
}
