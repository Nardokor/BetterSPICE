//! Symbol -> BetterSPICE device matching.
//!
//! Priority: (a) simulation fields in the project (KiCad `Sim.*`, legacy `Spice_*`, EasyEDA spice attributes);
//! (b) library id / symbol name / part number patterns; (c) reference prefix + value; (d) pin-name heuristics.
//! Pins are mapped by NAME first, NUMBER second (package conventions), never by drawing position. Every mapping
//! carries a confidence and the rule that produced it. Anything not recognised becomes a generic `subckt` box
//! with all pins kept.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::diag::{codes, Diag};
use crate::ir::{clean_name, Ir, Sym};
use crate::netlist::Netlist;
use crate::values::{self, Kind};

/// One pin of a component (any unit).
#[derive(Clone, Debug)]
pub struct CPin {
    pub sym: usize,
    pub pin: usize,
    pub unit: i32,
    pub number: String,
    pub name: String,
    /// Normalised name: no overbar markup, upper case, no spaces, unicode minus -> '-'.
    pub norm: String,
    pub etype: String,
}

/// A component: every placed unit of one reference.
#[derive(Clone, Debug)]
pub struct Comp {
    pub reference: String,
    pub syms: Vec<usize>,
    pub pins: Vec<CPin>,
}

/// One BetterSPICE part produced from a component (a dual op-amp gives two).
#[derive(Clone, Debug)]
pub struct Dev {
    pub id: String,
    pub ty: String,
    pub variant: Option<String>,
    pub p: Map<String, Value>,
    /// For each of our pins (DEVICES.md order): the component pins it stands for (empty = left open).
    pub map: Vec<Vec<usize>>,
    /// Our pin names, same order as `map`.
    pub names: Vec<String>,
    /// Symbol unit the part is drawn at.
    pub anchor: usize,
    pub confidence: f32,
    pub rule: String,
    /// Import warnings about this part (W_IMPORT_VALUE ...), one sentence each.
    pub warnings: Vec<String>,
    /// Import warnings about this part that bring their own code and fix.
    pub diags: Vec<Diag>,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    /// Matched to devices.
    Devices(Vec<Dev>),
    /// Not recognised: a generic box (`subckt`), with the reason.
    Unmatched(Dev, String),
    /// Not recognised, multi-unit: one box per placed unit.
    UnmatchedUnits(Vec<Dev>, String),
    /// Nothing to simulate or draw as a part (excluded from simulation, DNP, power symbol...).
    Skip(String),
}

#[derive(Clone, Debug)]
pub struct Matched {
    pub comp: Comp,
    pub outcome: Outcome,
    /// Pins of the component no device uses (with reason) - for the report.
    pub unused: Vec<String>,
    pub notes: Vec<String>,
}

pub fn norm(s: &str) -> String {
    let c = clean_name(s);
    let mut o = String::new();
    for ch in c.chars() {
        match ch {
            ' ' | '\t' | '_' => {}
            '−' | '–' => o.push('-'),
            _ => o.extend(ch.to_uppercase()),
        }
    }
    o
}

/// Group placed symbols into components by reference (unannotated `R?` stays per symbol).
pub fn components(ir: &Ir) -> Vec<Comp> {
    let mut by: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for (i, s) in ir.syms.iter().enumerate() {
        if s.power.is_some() {
            continue;
        }
        let key = if s.reference.ends_with('?') || s.reference.is_empty() { format!("{}#{}", s.reference, i) } else { s.reference.clone() };
        if !by.contains_key(&key) {
            order.push(key.clone());
        }
        by.entry(key).or_default().push(i);
    }
    let mut out = Vec::new();
    for k in order {
        let mut syms = by.remove(&k).unwrap_or_default();
        syms.sort_by_key(|&i| ir.syms[i].unit);
        let mut pins = Vec::new();
        for &si in &syms {
            let s = &ir.syms[si];
            for (pi, p) in s.pins.iter().enumerate() {
                pins.push(CPin { sym: si, pin: pi, unit: s.unit, number: p.number.clone(), name: p.name.clone(), norm: norm(&p.name), etype: p.etype.clone() });
            }
        }
        let reference = ir.syms[syms[0]].reference.clone();
        out.push(Comp { reference, syms, pins });
    }
    out
}

/// Text features used by the rules.
#[allow(dead_code)]
struct Feat<'a> {
    s: &'a Sym,
    prefix: String,
    lib: String,
    name: String,
    value: String,
    desc: String,
    fp: String,
    /// lib id + value + description + keywords + MPN fields, lower case
    all: String,
    mpn: String,
    names: HashSet<String>,
    npins: usize,
}

fn field<'a>(s: &'a Sym, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        for (fk, fv) in &s.fields {
            if fk.eq_ignore_ascii_case(k) && !fv.trim().is_empty() && fv.trim() != "~" {
                return Some(fv.trim());
            }
        }
    }
    None
}

fn feat<'a>(ir: &'a Ir, c: &Comp) -> Feat<'a> {
    let s = &ir.syms[c.syms[0]];
    let prefix: String = c.reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
    let lib = s.lib_id.to_ascii_lowercase();
    let name = lib.rsplit(':').next().unwrap_or(&lib).to_string();
    let mpn = field(s, &["MPN", "Manufacturer Part", "Manufacturer_Part_Number", "MFR Part", "Part Number", "PartNumber", "MP", "Mfr. Part #", "Manufacturer Part Number"]).unwrap_or("").to_string();
    let value = s.value.trim().to_string();
    let all = format!("{} {} {} {} {} {}", lib, value.to_ascii_lowercase(), s.description.to_ascii_lowercase(), s.keywords.to_ascii_lowercase(), mpn.to_ascii_lowercase(), field(s, &["LCSC Part Name", "Supplier Part Name", "Category"]).unwrap_or("").to_ascii_lowercase());
    let names: HashSet<String> = c.pins.iter().map(|p| p.norm.clone()).collect();
    let mut nums: HashSet<&str> = HashSet::new();
    for p in &c.pins {
        nums.insert(&p.number);
    }
    Feat { s, prefix, lib, name, value, desc: s.description.to_ascii_lowercase(), fp: s.footprint.to_ascii_lowercase(), all, mpn, names, npins: nums.len() }
}

/// A pin role: our pin name, accepted (normalised) source pin names, conventional pin numbers, required.
#[derive(Clone, Copy)]
struct Role {
    ours: &'static str,
    names: &'static [&'static str],
    nums: &'static [&'static str],
    req: bool,
}
const fn r(ours: &'static str, names: &'static [&'static str], nums: &'static [&'static str]) -> Role {
    Role { ours, names, nums, req: true }
}
const fn o(ours: &'static str, names: &'static [&'static str], nums: &'static [&'static str]) -> Role {
    Role { ours, names, nums, req: false }
}

/// Pins that are never electrical function pins of a device (mounting pads, NC).
fn ignorable(p: &CPin) -> bool {
    let n = &p.norm;
    p.etype == "no_connect" || n == "NC" || n == "DNC" || n == "N.C." || n == "MP" || n == "MOUNTPIN" || n == "MOUNT" || n == "SHIELD" && false
}

/// Map pins to roles. Strategy: names, then numbers, then names with number fallback.
fn map_roles(pins: &[CPin], idx: &[usize], roles: &[Role]) -> Option<(Vec<Vec<usize>>, f32, &'static str)> {
    let try_map = |by_name: bool, by_num: bool| -> Option<Vec<Vec<usize>>> {
        let mut used: HashSet<usize> = HashSet::new();
        let mut out: Vec<Vec<usize>> = Vec::new();
        for ro in roles {
            let mut hit: Vec<usize> = Vec::new();
            if by_name {
                hit = idx.iter().copied().filter(|&i| !used.contains(&i) && ro.names.iter().any(|n| *n == pins[i].norm)).collect();
            }
            if hit.is_empty() && by_num {
                hit = idx.iter().copied().filter(|&i| !used.contains(&i) && ro.nums.iter().any(|n| *n == pins[i].number)).collect();
            }
            if hit.is_empty() && ro.req {
                return None;
            }
            for &h in &hit {
                used.insert(h);
            }
            out.push(hit);
        }
        Some(out)
    };
    if let Some(m) = try_map(true, false) {
        return Some((m, 0.95, "pin names"));
    }
    if let Some(m) = try_map(false, true) {
        // numbers only: refuse when the pins carry meaningful names that contradict the role names
        let contradict = roles.iter().zip(m.iter()).any(|(ro, hits)| {
            hits.iter().any(|&h| {
                let n = &pins[h].norm;
                !n.is_empty() && n != "~" && n.chars().any(|c| c.is_ascii_alphabetic()) && !ro.names.contains(&n.as_str()) && roles.iter().any(|o2| o2.names.contains(&n.as_str()))
            })
        });
        if !contradict {
            return Some((m, 0.8, "pin numbers (package convention)"));
        }
    }
    if let Some(m) = try_map(true, true) {
        return Some((m, 0.7, "pin names + numbers"));
    }
    // a two-pin part of a library that numbers its pins from 0 (Altium symbols drawn that way): 0 is a, 1 is b. Only
    // for the plain two-terminal roles, where the direction carries no meaning
    if roles.len() == 2 && roles[0].nums == ["1"] && roles[1].nums == ["2"] && idx.len() == 2 {
        let p0 = idx.iter().copied().find(|&i| pins[i].number == "0");
        let p1 = idx.iter().copied().find(|&i| pins[i].number == "1");
        if let (Some(a), Some(b)) = (p0, p1) {
            return Some((vec![vec![a], vec![b]], 0.75, "pin numbers 0 and 1"));
        }
    }
    None
}

const P_A: &[&str] = &["A", "ANODE", "+", "AN", "A1"];
const P_K: &[&str] = &["K", "C", "CATHODE", "KA", "-", "CA", "K1"];
const D_ROLES: &[Role] = &[r("anode", P_A, &["2"]), r("cathode", P_K, &["1"])];
const TWO: &[Role] = &[r("a", &["1", "A", "+", "P", "~"], &["1"]), r("b", &["2", "B", "-", "N"], &["2"])];
const BJT: &[Role] = &[r("c", &["C", "COLLECTOR", "COL"], &["3"]), r("b", &["B", "BASE"], &["1"]), r("e", &["E", "EMITTER", "EMIT"], &["2"])];
const FET: &[Role] = &[r("d", &["D", "DRAIN"], &["3"]), r("g", &["G", "GATE"], &["1"]), r("s", &["S", "SOURCE"], &["2"])];
const IGBT: &[Role] = &[r("c", &["C", "COLLECTOR"], &["3"]), r("g", &["G", "GATE"], &["1"]), r("e", &["E", "EMITTER"], &["2"])];
const V_POS: &[&str] = &["V+", "VCC", "VDD", "VS+", "+VS", "VS", "VCC+", "+V", "AVDD", "VP", "V+A", "VCCA", "+VCC", "VPOS", "VDDA"];
const V_NEG: &[&str] = &["V-", "VEE", "VSS", "GND", "VS-", "-VS", "VCC-", "-V", "AGND", "VN", "VNEG", "-VCC", "GNDA"];
const IN_P: &[&str] = &["+", "IN+", "+IN", "INP", "IN_P", "NONINV", "NI", "VIN+", "+VIN", "INPUT+"];
const IN_N: &[&str] = &["-", "IN-", "-IN", "INN", "IN_N", "INV", "I", "VIN-", "-VIN", "INPUT-"];
const OUTS: &[&str] = &["OUT", "~", "VOUT", "O", "OUTPUT", "VO", "Q"];

fn dev(id: &str, ty: &str, variant: Option<&str>, names: &[&str], map: Vec<Vec<usize>>, anchor: usize, conf: f32, rule: String) -> Dev {
    Dev { id: id.to_string(), ty: ty.to_string(), variant: variant.map(|s| s.to_string()), p: Map::new(), map, names: names.iter().map(|s| s.to_string()).collect(), anchor, confidence: conf, rule, warnings: vec![], diags: vec![] }
}

fn roles_dev(c: &Comp, idx: &[usize], roles: &[Role], ty: &str, variant: Option<&str>, rule: &str) -> Option<Dev> {
    let (m, conf, how) = map_roles(&c.pins, idx, roles)?;
    let names: Vec<&str> = roles.iter().map(|r| r.ours).collect();
    let anchor = c.pins.get(*idx.first()?).map(|p| p.sym).unwrap_or(c.syms[0]);
    Some(dev(&c.reference, ty, variant, &names, m, anchor, conf, format!("{rule}, pins by {how}")))
}

/// Names first; then the package table for this type (footprint rows); then conventional numbers.
fn roles_dev_f(f: &Feat, c: &Comp, idx: &[usize], roles: &[Role], ty: &str, variant: Option<&str>, rule: &str) -> Option<Dev> {
    let names_ok = {
        let mut used = HashSet::new();
        roles.iter().all(|ro| {
            let hit: Vec<usize> = idx.iter().copied().filter(|&i| !used.contains(&i) && ro.names.iter().any(|n| *n == c.pins[i].norm)).collect();
            for &h in &hit {
                used.insert(h);
            }
            !hit.is_empty() || !ro.req
        })
    };
    if !names_ok {
        if let Some((mut devs, _)) = pkg_lookup(f, c, Some(ty)) {
            if devs.len() == 1 && devs[0].map.len() == roles.len() {
                let mut d = devs.remove(0);
                d.ty = ty.to_string();
                if variant.is_some() {
                    d.variant = variant.map(|s| s.to_string());
                }
                d.rule = format!("{rule}, {}", d.rule);
                return Some(d);
            }
        }
    }
    roles_dev(c, idx, roles, ty, variant, rule)
}

fn all_idx(c: &Comp) -> Vec<usize> {
    // de-duplicate pins repeated in several units (KiCad unit-0 pins): keep the first per number
    let mut seen = HashSet::new();
    (0..c.pins.len()).filter(|&i| seen.insert(c.pins[i].number.clone())).collect()
}

fn active_idx(c: &Comp) -> Vec<usize> {
    all_idx(c).into_iter().filter(|&i| !ignorable(&c.pins[i])).collect()
}

fn unit_letter(u: i32) -> String {
    if u <= 0 {
        return String::new();
    }
    let mut n = u;
    let mut s = String::new();
    while n > 0 {
        let r = ((n - 1) % 26) as u8;
        s.insert(0, (b'A' + r) as char);
        n = (n - 1) / 26;
    }
    s
}

/// R25 (Ω) and B (K) of an NTC from its value and text: the vendor code "103F3950" (10 × 10³ Ω, 1 %, B 3950, as in
/// MF52B 103F3950-100 or CMFB103F3950FANT), else a value such as "10k", and B from "B3950", "B=3950", "B25/50 3950K".
pub(crate) fn ntc_values(value: &str, all: &str) -> (Option<f64>, Option<f64>) {
    use std::sync::OnceLock;
    static CODE: OnceLock<regex::Regex> = OnceLock::new();
    static B: OnceLock<regex::Regex> = OnceLock::new();
    let code = CODE.get_or_init(|| regex::Regex::new(r"(?i)(?:^|[^0-9])([0-9]{2})([0-9])[BCDFGJK]([2-6][0-9]{3})(?:[^0-9]|$)").unwrap());
    let bre = B.get_or_init(|| regex::Regex::new(r"(?i)\bb(?:\s*25\s*/\s*(?:50|85|100))?\s*[=:]?\s*([2-6][0-9]{3})\s*k?\b").unwrap());
    let ok_b = |b: f64| (2000.0..=6000.0).contains(&b);
    for t in [value, all] {
        if let Some(m) = code.captures(t) {
            let r = m[1].parse::<f64>().unwrap() * 10f64.powi(m[2].parse::<i32>().unwrap());
            let b = m[3].parse::<f64>().unwrap();
            if r > 0.0 && ok_b(b) {
                return (Some(r), Some(b));
            }
        }
    }
    let r25 = values::parse(value, Kind::Res).filter(|r| *r > 0.0 && *r < 1e8);
    let beta = [value, all].iter().find_map(|t| bre.captures(t).and_then(|m| m[1].parse::<f64>().ok()).filter(|b| ok_b(*b)));
    (r25, beta)
}

fn has_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay.contains(n))
}

/// Start of the name or MPN (lower case) matches one of the families.
fn family(f: &Feat, fams: &[&str]) -> bool {
    let cands = [f.name.as_str(), &f.value.to_ascii_lowercase(), &f.mpn.to_ascii_lowercase()];
    cands.iter().any(|c| {
        let c = c.trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric());
        fams.iter().any(|fm| c.starts_with(fm))
    })
}

fn num_param(p: &mut Map<String, Value>, k: &str, v: Option<f64>) {
    if let Some(v) = v {
        if v.is_finite() {
            p.insert(k.into(), json!(v));
        }
    }
}

// ------------------------------------------------------------------------------------------------ SPICE fields

/// "r=10k ac=1 dc=5" -> map (values kept as text).
fn kv(s: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let t = s.replace(" =", "=").replace("= ", "=");
    for tok in t.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=') {
            m.insert(k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_string());
        }
    }
    m
}

fn spice_num(s: &str) -> Option<f64> {
    values::parse(s, Kind::Other).map(|v| {
        let low = s.trim().to_ascii_lowercase();
        // SPICE: 'm' is milli, "meg" mega (values::parse already treats 'M' as mega for Other)
        if low.ends_with('m') && !low.ends_with("meg") && s.trim().ends_with('M') {
            v * 1e-9
        } else {
            v
        }
    })
}

