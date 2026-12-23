//! Device type table: pin names and parameter ranges (docs/DEVICES.md).

use crate::circuit::Part;
use crate::diag::{codes, eng, Diag};

/// Pin names of a type in DEVICES.md order. `None` for unknown types.
pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    if let Some(n) = crate::devices::ext::pin_names(kind, variant) {
        return Some(n);
    }
    if let Some(n) = crate::devices::poly::variant_pins(kind, variant) {
        return Some(n);
    }
    Some(match kind {
        "res" | "cap" | "ind" | "switch" | "fuse" | "wireseg" => &["1", "2"],
        "pot" => &["1", "2", "wiper"],
        "xfmr" => &["p1", "p2", "s1", "s2"],
        "vswitch" => &["1", "2", "c+", "c-"],
        "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "idc" | "isin" | "ifunc" | "battery" => &["+", "-"],
        "vcvs" | "vccs" => &["+", "-", "c+", "c-"],
        "ccvs" | "cccs" => &["+", "-", "s+", "s-"],
        "gnd" => &["a"],
        "diode" | "led" => &["anode", "cathode"],
        "npn" | "pnp" | "igbt" => {
            if kind == "igbt" {
                &["c", "g", "e"]
            } else {
                &["c", "b", "e"]
            }
        }
        "nmos" | "pmos" => &["d", "g", "s", "b"],
        "njf" | "pjf" => &["d", "g", "s"],
        "opamp" => {
            if variant == Some("sd") {
                &["in+", "in-", "out", "v+", "v-", "en"]
            } else {
                &["in+", "in-", "out", "v+", "v-", "null1", "null2", "nc"]
            }
        }
        "comparator" => &["in+", "in-", "out", "v+", "v-"],
        "vref" => {
            if variant == Some("shunt") {
                &["cathode", "anode", "ref"]
            } else {
                &["out", "gnd"]
            }
        }
        "timer555" => &["gnd", "trig", "out", "reset", "ctrl", "thr", "dis", "vcc"],
        // the isolated form (kind iso) has a fourth pin, the output return gnd2 (devices/ics.rs Reg)
        "reg" => &["in", "out", "gnd", "gnd2"],
        "not" => &["in", "out"],
        "and" | "or" | "nand" | "nor" | "xor" => &["in1", "in2", "out"],
        "dff" => &["d", "clk", "q", "qn"],
        "counter4" => &["clk", "q0", "q1", "q2", "q3"],
        "jkff" => &["j", "clk", "k", "set", "rst", "q", "qn"],
        "tff" => &["t", "clk", "set", "rst", "q", "qn"],
        "dlatch" => &["d", "en", "q", "qn"],
        "srlatch" => &["s", "r", "q", "qn"],
        "pwmgen" => &["ctrl", "out", "gnd"],
        "ctrl" | "fsm" | "adc" | "dac" | "subckt" | "probe" | "label" | "xfmr_wdg" | "ind_matrix" => &[],
        "sh" => &["in", "ctrl", "out", "gnd"],
        "vco" => &["ctrl", "out", "gnd"],
        "pfd" => &["ref", "fb", "up", "dn", "gnd"],
        "divider" | "filter" | "lut" | "uvlo" => &["in", "out", "gnd"],
        "pid" => &["in", "sp", "out", "gnd"],
        "deadtime" => &["in", "outA", "outB", "gnd"],
        "softstart" => &["en", "out", "gnd"],
        "ocp" => &["cs", "out", "gnd"],
        "pwmctl" => &["VIN", "GND", "FB", "COMP", "CS", "GATE", "SS", "EN", "RT", "SW", "BOOT", "HO", "LO"],
        "gatedrv" => match variant {
            Some("half_bridge") => &["HIN", "LIN", "VDD", "GND", "HO", "HS", "LO", "VB"],
            Some("high_boot") | Some("isolated") => &["IN", "VDD", "GND", "HO", "HS", "VB"],
            _ => &["IN", "VDD", "GND", "OUT"],
        },
        "hsctl" => &["VIN", "GND", "GATE", "SENSE", "OUT", "EN", "TIMER", "PGD", "FB", "OVLO", "PWR"],
        "ledctl" => &["VIN", "GND", "CS", "GATE", "DIM"],
        "chgctl" => &["VIN", "BAT", "GND", "CS", "GATE"],
        "hbridge" => &["VM", "GND", "IN1", "IN2", "OUT1", "OUT2"],
        "supervisor" => &["VIN", "GND", "OUT"],
        _ => return None,
    })
}

/// Allowed pin counts.
pub fn pin_counts(kind: &str, variant: Option<&str>) -> &'static [usize] {
    if let Some(c) = crate::devices::ext::pin_counts(kind, variant) {
        return c;
    }
    match kind {
        "nmos" | "pmos" => &[3, 4],
        "opamp" => {
            if variant == Some("sd") {
                &[6]
            } else {
                &[3, 5, 7, 8]
            }
        }
        "pwmctl" => &[9, 13],
        "gatedrv" if variant == Some("isolated") => &[4, 6],
        "reg" => &[3, 4],
        _ => match pin_names(kind, variant) {
            Some(n) => match n.len() {
                1 => &[1],
                2 => &[2],
                3 => &[3],
                4 => &[4],
                5 => &[5],
                6 => &[6],
                7 => &[7],
                8 => &[8],
                9 => &[9],
                10 => &[10],
                _ => &[],
            },
            None => &[],
        },
    }
}

/// Types whose pin list depends on parameters (inputs/outputs, bits, pinout).
pub fn dynamic_pins(kind: &str) -> bool {
    matches!(kind, "ctrl" | "fsm" | "adc" | "dac" | "subckt" | "probe" | "label" | "xfmr_wdg" | "ind_matrix" | "bsrc" | "dnet")
}

fn int_p(p: &Part, key: &str, d: f64) -> usize {
    p.num(key, d).round().clamp(0.0, 256.0) as usize
}

