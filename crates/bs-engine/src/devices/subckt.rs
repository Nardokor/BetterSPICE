//! `subckt`: generic subcircuit / IC (DEVICES.md "Generic subcircuit / IC").
//!
//! - no `model`: no physics, pins open (each pin sees 1e-12 S to ground so
//!   the matrix stays regular), warning `W_NO_MODEL` "X3 has no model: assign one."
//! - `model` (+ `lib`), no `equiv`: vendor model, runs only in accurate mode
//!   (ngspice); the live engine leaves the pins open and reports a warning
//!   `E_MODEL` naming the part, model and file ("accurate-only").
//! - `equiv` = `{ "type": "pwmctl", "variant": "cmode", "p": {...}, "pins": [0, 1, ...] }`:
//!   behavioural equivalent; `pins[k]` is the subckt pin that feeds pin k of
//!   the equivalent part. Its pin currents are reported on the subckt pins.

use serde_json::Value;

use crate::circuit::Part;
use crate::device::{Device, DigitalValue, G2};
use crate::diag::{codes, Diag};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

pub const W_NO_MODEL: &str = "W_NO_MODEL";

/// `equiv.type` of the generic fallback: a passive loading model of a vendor IC (supply current, input conductances)
/// measured at its operating point. `equiv.p` holds one key per branch, `g<a>_<b>` = conductance in siemens between subckt
/// pins a and b (`g<a>_n`: pin a and circuit ground).
pub const NPORT: &str = "nport";

/// `equiv.type` of a package of several engine parts: `units` lists them, each `{type, variant?, p, pins}` with its own pin map.
/// With `nodes` = k the package has k internal nodes of its own (a network of the vendor's elements, `bspice models equiv`
/// network family): a unit pin `n + j` of an `n`-pin box is internal node j, and `n + k` is the circuit ground (node 0 inside
/// the vendor model).
pub const MULTI: &str = "multi";

/// Internal nodes of a `multi` equivalent (`nodes`, 0 when absent; at most 1000).
pub fn equiv_nodes(p: &Part) -> usize {
    match equiv_json(p) {
        Some(e) if e.get("type").and_then(|v| v.as_str()) == Some(MULTI) => e.get("nodes").and_then(|v| v.as_u64()).map(|k| k.min(1000) as usize).unwrap_or(0),
        _ => 0,
    }
}

/// The branches of a generic N-port equivalent: (pin a, pin b or None for circuit ground, siemens).
pub fn nport_branches(p: &Part) -> Vec<(usize, Option<usize>, f64)> {
    let Some(e) = equiv_value(p) else { return vec![] };
    if e.get("type").and_then(|v| v.as_str()) != Some(NPORT) {
        return vec![];
    }
    let n = p.nets.len();
    let mut out = vec![];
    for (k, v) in e.get("p").and_then(|v| v.as_object()).into_iter().flatten() {
        let Some(rest) = k.strip_prefix('g') else { continue };
        let Some((a, b)) = rest.split_once('_') else { continue };
        let (Ok(a), Some(g)) = (a.parse::<usize>(), v.as_f64()) else { continue };
        let b = if b == "n" { None } else { b.parse::<usize>().ok() };
        if a < n && b.is_none_or(|b| b < n && b != a) && g.is_finite() && g > 0.0 {
            out.push((a, b, g));
        }
    }
    out.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
    out
}

/// Pin-name aliases of a gate driver's pins (TI `HB / HS`, IR `VB / VS`, Microchip `BOOT / SW` ...), per `gatedrv` pin.
const GD_ALIASES: &[(&str, &[&str])] = &[
    ("HIN", &["HIN", "HI", "INH", "IN_H", "HIN+", "PWMH"]),
    ("LIN", &["LIN", "LI", "INL", "IN_L", "LIN+", "PWML"]),
    ("IN", &["IN", "IN+", "INA", "INPUT", "PWM"]),
    ("VDD", &["VDD", "VCC", "VDDA"]),
    ("GND", &["GND", "VSS", "COM", "PGND", "AGND", "0"]),
    ("HO", &["HO", "HG", "HDRV", "DH", "GH", "UG", "TG"]),
    ("HS", &["HS", "VS", "SW", "PH", "LX"]),
    ("LO", &["LO", "LG", "LDRV", "DL", "GL", "BG"]),
    ("VB", &["VB", "HB", "BST", "BOOT", "BOOST", "CB"]),
    ("OUT", &["OUT", "OUTA", "OUTPUT", "DRV", "GATE"]),
    // thyristors, triacs, phototransistor optocouplers
    ("ANODE", &["A", "ANODE", "AN", "LED+", "LEDA"]),
    ("CATHODE", &["K", "CATHODE", "KATHODE", "LED-", "LEDK"]),
    ("TGATE", &["G", "GATE", "GT"]),
    ("MT1", &["MT1", "A1", "T1", "MT_1"]),
    ("MT2", &["MT2", "A2", "T2", "MT_2"]),
    ("COLL", &["C", "COL", "COLL", "COLLECTOR"]),
    ("EMIT", &["E", "EMIT", "EMTR", "EMITTER"]),
    ("BASE", &["B", "BASE"]),
    // three-terminal fixed regulators
    ("RIN", &["IN", "VIN", "VI", "INPUT", "VDD"]),
    ("ROUT", &["OUT", "VOUT", "VO", "OUTPUT"]),
    ("RGND", &["GND", "COM", "VSS", "0"]),
    // current-sense amplifiers (INA180 / INA181 / INA240 class)
    ("CSP", &["INP", "IN+", "VIN+", "+IN"]),
    ("CSN", &["INN", "IN-", "INM", "VIN-", "-IN"]),
    ("CSOUT", &["OUT", "VO", "VOUT"]),
    ("CSVS", &["VS", "VCC", "V+", "VDD"]),
    ("CSGND", &["GND", "VSS"]),
    ("CSREF", &["REF"]),
    ("CSREF1", &["REF1"]),
    ("CSREF2", &["REF2"]),
];