/// Pin map from KiCad `Sim.Pins` ("1=+ 2=-", "1=D 2=G 3=S", or "1=1 2=2" for subckt node order).
fn sim_pins(s: &str) -> Vec<(String, String)> {
    s.split_whitespace().filter_map(|t| t.split_once('=').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}

/// Parse a SPICE source spec: "dc 5", "sin(0 1 1k)", "pulse(0 5 0 1n 1n 5u 10u)", "pwl(0 0 1m 5)".
fn source_from_spice(spec: &str, current: bool) -> Option<(String, Map<String, Value>)> {
    let low = spec.trim().to_ascii_lowercase();
    let mut p = Map::new();
    let args = |s: &str| -> Vec<f64> {
        let inner = s.split_once('(').map(|x| x.1).unwrap_or(s);
        let inner = inner.trim_end_matches(')');
        inner.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()).filter_map(spice_num).collect()
    };
    if let Some(i) = low.find("sin") {
        let a = args(&low[i + 3..]);
        num_param(&mut p, "offset", a.first().copied());
        num_param(&mut p, "amp", a.get(1).copied());
        num_param(&mut p, "freq", a.get(2).copied());
        return Some((if current { "isin" } else { "vsin" }.into(), p));
    }
    if let Some(i) = low.find("pulse") {
        let a = args(&low[i + 5..]);
        for (k, v) in ["v1", "v2", "delay", "rise", "fall", "width", "period"].iter().zip(a.iter()) {
            p.insert((*k).into(), json!(v));
        }
        return if current { None } else { Some(("vpulse".into(), p)) };
    }
    if let Some(i) = low.find("pwl") {
        let a = args(&low[i + 3..]);
        let pts: Vec<Value> = a.chunks(2).filter(|c| c.len() == 2).map(|c| json!([c[0], c[1]])).collect();
        p.insert("points".into(), Value::Array(pts));
        return if current { None } else { Some(("vpwl".into(), p)) };
    }
    let num = low.trim_start_matches("dc").trim();
    let v = num.split_whitespace().next().and_then(spice_num)?;
    p.insert(if current { "i" } else { "v" }.into(), json!(v));
    Some((if current { "idc" } else { "vdc" }.into(), p))
}

/// KiCad 7+ `Sim.Type` / `Sim.Params` for V / I sources.
fn source_from_sim(ty: &str, params: &str, current: bool) -> Option<(String, Map<String, Value>)> {
    let kvs = kv(params);
    let g = |k: &[&str]| k.iter().find_map(|k| kvs.get(*k)).and_then(|v| spice_num(v));
    let mut p = Map::new();
    match ty.to_ascii_uppercase().as_str() {
        "" | "DC" => {
            let v = g(&["dc", "v", "i"]).or_else(|| params.split_whitespace().next().and_then(spice_num))?;
            p.insert(if current { "i" } else { "v" }.into(), json!(v));
            Some((if current { "idc" } else { "vdc" }.into(), p))
        }
        "SIN" => {
            num_param(&mut p, "offset", g(&["dc", "vo", "offset"]));
            num_param(&mut p, "amp", g(&["ampl", "va", "amplitude"]));
            num_param(&mut p, "freq", g(&["f", "freq"]));
            num_param(&mut p, "phase", g(&["phase"]));
            Some((if current { "isin" } else { "vsin" }.into(), p))
        }
        "PULSE" if !current => {
            for (ours, theirs) in [("v1", "y1"), ("v2", "y2"), ("delay", "td"), ("rise", "tr"), ("fall", "tf"), ("width", "tw"), ("period", "per")] {
                num_param(&mut p, ours, g(&[theirs]));
            }
            Some(("vpulse".into(), p))
        }
        "PWL" if !current => {
            let raw = kvs.get("pwl").cloned().unwrap_or_else(|| params.to_string());
            let nums: Vec<f64> = raw.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')').filter_map(spice_num).collect();
            p.insert("points".into(), Value::Array(nums.chunks(2).filter(|c| c.len() == 2).map(|c| json!([c[0], c[1]])).collect()));
            Some(("vpwl".into(), p))
        }
        _ => None,
    }
}

/// "-5.2", "12V", "10k": a value, not a model name ("2N3904" is a name).
fn looks_numeric(n: &str) -> bool {
    let t = n.trim().trim_start_matches(['-', '+']);
    let num: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let rest = &t[num.len()..];
    !num.is_empty() && rest.len() <= 3 && rest.chars().all(|c| c.is_ascii_alphabetic())
}

/// Model reference from the project (KiCad Sim.Library/Sim.Name, legacy Spice_Lib_File/Spice_Model).
fn model_ref(s: &Sym) -> Option<(String, Option<String>)> {
    let lib = field(s, &["Sim.Library", "Spice_Lib_File", "SpiceLibFile", "Spice Library", "SPICE Library", "SpiceLib"]).map(|x| x.to_string());
    let name = field(s, &["Sim.Name", "Spice_Model", "Spice Model", "SPICEMODEL", "SPICE Model"]).map(|x| x.to_string());
    // an LTspice name is always a model name ("6.3V" is one); elsewhere a number-like name is a value
    let lt = s.fields.contains_key("LTspice.Symbol");
    match (name, lib) {
        (Some(n), l) if !n.contains('(') && !n.contains(' ') && (lt || !looks_numeric(&n)) => Some((n, l)),
        (None, Some(l)) => Some((String::new(), Some(l))),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------ rules

/// "0", "0R", "0Ω", "0 ohm", "0R_0402": a 0 Ω link.
fn is_zero_ohm(v: &str) -> bool {
    let t = v.trim().to_lowercase();
    let head: String = t.chars().take_while(|c| !matches!(c, ',' | '_' | ' ' | '/')).collect();
    matches!(head.as_str(), "0" | "0r" | "0ω" | "0ohm" | "0.0" | "0r0" | "0e")
}

/// Why a Value field cannot be the part's value (B-16): a bare integer of 9 or more digits is a part
/// number (Wurth "865080545012"), and C > 1 F (unless a supercap), R > 1 TOhm, L > 1 kH are not
/// physical. None = plausible.
pub fn implausible_value(text: &str, kind: Kind, v: Option<f64>, supercap: bool) -> Option<String> {
    let t = text.trim();
    if t.len() >= 9 && t.chars().all(|c| c.is_ascii_digit()) {
        return Some(format!("a bare {}-digit number, which reads as a part number", t.len()));
    }
    let v = v?;
    match kind {
        Kind::Cap if v > 1.0 && !supercap => Some(format!("{v:e} F is not a plausible capacitance (over 1 F and the part is not a supercap)")),
        Kind::Res if v > 1e12 => Some(format!("{v:e} Ohm is not a plausible resistance (over 1 TOhm)")),
        Kind::Ind if v > 1e3 => Some(format!("{v:e} H is not a plausible inductance (over 1 kH)")),
        _ => None,
    }
}

/// `value_param` with the B-16 plausibility rule: an implausible value keeps the default, the text is
/// stored as `mpn` and the part gets an import warning naming the ref and the text.
fn checked_value(f: &Feat, kind: Kind, d: &mut Dev) -> Option<f64> {
    let v = value_param(f, kind);
    let supercap = has_any(&f.all, &["supercap", "super cap", "ultracap", "edlc", "超级电容", "gold cap", "goldcap"]);
    match implausible_value(&f.value, kind, v, supercap) {
        None => v,
        Some(why) => {
            if !d.p.contains_key("mpn") {
                d.p.insert("mpn".into(), Value::String(f.value.trim().to_string()));
            }
            d.warnings.push(format!(
                "{}: Value \"{}\" is {why}. Kept the default value and stored the text as mpn",
                d.id,
                f.value.trim()
            ));
            d.rule.push_str(", value field read as a part number");
            None
        }
    }
}

fn value_param(f: &Feat, kind: Kind) -> Option<f64> {
    let s = f.s;
    // explicit value first, then MPN-coded value, then the symbol name (many libraries put the value there)
    let from_val = values::parse(&f.value, kind).filter(|v| *v > 0.0);
    let looks_numeric = f.value.chars().next().map(|c| c.is_ascii_digit() || c == '.').unwrap_or(false);
    if looks_numeric {
        if let Some(v) = from_val {
            return Some(v);
        }
    }
    for cand in [f.value.as_str(), f.mpn.as_str(), s.lib_id.rsplit(':').next().unwrap_or("")] {
        if let Some(v) = values::from_mpn(cand, kind) {
            return Some(v);
        }
    }
    let libname = s.lib_id.rsplit(':').next().unwrap_or("");
    if libname.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        if let Some(v) = values::parse(libname, kind) {
            return Some(v);
        }
    }
    from_val
}

fn is_polarized_cap(f: &Feat) -> bool {
    if has_any(&f.all, &["unpolarized", "non-polarized", "nonpolarized", "non polarized", "unpolarised", "bipolar"]) {
        return f.names.contains("+");
    }
    has_any(&f.all, &["polarized", "polarised", "electrolytic", "tantal", "电解", "c_pol", "cp_", "supercap", "超级电容", "elko"]) || f.names.contains("+")
}

fn diode_variant(f: &Feat) -> (&'static str, bool) {
    // (variant, bidirectional)
    let a = &f.all;
    if has_any(a, &["zener", "bzx", "bzt", "bzv", "mmsz", "d_zener", "稳压"]) {
        return ("zener", false);
    }
    if has_any(a, &["tvs", "smbj", "smaj", "smcj", "p6ke", "p6smb", "sm712", "esd", "瞬态"]) {
        let bi = f.value.to_ascii_uppercase().ends_with("CA") || f.name.ends_with("ca") || has_any(a, &["bidirectional", "bi-directional", "d_tvs"]) && !has_any(a, &["unidirectional"]);
        return ("tvs", bi);
    }
    if has_any(a, &["schottky", "1n58", "ss1", "ss2", "ss3", "ss5", "bat54", "bat60", "rb5", "b5819", "mbr", "sk3", "sk2", "肖特基", "1n5819", "dsk"]) {
        return ("schottky", false);
    }
    if has_any(a, &["varactor", "varicap"]) {
        return ("varactor", false);
    }
    if has_any(a, &["1n4148", "1n914", "ll4148", "bav", "signal"]) {
        return ("signal", false);
    }
    ("rectifier", false)
}

fn led_color(f: &Feat) -> Option<&'static str> {
    let a = &f.all;
    for (k, c) in [("red", "red"), ("红", "red"), ("green", "green"), ("绿", "green"), ("blue", "blue"), ("蓝", "blue"), ("yellow", "yellow"), ("黄", "yellow"), ("orange", "orange"), ("white", "white"), ("白", "white"), ("infrared", "ir"), ("_ir", "ir"), ("uv", "uv")] {
        if a.contains(k) {
            return Some(c);
        }
    }
    None
}

fn pchannel(f: &Feat) -> bool {
    let a = &f.all;
    if has_any(a, &["p-channel", "p-mos", "pmos", "p channel", "p-ch", "pchannel", "q_pmos", "p沟道"]) {
        return true;
    }
    if has_any(a, &["n-channel", "n-mos", "nmos", "n channel", "n-ch", "q_nmos", "n沟道"]) {
        return false;
    }
    // common P parts
    family(f, &["ao3401", "ao3407", "ao4407", "si2301", "si2305", "bss84", "irlml6401", "irlml6402", "irf9", "dmp", "fdn340", "tsm2301", "ncep", "si4435", "aon7403", "hx2301", "wst2339", "lp2301", "fqp27p", "ntr1p"])
        && !family(f, &["ncep0160"]) // NCEP0160AG is N-channel
}

fn pnp(f: &Feat) -> bool {
    if has_any(&f.all, &["pnp", "q_pnp"]) {
        return true;
    }
    if has_any(&f.all, &["npn", "q_npn"]) {
        return false;
    }
    family(f, &["bc807", "bc856", "bc857", "bc858", "bc327", "bc557", "bc558", "2n3906", "mmbt3906", "s8550", "ss8550", "2n2907", "mmbt2907", "a1015", "2sa", "tip42", "tip32", "bd140", "mjd45", "pbss5", "dta"])
}

fn darlington(f: &Feat) -> bool {
    has_any(&f.all, &["darlington"]) || family(f, &["tip12", "tip14", "bcv27", "bcv46", "mmbta1"])
}

/// Op-amp / comparator channels from a single-unit symbol: group by channel tag left after removing the role.
fn opamp_channels(c: &Comp, idx: &[usize]) -> Option<Vec<(String, usize, usize, usize)>> {
    // returns (tag, in+ pin, in- pin, out pin) per channel
    // role + channel tag: "1IN+", "IN1+", "+INA", "INA-", "OUTB", "1OUT", "A_OUT"
    let role_of = |n: &str| -> Option<(u8, String)> {
        let n = n.replace('_', "");
        if let Some(pos) = n.find("OUT") {
            let tag = format!("{}{}", &n[..pos], &n[pos + 3..]);
            return if tag.len() <= 2 && !tag.contains(['+', '-']) { Some((2, tag)) } else { None };
        }
        let pos = n.find("IN")?;
        let rest = format!("{}{}", &n[..pos], &n[pos + 2..]);
        let sign = if rest.contains('+') {
            0
        } else if rest.contains('-') {
            1
        } else {
            return None;
        };
        let tag: String = rest.chars().filter(|c| *c != '+' && *c != '-').collect();
        if tag.len() <= 2 {
            Some((sign, tag))
        } else {
            None
        }
    };
    let mut ch: BTreeMap<String, [Option<usize>; 3]> = BTreeMap::new();
    for &i in idx {
        if let Some((rl, tag)) = role_of(&c.pins[i].norm) {
            if tag.is_empty() {
                continue;
            }
            let e = ch.entry(tag).or_insert([None; 3]);
            if e[rl as usize].is_some() {
                return None;
            }
            e[rl as usize] = Some(i);
        }
    }
    let mut out = Vec::new();
    for (tag, v) in ch {
        if let [Some(a), Some(b), Some(cc)] = v {
            out.push((tag, a, b, cc));
        }
    }
    if out.len() >= 2 {
        Some(out)
    } else {
        None
    }
}

fn pins_named(c: &Comp, idx: &[usize], names: &[&str]) -> Vec<usize> {
    idx.iter().copied().filter(|&i| names.contains(&c.pins[i].norm.as_str())).collect()
}

/// Op-amp / comparator devices, per KiCad unit or per channel tag of a single-unit symbol.
fn opamps(f: &Feat, c: &Comp, comparator: bool) -> Option<Vec<Dev>> {
    let idx = active_idx(c);
    let vp = pins_named(c, &idx, V_POS);
    let vn = pins_named(c, &idx, V_NEG);
    let ty = if comparator { "comparator" } else { "opamp" };
    let mut devs = Vec::new();
    let mk = |id: String, ip: usize, inn: usize, out: usize, anchor: usize, rule: String| -> Dev {
        let rails = !vp.is_empty() && !vn.is_empty();
        let (variant, names, map): (Option<&str>, Vec<&str>, Vec<Vec<usize>>) = if comparator || rails {
            (if comparator { None } else { Some("5pin") }, vec!["in+", "in−", "out", "v+", "v−"], vec![vec![ip], vec![inn], vec![out], vp.clone(), vn.clone()])
        } else {
            (Some("3pin"), vec!["in+", "in−", "out"], vec![vec![ip], vec![inn], vec![out]])
        };
        let mut d = dev(&id, ty, variant, &names, map, anchor, if rails || comparator { 0.9 } else { 0.75 }, rule);
        if comparator && family(f, &["lm393", "lm339", "lm2903", "lm2901", "lmv393", "tlv3201", "lm311"]) {
            d.p.insert("opendrain".into(), json!(1));
        }
        d
    };
    // multi-unit KiCad symbol: one device per unit that has +, -, out
    let units: Vec<i32> = {
        let mut u: Vec<i32> = c.pins.iter().map(|p| p.unit).collect();
        u.sort();
        u.dedup();
        u
    };
    if c.syms.len() > 1 || units.len() > 1 {
        let multi = c.syms.len() > 1;
        for &si in &c.syms {
            let ui: Vec<usize> = (0..c.pins.len()).filter(|&i| c.pins[i].sym == si).collect();
            let ip = pins_named(c, &ui, IN_P);
            let inn = pins_named(c, &ui, IN_N);
            let out = pins_named(c, &ui, &["OUT", "~", "VOUT", "O", "OUTPUT"]);
            if ip.len() == 1 && inn.len() == 1 && out.len() == 1 {
                let u = c.pins[ui[0]].unit;
                let id = if multi { format!("{}{}", c.reference, unit_letter(u)) } else { c.reference.clone() };
                devs.push(mk(id, ip[0], inn[0], out[0], si, format!("{ty} unit {}, pins by name", unit_letter(u))));
            }
        }
        if !devs.is_empty() {
            return Some(devs);
        }
    }
    if let Some(chs) = opamp_channels(c, &idx) {
        for (tag, a, b, cc) in chs {
            devs.push(mk(format!("{}{}", c.reference, tag), a, b, cc, c.pins[a].sym, format!("{ty} channel {tag}, pins by name")));
        }
        return Some(devs);
    }
    let ip = pins_named(c, &idx, IN_P);
    let inn = pins_named(c, &idx, IN_N);
    let out = pins_named(c, &idx, OUTS);
    if ip.len() == 1 && inn.len() == 1 && out.len() == 1 {
        let mut d = mk(c.reference.clone(), ip[0], inn[0], out[0], c.pins[ip[0]].sym, format!("{ty}, pins by name"));
        // shutdown / enable pin -> sd variant
        let en = pins_named(c, &idx, &["EN", "SHDN", "SD", "~SHDN", "ENABLE", "SHUTDOWN"]);
        if !comparator && en.len() == 1 && d.names.len() == 5 {
            d.variant = Some("sd".into());
            d.names.push("en".into());
            d.map.push(en);
        }
        return Some(vec![d]);
    }
    None
}

