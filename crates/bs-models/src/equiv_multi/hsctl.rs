//! External-FET power-path controllers of the multi-pin family: fitted `hsctl` block.
//!
//! Two kinds of controller that drive the gate of a MOSFET in the user's circuit fit here:
//!
//! - **hot-swap / in-rush controllers** (`GATE`, `SENSE`, `OUT`, `TIMER`, `EN`/`UVLO`, `OVLO`/`OVP`, `PGD`/`nPGD`,
//!   `FB`, `PWR`): a sense resistor from `VIN` to `SENSE`, the external N-FET drain at `SENSE`, its source at `OUT`.
//!   Two bench forms: the current-limit form (LM25061, LM25069, LM5069: `VIN - SENSE` across a 10 mOhm shunt, a
//!   current-limit amplifier, a `PWR` power-limit pin) and the VDS-comparator form (LM5060: a 33 kOhm resistor from
//!   `VIN` to `SENSE`, a 16 uA `SENSE` bias, the fault comparator on `V(SENSE) > V(OUT)`, `EN` and `UVLO`). The
//!   supply is 12 V, the load 10 Ohm, `COUT` 100 uF, the gate capacitor 1 nF, the timer capacitor 47 nF, the enable
//!   pin a 0.2-0.5 ms ramp, and the bench holds the FET power below the power limit (`Rpwr` 200 kOhm on the model's
//!   X line; the power limit itself is not modelled).
//! - **ideal-diode (ORing) controllers** (`GATE`, `IN`, `OUT`, `VS`, `OFF`, `nFGD`): the external N-FET source at
//!   `IN`, drain at `OUT`, gate capacitor 1 nF, `COUT` 100 uF, load 10 Ohm. The input ramps to 12 V over 0.05 ms,
//!   `OFF` ramps to 5 V over 0.70-0.85 ms and back over 1.05-1.20 ms, and the input collapses at 1.35 ms: forward
//!   conduction, the OFF state with the body diode, re-enable, and the reverse block are all in one run.
//!
//! The record is `{type: "hsctl", variant: "hotswap" | "ideal_diode", pins: [11 subckt pin indices], p: {...},
//! approx: true}`; the 11 engine pins are `VIN, GND, GATE, SENSE, OUT, EN, TIMER, PGD, FB, OVLO, PWR` and an absent
//! pin maps to the part's ground pin. The fitted numbers (all measured on the vendor transient):
//!
//! | fitted number | hot-swap | ideal-diode |
//! |---|---|---|
//! | `ig_on` (gate charge current) | gate ramp slope x 1 nF | gate ramp slope x 1 nF |
//! | `vg_max` (gate clamp above OUT / IN) | gate-to-source voltage at the end | template 18 V (not reached) |
//! | `vcl` (current-limit sense voltage) | current-limit plateau less `ig_on / k_cl` | - |
//! | `v_en` (enable / OFF threshold) | enable voltage at the gate onset | OFF voltage at the gate fall |
//! | `v_pgd` (power-good threshold) | FB (or VDS) at the PGD / nPGD edge | - |
//! | `it_chg`, `it_dis` (timer currents) | TIMER slope in and after the fault condition | - |
//! | `v_fwd` (forward-drop regulation point) | - | forward drop + `ig_on / k_fb` |
//! | `iq`, `iq_off` (supply current) | `VIN` pin current, on / off | `VS` pin current |
//!
//! Template constants that are not exercised on the bench (named in `detail`): the current-limit loop gain `k_cl`
//! (54 mS for LM25061 / LM25069, 8.6 mS for LM5069), the forward-drop loop gain `k_fb` 50 mS and its cap 50 uA, the
//! OFF hysteresis 0.16 V, the reverse threshold 27 mV (10 mV hysteresis), the nFGD threshold 350 mV (95 mV
//! hysteresis), the supply POR (2.6 V LM25061 / LM25069, 7.6 V LM5069, 5.1 V LM5060, 4.8 V LM5050), the over-voltage
//! threshold (2.5 V LM25069 / LM5069, 2.0 V LM5060; the pin is tied low), the fault-timer trip (1.72 V hot-swap,
//! 2.0 V LM5060) and the gate pull-down currents.
//!
//! The error is the worst relative disagreement between the fitted live block run on the same bench and the vendor
//! model: output voltage at the end, in-rush peak, current-limit plateau (hot-swap), gate clamp, 90 % output time,
//! enable threshold, power-good edge time, supply current (hot-swap: and the forward drop, gate drive, reverse
//! current, OFF and re-enable times for the ideal diode). The limit is 5 % ([`LIMIT`]); a worse fit is returned with
//! `over_limit` set and its real errors in `detail`.

use super::*;
use crate::convert::convert;
use crate::deck::{closure_full, Deck};
use crate::ng::{Mode, Plot};
use crate::parse::{DefRef, Library};
use crate::text::fmt_num;
use crate::validate::assemble;
use serde_json::{json, Value};
use std::time::Duration;

/// Full-scale relative error limit of the family: 5 %.
pub const LIMIT: f64 = 0.05;

/// Supply of the benches (V).
pub const VIN: f64 = 12.0;
/// Shunt of the current-limit bench (Ohm; the model default `Rsense`).
pub const RSNS: f64 = 0.01;
/// `PWR` resistor of the current-limit bench (Ohm), passed as `Rpwr` so the power limit stays above the bench.
pub const RPWR: f64 = 200e3;
/// Load of the fit point (Ohm).
pub const RLOAD: f64 = 10.0;
pub const COUT: f64 = 100e-6;
/// Gate-to-source capacitor of the external FET (F).
pub const CGATE: f64 = 1e-9;
/// Timer capacitor (F) and the VDS-bench `SENSE` resistor (Ohm).
pub const CTIMER: f64 = 47e-9;
pub const RS_VDS: f64 = 33e3;
/// Feedback divider of the feedback-based power-good parts (Ohm): FB = 1.2 V at 12 V out.
pub const RTOP: f64 = 100e3;
pub const RBOT: f64 = 12e3;

pub const HOT_STOP: f64 = 2.4e-3;
pub const HOT_TSTEP: f64 = 10e-9;
pub const HOT_TMAX: f64 = 40e-9;
pub const IDEAL_STOP: f64 = 1.6e-3;
pub const IDEAL_TSTEP: f64 = 5e-9;
pub const IDEAL_TMAX: f64 = 20e-9;

/// The 11 engine pins of the block, in order.
pub const ENGINE_PINS: [&str; 11] = ["VIN", "GND", "GATE", "SENSE", "OUT", "EN", "TIMER", "PGD", "FB", "OVLO", "PWR"];

// ----------------------------------------------------------------------------------------------- pin roles

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// hot-swap with a current-limit amplifier and a shunt (LM25061, LM25069, LM5069)
    HotCl,
    /// hot-swap with a VDS fault comparator and a `SENSE` bias resistor (LM5060)
    HotVds,
    /// ideal-diode / ORing controller (LM5050)
    Ideal,
}