/// The families [`auto_equiv`] knows, tried in order: engine type, variant, the roles in the equivalent part's pin
/// order, and what it says in the live-view note.
const FAMILIES: &[(&str, &str, &[&str], &str)] = &[
    ("gatedrv", "half_bridge", &["HIN", "LIN", "VDD", "GND", "HO", "HS", "LO", "VB"], "half-bridge gate driver"),
    ("gatedrv", "high_boot", &["IN", "VDD", "GND", "HO", "HS", "VB"], "high-side gate driver"),
    ("gatedrv", "low", &["IN", "VDD", "GND", "OUT"], "low-side gate driver"),
    ("opto", "transistor_b", &["ANODE", "CATHODE", "COLL", "EMIT", "BASE"], "phototransistor optocoupler"),
    ("opto", "transistor", &["ANODE", "CATHODE", "COLL", "EMIT"], "phototransistor optocoupler"),
    ("triac", "", &["MT1", "MT2", "TGATE"], "triac"),
    ("scr", "", &["ANODE", "CATHODE", "TGATE"], "thyristor (SCR)"),
    ("reg", "", &["RIN", "ROUT", "RGND"], "fixed linear regulator"),
    ("csa", "hs", &["CSP", "CSN", "CSOUT", "CSVS", "CSGND", "CSREF1", "CSREF2"], "current-sense amplifier"),
    ("csa", "bidir", &["CSP", "CSN", "CSOUT", "CSVS", "CSGND", "CSREF"], "current-sense amplifier"),
    ("csa", "uni", &["CSP", "CSN", "CSOUT", "CSVS", "CSGND"], "current-sense amplifier"),
];

/// The fixed gain of a TI current-sense amplifier from its part name (`INA181A1` 20 V/V, `INA214` 100 V/V), checked
/// against each vendor model in ngspice. None for any other name, so no gain is made up.
pub fn csa_gain(mpn: &str) -> Option<f64> {
    let u: String = mpn.to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let s = u.strip_prefix("INA")?;
    let ends = |r: &str| !r.starts_with(|c: char| c.is_ascii_digit());
    for (n, g) in [("210", 200.0), ("211", 500.0), ("212", 1000.0), ("213", 50.0), ("214", 100.0), ("215", 75.0)] {
        if s.strip_prefix(n).is_some_and(ends) {
            return Some(g);
        }
    }
    const G4: &[f64] = &[20.0, 50.0, 100.0, 200.0];
    const SERIES: &[(&str, &[f64])] = &[
        ("180A", G4),
        ("181A", G4),
        ("185A", G4),
        ("240A", G4),
        ("216A", &[25.0, 50.0, 100.0, 200.0]),
        ("199A", &[50.0, 100.0, 200.0]),
        ("241A", &[10.0, 20.0, 50.0, 100.0, 200.0]),
        ("241B", &[10.0, 20.0, 50.0, 100.0, 200.0]),
        ("280A", &[20.0, 50.0, 100.0, 200.0, 500.0]),
    ];
    for &(pre, gains) in SERIES {
        let Some(r) = s.strip_prefix(pre) else { continue };
        let b = r.as_bytes();
        if b.first().is_some_and(|c| (b'1'..=b'9').contains(c)) && ends(&r[1..]) {
            return gains.get((b[0] - b'1') as usize).copied();
        }
    }
    None
}

/// A vacuum-tube part name (`12AX7`, `6L6GC`, `ECC83`, `EL34`, `KT88`, `300B`): triodes share the SCR's pin names
/// (A G K: anode, grid, cathode) and must not become thyristors.
fn tube_like(mpn: &str) -> bool {
    let u: String = mpn.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let b = u.as_bytes();
    let run = |i: usize, digit: bool| b[i..].iter().take_while(|c| c.is_ascii_digit() == digit).count();
    // 12AX7 / 6L6GC / 6SN7: 1-2 digits, 1-3 letters, 1-3 digits, up to 2 letters
    let (d1, l1) = (run(0, true), if b.is_empty() { 0 } else { run(run(0, true), false) });
    if (1..=2).contains(&d1) && (1..=3).contains(&l1) {
        let d2 = run(d1 + l1, true);
        let tail = b.len() - (d1 + l1 + d2);
        if (1..=3).contains(&d2) && tail <= 2 && b[d1 + l1 + d2..].iter().all(|c| c.is_ascii_alphabetic()) {
            return true;
        }
    }
    // 300B / 2A3 style, European ECC83 / EL34 / PCL86, KT88
    ["ECC", "ECL", "ECF", "EL", "EF", "EC", "EZ", "GZ", "PCL", "PCC", "PL", "KT"].iter().any(|p| u.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit())))
        || (u.len() == 4 && b[..3].iter().all(|c| c.is_ascii_digit()) && b[3].is_ascii_alphabetic())
}

/// Pins a vendor part may have beside the ones a family maps (not connected inside).
fn is_nc(n: &str) -> bool {
    n == "NC" || n == "N.C." || n == "N/C" || n.starts_with("NC") && n[2..].chars().all(|c| c.is_ascii_digit() || c == '_')
}