/// Logic gates per unit (74xx / 4000 / 74xGxx).
fn gates(f: &Feat, c: &Comp) -> Option<Vec<Dev>> {
    let fam = logic_function(f)?;
    let idx = active_idx(c);
    let vcc = pins_named(c, &idx, &["VCC", "VDD", "V+", "VCCA"]);
    let gnd = pins_named(c, &idx, &["GND", "VSS", "V-"]);
    let mut devs = Vec::new();
    let unit_syms: Vec<usize> = c.syms.clone();
    let groups: Vec<(String, Vec<usize>, usize)> = if unit_syms.len() > 1 {
        unit_syms.iter().map(|&si| (unit_letter(c.pins.iter().find(|p| p.sym == si).map(|p| p.unit).unwrap_or(1)), (0..c.pins.len()).filter(|&i| c.pins[i].sym == si).collect(), si)).collect()
    } else {
        // single-unit package symbol: group by leading digit "1A 1B 1Y"
        let mut g: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &i in &idx {
            let n = &c.pins[i].norm;
            let d: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !d.is_empty() && n.len() > d.len() {
                g.entry(d).or_default().push(i);
            }
        }
        if g.is_empty() {
            vec![(String::new(), idx.clone(), c.syms[0])]
        } else {
            g.into_iter().map(|(k, v)| (k, v.clone(), c.pins[v[0]].sym)).collect()
        }
    };
    let n_groups = groups.len();
    for (tag, gi, si) in groups {
        let strip = |i: usize| -> String { c.pins[i].norm.trim_start_matches(|ch: char| ch.is_ascii_digit()).to_string() };
        let mut ins: Vec<usize> = gi.iter().copied().filter(|&i| matches!(strip(i).as_str(), "A" | "B" | "C" | "D" | "IN" | "I" | "IN1" | "IN2" | "IN3" | "IN4" | "INA" | "INB" | "INC" | "IND")).collect();
        let oe: Vec<usize> = gi.iter().copied().filter(|&i| matches!(strip(i).as_str(), "OE" | "~OE" | "OE#" | "#OE" | "NOE" | "/OE" | "G" | "~G")).collect();
        let mut outs: Vec<usize> = gi.iter().copied().filter(|&i| matches!(strip(i).as_str(), "Y" | "Q" | "OUT" | "O" | "~{Y}" | "OUTY" | "YOUT")).collect();
        if ins.is_empty() || outs.is_empty() {
            // unnamed pins (KiCad 74xGxx): electrical type decides, inputs in pin-number order
            let unnamed = |i: usize| c.pins[i].norm.is_empty() || c.pins[i].norm == "~";
            ins = gi.iter().copied().filter(|&i| unnamed(i) && c.pins[i].etype == "input").collect();
            ins.sort_by_key(|&i| c.pins[i].number.parse::<u32>().unwrap_or(0));
            outs = gi.iter().copied().filter(|&i| unnamed(i) && (c.pins[i].etype == "output" || c.pins[i].etype == "tri_state")).collect();
        }
        if outs.len() != 1 || ins.is_empty() {
            continue;
        }
        let (base, single) = match fam {
            "inv" | "buf" => (fam.to_string(), true),
            other => (format!("{other}{}", ins.len().max(2)), false),
        };
        if single && ins.len() != 1 {
            continue;
        }
        let variant = if single && oe.len() == 1 { format!("tri_{base}_p") } else { format!("{base}_p") };
        let tri = variant.starts_with("tri_");
        let mut names: Vec<String> = if single { vec!["in".into()] } else { (1..=ins.len()).map(|k| format!("in{k}")).collect() };
        if tri {
            names.push("oe".into());
        }
        names.push("out".into());
        names.push("VCC".into());
        names.push("GND".into());
        let mut map: Vec<Vec<usize>> = ins.iter().map(|&i| vec![i]).collect();
        if tri {
            map.push(oe.clone());
        }
        map.push(outs.clone());
        map.push(vcc.clone());
        map.push(gnd.clone());
        let id = if n_groups > 1 && !tag.is_empty() { format!("{}{}", c.reference, tag) } else { c.reference.clone() };
        let mut d = Dev { id, ty: "gate".into(), variant: Some(variant.clone()), p: Map::new(), map, names, anchor: si, confidence: 0.85, rule: format!("logic {fam} gate (part number), pins by name"), warnings: vec![], diags: vec![] };
        if let Some(fm) = logic_family(f) {
            d.p.insert("family".into(), json!(fm));
        }
        if crate::symbols::known_variant("gate", &variant) {
            devs.push(d);
        }
    }
    if devs.is_empty() {
        None
    } else {
        Some(devs)
    }
}

fn logic_function(f: &Feat) -> Option<&'static str> {
    let cands = [f.name.to_ascii_lowercase(), f.value.to_ascii_lowercase(), f.mpn.to_ascii_lowercase()];
    for c in cands.iter() {
        // strip vendor prefix: sn74hc00, 74lvc1g08, cd4011b, mc74hc04, 74ahct1g125
        let t = c.trim_start_matches("sn").trim_start_matches("mc").trim_start_matches("nc7s").trim_start_matches("nl17s");
        let code = if let Some(r) = t.strip_prefix("74") {
            let r = r.trim_start_matches(|ch: char| ch.is_ascii_alphabetic());
            r.trim_start_matches("1g").trim_start_matches("2g").trim_start_matches("1t").to_string()
        } else if let Some(r) = t.strip_prefix("cd40").or(t.strip_prefix("hef40")).or(t.strip_prefix("cd45")) {
            format!("40{}", r)
        } else {
            continue;
        };
        let digits: String = code.chars().take_while(|c| c.is_ascii_digit()).collect();
        let fun = match digits.as_str() {
            "00" | "01" | "03" | "37" | "38" | "26" | "4011" | "4093" | "10" | "20" | "4012" | "4023" => "nand",
            "02" | "27" | "28" | "36" | "4001" | "4002" | "4025" => "nor",
            "04" | "05" | "06" | "14" | "19" | "4049" | "4069" | "4584" | "4106" => "inv",
            "08" | "09" | "11" | "21" | "4081" | "4073" | "4082" => "and",
            "32" | "4071" | "4072" | "4075" => "or",
            "86" | "4030" | "4070" => "xor",
            "07" | "17" | "34" | "125" | "126" | "4050" | "4010" => "buf",
            _ => continue,
        };
        return Some(fun);
    }
    None
}

fn logic_family(f: &Feat) -> Option<&'static str> {
    let a = format!("{} {} {}", f.name, f.value.to_ascii_lowercase(), f.mpn.to_ascii_lowercase());
    for (k, fm) in [("lvc", "lvc"), ("ahct", "hct"), ("hct", "hct"), ("ahc", "ahc"), ("hc", "hc"), ("ls", "ls"), ("cd40", "cd4000"), ("hef40", "cd4000"), ("cd45", "cd4000")] {
        if a.contains(k) {
            return Some(fm);
        }
    }
    None
}

/// Map a whole component with explicit (our name, source pin number) pairs.
fn by_numbers(c: &Comp, ty: &str, variant: Option<&str>, pairs: &[(&str, &[&str])], rule: &str, conf: f32) -> Option<Dev> {
    let idx = all_idx(c);
    let mut map = Vec::new();
    let mut names = Vec::new();
    for (ours, nums) in pairs {
        let hit: Vec<usize> = idx.iter().copied().filter(|&i| nums.contains(&c.pins[i].number.as_str())).collect();
        names.push(*ours);
        map.push(hit);
    }
    if map.iter().all(|m| m.is_empty()) {
        return None;
    }
    let anchor = c.syms[0];
    Some(dev(&c.reference, ty, variant, &names, map, anchor, conf, rule.to_string()))
}

/// Generic box with every pin kept. Pin sides follow the source drawing.
pub fn box_dev(ir: &Ir, c: &Comp, ty: &str, title: &str, per_unit: Option<usize>) -> Dev {
    let idx: Vec<usize> = match per_unit {
        Some(si) => (0..c.pins.len()).filter(|&i| c.pins[i].sym == si).collect(),
        None => all_idx(c),
    };
    let anchor = per_unit.unwrap_or(c.syms[0]);
    // order: by side, then position along the side in the source drawing
    let mut v: Vec<(char, i64, usize)> = idx
        .iter()
        .map(|&i| {
            let sp = &ir.syms[c.pins[i].sym].pins[c.pins[i].pin];
            let along = if sp.side == 'l' || sp.side == 'r' { sp.at.1 } else { sp.at.0 };
            (sp.side, along, i)
        })
        .collect();
    v.sort_by_key(|x| (match x.0 { 'l' => 0, 't' => 1, 'r' => 2, _ => 3 }, x.1, x.2));
    // Keep the source spacing: KiCad / EasyEDA pin pitch (2.54 mm) equals our box pitch (2 grid units), so filler
    // pins ("·", left open) in the gaps make our box pins land on the source pins row by row, and both sides of a
    // pair share one range so left and right rows line up.
    let items: Vec<(char, Option<usize>)> = {
        let g = ir.iu_per_grid.max(1) as f64;
        let plain: Vec<(char, Option<usize>)> = v.iter().map(|x| (x.0, Some(x.2))).collect();
        let mut ok = true;
        let mut pos: BTreeMap<char, Vec<(i64, usize)>> = BTreeMap::new();
        for &(side, along, i) in &v {
            let a = along as f64 / g;
            if (a - a.round()).abs() > 0.05 {
                ok = false;
            }
            pos.entry(side).or_default().push((a.round() as i64, i));
        }
        let mut out: Vec<(char, Option<usize>)> = Vec::new();
        for pair in [['l', 'r'], ['t', 'b']] {
            let all: Vec<i64> = pair.iter().flat_map(|s| pos.get(s).map(|v| v.iter().map(|x| x.0).collect::<Vec<_>>()).unwrap_or_default()).collect();
            if all.is_empty() {
                continue;
            }
            let both = pair.iter().all(|s| pos.get(s).map(|v| !v.is_empty()).unwrap_or(false));
            for s in pair {
                let Some(list) = pos.get(&s) else { continue };
                let (lo, hi) = if both { (*all.iter().min().unwrap(), *all.iter().max().unwrap()) } else { (list.iter().map(|x| x.0).min().unwrap(), list.iter().map(|x| x.0).max().unwrap()) };
                // the filler budget is checked after the loops: a side that cannot fit in it is rejected with the
                // whole list here, before its slots are built. A pin at a huge coordinate saturates the grid row
                // (i64::MIN after the scale), so a 518-byte hostile project otherwise asked for 9.2e15 slots and
                // 768 MB in one Vec; the same project 3e6 rows apart built 3,000,001 slots (98 MB).
                let slots = hi.saturating_sub(lo) / 2 + 1;
                if slots > 3 * plain.len() as i64 + 4 {
                    ok = false;
                    break;
                }
                let mut seen = HashSet::new();
                for &(p, _) in list {
                    if (p - lo).rem_euclid(2) != 0 || !seen.insert(p) {
                        ok = false;
                    }
                }
                let mut y = lo;
                while y <= hi {
                    out.push((s, list.iter().find(|x| x.0 == y).map(|x| x.1)));
                    y += 2;
                }
            }
        }
        let fillers = out.iter().filter(|x| x.1.is_none()).count();
        if ok && fillers <= 2 * plain.len() + 4 {
            // order like the editor: l, r, t, b (each side top-to-bottom / left-to-right)
            out
        } else {
            plain
        }
    };
    let mut used: HashSet<String> = HashSet::new();
    let mut names = Vec::new();
    let mut pinout = Vec::new();
    let mut map = Vec::new();
    for (side, slot) in items {
        let Some(i) = slot else {
            pinout.push(format!("\u{b7}:{side}"));
            names.push("\u{b7}".to_string());
            map.push(vec![]);
            continue;
        };
        let p = &c.pins[i];
        let base0 = clean_name(&p.name);
        let base0 = if base0.is_empty() || base0 == "~" { p.number.clone() } else { base0 };
        let mut base: String = base0.chars().map(|ch| if ch.is_whitespace() || ch == ':' { '_' } else { ch }).collect();
        if base.chars().count() > 14 {
            base = base.chars().take(14).collect();
        }
        let mut nm = base.clone();
        if !used.insert(nm.clone()) {
            nm = format!("{base}_{}", p.number);
            used.insert(nm.clone());
        }
        pinout.push(format!("{nm}:{side}"));
        names.push(nm);
        map.push(vec![i]);
    }
    let mut d = Dev { id: c.reference.clone(), ty: ty.to_string(), variant: None, p: Map::new(), map, names, anchor, confidence: 0.0, rule: "generic box".into(), warnings: vec![], diags: vec![] };
    if ty == "chip" {
        d.variant = Some("generic".into());
    }
    d.p.insert("pinout".into(), json!(pinout.join(" ")));
    d.p.insert("title".into(), json!(title.chars().take(12).collect::<String>()));
    d
}

fn ldo_dev(f: &Feat, c: &Comp) -> Option<Dev> {
    let idx = active_idx(c);
    let has = |n: &[&str]| !pins_named(c, &idx, n).is_empty();
    let vin: &[&str] = &["IN", "VIN", "VI", "INPUT", "VDD", "VCC"];
    let vout: &[&str] = &["OUT", "VOUT", "VO", "OUTPUT"];
    let gnd: &[&str] = &["GND", "VSS", "GROUND", "EP", "PAD", "GND/ADJ", "ADJ/GND", "TAB"];
    if !has(vin) || !has(vout) {
        return None;
    }
    let en: &[&str] = &["EN", "CE", "SHDN", "ON", "ENABLE", "~SHDN", "SHDN#", "~EN", "INH"];
    let pg: &[&str] = &["PG", "PGOOD", "PWRGD", "POK", "PGD"];
    let adj: &[&str] = &["ADJ", "FB", "SET", "ADJUST"];
    let nc: &[&str] = &["NC", "BYP", "NR", "NR/FB", "BP", "SS", "CBYP"];
    let vset = values::voltage_in(&f.value).or_else(|| values::voltage_in(&f.mpn)).or_else(|| values::voltage_in(f.s.lib_id.rsplit(':').next().unwrap_or(""))).filter(|v| *v > 0.5 && *v < 60.0);
    let mut d = if has(adj) && !has(&["GND", "VSS"]) {
        let roles = [r("ADJ", adj, &[]), r("OUT", vout, &[]), r("IN", vin, &[])];
        roles_dev(c, &idx, &roles, "ldo", Some("adj3"), "adjustable LDO (ADJ pin)")?
    } else if has(en) && has(pg) {
        let roles = [r("IN", vin, &[]), r("OUT", vout, &[]), r("EN", en, &[]), r("PG", pg, &[]), r("GND", gnd, &[])];
        roles_dev(c, &idx, &roles, "ldo", Some("en_pg"), "LDO with enable and power-good")?
    } else if has(en) {
        let roles = [r("IN", vin, &[]), r("GND", gnd, &[]), r("EN", en, &[]), o("NC", nc, &[]), r("OUT", vout, &[])];
        roles_dev(c, &idx, &roles, "ldo", Some("en5"), "LDO with enable")?
    } else {
        let roles = [r("IN", vin, &[]), r("GND", gnd, &[]), r("OUT", vout, &[])];
        roles_dev(c, &idx, &roles, "ldo", Some("fixed3"), "fixed LDO")?
    };
    if let Some(v) = vset {
        d.p.insert("vset".into(), json!(v));
    } else if d.variant.as_deref() != Some("adj3") {
        d.rule.push_str(", output voltage not found in the name: vset left at the default 3.3 V");
        d.confidence = d.confidence.min(0.6);
    }
    Some(d)
}

/// Is this a linear regulator? (library, description or part family)
fn is_ldo(f: &Feat) -> bool {
    has_any(&f.all, &["regulator_linear", "ldo", "low dropout", "low-dropout", "linear regulator", "线性稳压", "voltage regulator, positive"])
        || family(f, &["ams1117", "lm1117", "ld1117", "ncp1117", "lp5907", "tps7a", "tlv7", "me6211", "me6206", "ap2112", "ap7333", "ap2127", "rt9013", "rt9193", "xc6206", "xc6210", "ht73", "ht75", "mcp1700", "mcp1702", "mcp1703", "lm78", "l78", "ua78", "mc78", "lm317", "lm1086", "spx3819", "mic5205", "mic5219", "lp2985", "lp2992", "tps73", "tps76", "tps78", "lm2937", "lm2940", "rt9080", "sgm2019", "sgm2036", "hx6306", "cj6107", "tlv1117", "lm7805", "7805", "7833", "tps709", "tps736", "adp150", "adp151", "ncp114", "ncp115", "lt1763", "lt3042", "ld39200", "ldk130", "ldl1117", "ap7361", "xc6220", "bl8064", "hm6206"])
}

pub struct MatchCtx<'a> {
    pub ir: &'a Ir,
    pub nl: &'a Netlist,
}

impl<'a> MatchCtx<'a> {
    /// Distinct nets of the component's pins (to collapse internally joined pins).
    fn nets_of(&self, c: &Comp, idx: &[usize]) -> Vec<usize> {
        let mut v: Vec<usize> = idx.iter().map(|&i| self.nl.pin_net[c.pins[i].sym][c.pins[i].pin]).collect();
        v.sort();
        v.dedup();
        v
    }
}