/// Pin names of a part (dynamic types from their params; static types from the table).
pub fn pin_names_of(p: &Part) -> Option<Vec<String>> {
    let n = |pre: &str, k: usize| (0..k).map(|i| format!("{pre}{i}")).collect::<Vec<_>>();
    Some(match p.kind.as_str() {
        "ctrl" => {
            let mut v = n("ain", int_p(p, "inputs", 2.0));
            v.extend(n("out", int_p(p, "outputs", 2.0)));
            v.push("gnd".into());
            v
        }
        "fsm" => {
            let mut v = n("in", int_p(p, "inputs", 2.0));
            v.extend(n("out", int_p(p, "outputs", 2.0)));
            v.push("gnd".into());
            v
        }
        "adc" => {
            let mut v = vec!["ain".to_string(), "clk".to_string()];
            v.extend(n("d", int_p(p, "bits", 8.0)));
            v.push("gnd".into());
            v
        }
        "dac" => {
            let mut v = n("d", int_p(p, "bits", 8.0));
            v.push("out".into());
            v.push("gnd".into());
            v
        }
        "subckt" => match p.str("pinout") {
            Some(po) if !po.trim().is_empty() => po.split_whitespace().map(|t| t.split(':').next().unwrap_or(t).to_string()).collect(),
            // importers' fallback: any number of pins, named by number
            _ => (1..=p.pins.len()).map(|i| i.to_string()).collect(),
        },
        // windings and taps define the pins (devices/xfmr_wdg.rs)
        "xfmr_wdg" => crate::devices::xfmr_wdg::pin_names(p),
        // the inductance matrix has one pair of pins per winding (devices/ind_matrix.rs)
        "ind_matrix" => crate::devices::ind_matrix::pin_names(p),
        // behavioural source: + -, its control pins, its sense pairs (devices/bsrc.rs)
        "bsrc" => crate::devices::bsrc::pin_names(p),
        // a digital network: its pins by number (devices/dnet.rs)
        "dnet" => (1..=p.pins.len()).map(|i| i.to_string()).collect(),
        // measurement markers placed as parts: no physics, any pin count
        "probe" | "label" => (1..=p.pins.len()).map(|i| i.to_string()).collect(),
        _ => pin_names(&p.kind, p.variant.as_deref())?.iter().take(p.pins.len().max(1)).map(|s| s.to_string()).collect(),
    })
}

/// Name of pin `i` of a part ("ain0", "VIN", "2").
pub fn pin_name_of(p: &Part, i: usize) -> String {
    if dynamic_pins(&p.kind) {
        return pin_names_of(p).and_then(|v| v.get(i).cloned()).unwrap_or_else(|| (i + 1).to_string());
    }
    pin_name(&p.kind, p.variant.as_deref(), i)
}

pub fn pin_name(kind: &str, variant: Option<&str>, i: usize) -> String {
    if dynamic_pins(kind) {
        return format!("{i}");
    }
    match pin_names(kind, variant) {
        Some(n) if i < n.len() => n[i].to_string(),
        _ => (i + 1).to_string(),
    }
}

/// ngspice's names of source parameters and the BetterSPICE key each means, by part type: PULSE(V1 V2 TD TR TF PW PER),
/// SIN(VO VA FREQ TD THETA PHASE), SFFM(VO VA FC MDI FS), AM(VA OC FM FC TD). The same table is spice_aliases.json (the UI's
/// normalizeDoc reads that one; tests/spice_names.rs and ui/tests/spice-names.test.mjs keep the three equal).
pub const SPICE_ALIASES: &[(&str, &str, &str)] = &[
    ("vpulse", "td", "delay"),
    ("vpulse", "tr", "rise"),
    ("vpulse", "tf", "fall"),
    ("vpulse", "pw", "width"),
    ("vpulse", "per", "period"),
    ("vsin", "vo", "offset"),
    ("vsin", "va", "amp"),
    ("vsin", "td", "delay"),
    ("vsin", "fc", "freq"),
    ("isin", "vo", "offset"),
    ("isin", "va", "amp"),
    ("isin", "td", "delay"),
    ("isin", "fc", "freq"),
];

/// The BetterSPICE key that ngspice's source parameter name `key` means on a part of type `kind`.
pub fn spice_alias(kind: &str, key: &str) -> Option<&'static str> {
    SPICE_ALIASES.iter().find(|(k, a, _)| *k == kind && *a == key).map(|(_, _, to)| *to)
}