/// Nominal output voltage from a fixed regulator's part name: `78L05` / `LM7812` (78xx), `LM1117-3.3`, `LP5907_3P8`,
/// `xxx3V3`, `LT1963-1.5`, `LP2985-33` (3.3 V). None for an adjustable or unparsed name, so no output voltage is made up.
pub fn nominal_vout(mpn: &str) -> Option<f64> {
    let u = mpn.to_ascii_uppercase();
    if u.contains("ADJ") {
        return None;
    }
    let b = u.as_bytes();
    // 78xx / 78Lxx / 78Mxx (positive; 79xx is negative and has no live-view equivalent here)
    if let Some(i) = u.find("78") {
        let rest = &u[i + 2..];
        let rest = rest.strip_prefix('L').or_else(|| rest.strip_prefix('M')).unwrap_or(rest);
        let d: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if d.len() == 2 && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let v: f64 = d.parse().ok()?;
            // 78L33 / 78M33 / 7833 are the 3.3 V parts (TI uA78M33, ST L78L33 datasheets): no 78xx makes 33 V (HJ5)
            if v == 33.0 {
                return Some(3.3);
            }
            if (2.0..=40.0).contains(&v) {
                return Some(v);
            }
        }
    }
    for i in 1..b.len() {
        if !b[i].is_ascii_digit() || !matches!(b[i - 1], b'_' | b'-') {
            continue;
        }
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j + 1 < b.len() && matches!(b[j], b'P' | b'.' | b'V') && b[j + 1].is_ascii_digit() {
            let mut k = j + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            let v: f64 = format!("{}.{}", &u[i..j], &u[j + 1..k]).parse().ok()?;
            if (0.5..=60.0).contains(&v) {
                return Some(v);
            }
        } else if b[i - 1] == b'-' && (j == b.len() || !b[j].is_ascii_alphanumeric()) && j - i <= 2 {
            let x: f64 = u[i..j].parse().ok()?;
            // two digits: -33 / -50 are 3.3 / 5.0 V; -12 / -15 / -18 are ambiguous (12 V or 1.2 V)
            let v = if j - i == 2 { if x >= 25.0 { x / 10.0 } else { continue } } else { x };
            if (0.5..=60.0).contains(&v) {
                return Some(v);
            }
        }
    }
    None
}

/// A live-view equivalent for a vendor subcircuit that has none, from its pin names (and, for a regulator, the output
/// voltage in its part name): gate drivers (half-bridge, high-side, low-side: UCC27211, IR2110, LM5101 ...),
/// phototransistor optocouplers, triacs, SCRs and fixed three-terminal regulators map onto the live engine's `gatedrv`,
/// `opto`, `triac`, `scr` and `reg` with their default parameters. Every pin must be a mapped role or NC, each role on
/// one pin. Simulate still runs the vendor model. None for anything else, or when a name is ambiguous.
pub fn auto_equiv(p: &Part) -> Option<Value> {
    if p.has("equiv") || !(p.str("model").is_some_and(|s| !s.trim().is_empty()) || p.str("modelId").is_some_and(|s| !s.trim().is_empty())) {
        return None;
    }
    let names: Vec<String> = crate::params::pin_names_of(p)?.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let find = |role: &str| -> Option<usize> {
        let alias = GD_ALIASES.iter().find(|(r, _)| *r == role)?.1;
        let hits: Vec<usize> = names.iter().enumerate().filter(|(_, n)| alias.contains(&n.as_str())).map(|(i, _)| i).collect();
        (hits.len() == 1).then(|| hits[0])
    };
    let pick = |roles: &[&str]| -> Option<Vec<usize>> {
        let m: Vec<usize> = roles.iter().map(|r| find(r)).collect::<Option<_>>()?;
        // each role on its own subckt pin, and no subckt pin left over except NC
        let mut s = m.clone();
        s.sort_unstable();
        s.dedup();
        let rest_nc = names.iter().enumerate().all(|(i, n)| m.contains(&i) || is_nc(n));
        (s.len() == m.len() && rest_nc).then_some(m)
    };
    for &(kind, variant, roles, desc) in FAMILIES {
        let Some(pins) = pick(roles) else { continue };
        let mut prm = serde_json::Map::new();
        if kind == "scr" && p.str("model").or(p.str("value")).is_some_and(tube_like) {
            continue;
        }
        if kind == "reg" {
            let mpn = p.str("model").filter(|s| !s.trim().is_empty()).or(p.str("value"))?;
            let Some(v) = nominal_vout(mpn) else { continue };
            prm.insert("vset".into(), Value::from(v));
        }
        if kind == "csa" {
            let mpn = p.str("model").filter(|s| !s.trim().is_empty()).or(p.str("value"))?;
            let Some(g) = csa_gain(mpn) else { continue };
            prm.insert("gain".into(), Value::from(g));
        }
        let mut e = serde_json::json!({ "type": kind, "p": prm, "pins": pins, "auto": true, "desc": desc });
        if !variant.is_empty() {
            e["variant"] = Value::from(variant);
        }
        return Some(e);
    }
    None
}

/// The behavioural equivalent part of a subckt: the one it declares, else one built from its pin names
/// ([`auto_equiv`], vendor gate drivers).
pub fn equiv_part(p: &Part) -> Option<Result<(Part, Vec<usize>), Diag>> {
    let e = equiv_json(p)?;
    if e.get("type").and_then(|v| v.as_str()) == Some(NPORT) {
        return None;
    }
    Some(unit_part(p, &e, None))
}