/// Match one component.
pub fn match_comp(ctx: &MatchCtx, c: &Comp) -> Matched {
    let ir = ctx.ir;
    let f = feat(ir, c);
    let mut notes = Vec::new();
    let skip = |why: &str| Matched { comp: c.clone(), outcome: Outcome::Skip(why.into()), unused: vec![], notes: vec![] };
    // netlist importers (SPICE, Multisim) decide the part themselves: not imported, with the reason
    if let Some(why) = f.s.fields.get("BS.Skip") {
        return skip(why);
    }
    if let Some(o) = netlist_part(ir, c, f.s) {
        let notes = f.s.fields.get("BS.Warnings").map(|w| w.split('\u{1f}').map(|x| x.to_string()).collect()).unwrap_or_default();
        return Matched { comp: c.clone(), outcome: o, unused: vec![], notes };
    }
    if c.pins.is_empty() {
        // logos, mounting holes without pins, fiducials, graphics-only symbols
        return skip("no pins (mechanical or graphic symbol)");
    }
    if !f.s.in_sim {
        notes.push("excluded from simulation in the source (kept as a box, no physics)".to_string());
    }
    let mut outcome = classify(ctx, c, &f, &mut notes);
    // a model card written on the source schematic (LTspice `.model` text): it travels in the part (p.modelText), so
    // Simulate runs it on any computer
    if let (Some(text), Outcome::Devices(ds)) = (field(f.s, &["Sim.ModelText"]).map(|x| x.to_string()), &mut outcome) {
        for d in ds.iter_mut() {
            if d.p.get("model").and_then(|v| v.as_str()).is_some_and(|m| !m.is_empty()) {
                d.p.insert("modelText".into(), json!(text));
                d.p.remove("lib");
            }
        }
    }
    // the numbers of the model card (LTspice: the .model the part names): the live view runs on them
    if let (Some(ps), Outcome::Devices(ds)) = (field(f.s, &["Sim.CardParams"]).and_then(|x| serde_json::from_str::<BTreeMap<String, f64>>(x).ok()), &mut outcome) {
        for d in ds.iter_mut() {
            // also a part on the default model (LTspice "NPN" with no card of its own): SPICE defaults differ from ours
            if d.p.get("model").and_then(|v| v.as_str()).is_some_and(|m| !m.is_empty()) || ps.contains_key("is") {
                for (k, v) in &ps {
                    d.p.entry(k.clone()).or_insert(json!(v));
                }
            }
        }
    }
    // LTspice "model area" on a diode, transistor or JFET: the area factor goes on as the part's own `area`
    if let (Some(a), Outcome::Devices(ds)) = (field(f.s, &["Sim.Area"]).and_then(|x| x.parse::<f64>().ok()), &mut outcome) {
        for d in ds.iter_mut().filter(|d| matches!(d.ty.as_str(), "diode" | "npn" | "pnp" | "njf" | "pjf")) {
            d.p.insert("area".into(), json!(a));
        }
    }
    // unused source pins
    let mut used: HashSet<usize> = HashSet::new();
    let devs: Vec<&Dev> = match &outcome {
        Outcome::Devices(d) => d.iter().collect(),
        Outcome::Unmatched(d, _) => vec![d],
        Outcome::UnmatchedUnits(d, _) => d.iter().collect(),
        Outcome::Skip(_) => vec![],
    };
    for d in &devs {
        for m in &d.map {
            used.extend(m.iter().copied());
        }
    }
    let mut unused = Vec::new();
    let mut seen_num = HashSet::new();
    for (i, p) in c.pins.iter().enumerate() {
        if used.contains(&i) || !seen_num.insert(p.number.clone()) {
            continue;
        }
        // the same number used through another unit counts as used
        if devs.iter().any(|d| d.map.iter().flatten().any(|&j| c.pins[j].number == p.number)) {
            continue;
        }
        if matches!(outcome, Outcome::Skip(_)) {
            continue;
        }
        let label = if p.name.is_empty() || p.name == "~" { p.number.clone() } else { format!("{} ({})", p.number, clean_name(&p.name)) };
        unused.push(label);
    }
    Matched { comp: c.clone(), outcome, unused, notes }
}

/// A part a netlist importer (SPICE, Multisim) has already decided (`BS.Device`, `BS.Pins`, `BS.Params`): its pins are
/// numbered 1..n in our pin order, so the map is the identity.
fn netlist_part(ir: &Ir, c: &Comp, s: &Sym) -> Option<Outcome> {
    let ty = s.fields.get("BS.Device")?;
    let names: Vec<String> = s.fields.get("BS.Pins").map(|p| p.split('\u{1f}').map(|x| x.to_string()).collect()).unwrap_or_default();
    let map: Vec<Vec<usize>> = (0..names.len()).map(|k| c.pins.iter().position(|p| p.number == (k + 1).to_string()).into_iter().collect()).collect();
    let p: Map<String, Value> = s.fields.get("BS.Params").and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
    let conf = s.fields.get("BS.Confidence").and_then(|x| x.parse::<f32>().ok()).unwrap_or(1.0);
    let rule = s.fields.get("BS.Rule").cloned().unwrap_or_default();
    let refs: Vec<&str> = names.iter().map(|x| x.as_str()).collect();
    let mut d = dev(&c.reference, ty, s.fields.get("BS.Variant").map(|x| x.as_str()), &refs, map, c.syms[0], conf, rule);
    d.p = p;
    let _ = ir;
    if let Some(why) = s.fields.get("BS.Unmatched") {
        return Some(Outcome::Unmatched(d, why.clone()));
    }
    Some(Outcome::Devices(vec![d]))
}

/// A part that names a library subcircuit (`Sim.Name`, `Sim.Library`, `Sim.Pins`): a `subckt` part with the model.
fn vendor_subckt(ir: &Ir, c: &Comp, f: &Feat, model: &Option<(String, Option<String>)>, sim_pin_map: &Option<Vec<(String, String)>>) -> Option<Outcome> {
    let s = f.s;
    let title = if f.value.is_empty() || f.value == "~" { s.lib_id.rsplit(':').next().unwrap_or("X").to_string() } else { f.value.clone() };
    let (mname, lib) = model.as_ref()?;
    let mut d = box_dev(ir, c, "subckt", &title, None);
    if !mname.is_empty() {
        d.p.insert("model".into(), json!(mname));
    }
    if let Some(l) = lib {
        d.p.insert("lib".into(), json!(l));
    }
    match sim_pin_map.as_deref().filter(|m| !m.is_empty()) {
        None => d.confidence = 0.6,
        Some(m) => {
            d.confidence = 0.9;
            let (nodes, note) = match subckt_node_of_pins(ir, c, s, mname, &d.map, m) {
                Ok(x) => x,
                Err(why) => (vec![], Some(why)),
            };
            d.diags.extend(note.map(|n| n.part(&c.reference)));
            d.p.insert("pinmap".into(), json!(pinmap_of(&nodes)));
        }
    }
    d.rule = "vendor subcircuit from the project's simulation fields".into();
    Some(Outcome::Devices(vec![d]))
}

/// The nodes of every `.subckt` line of a library, by its upper-case name. The first definition counts, as in Simulate.
pub(crate) fn subckt_nodes(text: &str) -> std::collections::HashMap<String, Vec<String>> {
    let mut out = std::collections::HashMap::new();
    for l in crate::spice::logical_lines(text, "") {
        if l.text.get(..7).is_some_and(|k| k.eq_ignore_ascii_case(".subckt")) {
            let head = crate::spice::parse("", &format!("{}\n.ends\n", l.text), &crate::MemFiles::default(), false);
            for (n, def) in head.subckts {
                out.entry(n).or_insert(def.ports);
            }
        }
    }
    out
}

/// The node (0-based, in the order of the `.subckt` line) each of our pins connects to, with a warning about it. An error is why the map
/// cannot be trusted: then no pin is connected, never one by a guess.
///
/// KiCad: `Sim.Pins` is "symbol pin=model pin", the model pin by its name on the `.subckt` line, else by its position from 1.
/// When its library cannot be read (KiCad's own ones lie outside the project), a map of numbers alone is taken by position.
/// LTspice: `PINATTR SpiceOrder n` is the n-th node of the `X` line, and a number no pin has stays an open node (`MP_01` in its netlist).
///
/// Altium: the position in the netlist template, which altium.rs writes as the model pin.
fn subckt_node_of_pins(ir: &Ir, c: &Comp, s: &Sym, model: &str, map: &[Vec<usize>], pairs: &[(String, String)]) -> Result<(Vec<Option<usize>>, Option<Diag>), Diag> {
    let r = &c.reference;
    let kicad = ir.format == "kicad";
    let lib = field(s, &["Sim.Library"]).unwrap_or("Sim.Library");
    let mut note = None;
    let names: Option<Vec<String>> = if !kicad {
        s.fields.get("Sim.ModelText").and_then(|t| subckt_nodes(t).remove(&model.to_ascii_uppercase()))
    } else if let Some(n) = s.fields.get("BS.NodeNames") {
        Some(n.split_whitespace().map(|x| x.to_string()).collect())
    } else if s.fields.contains_key("BS.NoSubckt") {
        return Err(Diag::warning(codes::W_PIN, format!("{r}: the library '{lib}' has no .subckt {model}. Its pins are not connected."), "Correct the library or the model name and import again."));
    } else if pairs.iter().all(|(_, mp)| mp.parse::<usize>().is_ok()) {
        note = Some(Diag::warning(codes::W_PIN, format!("{r}: cannot read the library '{lib}'. The pins of {model} are taken by position."), "Check the pins of the part."));
        None
    } else {
        return Err(Diag::warning(codes::W_PIN, format!("{r}: cannot read the library '{lib}'. The pins of {model} are not connected."), "Put the library in the project folder and import again."));
    };
    let mut out: Vec<Option<usize>> = vec![None; map.len()];
    let mut seen: Vec<&(String, String)> = Vec::new();
    for pair in pairs {
        // the same pair twice says nothing new in KiCad. In LTspice it is two pins with one number
        if kicad && seen.contains(&pair) {
            continue;
        }
        seen.push(pair);
        let (sp, mp) = pair;
        let by_name = names.as_ref().filter(|_| kicad).and_then(|n| n.iter().position(|x| x.eq_ignore_ascii_case(mp)));
        let node = by_name.or_else(|| mp.parse::<usize>().ok().and_then(|k| k.checked_sub(1)));
        let Some(node) = node.filter(|&k| names.as_ref().is_none_or(|n| k < n.len())) else {
            return Err(Diag::warning(codes::W_PIN, format!("{r}: {model} has no pin '{mp}'. Its pins are not connected."), "Correct the pin assignment and import again."));
        };
        if out.contains(&Some(node)) {
            return Err(Diag::warning(codes::W_PIN, format!("{r}: pin '{mp}' of {model} is assigned twice. Its pins are not connected."), "Correct the pin assignment and import again."));
        }
        let Some(our) = map.iter().position(|v| v.iter().any(|&i| &c.pins[i].number == sp)) else {
            // a pin of a unit that is not placed is open. Any other number is a mistake in the source
            if s.lib_pins.iter().any(|p| &p.number == sp) {
                continue;
            }
            return Err(Diag::warning(codes::W_PIN, format!("{r}: the symbol has no pin '{sp}'. The pins of {model} are not connected."), "Correct the pin assignment and import again."));
        };
        if out[our].is_some() {
            return Err(Diag::warning(codes::W_PIN, format!("{r}: symbol pin '{sp}' is assigned twice. The pins of {model} are not connected."), "Correct the pin assignment and import again."));
        }
        out[our] = Some(node);
    }
    Ok((out, note))
}

/// `p.pinmap` as Simulate reads it: entry k is the node of our pin k, a later pin wins a node, and pins past the end are open. So an open
/// pin (the empty rows of the box, a pin the model does not use) takes the node of the next connected pin, which then replaces it.
fn pinmap_of(nodes: &[Option<usize>]) -> Vec<usize> {
    let mut next = None;
    let mut out: Vec<usize> = nodes.iter().rev().filter_map(|n| { next = n.or(next); next }).collect();
    out.reverse();
    out
}