/// A part's parameters with ngspice's source names read as BetterSPICE's (HX4-14: a `vpulse` with `pw` and `per` ran on
/// the default width and period without a word). A key the part also sets under its own name stays as it is (the own
/// name wins; `unknown_key_notes` says so).
pub fn with_spice_names(kind: &str, p: &serde_json::Map<String, serde_json::Value>) -> Option<serde_json::Map<String, serde_json::Value>> {
    if !p.keys().any(|k| spice_alias(kind, k).is_some_and(|to| !p.contains_key(to))) {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (k, v) in p {
        match spice_alias(kind, k) {
            Some(to) if !p.contains_key(to) => {
                out.insert(to.to_string(), v.clone());
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Some(out)
}

/// The number at the start of `s` (lower case), ngspice's way: sign, digits, a point, digits, and an exponent only when
/// digits follow the `e`. Returns (the number's text, has an exponent, the rest). None without a digit.
fn number_prefix(s: &str) -> Option<(&str, bool, &str)> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let d0 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i > d0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f0 = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits |= i > f0;
    }
    if !digits {
        return None;
    }
    let mut exp = false;
    if i < b.len() && b[i] == b'e' {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let e0 = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > e0 {
            i = j;
            exp = true;
        }
    }
    Some((&s[..i], exp, &s[i..]))
}

/// A scale letter at the start of `rest` (lower case): its factor and its length in bytes. `meg` and `mil` first; `r` is a
/// scale of 1 (only the RKM form uses it); `f` (femto) is no scale in a resistor value, as in ngspice.
fn scale_of(rest: &str, resistor: bool, rkm: bool) -> Option<(f64, usize)> {
    if rest.starts_with("meg") {
        return Some((1e6, 3));
    }
    if rest.starts_with("mil") {
        return Some((25.4e-6, 3));
    }
    let c = rest.chars().next()?;
    let f = match c {
        't' => 1e12,
        'g' => 1e9,
        'k' => 1e3,
        'm' => 1e-3,
        'u' | 'µ' => 1e-6,
        'n' => 1e-9,
        'p' => 1e-12,
        'f' if !resistor => 1e-15,
        'r' if rkm => 1.0,
        _ => return None,
    };
    Some((f, c.len_utf8()))
}

/// Parse "4.7k", "10u", "1meg", "2.2e-6" style values the way ngspice reads a parameter: the number, then one scale letter
/// in either case (`M` is milli, `meg` mega, `mil` a thousandth of an inch), the rest ignored ("10kOhm" is 10 k, "4k7" is
/// 4 k, as ngspice reads it outside a resistor, capacitor or inductor value). None when there is no number.
pub fn parse_value(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    let lower = s.to_ascii_lowercase();
    let end = lower
        .char_indices()
        .find(|&(_, c)| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e'))
        .map(|(i, _)| i)
        .unwrap_or(lower.len());
    // careful: 'e' could be an exponent; the numeric prefix must parse
    let (num, suf) = lower.split_at(end);
    let v: f64 = num.parse().ok()?;
    let m = if suf.starts_with("meg") {
        1e6
    } else if suf.starts_with("mil") {
        25.4e-6
    } else {
        match suf.chars().next() {
            Some('t') => 1e12,
            Some('g') => 1e9,
            Some('k') => 1e3,
            Some('m') => 1e-3,
            Some('u') | Some('µ') => 1e-6,
            Some('n') => 1e-9,
            Some('p') => 1e-12,
            Some('f') => 1e-15,
            _ => 1.0,
        }
    };
    Some(v * m)
}

/// The value of a resistor, capacitor or inductor as ngspice reads it on an R, C or L line, where the scale letter may also
/// be the decimal point (RKM, IEC 60062): "4k7" is 4.7 k, "1.5k7" 1.57 k, "2R2" and "R5" 2.2 and 0.5, "1meg5" 1.5 meg, "4n7F"
/// 4.7 n. `mil` takes no digits after it. In a resistor value `f` is no scale ("4F7" is 4), in a capacitor or inductor value
/// it is femto. Checked against ngspice-47 (crates/bs-engine/tests/value_text.rs, ui/tests/value-text-table.json).
pub fn parse_rkm(s: &str, resistor: bool) -> Option<f64> {
    let s = s.trim();
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    let lower = s.to_lowercase();
    // "R5", "-r5": the decimal point first
    let (sign, body) = match lower.strip_prefix('-') {
        Some(b) => ("-", b),
        None => ("", lower.strip_prefix('+').unwrap_or(&lower)),
    };
    if let Some(after) = body.strip_prefix('r') {
        let n = after.bytes().take_while(|c| c.is_ascii_digit()).count();
        if n > 0 {
            return format!("{sign}0.{}", &after[..n]).parse().ok();
        }
    }
    let (num, exp, rest) = number_prefix(&lower)?;
    // a letter (a scale or a unit) or nothing after the number: "1.2.3", "2..2" and "1-2" are no value (refused, never read
    // as their first number)
    if rest.chars().next().is_some_and(|c| !c.is_alphabetic()) {
        return None;
    }
    let Some((f, len)) = scale_of(rest, resistor, true) else { return num.parse().ok() };
    let after = &rest[len..];
    let n = after.bytes().take_while(|c| c.is_ascii_digit()).count();
    if exp || n == 0 || rest.starts_with("mil") {
        return num.parse::<f64>().ok().map(|v| v * f);
    }
    let text = if num.contains('.') { format!("{num}{}", &after[..n]) } else { format!("{num}.{}", &after[..n]) };
    text.parse::<f64>().ok().map(|v| v * f)
}

/// The number a part parameter's text means: the RKM rules for the value of a resistor, capacitor or inductor (`res` r,
/// `cap` c, `ind` l, as ngspice's R, C and L lines), ngspice's general rules for every other key.
pub fn part_value(kind: &str, key: &str, s: &str) -> Option<f64> {
    match (kind, key) {
        ("res", "r") => parse_rkm(s, true),
        ("cap", "c") | ("ind", "l") => parse_rkm(s, false),
        _ => parse_value(s),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub key: &'static str,
    pub min: f64,
    pub max: f64,
    /// true: value must be strictly greater than min.
    pub open_min: bool,
}

const INF: f64 = f64::INFINITY;

const fn gt0(key: &'static str) -> Spec {
    Spec { key, min: 0.0, max: INF, open_min: true }
}
const fn ge0(key: &'static str) -> Spec {
    Spec { key, min: 0.0, max: INF, open_min: false }
}
const fn any(key: &'static str) -> Spec {
    Spec { key, min: -INF, max: INF, open_min: false }
}
const fn range(key: &'static str, min: f64, max: f64) -> Spec {
    Spec { key, min, max, open_min: false }
}

/// Highest frequency any part may be set to (Hz): 1 PHz, a period of the 1 fs minimum time step.
/// Faster parts put a breakpoint on every femtosecond and a 20 ns run takes 2e7 steps.
pub const MAX_FREQ: f64 = 1e15;

/// Frequency-like keys: capped at `MAX_FREQ` in every part's spec.
fn is_freq_key(k: &str) -> bool {
    matches!(k, "freq" | "fsw" | "f0" | "fc" | "bw" | "gbw" | "clk" | "fclk" | "baud" | "fosc")
}

/// Parameter ranges per type (only numeric keys that have limits).
pub fn specs(kind: &str) -> Vec<Spec> {
    let mut v = specs_raw(kind);
    for s in v.iter_mut() {
        if is_freq_key(s.key) && s.max > MAX_FREQ {
            s.max = MAX_FREQ;
        }
    }
    v
}

fn specs_raw(kind: &str) -> Vec<Spec> {
    if let Some(s) = crate::devices::ext::specs(kind) {
        return s;
    }
    match kind {
        "gnd" => vec![gt0("r_iso"), ge0("c_iso")],
        "res" => vec![gt0("r")],
        "cap" => vec![gt0("c"), ge0("esr"), ge0("esl"), any("ic"), range("dc_bias", 0.0, crate::devices::passive_x::DC_BIAS_MAX), gt0("vrated"), ge0("cmin"), gt0("cmax"), range("pos", 0.0, 1.0)],
        "ind" => vec![gt0("l"), ge0("dcr"), ge0("cp"), gt0("rp"), any("ic"), gt0("isat")],
        "wireseg" => vec![gt0("len"), gt0("mm2"), any("awg"), gt0("d"), any("temp")],
        "pot" => vec![gt0("r"), range("pos", 0.0, 1.0)],
        "xfmr" => vec![gt0("lp"), gt0("ratio"), range("k", 0.0, 1.0)],
        "xfmr_wdg" => crate::devices::xfmr_wdg::specs(),
        "ind_matrix" => vec![range("n", 1.0, crate::devices::ind_matrix::MAX_WINDINGS as f64)],

        "switch" => vec![gt0("ron"), gt0("roff")],
        "vswitch" => vec![gt0("ron"), gt0("roff"), any("von"), any("voff"), range("hold", 0.0, 1.0), range("ic", 0.0, 1.0)],
        "fuse" => vec![gt0("r"), gt0("itrip")],
        "vdc" => vec![any("v")],
        // frequencies up to 1 PHz (periods from 1 fs, the smallest time step): faster is below the
        // time resolution and every step would sit on a breakpoint
        "vsin" => vec![any("amp"), range("freq", 0.0, 1e15), any("offset"), any("phase"), ge0("delay")],
        "vpwl" => vec![any("td"), ge0("r")],
        "vpulse" => vec![any("v1"), any("v2"), ge0("delay"), ge0("rise"), ge0("fall"), ge0("width"), range("period", 1e-15, INF)],
        "idc" => vec![any("i")],
        "isin" => vec![any("amp"), range("freq", 0.0, 1e15), any("offset"), any("phase"), ge0("delay")],
        "vsquare" => vec![any("vlo"), any("vhi"), Spec { key: "freq", min: 0.0, max: 1e15, open_min: true }, range("duty", 0.0, 1.0), ge0("rise"), ge0("fall"), ge0("delay")],
        "vfunc" => vec![Spec { key: "freq", min: 0.0, max: 1e15, open_min: true }, any("vpp"), any("offset"), range("duty", 0.0, 1.0), ge0("rise"), ge0("fall"), any("phase"), ge0("delay")],
        "ifunc" => vec![Spec { key: "freq", min: 0.0, max: 1e15, open_min: true }, any("ipp"), any("offset"), range("duty", 0.0, 1.0), ge0("rise"), ge0("fall"), any("phase"), ge0("delay")],
        "vcvs" => vec![any("gain")],
        "vccs" => vec![any("gm")],
        "ccvs" => vec![any("rt")],
        "cccs" => vec![any("gain")],
        "battery" => vec![any("v"), ge0("r"), gt0("capacity_ah")],
        "diode" => vec![
            gt0("is"),
            gt0("n"),
            ge0("rs"),
            gt0("bv"),
            gt0("ibv"),
            gt0("nbv"),
            ge0("cj0"),
            ge0("cjo"),
            gt0("vj"),
            // any grading coefficient, as ngspice (varactor cards go to 12.6); M = 1 itself is moved off the pole of the
            // depletion charge in the model (diode.rs from_pr)
            ge0("m"),
            range("fc", 0.0, 0.999),
            ge0("tt"),
            gt0("ikf"),
            gt0("ikr"),
            ge0("isr"),
            gt0("nr"),
            ge0("jsw"),
            gt0("ns"),
            gt0("area"),
            ge0("pj"),
            gt0("mult"),
            range("temp", -273.0, 1000.0),
        ],
        "led" => vec![gt0("is"), gt0("n"), ge0("rs")],
        "npn" | "pnp" => vec![
            // prebias variant: base series and base-emitter resistors (r2 = 0: none)
            gt0("r1"),
            ge0("r2"),
            gt0("is"),
            gt0("bf"),
            gt0("br"),
            gt0("nf"),
            gt0("nr"),
            // VAF/VAR = 0: no Early effect (ngspice: infinite)
            ge0("vaf"),
            ge0("var"),
            ge0("ikf"),
            ge0("ikr"),
            ge0("ise"),
            gt0("ne"),
            ge0("isc"),
            gt0("nc"),
            ge0("rb"),
            ge0("rbm"),
            ge0("irb"),
            ge0("re"),
            ge0("rc"),
            ge0("cje"),
            ge0("cjc"),
            ge0("cjs"),
            gt0("vje"),
            gt0("vjc"),
            // MJE/MJC above 0.999 and FC above 0.9999 are clamped there (bjt.rs, as ngspice bjttemp.c)
            ge0("mje"),
            ge0("mjc"),
            range("xcjc", 0.0, 1.0),
            ge0("tf"),
            ge0("tr"),
            ge0("fc"),
            gt0("area"),
            gt0("mult"),
            range("temp", -273.0, 1000.0),
        ],
        "nmos" | "pmos" => vec![
            any("vto"),
            gt0("kp"),
            ge0("lambda"),
            ge0("cgs"),
            ge0("cgd"),
            gt0("rds_on"),
            range("level", 1.0, 3.0),
            gt0("l"),
            gt0("w"),
            ge0("rd"),
            ge0("rs"),
            ge0("rg"),
            // series resistance per width (ohm x metre): RD = rdw / W at the part's W (mos.rs)
            ge0("rdw"),
            ge0("rsw"),
            // TOX = 0: not given (ngspice mos1temp.c; mos.rs)
            ge0("tox"),
            gt0("phi"),
            ge0("gamma"),
            ge0("is"),
            gt0("mult"),
            range("temp", -273.0, 1000.0),
        ],
        "njf" | "pjf" => vec![any("vto"), gt0("beta"), ge0("lambda"), ge0("rd"), ge0("rs"), ge0("cgs"), ge0("cgd"), gt0("pb"), ge0("is"), gt0("n"), gt0("area"), gt0("mult"), range("temp", -273.0, 1000.0)],
        "igbt" => vec![any("vth"), gt0("kp"), ge0("vce_sat")],
        "opamp" => vec![gt0("gain"), gt0("gbw"), gt0("slew"), any("vos"), ge0("rail"), ge0("iq"), gt0("rout"), any("vos_tc"), range("temp", -273.0, 1000.0), range("tnom", -273.0, 1000.0), any("ib"), any("ios"), any("cmrr_db"), any("psrr_db"), any("vs_nom"), gt0("isc"), ge0("rail_hi"), ge0("rail_lo"), any("icmr_hi"), any("icmr_lo"), ge0("en"), ge0("en_fc"), ge0("inoise"), ge0("cin"), range("pm", 1.0, 90.0), gt0("fp2"), any("fz2")],
        "comparator" => vec![ge0("hyst"), ge0("tpd"), gt0("tpd_f"), any("vos"), any("vos_tc"), range("temp", -273.0, 1000.0), range("tnom", -273.0, 1000.0), gt0("rout"), ge0("iq"), any("ib"), ge0("voh_drop"), any("vol")],
        "vref" => vec![any("v"), gt0("rout"), any("tc"), any("tc2"), range("temp", -273.0, 1000.0), range("tnom", -273.0, 1000.0), gt0("ilim"), ge0("en"), ge0("en_fc"), gt0("fu"), gt0("fp2"), gt0("rol"), gt0("zka"), any("iref"), any("vkmin"), gt0("ikmin"), gt0("fgm")],
        "reg" => vec![
            any("vset"),
            gt0("r_iso"),
            ge0("c_iso"),
            ge0("vdo"),
            gt0("rout"),
            ge0("iq"),
            gt0("ilim"),
            ge0("psrr_db"),
            gt0("psrr_fc"),
            ge0("noise_vrms"),
            any("lnr"),
            gt0("fu"),
            gt0("rol"),
            gt0("fp2"),
            ge0("tss"),
            ge0("ifold"),
            any("vin_nom"),
            ge0("en"),
            ge0("en_fc"),
            any("tc"),
            any("tc2"),
            range("temp", -273.0, 1000.0),
            range("tnom", -273.0, 1000.0),
            range("eff", 0.01, 1.0),
            gt0("fsw"),
            ge0("ripple"),
            gt0("tau"),
        ],
        "not" | "and" | "or" | "nand" | "nor" | "xor" | "dff" | "counter4" | "jkff" | "tff" | "dlatch" | "srlatch" => {
            vec![gt0("vdd"), ge0("tpd"), gt0("rout"), any("vil"), any("vih"), any("voh"), any("vol"), gt0("tplh"), gt0("tphl"), ge0("cin")]
        }
        "timer555" => vec![gt0("rdiv"), ge0("voh_drop"), any("vol"), gt0("rout"), gt0("rdis"), ge0("iq"), gt0("tpd"), ge0("tdelay"), any("vreset"), gt0("kthr"), gt0("ktrig"), any("ithr"), any("itrig")],
        "pwmgen" => vec![gt0("freq"), any("vramp_lo"), any("vramp_hi"), any("vhi"), gt0("rout"), gt0("tr")],
        "adc" => vec![range("bits", 1.0, 32.0), ge0("fs"), gt0("vref"), ge0("tconv"), range("osr", 2.0, 1e6), any("vhi"), any("vth"), ge0("hyst"), gt0("rout"), gt0("tr"), any("ofs_lsb"), any("gain_err"), any("inl"), ge0("dnl")],
        "dac" => vec![range("bits", 1.0, 32.0), any("vref"), gt0("tsettle"), any("vth"), ge0("hyst"), gt0("rout"), any("ofs_lsb"), any("gain_err"), any("inl"), ge0("dnl")],
        "sh" => vec![gt0("tacq"), ge0("droop"), gt0("rout"), any("vth"), ge0("hyst")],
        "vco" => vec![any("f0"), any("kvco"), gt0("fmin"), gt0("fmax"), range("duty", 0.01, 0.99), any("vhi"), gt0("rout"), gt0("tr")],
        "pfd" | "divider" | "deadtime" | "uvlo" | "softstart" | "ocp" | "fsm" => vec![
            any("vhi"),
            any("vth"),
            ge0("hyst"),
            gt0("rout"),
            gt0("tr"),
            range("n", 1.0, 1e9),
            ge0("td"),
            any("von"),
            any("voff"),
            ge0("tpd"),
            any("vset"),
            gt0("tss"),
            gt0("tdis"),
            ge0("tdelay"),
            gt0("tretry"),
            ge0("clk"),
            range("inputs", 0.0, 64.0),
            range("outputs", 0.0, 64.0),
        ],
        "pid" => vec![any("kp"), any("ki"), any("kd"), gt0("fs"), any("out_min"), any("out_max"), gt0("rout"), gt0("tr")],
        "filter" => vec![gt0("fs"), gt0("rout"), gt0("tr")],
        "lut" => vec![gt0("rout")],
        "ctrl" => vec![range("inputs", 0.0, 64.0), range("outputs", 0.0, 64.0), gt0("fs"), range("bits", 1.0, 32.0), gt0("vref"), ge0("vhi"), gt0("rout"), gt0("tr")],
        _ => vec![],
    }
}

/// Parameter ranges of a part: `specs` of its type, adjusted for the model it selects.
pub fn specs_of(part: &Part) -> Vec<Spec> {
    let mut v = specs(&part.kind);
    if matches!(part.kind.as_str(), "nmos" | "pmos") && crate::devices::semi::is_vdmos(part) {
        // VDMOS: RD/RS/RG <= 0 means no resistor and KP = 0 no channel current (ngspice
        // vdmosset.c/vdmostemp.c; vdmos.rs does the same). Fitted cards use negative RD.
        for s in v.iter_mut() {
            match s.key {
                "rd" | "rs" | "rg" => *s = any(s.key),
                "kp" => *s = ge0(s.key),
                _ => {}
            }
        }
    } else if matches!(part.kind.as_str(), "nmos" | "pmos") && !crate::devices::semi::bsim3::is_bsim3(part) {
        // the gate-drain curve of levels 1 to 3 (mos.rs)
        v.extend([ge0("cgdmin"), ge0("cgdmax"), gt0("a")]);
    } else if matches!(part.kind.as_str(), "nmos" | "pmos") {
        for s in v.iter_mut() {
            match s.key {
                "level" => *s = range(s.key, 7.0, 49.0),
                "tox" => *s = gt0(s.key),
                _ => {}
            }
        }
    }
    if crate::devices::loss::applies(&part.kind, part.variant.as_deref()) {
        v.extend([range("loss_model", 0.0, 1.0), gt0("lm_vf"), ge0("lm_err"), gt0("lm_itest"), gt0("lm_vtest")]);
        match part.kind.as_str() {
            "diode" => v.push(ge0("lm_rd")),
            "igbt" => v.extend([gt0("lm_vce"), ge0("lm_rd"), ge0("lm_eon"), ge0("lm_eoff")]),
            _ => v.extend([gt0("lm_ron"), ge0("lm_eon"), ge0("lm_eoff")]),
        }
    }
    v
}

/// Keys a part carries that are no model parameter: names, notes, colours, ratings and tolerances the editor and the
/// reports read, and what the engine reads outside the device (tolerance, stress ratings, the inspector's calculators).
const NOT_MODEL_KEYS: &[&str] = &[
    "ref", "value", "color", "colour", "title", "note", "notes", "tol", "tol_dist", "beta_tol", "tc1", "tc2", "model", "modelId", "modelLine", "lib", "libSource", "pinout", "equiv", "code",
    "prated", "vwork", "iwork", "ifmax", "vrmax", "vmax", "imax", "pmax", "family", "mate", "mate_map", "r_contact", "wave", "points", "kind", "lib_ref", "symbol",
];

/// What a mistyped key most likely meant, among the valid keys: a known alias or a key one or two typing slips away.
fn closest_key<'a>(key: &str, valid: &[&'a str]) -> Option<&'a str> {
    let k = key.to_ascii_lowercase();
    let alias: &[(&str, &str)] = &[
        ("temp", "t_amb"), ("temperature", "t_amb"), ("tamb", "t_amb"), ("ambient", "t_amb"), ("t_ambient", "t_amb"),
        ("frequency", "freq"), ("amplitude", "amp"), ("resistance", "r"), ("capacitance", "c"), ("inductance", "l"), ("voltage", "v"), ("current", "i"),
    ];
    for (a, to) in alias {
        if k == *a {
            if let Some(v) = valid.iter().find(|v| *v == to) {
                return Some(v);
            }
        }
    }
    let lim = if k.len() <= 3 { 1 } else { 2 };
    // the edit distance is at least the difference in length: a key more than `lim` characters longer or shorter than
    // every valid key matches none, so it is not compared at all. A 1 MB key (an agent's or a fuzzer's mistake) was
    // compared in full with every valid key, about 1.7 s per validation, and a tolerance run validates once per run
    // (200 runs: 65 s, FZ5 / F2)
    let kn = k.chars().count();
    let dist = |a: &str, b: &str| -> usize {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        for i in 1..=a.len() {
            let mut cur = vec![i];
            for j in 1..=b.len() {
                cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])));
            }
            prev = cur;
        }
        prev[b.len()]
    };
    valid.iter().filter(|v| kn.abs_diff(v.chars().count()) <= lim).map(|v| (dist(&k, &v.to_ascii_lowercase()), *v)).filter(|(d, _)| *d <= lim).min_by_key(|(d, _)| *d).map(|(_, v)| v)
}