/// The `equiv` of a subckt as JSON: the one it declares (an object or its JSON text), else one built from its pin names.
fn equiv_json(p: &Part) -> Option<Value> {
    match p.p.get("equiv") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
        Some(v) => Some(v.clone()),
        None => auto_equiv(p),
    }
}

/// One engine part and its pin map from an equivalent object `{type, variant?, p, pins?}`. `nodes` = the internal nodes of
/// a `multi` package (None for a single equivalent): a pin index `n + j` is internal node j (its net is set when the box is
/// set up, `Equiv::setup`; until then 0), `n + nodes` the circuit ground.
fn unit_part(p: &Part, e: &Value, nodes: Option<usize>) -> Result<(Part, Vec<usize>), Diag> {
    let bad = |m: &str| {
        Diag::error(codes::E_PARAM, format!("{} (subckt) equiv {m}.", p.id), format!("Fix equiv of {}: {{\"type\": ..., \"p\": {{...}}, \"pins\": [subckt pin per equivalent pin]}}.", p.id))
            .with_parts([p.id.clone()])
    };
    let Some(kind) = e.get("type").and_then(|v| v.as_str()) else { return Err(bad("has no type")) };
    let map: Vec<usize> = match e.get("pins").and_then(|v| v.as_array()) {
        Some(a) => match a.iter().map(|v| v.as_u64().map(|x| x as usize)).collect::<Option<Vec<_>>>() {
            Some(m) => m,
            None => return Err(bad("pins must be a list of pin indices")),
        },
        None => (0..p.nets.len()).collect(),
    };
    let top = p.nets.len() + nodes.map_or(0, |k| k + 1);
    if let Some(&k) = map.iter().find(|&&k| k >= top) {
        return Err(bad(&format!("pins refers to pin {k}, but the subckt has {} pins{}", p.nets.len(), match nodes {
            Some(k) => format!(", {k} internal nodes and the ground (pin {})", p.nets.len() + k),
            None => String::new(),
        })));
    }
    let n = p.nets.len();
    // `p` is the parameter object of the inner part: absent runs it on its own defaults, present but not an object is
    // refused (it used to be dropped, so a mis-typed equivalent ran on all defaults without a word)
    let ip = match e.get("p").filter(|v| !v.is_null()) {
        None => serde_json::Map::new(),
        Some(v) => match v.as_object() {
            Some(o) => o.clone(),
            None => return Err(bad("p must be an object of parameters")),
        },
    };
    let inner = Part {
        id: p.id.clone(),
        kind: kind.to_string(),
        variant: e.get("variant").and_then(|v| v.as_str()).map(str::to_string),
        pins: map.iter().map(|&k| if k < n { p.pins[k] } else { p.pins.first().copied().unwrap_or([0, 0]) }).collect(),
        nets: map.iter().map(|&k| if k < n { p.nets[k] } else { 0 }).collect(),
        p: ip,
    };
    // the inner part never goes through the circuit's structure check: a type the engine lacks, or a pin map of the
    // wrong length (hand-edited or stale record), must be refused here, or building it indexes past its pins (a panic,
    // which in the WASM build stops the live view)
    let v = inner.variant.as_deref();
    let want: Vec<usize> = if kind == "subckt" {
        return Err(bad("cannot be another subckt"));
    } else if crate::params::dynamic_pins(kind) {
        vec![crate::params::pin_names_of(&inner).map_or(0, |n| n.len())]
    } else {
        // the full pin list, or a shorter form the type allows (a 3-pin MOSFET, a 5-pin op-amp)
        let Some(names) = crate::params::pin_names(kind, v) else { return Err(bad(&format!("has type {kind}, which the engine does not support"))) };
        let mut w = crate::params::pin_counts(kind, v).to_vec();
        w.push(names.len());
        w
    };
    // without `pins` every subckt pin is passed on in order: extra pins past what the part uses stay unused, as before
    let implicit = e.get("pins").is_none() && want.iter().all(|&w| map.len() > w);
    if !want.contains(&map.len()) && !implicit {
        let mut need = want;
        need.sort_unstable();
        need.dedup();
        let need: Vec<String> = need.iter().map(|n| n.to_string()).collect();
        return Err(bad(&format!("maps {} pins, but {kind}{} needs {}", map.len(), v.map(|v| format!(" {v}")).unwrap_or_default(), need.join(" or "))));
    }
    Ok((inner, map))
}

/// The engine parts of a subckt's equivalent with their pin maps: one for `{type, ...}`, several for
/// `{"type": "multi", "units": [{type, variant?, p, pins}, ...]}` (a package of several flip-flops or latches; the units
/// share subckt pins such as the clock). None for no equivalent, a generic N-port, or a `multi` without units (a record
/// whose units were lost: the box then stays open instead of failing).
pub fn equiv_units(p: &Part) -> Option<Result<Vec<(Part, Vec<usize>)>, Diag>> {
    let e = equiv_json(p)?;
    match e.get("type").and_then(|v| v.as_str()) {
        Some(NPORT) => None,
        Some(MULTI) => {
            let us = e.get("units").and_then(|v| v.as_array()).filter(|a| !a.is_empty())?;
            let nodes = equiv_nodes(p);
            let mut out = Vec::with_capacity(us.len());
            for u in us {
                match unit_part(p, u, Some(nodes)) {
                    Ok(x) => out.push(x),
                    Err(d) => return Some(Err(d)),
                }
            }
            Some(Ok(out))
        }
        _ => Some(unit_part(p, &e, None).map(|x| vec![x])),
    }
}

/// The `equiv` object of a subckt (stored as an object, or as its JSON text).
fn equiv_value(p: &Part) -> Option<Value> {
    match p.p.get("equiv") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
        Some(v) => Some(v.clone()),
        None => None,
    }
}