fn classify(ctx: &MatchCtx, c: &Comp, f: &Feat, notes: &mut Vec<String>) -> Outcome {
    let ir = ctx.ir;
    let idx = active_idx(c);
    let s = f.s;
    let pre = f.prefix.as_str();

    // (a) simulation fields ---------------------------------------------------------------------------------
    let sim_dev = field(s, &["Sim.Device"]).map(|x| x.to_ascii_uppercase());
    let sim_type = field(s, &["Sim.Type"]).unwrap_or("").to_string();
    let sim_params = field(s, &["Sim.Params"]).unwrap_or("").to_string();
    let sim_pin_map = field(s, &["Sim.Pins"]).map(sim_pins);
    let legacy_prim = field(s, &["Spice_Primitive", "SPICEPREFIX", "Spice Prefix", "SPICE Prefix"]).map(|x| x.to_ascii_uppercase());
    let legacy_model = field(s, &["Spice_Model", "Spice Model", "SPICEMODEL", "SPICE Model"]).map(|x| x.to_string());
    let model = model_ref(s);
    if let Some(sd) = sim_dev.clone().or_else(|| legacy_prim.clone().map(|p| match p.as_str() {
        "Q" => if pnp(f) { "PNP".into() } else { "NPN".into() },
        "M" => if pchannel(f) { "PMOS".into() } else { "NMOS".into() },
        "J" => "NJFET".into(),
        "X" => "SUBCKT".into(),
        other => other.to_string(),
    })) {
        // pins named by the model: Sim.Pins "symbolpin=modelpin"; legacy Spice_Node_Sequence "2 1 3"
        let pin_for = |model_pin: &str, fallback_num: &str| -> Vec<usize> {
            if let Some(m) = &sim_pin_map {
                for (sp, mp) in m {
                    if mp.eq_ignore_ascii_case(model_pin) {
                        return idx.iter().copied().filter(|&i| &c.pins[i].number == sp).take(1).collect();
                    }
                }
            }
            if let Some(seq) = field(s, &["Spice_Node_Sequence", "Spice Pin Order", "SPICEPINORDER", "spicePinOrder", "Spice Node Sequence"]) {
                let order: Vec<&str> = seq.split(|ch: char| ch.is_whitespace() || ch == ',').filter(|x| !x.is_empty()).collect();
                if let Ok(k) = fallback_num.parse::<usize>() {
                    if let Some(sp) = order.get(k - 1) {
                        return idx.iter().copied().filter(|&i| c.pins[i].number == *sp).take(1).collect();
                    }
                }
            }
            idx.iter().copied().filter(|&i| c.pins[i].number == fallback_num).take(1).collect()
        };
        let by_model_pins = |names: &[&str], model_pins: &[&str], nums: &[&str]| -> Vec<Vec<usize>> {
            let _ = names;
            model_pins.iter().zip(nums.iter()).map(|(mp, n)| pin_for(mp, n)).collect()
        };
        let conf = if sim_pin_map.is_some() { 1.0 } else { 0.9 };
        let rule = |what: &str| format!("{what} from the project's simulation fields{}", if sim_pin_map.is_some() { " (Sim.Pins)" } else { "" });
        let mk = |ty: &str, variant: Option<&str>, names: &[&str], map: Vec<Vec<usize>>, what: &str| -> Dev {
            let mut d = dev(&c.reference, ty, variant, names, map, c.syms[0], conf, rule(what));
            if let Some((n, l)) = &model {
                if !n.is_empty() {
                    d.p.insert("model".into(), json!(n));
                }
                if let Some(l) = l {
                    d.p.insert("lib".into(), json!(l));
                }
            }
            d
        };
        let val_or = |k: &[&str], kind: Kind| -> Option<f64> {
            let kvs = kv(&sim_params);
            k.iter().find_map(|k| kvs.get(*k)).and_then(|v| values::parse(v, kind)).or_else(|| values::parse(&f.value, kind)).or_else(|| legacy_model.as_deref().and_then(|m| values::parse(m, kind)))
        };
        let out: Option<Dev> = match sd.as_str() {
            "R" => {
                let mut d = mk("res", None, &["a", "b"], by_model_pins(&["a", "b"], &["+", "-"], &["1", "2"]), "resistor");
                num_param(&mut d.p, "r", val_or(&["r", "value"], Kind::Res));
                Some(d)
            }
            "C" => {
                let mut d = mk("cap", None, &["a", "b"], by_model_pins(&["a", "b"], &["+", "-"], &["1", "2"]), "capacitor");
                num_param(&mut d.p, "c", val_or(&["c", "value"], Kind::Cap));
                Some(d)
            }
            "L" => {
                let mut d = mk("ind", None, &["a", "b"], by_model_pins(&["a", "b"], &["+", "-"], &["1", "2"]), "inductor");
                num_param(&mut d.p, "l", val_or(&["l", "value"], Kind::Ind));
                Some(d)
            }
            "V" | "I" => {
                let current = sd == "I";
                let spec = if !sim_type.is_empty() || !sim_params.is_empty() {
                    source_from_sim(&sim_type, &sim_params, current)
                } else {
                    legacy_model.as_deref().or(Some(f.value.as_str())).and_then(|m| source_from_spice(m, current))
                };
                let (ty, p) = spec.unwrap_or_else(|| {
                    notes.push(format!("source spec '{} {}' not understood: DC with the value field", sim_type, sim_params));
                    let mut p = Map::new();
                    num_param(&mut p, if current { "i" } else { "v" }, values::parse(&f.value, Kind::Volt));
                    ((if current { "idc" } else { "vdc" }).to_string(), p)
                });
                let mut d = mk(&ty, None, &["+", "−"], by_model_pins(&["+", "−"], &["+", "-"], &["1", "2"]), "source");
                // SPICE's current source drives from n+ through itself to n-, so the current leaves n-; ours leaves its + pin
                if current {
                    d.map.reverse();
                }
                d.p.extend(p);
                Some(d)
            }
            "D" => {
                let (v, _) = diode_variant(f);
                let led = has_any(&f.all, &["led"]) && !has_any(&f.all, &["ledc"]);
                let ty = if led { "led" } else { "diode" };
                let mut d = mk(ty, if led { None } else { Some(v) }, &["anode", "cathode"], by_model_pins(&["anode", "cathode"], &["A", "K"], &["2", "1"]), "diode");
                if d.map.iter().any(|m| m.is_empty()) {
                    // Sim.Pins absent and numbering unknown: fall back to names
                    if let Some(x) = roles_dev_f(f, c, &idx, D_ROLES, ty, if led { None } else { Some(v) }, "diode") {
                        d.map = x.map;
                    }
                }
                Some(d)
            }
            "NPN" | "PNP" => {
                let mut d = mk(if sd == "PNP" { "pnp" } else { "npn" }, None, &["c", "b", "e"], by_model_pins(&[], &["C", "B", "E"], &["3", "1", "2"]), "BJT");
                if d.map.iter().any(|m| m.is_empty()) {
                    if let Some(x) = roles_dev_f(f, c, &idx, BJT, "npn", None, "") {
                        d.map = x.map;
                    }
                }
                Some(d)
            }
            "NMOS" | "PMOS" | "VDMOS" => {
                let p = sd == "PMOS" || (sd == "VDMOS" && (sim_type.to_ascii_uppercase().contains("P") || pchannel(f)));
                let mut d = mk(if p { "pmos" } else { "nmos" }, Some(if sim_type.eq_ignore_ascii_case("VDMOS") { "power" } else { "enh" }), &["d", "g", "s"], by_model_pins(&[], &["D", "G", "S"], &["3", "1", "2"]), "MOSFET");
                if d.map.iter().any(|m| m.is_empty()) {
                    if let Some(x) = roles_dev_f(f, c, &idx, FET, "nmos", None, "") {
                        d.map = x.map;
                    }
                }
                Some(d)
            }
            "NJFET" | "PJFET" | "NJF" | "PJF" => {
                let mut d = mk(if sd.starts_with('P') { "pjf" } else { "njf" }, None, &["d", "g", "s"], by_model_pins(&[], &["D", "G", "S"], &["3", "1", "2"]), "JFET");
                if d.map.iter().any(|m| m.is_empty()) {
                    if let Some(x) = roles_dev_f(f, c, &idx, FET, "njf", None, "") {
                        d.map = x.map;
                    }
                }
                Some(d)
            }
            "SW_V" | "SW" | "VSWITCH" => Some(mk("vswitch", None, &["a", "b", "c+", "c−"], by_model_pins(&[], &["no+", "no-", "ctrl+", "ctrl-"], &["1", "2", "3", "4"]), "voltage switch")),
            "E" | "G" => {
                let ty = if sd == "E" { "vcvs" } else { "vccs" };
                let mut d = mk(ty, None, &["+", "−", "c+", "c−"], by_model_pins(&[], &["+", "-", "C+", "C-"], &["1", "2", "3", "4"]), "controlled source");
                num_param(&mut d.p, if sd == "E" { "gain" } else { "gm" }, val_or(&["gain", "gm", "value"], Kind::Other));
                Some(d)
            }
            "SUBCKT" | "SPICE" | "X" => None, // decided below with the library model attached
            _ => None,
        };
        if let Some(d) = out {
            if d.map.iter().all(|m| !m.is_empty()) {
                return Outcome::Devices(vec![d]);
            }
            notes.push(format!("simulation fields say {sd} but its pins could not be matched. Using library rules"));
        }
        // LTspice names the subcircuit exactly (X prefix, or a Z device): no guessing from the symbol's looks (an
        // MRF901 is not an npn, a test-pulse source is not a diode)
        if sd == "SUBCKT" && f.s.fields.contains_key("LTspice.Symbol") && model.as_ref().is_some_and(|(n, _)| !n.is_empty()) {
            if let Some(o) = vendor_subckt(ir, c, f, &model, &sim_pin_map) {
                return o;
            }
        }
    }

    // (b) package tables (docs/PINOUTS.md): strong rows by symbol / value; `verify` rows wait for the name rules
    let mut verify_row: Option<Vec<Dev>> = None;
    if let Some((devs, verify)) = pkg_lookup(f, c, None) {
        if !verify {
            return Outcome::Devices(devs);
        }
        verify_row = Some(devs);
    }

    // ground / pass-through board items ----------------------------------------------------------------------
    let name = f.name.as_str();
    if pre == "TP" || has_any(name, &["testpoint", "test_point", "test point", "测试点"]) || has_any(&f.all, &["testpoint", "测试点"]) {
        if idx.len() == 1 {
            return Outcome::Devices(vec![dev(&c.reference, "tp", None, &["tp"], vec![vec![idx[0]]], c.syms[0], 1.0, "test point".into())]);
        }
    }
    if pre == "H" && has_any(&f.all, &["mountinghole", "mounting hole", "mounting_hole"]) || has_any(name, &["mountinghole", "screw-hole", "screw hole", "screwhole", "mounting-hole"]) || pre == "SCREW" || pre == "MH" || (idx.len() == 1 && (pre == "ST" || family(f, &["smtso", "smtsom", "standoff"]))) {
        if let Some(&i) = idx.first() {
            return Outcome::Devices(vec![dev(&c.reference, "mhole", Some("pad"), &["mh"], vec![vec![i]], c.syms[0], 1.0, "mounting hole".into())]);
        }
        return Outcome::Skip("mounting hole".into());
    }
    if pre == "FID" || has_any(name, &["fiducial"]) {
        return Outcome::Skip("fiducial".into());
    }
    if has_any(name, &["net_tie", "nettie"]) || pre == "NT" || f.s.fields.contains_key("BS.Short") || f.s.lib_id.starts_with("NetTie:") {
        let v = if idx.len() >= 3 { "3" } else { "2" };
        let names: &[&str] = if v == "3" { &["a", "b", "c"] } else { &["a", "b"] };
        let map: Vec<Vec<usize>> = idx.iter().take(names.len()).map(|&i| vec![i]).collect();
        return Outcome::Devices(vec![dev(&c.reference, "net_tie", Some(v), names, map, c.syms[0], 0.95, "net tie".into())]);
    }
    if pre == "JP" || has_any(name, &["jumper", "solderjumper", "跳帽", "跳线"]) {
        let closed = has_any(name, &["bridged", "closed", "跳帽"]) && !has_any(name, &["3_bridged", "bridged12", "bridged123"]);
        if idx.len() == 2 {
            let mut d = by_numbers(c, "jumper", Some(if closed { "closed" } else { "open" }), &[("a", &["1"]), ("b", &["2"])], "jumper", 0.9);
            if let Some(d) = d.take() {
                if d.map.iter().all(|m| !m.is_empty()) {
                    return Outcome::Devices(vec![d]);
                }
            }
        }
        if idx.len() == 3 {
            // KiCad Jumper_3: pins 1 (A), 2 (C, centre), 3 (B)
            let roles = [r("a", &["A", "1"], &["1"]), r("b", &["B", "3"], &["3"]), r("c", &["C", "2", "COM"], &["2"])];
            if let Some(mut d) = roles_dev(c, &idx, &roles, "jumper", Some("3way"), "3-way jumper") {
                d.p.insert("state".into(), json!(if has_any(name, &["bridged23"]) { 1 } else { 0 }));
                return Outcome::Devices(vec![d]);
            }
        }
    }

    // passives ---------------------------------------------------------------------------------------------
    let two_pin = idx.len() == 2;
    let lib_is = |k: &[&str]| k.iter().any(|x| name == *x || name.starts_with(&format!("{x}_")));
    // ferrite beads
    if pre == "FB" || has_any(&f.all, &["ferrite", "ferritebead", "磁珠", "blm15", "blm18", "blm21", "bead"]) {
        if two_pin {
            if let Some(mut d) = roles_dev(c, &idx, TWO, "ferrite", None, "ferrite bead") {
                num_param(&mut d.p, "z100", values::parse(&f.value, Kind::Res).filter(|v| *v >= 1.0));
                return Outcome::Devices(vec![d]);
            }
        }
    }
    if pre == "RN" || pre == "RA" || has_any(name, &["r_pack", "r_array", "r_network", "rnet"]) || (pre == "R" && idx.len() >= 4 && idx.len() % 2 == 0) {
        let n = idx.len();
        if n % 2 == 0 && (4..=16).contains(&n) && !has_any(name, &["network"]) {
            let k = n / 2;
            let variant = match k {
                2 => "iso2",
                4 => "iso4",
                8 => "iso8",
                _ => "",
            };
            if !variant.is_empty() {
                // KiCad R_PackNN: resistor j between pin j and pin 2k+1-j (names Rj.1 / Rj.2)
                let mut names: Vec<String> = Vec::new();
                let mut map = Vec::new();
                for j in 1..=k {
                    let a = (j).to_string();
                    let b = (2 * k + 1 - j).to_string();
                    names.push(format!("a{j}"));
                    names.push(format!("b{j}"));
                    map.push(idx.iter().copied().filter(|&i| c.pins[i].number == a).collect());
                    map.push(idx.iter().copied().filter(|&i| c.pins[i].number == b).collect());
                }
                let nm: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
                let mut d = dev(&c.reference, "rnet", Some(variant), &nm, map, c.syms[0], 0.8, "resistor array (pin j to pin 2n+1-j)".into());
                let v = checked_value(f, Kind::Res, &mut d);
                num_param(&mut d.p, "r", v);
                return Outcome::Devices(vec![d]);
            }
        }
    }
    let is_pot = pre == "RV" || pre == "VR" || pre == "POT" || has_any(name, &["potentiometer", "r_pot", "trim"]) && idx.len() == 3 || (pre == "R" && idx.len() == 3);
    if is_pot && idx.len() == 3 {
        let roles = [r("a", &["1", "A", "CW"], &["1"]), r("b", &["3", "B", "CCW"], &["3"]), r("wiper", &["2", "W", "WIPER", "S"], &["2"])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "pot", None, "potentiometer") {
            let v = checked_value(f, Kind::Res, &mut d);
            num_param(&mut d.p, "r", v);
            return Outcome::Devices(vec![d]);
        }
    }
    let res_like = (pre == "R" && !has_any(&f.all, &["thermistor", "ntc", "ptc", "varistor", "ldr", "photo"])) || lib_is(&["r", "r_small", "r_us", "resistor"]);
    if res_like && two_pin {
        if let Some(mut d) = roles_dev(c, &idx, TWO, "res", None, "resistor") {
            let v = checked_value(f, Kind::Res, &mut d);
            if v == Some(0.0) || (v.is_none() && is_zero_ohm(&f.value)) {
                // 0 Ω link (docs/CATEGORIES: res with r = 0 is a jumper:link0)
                d.ty = "jumper".into();
                d.variant = Some("link0".into());
                d.rule.push_str("; 0 Ω link");
                return Outcome::Devices(vec![d]);
            }
            num_param(&mut d.p, "r", v);
            if v.is_none() {
                d.confidence = 0.7;
                d.rule.push_str(", value not readable, default 1 kΩ");
            }
            return Outcome::Devices(vec![d]);
        }
    }
    // NTC thermistor (KiCad Device:Thermistor_NTC, vendor parts such as MF52 "103F3950" or "NTC热敏电阻"): the engine's ntc
    let ntc = has_any(&f.all, &["ntc", "热敏"]) && !has_any(&f.all, &["ptc", "polyfuse", "resettable"]);
    if ntc && two_pin && (has_any(name, &["thermistor", "ntc"]) || matches!(pre, "R" | "RT" | "TH" | "NTC" | "RTH")) {
        if let Some(mut d) = roles_dev(c, &idx, TWO, "ntc", None, "NTC thermistor") {
            let (r25, beta) = ntc_values(&f.value, &f.all);
            num_param(&mut d.p, "r25", r25);
            num_param(&mut d.p, "beta", beta);
            if r25.is_none() || beta.is_none() {
                d.confidence = 0.7;
                d.rule.push_str(if r25.is_none() { ", R25 not readable, default 10 kΩ" } else { ", B value not readable, default 3950 K" });
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "C" || lib_is(&["c", "c_small", "c_polarized", "cp", "c_polarized_small", "capacitor"])) && two_pin {
        let pol = is_polarized_cap(f);
        let roles = if pol { [r("a", &["+", "1", "A", "P"], &["1"]), r("b", &["-", "2", "B", "N"], &["2"])] } else { [TWO[0], TWO[1]] };
        if let Some(mut d) = roles_dev(c, &idx, &roles, "cap", if pol { Some("polarized") } else { None }, if pol { "polarized capacitor (pin 1 / '+' = a)" } else { "capacitor" }) {
            let v = checked_value(f, Kind::Cap, &mut d);
            num_param(&mut d.p, "c", v);
            if v.is_none() {
                d.confidence = 0.7;
                d.rule.push_str(", value not readable, default 1 µF");
            }
            if d.variant.is_some() && !crate::symbols::known_variant("cap", "polarized") {
                d.variant = None;
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "L" || lib_is(&["l", "l_small", "inductor", "l_core"])) && two_pin && !has_any(&f.all, &["ferrite", "磁珠", "bead"]) {
        if let Some(mut d) = roles_dev(c, &idx, TWO, "ind", None, "inductor") {
            let v = checked_value(f, Kind::Ind, &mut d);
            num_param(&mut d.p, "l", v);
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "L" || pre == "FL" || pre == "T") && idx.len() == 4 && has_any(&f.all, &["common mode", "common-mode", "cmc", "dlw", "act45", "acm", "共模", "choke", "sdcw"]) {
        // CMC: windings 1-4 / 2-3 (Murata DLW21: 1-4, 2-3)
        let roles = [r("a1", &["1"], &["1"]), r("b1", &["4"], &["4"]), r("a2", &["2"], &["2"]), r("b2", &["3"], &["3"])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "cmc", None, "common-mode choke (windings 1-4, 2-3)") {
            d.confidence = 0.6;
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "F" || has_any(name, &["fuse", "polyfuse", "pptc"])) && two_pin {
        let ptc = has_any(&f.all, &["polyfuse", "pptc", "resettable", "ptc"]);
        if let Some(mut d) = roles_dev(c, &idx, TWO, if ptc { "pptc" } else { "fuse" }, None, if ptc { "resettable fuse" } else { "fuse" }) {
            if !ptc {
                num_param(&mut d.p, "itrip", values::parse(&f.value, Kind::Other).filter(|v| *v > 0.0 && *v < 1000.0 && f.value.to_ascii_uppercase().contains('A')));
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "BT" || pre == "BAT" || has_any(name, &["battery", "battery_cell"])) && two_pin {
        let roles = [r("+", &["+", "1", "POS", "VBAT", "BAT+"], &["1"]), r("−", &["-", "2", "NEG", "BAT-", "GND"], &["2"])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "battery", None, "battery") {
            num_param(&mut d.p, "v", values::voltage_in(&f.value));
            return Outcome::Devices(vec![d]);
        }
    }
    if (pre == "Y" || pre == "X" || pre == "XTAL" || pre == "QZ" || pre == "G" && has_any(&f.all, &["crystal", "osc"])) && has_any(&f.all, &["crystal", "xtal", "mhz", "khz", "osc", "晶振", "resonator"]) {
        let osc = !pins_named(c, &idx, &["OUT", "VDD", "VCC", "CLK", "OUTPUT"]).is_empty();
        if osc {
            let roles = [o("EN", &["EN", "TRI_STATE", "TRISTATE", "OE", "TRI-STATE", "STANDBY", "~ST", "E/D", "NC"], &["1"]), r("GND", &["GND", "VSS"], &["2"]), r("OUT", &["OUT", "OUTPUT", "CLK", "CLKOUT"], &["3"]), r("VDD", &["VDD", "VCC", "V+"], &["4"])];
            if let Some(mut d) = roles_dev(c, &idx, &roles, "xo", Some("xo"), "oscillator module") {
                num_param(&mut d.p, "f", freq_in(&f.value).or_else(|| freq_in(name)));
                return Outcome::Devices(vec![d]);
            }
        }
        if idx.len() == 2 {
            let roles = [r("x1", &["1", "X1", "OSC1", "XIN", "XI", "IN"], &["1"]), r("x2", &["2", "X2", "OSC2", "XOUT", "XO", "OUT"], &["2"])];
            if let Some(mut d) = roles_dev_f(f, c, &idx, &roles, "xtal", Some("2pin"), "crystal") {
                num_param(&mut d.p, "f", freq_in(&f.value).or_else(|| freq_in(name)));
                return Outcome::Devices(vec![d]);
            }
        }
        if idx.len() == 4 || idx.len() == 3 {
            let roles = [r("x1", &["X1", "OSC1", "XIN", "1"], &["1"]), r("x2", &["X2", "OSC2", "XOUT", "3"], &["3"]), o("case1", &["GND", "2", "CASE"], &["2"]), o("case2", &["GND", "4", "CASE"], &["4"])];
            if let Some(mut d) = roles_dev_f(f, c, &idx, &roles, "xtal", Some("4pin"), "crystal with case pins (1-3 crystal, 2/4 case)") {
                num_param(&mut d.p, "f", freq_in(&f.value).or_else(|| freq_in(name)));
                return Outcome::Devices(vec![d]);
            }
        }
    }

    // semiconductors -------------------------------------------------------------------------------------
    let led_like = pre == "LED" || has_any(name, &["led"]) && !has_any(name, &["ledc", "driver"]) || (pre == "D" && has_any(&f.all, &["led", "发光"]));
    if has_any(&f.all, &["ws2812", "sk6812", "apa102", "ws2813"]) && idx.len() >= 4 {
        let roles = [r("VDD", &["VDD", "VCC", "V+", "VDD5V"], &[]), r("DOUT", &["DOUT", "DO", "SDO"], &[]), r("GND", &["GND", "VSS"], &[]), r("DIN", &["DIN", "DI", "SDI"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "ws2812", Some("ws2812b"), "addressable LED") {
            return Outcome::Devices(vec![d]);
        }
    }
    if led_like && two_pin {
        if let Some(mut d) = roles_dev_f(f, c, &idx, D_ROLES, "led", None, "LED") {
            if let Some(col) = led_color(f) {
                d.p.insert("color".into(), json!(col));
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if led_like && idx.len() == 4 && has_any(&f.all, &["rgb"]) {
        let roles = [r("r", &["R", "RED"], &[]), r("g", &["G", "GREEN"], &[]), r("b", &["B", "BLUE"], &[]), r("com", &["COM", "A", "K", "COMMON", "+", "-", "VCC", "GND"], &[])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "led_rgb", None, "RGB LED") {
            let ca = has_any(&f.all, &["common anode", "_ca", "anode"]);
            d.variant = Some(if ca { "ca".into() } else { "cc".into() });
            return Outcome::Devices(vec![d]);
        }
    }
    let diode_like = pre == "D" || pre == "ZD" || pre == "TVS" || pre == "DZ" || lib_is(&["d", "d_small", "d_zener", "d_schottky", "d_tvs", "diode"]) || name.starts_with("d_");
    if diode_like && two_pin {
        let (v, bi) = diode_variant(f);
        if bi {
            if let Some(d) = roles_dev(c, &idx, &[r("anode", &["A1", "1", "A"], &["1"]), r("cathode", &["A2", "2", "K"], &["2"])], "diode", Some("tvs_bi"), "bidirectional TVS") {
                if crate::symbols::known_variant("diode", "tvs_bi") {
                    return Outcome::Devices(vec![d]);
                }
            }
        }
        if let Some(mut d) = roles_dev_f(f, c, &idx, D_ROLES, "diode", Some(v), &format!("{v} diode")) {
            if v == "zener" {
                num_param(&mut d.p, "bv", zener_voltage(f));
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if (diode_like || pre == "Q") && idx.len() == 3 {
        if let Some(d) = diode_pair(f, c, &idx) {
            return Outcome::Devices(vec![d]);
        }
    }
    let q_like = pre == "Q" || pre == "T" && !has_any(&f.all, &["transformer", "xfmr"]) || pre == "M" || pre == "VT" || has_any(name, &["q_npn", "q_pnp", "q_nmos", "q_pmos", "mosfet", "transistor"]);
    if q_like || has_any(&f.lib, &["transistor_fet", "transistor_bjt"]) {
        let fet = !pins_named(c, &idx, &["G", "GATE", "G1"]).is_empty() || has_any(&f.all, &["mosfet", "fet", "mos"]);
        let bjt = !pins_named(c, &idx, &["B", "BASE"]).is_empty();
        if fet && !bjt {
            // dual MOSFET with suffixed pins (G1 D1 S1 / G2 D2 S2)
            if !pins_named(c, &idx, &["G1"]).is_empty() && !pins_named(c, &idx, &["G2"]).is_empty() {
                let mut devs = Vec::new();
                for k in ["1", "2"] {
                    let gi = pins_named(c, &idx, &[&format!("G{k}")]);
                    let di = pins_named(c, &idx, &[&format!("D{k}")]);
                    let si = pins_named(c, &idx, &[&format!("S{k}")]);
                    if gi.is_empty() || di.is_empty() || si.is_empty() {
                        devs.clear();
                        break;
                    }
                    let ty = if pchannel(f) { "pmos" } else { "nmos" };
                    let anchor = c.pins[gi[0]].sym;
                    devs.push(dev(&format!("{}{}", c.reference, unit_letter(k.parse().unwrap())), ty, Some("power"), &["d", "g", "s"], vec![di, gi, si], anchor, 0.85, format!("dual MOSFET half {k}, pins by name")));
                }
                if !devs.is_empty() {
                    return Outcome::Devices(devs);
                }
            }
            // per-unit dual parts in KiCad are separate symbols units
            let ty = if pchannel(f) { "pmos" } else { "nmos" };
            let jfet = has_any(&f.all, &["jfet", "njf", "pjf", "q_njfet", "q_pjfet"]);
            let ty = if jfet { if has_any(&f.all, &["pjf", "p-channel", "q_pjfet"]) { "pjf" } else { "njf" } } else { ty };
            let small = family(f, &["2n7002", "bss138", "bss84", "2n7000", "bsn20", "dmg1012", "ntr4003"]);
            let variant = if jfet { None } else if small { Some("enh") } else { Some("power") };
            if c.syms.len() > 1 {
                let mut devs = Vec::new();
                for &si in &c.syms {
                    let ui: Vec<usize> = idx.iter().copied().filter(|&i| c.pins[i].sym == si).collect();
                    if let Some(mut d) = roles_dev_f(f, c, &ui, FET, ty, variant, "MOSFET unit") {
                        d.id = format!("{}{}", c.reference, unit_letter(c.pins[ui[0]].unit));
                        devs.push(d);
                    }
                }
                if !devs.is_empty() {
                    return Outcome::Devices(devs);
                }
            }
            if let Some(d) = roles_dev_f(f, c, &idx, FET, ty, variant, if jfet { "JFET" } else if ty == "pmos" { "P-channel MOSFET" } else { "N-channel MOSFET" }) {
                return Outcome::Devices(vec![d]);
            }
        }
        if bjt || (!fet && idx.len() == 3) {
            let ty = if pnp(f) { "pnp" } else { "npn" };
            let digital = has_any(&f.all, &["digital transistor", "pre-biased", "prebias", "dtc", "dta", "mmun", "bias resistor"]) || family(f, &["dtc", "dta", "mmun", "pdtc", "pdta", "rn1", "rn2"]);
            let variant = if digital && crate::symbols::known_variant(ty, "prebias") { Some("prebias") } else if darlington(f) { Some("darlington") } else { None };
            if c.syms.len() > 1 {
                let mut devs = Vec::new();
                for &si in &c.syms {
                    let ui: Vec<usize> = idx.iter().copied().filter(|&i| c.pins[i].sym == si).collect();
                    if let Some(mut d) = roles_dev_f(f, c, &ui, BJT, ty, variant, "BJT unit") {
                        d.id = format!("{}{}", c.reference, unit_letter(c.pins[ui[0]].unit));
                        devs.push(d);
                    }
                }
                if !devs.is_empty() {
                    return Outcome::Devices(devs);
                }
            }
            if let Some(d) = roles_dev_f(f, c, &idx, BJT, ty, variant, if ty == "pnp" { "PNP transistor" } else { "NPN transistor" }) {
                return Outcome::Devices(vec![d]);
            }
        }
        if !pins_named(c, &idx, &["G"]).is_empty() && !pins_named(c, &idx, &["C"]).is_empty() && !pins_named(c, &idx, &["E"]).is_empty() {
            if let Some(d) = roles_dev(c, &idx, IGBT, "igbt", None, "IGBT") {
                return Outcome::Devices(vec![d]);
            }
        }
    }

    // analog / power ICs -------------------------------------------------------------------------------------
    let comparator = has_any(&f.all, &["comparator", "比较器"]) || family(f, &["lm393", "lm339", "lm311", "lm2903", "lm2901", "tlv3201", "tlv7031", "lmv331", "lmv393", "max9", "adcmp"]);
    let opamp_like = has_any(&f.all, &["amplifier_operational", "operational amplifier", "op-amp", "opamp", "op amp", "运放", "运算放大"])
        || family(f, &["lm358", "lm324", "lm741", "ua741", "tl07", "tl08", "ne5532", "opa", "lmv3", "tlv9", "tlv2", "tlv4", "mcp60", "mcp61", "ad86", "ad85", "ada48", "lt16", "lt60", "lm2904", "lm2902", "lm833", "rc4558", "njm", "sgm8", "gs8", "tsv9", "ts91", "lmx", "rs62", "rs72"]);
    if comparator || opamp_like {
        let has_inputs = !pins_named(c, &idx, IN_P).is_empty() || c.pins.iter().any(|p| p.norm.contains("IN") && (p.norm.contains('+') || p.norm.ends_with("INP")));
        if has_inputs {
            if let Some(devs) = opamps(f, c, comparator && !opamp_like || comparator && has_any(&f.all, &["comparator"])) {
                return Outcome::Devices(devs);
            }
        }
    }
    if family(f, &["ne555", "lm555", "na555", "tlc555", "icm7555", "lmc555", "sa555", "se555", "nE555"]) || (has_any(&f.all, &["timer:", "555"]) && idx.len() == 8 && !family(f, &["ne556", "lm556"])) {
        let roles = [
            r("GND", &["GND", "VSS"], &["1"]),
            r("TRIG", &["TR", "TRIG", "TRIGGER", "~{TR}", "TRG"], &["2"]),
            r("OUT", &["Q", "OUT", "OUTPUT", "O"], &["3"]),
            r("RESET", &["R", "RESET", "~{R}", "RST", "~R"], &["4"]),
            r("CTRL", &["CV", "CTRL", "CONT", "CONTROL", "VC"], &["5"]),
            r("THR", &["THR", "THRES", "THRESHOLD", "TH"], &["6"]),
            r("DIS", &["DIS", "DISCH", "DISCHARGE", "DC"], &["7"]),
            r("VCC", &["VCC", "VDD", "V+", "VS"], &["8"]),
        ];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "timer555", None, "555 timer") {
            if family(f, &["tlc555", "icm7555", "lmc555"]) {
                d.p.insert("family".into(), json!("cmos"));
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if is_ldo(f) {
        if let Some(d) = ldo_dev(f, c) {
            return Outcome::Devices(vec![d]);
        }
    }
    if family(f, &["tl431", "tlv431", "atl431", "az431", "lmv431", "ka431", "ap431", "cj431", "ht431", "tl432", "az432"]) || has_any(&f.all, &["shunt regulator", "shunt reference"]) && idx.len() >= 3 {
        let roles = [r("cathode", &["K", "CATHODE", "C"], &[]), r("anode", &["A", "ANODE"], &[]), r("ref", &["REF", "R", "FB"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "vref", Some("shunt"), "shunt reference (TL431)") {
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["optocoupler", "opto", "photocoupler", "光耦"]) || family(f, &["pc817", "el357", "ltv817", "tlp", "4n2", "4n3", "moc30", "hcpl", "6n13", "ps2501", "el817", "fod817", "ltv357", "el3h", "el1018", "ltv217", "ltv247", "kl817", "tlp181", "tlp291"]) {
        let roles = [r("anode", &["A", "ANODE", "AN", "1", "A1"], &["1"]), r("cathode", &["K", "C", "CATHODE", "CAT", "KA", "2"], &["2"]), r("collector", &["C", "COLLECTOR", "COL", "4"], &["4"]), r("emitter", &["E", "EMITTER", "EM", "EMI", "3"], &["3"])];
        if idx.len() == 4 {
            if let Some(d) = roles_dev(c, &idx, &roles, "opto", Some("transistor"), "optocoupler (PC817 pin order)") {
                return Outcome::Devices(vec![d]);
            }
        }
    }
    if (pre == "K" || has_any(&f.lib, &["relay:"]) || has_any(&f.all, &["relay", "继电器"])) && !has_any(&f.all, &["solid state", "solidstate", "ssr", "relay_solidstate"]) {
        if let Some(d) = relay_dev(c, &idx) {
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["relay_solidstate", "solid state relay", "photomos", "cpc1", "aqy", "g3vm"]) && idx.len() == 4 {
        let roles = [r("in+", &["A", "ANODE", "+", "1", "LED+"], &["1"]), r("in−", &["K", "C", "CATHODE", "-", "2", "LED-"], &["2"]), r("out1", &["D", "D1", "LOAD", "4", "S1", "OUT1"], &["4"]), r("out2", &["S", "D2", "3", "S2", "OUT2"], &["3"])];
        if let Some(d) = roles_dev(c, &idx, &roles, "ssr", Some("photomos"), "solid-state relay") {
            return Outcome::Devices(vec![d]);
        }
    }
    if gates_possible(f) {
        if let Some(devs) = gates(f, c) {
            return Outcome::Devices(devs);
        }
    }
    if family(f, &["sn74lvc1t45", "74lvc1t45"]) {
        let roles = [r("VCCA", &["VCCA"], &["1"]), r("GND", &["GND"], &["2"]), r("A", &["A"], &["3"]), r("B", &["B"], &["4"]), r("DIR", &["DIR"], &["5"]), r("VCCB", &["VCCB"], &["6"])];
        if let Some(d) = roles_dev(c, &idx, &roles, "lvlshift", Some("1t45"), "level translator 1T45") {
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["can transceiver", "interface_can", "can bus"]) || family(f, &["tja10", "tja14", "mcp25", "sn65hvd23", "tcan", "mcp2542", "iso1050"]) {
        let roles = [r("TXD", &["TXD", "D", "TX"], &[]), r("GND", &["GND", "VSS"], &[]), r("VCC", &["VCC", "VDD"], &[]), r("RXD", &["RXD", "R", "RX"], &[]), o("VREF", &["VREF", "VIO", "SPLIT"], &[]), r("CANL", &["CANL"], &[]), r("CANH", &["CANH"], &[]), o("S", &["S", "STBY", "RS", "SILENT", "STB"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "can", Some("5v"), "CAN transceiver") {
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["rs485", "rs-485", "rs422"]) || family(f, &["max485", "max3485", "sp3485", "sp485", "thvd", "sn75176", "max13487", "isl3"]) {
        let roles = [r("RO", &["RO", "R"], &[]), r("nRE", &["~{RE}", "RE", "/RE", "RE#", "NRE"], &[]), r("DE", &["DE"], &[]), r("DI", &["DI", "D"], &[]), r("GND", &["GND"], &[]), r("A", &["A"], &[]), r("B", &["B"], &[]), r("VCC", &["VCC", "VDD"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "rs485", None, "RS-485 transceiver") {
            return Outcome::Devices(vec![d]);
        }
    }
    if family(f, &["ina18", "ina19", "ina21", "ina24", "ina28", "max4080", "max4081", "ina186", "ina199", "ina139"]) || has_any(&f.all, &["current sense amp", "current-sense amp", "current shunt monitor"]) {
        let roles = [r("IN+", &["IN+", "+IN", "INP", "VIN+"], &[]), r("IN−", &["IN-", "-IN", "INN", "VIN-"], &[]), r("OUT", &["OUT", "VOUT"], &[]), r("VS", &["VS", "V+", "VCC", "VDD"], &[]), r("GND", &["GND"], &[]), o("REF1", &["REF1", "REF"], &[]), o("REF2", &["REF2"], &[])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "csa", Some("hs"), "current-sense amplifier") {
            if d.map[6].is_empty() && d.map[5].is_empty() {
                d.variant = Some("uni".into());
                d.names.truncate(5);
                d.map.truncate(5);
            } else if d.map[6].is_empty() {
                d.variant = Some("bidir".into());
                d.names.truncate(6);
                d.map.truncate(6);
                d.names[5] = "REF".into();
            }
            if let Some(g) = csa_gain(f) {
                d.p.insert("gain".into(), json!(g));
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["load switch", "load_switch", "power switch", "high-side switch", "power distribution switch"]) || family(f, &["tps229", "tps2051", "ap2151", "ap22", "mt9700", "sy6280", "tps2553", "aw3390", "slg59", "ap2191", "rt9742"]) {
        let roles = [r("VIN", &["VIN", "IN", "VBUS"], &[]), r("VOUT", &["VOUT", "OUT"], &[]), r("ON", &["ON", "EN", "~EN", "CE", "~{EN}", "EN#"], &[]), r("GND", &["GND"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "loadsw", Some("loadsw"), "load switch") {
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["regulator_switching", "buck", "step-down", "step down", "降压"]) && !has_any(&f.all, &["boost"]) {
        let roles = [r("VIN", &["VIN", "IN", "PVIN", "VCC"], &[]), r("SW", &["SW", "LX", "PH", "SW1"], &[]), r("GND", &["GND", "PGND", "AGND", "EP"], &[]), r("FB", &["FB", "VFB", "VOUT/FB"], &[]), r("EN", &["EN", "RUN", "SHDN", "EN/SYNC", "CE"], &[]), o("BST", &["BST", "BOOT", "CB", "BS", "CBOOT"], &[]), o("PG", &["PG", "PGOOD", "POK"], &[])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "buckic", Some("sync"), "buck converter IC") {
            if d.map[6].is_empty() {
                d.variant = Some("async".into());
                d.names.truncate(6);
                d.map.truncate(6);
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["boost", "step-up", "升压"]) || family(f, &["mt3608", "sx1308", "xl6009", "tps6102", "tps6103"]) {
        let roles = [r("SW", &["SW", "LX"], &[]), r("GND", &["GND", "PGND"], &[]), r("FB", &["FB"], &[]), r("EN", &["EN", "SHDN", "CE"], &[]), r("VIN", &["VIN", "IN"], &[]), o("VOUT", &["VOUT", "OUT"], &[])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "boostic", Some("sync"), "boost converter IC") {
            if d.map[5].is_empty() {
                d.variant = Some("async".into());
                d.names.truncate(5);
                d.map.truncate(5);
            }
            return Outcome::Devices(vec![d]);
        }
    }
    if has_any(&f.all, &["esd", "tvs array", "rclamp", "usblc6", "prtr5v", "srv05", "tpd4", "esd protection"]) && idx.len() >= 3 {
        if let Some(d) = esd_dev(c, &idx) {
            return Outcome::Devices(vec![d]);
        }
    }

    // ideal-diode style 3-pin parts named VI+/VO- (WCH CH213K): a Schottky between them
    if family(f, &["ch213"]) {
        let roles = [r("anode", &["VI+", "VIN", "IN", "A"], &[]), r("cathode", &["VO-", "VOUT", "OUT", "K"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "diode", Some("schottky"), "ideal diode IC as a Schottky (VI+ -> VO-)") {
            return Outcome::Devices(vec![d]);
        }
    }
    // dual-line TVS / CAN ESD in SOT-23: 1, 2 lines, 3 common
    if family(f, &["pesd2can", "pesd1can", "sm712", "psm712", "mmbz", "nup2105", "pesd2usb", "bav756"]) && idx.len() == 3 {
        if let Some(d) = by_numbers(c, "esd", Some("2ch"), &[("io1", &["1"]), ("io2", &["2"]), ("gnd", &["3"])], "dual-line TVS (SOT-23: 1, 2 lines, 3 common)", 0.8) {
            if d.map.iter().all(|m| !m.is_empty()) {
                return Outcome::Devices(vec![d]);
            }
        }
    }
    // half-bridge gate drivers by pin names
    if !pins_named(c, &idx, &["HIN", "HI", "IN_H"]).is_empty() && !pins_named(c, &idx, &["HO"]).is_empty() && !pins_named(c, &idx, &["LO"]).is_empty() {
        let roles = [r("HIN", &["HIN", "HI", "IN_H"], &[]), r("LIN", &["LIN", "LI", "LIN#", "~LIN", "IN_L"], &[]), r("VDD", &["VCC", "VDD"], &[]), r("GND", &["VSS", "GND", "COM"], &[]), r("HO", &["HO"], &[]), r("HS", &["VS", "HS", "SW"], &[]), r("LO", &["LO"], &[]), r("VB", &["VB", "HB", "BOOT"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "gatedrv", Some("half_bridge"), "half-bridge gate driver") {
            return Outcome::Devices(vec![d]);
        }
    }
    // two pins and a value with a unit: the unit decides (EasyEDA often uses U for everything)
    if two_pin {
        let v = f.value.trim().to_lowercase();
        let unit_kind = if v.ends_with("uh") || v.ends_with("nh") || v.ends_with("mh") || v.ends_with("\u{b5}h") {
            Some(("ind", Kind::Ind, "l"))
        } else if v.ends_with("uf") || v.ends_with("nf") || v.ends_with("pf") || v.ends_with("\u{b5}f") || v.ends_with("mf") {
            Some(("cap", Kind::Cap, "c"))
        } else if v.ends_with('\u{3c9}') || v.ends_with("ohm") {
            Some(("res", Kind::Res, "r"))
        } else {
            None
        };
        if let Some((ty, kind, key)) = unit_kind {
            if let Some(mut d) = roles_dev(c, &idx, TWO, ty, None, &format!("two pins with value '{}'", f.value)) {
                num_param(&mut d.p, key, values::parse(&f.value, kind));
                d.confidence = d.confidence.min(0.8);
                return Outcome::Devices(vec![d]);
            }
        }
    }

    // switches --------------------------------------------------------------------------------------------
    if pre == "SW" || pre == "S" || pre == "K" || pre == "BTN" || has_any(&f.lib, &["switch:"]) || has_any(&f.all, &["switch", "开关", "button", "tact"]) {
        if let Some(d) = switch_dev(ctx, f, c, &idx) {
            return Outcome::Devices(vec![d]);
        }
    }

    // connectors -----------------------------------------------------------------------------------------
    let conn_name = {
        let n = format!("{} {}", f.name, f.value.to_ascii_lowercase());
        has_any(&n, &["hx", "xh", "ph2", "ph-", "jst", "pin header", "pinheader", "hdr", "kf2", "kf3", "dc-005", "terminal", "socket", "-2p", "-3p", "-4p", "-5p", "-6p", "2.54-", "1.25-", "zh1.5", "sh1.0", "gh1.25", "molex", "usb", "type-c", "fpc", "ffc"])
    };
    if matches!(pre, "J" | "P" | "CN" | "CON" | "X" | "USB" | "RJ" | "SMA" | "H" | "JST") || conn_name || has_any(&f.lib, &["connector"]) || has_any(&f.all, &["connector", "header", "连接器", "座子", "插座", "排针"]) {
        if let Some(d) = conn_dev(ir, f, c) {
            return Outcome::Devices(vec![d]);
        }
    }

    // (d) generic pin-name heuristics for small parts with clear pins ---------------------------------------
    if two_pin {
        if let Some(d) = roles_dev_f(f, c, &idx, D_ROLES, "diode", Some("rectifier"), "two pins named A / K") {
            if d.confidence >= 0.9 {
                return Outcome::Devices(vec![d]);
            }
        }
    }
    if idx.len() == 3 {
        if let Some(d) = roles_dev_f(f, c, &idx, BJT, "npn", None, "pins named B / C / E") {
            if d.confidence >= 0.9 {
                let mut d = d;
                if pnp(f) {
                    d.ty = "pnp".into();
                }
                return Outcome::Devices(vec![d]);
            }
        }
        if let Some(d) = roles_dev_f(f, c, &idx, FET, "nmos", Some("power"), "pins named G / D / S") {
            if d.confidence >= 0.9 {
                let mut d = d;
                if pchannel(f) {
                    d.ty = "pmos".into();
                }
                return Outcome::Devices(vec![d]);
            }
        }
    }

    if let Some(devs) = verify_row {
        return Outcome::Devices(devs);
    }

    // vendor subcircuit model in the project: subckt with the model
    if let Some(o) = vendor_subckt(ir, c, f, &model, &sim_pin_map) {
        return o;
    }

    let title = if f.value.is_empty() || f.value == "~" { s.lib_id.rsplit(':').next().unwrap_or("X").to_string() } else { f.value.clone() };
    // unmatched: generic box (per unit for big multi-unit symbols, so the drawing stays where it was)
    let reason = format!("{} '{}' ({}) not recognised", c.reference, if f.value.is_empty() { s.lib_id.clone() } else { f.value.clone() }, s.lib_id);
    if c.syms.len() > 1 {
        // one box per placed unit, so each stays where it is drawn (units may sit on different sheets)
        let mut devs = Vec::new();
        for &si in &c.syms {
            let mut d = box_dev(ir, c, "subckt", &title, Some(si));
            if d.names.is_empty() {
                continue;
            }
            d.id = format!("{}{}", c.reference, unit_letter(ir.syms[si].unit));
            devs.push(d);
        }
        if let Some(first) = devs.first().cloned() {
            if devs.len() == 1 {
                return Outcome::Unmatched(first, reason);
            }
            return Outcome::UnmatchedUnits(devs, reason);
        }
    }
    let d = box_dev(ir, c, "subckt", &title, None);
    Outcome::Unmatched(d, reason)
}

fn gates_possible(f: &Feat) -> bool {
    logic_function(f).is_some()
}

fn csa_gain(f: &Feat) -> Option<f64> {
    let u = format!("{} {}", f.value, f.mpn).to_ascii_uppercase();
    for (k, g) in [("INA240A1", 20.0), ("INA240A2", 50.0), ("INA240A3", 100.0), ("INA240A4", 200.0), ("INA180A1", 20.0), ("INA180A2", 50.0), ("INA180A3", 100.0), ("INA180A4", 200.0), ("INA181A1", 20.0), ("INA181A2", 50.0), ("INA181A3", 100.0), ("INA181A4", 200.0), ("INA199A1", 50.0), ("INA199A2", 100.0), ("INA199A3", 200.0), ("INA186A1", 25.0), ("INA186A2", 50.0), ("INA186A3", 100.0)] {
        if u.contains(k) {
            return Some(g);
        }
    }
    None
}

fn freq_in(s: &str) -> Option<f64> {
    let low = s.to_ascii_lowercase();
    for (unit, m) in [("mhz", 1e6), ("khz", 1e3), ("hz", 1.0)] {
        if let Some(pos) = low.find(unit) {
            let num: String = low[..pos].chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>().chars().rev().collect();
            if let Ok(v) = num.parse::<f64>() {
                return Some(v * m);
            }
        }
    }
    None
}

fn zener_voltage(f: &Feat) -> Option<f64> {
    // BZV55B9V1 / MMSZ5231 (5.1 V) / "5V1" / "3.3V"
    let s = format!("{} {}", f.value, f.name);
    let u = s.to_ascii_uppercase();
    let b: Vec<char> = u.chars().collect();
    for i in 1..b.len().saturating_sub(1) {
        if b[i] == 'V' && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit() {
            let mut st = i - 1;
            while st > 0 && b[st - 1].is_ascii_digit() {
                st -= 1;
            }
            let a: String = b[st..i].iter().collect();
            let c: String = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).collect();
            return format!("{a}.{c}").parse().ok();
        }
    }
    values::voltage_in(&s)
}

/// Dual diodes in SOT-23 (BAV99, BAT54S/A/C, BAW56, BAV70).
fn diode_pair(f: &Feat, c: &Comp, idx: &[usize]) -> Option<Dev> {
    let a = &f.all;
    if !(has_any(a, &["bav99", "bat54", "baw56", "bav70", "bas40", "bat721", "dual diode", "double diode", "diode_dual", "d_dual"]) || f.prefix == "D") {
        return None;
    }
    let kind = if has_any(a, &["bat54", "bas40", "bat721", "schottky"]) { "schottky" } else { "signal" };
    // by names first: count A / K pins
    let an = pins_named(c, idx, &["A", "ANODE", "A1", "A2"]);
    let kn = pins_named(c, idx, &["K", "CATHODE", "K1", "K2", "C"]);
    let mk = |variant: &str, names: &[&str], map: Vec<Vec<usize>>, conf: f32, rule: &str| -> Dev {
        let mut d = dev(&c.reference, "diode2", Some(variant), names, map, c.syms[0], conf, rule.to_string());
        d.p.insert("kind".into(), json!(kind));
        d
    };
    let num = |n: &str| -> Vec<usize> { idx.iter().copied().filter(|&i| c.pins[i].number == n).collect() };
    let fam = |k: &str| has_any(&f.name, &[k]) || has_any(&f.value.to_ascii_lowercase(), &[k]) || has_any(&f.mpn.to_ascii_lowercase(), &[k]);
    // part-number pinouts (SOT-23: 1, 2 = ends, 3 = common)
    if fam("bav99") || fam("bat54s") || fam("bas40-04") {
        return Some(mk("series", &["a", "mid", "k"], vec![num("1"), num("3"), num("2")], 0.85, "series dual diode (SOT-23: 1 = anode, 3 = middle, 2 = cathode)"));
    }
    if fam("bat54c") || fam("bav70") || fam("bas40-05") {
        return Some(mk("cc", &["a1", "a2", "k"], vec![num("1"), num("2"), num("3")], 0.85, "common-cathode dual diode (SOT-23: 3 = cathode)"));
    }
    if fam("bat54a") || fam("baw56") || fam("bas40-06") {
        // names may disagree with the datasheet in vendor libraries: trust the names when they are consistent
        if an.len() == 2 && kn.len() == 1 {
            return Some(mk("cc", &["a1", "a2", "k"], vec![vec![an[0]], vec![an[1]], kn.clone()], 0.7, "dual diode, two pins named A and one K in the symbol (common cathode by its pin names)"));
        }
        return Some(mk("ca", &["k1", "k2", "a"], vec![num("1"), num("2"), num("3")], 0.85, "common-anode dual diode (SOT-23: 3 = anode)"));
    }
    if an.len() == 2 && kn.len() == 1 {
        return Some(mk("cc", &["a1", "a2", "k"], vec![vec![an[0]], vec![an[1]], kn], 0.85, "dual diode by pin names (2 A, 1 K)"));
    }
    if kn.len() == 2 && an.len() == 1 {
        return Some(mk("ca", &["k1", "k2", "a"], vec![vec![kn[0]], vec![kn[1]], an], 0.85, "dual diode by pin names (2 K, 1 A)"));
    }
    None
}

fn esd_dev(c: &Comp, idx: &[usize]) -> Option<Dev> {
    let ios: Vec<usize> = idx.iter().copied().filter(|&i| {
        let n = &c.pins[i].norm;
        n.starts_with("IO") || n.starts_with("I/O") || n.starts_with("CH") || n == "IN" || n == "LINE" || n.starts_with("L") && n.len() <= 3 && n[1..].chars().all(|c| c.is_ascii_digit())
    }).collect();
    let gnd = pins_named(c, idx, &["GND", "VN", "VSS", "-"]);
    let vbus = pins_named(c, idx, &["VBUS", "VCC", "VP", "VDD", "+"]);
    if gnd.is_empty() || ios.is_empty() {
        return None;
    }
    // collapse IO pins with the same name stem (IO1 on pins 1 and 10)
    let mut uniq: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &i in &ios {
        uniq.entry(c.pins[i].norm.clone()).or_default().push(i);
    }
    let mut chans: Vec<Vec<usize>> = uniq.into_values().collect();
    if chans.len() == 1 && chans[0].len() > 1 {
        // every line pin carries the same name ("IN" x4): each pin is its own channel
        chans = chans[0].iter().map(|&i| vec![i]).collect();
    }
    let n = chans.len();
    let (variant, mut names): (&str, Vec<String>) = match (n, vbus.is_empty()) {
        (1, _) => ("1ch", vec!["io".into()]),
        (2, true) => ("2ch", vec!["io1".into(), "io2".into()]),
        (2, false) => ("2ch_vbus", vec!["io1".into(), "io2".into(), "vbus".into()]),
        (4, true) => ("4ch", (1..=4).map(|k| format!("io{k}")).collect()),
        (4, false) => ("4ch_vbus", (1..=4).map(|k| format!("io{k}")).chain(std::iter::once("vbus".to_string())).collect()),
        _ => return None,
    };
    let mut map: Vec<Vec<usize>> = chans;
    if !vbus.is_empty() && variant.ends_with("vbus") {
        map.push(vbus);
    }
    names.push("gnd".into());
    map.push(gnd);
    let nm: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    Some(dev(&c.reference, "esd", Some(variant), &nm, map, c.syms[0], 0.85, "ESD / TVS array, pins by name".into()))
}

fn relay_dev(c: &Comp, _active: &[usize]) -> Option<Dev> {
    // NC means "normally closed" here, not "no connect": use every pin
    let all = all_idx(c);
    let idx = &all[..];
    let coil_p = pins_named(c, idx, &["A1", "COIL+", "COIL1", "+", "COIL_A", "A", "1"]);
    let coil_n = pins_named(c, idx, &["A2", "COIL-", "COIL2", "-", "COIL_B", "B", "2", "16"]);
    let com = pins_named(c, idx, &["COM", "C", "11", "COM1", "P", "COMMON"]);
    let no = pins_named(c, idx, &["NO", "14", "NO1", "N.O."]);
    let nc = pins_named(c, idx, &["NC", "12", "NC1", "N.C."]);
    if coil_p.len() != 1 || coil_n.len() != 1 || com.is_empty() {
        return None;
    }
    let (variant, names, map): (&str, Vec<&str>, Vec<Vec<usize>>) = match (no.is_empty(), nc.is_empty()) {
        (false, false) => ("spdt", vec!["coil+", "coil−", "com", "no", "nc"], vec![coil_p, coil_n, com, no, nc]),
        (false, true) => ("spst_no", vec!["coil+", "coil−", "com", "no"], vec![coil_p, coil_n, com, no]),
        (true, false) => ("spst_nc", vec!["coil+", "coil−", "com", "nc"], vec![coil_p, coil_n, com, nc]),
        _ => return None,
    };
    Some(dev(&c.reference, "relay", Some(variant), &names, map, c.syms[0], 0.8, "relay, pins by name".into()))
}

fn switch_dev(ctx: &MatchCtx, f: &Feat, c: &Comp, idx: &[usize]) -> Option<Dev> {
    let n = idx.len();
    let name = f.name.as_str();
    let push = has_any(&f.all, &["push", "tact", "button", "轻触", "按键", "sw_push", "momentary"]);
    if n == 2 {
        let v = if push { "push_no" } else { "spst" };
        return by_numbers(c, "sw", Some(v), &[("com", &["1"]), ("a", &["2"])], if push { "push button" } else { "switch" }, 0.9)
            .filter(|d| d.map.iter().all(|m| !m.is_empty()))
            .or_else(|| {
                let m: Vec<Vec<usize>> = idx.iter().map(|&i| vec![i]).collect();
                Some(dev(&c.reference, "sw", Some(v), &["com", "a"], m, c.syms[0], 0.8, "two-pin switch".into()))
            });
    }
    if n == 3 && (has_any(name, &["spdt", "sw_spdt", "toggle", "slide"]) || !push) {
        // KiCad SW_SPDT: pins 1 (A), 2 (B = common), 3 (C)
        let roles = [r("com", &["2", "B", "COM", "C", "COMMON"], &["2"]), r("a", &["1", "A", "NO"], &["1"]), r("b", &["3", "C", "NC"], &["3"])];
        if let Some(d) = roles_dev(c, idx, &roles, "sw", Some(if has_any(name, &["slide"]) { "slide" } else { "spdt" }), "SPDT switch (KiCad: pin 2 = common)") {
            return Some(d);
        }
    }
    if n == 4 && push {
        // 4-pin tactile: pins on the same net are internally joined pairs
        let nets = ctx.nets_of(c, idx);
        if nets.len() == 2 {
            let ga: Vec<usize> = idx.iter().copied().filter(|&i| ctx.nl.pin_net[c.pins[i].sym][c.pins[i].pin] == nets[0]).collect();
            let gb: Vec<usize> = idx.iter().copied().filter(|&i| ctx.nl.pin_net[c.pins[i].sym][c.pins[i].pin] == nets[1]).collect();
            return Some(dev(&c.reference, "sw", Some("push_no"), &["com", "a"], vec![ga, gb], c.syms[0], 0.85, "4-pin tactile switch, pins paired by their nets".into()));
        }
        let roles = [r("a1", &["1"], &["1"]), r("a2", &["2"], &["2"]), r("b1", &["3"], &["3"]), r("b2", &["4"], &["4"])];
        if let Some(mut d) = roles_dev(c, idx, &roles, "sw", Some("tact4"), "4-pin tactile switch (1-2 and 3-4 joined)") {
            d.confidence = 0.6;
            return Some(d);
        }
    }
    let dip = has_any(&f.all, &["dip", "拨码", "sw_dip", "dsw"]) || name.contains("dip");
    if dip && n % 2 == 0 && (2..=20).contains(&n) {
        let k = n / 2;
        let variant = format!("dip{k}");
        if !crate::symbols::known_variant("sw", &variant) {
            return None;
        }
        let mut names = Vec::new();
        let mut map = Vec::new();
        for j in 1..=k {
            names.push(format!("com{j}"));
            names.push(format!("a{j}"));
            let a = j.to_string();
            let b = (2 * k + 1 - j).to_string();
            map.push(idx.iter().copied().filter(|&i| c.pins[i].number == a || c.pins[i].norm == format!("PIN{a}")).take(1).collect());
            map.push(idx.iter().copied().filter(|&i| c.pins[i].number == b || c.pins[i].norm == format!("PIN{b}")).take(1).collect());
        }
        let nm: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        return Some(dev(&c.reference, "sw", Some(&variant), &nm, map, c.syms[0], 0.8, format!("DIP switch x{k} (switch j: pin j to pin {})", 2 * k + 1)));
    }
    None
}

fn conn_dev(ir: &Ir, _f: &Feat, c: &Comp) -> Option<Dev> {
    let idx = all_idx(c);
    let n = idx.len();
    let names: HashSet<&str> = idx.iter().map(|&i| c.pins[i].norm.as_str()).collect();
    if names.contains("CC1") && names.contains("CC2") && (names.contains("VBUS") || names.contains("D+") || names.contains("DP1") || names.contains("A4")) {
        let roles = [r("VBUS", &["VBUS"], &[]), r("GND", &["GND"], &[]), r("CC1", &["CC1"], &[]), r("CC2", &["CC2"], &[]), o("D+", &["D+", "DP1", "DP", "DP2"], &[]), o("D-", &["D-", "DN1", "DN", "DN2"], &[]), o("SBU1", &["SBU1"], &[]), o("SBU2", &["SBU2"], &[]), o("SHIELD", &["SHIELD", "SH", "EH", "SHELL"], &[])];
        if let Some(mut d) = roles_dev(c, &idx, &roles, "conn", Some("usb_c"), "USB-C receptacle") {
            d.confidence = 0.85;
            return Some(d);
        }
    }
    if names.contains("VBUS") && (names.contains("D+") || names.contains("DP")) && names.contains("ID") {
        let roles = [r("VBUS", &["VBUS"], &[]), r("D-", &["D-", "DM", "DN"], &[]), r("D+", &["D+", "DP"], &[]), o("ID", &["ID"], &[]), r("GND", &["GND"], &[]), o("SHIELD", &["SHIELD", "SH"], &[])];
        if let Some(d) = roles_dev(c, &idx, &roles, "conn", Some("usb_micro"), "micro-USB") {
            return Some(d);
        }
    }
    // numbered headers: pins 1..n (2xN when the symbol has two columns of pins)
    let nums: Vec<usize> = idx.iter().filter_map(|&i| c.pins[i].number.parse::<usize>().ok()).collect();
    let mut sorted = nums.clone();
    sorted.sort();
    let contiguous = sorted.len() == n && sorted.iter().enumerate().all(|(k, &v)| v == k + 1);
    // our 1xN / 2xN layouts only fit a source drawn the same way: one row in pin order, or two facing rows with
    // odd pins on one side and even on the other; anything else keeps the source shape as a pass-through box
    let geom_fits = {
        let sp = |i: usize| &ir.syms[c.pins[i].sym].pins[c.pins[i].pin];
        let num = |i: usize| c.pins[i].number.parse::<i64>().unwrap_or(0);
        let mut by_num: Vec<usize> = idx.clone();
        by_num.sort_by_key(|&i| num(i));
        let sides: HashSet<char> = idx.iter().map(|&i| sp(i).side).collect();
        let along = |i: usize| -> i64 {
            let s = sp(i);
            if s.side == 'l' || s.side == 'r' {
                s.at.1
            } else {
                s.at.0
            }
        };
        let monotonic = |v: &[usize]| v.windows(2).all(|w| along(w[1]) > along(w[0])) || v.windows(2).all(|w| along(w[1]) < along(w[0]));
        if sides.len() == 1 {
            monotonic(&by_num)
        } else if sides.len() == 2 && n % 2 == 0 {
            let odd: Vec<usize> = by_num.iter().copied().filter(|&i| num(i) % 2 == 1).collect();
            let even: Vec<usize> = by_num.iter().copied().filter(|&i| num(i) % 2 == 0).collect();
            let s_odd: HashSet<char> = odd.iter().map(|&i| sp(i).side).collect();
            let s_even: HashSet<char> = even.iter().map(|&i| sp(i).side).collect();
            s_odd.len() == 1 && s_even.len() == 1 && s_odd != s_even && monotonic(&odd) && monotonic(&even)
        } else {
            false
        }
    };
    if contiguous && (1..=40).contains(&n) && geom_fits {
        let sides: HashSet<char> = idx.iter().map(|&i| ir.syms[c.pins[i].sym].pins[c.pins[i].pin].side).collect();
        let two_rows = sides.len() == 2 && n % 2 == 0;
        let (variant, cnt) = if two_rows && n / 2 <= 40 { ("2xN", n / 2) } else { ("1xN", n) };
        let mut names = Vec::new();
        let mut map = Vec::new();
        for k in 1..=n {
            names.push(k.to_string());
            map.push(idx.iter().copied().filter(|&i| c.pins[i].number == k.to_string()).collect());
        }
        let nm: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let mut d = dev(&c.reference, "conn", Some(variant), &nm, map, c.syms[0], 0.95, format!("connector {variant}, pins by number"));
        d.p.insert("n".into(), json!(cnt));
        d.p.insert("title".into(), json!(c.reference.chars().take(10).collect::<String>()));
        return Some(d);
    }
    // anything else: a placeholder chip with the source pin names
    let mut d = box_dev(ir, c, "chip", &c.reference, None);
    d.confidence = 0.8;
    d.rule = "connector with named pins: pass-through box".into();
    Some(d)
}

/// Everything matched, in source order.
pub fn match_all(ir: &Ir, nl: &Netlist) -> Vec<Matched> {
    let ctx = MatchCtx { ir, nl };
    components(ir).iter().map(|c| match_comp(&ctx, c)).collect()
}

/// Per-type counts for the report.
pub fn summary(ms: &[Matched]) -> HashMap<String, usize> {
    let mut h = HashMap::new();
    for m in ms {
        match &m.outcome {
            Outcome::Devices(d) => {
                for x in d {
                    *h.entry(x.ty.clone()).or_insert(0) += 1;
                }
            }
            Outcome::Unmatched(..) | Outcome::UnmatchedUnits(..) => *h.entry("unmatched".into()).or_insert(0) += 1,
            Outcome::Skip(_) => *h.entry("skipped".into()).or_insert(0) += 1,
        }
    }
    h
}

// ------------------------------------------------------------------------------------------------ package tables

fn pkg_values<'a>(f: &'a Feat) -> Vec<&'a str> {
    let mut v = vec![f.value.as_str(), f.mpn.as_str()];
    if let Some(x) = field(f.s, &["LCSC Part Name", "Supplier Part Name", "Manufacturer Part"]) {
        v.push(x);
    }
    v.push(f.s.lib_id.rsplit(':').next().unwrap_or(""));
    v
}

/// Devices from a pinouts.json row. `None` when the row does not fit (unknown layout, names contradict it).
fn apply_row(f: &Feat, c: &Comp, hit: &crate::pinouts::Hit, ty_hint: Option<&str>) -> Option<Vec<Dev>> {
    let row = hit.row;
    let mut ty = row.ty.clone();
    let mut variant = row.variant.clone();
    let mut p = Map::new();
    match ty.as_str() {
        "nmos" | "pmos" | "njf" | "pjf" => {
            let cap = hit.caps.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default();
            ty = if cap == "PMOS" || (cap.is_empty() && pchannel(f)) {
                "pmos".into()
            } else if cap == "NJFET" {
                "njf".into()
            } else if cap == "PJFET" {
                "pjf".into()
            } else {
                "nmos".into()
            };
            if ty == "nmos" || ty == "pmos" {
                let small = family(f, &["2n7002", "bss138", "bss84", "2n7000", "bsn20", "dmg1012", "ntr4003", "bss123"]);
                variant = Some(if small { "enh" } else { "power" }.into());
            }
        }
        "npn" | "pnp" => {
            let cap = hit.caps.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default();
            ty = if cap == "PNP" || (cap != "NPN" && pnp(f)) { "pnp".into() } else { "npn".into() };
        }
        "diode" => {
            if ty_hint == Some("led") {
                ty = "led".into();
                variant = None;
            } else {
                let (v, bi) = diode_variant(f);
                variant = Some(if bi && crate::symbols::known_variant("diode", "tvs_bi") { "tvs_bi".to_string() } else { v.to_string() });
            }
        }
        "opamp" => {
            if has_any(&f.all, &["comparator"]) || family(f, &["lm393", "lm339", "lm2903", "lm2901", "lm311", "tlv3202"]) {
                ty = "comparator".into();
                variant = None;
            }
        }
        "logic" => {
            if c.syms.len() > 1 {
                return None; // multi-unit KiCad symbol: per-unit gates instead
            }
            if let Some(fm) = logic_family(f) {
                p.insert("family".into(), json!(fm));
            }
        }
        "conn" => {
            if variant.as_deref() == Some("1xN") || variant.as_deref() == Some("2xN") {
                let n_cap: Option<usize> = hit.caps.iter().rev().find_map(|s| s.parse().ok());
                let pins = all_idx(c).len();
                let n = if variant.as_deref() == Some("2xN") { n_cap.unwrap_or(pins / 2) } else { n_cap.unwrap_or(pins) };
                if n == 0 || n > 40 {
                    return None;
                }
                p.insert("n".into(), json!(n));
                p.insert("title".into(), json!(c.reference.chars().take(10).collect::<String>()));
            }
        }
        "sw" if variant.as_deref() == Some("dip4") => return None,
        "ldo" => {
            let vset = values::voltage_in(&f.value).or_else(|| values::voltage_in(&f.mpn)).filter(|v| *v > 0.5 && *v < 60.0);
            if let Some(v) = vset {
                p.insert("vset".into(), json!(v));
            }
            if f.value.to_ascii_uppercase().contains("ADJ") && variant.as_deref() == Some("ams1117") {
                variant = Some("adj3".into());
            }
        }
        _ => {}
    }
    let layout = crate::symbols::layout(&ty, variant.as_deref(), &p)?;
    if row.pins.is_empty() {
        return None;
    }
    let idx = all_idx(c);
    let mut assign: Vec<(String, String, usize)> = Vec::new();
    for &i in &idx {
        let num = &c.pins[i].number;
        let expr = row.pins.iter().find(|(k, _)| k == num).or_else(|| row.pins.iter().find(|(k, _)| k == "*")).map(|x| x.1.clone());
        let Some(expr) = expr else { continue };
        let target: Option<(String, String)> = if expr.contains("(left)") {
            None
        } else if expr.starts_with("pin k") {
            let k: usize = num.parse().ok()?;
            layout.names.get(k.wrapping_sub(1)).map(|n| (String::new(), n.clone()))
        } else if let Some(k) = expr.strip_prefix('$') {
            let k: usize = k.parse().ok()?;
            let letters = hit.caps.iter().rev().find(|s| s.len() >= 2 && s.len() <= 4 && s.chars().all(|ch| "BCEGDSbcegds".contains(ch)))?;
            letters.chars().nth(k - 1).map(|ch| (String::new(), ch.to_ascii_lowercase().to_string()))
        } else if expr == "nc" {
            None
        } else if let Some((tag, role)) = expr.split_once(':') {
            Some((tag.to_string(), role.to_string()))
        } else {
            Some((String::new(), expr.clone()))
        };
        if let Some((tag, ours)) = target {
            if layout.names.contains(&ours) {
                assign.push((tag, ours, i));
            }
        }
    }
    if assign.len() < 2 {
        return None;
    }
    // names must not contradict the table (docs/PINOUTS.md: names win)
    for (_, ours, i) in &assign {
        let nm = &c.pins[*i].name;
        if nm.is_empty() || nm == "~" || nm.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        if let Some(rl) = crate::pinouts::role_of(&ty, nm) {
            if &rl != ours {
                return None;
            }
        }
    }
    let mut tags: Vec<String> = assign.iter().map(|a| a.0.clone()).filter(|t| !t.is_empty()).collect();
    tags.sort();
    tags.dedup();
    let conf = if row.verify { 0.7 } else { 0.9 };
    let rule = format!("package table {} ({}), pins by number", row.id, if row.verify { "verify" } else { "high" });
    let mk = |tag: &str| -> Option<Dev> {
        let mut map = vec![Vec::new(); layout.names.len()];
        for (t, ours, i) in &assign {
            if t.is_empty() || t == tag {
                let k = layout.names.iter().position(|n| n == ours)?;
                map[k].push(*i);
            }
        }
        if map.iter().filter(|m| !m.is_empty()).count() < 2 {
            return None;
        }
        let first = map.iter().flatten().next().copied()?;
        let id = if tag.is_empty() { c.reference.clone() } else { format!("{}{}", c.reference, tag) };
        let mut d = Dev { id, ty: ty.clone(), variant: variant.clone(), p: p.clone(), map, names: layout.names.clone(), anchor: c.pins[first].sym, confidence: conf, rule: rule.clone(), warnings: vec![], diags: vec![] };
        if ty == "res" {
            let v = checked_value(f, Kind::Res, &mut d);
            if v.is_none() && is_zero_ohm(&f.value) {
                d.ty = "jumper".into();
                d.variant = Some("link0".into());
                d.rule.push_str("; 0 ohm link");
            } else {
                num_param(&mut d.p, "r", v);
            }
        }
        if ty == "cap" {
            let v = checked_value(f, Kind::Cap, &mut d);
            num_param(&mut d.p, "c", v);
        }
        if ty == "ind" {
            let v = checked_value(f, Kind::Ind, &mut d);
            num_param(&mut d.p, "l", v);
        }
        Some(d)
    };
    let devs: Vec<Dev> = if tags.is_empty() { mk("").into_iter().collect() } else { tags.iter().filter_map(|t| mk(t)).collect() };
    if devs.is_empty() {
        None
    } else {
        Some(devs)
    }
}

/// Table row for this component (strong rows: symbol / value) - and package-only rows when a type is known.
fn pkg_lookup(f: &Feat, c: &Comp, ty_hint: Option<&str>) -> Option<(Vec<Dev>, bool)> {
    let vals = pkg_values(f);
    let units = f.s.unit_count.max(1) as i64;
    let fp = if f.s.footprint.is_empty() { field(f.s, &["Package", "Supplier Footprint"]).unwrap_or("").to_string() } else { f.s.footprint.clone() };
    let hit = crate::pinouts::find(&f.s.lib_id, &vals, &fp, units, ty_hint)?;
    let verify = hit.row.verify;
    apply_row(f, c, &hit, ty_hint).map(|d| (d, verify))
}

#[cfg(test)]
mod ntc_tests {
    use super::ntc_values;

    #[test]
    fn ntc_values_from_vendor_codes_and_plain_values() {
        // MF52B 103F3950-100: 10 kΩ, 1 %, B 3950 (HPM6280Foc, LCSC C394021)
        assert_eq!(ntc_values("MF52B 103F3950-100", ""), (Some(10e3), Some(3950.0)));
        assert_eq!(ntc_values("CMFB103F3950FANT", ""), (Some(10e3), Some(3950.0)));
        assert_eq!(ntc_values("473J4050", ""), (Some(47e3), Some(4050.0)));
        assert_eq!(ntc_values("10k", "device:thermistor_ntc 10k b3950"), (Some(10e3), Some(3950.0)));
        assert_eq!(ntc_values("100k B=4250K", ""), (Some(100e3), Some(4250.0)));
        assert_eq!(ntc_values("10k", "ntc b25/50 3380k"), (Some(10e3), Some(3380.0)));
        // no B anywhere: R25 only (the engine's default B applies)
        assert_eq!(ntc_values("4.7k", "thermistor_ntc"), (Some(4.7e3), None));
    }
}