pub fn norm_pin(p: &str) -> String {
    p.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

fn is_averaged(mpn: &str) -> bool {
    let u = mpn.to_ascii_uppercase();
    u.ends_with("_AVG") || u.contains("_AVERAGE") || u.contains("_ACAVERAGE") || u.starts_with("AVG_")
}

/// Which bench a part's pins describe, or `None` when it is not an external-FET power-path controller of this cut
/// (PMBus / SMBus controllers, the negative-rail ORing controller, monolithic switches, regulators).
pub fn kind_of(pins: &[String]) -> Option<Kind> {
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let neg_rail = s.iter().any(|x| ["line", "inn", "inp_vss_0", "inp_vss_1"].contains(&x.as_str()));
    let smb = s.iter().any(|x| ["scl", "sda", "sdao", "sdai", "smba", "smba_b", "sclk"].contains(&x.as_str()));
    if has("gate") && has("in") && has("out") && has("off") && !has("sense") && !neg_rail && !smb {
        return Some(Kind::Ideal);
    }
    if has("gate") && has("sense") && has("vin") && has("out") && has("timer") && !neg_rail && !smb {
        return Some(if has("en") { Kind::HotVds } else { Kind::HotCl });
    }
    None
}

/// Whether this family applies to a catalog entry: an external-FET hot-swap or ideal-diode controller (from the pin
/// names only; no ngspice run). PMBus hot-swap controllers (SMBus pins), the negative-rail ORing controller with its
/// `LINE` / `INN` / `INP_VSS` pins and the monolithic switches are not this family.
pub fn applies_rules(mpn: &str, kind: &str, pins: &[String]) -> bool {
    if !(kind == "regulator" || kind == "other") || is_averaged(mpn) {
        return false;
    }
    kind_of(pins).is_some()
}

/// The catalog-pin index of each of the 11 engine pins; an absent pin maps to the part's ground pin.
pub fn engine_map(pins: &[String]) -> [usize; 11] {
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let gnd = s.iter().position(|x| ["gnd", "agnd", "pgnd", "vss", "rtn"].contains(&x.as_str())).unwrap_or(0);
    let find = |names: &[&str]| s.iter().position(|x| names.contains(&x.as_str())).unwrap_or(gnd);
    [
        find(&["vin", "vs"]),
        gnd,
        find(&["gate"]),
        find(&["sense", "in"]),
        find(&["out"]),
        find(&["en", "enable", "uvlo", "uvlo_en", "off"]),
        find(&["timer"]),
        find(&["pgd", "npgd", "nfgd", "fgd_n"]),
        find(&["fb"]),
        find(&["ovlo", "ovp"]),
        find(&["pwr"]),
    ]
}

/// Engine pin nets of the bench, by net name (`VIN, GND, GATE, SENSE, OUT, EN, TIMER, PGD, FB, OVLO, PWR`), and the
/// net each catalog pin of the vendor model is wired to.
fn bench_wiring(kind: Kind, pins: &[String], unknown: &mut Vec<String>) -> ([&'static str; 11], Vec<String>) {
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let fb = has("fb");
    let pwr = has("pwr");
    let fgd = has("nfgd") || has("fgd_n");
    let ideal = kind == Kind::Ideal;
    let ens: [&'static str; 11] = if ideal {
        ["vs", "0", "gate", "in", "out", "off", "0", if fgd { "fgd" } else { "0" }, "0", "0", "0"]
    } else {
        ["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", if fb { "fb" } else { "0" }, "0", if pwr { "pwr" } else { "0" }]
    };
    let mut nets = vec![];
    for p in pins {
        let n = norm_pin(p);
        let net: String = match n.as_str() {
            "vin" => "vinc".into(),
            "vs" => "vs".into(),
            "gnd" | "agnd" | "pgnd" | "ovlo" | "ovp" => "0".into(),
            "gate" => "gate".into(),
            "sense" => "sense".into(),
            "out" => "out".into(),
            "in" => "in".into(),
            "en" | "enable" | "uvlo" | "uvlo_en" => "en".into(),
            "off" => "off".into(),
            "timer" => "timer".into(),
            "pgd" | "npgd" => "pgd".into(),
            "nfgd" | "fgd_n" => "fgd".into(),
            "fb" => "fb".into(),
            "pwr" => "pwr".into(),
            _ => {
                let x = format!("x_{}", n);
                unknown.push(x.clone());
                x
            }
        };
        nets.push(net);
    }
    (ens, nets)
}

// --------------------------------------------------------------------------------------------------- the bench

#[derive(Clone, Debug)]
pub enum El {
    V { id: &'static str, p: &'static str, n: &'static str, v: f64 },
    Pwl { id: &'static str, p: &'static str, n: &'static str, pts: &'static [(f64, f64)] },
    R { id: &'static str, a: &'static str, b: &'static str, r: f64 },
    C { id: &'static str, a: &'static str, b: &'static str, c: f64 },
    /// external N-FET: drain, gate, source; the bulk is tied to the source (a 3-pin nmos), body diode source->drain
    Mos { id: &'static str, d: &'static str, g: &'static str, s: &'static str },
    Xb(String),
}

impl El {
    fn spice(&self) -> String {
        match self {
            El::V { id, p, n, v } => format!("{id} {p} {n} DC {}", fmt_num(*v)),
            El::Pwl { id, p, n, pts } => format!("{id} {p} {n} PWL({})", pts.iter().map(|(t, v)| format!("{} {}", fmt_num(*t), fmt_num(*v))).collect::<Vec<_>>().join(" ")),
            El::R { id, a, b, r } => format!("{id} {a} {b} {}", fmt_num(*r)),
            El::C { id, a, b, c } => format!("{id} {a} {b} {}", fmt_num(*c)),
            El::Mos { id, d, g, s } => format!("{id} {d} {g} {s} {s} NCH"),
            El::Xb(net) => format!("R{net} {net} 0 1e6"),
        }
    }
}

/// The bench: supply, shunt or VDS resistor, external FET, gate capacitor, output, timer capacitor, enable ramp,
/// pull-ups, feedback divider and the unknown pins on 1 MOhm.
pub fn bench_els(kind: Kind, pins: &[String], unknown: &[String]) -> Vec<El> {
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let mut e = vec![];
    match kind {
        Kind::HotCl | Kind::HotVds => {
            e.push(El::V { id: "V1", p: "vin", n: "0", v: VIN });
            e.push(El::V { id: "VCTRL", p: "vin", n: "vinc", v: 0.0 });
            e.push(El::C { id: "CIN", a: "vin", b: "0", c: 10e-6 });
            if kind == Kind::HotCl {
                e.push(El::R { id: "RSNS", a: "vin", b: "sense", r: RSNS });
                e.push(El::Mos { id: "M1", d: "sense", g: "gate", s: "out" });
            } else {
                e.push(El::R { id: "RS", a: "vin", b: "sense", r: RS_VDS });
                e.push(El::Mos { id: "M1", d: "vin", g: "gate", s: "out" });
            }
            e.push(El::C { id: "CGATE", a: "gate", b: "out", c: CGATE });
            e.push(El::C { id: "COUT", a: "out", b: "0", c: COUT });
            e.push(El::R { id: "RLOAD", a: "out", b: "0", r: RLOAD });
            e.push(El::C { id: "CTIMER", a: "timer", b: "0", c: CTIMER });
            e.push(El::R { id: "RPGD", a: "pgd", b: "vinc", r: 100e3 });
            e.push(El::Pwl { id: "VEN", p: "en", n: "0", pts: &[(0.0, 0.0), (0.2e-3, 0.0), (0.5e-3, 3.5), (2.4e-3, 3.5)] });
            if has("fb") {
                e.push(El::R { id: "RTOP", a: "out", b: "fb", r: RTOP });
                e.push(El::R { id: "RBOT", a: "fb", b: "0", r: RBOT });
            }
            if has("pwr") {
                e.push(El::R { id: "RPWR", a: "pwr", b: "0", r: RPWR });
            }
        }
        Kind::Ideal => {
            e.push(El::Pwl { id: "V1", p: "in_src", n: "0", pts: &[(0.0, 0.0), (0.05e-3, VIN), (1.35e-3, VIN), (1.351e-3, 0.0)] });
            e.push(El::R { id: "RIN", a: "in_src", b: "in", r: 0.01 });
            e.push(El::C { id: "CIN", a: "in", b: "0", c: 10e-6 });
            e.push(El::Mos { id: "M1", d: "out", g: "gate", s: "in" });
            e.push(El::C { id: "CGATE", a: "gate", b: "in", c: CGATE });
            e.push(El::C { id: "COUT", a: "out", b: "0", c: COUT });
            e.push(El::R { id: "RLOAD", a: "out", b: "0", r: RLOAD });
            e.push(El::V { id: "VS", p: "vs", n: "0", v: VIN });
            e.push(El::Pwl { id: "VOFF", p: "off", n: "0", pts: &[(0.0, 0.0), (0.70e-3, 0.0), (0.85e-3, 5.0), (1.05e-3, 5.0), (1.20e-3, 0.0)] });
            if has("nfgd") || has("fgd_n") {
                e.push(El::V { id: "V5", p: "v5", n: "0", v: 5.0 });
                e.push(El::R { id: "RFGD", a: "fgd", b: "v5", r: 100e3 });
            }
        }
    }
    for x in unknown {
        e.push(El::Xb(x.clone()));
    }
    e
}

/// `.bsc` JSON of the bench around the `hsctl` part with the parameters `params`: the same elements and net names,
/// so the engine run sees the same circuit as the vendor run.
pub fn bsc(els: &[El], ens: &[&str; 11], variant: &str, params: &Value) -> (Value, Vec<String>) {
    let mut nets: Vec<String> = vec!["0".into()];
    let mut pt = |n: &str, nets: &mut Vec<String>| -> [i32; 2] {
        let k = match nets.iter().position(|x| x == n) {
            Some(k) => k,
            None => {
                nets.push(n.to_string());
                nets.len() - 1
            }
        };
        [(k as i32) * 4, 0]
    };
    let mut parts: Vec<Value> = vec![];
    for e in els {
        match e {
            El::V { id, p, n, v } => parts.push(json!({"id": id, "type": "vdc", "pins": [pt(p, &mut nets), pt(n, &mut nets)], "p": {"v": v}})),
            El::Pwl { id, p, n, pts } => {
                let points: Vec<Value> = pts.iter().map(|(t, v)| json!([t, v])).collect();
                parts.push(json!({"id": id, "type": "vpwl", "pins": [pt(p, &mut nets), pt(n, &mut nets)], "p": {"points": points}}));
            }
            El::R { id, a, b, r } => parts.push(json!({"id": id, "type": "res", "pins": [pt(a, &mut nets), pt(b, &mut nets)], "p": {"r": r}})),
            El::C { id, a, b, c } => parts.push(json!({"id": id, "type": "cap", "pins": [pt(a, &mut nets), pt(b, &mut nets)], "p": {"c": c}})),
            El::Mos { id, d, g, s } => parts.push(json!({"id": id, "type": "nmos", "pins": [pt(d, &mut nets), pt(g, &mut nets), pt(s, &mut nets)], "p": {"vto": 1.8, "kp": 30.0, "lambda": 0.01, "bodyDiode": 1}})),
            El::Xb(net) => parts.push(json!({"id": format!("R{net}"), "type": "res", "pins": [pt(net, &mut nets), pt("0", &mut nets)], "p": {"r": 1e6}})),
        }
    }
    let dn: Vec<Value> = ens.iter().map(|n| json!(pt(n, &mut nets))).collect();
    parts.push(json!({"id": "U1", "type": "hsctl", "variant": variant, "pins": dn, "p": params}));
    parts.push(json!({"id": "GND", "type": "gnd", "pins": [[0, 0]]}));
    let labels: Vec<Value> = nets.iter().enumerate().skip(1).map(|(k, n)| json!({"name": n, "at": [(k as i32) * 4, 0]})).collect();
    (json!({"bsc": 1, "name": "hsctl bench", "parts": parts, "wires": [], "labels": labels}), nets)
}

// -------------------------------------------------------------------------------------------------- vendor model

pub struct Vendor {
    pub native_name: String,
    pub native: Deck,
    pub raw: Deck,
    /// the subcircuit instantiated in the converted deck (the inner parameterised model when the wrapper has no params)
    pub target: String,
    /// parameters on the X line (`Rsense`, `Rpwr`)
    pub x_params: Vec<(String, String)>,
}

fn subckt_defs(lines: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        if t.to_ascii_lowercase().starts_with(".subckt") {
            let mut card = t.to_string();
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim_start().starts_with('+') {
                card.push(' ');
                card.push_str(lines[j].trim_start().trim_start_matches('+'));
                j += 1;
            }
            let toks: Vec<&str> = card.split_whitespace().collect();
            if toks.len() >= 2 {
                let name = toks[1].to_string();
                let mut keys = vec![];
                let low = card.to_ascii_lowercase();
                if let Some(pos) = low.find("params:") {
                    for tok in card[pos + 7..].split_whitespace() {
                        if let Some((k, _)) = tok.split_once('=') {
                            keys.push(k.trim_matches(',').to_ascii_lowercase());
                        }
                    }
                }
                out.push((name, keys));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn norm_name(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// Load the vendor subcircuit: raw closure, converted deck and the inner subcircuit to instantiate (a converted TI
/// deck wraps the parameterised model in a no-parameter subcircuit of the same name).
pub fn load_vendor(job: &EquivJob, want: &[&str]) -> Result<Vendor, String> {
    let mut lib = Library::with_search(crate::catalog::default_search_dirs());
    let Some(fid) = lib.load_file(&job.path) else { return Err(format!("cannot read {}", job.path.display())) };
    let def = lib
        .at_line(fid, job.line)
        .or_else(|| lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt))
        .or_else(|| lib.subckts.iter().position(|s| s.file == fid && s.parent.is_none()).map(DefRef::Subckt));
    let Some(def) = def else { return Err(format!("no subcircuit in {}", job.path.display())) };
    let (sub, declared) = match def {
        DefRef::Subckt(i) => {
            let s = &lib.subckts[i];
            (s.name.clone(), s.params.iter().map(|p| p.key.to_ascii_lowercase()).collect::<Vec<_>>())
        }
        DefRef::Model(_) => return Err("the vendor model is a .model card, not a subcircuit".into()),
    };
    let raw = closure_full(&mut lib, def);
    if let Some((_, _, m)) = &raw.encrypted {
        return Err(format!("encrypted vendor model: {m}"));
    }
    if let Some((m, _, _)) = raw.missing.first() {
        return Err(format!("`{m}` is used but defined nowhere"));
    }
    let dialect = lib.files[fid].features.dialect().to_string();
    let conv = convert(&lib, &raw, &dialect);
    if let Some(d) = conv.unsupported() {
        return Err(format!("converted deck cannot represent the model: {}", d.message));
    }
    let native_name = conv.native_name(&sub).to_string();
    // the parameters passed on the X line: the model's own `Rsense` / `Rpwr` (declared on the raw subcircuit)
    let mut x_params: Vec<(String, String)> = vec![];
    let mut x_keys: Vec<String> = vec![];
    // the shunt and power-limit parameter names differ between models: `Rsense`/`Rpwr` (LM25061, LM5069) and
    // `R_sense`/`R_pwr` (LM25069)
    for (group, val) in [(&["rsense", "r_sense"][..], "0.01"), (&["rpwr", "r_pwr"][..], "200k")] {
        if group.iter().any(|k| want.contains(k)) {
            if let Some(k) = group.iter().find(|k| declared.iter().any(|d| d == *k)) {
                x_params.push((k.to_string(), val.to_string()));
                x_keys.push(k.to_string());
            }
        }
    }
    // the converted model that declares those parameters (the public wrapper carries none)
    let defs = subckt_defs(&conv.deck.lines);
    let has_all = |keys: &[String]| keys.iter().all(|w| defs.iter().any(|(n, k)| n.eq_ignore_ascii_case(&native_name) && k.contains(w)) || defs.iter().any(|(_, k)| k.contains(w)));
    let target = if x_keys.is_empty() {
        native_name.clone()
    } else if has_all(&x_keys) {
        let nm = norm_name(&native_name);
        defs.iter()
            .find(|(n, k)| k.iter().any(|x| x_keys.contains(x)) && norm_name(n).starts_with(&nm))
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| native_name.clone())
    } else {
        return Err(format!("the model does not declare the bench parameters {} (the power limit cannot be raised)", x_keys.join(", ")));
    };
    Ok(Vendor { native_name, native: conv.deck.clone(), raw, target, x_params })
}

fn bench_lines(els: &[El], xnets: &[String], nodes: &[String], target: &str, x_params: &[(String, String)]) -> Vec<String> {
    let mut l: Vec<String> = vec![
        ".options reltol=1e-3 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=1000 itl2=500 itl4=50 method=gear".into(),
        ".model NCH NMOS(level=1 vto=1.8 kp=30 lambda=0.01 IS=1e-12)".into(),
    ];
    for e in els {
        l.push(e.spice());
    }
    let mut xl = format!("XU1 {} {}", nodes.join(" "), target);
    for (k, v) in x_params {
        xl.push_str(&format!(" {k}={v}"));
    }
    l.push(xl);
    // save every net of the bench and the source / resistor currents read by the measurement
    let mut keys: Vec<String> = vec![];
    let mut seen: Vec<&str> = vec![];
    for e in els {
        let names: Vec<&str> = match e {
            El::V { p, n, .. } | El::Pwl { p, n, .. } => vec![*p, *n],
            El::R { a, b, .. } | El::C { a, b, .. } => vec![*a, *b],
            El::Mos { d, g, s, .. } => vec![*d, *g, *s],
            El::Xb(_) => vec![],
        };
        for n in names {
            if n != "0" && !seen.contains(&n) {
                seen.push(n);
                keys.push(format!("v({n})"));
            }
        }
    }
    for id in ["V1", "VCTRL", "RSNS", "VS"] {
        if els.iter().any(|e| matches!(e, El::V { id: i, .. } | El::Pwl { id: i, .. } | El::R { id: i, .. } if *i == id)) {
            keys.push(format!("i({})", id.to_ascii_lowercase()));
        }
    }
    let _ = xnets;
    l.push(format!(".save {}", keys.join(" ")));
    l
}

fn short(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(220).collect()
}

/// The tail of a long ngspice message (the reason comes after the operating-point table).
fn short_tail(s: &str) -> String {
    let t: Vec<char> = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    let n = t.len();
    if n > 280 {
        t[n - 280..].iter().collect()
    } else {
        t.into_iter().collect()
    }
}

/// Run the vendor model on the bench. The hot-swap models run the converted deck first (their `VSWITCH` helpers carry
/// explicit `VON`/`VOFF`), the ideal-diode models the raw PSpice text in ngspice's PSpice compatibility mode first:
/// those models set their comparators with PSpice `VSWITCH` `VT`/`VH` (OFF at 1.47 V +/- 0.16 V, reverse at
/// 27 mV +/- 10 mV, nFGD at 302.5 mV +/- 95 mV), which the converted deck does not carry on this base (the converter
/// reads `VON`/`VOFF` only), and the raw text is both correct and faster. The other path is the fallback.
fn run_vendor(v: &Vendor, els: &[El], nodes: &[String], kind: Kind, timeout: Duration) -> Result<Plot, String> {
    let tb = match kind {
        Kind::Ideal => (IDEAL_TSTEP, IDEAL_STOP, IDEAL_TMAX),
        _ => (HOT_TSTEP, HOT_STOP, HOT_TMAX),
    };
    let mk = |raw: bool| -> Vec<String> {
        // raw text: no X-line parameters (the bench uses the model defaults, Rsense 0.01 matches the shunt)
        let mut lines = if raw { bench_lines(els, &[], nodes, &v.native_name, &[]) } else { bench_lines(els, &[], nodes, &v.target, &v.x_params) };
        lines.push(format!(".tran {} {} 0 {}", fmt_num(tb.0), fmt_num(tb.1), fmt_num(tb.2)));
        lines.push(".end".into());
        lines
    };
    let raw = || {
        let l = mk(true);
        let a = assemble(&v.raw, "hsctl bench", &l);
        ng::run(&a.lines, Mode::Ltpsa, timeout)
    };
    let native = || {
        let l = mk(false);
        let a = assemble(&v.native, "hsctl bench", &l);
        ng::run(&a.lines, Mode::Native, timeout)
    };
    if kind == Kind::Ideal {
        match raw() {
            Ok(p) => Ok(p),
            Err(e1) => match native() {
                Ok(p) => Ok(p),
                Err(e2) => Err(format!("raw: {}; converted: {}", short_tail(&e1.message), short_tail(&e2.message))),
            },
        }
    } else {
        match native() {
            Ok(p) => Ok(p),
            Err(e1) => match raw() {
                Ok(p) => Ok(p),
                Err(e2) => Err(format!("converted: {}; raw: {}", short_tail(&e1.message), short_tail(&e2.message))),
            },
        }
    }
}

/// Run the fitted engine block on the same bench.
fn run_engine(els: &[El], ens: &[&str; 11], variant: &str, params: &Value, stop: f64, tmax: f64) -> Result<Plot, String> {
    let (b, _) = bsc(els, ens, variant, params);
    let c = bs_engine::load(&b.to_string()).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let o = bs_engine::analysis::SimOptions { reltol: 1e-3, ..Default::default() };
    let w = bs_engine::analysis::tran_with(&c, stop, tmax, &o).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let mut p = Plot::default();
    p.x = w.t.clone();
    for s in &w.series {
        p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
    }
    Ok(p)
}

// -------------------------------------------------------------------------------------------------- measurement

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn interp(x: &[f64], y: &[f64], t: f64) -> f64 {
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    if t <= x[0] {
        return y[0];
    }
    if t >= x[x.len() - 1] {
        return y[y.len() - 1];
    }
    let i = x.partition_point(|&u| u < t).min(x.len() - 1);
    if i == 0 {
        return y[0];
    }
    let (t0, t1) = (x[i - 1], x[i]);
    if t1 <= t0 {
        return y[i];
    }
    y[i - 1] + (y[i] - y[i - 1]) * (t - t0) / (t1 - t0)
}

/// Mean of `y` over the window `[t0, t1]`.
fn win_mean(x: &[f64], y: &[f64], t0: f64, t1: f64) -> f64 {
    let a = x.partition_point(|&u| u < t0);
    let b = x.partition_point(|&u| u <= t1);
    if b <= a || y.len() < b {
        return 0.0;
    }
    mean(&y[a..b])
}

/// First time after `t0` where `y` crosses `level` in the given direction.
fn tcross(x: &[f64], y: &[f64], level: f64, t0: f64, rising: bool) -> Option<f64> {
    if x.len() != y.len() || x.is_empty() {
        return None;
    }
    let a = x.partition_point(|&u| u < t0);
    for i in a + 1..x.len() {
        let (p, q) = (y[i - 1], y[i]);
        let ok = if rising { p < level && q >= level } else { p > level && q <= level };
        if ok && q != p {
            return Some(x[i - 1] + (x[i] - x[i - 1]) * (level - p) / (q - p));
        }
    }
    None
}

/// Epoch of the enable ramp: before it the part is off.
const EN_RAMP_START: f64 = 0.2e-3;

/// Figures read from one bench run. Unused fields stay 0.
#[derive(Clone, Debug, Default)]
pub struct M {
    /// output voltage at the end (V)
    pub vout: f64,
    /// in-rush peak: the largest input current of the run (A)
    pub i_peak: f64,
    /// mean current in the current-limit window (HotCl) (A)
    pub i_lim: f64,
    /// mean shunt voltage in the current-limit window (HotCl) (V)
    pub vs_lim: f64,
    /// gate-to-source voltage at the end (V)
    pub vgs: f64,
    /// time the output first reaches 90 % of its final value (s)
    pub t_on: f64,
    /// enable / OFF voltage at the gate onset / gate fall (V)
    pub v_en: f64,
    /// power-good edge time (s) and the FB / VDS value at the edge (V)
    pub t_pgd: f64,
    pub x_pgd: f64,
    /// power-good pin voltage at the end (V)
    pub pgd_end: f64,
    /// timer charge / discharge currents (A)
    pub it_chg: f64,
    pub it_dis: f64,
    /// supply current on / off (A)
    pub iq: f64,
    pub iq_off: f64,
    /// ideal diode: forward drop, gate drive above IN, reverse current, gate-off / re-enable times, OFF voltages
    pub drop: f64,
    pub vg_on: f64,
    pub rev: f64,
    pub t_off: f64,
    pub v_off: f64,
    pub t_re: f64,
    /// nFGD level in the OFF window (V)
    pub fgd_off: f64,
    /// gate charge current from the gate ramp (A)
    pub ig_on: f64,
}

/// Interpolated value of a plot vector at `t`.
fn pv(p: &Plot, k: &str, t: f64) -> f64 {
    p.get(k).map(|y| interp(&p.x, y, t)).unwrap_or(0.0)
}

/// Gate charge current from the gate ramp: the slope of `V(GATE)` between 0.4 V and 1.4 V while the FET is still off
/// (before its threshold) times the gate capacitor; `None` when the ramp is not found.
fn gate_ramp_current(p: &Plot, cgate: f64, vgs: impl Fn(&Plot, f64) -> f64) -> Option<(f64, f64, f64)> {
    let g = p.get("v(gate)")?;
    let x = &p.x;
    // build the gate-source series from the closure (the gate relative to OUT or IN)
    let gs: Vec<f64> = x.iter().map(|&t| vgs(p, t)).collect();
    let _ = g;
    let t1 = tcross(x, &gs, 0.4, EN_RAMP_START, true)?;
    let t2 = tcross(x, &gs, 1.4, t1, true)?;
    if t2 <= t1 {
        return None;
    }
    Some((cgate * 1.0 / (t2 - t1), t1, t2))
}

/// Measure one hot-swap bench run (`HotCl` or `HotVds`).
pub fn measure_hot(p: &Plot, kind: Kind, has_fb: bool) -> Option<M> {
    let x = &p.x;
    if x.len() < 50 {
        return None;
    }
    let t_end = *x.last()?;
    let out = p.get("v(out)")?;
    let gate = p.get("v(gate)")?;
    let en = p.get("v(en)")?;
    let timer = p.get("v(timer)")?;
    let pgd = p.get("v(pgd)")?;
    let i1 = p.get("i(v1)")?;
    let rctrl = p.get("i(vctrl)")?;
    let vinc = p.get("v(vinc)")?;
    let sense = p.get("v(sense)")?;
    let mut m = M::default();
    m.vout = win_mean(x, out, 0.9 * t_end, t_end);
    m.i_peak = i1.iter().map(|v| v.abs()).fold(0.0, f64::max);
    m.vgs = win_mean(x, &x.iter().map(|&t| pv(p, "v(gate)", t) - pv(p, "v(out)", t)).collect::<Vec<_>>(), 0.9 * t_end, t_end);
    m.t_on = tcross(x, out, 0.9 * m.vout, EN_RAMP_START, true)?;
    // supply current: the controller VIN pin current less the PGD pull-up (100 kOhm to the controller supply), which
    // flows through the VIN pin of the bench's 0 V source while the open-drain output is low
    let pull = |t: f64| ((pv(p, "v(vinc)", t) - pv(p, "v(pgd)", t)) / 100e3).max(0.0);
    let pull_end = (0..5).map(|i| pull(t_end * (0.9 + 0.02 * i as f64))).sum::<f64>() / 5.0;
    m.iq = (win_mean(x, rctrl, 0.9 * t_end, t_end).abs() - pull_end).max(0.0);
    let pull_off = (0..5).map(|i| pull(0.05e-3 + 0.02e-3 * i as f64)).sum::<f64>() / 5.0;
    m.iq_off = (win_mean(x, rctrl, 0.05e-3, 0.15e-3).abs() - pull_off).max(0.0);
    // gate onset: extrapolate the gate ramp back to its off level (the vendor model's gate low clamp is about
    // 0.1 V, the block's 0 V) and read the enable voltage where the ramp starts
    let g0 = win_mean(x, gate, 0.10e-3, 0.18e-3);
    let t1 = tcross(x, gate, g0 + 0.4, EN_RAMP_START, true)?;
    let t2 = tcross(x, gate, g0 + 0.8, t1, true)?;
    let ramp = 0.4 / (t2 - t1).max(1e-12);
    let t_g = t1 - 0.4 / ramp;
    m.v_en = interp(x, en, t_g);
    // gate charge current: gate-to-source ramp between 0.4 and 1.4 V (the FET is still off: Vgs < 1.8 V)
    let (ig, _, _) = gate_ramp_current(p, CGATE, |p, t| pv(p, "v(gate)", t) - pv(p, "v(out)", t))?;
    m.ig_on = ig;
    // power good: the pinned end level is the "good" level (PGD high, nPGD low); the edge is the first crossing of
    // half the pull-up rail
    m.pgd_end = win_mean(x, pgd, 0.9 * t_end, t_end);
    let rail = interp(x, vinc, 0.9 * t_end);
    let rising = m.pgd_end > 0.5 * rail;
    m.t_pgd = tcross(x, pgd, 0.5 * rail, EN_RAMP_START, rising)?;
    m.x_pgd = if has_fb {
        // the model's FB pin carries a 22 uA hysteresis current once the feedback comparator has tripped: the
        // threshold the block (which draws no FB current) has to compare is the divider voltage just BEFORE the
        // edge, i.e. 2 us before the power-good transition
        p.get("v(fb)").map(|y| interp(x, y, m.t_pgd - 2e-6)).unwrap_or(0.0)
    } else {
        pv(p, "v(sense)", m.t_pgd) - pv(p, "v(out)", m.t_pgd)
    };
    // timer currents: the slope of V(TIMER) in the fault window times C_TIMER
    let vsense: Vec<f64> = x.iter().map(|&t| pv(p, "v(vinc)", t) - pv(p, "v(sense)", t)).collect();
    let vds: Vec<f64> = x.iter().map(|&t| pv(p, "v(sense)", t) - pv(p, "v(out)", t)).collect();
    let (w0, w1) = match kind {
        Kind::HotCl => {
            // the current-limit plateau: where the shunt voltage is above 80 % of its peak
            let vmax = vsense.iter().cloned().fold(0.0, f64::max);
            if vmax <= 0.01 {
                return None;
            }
            let ta = tcross(x, &vsense, 0.8 * vmax, EN_RAMP_START, true)?;
            let tb = tcross(x, &vsense, 0.8 * vmax, ta, false).unwrap_or(m.t_pgd);
            (ta, tb.max(ta + 2e-5))
        }
        _ => {
            // the VDS fault: V(SENSE) > V(OUT) while the output is still below the sense pin
            let ta = t_g + 0.02e-3;
            let tb = (m.t_pgd - 0.03e-3).max(ta + 0.1e-3);
            (ta, tb)
        }
    };
    let (ta, tb) = (w0, w1);
    let (t1, t2) = (ta + 0.3 * (tb - ta), ta + 0.7 * (tb - ta));
    let slope = (interp(x, timer, t2) - interp(x, timer, t1)) / (t2 - t1).max(1e-12);
    m.it_chg = slope * CTIMER;
    let (d0, d1) = (0.9 * t_end, t_end);
    let dslope = (interp(x, timer, d1) - interp(x, timer, d0)) / (d1 - d0).max(1e-12);
    m.it_dis = (-dslope * CTIMER).max(0.0);
    if kind == Kind::HotCl {
        m.vs_lim = win_mean(x, &vsense, t1, t2);
        m.i_lim = win_mean(x, &i1.iter().map(|v| v.abs()).collect::<Vec<_>>(), t1, t2);
    }
    let _ = (sense, vds);
    Some(m)
}

/// Measure one ideal-diode bench run.
pub fn measure_ideal(p: &Plot, has_fgd: bool) -> Option<M> {
    let x = &p.x;
    if x.len() < 50 {
        return None;
    }
    let t_end = *x.last()?;
    let out = p.get("v(out)")?;
    let i1 = p.get("i(v1)")?;
    let mut m = M::default();
    let gs: Vec<f64> = x.iter().map(|&t| pv(p, "v(gate)", t) - pv(p, "v(in)", t)).collect();
    let drop: Vec<f64> = x.iter().map(|&t| pv(p, "v(in)", t) - pv(p, "v(out)", t)).collect();
    m.vout = win_mean(x, out, 0.3e-3, 0.65e-3);
    m.drop = win_mean(x, &drop, 0.3e-3, 0.65e-3);
    m.vg_on = win_mean(x, &gs, 0.3e-3, 0.65e-3);
    m.t_on = tcross(x, out, 0.9 * m.vout, 0.03e-3, true)?;
    m.rev = (0..i1.len()).filter(|&i| x[i] > 1.36e-3 && x[i] < 1.58e-3).map(|i| i1[i].abs()).fold(0.0, f64::max);
    m.iq = p.get("i(vs)").map(|y| win_mean(x, y, 0.3e-3, 0.65e-3).abs()).unwrap_or(0.0);
    let (ig, _, _) = gate_ramp_current(p, CGATE, |p, t| pv(p, "v(gate)", t) - pv(p, "v(in)", t))?;
    m.ig_on = ig;
    // OFF: the gate falls to IN while OFF rises (0.70-0.85 ms); re-enable after the OFF fall (1.05-1.20 ms)
    m.t_off = tcross(x, &gs, 0.5, 0.70e-3, false)?;
    m.v_off = pv(p, "v(off)", m.t_off);
    m.t_re = tcross(x, &gs, 0.06, 1.05e-3, true)?;
    m.v_en = m.v_off;
    m.fgd_off = if has_fgd { p.get("v(fgd)").map(|y| win_mean(x, y, 0.9e-3, 1.0e-3)).unwrap_or(0.0) } else { 0.0 };
    let _ = t_end;
    Some(m)
}

/// Short description of a plot for the reasons.
pub fn plot_summary(p: &Plot) -> String {
    let n = p.x.len();
    let t_end = p.x.last().copied().unwrap_or(0.0);
    let mut keys: Vec<&String> = p.v.keys().collect();
    keys.sort();
    let val = |k: &str| p.get(k).and_then(|v| v.last().copied()).map(|x| format!("{x:.3}")).unwrap_or_else(|| "-".into());
    format!(
        "{} points to {:.3} ms; end out {} gate {} pgd {} fb {} on {} fault {}; keys {:?}",
        n,
        t_end * 1e3,
        val("v(out)"),
        val("v(gate)"),
        val("v(pgd)"),
        val("v(fb)"),
        val("@u1[on]"),
        val("@u1[fault]"),
        keys
    )
}

fn rel_err(live: f64, vendor: f64, floor: f64) -> f64 {
    (live - vendor).abs() / vendor.abs().max(floor).max(1e-12)
}

fn sig4(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

// -------------------------------------------------------------------------------------------------------- plan

/// Template constants of one part: the model's own figures that the bench does not exercise (named in `detail`).
struct Plan {
    k_cl: f64,
    ig_off: f64,
    ig_flt: f64,
    r_off: f64,
    v_por: f64,
    v_ovlo: f64,
    i_sense: f64,
    retry: bool,
    timer_src: u8,
    pgd_src: u8,
    pgd_low: bool,
    v_timer: f64,
    v_timer_rst: f64,
    v_en_hys: f64,
    vg_max_not_measured: f64,
    v_fgd: f64,
    v_fgd_hys: f64,
    r_pgd_on: f64,
    it_dis_fallback: f64,
}

fn plan_of(kind: Kind, mpn: &str, pins: &[String]) -> Plan {
    let up = mpn.to_ascii_uppercase();
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let retry = up.contains("RESTART") || up.contains("-1");
    match kind {
        Kind::HotCl => {
            let lm5069 = up.starts_with("LM5069");
            let lm25061 = up.starts_with("LM25061");
            Plan {
                k_cl: if lm5069 { 0.0086 } else { 0.054 },
                ig_off: 2e-3,
                ig_flt: if lm5069 { 0.2 } else { 2e-3 },
                r_off: 1.0,
                v_por: if lm5069 { 7.6 } else { 2.6 },
                v_ovlo: if has("ovlo") || has("ovp") { 2.5 } else { 0.0 },
                i_sense: 0.0,
                retry,
                timer_src: 0,
                pgd_src: if has("fb") { 0 } else { 1 },
                pgd_low: false,
                v_timer: 1.72,
                v_timer_rst: 0.3,
                v_en_hys: 0.1,
                vg_max_not_measured: 0.0,
                v_fgd: 0.0,
                v_fgd_hys: 0.0,
                r_pgd_on: if lm25061 { 7.5 } else { 30.0 },
                it_dis_fallback: 2.5e-6,
            }
        }
        Kind::HotVds => Plan {
            k_cl: 0.0,
            ig_off: 2.2e-3,
            ig_flt: 80e-3,
            r_off: 1.0,
            v_por: 5.1,
            v_ovlo: 2.0,
            i_sense: 16e-6,
            retry: false,
            timer_src: 1,
            pgd_src: 1,
            pgd_low: true,
            v_timer: 2.0,
            v_timer_rst: 0.3,
            v_en_hys: 0.1,
            vg_max_not_measured: 0.0,
            v_fgd: 0.0,
            v_fgd_hys: 0.0,
            r_pgd_on: 1.0,
            it_dis_fallback: 6e-3,
        },
        Kind::Ideal => Plan {
            k_cl: 0.0,
            ig_off: 1.0,
            ig_flt: 1.0,
            r_off: 1.5,
            v_por: 4.8,
            v_ovlo: 0.0,
            i_sense: 0.0,
            retry: false,
            timer_src: 2,
            pgd_src: 0,
            pgd_low: false,
            v_timer: 0.0,
            v_timer_rst: 0.0,
            // PSpice VSWITCH VT/VH: OFF closes at 1.47 + 0.16 V and releases at 1.47 - 0.16 V (0.32 V hysteresis)
            v_en_hys: 0.32,
            vg_max_not_measured: 18.0,
            // nFGD: FWD closes at 302.5 + 95 mV, releases at 302.5 - 95 mV
            v_fgd: if has("nfgd") || has("fgd_n") { 0.3975 } else { 0.0 },
            v_fgd_hys: 0.19,
            r_pgd_on: 630.0,
            it_dis_fallback: 0.0,
        },
    }
}

// --------------------------------------------------------------------------------------------------------- fit

/// One fit: the record fields plus the numbers behind them.
pub struct Fit {
    pub equiv: Value,
    pub err: f64,
    pub limit: f64,
    pub over_limit: bool,
    pub how: String,
    pub detail: String,
}

/// Fit one catalog entry: load the vendor model, run the bench, measure, fit the block parameters from the vendor
/// run, run the block on the same bench and compare. `Err` is a load error (no ngspice run); `Ok(None)` with `why`
/// is a part this bench does not fit or a run that failed.
pub fn fit_entry(job: &EquivJob, pins: &[String], timeout_s: u64, why: &mut String) -> Result<Option<EquivOut>, String> {
    let Some(kind) = kind_of(pins) else {
        *why = "not an external-FET hot-swap or ideal-diode controller this bench covers".into();
        return Ok(None);
    };
    let plan = plan_of(kind, &job.mpn, pins);
    let want: &[&str] = if kind == Kind::HotCl { &["rsense", "rpwr"] } else { &[] };
    let vendor = match load_vendor(job, want) {
        Ok(v) => v,
        Err(m) => {
            *why = m;
            return Ok(None);
        }
    };
    let mut unknown: Vec<String> = vec![];
    let (ens, vnets) = bench_wiring(kind, pins, &mut unknown);
    let els = bench_els(kind, pins, &unknown);
    let timeout = Duration::from_secs(timeout_s.max(120));
    let vplot = match run_vendor(&vendor, &els, &vnets, kind, timeout) {
        Ok(p) => p,
        Err(m) => {
            *why = format!("the vendor bench failed: {m}");
            return Ok(None);
        }
    };
    let has_fb = pins.iter().any(|p| norm_pin(p) == "fb");
    let has_fgd = pins.iter().any(|p| norm_pin(p) == "nfgd" || norm_pin(p) == "fgd_n");
    let mv = match kind {
        Kind::Ideal => measure_ideal(&vplot, has_fgd),
        _ => measure_hot(&vplot, kind, has_fb),
    };
    let Some(mv) = mv else {
        *why = format!("no figures in the vendor run ({})", plot_summary(&vplot));
        return Ok(None);
    };
    // the fitted engine parameters (every figure the block runs with is written into the record)
    let variant = if kind == Kind::Ideal { "ideal_diode" } else { "hotswap" };
    let map = engine_map(pins);
    let (p, eq) = build_params(kind, &job.mpn, pins, &plan, &mv);
    let stop = if kind == Kind::Ideal { IDEAL_STOP } else { HOT_STOP };
    let eplot = match run_engine(&els, &ens, variant, &p, stop, 2e-6) {
        Ok(pl) => pl,
        Err(m) => {
            *why = format!("the fitted block did not run on the bench: {}", short(&m));
            return Ok(None);
        }
    };
    let ml = match kind {
        Kind::Ideal => measure_ideal(&eplot, has_fgd),
        _ => measure_hot(&eplot, kind, has_fb),
    };
    let Some(ml) = ml else {
        *why = format!("no figures in the fitted-block run ({})", plot_summary(&eplot));
        return Ok(None);
    };
    let f = combine(kind, &job.mpn, pins, &plan, &map, &mv, &ml, &p, &eq, timeout_s);
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "hsctl".into(),
        equiv: Some(f.equiv),
        err: sig4(f.err),
        max: f.limit,
        band: (0.0, 0.0),
        limit: f.limit,
        over_limit: f.over_limit,
        how: f.how,
        detail: f.detail,
        ..Default::default()
    }))
}

/// The engine parameters of the record, fitted from the vendor run, and the text that names every figure.
fn build_params(kind: Kind, mpn: &str, pins: &[String], plan: &Plan, v: &M) -> (Value, Value) {
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let mut p = serde_json::Map::new();
    let mut set = |k: &str, x: f64| {
        p.insert(k.into(), json!(sig4(x)));
    };
    match kind {
        Kind::Ideal => {
            let k_fb = 0.050;
            let ig = v.ig_on.clamp(5e-6, 200e-6);
            let v_fwd = v.drop + ig / k_fb;
            set("ig_on", ig);
            set("ig_off", plan.ig_off);
            set("ig_flt", plan.ig_flt);
            set("r_off", plan.r_off);
            set("vg_max", plan.vg_max_not_measured);
            set("iq", v.iq.max(1e-8));
            set("iq_off", 0.0);
            set("v_en", v.v_off);
            set("v_en_hys", plan.v_en_hys);
            set("v_por", plan.v_por);
            // reverse comparator: OUT - IN above 27 + 10 mV closes, below 27 - 10 mV releases
            set("v_rev", 0.037);
            set("v_rev_hys", 0.020);
            set("v_fwd", v_fwd.max(1e-4));
            set("k_fb", k_fb);
            set("i_fb_max", 50e-6);
            set("v_fgd", plan.v_fgd);
            set("v_fgd_hys", plan.v_fgd_hys);
            set("r_pgd_on", plan.r_pgd_on);
            set("r_pgd_off", 100e6);
            set("pgd_src", 0.0);
            set("pgd_low", 0.0);
            set("timer_src", 2.0);
            set("it_chg", 0.0);
            set("it_dis", 0.0);
        }
        _ => {
            let ig = v.ig_on.clamp(5e-6, 500e-6);
            let vcl = if kind == Kind::HotCl { (v.vs_lim - ig / plan.k_cl).clamp(0.005, 0.5) } else { 0.0 };
            let it_dis = if v.it_dis > 2e-7 { v.it_dis.min(0.5) } else { plan.it_dis_fallback };
            set("ig_on", ig);
            set("ig_off", plan.ig_off);
            set("ig_flt", plan.ig_flt);
            set("r_off", plan.r_off);
            set("vg_max", v.vgs.max(1.0));
            set("vcl", vcl);
            set("k_cl", if kind == Kind::HotCl { plan.k_cl } else { 0.0 });
            set("iq", v.iq.max(1e-8));
            set("iq_off", v.iq_off.max(0.0));
            set("v_en", v.v_en.max(0.05));
            set("v_en_hys", plan.v_en_hys);
            set("v_ovlo", if plan.v_ovlo > 0.0 { plan.v_ovlo } else { 0.0 });
            set("v_por", plan.v_por);
            set("it_chg", v.it_chg.max(1e-9));
            set("it_norm", 0.0);
            set("it_dis", it_dis);
            set("v_timer", plan.v_timer);
            set("v_timer_rst", plan.v_timer_rst);
            set("i_sense", plan.i_sense);
            set("pgd_src", plan.pgd_src as f64);
            set("v_pgd", v.x_pgd.max(0.0));
            set("pgd_low", if plan.pgd_low { 1.0 } else { 0.0 });
            set("retry", if plan.retry { 1.0 } else { 0.0 });
            set("timer_src", plan.timer_src as f64);
            set("r_pgd_on", plan.r_pgd_on);
            set("r_pgd_off", 100e6);
        }
    }
    let _ = (mpn, has);
    let eq = json!({"type": "hsctl", "variant": if kind == Kind::Ideal { "ideal_diode" } else { "hotswap" }, "approx": true});
    (Value::Object(p), eq)
}

/// Build the record: the engine pin map, the error over the figures both runs give, the `how` and the long `detail`.
#[allow(clippy::too_many_arguments)]
fn combine(kind: Kind, mpn: &str, pins: &[String], plan: &Plan, map: &[usize; 11], v: &M, l: &M, p: &Value, eq: &Value, timeout_s: u64) -> Fit {
    let mut e = vec![];
    let mut items: Vec<(&'static str, f64, f64, f64, f64)> = vec![]; // (name, vendor, live, err, floor)
    let mut add = |name: &'static str, vendor: f64, live: f64, floor: f64| {
        let er = rel_err(live, vendor, floor);
        items.push((name, vendor, live, er, floor));
        e.push(er);
    };
    add("output", v.vout, l.vout, 1e-6);
    match kind {
        Kind::Ideal => {
            add("forward drop", v.drop, l.drop, 0.005);
            add("gate drive", v.vg_on, l.vg_on, 0.2);
            add("reverse current", v.rev, l.rev, 1e-4);
            add("90 % output time", v.t_on, l.t_on, 0.05e-3);
            add("OFF threshold", v.v_en, l.v_en, 0.05);
            add("gate-off time", v.t_off, l.t_off, 0.05e-3);
            add("re-enable time", v.t_re, l.t_re, 0.05e-3);
            add("supply current", v.iq, l.iq, 10e-6);
            add("gate charge current", v.ig_on, l.ig_on, 5e-6);
        }
        _ => {
            add("in-rush peak", v.i_peak, l.i_peak, 0.05);
            if kind == Kind::HotCl {
                add("current limit", v.i_lim, l.i_lim, 0.05);
            }
            add("gate drive", v.vgs, l.vgs, 0.2);
            add("90 % output time", v.t_on, l.t_on, 0.05e-3);
            add("enable threshold", v.v_en, l.v_en, 0.05);
            add("power-good edge", v.t_pgd, l.t_pgd, 0.05e-3);
            add("supply current", v.iq, l.iq, 10e-6);
            add("gate charge current", v.ig_on, l.ig_on, 5e-6);
            add("timer charge current", v.it_chg, l.it_chg, 1e-6);
        }
    }
    let mut err = e.iter().cloned().fold(0.0, f64::max);
    // a wrong power-good / nFGD end state is a wrong function, not an error percentage
    let rail = 12.0;
    let pgd_ok = if kind == Kind::Ideal {
        // the nFGD flag (when the part has one): low in the OFF window, high when the FET is enhanced
        plan.v_fgd <= 0.0 || (v.fgd_off < 1.0) == (l.fgd_off < 1.0)
    } else {
        (v.pgd_end > 0.5 * rail) == (l.pgd_end > 0.5 * rail)
    };
    if !pgd_ok {
        err = 1.0;
    }
    let limit = LIMIT;
    let over_limit = err > limit || !pgd_ok;
    let mut rec = eq.clone();
    if let Value::Object(m) = &mut rec {
        m.insert("pins".into(), json!(map));
        m.insert("p".into(), p.clone());
    }
    // the user text: the figures a user knows, then what is assumed / not modelled
    let mut t = HowText::new(if kind == Kind::Ideal { "Fitted to the vendor model on an ORing bench" } else { "Fitted to the vendor model on a hot-swap bench" });
    match kind {
        Kind::Ideal => {
            t.figure(format!("forward drop {:.0} mV", v.drop * 1e3));
            t.figure(format!("gate drive {:.2} V", v.vg_on));
            t.figure(format!("reverse current {:.2} uA", v.rev * 1e6));
            t.figure(format!("fit error {:.1} % of {:.0} %", err * 100.0, limit * 100.0));
            t.assumed(format!("reverse threshold {:.0} mV", 27.0));
            t.assumed("forward-drop loop gain 50 mS");
            t.not_modelled("OFF-pin hysteresis, gate clamp and supply POR are template values");
        }
        _ => {
            t.figure(format!("output {:.2} V", v.vout));
            if kind == Kind::HotCl {
                t.figure(format!("current limit {:.2} A", v.i_lim));
            } else {
                t.figure(format!("in-rush peak {:.1} A", v.i_peak));
            }
            t.figure(format!("gate drive {:.1} V", v.vgs));
            t.figure(format!("fit error {:.1} % of {:.0} %", err * 100.0, limit * 100.0));
            t.assumed(format!("enable threshold {:.2} V", v.v_en));
            t.assumed("fault-timer trip 1.72 V");
            t.not_modelled("power limit (PWR) and over-voltage threshold");
        }
    }
    let how = t.how();
    // the long detail: bench, pin map, the vendor and live figures, the error of each, templates and what was not measured
    let mut d = String::new();
    match kind {
        Kind::Ideal => d.push_str(&format!(
            "Vendor model (raw PSpice text, ngspice PSpice compatibility mode) on an ORing bench: VS {:.0} V, input PWL 0 -> {:.0} V over 0.05 ms, collapse at 1.35 ms, OFF pulse 5 V at 0.70-0.85 ms and released at 1.05-1.20 ms, R_in 0.01 Ohm, external NFET (level-1 NMOS, Vto 1.8 V, Kp 30, lambda 0.01, bulk at the source), C_GATE 1 nF, C_OUT 100 uF, load {:.0} Ohm, nFGD pull-up 100 kOhm to 5 V; .tran {} {} 0 {}.\n",
            VIN, VIN, RLOAD, fmt_num(IDEAL_TSTEP), fmt_num(IDEAL_STOP), fmt_num(IDEAL_TMAX)
        )),
        Kind::HotCl => d.push_str(&format!(
            "Vendor model on a hot-swap bench (current-limit form): VIN {:.0} V, a 0 V source in series with the controller VIN pin, shunt {:.0} mOhm VIN->SENSE, external NFET drain SENSE / source OUT / bulk OUT (level-1 NMOS, Vto 1.8 V, Kp 30, lambda 0.01), C_GATE 1 nF, C_OUT 100 uF, load {:.0} Ohm, timer capacitor {:.0} nF, PGD pull-up 100 kOhm, EN ramp 0 -> 3.5 V over 0.2-0.5 ms, model X-line parameters Rsense {:.3} Rpwr {:.0} kOhm (the FET power stays below the power limit); .tran {} {} 0 {}.\n",
            VIN, RSNS * 1e3, RLOAD, CTIMER * 1e9, RSNS, RPWR / 1e3, fmt_num(HOT_TSTEP), fmt_num(HOT_STOP), fmt_num(HOT_TMAX)
        )),
        Kind::HotVds => d.push_str(&format!(
            "Vendor model on a hot-swap bench (VDS-comparator form): VIN {:.0} V, a 0 V source in series with the controller VIN pin, {:.0} kOhm VIN->SENSE (the model's 16 uA SENSE bias sets the VDS threshold), external NFET drain VIN / source OUT / bulk OUT (level-1 NMOS, Vto 1.8 V, Kp 30, lambda 0.01), C_GATE 1 nF, C_OUT 100 uF, load {:.0} Ohm, timer capacitor {:.0} nF, nPGD pull-up 100 kOhm, EN and UVLO ramped 0 -> 3.5 V over 0.2-0.5 ms, OVP tied to ground; .tran {} {} 0 {}.\n",
            VIN, RS_VDS / 1e3, RLOAD, CTIMER * 1e9, fmt_num(HOT_TSTEP), fmt_num(HOT_STOP), fmt_num(HOT_TMAX)
        )),
    }
    d.push_str(&format!(
        "Pin map (engine pin -> subckt pin index, pins in catalog order): VIN {} GND {} GATE {} SENSE {} OUT {} EN {} TIMER {} PGD {} FB {} OVLO {} PWR {}.\n",
        map[0], map[1], map[2], map[3], map[4], map[5], map[6], map[7], map[8], map[9], map[10]
    ));
    for (name, vendor, live, er, floor) in &items {
        d.push_str(&format!(
            "{name}: vendor {:.6} / live {:.6} / error {:.2} %{}.\n",
            vendor,
            live,
            er * 100.0,
            if *er > limit { " (over the limit)" } else { "" }
        ));
        let _ = floor;
    }
    d.push_str(&format!("Worst error {:.2} % against the limit {:.0} %{}.\n", err * 100.0, limit * 100.0, if over_limit { " (over the limit)" } else { "" }));
    match kind {
        Kind::Ideal => {
            d.push_str(&format!(
                "Fitted from the vendor run: gate charge current {:.1} uA (gate-to-IN ramp between 0.4 and 1.2 V x 1 nF); forward-drop regulation point v_fwd {:.1} mV = measured forward drop {:.1} mV + ig_on / k_fb (k_fb 50 mS); OFF threshold {:.3} V = OFF voltage at the gate fall; supply current {:.1} uA on the VS pin.\n",
                v.ig_on * 1e6, (v.drop + v.ig_on / 0.050) * 1e3, v.drop * 1e3, v.v_off, v.iq * 1e6
            ));
            d.push_str(&format!(
                "The vendor model is run as raw PSpice text in ngspice's PSpice compatibility mode: its comparators use PSpice VSWITCH VT/VH (OFF closes at 1.47 + 0.16 V, releases at 1.47 - 0.16 V; reverse at 27 +/- 10 mV; nFGD at 302.5 +/- 95 mV), which the converted deck does not carry on this base. Templates from the vendor model (not exercised by this bench): gate clamp 18 V above IN, reverse threshold 37 mV (release 17 mV), OFF hysteresis 0.32 V (release at v_en - 0.32 V), forward-drop loop gain 50 mS and cap 50 uA, supply POR 4.8 V, nFGD threshold 397.5 mV (release 207.5 mV), gate pull-down 1.5 Ohm.\n"
            ));
            if plan.v_fgd > 0.0 {
                d.push_str("nFGD flag: measured low while OFF is high and the body diode conducts, high when the FET is enhanced; the state agrees between the vendor model and the block.\n");
            }
            d.push_str("Not measured: OFF-pin hysteresis, reverse-threshold accuracy (the input collapses in 1 us), temperature. Fit time budget ");
            d.push_str(&format!("{timeout_s} s per run.\n"));
        }
        _ => {
            d.push_str(&format!(
                "Fitted from the vendor run: gate charge current {:.1} uA (gate ramp 0.4-1.4 V x 1 nF); gate clamp {:.2} V above OUT; enable threshold {:.3} V at the gate onset; supply current {:.1} uA on / {:.1} uA off (VIN pin current through a 0 V source in series); power-good threshold {:.3} V on {} at the edge; timer charge current {:.2} uA and discharge current {:.2} uA from the TIMER slopes.\n",
                v.ig_on * 1e6, v.vgs, v.v_en, v.iq * 1e6, v.iq_off * 1e6, v.x_pgd,
                if plan.pgd_src == 0 { "FB" } else { "SENSE - OUT" },
                v.it_chg * 1e6, v.it_dis * 1e6
            ));
            if kind == Kind::HotCl {
                d.push_str(&format!(
                    "Current limit: shunt plateau {:.2} mV / {:.3} A; vcl {:.2} mV = plateau - ig_on / k_cl with k_cl {:.1} mS (the vendor model's current-limit amplifier gain); the block's loop then settles at the same plateau.\n",
                    v.vs_lim * 1e3, v.i_lim, (v.vs_lim - v.ig_on / plan.k_cl).max(0.005) * 1e3, plan.k_cl * 1e3
                ));
            }
            let _ = mpn;
            d.push_str(&format!(
                "Templates from the vendor model (not exercised by this bench): supply POR {:.1} V, over-voltage threshold {:.1} V with OVLO/OVP tied to ground, fault-timer trip {:.2} V and reset {:.1} V, retry {}, timer source {}, gate pull-down {:.1} mA ({:.0} mA in fault), power limit not modelled (PWR resistor {:.0} kOhm, Rpwr {:.0} kOhm on the X line).\n",
                plan.v_por,
                plan.v_ovlo,
                plan.v_timer,
                plan.v_timer_rst,
                if plan.retry { "on" } else { "latch until disabled" },
                if plan.timer_src == 0 { "current limit" } else { "V(SENSE) > V(OUT)" },
                plan.ig_off * 1e3,
                plan.ig_flt * 1e3,
                RPWR / 1e3,
                RPWR / 1e3
            ));
            d.push_str(&format!("Not measured: load step, short-circuit fault trip, over-voltage turn-off, power limit, temperature. Fit time budget {timeout_s} s per run.\n"));
        }
    }
    let _ = pins;
    Fit { equiv: rec, err, limit, over_limit, how, detail: d }
}

// ----------------------------------------------------------------------------------------------------- family

pub struct HsCtlFamily;

impl Family for HsCtlFamily {
    fn name(&self) -> &'static str {
        "hsctl"
    }

    /// A fitted block: the vendor's own exact network, when it fits too, wins.
    fn yields_to_network(&self) -> bool {
        true
    }

    /// External-FET hot-swap and ideal-diode controllers ([`applies_rules`]).
    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        applies_rules(&job.mpn, &job.kind, pins)
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let timeout_s = rig.timeout.as_secs().max(120);
        let mut w = String::new();
        match fit_entry(job, pins, timeout_s, &mut w) {
            Ok(Some(o)) => {
                *why = None;
                Ok(Some(o))
            }
            Ok(None) => {
                *why = Some(w);
                Ok(None)
            }
            Err(m) => {
                *why = Some(m);
                Ok(None)
            }
        }
    }
}


// ------------------------------------------------------------------------------------------------ live start

/// One live start case: the fitted block in a live circuit around the record's `equiv`, the enable / OFF pin driven,
/// the external FET and its gate capacitor in place; returns the end voltages and whether the simulation stopped.
fn live_case(equiv: &Value, vendor_pins: &[String], load: f64, en: f64, vin: f64, kind: Kind, t_end: f64) -> Result<Value, String> {
    let mapv = equiv.get("pins").and_then(|v| v.as_array()).ok_or("the record has no pins")?;
    if mapv.len() != 11 {
        return Err("the record pins are not the 11-pin form".into());
    }
    let p = equiv.get("p").cloned().ok_or("the record has no p")?;
    let variant = equiv.get("variant").and_then(|v| v.as_str()).unwrap_or("hotswap");
    let roles: Vec<String> = vendor_pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| roles.iter().any(|x| x == n);
    let fb = has("fb");
    let pwr = has("pwr");
    let fgd = has("nfgd") || has("fgd_n");
    let mut els = vec![];
    let ens: [&'static str; 11];
    match kind {
        Kind::HotCl | Kind::HotVds => {
            els.push(El::V { id: "V1", p: "vin", n: "0", v: vin });
            els.push(El::V { id: "VCTRL", p: "vin", n: "vinc", v: 0.0 });
            els.push(El::C { id: "CIN", a: "vin", b: "0", c: 10e-6 });
            if kind == Kind::HotCl {
                els.push(El::R { id: "RSNS", a: "vin", b: "sense", r: RSNS });
                els.push(El::Mos { id: "M1", d: "sense", g: "gate", s: "out" });
            } else {
                els.push(El::R { id: "RS", a: "vin", b: "sense", r: RS_VDS });
                els.push(El::Mos { id: "M1", d: "vin", g: "gate", s: "out" });
            }
            els.push(El::C { id: "CGATE", a: "gate", b: "out", c: CGATE });
            els.push(El::C { id: "COUT", a: "out", b: "0", c: COUT });
            els.push(El::R { id: "RLOAD", a: "out", b: "0", r: load });
            els.push(El::C { id: "CTIMER", a: "timer", b: "0", c: CTIMER });
            els.push(El::R { id: "RPGD", a: "pgd", b: "vinc", r: 100e3 });
            els.push(El::V { id: "VEN", p: "en", n: "0", v: en });
            if fb {
                els.push(El::R { id: "RTOP", a: "out", b: "fb", r: RTOP });
                els.push(El::R { id: "RBOT", a: "fb", b: "0", r: RBOT });
            }
            if pwr {
                els.push(El::R { id: "RPWR", a: "pwr", b: "0", r: RPWR });
            }
            ens = ["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", if fb { "fb" } else { "0" }, "0", if pwr { "pwr" } else { "0" }];
        }
        Kind::Ideal => {
            els.push(El::V { id: "V1", p: "in", n: "0", v: vin });
            els.push(El::C { id: "CIN", a: "in", b: "0", c: 10e-6 });
            els.push(El::Mos { id: "M1", d: "out", g: "gate", s: "in" });
            els.push(El::C { id: "CGATE", a: "gate", b: "in", c: CGATE });
            els.push(El::C { id: "COUT", a: "out", b: "0", c: COUT });
            els.push(El::R { id: "RLOAD", a: "out", b: "0", r: load });
            els.push(El::V { id: "VS", p: "vs", n: "0", v: vin });
            els.push(El::V { id: "VOFF", p: "off", n: "0", v: en });
            if fgd {
                els.push(El::V { id: "V5", p: "v5", n: "0", v: 5.0 });
                els.push(El::R { id: "RFGD", a: "fgd", b: "v5", r: 100e3 });
            }
            ens = ["vs", "0", "gate", "in", "out", "off", "0", if fgd { "fgd" } else { "0" }, "0", "0", "0"];
        }
    }
    let (b, nets) = bsc(&els, &ens, variant, &p);
    let c = bs_engine::load(&b.to_string()).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let opts = bs_engine::analysis::SimOptions { rescue: false, ..Default::default() };
    let mut live = bs_engine::Live::new_with(&c, &opts).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let idx = |name: &str| nets.iter().position(|x| x == name);
    let (i_out, i_gate, i_pgd, i_fgd, i_in, i_vinc) = (idx("out"), idx("gate"), idx("pgd"), idx("fgd"), idx("in"), idx("vinc"));
    let steps = 40;
    let mut diags = 0usize;
    let mut diag0 = String::new();
    let mut stopped = false;
    let (mut vout, mut vgs, mut vgs_max, mut pgd, mut fgd_v, mut t_last) = (0.0, 0.0, 0.0f64, 0.0, 0.0, 0.0);
    for _ in 0..steps {
        let rep = live.advance(t_end / steps as f64, 200.0);
        if rep.stopped {
            stopped = true;
        }
        diags += rep.diags.len();
        if diag0.is_empty() {
            if let Some(d) = rep.diags.first() {
                diag0 = format!("{}: {}", d.code, d.message.chars().take(140).collect::<String>());
            }
        }
        let f = live.frame();
        t_last = f.t;
        let gv = |k: Option<usize>| k.map(|k| f.node_v[k]).unwrap_or(0.0);
        let vo = gv(i_out);
        let g = gv(i_gate);
        let src = if kind == Kind::Ideal { gv(i_in) } else { vo };
        vout = vo;
        vgs = g - src;
        vgs_max = vgs_max.max(vgs);
        pgd = gv(i_pgd);
        fgd_v = gv(i_fgd);
        if stopped {
            break;
        }
    }
    let _ = i_vinc;
    Ok(json!({
        "load": load, "en": en, "vin": vin, "t": round3(t_last),
        "vout": round3(vout), "vgs": round3(vgs), "vgs_max": round3(vgs_max),
        "pgd": round3(pgd), "fgd": round3(fgd_v),
        "stopped": stopped, "diags": diags, "diag": diag0,
    }))
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// LIVE START CHECK of one fitted record: the block starts in the live engine with its fitted values
/// (`Live::new_with`, `rescue: false`) with the enable / OFF pin off and on at a light (470 Ohm) and the full load;
/// the off cases must stay quiet and the on cases must drive the gate and lift the output. For the ideal diode the
/// OFF cases hold the body-diode drop (the FET is off, its source at IN), the on cases the enhanced-FET drop.
pub fn live_start(equiv: &Value, pins: &[String]) -> Result<Value, String> {
    let Some(kind) = kind_of(pins) else { return Err("not an hsctl part".into()) };
    let s: Vec<String> = pins.iter().map(|p| norm_pin(p)).collect();
    let has = |n: &str| s.iter().any(|x| x == n);
    let nfgd = has("nfgd") || has("fgd_n");
    let p = equiv.get("p").cloned().unwrap_or(Value::Null);
    let pgd_low = p.get("pgd_low").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 0.5;
    let light = 470.0;
    let full = RLOAD;
    let mut cases = vec![];
    let mut starts = true;
    let quiet = |v: &Value| !v["stopped"].as_bool().unwrap_or(true) && v["diags"].as_u64().unwrap_or(1) == 0;
    match kind {
        Kind::Ideal => {
            for (name, load, off) in [("off_light", light, 5.0), ("off_full", full, 5.0), ("on_light", light, 0.0), ("on_full", full, 0.0)] {
                let on = off < 2.5;
                let v = live_case(equiv, pins, load, off, VIN, kind, 1.0e-3)?;
                let vout = v["vout"].as_f64().unwrap_or(0.0);
                let vgs = v["vgs"].as_f64().unwrap_or(0.0);
                let vmax = v["vgs_max"].as_f64().unwrap_or(0.0);
                let fgd_ok = if nfgd { if on { v["fgd"].as_f64().unwrap_or(0.0) > 2.5 } else { v["fgd"].as_f64().unwrap_or(9.0) < 1.0 } } else { true };
                let ok = quiet(&v)
                    && if on { vgs > 1.0 && vout > VIN - 0.5 } else { vmax < 0.6 && vout > VIN - 1.4 && vout < VIN - 0.2 }
                    && fgd_ok;
                starts &= ok;
                cases.push(json!({"case": name, "ok": ok, "live": v}));
            }
        }
        _ => {
            for (name, load, en) in [("off_light", light, 0.0), ("off_full", full, 0.0), ("on_light", light, 3.3), ("on_full", full, 3.3)] {
                let on = en > 1.5;
                let v = live_case(equiv, pins, load, en, VIN, kind, 2.4e-3)?;
                let vout = v["vout"].as_f64().unwrap_or(0.0);
                let vgs = v["vgs"].as_f64().unwrap_or(0.0);
                let vmax = v["vgs_max"].as_f64().unwrap_or(0.0);
                let pgd = v["pgd"].as_f64().unwrap_or(0.0);
                let good = if pgd_low { pgd < 0.5 * VIN } else { pgd > 0.5 * VIN };
                let ok = quiet(&v)
                    && if on { vgs > 2.0 && vout > 0.8 * VIN && good } else { vmax < 0.6 && vout < 0.5 && !good };
                starts &= ok;
                cases.push(json!({"case": name, "ok": ok, "live": v}));
            }
        }
    }
    Ok(json!({"starts": starts, "cases": cases}))
}

// ----------------------------------------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn pin_roles_find_the_three_bench_forms() {
        assert_eq!(kind_of(&pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE")), Some(Kind::HotCl));
        assert_eq!(kind_of(&pins("SENSE VIN UVLO OVLO GND TIMER PWR PGD OUT GATE")), Some(Kind::HotCl));
        assert_eq!(kind_of(&pins("VIN UVLO OVLO TIMER GND PWR PGD OUT GATE SENSE")), Some(Kind::HotCl));
        assert_eq!(kind_of(&pins("nPGD EN GATE TIMER VIN SENSE UVLO OUT OVP GND")), Some(Kind::HotVds));
        assert_eq!(kind_of(&pins("VS GND OFF IN GATE OUT")), Some(Kind::Ideal));
        assert_eq!(kind_of(&pins("nFGD GND OFF IN GATE OUT")), Some(Kind::Ideal));
        // not this family: the negative-rail ORing controller, a PMBus hot-swap controller, an integrated switch
        assert_eq!(kind_of(&pins("LINE INN GATE FGD_N INP_VSS_0 INP_VSS_1 VCC OFF")), None);
        assert_eq!(kind_of(&pins("SENSE GATE OUT PGD PWR TIMER RETRY_B FB CL VDD ADR0 ADR1 ADR2 VAUX DIODE VREF SMBA_B SCL SDAO SDAI GND AGND OVLO UVLO_EN VIN VIN_K")), None);
        assert_eq!(kind_of(&pins("VIN VOUT EN ILIM GND")), None);
    }

    #[test]
    fn applies_is_the_external_fet_controller_set() {
        assert!(applies_rules("LM25061-1_TRANS", "regulator", &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE")));
        assert!(applies_rules("LM5060_TRANS", "regulator", &pins("nPGD EN GATE TIMER VIN SENSE UVLO OUT OVP GND")));
        assert!(applies_rules("LM5050-1", "regulator", &pins("VS GND OFF IN GATE OUT")));
        assert!(applies_rules("LM5050-2", "regulator", &pins("nFGD GND OFF IN GATE OUT")));
        assert!(!applies_rules("LM5051_TRANS", "regulator", &pins("LINE INN GATE FGD_N INP_VSS_0 INP_VSS_1 VCC OFF")));
        assert!(!applies_rules("LM5066_TRAN", "regulator", &pins("SENSE GATE OUT PGD PWR TIMER RETRY_B FB CL VDD ADR0 ADR1 ADR2 VAUX DIODE VREF SMBA_B SCL SDAO SDAI GND AGND OVLO UVLO_EN VIN VIN_K")));
        assert!(!applies_rules("LM3478_TRANS", "regulator", &pins("AGND COMP DR FA_SD FB ISEN PGND UVLO VCC VIN")));
        assert!(!applies_rules("LM5050-1_AVG", "regulator", &pins("VS GND OFF IN GATE OUT")));
    }

    #[test]
    fn engine_map_puts_absent_pins_on_ground() {
        let m = engine_map(&pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"));
        // VIN, GND, GATE, SENSE, OUT, EN(UVLO), TIMER, PGD, FB, OVLO(abs), PWR
        assert_eq!(m, [1, 4, 9, 0, 8, 2, 5, 7, 3, 4, 6]);
        let m = engine_map(&pins("nPGD EN GATE TIMER VIN SENSE UVLO OUT OVP GND"));
        assert_eq!(m, [4, 9, 2, 5, 7, 1, 3, 0, 9, 8, 9]);
        let m = engine_map(&pins("nFGD GND OFF IN GATE OUT"));
        assert_eq!(m, [1, 1, 4, 3, 5, 2, 1, 0, 1, 1, 1]);
    }

    #[test]
    fn the_bench_wires_the_right_nets() {
        let mut unk = vec![];
        let (ens, vnets) = bench_wiring(Kind::HotCl, &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"), &mut unk);
        assert_eq!(ens, ["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", "fb", "0", "pwr"]);
        assert_eq!(vnets, ["sense", "vinc", "en", "fb", "0", "timer", "pwr", "pgd", "out", "gate"]);
        let (ens, _) = bench_wiring(Kind::Ideal, &pins("nFGD GND OFF IN GATE OUT"), &mut unk);
        assert_eq!(ens, ["vs", "0", "gate", "in", "out", "off", "0", "fgd", "0", "0", "0"]);
        assert!(unk.is_empty());
    }

    #[test]
    fn the_ramp_and_edges_are_measured_from_a_synthetic_plot() {
        // gate ramps 0.4 -> 1.4 V in 50 us with a 1 nF gate capacitor: 20 uA
        let mut p = Plot::default();
        let n = 400;
        p.x = (0..n).map(|i| 0.2e-3 + i as f64 * 1e-6).collect();
        let gate: Vec<f64> = p.x.iter().map(|&t| 20.0 * (t - 0.2e-3) / 1e-3).collect();
        let out: Vec<f64> = vec![0.0; n];
        p.v.insert("v(gate)".into(), gate);
        p.v.insert("v(out)".into(), out);
        let (ig, t1, t2) = gate_ramp_current(&p, CGATE, |p, t| pv(p, "v(gate)", t) - pv(p, "v(out)", t)).expect("ramp");
        assert!((ig - 20e-6).abs() < 1e-9, "ig {ig}");
        assert!((t1 - 0.22e-3).abs() < 1e-6 && (t2 - 0.27e-3).abs() < 1e-6);
    }

    #[test]
    fn the_fit_error_is_the_worst_figure() {
        let v = M { vout: 11.97, i_peak: 5.0, i_lim: 2.5, vs_lim: 0.05, vgs: 7.5, t_on: 0.5e-3, v_en: 1.17, t_pgd: 1.0e-3, x_pgd: 1.1, pgd_end: 11.9, it_chg: 82e-6, it_dis: 2.5e-6, iq: 1e-4, iq_off: 30e-6, ig_on: 20e-6, ..Default::default() };
        let mut l = v.clone();
        l.vout = 11.97;
        let plan = plan_of(Kind::HotCl, "LM25061-1_TRANS", &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"));
        let map = engine_map(&pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"));
        let (p, eq) = build_params(Kind::HotCl, "LM25061-1_TRANS", &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"), &plan, &v);
        let f = combine(Kind::HotCl, "LM25061-1_TRANS", &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"), &plan, &map, &v, &l, &p, &eq, 120);
        assert!(f.err < 1e-9, "identical runs must agree: {}", f.err);
        assert!(!f.over_limit);
        assert!(how_problems(&f.how).is_empty(), "how: {} -> {:?}", f.how, how_problems(&f.how));
        let e = &f.equiv;
        assert_eq!(e["type"], "hsctl");
        assert_eq!(e["variant"], "hotswap");
        assert_eq!(e["pins"].as_array().map(|a| a.len()), Some(11));
        assert_eq!(e["p"]["pgd_src"].as_f64(), Some(0.0));
        assert!((e["p"]["v_en"].as_f64().unwrap() - 1.17).abs() < 1e-9);
        // one wrong figure drives the error and flags the record
        let mut l2 = v.clone();
        l2.vout = 12.6;
        let f = combine(Kind::HotCl, "LM25061-1_TRANS", &pins("SENSE VIN UVLO FB GND TIMER PWR PGD OUT GATE"), &plan, &map, &v, &l2, &p, &eq, 120);
        assert!(f.over_limit && f.err > 0.05, "err {}", f.err);
        assert!(f.detail.contains("(over the limit)"));
    }
}