/// Load-time warnings for a subckt (no model / accurate-only / approximate equivalent).
pub fn diags(p: &Part, out: &mut Vec<Diag>) {
    if p.has("equiv") {
        // an equivalent fitted from the vendor model (`approx`, bspice models equiv: a capacitor, inductor, resistor or diode
        // that matches its impedance or I-V curve) says so; one a person or the library wrote needs no notice
        if let Some(e) = equiv_value(p).filter(|e| e.get("approx").and_then(|v| v.as_bool()) == Some(true)) {
            let m = p.str("model").or(p.str("modelId")).unwrap_or_default();
            let how = e.get("how").and_then(|v| v.as_str()).unwrap_or("a fitted equivalent");
            let d = Diag::warning(
                "W_LIVE_GENERIC",
                format!("{} (vendor model {m}) runs in the live view as an approximation: {how}. Simulate runs the vendor model.", p.id),
                match e.get("type").and_then(|v| v.as_str()) {
                    Some(NPORT) => "Press Simulate for the vendor model itself. The live view only loads the pins (supply current, input conductance) and does not compute the part's function.".to_string(),
                    t => format!("Press Simulate for the vendor model. The live view's {} is only a fit to it.", t.unwrap_or("equivalent")),
                },
            );
            out.push(d.with_parts([p.id.clone()]).with_at(p.pins.first().copied()));
        }
        return;
    }
    if let Some(e) = auto_equiv(p) {
        let m = p.str("model").or(p.str("modelId")).unwrap_or_default();
        let desc = e["desc"].as_str().unwrap_or("equivalent");
        let d = Diag::warning(
            "W_LIVE_GENERIC",
            format!("{} (vendor model {m}) runs live as a generic {desc} with default thresholds and timing. Simulate runs the vendor model.", p.id),
            format!("Press Simulate for the vendor model's own timing, or set {}'s equiv parameters to match its datasheet.", p.id),
        );
        out.push(d.with_parts([p.id.clone()]).with_at(p.pins.first().copied()));
        return;
    }
    let model = p.str("model").filter(|s| !s.trim().is_empty());
    let d = match model {
        None => Diag::warning(W_NO_MODEL, format!("{} has no model: assign one.", p.id), format!("Double-click {} and pick a model. Until then its pins are open.", p.id)),
        Some(m) => {
            let lib = p.str("lib").map(|l| format!(" from {l}")).unwrap_or_default();
            Diag::warning(
                codes::E_MODEL,
                format!("{} (vendor model {m}{lib}) is accurate-only. The live view leaves its pins open. Simulate runs it in ngspice.", p.id),
                format!("Press Simulate to run {}, or give it a behavioural equivalent (equiv).", p.id),
            )
        }
    };
    out.push(d.with_parts([p.id.clone()]).with_at(p.pins.first().copied()));
}

/// Leak of an open pin (1 GΩ): enough to define nets that hang off a
/// model-less IC through 0 Ω links and capacitors, small enough to look open.
pub const OPEN_PIN_G: f64 = 1e-9;

/// Index of the box's ground pin (GND / VSS / AGND ...), if it has one.
pub fn ground_pin(p: &Part) -> Option<usize> {
    let names = crate::params::pin_names_of(p)?;
    names.iter().position(|n| {
        let u = n.to_ascii_uppercase();
        u == "GND" || u == "VSS" || u == "0" || u.starts_with("GND") || u.ends_with("GND") || u == "EP" || u == "PAD"
    })
}

/// No physics: every pin open, with a 1 GΩ leak to the box's own GND pin
/// (else to circuit ground) so islands behind it stay determined.
pub struct OpenPins {
    g: Vec<G2>,
    nets: Vec<usize>,
    gnd: Option<usize>,
    hg: usize,
    /// generic N-port branches (pin a, pin b or circuit ground, siemens) and their stamps
    extra: Vec<(usize, Option<usize>, f64)>,
    xg: Vec<G2>,
}

impl OpenPins {
    pub fn new(p: &Part) -> OpenPins {
        OpenPins { g: Vec::new(), nets: p.nets.clone(), gnd: ground_pin(p), hg: 0, extra: nport_branches(p), xg: Vec::new() }
    }
    fn reference(&self) -> usize {
        self.gnd.map(|k| self.nets[k]).unwrap_or(0)
    }
}