/// A key the part carries that no model of it reads, when it looks like a mistyped key of the part (`temp` on an
/// `ntc`, whose key is `t_amb`): a warning naming the part, the key and the closest valid key. Keys that match nothing
/// valid stay silent (the editor and the reports keep their own notes on a part).
pub fn unknown_key_notes(part: &Part, out: &mut Vec<Diag>) {
    if part.p.is_empty() {
        return;
    }
    // ngspice's name of a key the part also sets under its own name: the own name is used
    for (k, to) in part.p.keys().filter_map(|k| spice_alias(&part.kind, k).map(|to| (k, to))) {
        if part.p.contains_key(to) {
            out.push(
                Diag::warning(
                    "W_PARAM_KEY",
                    format!("{} has \"{k}\" (ngspice's name for \"{to}\") and \"{to}\": \"{to}\" is used, \"{k}\" is ignored.", part.id),
                    format!("Delete {k} from {} (or set the value under {to}).", part.id),
                )
                .with_parts([part.id.clone()])
                .with_at(part.pins.first().copied()),
            );
        }
    }
    let specs = specs_of(part);
    let odd = |k: &str| !k.starts_with('_') && !k.starts_with("calc_") && !NOT_MODEL_KEYS.contains(&k) && !specs.iter().any(|s| s.key == k) && spice_alias(&part.kind, k).is_none();
    let cand: Vec<&String> = part.p.keys().filter(|k| odd(k)).collect();
    if cand.is_empty() {
        return;
    }
    // what the model reads: build it once and note the keys it asks for
    let part2 = part.clone();
    let read = crate::circuit::track_reads(move || {
        let _ = crate::devices::build(&part2);
        // a loss model reads only its own keys: the analog model's stay valid beside them
        if crate::devices::loss::wants(&part2) {
            let mut q = part2;
            q.p.remove("loss_model");
            let _ = crate::devices::build(&q);
        }
    });
    let mut valid: Vec<&str> = specs.iter().map(|s| s.key).collect();
    valid.extend(read.iter().map(|s| s.as_str()));
    valid.sort_unstable();
    valid.dedup();
    for k in cand.into_iter().filter(|k| !read.contains(k.as_str())) {
        let Some(best) = closest_key(k, &valid) else { continue };
        if part.p.contains_key(best) {
            continue;
        }
        out.push(
            Diag::warning(
                "W_PARAM_KEY",
                format!("{} has a parameter \"{}\" that no {} model reads. Did you mean \"{}\"?", part.id, k, part.kind, best),
                format!("Rename {} to {} on {} (or delete it).", k, best, part.id),
            )
            .with_parts([part.id.clone()])
            .with_at(part.pins.first().copied()),
        );
    }
}