impl Device for OpenPins {
    fn setup(&mut self, s: &mut Setup) {
        let r = self.reference();
        self.g = self.nets.iter().map(|&n| G2::new(s, n, r)).collect();
        self.hg = s.entry(r, r);
        let nets = self.nets.clone();
        self.xg = self.extra.iter().map(|&(a, b, _)| G2::new(s, nets[a], b.map_or(0, |b| nets[b]))).collect();
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let r = self.reference();
        for (k, g) in self.g.iter().enumerate() {
            if self.gnd != Some(k) {
                g.conductance(cx, OPEN_PIN_G);
            }
        }
        if let Some(k) = self.gnd {
            // the box's own ground pin: 1 GΩ to circuit ground too (the g of that pin is gnd->gnd)
            if r != 0 {
                cx.m[self.hg] += OPEN_PIN_G;
            }
            let _ = k;
        }
        for (g, &(_, _, siemens)) in self.xg.iter().zip(&self.extra) {
            g.conductance(cx, siemens);
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let mut ig = 0.0;
        for (k, g) in self.g.iter().enumerate() {
            out[k] = if self.gnd == Some(k) { 0.0 } else { OPEN_PIN_G * g.v(x) };
            ig += out[k];
        }
        // the ground pin returns the leaks (its own leak to circuit ground shows as Frame.internal_i)
        if let Some(k) = self.gnd {
            let r = self.nets[k];
            out[k] = -ig + if r != 0 { OPEN_PIN_G * x[r] } else { 0.0 };
        }
        for (g, &(a, b, siemens)) in self.xg.iter().zip(&self.extra) {
            let i = siemens * g.v(x);
            out[a] += i;
            if let Some(b) = b {
                out[b] -= i;
            }
        }
    }
}

/// Behavioural equivalent behind pin maps: one engine part, or the units of a `multi` equivalent.
pub struct Equiv {
    units: Vec<(Box<dyn Device>, Vec<usize>)>,
    /// box pins, internal nodes of the package (`multi` with `nodes`)
    npins: usize,
    nodes: usize,
    /// the part of each unit that touches an internal node (rebuilt on the internal nets in `setup`), and the nets it was
    /// last built on
    parts: Vec<Option<Part>>,
    built: Vec<usize>,
}

impl Equiv {
    pub fn new(inner: Box<dyn Device>, map: Vec<usize>) -> Equiv {
        Equiv { units: vec![(inner, map)], npins: 0, nodes: 0, parts: vec![], built: vec![] }
    }
    pub fn multi(units: Vec<(Box<dyn Device>, Vec<usize>)>) -> Equiv {
        Equiv { units, npins: 0, nodes: 0, parts: vec![], built: vec![] }
    }
    /// A package with `nodes` internal nodes of its own: each unit with the part it was built from (on net 0 for its internal
    /// pins until `setup` numbers them).
    pub fn network(units: Vec<(Box<dyn Device>, Vec<usize>, Part)>, npins: usize, nodes: usize) -> Equiv {
        let mut us = Vec::with_capacity(units.len());
        let mut parts = Vec::with_capacity(units.len());
        for (d, map, part) in units {
            parts.push(map.iter().any(|&k| k >= npins).then_some(part));
            us.push((d, map));
        }
        Equiv { units: us, npins, nodes, parts, built: vec![] }
    }
    fn single(&self) -> bool {
        self.units.len() == 1
    }
}

impl Device for Equiv {
    fn setup(&mut self, s: &mut Setup) {
        if self.nodes > 0 {
            // the package's internal nodes, then each unit that touches one is built on them (once per numbering)
            let base: Vec<usize> = (0..self.nodes).map(|k| s.internal(&format!("n{}", k + 1))).collect();
            if base != self.built {
                for (u, part) in self.units.iter_mut().zip(&self.parts) {
                    let Some(part) = part else { continue };
                    let mut q = part.clone();
                    for (j, &pk) in u.1.iter().enumerate() {
                        if pk >= self.npins {
                            // past the internal nodes: the circuit ground
                            q.nets[j] = base.get(pk - self.npins).copied().unwrap_or(0);
                        }
                    }
                    // the same part built once already (on net 0): it builds again
                    if let Ok(d) = crate::devices::build(&q) {
                        u.0 = d;
                    }
                }
                self.built = base;
            }
        }
        self.units.iter_mut().for_each(|u| u.0.setup(s))
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.units.iter_mut().for_each(|u| u.0.load(cx))
    }
    /// A unit's small-signal stamp (`tline`, a regulator's PSRR lag, an IC block): forwarded, so a transmission line
    /// inside a stored `multi` equivalent is the same exact two-port in AC as it is placed on its own.
    fn ac_load(&self, w: f64, m: &mut [crate::num::C64]) {
        self.units.iter().for_each(|u| u.0.ac_load(w, m))
    }
    fn ac_load_lag(&self) -> bool {
        self.units.iter().any(|u| u.0.ac_load_lag())
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.units.iter().all(|u| u.0.converged(x))
    }
    fn noise(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        self.units.iter().for_each(|u| u.0.noise(x, out))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        self.units.iter().any(|u| u.0.event(a))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        // every unit sees the step (no short circuit)
        self.units.iter_mut().fold(false, |ch, u| u.0.accept(a) | ch)
    }
    fn has_breakpoints(&self) -> bool {
        self.units.iter().any(|u| u.0.has_breakpoints())
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.units.iter().map(|u| u.0.next_breakpoint(t)).fold(f64::INFINITY, f64::min)
    }
    fn max_step(&self) -> f64 {
        self.units.iter().map(|u| u.0.max_step()).fold(f64::INFINITY, f64::min)
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        // inner currents are summed onto the subckt pins they map to
        out.iter_mut().for_each(|o| *o = 0.0);
        for (inner, map) in &self.units {
            let mut buf = vec![0.0; map.len()];
            inner.pin_currents(x, st, &mut buf);
            // internal nodes of a network package are not pins
            for (k, &pk) in map.iter().enumerate() {
                if pk < out.len() {
                    out[pk] += buf[k];
                }
            }
        }
    }
    fn ui_state(&self, x: &[f64]) -> f64 {
        self.units[0].0.ui_state(x)
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        if self.single() {
            return self.units[0].0.digital(out);
        }
        // several units: names carry the unit number
        for (k, u) in self.units.iter().enumerate() {
            let mut v = Vec::new();
            u.0.digital(&mut v);
            out.extend(v.into_iter().map(|mut d| {
                d.name = format!("{}{}", d.name, k + 1);
                d
            }));
        }
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        if self.single() {
            return self.units[0].0.readouts(x, out);
        }
        // one unit's numbers stand for the package (the readout names are static)
        self.units[0].0.readouts(x, out)
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        self.units.iter_mut().flat_map(|u| u.0.take_diags()).collect()
    }
    fn take_log(&mut self) -> Vec<String> {
        self.units.iter_mut().flat_map(|u| u.0.take_log()).collect()
    }
    fn save(&self) -> Vec<f64> {
        if self.single() {
            return self.units[0].0.save();
        }
        // unit count, each unit's length, then the data
        let parts: Vec<Vec<f64>> = self.units.iter().map(|u| u.0.save()).collect();
        let mut v = vec![parts.len() as f64];
        v.extend(parts.iter().map(|p| p.len() as f64));
        parts.into_iter().for_each(|p| v.extend(p));
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if self.single() {
            return self.units[0].0.restore(s);
        }
        let n = self.units.len();
        if s.len() <= n || s[0] as usize != n {
            return;
        }
        let lens: Vec<usize> = s[1..=n].iter().map(|&l| l as usize).collect();
        if lens.iter().sum::<usize>() != s.len() - n - 1 {
            return;
        }
        let mut at = n + 1;
        for (u, l) in self.units.iter_mut().zip(lens) {
            u.0.restore(&s[at..at + l]);
            at += l;
        }
    }
    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        if self.single() {
            self.units[0].0.take_state()
        } else {
            None
        }
    }
    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        if self.single() {
            self.units[0].0.give_state(s)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ic(pinout: &str, model: &str) -> Part {
        let n = pinout.split_whitespace().count();
        let mut p = serde_json::Map::new();
        p.insert("pinout".into(), Value::from(pinout));
        p.insert("model".into(), Value::from(model));
        Part { id: "U1".into(), kind: "subckt".into(), variant: None, pins: (0..n as i32).map(|i| [0, 2 * i]).collect(), nets: (1..=n).collect(), p }
    }

    #[test]
    fn gate_drivers_get_a_live_equivalent_from_their_pin_names() {
        // TI UCC27211, subckt order HB HI HO HS LI LO VDD VSS -> gatedrv half_bridge HIN LIN VDD GND HO HS LO VB
        let e = auto_equiv(&ic("HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b", "UCC27211")).unwrap();
        assert_eq!(e["variant"], "half_bridge");
        assert_eq!(e["pins"], serde_json::json!([1, 4, 6, 7, 2, 3, 5, 0]));
        let (inner, _) = equiv_part(&ic("HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b", "UCC27211")).unwrap().unwrap();
        assert_eq!((inner.kind.as_str(), inner.variant.as_deref()), ("gatedrv", Some("half_bridge")));
        // IR2117-style high side (VB VS), and a single low-side driver
        assert_eq!(auto_equiv(&ic("VCC:l IN:l COM:b HO:r VS:r VB:t", "IR2117")).unwrap()["variant"], "high_boot");
        assert_eq!(auto_equiv(&ic("IN:l VDD:t GND:b OUT:r", "UCC27517")).unwrap()["variant"], "low");
        // not a gate driver, no model, or an explicit equiv: nothing is made up
        assert!(auto_equiv(&ic("IN+:l IN-:l OUT:r V+:t V-:b", "LM358")).is_none());
        assert!(auto_equiv(&ic("HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b", "")).is_none());
        let mut x = ic("HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b", "UCC27211");
        x.p.insert("equiv".into(), serde_json::json!({"type": "gatedrv", "variant": "low", "pins": [1, 6, 7, 2]}));
        assert!(auto_equiv(&x).is_none());
        // thyristors, triacs, optocouplers, fixed regulators; a triode with the same pin names is not a thyristor
        assert_eq!(auto_equiv(&ic("A:t K:b G:l", "2N5060")).unwrap()["type"], "scr");
        // report 9HX8AGwmy8: TI current-sense amplifiers, gain from the part name
        let e = auto_equiv(&ic("INP:l INN:l VCC:t GND:b REF:l OUT:r", "INA181A1")).unwrap();
        assert_eq!((e["type"].as_str(), e["variant"].as_str(), e["p"]["gain"].as_f64()), (Some("csa"), Some("bidir"), Some(20.0)));
        assert_eq!(e["pins"], serde_json::json!([0, 1, 5, 2, 3, 4]));
        assert_eq!(auto_equiv(&ic("INP:l INN:l VCC:t GND:b OUT:r", "INA180A3")).unwrap()["variant"], "uni");
        assert_eq!(auto_equiv(&ic("OUT:r INP:l INN:l REF1:l REF2:l VCC:t GND:b", "INA240A4")).unwrap()["p"]["gain"], 200.0);
        assert_eq!(auto_equiv(&ic("IN+:l IN-:l V+:t GND:b OUT:r REF:l", "INA215")).unwrap()["p"]["gain"], 75.0);
        // an op-amp with the same pin names, an unknown gain step and a dual part stay open
        assert!(auto_equiv(&ic("INP:l INN:l VCC:t GND:b OUT:r", "OPA350")).is_none());
        assert!(auto_equiv(&ic("INP:l INN:l VCC:t GND:b OUT:r", "INA180A9")).is_none());
        assert_eq!(csa_gain("INA2128"), None);
        assert_eq!(csa_gain("INA181A2-Q1"), Some(50.0));
        assert!(auto_equiv(&ic("A:t G:l K:b", "12AX7")).is_none());
        assert!(auto_equiv(&ic("A:t G:l K:b", "ECC83")).is_none());
        assert_eq!(auto_equiv(&ic("MT1:b MT2:t G:l", "BT136")).unwrap()["type"], "triac");
        let o = auto_equiv(&ic("A:l K:l C:r E:r", "PC817")).unwrap();
        assert_eq!((o["type"].as_str(), o["variant"].as_str()), (Some("opto"), Some("transistor")));
        assert_eq!(auto_equiv(&ic("A:l K:l NC:l C:r E:r B:r", "4N25")).unwrap()["variant"], "transistor_b");
        let r = auto_equiv(&ic("IN:l OUT:r GND:b", "LM7805")).unwrap();
        assert_eq!((r["type"].as_str(), r["p"]["vset"].as_f64()), (Some("reg"), Some(5.0)));
        assert_eq!(auto_equiv(&ic("VIN:l VOUT:r GND:b", "LM1117-3.3")).unwrap()["p"]["vset"], 3.3);
        assert!(auto_equiv(&ic("IN:l OUT:r ADJ:b", "LM317")).is_none(), "adjustable: no output voltage to assume");
        assert!(auto_equiv(&ic("IN:l OUT:r GND:b", "LM1117ADJ")).is_none());
        // a pin the family does not know (EN) keeps the part out
        assert!(auto_equiv(&ic("IN:l OUT:r GND:b EN:l", "TLV70033-3.3")).is_none());
        assert_eq!((nominal_vout("UA78M12"), nominal_vout("LP5907_3P8"), nominal_vout("LP2985-33")), (Some(12.0), Some(3.8), Some(3.3)));
        // HJ5: the 3.3 V members of the 78xx families were taken as 33 V regulators
        assert_eq!((nominal_vout("UA78M33"), nominal_vout("L78L33ACZ"), nominal_vout("7833")), (Some(3.3), Some(3.3), Some(3.3)));
        assert_eq!(auto_equiv(&ic("IN:l OUT:r GND:b", "UA78M33")).unwrap()["p"]["vset"], 3.3);
        // the live view reports the generic stand-in instead of "accurate-only"
        let mut d = vec![];
        diags(&ic("HB:t HI:l HO:r HS:r LI:l LO:r VDD:t VSS:b", "UCC27211"), &mut d);
        assert_eq!(d[0].code, "W_LIVE_GENERIC");
    }

    #[test]
    fn a_generic_nport_loads_the_pins_it_names_and_runs() {
        let mut x = ic("VCC:t IN:l OUT:r GND:b", "SOMEIC");
        x.p.insert("equiv".into(), serde_json::json!({"type": "nport", "p": {"g0_3": 0.001, "g1_n": 1e-9, "g9_0": 1.0, "g2_2": 1.0}, "approx": true, "how": "supply current 1 mA at 1 V"}));
        // pins that do not exist and a branch from a pin to itself are dropped
        assert_eq!(nport_branches(&x), vec![(0, Some(3), 0.001), (1, None, 1e-9)]);
        // the pins stay the box's own (OpenPins loads them), the notice says it only loads
        assert!(equiv_part(&x).is_none());
        let mut d = vec![];
        diags(&x, &mut d);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].code, "W_LIVE_GENERIC");
        assert!(d[0].fix.contains("does not compute"), "{}", d[0].fix);
        // a 1 V supply on VCC with the GND pin at ground: the 1 mS branch draws 1 mA
        let doc = serde_json::json!({ "bsc": 1, "name": "t", "parts": [
            { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": { "v": 1 } },
            { "id": "U1", "type": "subckt", "pins": [[0, 0], [8, 0], [12, 0], [0, 4]], "p": { "model": "X", "modelId": "x", "pinout": "VCC:t IN:l OUT:r GND:b",
              "equiv": { "type": "nport", "p": { "g0_3": 0.001 }, "approx": true, "how": "x" } } },
            { "id": "G", "type": "gnd", "pins": [[0, 4]] }], "wires": [], "labels": [] });
        let c = crate::load(&doc.to_string()).unwrap();
        let op = crate::analysis::op(&c).unwrap();
        let k = op.part_ids.iter().position(|i| i == "U1").unwrap();
        assert!((op.pin_i[k][0] - 1e-3).abs() < 1e-9, "{:?}", op.pin_i[k]);
        assert!((op.pin_i[k][3] + 1e-3).abs() < 1e-9, "{:?}", op.pin_i[k]);
    }

    #[test]
    fn a_fitted_equivalent_says_it_is_an_approximation() {
        let mut x = ic("PORT1:l PORT2:r", "GRM188R71C104KA01");
        x.p.insert("equiv".into(), serde_json::json!({"type": "cap", "p": {"c": 1e-7, "esr": 0.03}, "approx": true, "how": "capacitor 100 nF, ESR 30 mOhm, impedance fit within 3 % (100 Hz to 5 MHz)"}));
        let mut d = vec![];
        diags(&x, &mut d);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].code, "W_LIVE_GENERIC");
        assert!(d[0].message.contains("approximation: capacitor 100 nF") && d[0].message.contains("Simulate runs the vendor model"), "{}", d[0].message);
        // it runs as that capacitor
        let (inner, map) = equiv_part(&x).unwrap().unwrap();
        assert_eq!((inner.kind.as_str(), map), ("cap", vec![0, 1]));
        // an equivalent without `approx` stays silent, and so does the same one stored as JSON text
        x.p.insert("equiv".into(), serde_json::json!({"type": "cap", "p": {"c": 1e-7}}));
        let mut d = vec![];
        diags(&x, &mut d);
        assert!(d.is_empty());
        x.p.insert("equiv".into(), Value::from(r#"{"type":"cap","p":{"c":1e-7},"approx":true,"how":"x"}"#));
        diags(&x, &mut d);
        assert_eq!(d.len(), 1);
    }
}