/// Check every parameter of a part against its range.
pub fn check_part(part: &Part, out: &mut Vec<Diag>) {
    crate::devices::ext::check_part(part, out);
    out.extend(crate::devices::loss::problem(part));
    if part.kind == crate::devices::xfmr_wdg::KIND {
        crate::devices::xfmr_wdg::check_part(part, out);
    }
    if matches!(part.kind.as_str(), "diode" | "led") && part.has("temp") && (part.has("cjo") || part.has("cj0")) {
        if let Some((t, pot)) = crate::devices::semi::DiodeModel::from_part(part, part.kind == "led").vanished_potential() {
            out.push(
                Diag::warning(
                    "W_PARAM",
                    format!("{}: vj has fallen to {:.3} V at {t:.0} degC, so the depletion capacitance is undefined. The engine keeps it at 0.01 V.", part.id, pot),
                    format!("Raise vj of {} or lower its temperature.", part.id),
                )
                .with_parts([part.id.clone()])
                .with_at(part.pins.first().copied()),
            );
        }
    }
    for s in specs_of(part) {
        let Some(v) = part.p.get(s.key) else { continue };
        let x = match v {
            serde_json::Value::Number(n) => n.as_f64(),
            serde_json::Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            // an emptied field (an inspector "auto" default cleared) is no value: the model uses its default
            serde_json::Value::String(t) if t.trim().is_empty() => continue,
            serde_json::Value::String(t) => part_value(&part.kind, s.key, t),
            serde_json::Value::Null => continue,
            _ => None,
        };
        let range_txt = range_text(&s);
        let at = part.pins.first().copied();
        match x {
            None => out.push(
                Diag::error(
                    codes::E_PARAM,
                    format!("{} parameter {} = {} is not a number. Allowed values: {}.", part.id, s.key, v, range_txt),
                    format!("Set {} {} to a number.", part.id, s.key),
                )
                .with_parts([part.id.clone()])
                .with_at(at),
            ),
            Some(x) => {
                // "inf" / "nan" written as text are never accepted: no model uses an infinite value
                // as a setting (SPICE writes "none" as 0), and inf * 0 in a stamp is a silent NaN
                let bad = !x.is_finite()
                    || x < s.min
                    || (s.open_min && x <= s.min)
                    || x > s.max;
                if bad {
                    out.push(
                        Diag::error(
                            codes::E_PARAM,
                            format!("{} parameter {} = {} is out of range. Allowed values: {}.", part.id, s.key, fmt_num(x), range_txt),
                            format!("Set {} {} to a value {}.", part.id, s.key, range_txt),
                        )
                        .with_parts([part.id.clone()])
                        .with_at(at),
                    );
                }
            }
        }
    }
    // any other numeric text that is not finite ("nan", "inf"): the models read it as the default,
    // so say so instead of running with a value the user did not write
    // text fields are never numbers: a catalog id like "3e2024c1..." reads as 3e2024 = inf
    const TEXT_KEYS: [&str; 12] = ["modelId", "model", "lib", "libSource", "ref", "value", "title", "pinout", "mpn", "code", "label", "id"];
    for (k, v) in &part.p {
        if let serde_json::Value::String(t) = v {
            if !TEXT_KEYS.contains(&k.as_str()) && parse_value(t).is_some_and(|x| !x.is_finite()) && !specs_of(part).iter().any(|s| s.key == k.as_str()) {
                out.push(
                    Diag::error(
                        codes::E_PARAM,
                        format!("{} parameter {} = {} is not a finite number.", part.id, k, t),
                        format!("Set {} {} to a finite number.", part.id, k),
                    )
                    .with_parts([part.id.clone()])
                    .with_at(part.pins.first().copied()),
                );
            }
        }
    }
    // special shapes
    if part.kind == "vpwl" {
        if let Some(v) = part.p.get("points") {
            let ok = v.as_array().is_some_and(|a| {
                let mut last = f64::NEG_INFINITY;
                a.iter().all(|pt| {
                    pt.as_array().is_some_and(|q| {
                        q.len() == 2
                            && q[0].as_f64().is_some_and(|t| {
                                let r = t >= last && t >= 0.0;
                                last = t;
                                r
                            })
                            && q[1].as_f64().is_some()
                    })
                })
            });
            if !ok {
                out.push(
                    Diag::error(
                        codes::E_PARAM,
                        format!("{} parameter points must be a list of [t, v] pairs with t rising from 0.", part.id),
                        format!("Fix {} points, e.g. [[0,0],[1e-3,5]].", part.id),
                    )
                    .with_parts([part.id.clone()])
                    .with_at(part.pins.first().copied()),
                );
            } else if let Some(r) = part.p.get("r").and_then(|v| v.as_f64()) {
                // repeat (SPICE r=): a time inside the list, before its last point; otherwise the list plays once
                let ts: Vec<f64> = v.as_array().map(|a| a.iter().filter_map(|q| q.get(0).and_then(|t| t.as_f64())).collect()).unwrap_or_default();
                if let (Some(&first), Some(&last)) = (ts.first(), ts.last()) {
                    if !(r >= first && r < last) {
                        out.push(
                            Diag::warning(
                                "W_PARAM",
                                format!("{} repeats from r = {} s, outside its points, {} to {} s. The points play once.", part.id, fmt_num(r), fmt_num(first), fmt_num(last)),
                                format!("Set {} r to a time before its last point, or clear it.", part.id),
                            )
                            .with_parts([part.id.clone()])
                            .with_at(part.pins.first().copied()),
                        );
                    }
                }
            }
        }
    }
    if part.kind == "vpulse" {
        pulse_fit(part, out);
    }
    if part.kind == "opamp" {
        opamp_swing(part, out);
    }
    if part.kind == "reg" {
        if let Some(k) = part.p.get("kind") {
            let ok = matches!(
                k.as_str(),
                Some("ldo" | "buck" | "boost" | "buckboost" | "chargepump" | "iso" | "ref" | "inverter" | "doubler")
            );
            if !ok {
                out.push(
                    Diag::error(
                        codes::E_PARAM,
                        format!("{} parameter kind = {} is unknown. Allowed values: ldo, buck, boost, buckboost, chargepump, iso, ref.", part.id, k),
                        format!("Set {} kind to one of ldo, buck, boost, buckboost, chargepump, iso, ref.", part.id),
                    )
                    .with_parts([part.id.clone()]),
                );
            }
        }
    }
}

/// opamp: the input stage saturates at a differential input of slew / (2 pi gbw) (the slew limit is the stage's current limit
/// into the pole capacitor), so the open-loop output cannot pass gain x that: a low gain or a high gbw beside the default slew
/// would clip the output far below the supply (gain 10, gbw 1 MHz, slew 1 V/us: 1.6 V). The model lets the output reach the rails
/// (see `Opamp::currents`), so what is left to say is that such a part slews faster than its slew spec.
fn opamp_swing(part: &Part, out: &mut Vec<Diag>) {
    let n = |k: &str, d: f64| part.p.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(parse_value))).unwrap_or(d);
    let (gain, gbw, slew) = (n("gain", 1e5), n("gbw", 1e6), n("slew", 1e6));
    if !(gain > 0.0 && gbw > 0.0 && slew > 0.0) {
        return;
    }
    let vsat = slew / (2.0 * std::f64::consts::PI * gbw);
    let swing = gain * vsat;
    if swing < 5.0 {
        out.push(
            Diag::warning(
                "W_PARAM",
                format!(
                    "{}: slew {}, gbw {} and gain {} do not fit together. The engine lets the output reach the supply, so this part slews faster than its {} spec.",
                    part.id,
                    eng(slew, "V/s"),
                    eng(gbw, "Hz"),
                    fmt_num(gain),
                    eng(slew, "V/s")
                ),
                format!("Raise {} slew to at least {}, or raise its gain.", part.id, eng(5.0 * 2.0 * std::f64::consts::PI * gbw / gain, "V/s")),
            )
            .with_parts([part.id.clone()])
            .with_at(part.pins.first().copied()),
        );
    }
}

/// vpulse: rise + width + fall must fit in the period (the engines and SPICE cut the pulse at the next period
/// otherwise, so it never returns to v1 or never reaches v2). Values out of range are reported by the specs.
fn pulse_fit(part: &Part, out: &mut Vec<Diag>) {
    let n = |k: &str, d: f64| part.p.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(parse_value))).unwrap_or(d);
    let (rise, fall, width, period) = (n("rise", 1e-9), n("fall", 1e-9), n("width", 5e-6), n("period", 1e-5));
    if !(rise >= 0.0 && fall >= 0.0 && width >= 0.0 && period > 0.0) {
        return;
    }
    let busy = rise + width + fall;
    if busy > period * (1.0 + 1e-9) {
        let room = period - rise - fall;
        let fix = if room > 0.0 {
            format!("Make {} width at most {} (period − rise − fall), or the period at least {}.", part.id, eng(room, "s"), eng(busy, "s"))
        } else {
            format!("Rise + fall ({}) alone are longer than the period: shorten them, or make {} period at least {}.", eng(rise + fall, "s"), part.id, eng(busy, "s"))
        };
        out.push(
            Diag::warning(
                "W_PARAM",
                format!(
                    "{}: rise {} + width {} + fall {} = {} is longer than the period {}. Each pulse is cut off by the next period.",
                    part.id,
                    eng(rise, "s"),
                    eng(width, "s"),
                    eng(fall, "s"),
                    eng(busy, "s"),
                    eng(period, "s")
                ),
                fix,
            )
            .with_parts([part.id.clone()])
            .with_at(part.pins.first().copied()),
        );
    }
}

fn fmt_num(x: f64) -> String {
    if x == 0.0 || (x.abs() >= 1e-3 && x.abs() < 1e6) {
        let s = format!("{x}");
        s
    } else {
        format!("{x:e}")
    }
}

fn range_text(s: &Spec) -> String {
    match (s.min, s.max, s.open_min) {
        (a, b, _) if a == -INF && b == INF => "any number".into(),
        (a, b, true) if b == INF => format!("> {}", fmt_num(a)),
        (a, b, false) if b == INF => format!(">= {}", fmt_num(a)),
        (a, b, _) => format!("{} to {}", fmt_num(a), fmt_num(b)),
    }
}

#[allow(dead_code)]
pub(crate) fn eng_v(v: f64) -> String {
    eng(v, "V")
}
