//! Subcircuit benches (op-amp, comparator, regulator, reference, generic), pin-role inference and
//! the behavioural fit of our macromodels (bs-parts quick_model) with its measured error.

use crate::bench::{put, x_at, y_at, Ana, Bench, Class, El, Src};

pub(crate) mod discrete;
pub(crate) mod gain;
mod opamp_fit;
pub use opamp_fit::*;
use crate::convert::Converted;
use crate::deck::Deck;
use crate::ng::Plot;
use crate::parse::Library;
use crate::validate::{Job, Outcome, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Behavioural equivalent for the live view.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Fit {
    /// Engine type: opamp, comparator, reg, vref.
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    pub params: BTreeMap<String, f64>,
    /// Our pin index -> subcircuit pin index (engine pin order of `ty`).
    pub pinmap: Vec<usize>,
    /// Bench conditions (supply etc.).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub at: BTreeMap<String, f64>,
    /// Relative error of each measurement, our engine vs ngspice on the same bench.
    pub err: BTreeMap<String, f64>,
    /// Largest of `err`.
    pub max_err: f64,
    /// Error of each measurement divided by its limit (1.0 = at the limit), for the families whose limits are a
    /// table (`ic::fit_opamp` / `fit_comparator`, [`FIGURE_LIMIT`] for the others). `pool::params_record` writes it as `norm`, with
    /// `limit: 1.0` and `over_limit` = any entry above 1.0.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub norm: BTreeMap<String, f64>,
}

impl Fit {
    /// Take `err` as the errors of this fit and judge each by [`FIGURE_LIMIT`].
    pub fn judge(&mut self, err: BTreeMap<String, f64>) {
        self.max_err = err.values().cloned().fold(0.0, f64::max);
        self.norm = err.iter().map(|(k, e)| (k.clone(), e / FIGURE_LIMIT)).collect();
        self.err = err;
    }
}

// ---------------------------------------------------------------- pin roles

fn norm(s: &str) -> String {
    s.to_ascii_lowercase().chars().filter(|c| !matches!(c, '_' | ' ' | '/' | '.')).collect()
}

/// Role of a pin from its name (None for numbers / unknown).
pub fn name_role(name: &str, class: Class) -> Option<&'static str> {
    let n = norm(name);
    let r = match class {
        // Apex boost supplies (`+VB`, `-VB`) and the current-limit sense pins on the output (PA04 `ILIM-10`, `ILIM-11`); TI's `ILIM` goes to V- (OPA547,
        // OPA561: open means no output current); `D1_IN+`, `D1_OUT`, `D1_FB` are the first driver of the THS6212 / THS6222
        Class::Opamp if n == "+vb" => "vp",
        Class::Opamp if n == "-vb" => "vn",
        Class::Opamp if n == "ilim-10" || n == "ilim-11" => "out",
        Class::Opamp if n == "ilim" => "vn",
        // Apex PA41 / PA85 / PA141 ...: the output stage reaches the output through its current-limit resistor, which sits between `CL` and `OUT`
        Class::Opamp if n == "cl" => "out",
        // LTC2053 `_E` (symbol) / `EN/` (header): an active-low enable, held on at V-. The model pulls the pin to V+ through 10 MΩ, which switches it off
        Class::Opamp if n == "e" => "vn",
        Class::Opamp if n == "d1in+" => "inp",
        Class::Opamp if n == "d1fb" => "inn",
        Class::Opamp if n == "d1out" => "out",
        Class::Opamp | Class::Comparator => match n.as_str() {
            "in+" | "+in" | "inp" | "inplus" | "vin+" | "vinp" | "vip" | "ip" | "noninv" | "noninverting" | "ni" | "+" | "pos" | "in1+" | "inpos" | "v+in" | "nin" | "plus" | "ninv" | "posin" | "inputp" | "rs+" | "+input" | "noninvinput" | "plusin" => "inp",
            "in-" | "-in" | "inn" | "inm" | "inminus" | "vin-" | "vinn" | "vinm" | "vim" | "im" | "inv" | "inverting" | "-" | "neg" | "in1-" | "inneg" | "v-in" | "minus" | "iin" | "negin" | "inputn" | "rs-" | "-input" | "invinput" | "minusin" => "inn",
            "v+" | "vcc" | "vdd" | "vs+" | "vpos" | "vp" | "+v" | "+vs" | "vsp" | "avdd" | "vcc+" | "vplus" | "+vcc" | "vc+" | "v++" | "vsupply" | "vs" | "posrail" | "vcci" | "vcco" | "vccio" | "vddi" | "vddo" => "vp",
            "v-" | "vee" | "vss" | "vs-" | "vneg" | "vn" | "-v" | "-vs" | "vsn" | "gnd" | "agnd" | "vminus" | "vee-" | "vc-" | "-vee" | "-vcc" | "com" | "0" | "negrail" | "vcc-" | "veei" | "veeo" | "vssi" | "vsso" => "vn",
            // a ground reference next to separate supplies (audio power amplifiers: `Vpos Vneg GndPin`)
            "gndpin" | "ground" => "gnd",
            // LM311 / LM111 `COL_OUT` (open collector, pulled up by the bench) and `EMIT_OUT` (emitter, to ground)
            "out" | "vout" | "vo" | "output" | "o" | "op" | "out+" | "q" | "colout" | "collector" | "coll" | "outcol" => "out",
            "emitout" | "emitter" | "emit" | "outemit" => "gnd",
            // strobe: normal operation with the pin open or high
            "en" | "enable" | "shdn" | "sd" | "shutdown" | "pd" | "pdbar" | "es" | "ena" | "on" | "onoff" | "ce" | "shdnb" | "enb" | "strobe" | "strob" | "stb" | "encal" => "en",
            _ => return None,
        },
        Class::Regulator => return regulator_role(&n),
        Class::Reference => match n.as_str() {
            "k" | "cathode" | "kat" | "cath" | "c" => "k",
            "a" | "anode" | "an" => "a",
            "ref" | "r" | "fb" | "fdbk" | "refin" | "adj" => "ref",
            "in" | "vin" | "input" | "vi" | "vcc" | "en" | "enable" | "shdn" | "sleep" => "in",
            "out" | "vout" | "output" | "vo" | "vref" | "vrefout" | "refout" | "outs" | "outf" | "outsense" | "outforce" | "voutf" | "vouts" | "vsense" | "vforce" => "out",
            "gnd" | "com" | "ground" | "vss" | "gndf" | "gnds" | "gndsense" | "gndforce" | "agnd" | "pgnd" => "gnd",
            _ => return None,
        },
        _ => return None,
    };
    Some(r)
}

/// Regulator pin role from a normalised name. Numbered copies (`VIN_0`, `GND2`, `VOUT1`) share the
/// role. `sense` pins are tied to the output; active-low enables (`ON/OFF`-bar of the LM2576,
/// `INH`, `EN_N`) to ground; power-good / flag outputs get a 100 kΩ pull-up to the input; soft-start,
/// noise-reduction and bypass pins float (1 GΩ: their bias current sets the reference).
pub fn regulator_role(n: &str) -> Option<&'static str> {
    let base = n.trim_end_matches(|c: char| c.is_ascii_digit());
    let base = if base.is_empty() { n } else { base };
    Some(match base {
        "in" | "vin" | "input" | "vi" | "ip" | "vcc" | "vdd" | "pvin" | "avin" | "vbat" | "vinp" | "vbias" | "bias" | "vs" | "vsupply" | "vbb" => "in",
        // LT1580 / LT1581 `POWER` (the pass transistor's supply) and `CONTROL` (the driver's supply: tied to the input like an enable)
        "power" | "pwr" | "vpower" | "vpwr" => "in",
        "out" | "vout" | "output" | "vo" | "op" | "outp" => "out",
        "sense" | "sns" | "vsense" | "outs" | "vouts" | "vos" | "senseout" | "outsense" | "vsns" => "sense",
        "gnd" | "com" | "common" | "ground" | "vgnd" | "agnd" | "pgnd" | "0" | "vss" | "ep" | "pad" | "gndpad" | "sgnd" | "dgnd" | "tab" | "dap" | "epad" | "thermalpad" | "exposedpad" | "exppad" => "gnd",
        // `NR/FB` (TPS731xx adjustable: the feedback pin, also the noise-reduction node)
        "adj" | "adjust" | "fb" | "vfb" | "feedback" | "iadj" | "vadj" | "set" | "fbk" | "nrfb" | "fbnr" => "adj",
        "en" | "enable" | "shdn" | "shdnb" | "on" | "ce" | "sd" | "shutdown" | "ena" | "enin" | "ctrl" | "ctl" | "cont" | "control" | "stby" | "ven" | "vena" => "en",
        "onoffn" | "onoffb" | "inh" | "inhibit" | "enn" | "enb" | "enbar" | "offn" | "sdn" | "onoffbar" => "enl",
        "onoff" => "enl",
        "pg" | "pgood" | "pwrgd" | "pgd" | "flag" | "err" | "error" | "fault" | "reset" | "rst" | "pok" | "resetn" | "rstn" => "pg",
        "ss" | "nr" | "byp" | "bypass" | "cbyp" | "nrss" | "ssnr" | "cnr" | "sstr" | "softstart" | "nc" | "dnc" | "cdelay" | "ct" | "cdly" => "float",
        _ => return None,
    })
}

/// Nominal output voltage from a fixed-output regulator's part name: `LP5907_3P8` (3.8 V),
/// `LT1963-1.5`, `TLV70033` is not parsed (ambiguous), `xxx3V3` (3.3 V).
pub fn nominal_vout(mpn: &str) -> Option<f64> {
    let u = mpn.to_ascii_uppercase();
    let b = u.as_bytes();
    // LT176120 / LT176130 / LT176150: tenths of a volt after the family number
    if u.len() == 8 && u.starts_with("LT") && u[2..].bytes().all(|c| c.is_ascii_digit()) && ["1761", "1762", "1763", "1764"].contains(&&u[2..6]) {
        let x: f64 = u[6..8].parse().ok()?;
        return Some(x / 10.0);
    }
    // LTC3025-1 (adjustable, 0.4 V reference) / -2 / -3 / -4 (1.2 / 1.5 / 1.8 V): the number is the version
    if u.starts_with("LTC3025-") {
        return match &u[8..] {
            "2" => Some(1.2),
            "3" => Some(1.5),
            "4" => Some(1.8),
            _ => None,
        };
    }
    // 78xx / 79xx fixed regulators (`MC7805C`, `LM7912C`, `78L12`, `LM7905-08`, `UA7812C`): the two digits after 78 / 79 are the volts; a
    // `-1` / `-24` after them is a model revision, not an output voltage
    for i in 0..b.len().saturating_sub(3) {
        if !(u[i..].starts_with("78") || u[i..].starts_with("79")) || (i > 0 && b[i - 1].is_ascii_digit()) {
            continue;
        }
        let mut j = i + 2;
        if j < b.len() && matches!(b[j], b'L' | b'M' | b'S') {
            j += 1;
        }
        if j + 2 <= b.len() && b[j].is_ascii_digit() && b[j + 1].is_ascii_digit() && (j + 2 == b.len() || !b[j + 2].is_ascii_digit()) {
            if let Ok(v) = u[j..j + 2].parse::<f64>() {
                if [5.0, 6.0, 8.0, 9.0, 10.0, 12.0, 15.0, 18.0, 20.0, 24.0].contains(&v) {
                    return Some(v);
                }
            }
        }
    }
    for i in 0..b.len() {
        // "_3P8", "-1.5", "3V3"
        let start_ok = i == 0 || matches!(b[i - 1], b'_' | b'-');
        if !b[i].is_ascii_digit() || !start_ok || i == 0 {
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
        } else if b[i - 1] == b'_' && j - i == 1 && (j == b.len() || !b[j].is_ascii_alphanumeric()) && i >= 5 && u.starts_with("LT") {
            // LT176x `_2` `_3` `_5`: whole volts
            let v: f64 = u[i..j].parse().ok()?;
            if (1.0..=9.0).contains(&v) {
                return Some(v);
            }
        } else if b[i - 1] == b'_' && j - i == 2 && (j == b.len() || !b[j].is_ascii_alphanumeric()) && i >= 5 && u.starts_with("LT") {
            // LT176x / LT196x `_15` `_18` `_25` `_33` `_50`: tenths of a volt
            let x: f64 = u[i..j].parse().ok()?;
            let v = x / 10.0;
            if (0.5..=60.0).contains(&v) {
                return Some(v);
            }
        } else if b[i - 1] == b'-' && (j == b.len() || !b[j].is_ascii_alphanumeric()) && j - i <= 2 {
            // "-5", "-12", "-33" (3.3 V in LT naming)
            let x: f64 = u[i..j].parse().ok()?;
            // two digits: LP2985-33 / -50 are 3.3 / 5.0 V; -12 / -15 / -18 are ambiguous (12 V or 1.2 V)
            let v = if j - i == 2 { if x >= 25.0 { x / 10.0 } else { continue } } else { x };
            if (0.5..=60.0).contains(&v) {
                return Some(v);
            }
        }
    }
    None
}

/// Output voltage a voltage reference's part name gives: `LT1004-2.5`, `LM4040_NA2P048`, `LM4040D20` (2.048 V), `REF3225` (2.5 V), `REF5045`,
/// `REF195` (5 V), `ADR3425`, `REF02` (5 V). None for adjustable and selectable parts and for names that say nothing.
pub fn reference_nominal(mpn: &str) -> Option<f64> {
    let u = mpn.to_ascii_uppercase();
    if u.contains("ADJ") {
        return None;
    }
    let code = |prefix: &str| -> Option<String> {
        let r = u.strip_prefix(prefix)?;
        Some(r.chars().take_while(|c| c.is_ascii_digit()).collect())
    };
    // `LM4040` / `LM4050`: grade letter, then 10 / 20 / 25 / 30 / 41 / 50 / 82 (volts: 10, 2.048, 2.5, 3.0, 4.096, 5.0, 8.192)
    for fam in ["LM4040", "LM4050", "ATL4040"] {
        if let Some(r) = u.strip_prefix(fam) {
            let r = r.trim_start_matches('_');
            let r = r.strip_prefix('N').unwrap_or(r);
            let r = r.trim_start_matches(|c: char| c.is_ascii_alphabetic());
            // `NA2P048` (TI spelling): the voltage itself, P for the decimal point
            let vp: String = r.chars().take_while(|c| c.is_ascii_digit() || *c == 'P').collect();
            if vp.contains('P') {
                return vp.replacen('P', ".", 1).parse().ok();
            }
            let d: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            return match d.as_str() {
                "10" => Some(10.0),
                "20" => Some(2.048),
                "25" => Some(2.5),
                "30" => Some(3.0),
                "41" => Some(4.096),
                "50" => Some(5.0),
                "82" => Some(8.192),
                _ => None,
            };
        }
    }
    // REF3x12 / 18 / 20 / 25 / 30 / 33 / 40 (TI series references), REF50xx
    for fam in ["REF30", "REF31", "REF32", "REF33"] {
        if u.starts_with(fam) {
            let d = code("REF")?;
            if d.len() == 4 {
                return match &d[2..] {
                    "12" => Some(1.25),
                    "18" => Some(1.8),
                    "20" => Some(2.048),
                    "25" => Some(2.5),
                    "30" => Some(3.0),
                    "33" => Some(3.3),
                    "40" => Some(4.096),
                    _ => None,
                };
            }
        }
    }
    if let Some(d) = code("REF50") {
        if d.len() == 2 {
            return match d.as_str() {
                "10" => Some(10.0),
                "20" => Some(2.048),
                "25" => Some(2.5),
                "30" => Some(3.0),
                "40" => Some(4.096),
                "45" => Some(4.5),
                "50" => Some(5.0),
                _ => None,
            };
        }
    }
    // ADR34xx (1.2 / 2.0 / 2.5 / 3.0 / 3.3 / 4.096 / 5.0 V) and ADR44xx / ADR45xx (2.048 for 20)
    for (fam, v20) in [("ADR34", 2.0), ("ADR44", 2.048), ("ADR45", 2.048)] {
        if let Some(d) = code(fam) {
            if d.len() == 2 {
                return match d.as_str() {
                    "12" => Some(1.2),
                    "20" => Some(v20),
                    "25" => Some(2.5),
                    "30" => Some(3.0),
                    "33" => Some(3.3),
                    "40" => Some(4.096),
                    "50" => Some(5.0),
                    _ => None,
                };
            }
        }
    }
    // ADI REF19x: 191 2.048, 192 2.5, 193 3.0, 194 4.5, 195 5.0, 196 3.3, 198 4.096; REF01 / REF10 10 V, REF02 / REF05 5 V, REF03 / REF43 2.5 V
    if let Some(d) = code("REF") {
        return match d.as_str() {
            "191" => Some(2.048),
            "192" => Some(2.5),
            "193" => Some(3.0),
            "194" => Some(4.5),
            "195" => Some(5.0),
            "196" => Some(3.3),
            "198" => Some(4.096),
            "01" | "10" => Some(10.0),
            "02" | "05" => Some(5.0),
            "03" | "43" => Some(2.5),
            _ => nominal_vout(mpn),
        };
    }
    // `LT1790-4096` (millivolts), `LT1004-2.5`, `LT6654-3.3`: the voltage after a dash
    if let Some(i) = u.rfind('-') {
        let t = &u[i + 1..];
        if t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()) {
            return t.parse::<f64>().ok().map(|x| x / 1000.0);
        }
        if t == "125" {
            return Some(1.25);
        }
        // `LT1021-10`, `LT1021-5`, `LT1021-7`: whole volts up to 10 (a two-digit -12 / -15 could be 1.2 V)
        if (1..=2).contains(&t.len()) && t.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(v) = t.parse::<f64>() {
                if (1.0..=10.0).contains(&v) {
                    return Some(v);
                }
            }
        }
    }
    nominal_vout(mpn)
}

/// Pin names of the LTspice symbol (`.asy`) of a model, in SPICE order: the LTspice library's models take numbered pins
/// (`.subckt LT3008 1 2 3 4 5`) and the symbol is the only place that says which is which (`IN OUT ADJ GND _SHDN`).
/// None when the machine has no LTspice install or no symbol of that name.
pub fn symbol_pin_names(model: &str) -> Option<Vec<String>> {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    static INDEX: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    let idx = INDEX.get_or_init(|| {
        let mut m = HashMap::new();
        if let Some(la) = std::env::var_os("LOCALAPPDATA") {
            let mut stack = vec![PathBuf::from(la).join("LTspice").join("lib").join("sym")];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().map(|x| x.eq_ignore_ascii_case("asy")).unwrap_or(false) {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            m.entry(stem.to_ascii_lowercase()).or_insert(p.clone());
                        }
                    }
                }
            }
        }
        m
    });
    let p = idx.get(&model.to_ascii_lowercase())?;
    parse_asy_pins(&std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())?)
}

/// `PINATTR PinName` / `PINATTR SpiceOrder` pairs of an LTspice symbol, ordered by SpiceOrder.
pub fn parse_asy_pins(text: &str) -> Option<Vec<String>> {
    let mut pins: Vec<(usize, String)> = vec![];
    let mut name: Option<String> = None;
    let mut order: Option<usize> = None;
    let mut open = false;
    let flush = |name: &mut Option<String>, order: &mut Option<usize>, pins: &mut Vec<(usize, String)>| {
        if let (Some(n), Some(o)) = (name.take(), order.take()) {
            pins.push((o, n));
        }
    };
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with("PIN ") {
            if open {
                flush(&mut name, &mut order, &mut pins);
            }
            open = true;
            name = None;
            order = None;
        } else if let Some(r) = l.strip_prefix("PINATTR PinName ") {
            name = Some(r.trim().to_string());
        } else if let Some(r) = l.strip_prefix("PINATTR SpiceOrder ") {
            order = r.trim().parse().ok();
        }
    }
    if open {
        flush(&mut name, &mut order, &mut pins);
    }
    if pins.is_empty() {
        return None;
    }
    pins.sort_by_key(|p| p.0);
    // SpiceOrder runs 1..n; a symbol may leave out internal pins of the model (LT3009-3.3.asy names IN OUT GND _SHDN as 1 2 4 5
    // of `.subckt LT3009-3.3 1 2 3 4 5`, LT3020-1.2.asy 1 4 5 7 of 7): the gaps are NC when at least three pins are named (the
    // caller also wants the highest SpiceOrder to be the model's pin count)
    let n = pins.last().map(|p| p.0).unwrap_or(0);
    let gaps = n.saturating_sub(pins.len());
    if pins.windows(2).any(|w| w[0].0 == w[1].0) || pins[0].0 == 0 || (gaps > 0 && pins.len() < 3) {
        return None;
    }
    let mut out = vec!["NC".to_string(); n];
    for (o, name) in pins {
        out[o - 1] = name;
    }
    Some(out)
}

/// Role of a pin from a symbol's pin name: `ADJ/SENSE`, `SHDN/UVLO`, `_SHDN` take the first part that has a role.
pub fn symbol_role(name: &str, class: Class) -> Option<&'static str> {
    name.split(|c: char| matches!(c, '/' | ',' | ' ')).filter(|t| !t.is_empty()).find_map(|t| name_role(t, class))
}

/// Pin names a numbered-pin subcircuit has in its LTspice symbol, as names `name_role` reads for this class (the role the
/// symbol name has, spelled the way the class's own tables spell it; a name without a role stays as it is). None when
/// the pins are not all numbers, or there is no symbol with as many pins.
pub fn effective_pin_names(model: &str, pins: &[String], class: Class) -> Option<Vec<String>> {
    if pins.is_empty() || !pins.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    if !matches!(class, Class::Opamp | Class::Comparator | Class::Regulator | Class::Reference) {
        return None;
    }
    let names = symbol_pin_names(model)?;
    if names.len() != pins.len() {
        return None;
    }
    Some(canonical_pin_names(names, class))
}

/// Pin names as the class's own role table spells them (see `effective_pin_names`).
pub fn canonical_pin_names(names: Vec<String>, class: Class) -> Vec<String> {
    names
        .into_iter()
        .map(|n| match (symbol_role(&n, class), class) {
            (Some("inp"), _) => "in+".to_string(),
            (Some("inn"), _) => "in-".to_string(),
            (Some("vp"), _) => "v+".to_string(),
            (Some("vn"), _) => "v-".to_string(),
            (Some("out"), _) => "out".to_string(),
            (Some("en"), _) => "en".to_string(),
            (Some("gnd"), Class::Regulator | Class::Reference) => "gnd".to_string(),
            (Some("gnd"), _) => "gndpin".to_string(),
            (Some("in"), _) => "in".to_string(),
            (Some("adj"), _) => "adj".to_string(),
            (Some("sense"), _) => "sense".to_string(),
            (Some("enl"), _) => "enn".to_string(),
            (Some("pg"), _) => "pg".to_string(),
            (Some("float"), _) => "nc".to_string(),
            (Some("k"), _) => "k".to_string(),
            (Some("a"), _) => "a".to_string(),
            (Some("ref"), _) => "ref".to_string(),
            _ => n,
        })
        .collect()
}

/// Pin names a numbered-pin subcircuit lists in its header (`* PINOUT ORDER GNDF GNDS EN IN OUTS OUTF`, the TI PSpice
/// style; a second `PINOUT ORDER 1 2 3 4 5 6` line carries the numbers). The line with as many names as pins, not all
/// numbers.
pub fn pinout_order_names(comments: &[String], npins: usize) -> Option<Vec<String>> {
    for c in comments {
        let t = c.trim_start_matches('*').trim();
        let l = t.to_ascii_lowercase();
        let Some(rest) = l.strip_prefix("pinout order").or_else(|| l.strip_prefix("pin order")).or_else(|| l.strip_prefix("pinout is")).or_else(|| l.strip_prefix("pinout:")) else { continue };
        let skip = t.len() - rest.len();
        let toks: Vec<String> = t[skip..].split_whitespace().map(|x| x.trim_matches(|ch| matches!(ch, ',' | ';' | '|')).to_string()).filter(|x| !x.is_empty()).collect();
        if toks.len() == npins && !toks.iter().all(|x| x.chars().all(|ch| ch.is_ascii_digit())) {
            return Some(toks);
        }
    }
    None
}

/// The pin names of a regulator written as one row of comment text right above the `.subckt` line, in pin order (the Linear
/// Technology `*CCM` macro-models: `*   OUT ADJ GND SDN IN` for LT1521, with no keyword before it). All names must be regulator pin
/// names and their number the number of pins. LT1121's row reads `IN ADJ GND SDN IN` (a typo: it is the LT1521's pinout, pin 1 is OUT):
/// a second input with no output makes the first one the output.
pub fn regulator_name_row(comments: &[String], npins: usize) -> Option<Vec<String>> {
    let row = comments.iter().rev().find(|c| c.trim_start_matches('*').trim().len() > 0)?;
    let mut toks: Vec<String> = row.trim_start_matches('*').split_whitespace().map(|t| t.to_string()).collect();
    if toks.len() != npins || toks.iter().any(|t| regulator_role(&norm(t)).is_none() || t.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let roles: Vec<_> = toks.iter().map(|t| regulator_role(&norm(t))).collect();
    let n = |r: &str| roles.iter().filter(|x| **x == Some(r)).count();
    if n("in") == 2 && n("out") == 0 {
        let k = roles.iter().position(|r| *r == Some("in"))?;
        toks[k] = "OUT".to_string();
    }
    let n = |r: &str| toks.iter().filter(|t| regulator_role(&norm(t)) == Some(r)).count();
    (n("in") == 1 && n("out") == 1 && n("gnd") == 1).then_some(toks)
}

/// Roles from the classic vendor comment "ladder" above a `.subckt` (TI / National / ADI):
/// `* non-inverting input` / `* | inverting input` / ... in pin order.
pub fn ladder_roles(comments: &[String], npins: usize) -> Option<Vec<&'static str>> {
    let mut roles = vec![];
    for c in comments {
        let l = c.to_ascii_lowercase();
        let r = if l.contains("non-inverting") || l.contains("noninverting") || l.contains("non inverting") || l.contains("+input") || l.contains("positive input") {
            "inp"
        } else if l.contains("inverting") || l.contains("-input") || l.contains("negative input") {
            "inn"
        } else if (l.contains("positive") && (l.contains("supply") || l.contains("power") || l.contains("rail"))) || l.contains("vcc") && l.contains("supply") {
            "vp"
        } else if (l.contains("negative") && (l.contains("supply") || l.contains("power") || l.contains("rail"))) || l.contains("vee") && l.contains("supply") {
            "vn"
        } else if l.contains("output ground") || l.contains("emitter") || (l.contains("ground") && !l.contains("supply") && !l.contains("input")) {
            // TI comparators (LM311 / LP111 / LT1011): `OUTPUT GROUND` is the emitter of the open-collector output stage
            "gnd"
        } else if l.contains("output") && !l.contains("output stage") {
            "out"
        } else if l.contains("shutdown") || l.contains("enable") || l.contains("power down") || l.contains("power-down") || l.contains("powerdown") {
            "en"
        } else {
            continue;
        };
        if !roles.contains(&r) || r == "en" {
            roles.push(r);
        }
    }
    if roles.len() >= 5 && roles.len() <= npins && ["inp", "inn", "vp", "vn", "out"].iter().all(|r| roles.contains(r)) {
        Some(roles)
    } else {
        None
    }
}

/// Roles from a pin ladder by position: the number of bars in front of a label is the index of its pin (`* rg1` / `* | inverting input` / `* | |
/// non-inverting input` ...), so a label that says nothing (AD624 `rg1`, OPA547 `CURRENT LIMIT ADJUST`, AD797 `decompensation`) leaves its pin open
/// instead of shifting the pins after it, as `ladder_roles` does. A reference pin sits at mid-supply and a sense pin on the output (`gain::gain_bench`).
pub fn bar_ladder_roles(comments: &[String], npins: usize, class: Class) -> Option<Vec<&'static str>> {
    if class != Class::Opamp {
        return None;
    }
    let mut labels: Vec<Option<String>> = vec![None; npins];
    let mut prev_plain: Option<String> = None;
    let mut any = false;
    for c in comments {
        let body = c.trim_start_matches('*');
        let bars = body.matches('|').count();
        let text = body.rsplit('|').next().unwrap_or("").trim();
        if bars == 0 {
            // the first pin's label has no bar: the last line before the first bar, after a heading like `connections:`
            prev_plain = Some(text.rsplit(':').next().unwrap_or("").trim().to_string());
            continue;
        }
        if text.is_empty() {
            continue;
        }
        if !any {
            any = true;
            if bars == 1 {
                labels[0] = prev_plain.take().filter(|t| !t.is_empty());
            }
        }
        if bars >= npins || labels[bars].is_some() {
            return None;
        }
        labels[bars] = Some(text.to_string());
    }
    if !any || labels.iter().skip(1).take_while(|l| l.is_some()).count() < 4 {
        return None;
    }
    // a pin tied to a supply beside the supply pin itself: not counted as a second supply
    let mut tied = vec![];
    let roles: Vec<&'static str> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let Some(l) = l else { return "x" };
            let low = l.to_ascii_lowercase();
            if low.starts_with("reference") {
                "ref"
            } else if low.starts_with("gnd") || low.contains("ground") {
                // `GND(REFERENCE)` / `OUTPUT GROUND`: the reference or output ground pin, not a second negative rail
                "gnd"
            } else if low == "sense" {
                "fb"
            } else if low.contains("negative output") || low == "outputn" {
                // the second output of a differential amplifier (THS7530)
                "x"
            } else if low.starts_with("enable") || low.starts_with("shutdown") || low.starts_with("powerdown") || low.starts_with("power down") {
                "en"
            } else if low.starts_with("current limit") {
                // OPA547: open means no output current
                tied.push(i);
                "vn"
            } else if low.contains("vcc coll") {
                // EL2022: the output transistors' own supply pins, `Vcc coll` and `-Vcc coll`
                tied.push(i);
                if low.starts_with('-') { "vn" } else { "vp" }
            } else {
                name_role(l, class).filter(|r| *r != "en" && l.len() >= 2).or_else(|| describe_role(l, class)).or_else(|| first_channel_role(l, class)).unwrap_or("x")
            }
        })
        .collect();
    let once = |r: &&str| roles.iter().enumerate().filter(|(i, x)| *x == r && !tied.contains(i)).count() == 1;
    ["inp", "inn", "vp", "vn", "out"].iter().all(once).then_some(roles)
}

/// Labels of a pin ladder in a header: `* +IN` / `* | -IN` / `* | | V+` / ... / `* | | | | | GND QOUT QOUTCOMP` (Maxim, ADI): the first
/// label has no bar, every later line carries bars before its label(s), a line may name several pins. Lower case; a number and its
/// `V` are one label (`10.0 V`).
pub fn ladder_labels(comments: &[String]) -> Vec<String> {
    let lines: Vec<(bool, Vec<String>)> = comments
        .iter()
        .map(|c| {
            let body = c.trim_start_matches('*');
            let toks: Vec<String> = body.split(|ch: char| ch == '|' || ch.is_whitespace()).filter(|t| !t.is_empty() && !t.ends_with(':')).map(|t| t.to_ascii_lowercase()).collect();
            let mut merged: Vec<String> = vec![];
            for t in toks {
                if t == "v" && merged.last().map(|p| p.parse::<f64>().is_ok()).unwrap_or(false) {
                    let p = merged.pop().unwrap();
                    merged.push(format!("{p} v"));
                } else {
                    merged.push(t);
                }
            }
            (body.contains('|'), merged)
        })
        .collect();
    let Some(first) = lines.iter().position(|(bar, l)| *bar && !l.is_empty()) else { return vec![] };
    let mut labels: Vec<String> = vec![];
    if first > 0 && !lines[first - 1].0 && lines[first - 1].1.len() == 1 && lines[first - 1].1[0].len() <= 16 {
        labels.push(lines[first - 1].1[0].clone());
    } else if first > 0 && !lines[first - 1].0 && lines[first - 1].1.len() == 2 && lines[first - 1].1[1] == "v" {
        labels.push(lines[first - 1].1.join(" "));
    }
    for (bar, l) in &lines[first..] {
        if *bar {
            labels.extend(l.iter().cloned());
        }
    }
    labels
}

/// Roles of an op-amp / comparator from a short-label pin ladder (`+IN`, `-IN`, `V+`, `V-`, `LE`, `GND`, `QOUT`, ...; Maxim MAX9xx).
/// A ground label next to a negative supply is the logic ground; the latch enable and other unknown pins stay `x`.
pub fn short_ladder_roles(comments: &[String], npins: usize, class: Class) -> Option<Vec<&'static str>> {
    if !matches!(class, Class::Opamp | Class::Comparator) {
        return None;
    }
    let labels = ladder_labels(comments);
    if labels.len() != npins {
        return None;
    }
    let has_vneg = labels.iter().any(|l| matches!(norm(l).as_str(), "v-" | "vee" | "vss" | "-v" | "vs-" | "vee-"));
    let roles: Vec<&'static str> = labels
        .iter()
        .map(|l| match norm(l).as_str() {
            "gnd" | "ground" | "agnd" if has_vneg => "gnd",
            "qout" | "outq" | "qoutput" => "out",
            _ => name_role(l, class).filter(|r| *r != "en").unwrap_or("x"),
        })
        .collect();
    let core = ["inp", "inn", "vp", "vn", "out"];
    if core.iter().all(|r| roles.iter().filter(|x| *x == r).count() == 1) {
        Some(roles)
    } else {
        None
    }
}

/// Pin orders of the shunt references whose third pin is not a TL431 reference input: tied to the cathode like a TL431 they
/// read a wrong voltage that still looks flat. The LT1009's ADJ is a trim pin that stays open (2.50 V, tied 2.64 V); the
/// LM4041 adjustable's reference is between V+ and FB, so FB on V- is the 1.233 V minimum setting (FB on V+ read 0.71 V).
fn reference_adjust_orders(mpn: &str, pins: &[String]) -> Vec<Vec<&'static str>> {
    let u = mpn.to_ascii_uppercase();
    if pins.len() != 3 {
        return vec![];
    }
    let named = |p: &String| p.to_ascii_uppercase();
    if u.starts_with("LT1009") {
        return vec![if named(&pins[0]) == "MINUS" { vec!["a", "k", "x"] } else { vec!["k", "a", "x"] }];
    }
    if u.starts_with("LM4041") && u.contains("ADJ") {
        return vec![pins.iter().map(|p| if named(p) == "V+" { "k" } else { "a" }).collect()];
    }
    vec![]
}

/// Role lists of a reference whose header lists its pins as a ladder (`* | 5.0 V` / `* | | 2.5 V` / `* | | | GND` / ... `VIN`, the
/// ADI AD584 style): one list per fixed-voltage output pin (several outputs tied together would short each other), ground,
/// supply and enable / strobe pins taken from their labels, the rest floating.
pub fn reference_ladders(comments: &[String], npins: usize) -> Vec<Vec<&'static str>> {
    let labels = ladder_labels(comments);
    if labels.len() != npins || npins < 4 {
        return vec![];
    }
    let is_volts = |l: &str| l.strip_suffix('v').map(|x| x.trim().parse::<f64>().is_ok()).unwrap_or(false);
    let mut base: Vec<&'static str> = vec![];
    let mut outs: Vec<usize> = vec![];
    for (i, l) in labels.iter().enumerate() {
        base.push(if l == "gnd" || l == "ground" || l == "com" {
            "gnd"
        } else if l == "vin" || l == "vcc" || l == "v+" || l == "in" || l == "enable" || l == "en" || l == "shdn" {
            "in"
        } else {
            if is_volts(l) || l == "out" || l == "vout" {
                outs.push(i);
            }
            "x"
        });
    }
    if !base.contains(&"gnd") || !base.iter().any(|r| *r == "in") || outs.is_empty() {
        return vec![];
    }
    // lowest output voltage first would be a guess; keep the ladder order but try the middle outputs before the extremes (the 10 V
    // output of a 15 V sweep is in drop-out)
    let mut order = outs.clone();
    // the highest voltage first: on a multi-output reference it is the output pin, the lower ones are divider taps
    order.sort_by_key(|&i| {
        let v = labels[i].trim_end_matches('v').trim().parse::<f64>().unwrap_or(0.0);
        -((v * 100.0) as i64)
    });
    order
        .into_iter()
        .map(|o| {
            let mut r = base.clone();
            r[o] = "out";
            r
        })
        .collect()
}

/// Indexes of the pins a header names as the junction temperature (`*20=DRAIN 10=GATE 30=SOURCE 50=VTEMP`: pin 50). The node takes volts
/// as °C and must be held at the ambient, not left open.
pub fn vtemp_pin_indices(comments: &[String], pins: &[String]) -> Vec<usize> {
    let mut out = vec![];
    for c in comments {
        // `50 = VTEMP` and `50=VTEMP` read the same
        let t = c.replace(" = ", "=").replace("= ", "=").replace(" =", "=");
        for tok in t.split_whitespace() {
            let Some((pin, what)) = tok.split_once('=') else { continue };
            if what.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()).eq_ignore_ascii_case("vtemp") {
                if let Some(i) = pins.iter().position(|p| p.eq_ignore_ascii_case(pin.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()))) {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
        }
    }
    out
}

/// Comment lines just above a subcircuit header (up to 25, nearest last).
pub fn header_comments(lib: &Library, file: usize, line: usize) -> Vec<String> {
    let Ok(raw) = std::fs::read(&lib.files[file].path) else { return vec![] };
    let (text, _) = crate::text::decode(&raw);
    comments_above(&text, line)
}

/// The comment block above `line` (1-based subckt line) of a vendor file: `header_comments` for callers that do not hold
/// the parsed library (the multi-pin live-view families read the one file they fit).
pub fn header_comments_at(path: &std::path::Path, line: usize) -> Vec<String> {
    let Ok(raw) = std::fs::read(path) else { return vec![] };
    let (text, _) = crate::text::decode(&raw);
    comments_above(&text, line)
}

fn comments_above(text: &str, line: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    let mut i = line.saturating_sub(1);
    while i > 0 && out.len() < 25 {
        i -= 1;
        let t = lines.get(i).map(|s| s.trim()).unwrap_or("");
        if t.starts_with('*') || t.is_empty() {
            if !t.is_empty() {
                out.push(t.to_string());
            }
        } else {
            break;
        }
    }
    // a pinout row further up in the same block (INA326: 30 lines of features under it)
    while i > 0 && out.len() >= 25 {
        i -= 1;
        let t = lines.get(i).map(|s| s.trim()).unwrap_or("");
        if !t.starts_with('*') && !t.is_empty() {
            break;
        }
        if t.trim_start_matches('*').trim_start().get(..6).is_some_and(|w| w.eq_ignore_ascii_case("pinout")) {
            out.push(t.to_string());
        }
    }
    out.reverse();
    out
}

/// Comment lines right after a subcircuit header (`* 5 --> - SUPPLY (VEE)` designations inside the
/// body, before the first element), up to 25.
pub fn body_comments(lib: &Library, file: usize, line: usize) -> Vec<String> {
    let Ok(raw) = std::fs::read(&lib.files[file].path) else { return vec![] };
    let (text, _) = crate::text::decode(&raw);
    comments_below(&text, line)
}

/// The comment lines right after the subckt header at `line` of `path`: `body_comments` without a parsed library.
pub fn body_comments_at(path: &std::path::Path, line: usize) -> Vec<String> {
    let Ok(raw) = std::fs::read(path) else { return vec![] };
    let (text, _) = crate::text::decode(&raw);
    comments_below(&text, line)
}

fn comments_below(text: &str, line: usize) -> Vec<String> {
    let mut out = vec![];
    for l in text.lines().skip(line).take(40) {
        let t = l.trim();
        if t.starts_with('+') || t.is_empty() {
            continue;
        }
        if !t.starts_with('*') {
            break;
        }
        out.push(t.to_string());
        if out.len() >= 25 {
            break;
        }
    }
    out
}

/// Role of a pin description ("(+) INPUT", "- SUPPLY (VEE)", "non-inverting input", "output").
fn describe_role(d: &str, class: Class) -> Option<&'static str> {
    let l = d.to_ascii_lowercase();
    let has = |k: &str| l.contains(k);
    match class {
        Class::Opamp | Class::Comparator => {
            if has("non-inv") || has("noninv") || (has("input") && (has("(+)") || has("+ input") || has("+input") || has("positive"))) {
                Some("inp")
            } else if has("inverting") || (has("input") && (has("(-)") || has("- input") || has("-input") || has("negative"))) {
                Some("inn")
            } else if (has("supply") || has("power") || has("rail")) && (has("+") || has("positive") || has("vcc") || has("v+") || has("vdd")) {
                Some("vp")
            } else if (has("supply") || has("power") || has("rail") || has("ground") || has("gnd")) && (has("-") || has("negative") || has("vee") || has("v-") || has("vss") || has("ground") || has("gnd")) {
                Some("vn")
            } else if has("output") {
                Some("out")
            // `* 6 STANDBY` (TS902, TS904, TS3V902): it floats low and keeps the part off
            } else if class == Class::Opamp && has("standby") {
                Some("en")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Roles from explicit pin designations in the header / body comments: `* 5 --> - SUPPLY (VEE)`,
/// `* 3 = (+) INPUT`, `* pin 6: output` (the National / Boyle listing style). Every subckt pin
/// named in a designation gets that role; Some only when the class's core roles are all found.
pub fn explicit_roles(comments: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    if !matches!(class, Class::Opamp | Class::Comparator) {
        return None;
    }
    let mut roles: Vec<&'static str> = vec!["x"; pins.len()];
    let mut grounds: Vec<usize> = vec![];
    for c in comments {
        let t = c.trim_start_matches('*').trim();
        let t = t.strip_prefix("pin").map(|x| x.trim()).unwrap_or(t);
        let sep = ["-->", "->", "=", ":"].iter().filter_map(|sep| t.find(sep).map(|p| (p, sep.len()))).min();
        let (tok, rest) = match sep {
            Some(pos) if !t[..pos.0].trim().is_empty() && !t[..pos.0].trim().contains(' ') => (t[..pos.0].trim(), &t[pos.0 + pos.1..]),
            // `* 1 INVERTING INPUT` (the SGS-Thomson macro-models, whose pin list is not in numeric order): a description only, never over a designation
            _ => {
                let Some((a, b)) = t.split_once(char::is_whitespace) else { continue };
                let Some(k) = pins.iter().position(|p| p.eq_ignore_ascii_case(a)) else { continue };
                if roles[k] == "x" {
                    if let Some(r) = describe_role(b, class) {
                        roles[k] = r;
                    }
                }
                continue;
            }
        };
        let Some(k) = pins.iter().position(|p| p.eq_ignore_ascii_case(tok)) else { continue };
        // "1 = IN+" (Maxim): the description is a pin name
        let first_word = rest.split_whitespace().next().unwrap_or("");
        if matches!(norm(first_word).as_str(), "gnd" | "ground" | "agnd") {
            grounds.push(k);
        }
        if let Some(r) = name_role(first_word, class).filter(|r| *r != "en" && first_word.len() >= 2).or_else(|| shutdown_name(first_word)).or_else(|| describe_role(rest, class)).or_else(|| first_channel_role(first_word, class)) {
            roles[k] = r;
        }
    }
    let core = ["inp", "inn", "vp", "vn", "out"];
    // `12 = VEE` and `16 = GND` (MAX4444): the ground is no second negative supply
    if roles.iter().filter(|x| **x == "vn").count() > grounds.len() {
        for k in grounds {
            roles[k] = "gnd";
        }
    }
    // two supply pins of one polarity (`7 = VCC`, `8 = VCC`) are one supply
    if core.iter().all(|r| {
        let c = roles.iter().filter(|x| *x == r).count();
        c == 1 || (c > 1 && matches!(*r, "vp" | "vn"))
    }) {
        Some(roles)
    } else {
        None
    }
}

/// A designated shut-down or disable pin (`5 = SHDN_`, `1 = DISABLE_`, `5 = SHDN1_`): it floats low and keeps the part off (MAX4336: output 0 V
/// whatever the input), so the bench ties it to the positive supply.
fn shutdown_name(word: &str) -> Option<&'static str> {
    let n = norm(word);
    (word.eq_ignore_ascii_case("en") || ["shdn", "shutdown", "disable", "enable"].iter().any(|k| n.starts_with(k))).then_some("en")
}

/// Op-amp pins from a row of names over a row of node numbers in the first comments of a subcircuit, which need not follow the order of its
/// pins (`*     +IN -IN OUT +VSS CMP1 CMP2 -VSS` / `*NODE: 1   36  15  20   11   6    12`, the transistor-level decks of Bordodynov's library: CA3130A).
pub fn node_row_roles(comments: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    if class != Class::Opamp {
        return None;
    }
    let k = comments.iter().position(|c| c.trim_start_matches('*').trim_start().to_ascii_uppercase().starts_with("NODE:"))?;
    let nodes: Vec<&str> = comments[k].split_once(':')?.1.split_whitespace().collect();
    let names: Vec<&str> = comments.get(k.checked_sub(1)?)?.trim_start_matches('*').split_whitespace().collect();
    if nodes.len() != names.len() || nodes.len() != pins.len() {
        return None;
    }
    let mut roles = vec!["x"; pins.len()];
    for (node, name) in nodes.iter().zip(&names) {
        let i = pins.iter().position(|p| p == node)?;
        // the supplies of a CMOS part, signed
        roles[i] = match name.to_ascii_lowercase().as_str() {
            "+vss" | "+vdd" => "vp",
            "-vss" | "-vdd" => "vn",
            n => name_role(n, class).filter(|r| *r != "en").unwrap_or("x"),
        };
    }
    ["inp", "inn", "vp", "vn", "out"].iter().all(|r| roles.iter().filter(|x| *x == r).count() == 1).then_some(roles)
}

/// Op-amp pins from a Linear Technology `[Spice2]` node list in the header (`* Node List: IN+(3) IN-(2) VCC(7) VEE(4) OUT(6) SHDN(8)`
/// over `.SUBCKT LT6010 3 2 7 4 6 8`, the LT macros in Micro-Cap's linear.lib): each name with the node it is on. A shut-down pin is an
/// `en` (tied high, and the order with it at V- follows, see [`candidates`]).
pub fn node_list_roles(comments: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    if !matches!(class, Class::Opamp | Class::Comparator) {
        return None;
    }
    let c = comments.iter().find(|c| c.trim_start_matches('*').trim_start().to_ascii_lowercase().starts_with("node list"))?;
    let list = c.split_once(':')?.1;
    let mut roles = vec!["x"; pins.len()];
    let mut n = 0;
    for tok in list.split_whitespace() {
        let (name, rest) = tok.split_once('(')?;
        let node = rest.strip_suffix(')')?;
        let i = pins.iter().position(|p| p.eq_ignore_ascii_case(node))?;
        roles[i] = name_role(name, class).filter(|r| *r != "en").or_else(|| shutdown_name(name)).unwrap_or("x");
        n += 1;
    }
    (n == pins.len() && ["inp", "inn", "vp", "vn", "out"].iter().all(|r| roles.iter().filter(|x| *x == r).count() == 1)).then_some(roles)
}

/// An LTspice symbol is drawn for LTspice's own model of the part: another library's model of the same name can number its pins otherwise
/// (Micro-Cap's LT6010 `3 2 7 4 6 8` = IN+ IN- VCC VEE OUT SHDN, LTspice's LT6010.asy IN+ IN- OUT VCC VEE SHDN; Micro-Cap's MAX4231
/// `1 = IN+, 2 = VSS, 3 = IN-, 4 = OUT, 5 = SHDN, 6 = VDD`, MAX4231.asy In+ In- V+ V- OUT SHDN). False when the roles the model's own header
/// gives and the symbol's names disagree on a pin both name with an op-amp core role (inputs, supplies, output): the header wins.
pub fn symbol_fits_header(header: &[&'static str], sym_names: &[String], class: Class) -> bool {
    const CORE: [&str; 5] = ["inp", "inn", "vp", "vn", "out"];
    header.len() == sym_names.len()
        && header.iter().zip(sym_names).all(|(h, n)| {
            let s = name_role(n, class);
            !(CORE.contains(h) && s.is_some_and(|s| CORE.contains(&s))) || s == Some(*h)
        })
}

/// Op-amp pins from `PINOUT ORDER` names with the pin numbers on the row under them, over two rows (`* PINOUT ORDER +IN -IN +ILIM -ILIM OUT +VB -VB` /
/// `* 1 2 5 4 3 6 7` / `* COMP COMP +VS -VS` / `* 8 9 10 11`, Apex MP108, MP111). The current-limit pins carry the output and the boost supplies
/// sit on the main ones; the output stage is not connected otherwise.
pub fn two_row_roles(comments: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    if class != Class::Opamp {
        return None;
    }
    let k = comments.iter().position(|c| c.trim_start_matches('*').trim_start().to_ascii_uppercase().starts_with("PINOUT ORDER"))?;
    let row = |i: usize| -> Vec<&str> { comments.get(i).map(|c| c.trim_start_matches('*').split_whitespace().collect()).unwrap_or_default() };
    let (mut names, mut nums) = (row(k)[2..].to_vec(), row(k + 1));
    let (n2, d2) = (row(k + 2), row(k + 3));
    if names.len() != nums.len() || n2.len() != d2.len() || names.len() + n2.len() != pins.len() {
        return None;
    }
    names.extend(n2);
    nums.extend(d2);
    let mut roles = vec!["x"; pins.len()];
    for (name, num) in names.iter().zip(&nums) {
        let i = pins.iter().position(|p| p == num)?;
        roles[i] = match name.to_ascii_uppercase().as_str() {
            "+IN" => "inp",
            "-IN" => "inn",
            "OUT" | "+ILIM" | "-ILIM" => "out",
            "+VB" | "+VS" => "vp",
            "-VB" | "-VS" => "vn",
            _ => "x",
        };
    }
    ["inp", "inn", "out", "vp", "vn"].iter().all(|r| roles.contains(r)).then_some(roles)
}

/// The role of a pin named for the first channel of a dual or quad part (`INA+`, `OUTA`, `IN1-`, `OUT1`; Maxim's `1 = OUTA` headers: MAX4292): the
/// bench runs that channel, the pins of the others stay open.
fn first_channel_role(word: &str, class: Class) -> Option<&'static str> {
    // a line driver's first channel (MAX4362 `T1IN+`, `T1OUT`)
    if let Some(rest) = norm(word).strip_prefix("t1") {
        return name_role(rest, class).filter(|r| *r != "en");
    }
    let (ch, _) = channel_marker(word)?;
    if !matches!(ch, 'a' | '1') {
        return None;
    }
    strip_channel(&norm(word)).iter().find_map(|n| name_role(n, class)).filter(|r| *r != "en")
}

/// Regulator pins from `NAME=pin` designations in the header or the first comment lines of the body (`*VIN=1 GND=2 ENABLE=3 VOUT=5`, the ON
/// Semiconductor style): the role of each designated pin; Some when input, output and a ground (or adjust) pin are all found once.
pub fn regulator_designations(comments: &[String], pins: &[String]) -> Option<Vec<&'static str>> {
    let mut roles: Vec<&'static str> = vec!["x"; pins.len()];
    for c in comments {
        // Linear Technology MicroCap style `*& VOUT<tab>1` (name, then pin: the part's "terminal definitions")
        if let Some(rest) = c.trim_start().strip_prefix("*&") {
            let toks: Vec<&str> = rest.split_whitespace().collect();
            if let [name, pin] = toks[..] {
                if let (Some(k), Some(r)) = (pins.iter().position(|p| p.eq_ignore_ascii_case(pin)), regulator_role(&norm(name))) {
                    roles[k] = r;
                }
            }
            continue;
        }
        let t = c.trim_start_matches('*').replace(" = ", "=").replace("= ", "=").replace(" =", "=");
        for tok in t.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';') {
            let Some((name, pin)) = tok.split_once('=') else { continue };
            let Some(k) = pins.iter().position(|p| p.eq_ignore_ascii_case(pin.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()))) else { continue };
            if let Some(r) = regulator_role(&norm(name.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()))) {
                roles[k] = r;
            }
        }
    }
    let once = |r: &str| roles.iter().filter(|x| **x == r).count() == 1;
    if once("in") && once("out") && (once("gnd") || once("adj")) {
        Some(roles)
    } else {
        None
    }
}

/// Candidate role assignments (role per subckt pin) to try, best first.
/// Variants of a role list whose unknown pins (a latch enable, a strobe, a complementary output) are tied: each one on its own to ground
/// and to the supply, then all together (MAX912: LE low is transparent and the pin floats high; MAX9011: LE high).
fn tie_variants(r: &[&'static str]) -> Vec<Vec<&'static str>> {
    let mut v: Vec<Vec<&'static str>> = vec![];
    let xs: Vec<usize> = (0..r.len()).filter(|&i| r[i] == "x").collect();
    if xs.is_empty() {
        return v;
    }
    if xs.len() <= 3 {
        for &i in &xs {
            for tie in ["gnd", "en"] {
                let mut t = r.to_vec();
                t[i] = tie;
                v.push(t);
            }
        }
    }
    for tie in ["gnd", "en"] {
        v.push(r.iter().map(|x| if *x == "x" { tie } else { *x }).collect());
    }
    v
}

/// Pin name of a complementary comparator output (`OUT-`, `OUTN`, `QB`, `NQ`, ...).
fn is_complementary_output(name: &str) -> bool {
    matches!(norm(name).as_str(), "out-" | "outn" | "outb" | "outbar" | "outm" | "qb" | "qbar" | "qn" | "nq" | "q-" | "vout-" | "voutn" | "outnot" | "qnot")
}

/// Channel marker of a pin name (`INA+` -> 'a', `-IN2` -> '2', `OUTB` -> 'b') with the name before it.
fn channel_marker(name: &str) -> Option<(char, String)> {
    let n = norm(name);
    let t = n.trim_matches(|c| c == '+' || c == '-');
    let c: Vec<char> = t.chars().collect();
    if c.len() < 3 {
        return None;
    }
    let last = c[c.len() - 1];
    if matches!(last, 'a' | 'b' | '1' | '2') {
        Some((last, c[..c.len() - 1].iter().collect()))
    } else {
        None
    }
}

/// Further comparator candidates, tried after the ones the names and the ladder give:
/// - a complementary output pin (`OUT-`, `QB`) becomes role `outn`: the pair is judged on the difference (LVPECL / LVDS comparators);
/// - a part whose two inputs belong to different channels (`INA+` / `INB-`: a supervisor with an internal reference) and a part with
///   a single signal pin (`IN`) get role `sig` on one input: that pin sweeps the supply range, the reference is inside the part.
fn comparator_extra_candidates(pins: &[String], base: &[Vec<&'static str>]) -> Vec<Vec<&'static str>> {
    let mut out: Vec<Vec<&'static str>> = vec![];
    let n = pins.len();
    let compl: Vec<usize> = (0..n).filter(|&i| is_complementary_output(&pins[i])).collect();
    if compl.len() == 1 {
        let c = compl[0];
        for r in base {
            if r.len() == n && r[c] == "x" && r.contains(&"out") {
                let mut d = r.clone();
                d[c] = "outn";
                out.push(d.clone());
                out.extend(tie_variants(&d));
            }
        }
    }
    for r in base {
        if r.len() != n || !r.contains(&"out") {
            continue;
        }
        let (ip, inn) = (r.iter().position(|x| *x == "inp"), r.iter().position(|x| *x == "inn"));
        if let (Some(ip), Some(inn)) = (ip, inn) {
            let (mp, mn) = (channel_marker(&pins[ip]), channel_marker(&pins[inn]));
            if let (Some(a), Some(b)) = (mp, mn) {
                if a.0 != b.0 {
                    for (sig, other) in [(ip, inn), (inn, ip)] {
                        let mut d = r.clone();
                        d[sig] = "sig";
                        d[other] = "x";
                        out.push(d.clone());
                        out.extend(tie_variants(&d));
                    }
                }
            }
        }
    }
    let named: Vec<Option<&'static str>> = pins.iter().map(|p| name_role(p, Class::Comparator)).collect();
    // a behavioural comparator with no supply pin (`out inp inm vss`): the output is referenced to the one rail pin
    if n == 4 && ["inp", "inn", "out", "vn"].iter().all(|r| named.contains(&Some(*r))) {
        out.push(named.iter().map(|r| r.unwrap_or("x")).collect());
    }
    // a shutdown pin (`SHDN`, `SD`) is active high on many comparators (TLV1805): the same orders with it tied low
    for r in base {
        if r.len() != n {
            continue;
        }
        let mut d = r.clone();
        let mut changed = false;
        for i in 0..n {
            if r[i] == "en" && matches!(norm(&pins[i]).as_str(), "shdn" | "sd" | "shutdown" | "pd" | "off") {
                d[i] = "gnd";
                changed = true;
            }
        }
        if changed {
            out.push(d);
        }
    }
    // a single signal pin: no inverting / non-inverting input in the names, an output, a positive supply and a ground
    let sig: Vec<usize> = (0..n).filter(|&i| matches!(norm(&pins[i]).as_str(), "in" | "vin" | "input" | "sig" | "signal" | "sense" | "vsense")).collect();
    if sig.len() == 1 && !named.contains(&Some("inp")) && !named.contains(&Some("inn")) && named.contains(&Some("out")) && named.contains(&Some("vp")) {
        let mut r: Vec<&'static str> = named.iter().map(|r| r.unwrap_or("x")).collect();
        r[sig[0]] = "sig";
        out.push(r.clone());
        out.extend(tie_variants(&r));
    }
    out
}

/// The core roles of an op-amp or comparator (in+, in-, out, V+, V-) the pin names give, when they name each of them exactly
/// once (`VCC VEE IN+ IN- OUT`): pin i's role, None for the pins the names leave open. None when a core role is missing or
/// named twice.
pub fn named_core_roles(pins: &[String], class: Class) -> Option<Vec<Option<&'static str>>> {
    const CORE: [&str; 5] = ["inp", "inn", "out", "vp", "vn"];
    let named: Vec<Option<&'static str>> = pins.iter().map(|p| name_role(p, class).or_else(|| first_channel_role(p, class)).filter(|r| CORE.contains(r))).collect();
    CORE.iter().all(|r| named.iter().filter(|x| **x == Some(*r)).count() == 1).then_some(named)
}

/// The candidate pin orders that agree with the pin names ([`named_core_roles`]) on every named pin. The search over
/// supplies runs each supply over every candidate in turn, so a generic order tried before the named one has worked
/// could win on a supply the part cannot take: MAX4091 (`VCC VEE IN+ IN- OUT`, a 2.7 V to 6 V part) does not follow on
/// +-5 V in its named order, the Boyle order `inp inn vp vn out` (its input on VCC, its supply on IN+ / IN-) seemed to
/// follow there, and the catalog stored pin map 0 1 4 2 3: a gain-2 stage on 5 V read 1.02 V instead of 2.00 V, a
/// quiescent current of 20 nA instead of 100 uA. Names that say it are what the vendor says: the part is fitted on them
/// or not at all. Without complete names (numbered pins, `VP VM VCCP VCCN VS`) every candidate stays.
pub fn agree_with_names(cands: Vec<Vec<&'static str>>, pins: &[String], class: Class) -> Vec<Vec<&'static str>> {
    let Some(named) = named_core_roles(pins, class) else { return cands };
    let agree = |c: &Vec<&'static str>| c.len() == named.len() && named.iter().zip(c).all(|(n, r)| n.is_none_or(|n| n == *r));
    if !cands.iter().any(agree) {
        return cands;
    }
    cands.into_iter().filter(agree).collect()
}

/// Pin names from `* PINOUT ORDER ...` rows, continuing over `* PINOUT ORDER CONTINUED ...` rows (Apex power
/// op-amps: `+IN -IN OUT ILIM-10 ILIM-11 +VB -VB` then `COMP COMP +VS -VS`; the single-row [`pinout_order_names`]
/// reads neither because neither row has all pins).
pub(crate) fn pinout_order_names_continued(comments: &[String], npins: usize) -> Option<Vec<String>> {
    let mut out: Vec<String> = vec![];
    for c in comments {
        let t = c.trim_start_matches('*').trim();
        let l = t.to_ascii_lowercase();
        let Some(rest) = l.strip_prefix("pinout order").or_else(|| l.strip_prefix("pin order")).or_else(|| l.strip_prefix("pinout is")).or_else(|| l.strip_prefix("pinout:")).or_else(|| l.strip_prefix("pinout ")) else { continue };
        let skip = t.len() - rest.len();
        let toks: Vec<String> = t[skip..]
            .split_whitespace()
            .map(|x| x.trim_matches(|ch| matches!(ch, ',' | ';' | '|')).to_string())
            .filter(|x| !x.is_empty())
            .collect();
        let toks: Vec<String> = toks.into_iter().skip_while(|x| x.eq_ignore_ascii_case("continued") || x.eq_ignore_ascii_case("cont") || x.eq_ignore_ascii_case("cont.")).collect();
        if toks.is_empty() || toks.iter().all(|x| x.chars().all(|ch| ch.is_ascii_digit())) {
            continue;
        }
        out.extend(toks);
        if out.len() >= npins {
            break;
        }
    }
    (out.len() == npins).then_some(out)
}

/// [`pinout_order_names_continued`] in the order of the `.SUBCKT` pins. A second row that numbers the names counts when the pins are those
/// numbers in another order (INA327: `PINOUT R1_1 IN- IN+ V- EN R2 VO V+ R1_2` over `PINOUT 1 2 3 4 6 7 8 9 10`, `.SUBCKT INA327 3 2 9 4 8 6 1 10 7`).
fn pinout_names(comments: &[String], pins: &[String]) -> Option<Vec<String>> {
    let names = pinout_order_names_continued(comments, pins.len())?;
    let numbers = comments.iter().find_map(|c| {
        let t = c.trim_start_matches('*').trim();
        let rest = t.get(6..).filter(|_| t.is_char_boundary(6) && t[..6].eq_ignore_ascii_case("pinout"))?;
        let n: Vec<&str> = rest.split_whitespace().filter(|x| x.chars().all(|c| c.is_ascii_digit())).collect();
        (n.len() == pins.len() && pins.iter().all(|p| n.contains(&p.as_str()))).then_some(n)
    });
    let Some(numbers) = numbers else { return Some(names) };
    pins.iter().map(|p| Some(names[numbers.iter().position(|n| n == p)?].clone())).collect()
}

/// A natural role order from `PINOUT ORDER` pin names: the first in+, in- and out; every +V / -V name is a supply
/// (Apex power op-amps list both boost pins `+VB -VB` and main rails `+VS -VS`, and both sit on the rails in the
/// standard connection); current-limit sense pins and compensation pins stay on 1 MOhm like the other spare pins.
/// None when a core role is missing.
fn pinout_ladder(names: &[String], class: Class) -> Option<Vec<&'static str>> {
    const CORE: [&str; 5] = ["inp", "inn", "out", "vp", "vn"];
    let mut roles: Vec<&'static str> = names
        .iter()
        .map(|n| match name_role(n, class) {
            Some(r) if CORE.contains(&r) => r,
            Some("gnd") => "gnd",
            Some("en") => "en",
            _ => "x",
        })
        .collect();
    for r in ["inp", "inn", "out"] {
        let mut first = true;
        for x in roles.iter_mut() {
            if *x == r {
                if first {
                    first = false;
                } else {
                    *x = "x";
                }
            }
        }
    }
    CORE.iter().all(|r| roles.contains(r)).then_some(roles)
}

/// Candidate pin-role orders of an op-amp or comparator subcircuit read from the vendor file's comments at `line`
/// (`header_comments_at` / `body_comments_at`) and the part number, by the same rules as `validate_ic`: explicit pin
/// designations, node lists, pin ladders, the symbol's pin names and the pin names themselves, most plausible first.
/// For the live-view families that fit a subcircuit without the parsed library.
/// The pin roles the header itself states: named pin designations (`* 5 --> - SUPPLY (VEE)`) or a bar ladder
/// (`* CONNECTIONS:` block). None when the header gives no role text: there the pin names and the bench search
/// decide, and a fit on a guessed order is not a fit.
pub fn stated_pin_roles(header: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    explicit_roles(header, pins, class).or_else(|| bar_ladder_roles(header, pins.len(), class)).or_else(|| connection_row_roles(header, pins.len(), class))
}

fn connection_rows(comments: &[String], npins: usize) -> impl Iterator<Item = Vec<String>> + '_ {
    comments.iter().filter_map(move |c| {
        let t = c.trim_start_matches('*').trim();
        let head = t.get(..12).filter(|h| h.eq_ignore_ascii_case("connections:"))?;
        let labels: Vec<String> = t[head.len()..].replace("(+)", " + ").replace("(-)", " - ").split_whitespace().map(String::from).collect();
        (labels.len() == npins).then_some(labels)
    })
}

/// The names of a model's pins: its own, those of `1 = IN+` lines in the header, or those of a pinout row. Empty for a pin without one.
pub fn pin_labels(header: &[String], pins: &[String]) -> Vec<String> {
    if pins.iter().any(|p| p.chars().any(|c| !c.is_ascii_digit())) {
        return pins.to_vec();
    }
    let mut out = vec![String::new(); pins.len()];
    for c in header {
        let Some((n, name)) = c.trim_start_matches('*').split_once('=') else { continue };
        let (Some(k), Some(name)) = (pins.iter().position(|p| p == n.trim()), name.split_whitespace().next()) else { continue };
        out[k] = name.to_string();
    }
    if out.iter().filter(|l| !l.is_empty()).count() >= 5 {
        return out;
    }
    pinout_names(header, pins).unwrap_or_else(|| vec![String::new(); pins.len()])
}

/// The resistors an amplifier of this kind is never used without, by its pin names: a feedback pin on the output's divider to the reference
/// (MAX9918 `FB`, `REFIN`, MCP6N11 `VFG`, `VREF`), the gain resistor of the INA326 (`R1` twice, with `R2`).
pub fn application_links(labels: &[String]) -> Vec<(usize, usize, f64)> {
    let l: Vec<String> = labels.iter().map(|x| norm(x)).collect();
    let at = |names: &[&str]| l.iter().position(|x| names.contains(&x.as_str()));
    if let (Some(f), Some(r), Some(o)) = (at(&["fb", "vfg"]), at(&["ref", "refin", "vref"]), at(&["out", "vout", "vo"])) {
        return vec![(o, f, 10e3), (f, r, 1e3)];
    }
    let r1: Vec<usize> = (0..l.len()).filter(|&k| l[k] == "r1" || l[k] == "r11" || l[k] == "r12").collect();
    match (r1.as_slice(), at(&["r2"])) {
        (&[a, b], Some(_)) => vec![(a, b, 2e3)],
        _ => vec![],
    }
}

/// A feedback resistor for every amplifier of a model by its pin names (MAX4362 `T1IN-` with `T1OUT`, `T2IN-` with `T2OUT`).
pub fn feedback_links(labels: &[String]) -> Vec<(usize, usize, f64)> {
    let l: Vec<String> = labels.iter().map(|x| norm(x)).collect();
    let out = |channel: &str| l.iter().position(|x| x.strip_suffix("out").is_some_and(|c| c == channel));
    (0..l.len()).filter_map(|k| Some((out(l[k].strip_suffix("in-")?)?, k, 10e3))).collect()
}

/// The pins such a row names after a gain, `G10a` and `G10b` of the LT1101: tied to the output and the reference they set another gain.
pub fn gain_strap_pins(comments: &[String], npins: usize) -> Vec<usize> {
    let strap = |l: &String| l.strip_prefix(['G', 'g']).is_some_and(|x| x.starts_with(|c: char| c.is_ascii_digit()));
    connection_rows(comments, npins).next().map_or(vec![], |labels| (0..npins).filter(|&k| strap(&labels[k])).collect())
}

/// Op-amp pins from a row of names in pin order behind `Connections:` (LT1101: `* Connections: Gnd G10a(-) V- V+ (+) G10b Out`). A
/// sign in brackets is a pin of its own. A ground beside a negative supply is the reference of the output.
pub fn connection_row_roles(comments: &[String], npins: usize, class: Class) -> Option<Vec<&'static str>> {
    if class != Class::Opamp {
        return None;
    }
    connection_rows(comments, npins).find_map(|labels| {
        let roles: Vec<&'static str> = labels
            .iter()
            .map(|l| match l.to_ascii_lowercase().as_str() {
                "+" => "inp",
                "-" => "inn",
                "gnd" | "ground" => "gnd",
                n => name_role(n, class).filter(|r| *r != "en").unwrap_or("x"),
            })
            .collect();
        ["inp", "inn", "vp", "vn", "out"].iter().all(|r| roles.iter().filter(|x| *x == r).count() == 1).then_some(roles)
    })
}

/// True when the roles a follower bench used agree with the roles the header states: a header that names the pins
/// (explicit designations or a bar ladder) is the pin map; a fit read on other pins is a wrong reading, not an
/// approximation (LM124/TEMP: the bench read the output pin as a supply and fitted the 65 MHz wrong reading).
pub fn roles_follow_header(header: &[String], pins: &[String], used: &[&str]) -> bool {
    let Some(stated) = stated_pin_roles(header, pins, Class::Opamp) else { return true };
    stated.iter().enumerate().all(|(i, s)| !matches!(*s, "inp" | "inn" | "vp" | "vn" | "out") || used.get(i) == Some(s))
}

/// The supply maximum an op-amp is rated for: the header's `Vmax` / supply line when it states one, else the
/// datasheet rating of a single-supply part whose model file gives none (MCP6141: 1.4-5.5 V; LT1722/LT1723/LT1724:
/// the 5 V family, 5.5 V maximum). None when neither gives a rating.
fn opamp_supply_max(name: &str, header: &[String]) -> Option<f64> {
    for h in header {
        let l = h.to_ascii_lowercase();
        for key in ["vmax", "v max", "supply voltage", "total supply", "v+ to v-", "vcc to vee", "supply range", "operating supply"] {
            let Some(pos) = l.find(key) else { continue };
            // `5.5Vmax` writes the value before the key, the supply lines write it after
            let tok: String = if key.contains("vmax") || key.contains("v max") {
                let before: String = l[..pos].chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ' ').collect::<String>().chars().rev().collect();
                before.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect()
            } else {
                l[pos + key.len()..].chars().skip_while(|c| !c.is_ascii_digit() && *c != '.').take_while(|c| c.is_ascii_digit() || *c == '.').collect()
            };
            if let Ok(v) = tok.parse::<f64>() {
                if (1.5..=44.0).contains(&v) {
                    return Some(v);
                }
            }
        }
    }
    let p = name.to_ascii_uppercase();
    // datasheet ratings of single-supply parts whose model file states no range
    if p.starts_with("MCP614") || p.starts_with("LT1722") || p.starts_with("LT1723") || p.starts_with("LT1724") {
        return Some(5.5);
    }
    None
}

/// Bench supply order for an op-amp: when the header or datasheet rates the part below the split ±5 V bench (10 V
/// total), the single 5 V bench comes first, inside the part's range; otherwise the device-class order (+-5,
/// +-15, +-2.5, single 5, +-0.9, +-40 V).
pub fn opamp_supply_order(name: &str, header: &[String]) -> Vec<(f64, f64)> {
    const ORDER: [(f64, f64); 6] = [(5.0, -5.0), (15.0, -15.0), (2.5, -2.5), (5.0, 0.0), (0.9, -0.9), (40.0, -40.0)];
    if opamp_supply_max(name, header).is_some_and(|m| m < 10.0) {
        let mut v = vec![(5.0, 0.0)];
        v.extend(ORDER.iter().copied().filter(|p| *p != (5.0, 0.0)));
        v
    } else {
        ORDER.to_vec()
    }
}

pub fn role_candidates_from_text(name: &str, class: Class, pins: &[String], header: &[String], body: &[String]) -> Vec<Vec<&'static str>> {
    let mut c = header.to_vec();
    c.extend(body.iter().cloned());
    let ladder = explicit_roles(&c, pins, class)
        .or_else(|| node_list_roles(&c, pins, class))
        .or_else(|| node_row_roles(&c, pins, class))
        .or_else(|| two_row_roles(&c, pins, class))
        .or_else(|| bar_ladder_roles(header, pins.len(), class))
        .or_else(|| ladder_roles(header, pins.len()))
        .or_else(|| short_ladder_roles(header, pins.len(), class))
        .or_else(|| connection_row_roles(header, pins.len(), class));
    // the LTspice symbol says which number is which, unless the model's own header names the same pins otherwise
    let sym_pins = effective_pin_names(name, pins, class);
    let sym_pins = match (sym_pins, &ladder) {
        (Some(s), Some(h)) if matches!(class, Class::Opamp | Class::Comparator) && !symbol_fits_header(h, &s, class) => None,
        (s, _) => s,
    };
    let eff_pins: &[String] = sym_pins.as_deref().unwrap_or(pins);
    let mut cands = candidates(class, eff_pins, ladder);
    if class == Class::Opamp {
        cands = agree_with_names(cands, eff_pins, class);
    }
    // numbered pins whose header names every pin (`* PINOUT ORDER +IN -IN OUT ...`): a natural order from the names,
    // first, since the generic orders put the output last (PA05 has it third and its supplies on pins 10 / 11)
    if pins.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        if let Some(names) = pinout_names(&c, pins) {
            if let Some(l) = pinout_ladder(&names, class) {
                cands.insert(0, l);
            }
        }
    }
    cands = reorder_shutdown_orders(cands, name, class);
    // the pin orders the model's own header states (a `Pinout (Same as IC):` row, a Maxim `connections:` diagram)
    for r in header_pinout_orders(header, pins.len(), class).into_iter().rev() {
        if !cands.contains(&r) {
            cands.insert(0, r);
        }
    }
    cands
}

/// Pin names a model's header lists in pin order: the Linear Technology row (`* Pinout (Same as IC): INA REF INB
/// LATCH OUTB GND OUTA V+`) or a Maxim connection diagram (`* connections: AMPIN+(3)` ... one `NAME(node)` per
/// connection, in the order of the `.SUBCKT` pins).
fn header_connection_names(comments: &[String], npins: usize) -> Vec<String> {
    for c in comments {
        let t = c.trim_start_matches('*').trim();
        let l = t.to_ascii_lowercase();
        if let Some(pos) = l.find("pinout") {
            if let Some(ci) = t[pos..].find(':') {
                let rest = &t[pos + ci + 1..];
                let toks: Vec<String> = rest
                    .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';')
                    .map(|x| x.trim_matches(|c: char| matches!(c, '(' | ')' | '.' | '/' | '|')).to_string())
                    .filter(|x| !x.is_empty() && !x.eq_ignore_ascii_case("continued"))
                    .collect();
                if toks.len() == npins && toks.iter().any(|x| x.chars().any(|c| c.is_ascii_alphabetic())) && !toks.iter().all(|x| x.chars().all(|c| c.is_ascii_digit())) {
                    return toks;
                }
            }
        }
    }
    let mut toks: Vec<String> = vec![];
    for c in comments {
        for raw in c.split_whitespace() {
            let w = raw.trim_matches(|ch: char| matches!(ch, '*' | ',' | ';' | '|'));
            let Some(open) = w.find('(') else { continue };
            if !w.ends_with(')') || open == 0 {
                continue;
            }
            let name = &w[..open];
            let node = &w[open + 1..w.len() - 1];
            if !node.is_empty() && node.chars().all(|ch| ch.is_ascii_digit()) && name.chars().any(|ch| ch.is_ascii_alphabetic()) {
                toks.push(name.to_string());
            }
        }
    }
    if toks.len() == npins { toks } else { vec![] }
}

/// Candidate orders read from `header_connection_names`: one per output named in the header, with the inputs and
/// supplies the header names (an input paired with the output by its channel letter: `INB` / `OUTB`).
/// LT1015 (`* Pinout (Same as IC): INA REF INB LATCH OUTB GND OUTA V+`) gives `[x, inn, inp, x, out, vn, x, vp]`, MAX954
/// (`* connections: AMPIN+(3) ...`) gives `[inp, inn, x, x, vp, vn, out, x]`: both fit at the 5 V bench without the
/// probe search.
pub fn header_pinout_orders(comments: &[String], npins: usize, class: Class) -> Vec<Vec<&'static str>> {
    if !matches!(class, Class::Opamp | Class::Comparator) || npins < 3 {
        return vec![];
    }
    let names = header_connection_names(comments, npins);
    if names.is_empty() {
        return vec![];
    }
    let norm: Vec<String> = names.iter().map(|n| n.trim().to_ascii_lowercase().replace(['_', ' '], "")).collect();
    let role_of = |n: &str| -> &'static str {
        let base = n.trim_end_matches(|c: char| c.is_ascii_digit());
        if matches!(base, "v+" | "+v" | "vcc" | "vdd" | "vp" | "vs+" | "vpos" | "vcc+" | "vdd+" | "+vcc" | "+vdd") || n.starts_with("vcc") || n.starts_with("vdd") {
            return "vp";
        }
        if matches!(base, "v-" | "-v" | "vee" | "vss" | "vn" | "vs-" | "vneg" | "gnd" | "ground" | "com" | "+vee" | "+vss") || n.starts_with("vee") || n.starts_with("vss") || n.starts_with("gnd") {
            return "vn";
        }
        if n.contains("out") || n == "vo" {
            return "out";
        }
        if n.contains("in+") || n.contains("+in") || n.ends_with('+') || n == "inp" || n.starts_with("noninv") || n == "in" {
            return "inp";
        }
        if n.contains("in-") || n.contains("-in") || n.ends_with('-') || n == "inn" || n.contains("ref") || n.starts_with("inv") {
            return "inn";
        }
        // a channel input (`INA`, `INB`, `IN1`, `IN2`): the channel letter / number says which comparator channel it is
        let b: Vec<char> = n.chars().collect();
        if b.len() >= 3 && b[..b.len() - 1].iter().collect::<String>() == "in" {
            return "inp";
        }
        "x"
    };
    let channel = |n: &str| -> Option<char> {
        let b: Vec<char> = n.chars().collect();
        let last = *b.last()?;
        if !(last.is_ascii_alphabetic() || last.is_ascii_digit()) {
            return None;
        }
        let base: String = b[..b.len() - 1].iter().collect();
        matches!(base.as_str(), "in" | "inp" | "inn" | "out" | "vo").then_some(last)
    };
    let mut orders: Vec<Vec<&'static str>> = vec![];
    for o in 0..npins {
        if role_of(&norm[o]) != "out" {
            continue;
        }
        let ch = channel(&norm[o]);
        let pick = |want: &str, used: &[usize]| -> Option<usize> {
            let mut fallback: Option<usize> = None;
            for i in 0..npins {
                if used.contains(&i) || role_of(&norm[i]) != want {
                    continue;
                }
                if ch.is_some() && channel(&norm[i]) == ch {
                    return Some(i);
                }
                if fallback.is_none() {
                    fallback = Some(i);
                }
            }
            fallback
        };
        let mut used = vec![o];
        let inp = pick("inp", &used);
        if let Some(i) = inp {
            used.push(i);
        }
        let inn = pick("inn", &used);
        if let Some(i) = inn {
            used.push(i);
        }
        let vp = pick("vp", &used);
        if let Some(i) = vp {
            used.push(i);
        }
        let vn = pick("vn", &used);
        if let Some(i) = vn {
            used.push(i);
        }
        let (Some(inp), Some(inn)) = (inp, inn) else { continue };
        let mut roles = vec!["x"; npins];
        roles[o] = "out";
        roles[inp] = "inp";
        roles[inn] = "inn";
        if let Some(i) = vp {
            roles[i] = "vp";
        }
        if let Some(i) = vn {
            roles[i] = "vn";
        }
        if !orders.contains(&roles) {
            orders.push(roles);
        }
    }
    orders
}

/// Orders for a part whose LTspice symbol names an active-high shutdown pin ("SD": ADA4097/4098/4099): tied high is
/// the off state, a bench there can fail or hang ngspice on the model's limiter diodes (`Value -0.33 below limit 0
/// for parameter 'vrev'`), and a failure of that kind aborts the pin-order search. The pin open (1 MOhm to ground)
/// comes first, then the orders with it at V-: the tied-high orders are left out.
pub(crate) fn reorder_shutdown_orders(cands: Vec<Vec<&'static str>>, name: &str, class: Class) -> Vec<Vec<&'static str>> {
    if class != Class::Opamp || !cands.iter().any(|r| r.contains(&"en")) {
        return cands;
    }
    let active_high = symbol_pin_names(name).is_some_and(|ns| {
        ns.iter().any(|n| {
            let l = n.trim().to_ascii_lowercase();
            l == "sd" || l == "shut" || l.starts_with("shutdown") || l.starts_with("sd#") || l.starts_with("sd_")
        })
    });
    if !active_high {
        return cands;
    }
    let open: Vec<Vec<&'static str>> = cands.iter().filter(|r| r.contains(&"en")).map(|r| r.iter().map(|x| if *x == "en" { "x" } else { *x }).collect()).collect();
    let low: Vec<Vec<&'static str>> = cands.iter().filter(|r| r.contains(&"en")).map(|r| r.iter().map(|x| if *x == "en" { "vn" } else { *x }).collect()).collect();
    let rest: Vec<Vec<&'static str>> = cands.iter().filter(|r| !r.contains(&"en")).cloned().collect();
    let mut v = open;
    v.extend(low);
    v.extend(rest);
    v
}

/// The role each pin name says, for the first channel of a dual or quad part. A ground pin beside a negative supply of an
/// op-amp or comparator is the ground: THS6212 (`VCC VEE BIAS-1 BIAS-2 GND`) does not run with its GND pin at -5 V.
fn channel_roles(pins: &[String], class: Class) -> Vec<Option<&'static str>> {
    let mut r: Vec<Option<&'static str>> = pins.iter().map(|p| name_role(p, class).or_else(|| first_channel_role(p, class))).collect();
    if matches!(class, Class::Opamp | Class::Comparator) && (0..pins.len()).any(|k| r[k] == Some("vn") && !is_ground_name(&pins[k])) {
        for k in (0..pins.len()).filter(|k| is_ground_name(&pins[*k])) {
            if r[k] == Some("vn") {
                r[k] = Some("gnd");
            }
        }
    }
    r
}

pub fn candidates(class: Class, pins: &[String], ladder: Option<Vec<&'static str>>) -> Vec<Vec<&'static str>> {
    let n = pins.len();
    let mut v: Vec<Vec<&'static str>> = vec![];
    if let Some(l) = ladder {
        let mut r = l.clone();
        r.resize(n, "x");
        // a pin the header leaves out but whose name says shutdown / enable is tied high
        for i in 0..n {
            if r[i] == "x" && name_role(&pins[i], class) == Some("en") {
                r[i] = "en";
            }
        }
        v.push(r.clone());
        // a named comparator with a latch pin (LT1016 LATCH, LT1394 LE) or a hysteresis / reference pin
        if class == Class::Comparator {
            v.extend(tie_variants(&r));
        }
    }
    // a dual or quad part names its pins for the channels (`OUT1 -IN1 +IN1 VEE +IN2 -IN2 OUT2 VCC`, NJM4560): the first channel is the one the bench runs
    let named = channel_roles(pins, class);
    let core: &[&str] = match class {
        Class::Opamp | Class::Comparator => &["inp", "inn", "vp", "vn", "out"],
        Class::Regulator => &["in", "out", "gnd"],
        _ => &[],
    };
    if !core.is_empty() && core.iter().all(|r| named.contains(&Some(*r))) {
        let r: Vec<&'static str> = named.iter().map(|r| r.unwrap_or("x")).collect();
        v.push(r.clone());
        if matches!(class, Class::Opamp | Class::Comparator) {
            v.extend(tie_variants(&r));
        }
    }
    match class {
        Class::Opamp | Class::Comparator if n >= 5 => {
            let boyle = ["inp", "inn", "vp", "vn", "out"];
            // the pins after the first five: a named enable / shutdown pin is tied high, the rest float
            let rest = |mut r: Vec<&'static str>| -> Vec<&'static str> {
                r.resize(n, "x");
                for i in 5..n {
                    if named[i] == Some("en") {
                        r[i] = "en";
                    }
                }
                r
            };
            // Maxim MAX9xx comparator blocks without a pin ladder: +IN -IN V+ V- [LE] GND Q [Q-bar]
            if class == Class::Comparator && (n == 7 || n == 8) {
                let mut m: Vec<&'static str> = vec!["inp", "inn", "vp", "vn"];
                if n == 8 {
                    m.push("gnd");
                }
                m.extend(["gnd", "out"]);
                m.resize(n, "x");
                v.push(m);
            }
            // the pins of a single op-amp in its 8-pin package, numbered as on the package: 2 -in, 3 +in, 4 V-, 6 out, 7 V+ (ALD1701, whose
            // output diodes of emission coefficient 0.1 do not converge on any wrong order, so the pin-role search has nothing to go on)
            if class == Class::Opamp && pins.iter().map(String::as_str).eq(["2", "3", "4", "6", "7"]) {
                v.push(vec!["inn", "inp", "vn", "out", "vp"]);
            }
            let r = rest(boyle.to_vec());
            v.push(r.clone());
            let mut s = r.clone();
            s.swap(0, 1);
            v.push(s);
            // LT / ADI 6-8 pin variants keep the first five in Boyle order; some TI put out third
            v.push(rest(vec!["inp", "inn", "out", "vp", "vn"]));
            // the 8-pin packages, numbered as on the chip: the dual (ALD2701, MAX4453, MAX4482) and the single with null pins
            if class == Class::Opamp && n == 8 && pins.iter().enumerate().all(|(i, p)| p.parse::<usize>().ok() == Some(i + 1)) {
                v.push(vec!["out", "inn", "inp", "vn", "x", "x", "x", "vp"]);
                v.push(vec!["x", "inn", "inp", "vn", "x", "out", "vp", "x"]);
            }
            // the SOT-23 packages, numbered as on the chip (LTC6246, LTC6252: M1 drain on 1, source on 2, shut-down on 5); the polarity of the inputs varies
            if class == Class::Opamp && (n == 5 || n == 6) && pins.iter().enumerate().all(|(i, p)| p.parse::<usize>().ok() == Some(i + 1)) {
                for (a, b) in [("inp", "inn"), ("inn", "inp")] {
                    v.push(if n == 6 { vec!["out", "vn", a, b, "en", "vp"] } else { vec!["out", "vn", a, b, "vp"] });
                }
            }
            // a macro-model with a ground pin in front of the usual five (the Qucs-S `OpAmp_140`, `OpAmp_544` libraries: `gnd 1 2 3 4 5`)
            if class == Class::Opamp && n >= 6 && pins[0].eq_ignore_ascii_case("gnd") {
                let mut r = vec!["gnd", "inp", "inn", "vp", "vn", "out"];
                r.resize(n, "x");
                v.push(r);
            }
        }
        Class::Opamp if n == 3 => v.push(vec!["inp", "inn", "out"]),
        Class::Regulator if n >= 3 => {
            // 4-6 numbered pins (LT176x / LT196x `1 OUT 2 SENSE 3 GND 4 BYP 5 SHDN 8 IN`, NCP551 ...): every (in, out, ground) triple, most
            // plausible first (output on the first pin, input on the last); the other pins tied to the input (shut-down / enable
            // high, sense to out on the pin after the output) or open. A shut-down pin left open keeps the part off.
            if (4..=6).contains(&n) && !named.iter().any(|r| r.is_some()) {
                let mut tri: Vec<(usize, usize, usize)> = vec![];
                for o in 0..n {
                    for i in 0..n {
                        for g in 0..n {
                            if o != i && i != g && o != g {
                                tri.push((i, o, g));
                            }
                        }
                    }
                }
                tri.sort_by_key(|&(i, o, g)| (usize::from(o != 0) + usize::from(i != n - 1), g));
                for (i, o, g) in tri.into_iter().take(3) {
                    let rest: Vec<usize> = (0..n).filter(|k| ![i, o, g].contains(k)).collect();
                    // each remaining pin open, tied to the input (shut-down / enable) or to the output (sense); at most two tied
                    let mut combos: Vec<Vec<u8>> = vec![];
                    let total = 3usize.pow(rest.len() as u32);
                    for c in 0..total {
                        let digits: Vec<u8> = (0..rest.len()).map(|d| ((c / 3usize.pow(d as u32)) % 3) as u8).collect();
                        if digits.iter().filter(|x| **x != 0).count() <= 2 {
                            combos.push(digits);
                        }
                    }
                    combos.sort_by_key(|d| d.iter().filter(|x| **x != 0).count());
                    for d in combos {
                        let mut r: Vec<&'static str> = vec!["x"; n];
                        for (k, pin) in rest.iter().enumerate() {
                            r[*pin] = match d[k] {
                                1 => "en",
                                2 => "out",
                                _ => "x",
                            };
                        }
                        r[i] = "in";
                        r[o] = "out";
                        r[g] = "gnd";
                        v.push(r);
                    }
                }
            }
            // pins named in / out / adj without a ground (AMS1117-ADJ: `ADJ OUT IN`, LM317: the adjust pin is the reference)
            if named.contains(&Some("in")) && named.contains(&Some("out")) && named.contains(&Some("adj")) && !named.contains(&Some("gnd")) {
                v.push(named.iter().map(|r| r.unwrap_or("x")).collect());
            }
            // three-terminal regulators in every order of (in, out, ground) and (in, out, adjust): 78xx `IN GND OUT`,
            // LM317 / LT1083 / LT1117 / AMS1117 `ADJ OUT IN`, LM340 `IN OUT GND`, ...
            for base in [
                ["in", "gnd", "out"],
                ["in", "out", "gnd"],
                ["in", "adj", "out"],
                ["gnd", "in", "out"],
                ["out", "gnd", "in"],
                ["in", "out", "adj"],
                ["gnd", "out", "in"],
                ["adj", "out", "in"],
                ["out", "in", "gnd"],
                ["adj", "in", "out"],
                ["out", "in", "adj"],
                ["out", "adj", "in"],
            ] {
                let mut r: Vec<&'static str> = base.to_vec();
                r.resize(n, "x");
                v.push(r);
            }
        }
        Class::Reference => {
            let named_k = named.contains(&Some("k"));
            if named_k {
                v.push(named.iter().map(|r| r.unwrap_or("x")).collect());
            }
            // series references named by their 8-pin package pins (ADI REF19x / AD780 / AD587 / ADR,
            // TI REF50xx): 2 = VIN, 4 = GND, 6 = VOUT; pin 3 is SLEEP (active low) on REF19x, TEMP elsewhere
            if ["2", "4", "6"].iter().all(|q| pins.iter().any(|p| p == q)) {
                let by_num = |three: &'static str| -> Vec<&'static str> {
                    pins.iter()
                        .map(|p| match p.as_str() {
                            "2" => "in",
                            "4" => "gnd",
                            "6" => "out",
                            "3" => three,
                            _ => "x",
                        })
                        .collect()
                };
                v.push(by_num("x"));
                if pins.iter().any(|p| p == "3") {
                    v.push(by_num("in"));
                }
            }
            if named.contains(&Some("in")) && named.contains(&Some("out")) && named.contains(&Some("gnd")) {
                v.push(named.iter().map(|r| r.unwrap_or("x")).collect());
            }
            if n == 3 && ["1", "4", "8"].iter().all(|q| pins.iter().any(|p| p == q)) {
                // TO-99 series references (AD581: 1 = VOUT, 4 = GND, 8 = VIN)
                v.push(pins.iter().map(|p| match p.as_str() { "1" => "out", "4" => "gnd", _ => "in" }).collect());
            }
            if n == 3 {
                // three terminals in any order: adjustable shunt (ref, anode, cathode) or series (in, out, gnd)
                for base in [["ref", "a", "k"], ["k", "a", "ref"], ["in", "out", "gnd"], ["in", "gnd", "out"], ["ref", "k", "a"], ["a", "ref", "k"], ["a", "k", "ref"], ["k", "ref", "a"], ["out", "in", "gnd"], ["out", "gnd", "in"], ["gnd", "in", "out"], ["gnd", "out", "in"]] {
                    v.push(base.to_vec());
                }
            } else if n == 2 {
                v.push(vec!["k", "a"]);
                v.push(vec!["a", "k"]);
            } else if n >= 4 {
                let mut r: Vec<&'static str> = vec!["in", "out", "gnd"];
                r.resize(n, "x");
                v.push(r);
                // up to six pins in no order the names give (LTC6655 as 5 numbered pins): every (in, out, gnd) triple;
                // the other pins float
                if n <= 6 {
                    for i in 0..n {
                        for o in 0..n {
                            for g in 0..n {
                                if i != o && o != g && i != g {
                                    let mut r: Vec<&'static str> = vec!["x"; n];
                                    r[i] = "in";
                                    r[o] = "out";
                                    r[g] = "gnd";
                                    v.push(r);
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    if class == Class::Comparator {
        let extra = comparator_extra_candidates(pins, &v);
        v.extend(extra);
    }
    // a shutdown pin that is active high and whose threshold sits above the negative supply: tied to V+ the op-amp is off, and so at 0 V on +-5 V
    // (ADA4097-1 `SD`, `A5 6 N054 ... SCHMITT Vt=1`; the symbol's name reaches this point as the role `en`): the same orders with it at V-
    if class == Class::Opamp {
        let low: Vec<Vec<&'static str>> = v.iter().filter(|r| r.contains(&"en")).map(|r| r.iter().map(|x| if *x == "en" { "vn" } else { *x }).collect()).collect();
        v.extend(low);
    }
    // each order once (the first occurrence keeps its rank)
    let mut seen: Vec<Vec<&'static str>> = vec![];
    v.retain(|r| {
        if seen.contains(r) {
            false
        } else {
            seen.push(r.clone());
            true
        }
    });
    v
}

// ---------------------------------------------------------------- benches

fn vsrc(name: &str, p: &str, n: &str, src: Src) -> El {
    El::V { name: name.into(), p: p.into(), n: n.into(), src }
}
fn res(name: &str, a: &str, b: &str, r: f64) -> El {
    El::R { name: name.into(), a: a.into(), b: b.into(), r }
}

/// Nodes for every subckt pin given the roles, plus 1 MΩ terminations for unknown pins.
fn pin_nodes(roles: &[&str], map: &dyn Fn(&str) -> Option<String>) -> (Vec<String>, Vec<El>) {
    let mut nodes = vec![];
    let mut extra = vec![];
    for (i, r) in roles.iter().enumerate() {
        match map(r) {
            Some(n) => nodes.push(n),
            None => {
                let n = format!("bsx{i}");
                extra.push(res(&format!("RX{i}"), &n, "0", 1e6));
                nodes.push(n);
            }
        }
    }
    (nodes, extra)
}

/// Op-amp bench set at supply ±vs with the given role assignment.
pub fn opamp_benches(roles: &[&str], vs: f64, t_step: f64) -> Vec<Bench> {
    opamp_benches_at(roles, vs, -vs, t_step)
}

// Op-amp bench set between the rails `vp` / `vn` (single supply: `vn` = 0), the input centred at
// mid-supply.
thread_local! {
    /// The load of the op-amp benches (Ω). 10 kΩ, unless nothing followed on it: a micropower CMOS part (NJU7007, Iq about 15 µA; data sheet from memory)
    /// cannot drive 10 kΩ at all, and its data sheet states the output on 1 MΩ.
    static BENCH_RL: std::cell::Cell<f64> = const { std::cell::Cell::new(10e3) };
}

pub fn opamp_benches_at(roles: &[&str], vp: f64, vn: f64, t_step: f64) -> Vec<Bench> {
    opamp_benches_ext(roles, vp, vn, t_step, 0.5)
}

/// As `opamp_benches_at`, the swing sweep running from `vn - over` to `vp + over` (0.5 V past the rails by
/// default; negative: stays inside them, for models whose input structure does not converge past a rail).
pub fn opamp_benches_ext(roles: &[&str], vp: f64, vn: f64, t_step: f64, over: f64) -> Vec<Bench> {
    opamp_benches_rf(roles, vp, vn, t_step, over, 0.0)
}

/// As `opamp_benches_ext` with `rf` Ω between the output and the inverting input in the follower benches (a current-feedback amplifier
/// needs its feedback resistor: AD844, CLC5xx, EL2xxx, MAX400x); 0: the inverting input is the output node.
pub fn opamp_benches_rf(roles: &[&str], vp: f64, vn: f64, t_step: f64, over: f64, rf: f64) -> Vec<Bench> {
    opamp_benches_cm(roles, vp, vn, t_step, over, rf, (vp + vn) / 2.0, 100)
}

/// As `opamp_benches_rf` with the input biased at `cm` instead of mid-supply (an amplifier whose input range does not reach mid-supply: a PMOS
/// or NMOS input pair on a 5 V supply) and `pts` points in the swing sweep (a slow model gets a coarser sweep instead of a time-out).
#[allow(clippy::too_many_arguments)]
pub fn opamp_benches_cm(roles: &[&str], vp: f64, vn: f64, t_step: f64, over: f64, rf: f64, cm: f64, pts: usize) -> Vec<Bench> {
    let mid = cm;
    let vs = (vp - vn) / 2.0;
    let buf = |r: &str| -> Option<String> {
        Some(match r {
            "inp" => "bsinp".into(),
            "inn" if rf > 0.0 => "bsfb".into(),
            "inn" | "out" => "bsout".into(),
            "vp" | "en" => "bsvp".into(),
            "vn" => "bsvn".into(),
            "gnd" => "0".into(),
            _ => return None,
        })
    };
    let ol = |r: &str| -> Option<String> {
        Some(match r {
            "inp" => "bsinp".into(),
            "inn" => "bsinn".into(),
            "out" => "bsout".into(),
            "vp" | "en" => "bsvp".into(),
            "vn" => "bsvn".into(),
            "gnd" => "0".into(),
            _ => return None,
        })
    };
    let (bn, bx) = pin_nodes(roles, &buf);
    let (on, ox) = pin_nodes(roles, &ol);
    let sup = || vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), vsrc("VN", "bsvn", "0", Src::Dc(vn))];
    let rl = BENCH_RL.get();
    let mut swing = sup();
    swing.push(vsrc("VIN", "bsinp", "0", Src::Dc(mid)));
    swing.push(res("RL", "bsout", "0", rl));
    if rf > 0.0 {
        swing.push(res("RFB", "bsout", "bsfb", rf));
    }
    swing.push(El::Dut { nodes: bn.clone() });
    swing.extend(bx.clone());
    let mut olb = sup();
    olb.push(vsrc("VIN", "bsinp", "0", Src::Ac(mid)));
    olb.push(El::L { name: "LFB".into(), a: "bsout".into(), b: "bsinn".into(), l: 1e9 });
    olb.push(El::C { name: "CFB".into(), a: "bsinn".into(), b: "0".into(), c: 1e3 });
    olb.push(res("RL", "bsout", "0", rl));
    olb.push(El::Dut { nodes: on.clone() });
    olb.extend(ox.clone());
    let mut zo = sup();
    zo.push(vsrc("VIN", "bsinp", "0", Src::Dc(mid)));
    zo.push(El::L { name: "LFB".into(), a: "bsout".into(), b: "bsinn".into(), l: 1e9 });
    zo.push(El::C { name: "CFB".into(), a: "bsinn".into(), b: "0".into(), c: 1e3 });
    zo.push(El::I { name: "IZ".into(), p: "0".into(), n: "bsout".into(), dc: 0.0, ac: true });
    zo.push(El::Dut { nodes: on.clone() });
    zo.extend(ox.clone());
    let mut st = sup();
    let amp = vs.min(2.0) / 2.0;
    st.push(vsrc("VIN", "bsinp", "0", Src::Pulse { v1: mid - amp, v2: mid + amp, td: t_step * 0.1, tr: 1e-9, pw: 3.0 * t_step, per: 6.0 * t_step }));
    st.push(res("RL", "bsout", "0", rl));
    if rf > 0.0 {
        st.push(res("RFB", "bsout", "bsfb", rf));
    }
    st.push(El::Dut { nodes: bn.clone() });
    st.extend(bx.clone());
    // Extra benches (indices 4..6), all read at 1 kHz where they are AC:
    // - cmrr: a four-resistor difference amplifier (10 kOhm each) with both inputs on one common-mode source and the
    //   output divider returned to the input bias: Vout = vcm + (V+ - V-) for an ideal part, so the common-mode error
    //   appears directly at the output as 10^(-CMRR/20) * vcm (the closed-loop gain error of the follower does not
    //   enter). The input pair sits at cm / 2 with the common-mode source at cm, inside the input range.
    // - psrr: the follower with the input at its bias (AC ground) and the positive supply driven by 1 V AC: the output
    //   moves by the input-referred supply error 10^(-PSRR/20) * 1 V.
    // - isc: the follower driving 2 Ohm to the supply midpoint, input swept around its bias: the output current limit
    //   in both directions (source and sink).
    // 100 kOhm each (not 10 k): with the output resistance in the loop the common-mode source leaks to the output
    // through the R3 / R4 divider, by rout / (2 R4) before the loop gain divides it; at 10 kOhm that put a ~106..112 dB
    // floor on the reading at 1 kHz (a 120 dB part read as 108 dB), at 100 kOhm it is ~20 dB lower
    let mut cmrr = sup();
    cmrr.push(vsrc("VCM", "bsvcm", "0", Src::Ac(cm)));
    cmrr.push(vsrc("VREF", "bsvmid", "0", Src::Dc(cm)));
    cmrr.push(res("R1", "bsvcm", "bsinp", 100e3));
    cmrr.push(res("R2", "bsinp", "bsvmid", 100e3));
    cmrr.push(res("R3", "bsvcm", "bsinn", 100e3));
    cmrr.push(res("R4", "bsout", "bsinn", 100e3));
    cmrr.push(El::Dut { nodes: on.clone() });
    cmrr.extend(ox.clone());
    let mut psrr = vec![vsrc("VP", "bsvp", "0", Src::Ac(vp)), vsrc("VN", "bsvn", "0", Src::Dc(vn))];
    psrr.push(vsrc("VIN", "bsinp", "0", Src::Dc(cm)));
    psrr.push(res("RL", "bsout", "0", rl));
    if rf > 0.0 {
        psrr.push(res("RFB", "bsout", "bsfb", rf));
    }
    psrr.push(El::Dut { nodes: bn.clone() });
    psrr.extend(bx.clone());
    let lim = |x: f64| x.clamp(vn + 0.2, vp - 0.2);
    let (i_lo, i_hi) = (lim(cm - 1.0), lim(cm + 1.0));
    let mut isc = sup();
    isc.push(vsrc("VIN", "bsinp", "0", Src::Dc(cm)));
    isc.push(res("RL", "bsout", "bsmid", 2.0));
    isc.push(vsrc("VMID", "bsmid", "0", Src::Dc((vp + vn) / 2.0)));
    if rf > 0.0 {
        isc.push(res("RFB", "bsout", "bsfb", rf));
    }
    isc.push(El::Dut { nodes: bn });
    isc.extend(bx);
    // The deck prints a step with 12 significant digits: when that step is a hair too long for `pts` steps,
    // ngspice's (stop - start) / step gives `pts - 1` and the sweep ends one step short of the stop. A sweep that
    // goes past the rails has to reach them: with `pts` = 12 (a loaded machine) the OPGND op-amp's swing sweep
    // ended at 4.583 V, below its 4.95 V output clamp, so its output swing read 4.583 V instead of the 4.925 V rail.
    // A step of span / (pts + 0.01) keeps the point count and ends within 1 % of a step of the stop. Sweeps inside
    // the rails (over < 0) are left alone: ending a step short there changes nothing they judge.
    let span = 2.0 * vs + 2.0 * over;
    let n = pts.max(4) as f64;
    let mut step = span / n;
    if over > 0.0 {
        let printed: f64 = crate::text::fmt_num(step).parse().unwrap_or(step);
        if (span / printed).floor() < n {
            step = span / (n + 0.01);
        }
    }
    vec![
        Bench { name: "swing".into(), els: swing, ana: Ana::Dc { src: "VIN".into(), start: vn - over, stop: vp + over, step }, reltol: 1e-4 },
        Bench { name: "openloop".into(), els: olb, ana: Ana::Ac { f1: 0.1, f2: 1e9, ppd: 20 }, reltol: 1e-4 },
        Bench { name: "zout".into(), els: zo, ana: Ana::Ac { f1: 10.0, f2: 1e3, ppd: 5 }, reltol: 1e-4 },
        Bench { name: "step".into(), els: st, ana: Ana::Tran { step: t_step / 1000.0, stop: t_step * 1.2 }, reltol: 1e-4 },
        Bench { name: "cmrr".into(), els: cmrr, ana: Ana::Ac { f1: 1000.0, f2: 10000.0, ppd: 1 }, reltol: 1e-4 },
        Bench { name: "psrr".into(), els: psrr, ana: Ana::Ac { f1: 1000.0, f2: 10000.0, ppd: 1 }, reltol: 1e-4 },
        Bench { name: "isc".into(), els: isc, ana: Ana::Dc { src: "VIN".into(), start: i_lo, stop: i_hi, step: (i_hi - i_lo) / 24.0 }, reltol: 1e-4 },
    ]
}

/// Does the swing plot behave like a unity-gain buffer? (|vout - vin| < 0.2 V at mid-supply and
/// ±0.5 V around it, ±0.25 V for supplies below 3 V, and a follower gain of 0.9-1.1 between them)
pub fn buffer_ok_at(p: &Plot, mid: f64, vs: f64) -> bool {
    let Some(vo) = p.get("v(bsout)") else { return false };
    let d = if vs < 1.5 { 0.25 } else { 0.5 };
    let pts: Vec<Option<f64>> = [-d, 0.0, d].iter().map(|&x| y_at(&p.x, vo, mid + x)).collect();
    if !pts.iter().zip([-d, 0.0, d]).all(|(y, x)| y.map(|y| (y - mid - x).abs() < 0.2).unwrap_or(false)) {
        return false;
    }
    let g = (pts[2].unwrap() - pts[0].unwrap()) / (2.0 * d);
    (0.9..=1.1).contains(&g)
}

/// A failure reason without ngspice's harmless notes (`Note: gnd in a subcircuit ...`, `Doing analysis at TEMP`, `Reducing trtol`, ...), for the debug log.
fn real_error(reason: &str) -> String {
    reason
        .split(" | ")
        .filter(|s| {
            let t = s.trim_start();
            !(t.starts_with("Note: gnd in a subcircuit") || t.starts_with("Note: Compatibility") || t.starts_with("Doing analysis at TEMP") || t.starts_with("Using SPARSE") || t.contains("Reducing trtol") || t.starts_with("Circuit:") || t.starts_with("Warning: Dynamic gmin") || t.starts_with("Warning: True gmin"))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Where on a coarse swing sweep (`vin` against `v(bsout)`) does the follower follow? The middle of the widest stretch of at least `2 d`
/// where |vout - vin| < 0.2 V, none when there is no such stretch.
pub fn follower_window(p: &Plot, d: f64) -> Option<f64> {
    let vo = p.get("v(bsout)")?;
    let n = p.x.len().min(vo.len());
    let mut best: Option<(f64, f64)> = None;
    let mut start: Option<usize> = None;
    for k in 0..=n {
        let ok = k < n && (vo[k] - p.x[k]).abs() < 0.2;
        match (ok, start) {
            (true, None) => start = Some(k),
            (false, Some(a)) => {
                let (x0, x1) = (p.x[a], p.x[k - 1]);
                if x1 - x0 >= 2.0 * d && best.map(|b| x1 - x0 > b.1 - b.0).unwrap_or(true) {
                    best = Some((x0, x1));
                }
                start = None;
            }
            _ => {}
        }
    }
    best.map(|(a, b)| (a + b) / 2.0)
}

/// The three follower points `buffer_ok_at` judges, for the debug log (`vin -> vout`).
fn buffer_points(p: &Plot, mid: f64, vs: f64) -> String {
    let Some(vo) = p.get("v(bsout)") else { return "no v(bsout)".into() };
    let d = if vs < 1.5 { 0.25 } else { 0.5 };
    [-d, 0.0, d].iter().map(|&x| match y_at(&p.x, vo, mid + x) { Some(y) => format!("{:.3}->{:.3}", mid + x, y), None => "?".into() }).collect::<Vec<_>>().join(" ")
}

fn mag_db(c: (f64, f64)) -> f64 {
    20.0 * c.0.hypot(c.1).max(1e-300).log10()
}

/// Op-amp measurements: vos, iq, swing (vout_max/min), a0_db, gbw, pm, zout, slew.
pub fn opamp_measures(plots: &[Plot], vs: f64) -> BTreeMap<String, f64> {
    opamp_measures_at(plots, vs, -vs)
}

/// Op-amp measurements between the rails `vp` / `vn` (vout_max/min relative to mid-supply).
pub fn opamp_measures_at(plots: &[Plot], vp: f64, vn: f64) -> BTreeMap<String, f64> {
    opamp_measures_cm(plots, vp, vn, (vp + vn) / 2.0)
}

/// As `opamp_measures_at` with the input biased at `cm` (offset and supply current are read there; the swing stays relative to mid-supply).
pub fn opamp_measures_cm(plots: &[Plot], vp: f64, vn: f64, cm: f64) -> BTreeMap<String, f64> {
    let mid = (vp + vn) / 2.0;
    let vs = (vp - vn) / 2.0;
    let mut m = BTreeMap::new();
    if let Some(p) = plots.first() {
        if let Some(vo) = p.get("v(bsout)") {
            put(&mut m, "vos", y_at(&p.x, vo, cm).map(|v| v - cm));
            let mx = vo.iter().cloned().fold(f64::MIN, f64::max) - mid;
            let mn = vo.iter().cloned().fold(f64::MAX, f64::min) - mid;
            put(&mut m, "vout_max", Some(mx));
            put(&mut m, "vout_min", Some(mn));
            put(&mut m, "headroom", Some(((vs - mx) + (mn + vs)) / 2.0));
            if let Some(ip) = p.get("i(vp)") {
                // supply current at the input bias minus the load current (vout / RL; the bench load is BENCH_RL)
                let i0 = y_at(&p.x, ip, cm).map(|i| -i);
                let il = y_at(&p.x, vo, cm).map(|v| v / BENCH_RL.get()).unwrap_or(0.0);
                put(&mut m, "iq", i0.map(|i| (i - il.max(0.0)).abs()));
            }
            // input bias current: what the input source supplies to the non-inverting pin at the input bias
            if let Some(iv) = p.get("i(vin)") {
                put(&mut m, "ib", y_at(&p.x, iv, cm).map(|i| i.abs()));
            }
        }
    }
    if let Some(p) = plots.get(1) {
        if let Some(c) = p.cget("v(bsout)") {
            let db: Vec<f64> = c.iter().map(|x| mag_db(*x)).collect();
            put(&mut m, "a0_db", db.first().copied());
            let lf: Vec<f64> = p.x.iter().map(|f| f.log10()).collect();
            if let Some(lg) = x_at(&lf, &db, 0.0) {
                let gbw = 10f64.powf(lg);
                put(&mut m, "gbw", Some(gbw));
                let ph: Vec<f64> = unwrap_phase(c);
                put(&mut m, "pm", y_at(&lf, &ph, lg).map(|d| 180.0 + d));
                // V4: the gain-bandwidth product of the -20 dB/decade slope a decade below the crossing (|A| f there): with a
                // second pole near the crossing it is larger than the crossing (National's LM358 macromodel: 757 kHz
                // against a 638 kHz crossing, phase margin 44 degrees), and it sets the bandwidth of a closed loop with gain
                put(&mut m, "gbw_lf", y_at(&lf, &db, lg - 1.0).map(|d| 10f64.powf(d / 20.0) * 10f64.powf(lg - 1.0)));
            }
        }
    }
    if let Some(p) = plots.get(2) {
        if let Some(c) = p.cget("v(bsout)") {
            let lf: Vec<f64> = p.x.iter().map(|f| f.log10()).collect();
            let z: Vec<f64> = c.iter().map(|x| x.0.hypot(x.1)).collect();
            put(&mut m, "zout", y_at(&lf, &z, 2.0));
        }
    }
    if let Some(p) = plots.get(3) {
        if let Some(vo) = p.get("v(bsout)") {
            // rising edge after the input step: 20 % -> 80 % of the actual output change
            let tend = p.x.last().copied().unwrap_or(0.0);
            let td = tend / 12.0; // pulse delay = 0.1 t_step, stop = 1.2 t_step
            let k0 = p.x.iter().position(|t| *t >= td * 0.999).unwrap_or(0);
            let kb = k0.saturating_sub(1).min(vo.len() - 1);
            let (v0, v1) = (vo[kb], *vo.last().unwrap());
            if (v1 - v0).abs() > 0.5 && k0 < vo.len() {
                put(&mut m, "slew", step_slew(&p.x[kb..], &vo[kb..], td, v0, v1));
            }
        }
    }
    m
}

/// Pin roles of a fully differential amplifier, for the live-view family: from its pin names or its symbol's, else the
/// orders known for the models that number their pins. Empty for any other part.
pub fn fda_pin_roles(name: &str, pins: &[String]) -> Vec<Vec<&'static str>> {
    let symbol = || symbol_pin_names(name).filter(|n| n.len() == pins.len()).and_then(|n| gain::fda_roles(&n));
    match gain::fda_roles(pins).or_else(symbol) {
        Some(r) => vec![r],
        None => gain::fda_numbered(name, pins.len()),
    }
}

/// [`fda_pin_roles`], else the ladder in the model's header.
pub fn fda_pin_roles_at(name: &str, pins: &[String], path: &std::path::Path, line: usize) -> Vec<Vec<&'static str>> {
    let v = fda_pin_roles(name, pins);
    if v.is_empty() { gain::fda_ladder(&header_comments_at(path, line), pins.len()).into_iter().collect() } else { v }
}

/// Pin roles of a closed-loop buffer (one input, no inverting input) read from the header rows, for the live-view
/// family: `gain::buffer_roles` (a ladder of input / supply / output rows, EL2005, MAX497) then `gain::buffer_row_roles`
/// (a `PINOUT ORDER` row, LT1010, Apex boosters).
pub fn buffer_roles_from_text(header: &[String], npins: usize) -> Vec<Vec<&'static str>> {
    let mut v: Vec<Vec<&'static str>> = vec![];
    if let Some(r) = gain::buffer_roles(header, npins) {
        v.push(r);
    }
    if let Some(r) = gain::buffer_row_roles(header, npins) {
        if !v.contains(&r) {
            v.push(r);
        }
    }
    v
}

/// The 1 kHz point of an AC plot (the CMRR / PSRR benches sweep 1 kHz to 10 kHz, 1 point per decade), as a complex
/// value: `(real, imag)`.
fn ac_at_1k(p: &Plot) -> Option<(f64, f64)> {
    let c = p.cget("v(bsout)")?;
    let k = p.x.iter().position(|f| (*f - 1000.0).abs() <= 1.0).unwrap_or(0);
    c.get(k).copied()
}

/// Op-amp measurements including the extra benches from at indices 4..6 of `opamp_benches_cm` (`cmrr` at 1 kHz,
/// `psrr` at 1 kHz, `isc` output current limit); a missing or empty plot leaves its measurements out.
///
/// - `cmrr_db`: 20 log10(|vcm / vout|) of the four-resistor difference-amplifier bench (both inputs at `cm`, the output
///   divider returned to `cm`): the common-mode error reaches the output as 10^(-CMRR/20) * vcm, the ideal part's
///   follower gain does not enter.
/// - `psrr_db`: 20 log10(|1 V / vout|) of the follower with the input at its bias (AC ground) and V+ driven by 1 V AC.
/// - `isc_src` / `isc_sink`: the largest output current the follower sources into and sinks from 2 Ohm to the
///   supply midpoint, `(vout - mid) / 2`; `isc` is the larger of the two.
pub fn opamp_measures_full(plots: &[Plot], vp: f64, vn: f64, cm: f64) -> BTreeMap<String, f64> {
    let mut m = opamp_measures_cm(plots, vp, vn, cm);
    // a common-mode / supply error below 1e-6 of the drive (120 dB) is below what the benches resolve: the loop gain
    // at 1 kHz and the output-resistance feedthrough of the CMRR bench sit around -120..-130 dB, and an ideal part
    // reads the solvers' 10^-7..10^-14 noise floor, differently in ngspice and the engine. Not measured, not judged:
    // an op-amp with more than 120 dB of rejection has an input error of under 1 uV per volt, below its own offset.
    const AC_FLOOR: f64 = 1e-6;
    if let Some((re, im)) = plots.get(4).and_then(ac_at_1k) {
        let mag = re.hypot(im);
        if mag.is_finite() && mag >= AC_FLOOR {
            put(&mut m, "cmrr_db", Some(-20.0 * mag.log10()));
        }
    }
    if let Some((re, im)) = plots.get(5).and_then(ac_at_1k) {
        let mag = re.hypot(im);
        if mag.is_finite() && mag >= AC_FLOOR {
            put(&mut m, "psrr_db", Some(-20.0 * mag.log10()));
        }
    }
    if let Some(p) = plots.get(6) {
        if let Some(vo) = p.get("v(bsout)") {
            let mid = (vp + vn) / 2.0;
            let (mut src, mut sink) = (0.0f64, 0.0f64);
            for &v in vo {
                let i = (v - mid) / 2.0;
                if i > src {
                    src = i;
                }
                if -i > sink {
                    sink = -i;
                }
            }
            put(&mut m, "isc_src", Some(src));
            put(&mut m, "isc_sink", Some(sink));
            put(&mut m, "isc", Some(src.max(sink)));
        }
    }
    m
}

/// Time after the slew bench's input edge (1 ns rise) by which what the edge itself does to the output has happened.
const SLEW_EDGE_WINDOW: f64 = 5e-9;

/// Slew rate of a follower's step response `xs`, `ys` from `v0` to `v1`; the input edge is at `td`.
///
/// Two things a macromodel does at the 1 ns input edge are not slewing, and read about 2e9 V/s whatever the part when
/// taken as the 20 % -> 80 % edge (663 op-amps did, and their live-view fits then had no slew limit):
/// - a spike through the input capacitance (AD743: the output touches +0.9 V within the edge, is back at -0.9 V 50 ns
///   later and then slews to +1 V), so the ramp starts at the last time the output is below 20 %, not the first time above;
/// - a jump through conducting input clamps (OP77: D1 / D2 across the inputs and no series resistors): the output stays
///   at the step minus a diode drop, so the slew is the ramp left after the jump.
fn step_slew(xs: &[f64], ys: &[f64], td: f64, v0: f64, v1: f64) -> Option<f64> {
    // (rate, time of the 20 % level) of the ramp from `from` to `to`
    let ramp = |xs: &[f64], ys: &[f64], from: f64, to: f64| -> Option<(f64, f64)> {
        let dir = (to - from).signum();
        let level = from + 0.2 * (to - from);
        let i = (0..ys.len()).rev().find(|&i| (ys[i] - level) * dir <= 0.0)?;
        let (a, b) = (x_at(&xs[i..], &ys[i..], level)?, x_at(&xs[i..], &ys[i..], from + 0.8 * (to - from))?);
        (b > a).then(|| (0.6 * (to - from).abs() / (b - a), a))
    };
    let (rate, t20) = ramp(xs, ys, v0, v1)?;
    let t_end = td + SLEW_EDGE_WINDOW;
    if t20 < t_end {
        if let (Some(vj), Some(k)) = (y_at(xs, ys, t_end), xs.iter().position(|t| *t >= t_end)) {
            let jump = (vj - v0) / (v1 - v0);
            if jump < 0.9 && (v1 - vj).abs() > 0.1 {
                if let Some((rest, _)) = ramp(&xs[k..], &ys[k..], vj, v1) {
                    return Some(rest);
                }
            }
        }
    }
    Some(rate)
}

fn unwrap_phase(c: &[(f64, f64)]) -> Vec<f64> {
    let mut out = Vec::with_capacity(c.len());
    let mut prev = 0.0;
    let mut off = 0.0;
    for (i, x) in c.iter().enumerate() {
        let mut d = x.1.atan2(x.0).to_degrees();
        if i > 0 {
            while d + off - prev > 180.0 {
                off -= 360.0;
            }
            while d + off - prev < -180.0 {
                off += 360.0;
            }
        }
        d += off;
        prev = d;
        out.push(d);
    }
    out
}

/// Comparator benches (single supply 5 V, inverting input at 2.5 V, 10 kΩ pull-up): the threshold sweep and the step.
/// The output-drive bench of [`comparator_benches_at`] is left out here (the PSpice-validated fits run two benches per
/// pin order and judge the output levels on the pull-up bench).
pub fn comparator_benches(roles: &[&str]) -> Vec<Bench> {
    comparator_benches_at(roles, 5.0, 0.0).into_iter().take(2).collect()
}

/// Inverting-input reference of the comparator bench: mid-supply, 0 V for split supplies.
pub fn comparator_vref(vp: f64, vn: f64) -> f64 {
    if vn < 0.0 {
        0.0
    } else {
        vp / 2.0
    }
}

/// Kinds of comparator bench a role list asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompKind {
    /// two inputs, the inverting one at the reference, one output
    Normal,
    /// one signal input (`sig`) swept over the whole supply range: the reference is inside the part (MAX9060 1.236 V, MAX9645 0.2 V)
    Single,
    /// the output is the pair `out` / `outn` (LVPECL, LVDS): judged on the difference
    Diff,
}

/// Bench kind of a role list: a `sig` role makes it a single-input part, an `outn` role a differential output.
pub fn comparator_kind(roles: &[&str]) -> CompKind {
    if roles.contains(&"sig") {
        CompKind::Single
    } else if roles.contains(&"outn") {
        CompKind::Diff
    } else {
        CompKind::Normal
    }
}

/// Sweep range of the signal input of a single-input comparator: the whole supply range (the internal reference can be anywhere in it).
pub fn comparator_sweep_range(vp: f64, vn: f64) -> (f64, f64) {
    (vn.min(0.0), vp)
}

/// Comparator benches between `vp` and `vn` (V- / GND pins on `vn`; a separate GND pin on 0 V),
/// inverting input at `comparator_vref`, 10 kΩ pull-up to `vp` (open-drain / open-collector outputs).
/// Role `sig` (no second input): the signal pin sweeps the whole supply range; role `outn`: the complementary output, on its own pull-up.
pub fn comparator_benches_at(roles: &[&str], vp: f64, vn: f64) -> Vec<Bench> {
    let map = |r: &str| -> Option<String> {
        Some(match r {
            "inp" | "sig" => "bsinp".into(),
            "inn" => "bsinn".into(),
            "out" => "bsout".into(),
            "outn" => "bsoutn".into(),
            "vp" | "en" => "bsvp".into(),
            "vn" => if vn < 0.0 { "bsvn".into() } else { "0".into() },
            "gnd" => "0".into(),
            _ => return None,
        })
    };
    let (nodes, extra) = pin_nodes(roles, &map);
    let kind = comparator_kind(roles);
    let vr = comparator_vref(vp, vn);
    let (lo, hi) = if kind == CompKind::Single { comparator_sweep_range(vp, vn) } else { (vr - 0.5, vr + 0.5) };
    let base = |vin: Src| {
        let mut e = vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), res("RPU", "bsvp", "bsout", 10e3), El::Dut { nodes: nodes.clone() }];
        e.push(vsrc("VIN", "bsinp", "0", vin));
        if kind != CompKind::Single {
            e.push(vsrc("VREF", "bsinn", "0", Src::Dc(vr)));
        }
        if kind == CompKind::Diff {
            e.push(res("RPU2", "bsvp", "bsoutn", 10e3));
        }
        if vn < 0.0 {
            e.push(vsrc("VN", "bsvn", "0", Src::Dc(vn)));
        }
        e.extend(extra.clone());
        e
    };
    let thr_step = if kind == CompKind::Single { (hi - lo) / 1000.0 } else { 0.002 };
    let pulse = if kind == CompKind::Single { Src::Pulse { v1: lo, v2: hi, td: 1e-6, tr: 1e-9, pw: 20e-6, per: 40e-6 } } else { Src::Pulse { v1: vr - 0.1, v2: vr + 0.1, td: 1e-6, tr: 1e-9, pw: 20e-6, per: 40e-6 } };
    // Output-drive check: the input held where the output is high, the output pulled up by 10 kOhm to 2 V above V+.
    // A push-pull output stays near V+ (it clamps or sources down the 2 V), an open-drain / open-collector output
    // follows the pull-up because it sources no current. `od` in the measures reads 1 for the open output.
    let vhi = vp + 2.0;
    let v_hi_in = if kind == CompKind::Single { hi } else { vr + 0.1 };
    let mut od = vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), vsrc("VHI", "bsvhi", "0", Src::Dc(vhi)), res("RPU", "bsvhi", "bsout", 10e3)];
    od.push(El::Dut { nodes: nodes.clone() });
    od.push(vsrc("VIN", "bsinp", "0", Src::Dc(v_hi_in)));
    if kind != CompKind::Single {
        od.push(vsrc("VREF", "bsinn", "0", Src::Dc(vr)));
    }
    if kind == CompKind::Diff {
        od.push(res("RPU2", "bsvhi", "bsoutn", 10e3));
    }
    if vn < 0.0 {
        od.push(vsrc("VN", "bsvn", "0", Src::Dc(vn)));
    }
    od.extend(extra.iter().cloned());
    vec![
        Bench { name: "threshold".into(), els: base(Src::Dc(lo)), ana: Ana::Dc { src: "VIN".into(), start: lo, stop: hi, step: thr_step }, reltol: 1e-4 },
        Bench { name: "step".into(), els: base(pulse), ana: Ana::Tran { step: 2e-9, stop: 12e-6 }, reltol: 1e-4 },
        Bench { name: "od".into(), els: od, ana: Ana::Dc { src: "VIN".into(), start: v_hi_in, stop: v_hi_in + 1e-3, step: 1e-3 }, reltol: 1e-4 },
    ]
}

/// Output waveform the comparator measurements use: `v(bsout)`, or `v(bsout) - v(bsoutn)` for a differential output pair.
fn comparator_wave(p: &Plot, diff: bool) -> Option<Vec<f64>> {
    let vo = p.get("v(bsout)")?;
    if !diff {
        return Some(vo.to_vec());
    }
    let vn = p.get("v(bsoutn)")?;
    if vn.len() != vo.len() {
        return None;
    }
    Some(vo.iter().zip(vn.iter()).map(|(a, b)| a - b).collect())
}

/// Output level the comparator measurements use: halfway between the measured low and high
/// output (2.5 V for a 0/5 V output; 0 V for a symmetric differential pair).
fn comparator_level(wave: Option<&[f64]>) -> f64 {
    wave.and_then(|vo| Some((vo.first()? + vo.last()?) / 2.0)).filter(|l| l.is_finite()).unwrap_or(2.5)
}

pub fn comparator_measures(plots: &[Plot]) -> BTreeMap<String, f64> {
    comparator_measures_for(plots, &[])
}

/// As `comparator_measures`; with an `outn` role the levels and the threshold are those of the output difference.
pub fn comparator_measures_for(plots: &[Plot], roles: &[&str]) -> BTreeMap<String, f64> {
    let diff = comparator_kind(roles) == CompKind::Diff;
    let mut m = BTreeMap::new();
    let wave0 = plots.first().and_then(|p| comparator_wave(p, diff));
    let lvl = comparator_level(wave0.as_deref());
    if let (Some(p), Some(vo)) = (plots.first(), wave0.as_ref()) {
        put(&mut m, "vth", x_at(&p.x, vo, lvl));
        put(&mut m, "vol", vo.first().copied());
        put(&mut m, "voh", vo.last().copied());
    }
    // supply current: read where the output is high, where the pull-up draws (nearly) no current, less what the
    // pull-up still draws there ((V+ - vout) / 10 kOhm). Reading the low end counted the whole pull-up current.
    if let Some(p) = plots.first() {
        if let Some(ip) = p.get("i(vp)") {
            let vo = p.get("v(bsout)");
            let k = vo.map(|v| (0..p.x.len().min(v.len())).max_by(|&a, &b| v[a].partial_cmp(&v[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0)).unwrap_or(0);
            let pull = match (p.get("v(bsvp)").and_then(|v| v.get(k).copied()), vo.and_then(|v| v.get(k).copied())) {
                (Some(vp), Some(v)) => ((vp - v) / 10e3).max(0.0),
                _ => 0.0,
            };
            put(&mut m, "iq", ip.get(k).map(|i| (-i - pull).abs()));
        }
    }
    if let Some(p) = plots.get(1) {
        if let Some(vo) = comparator_wave(p, diff) {
            let tin = 1e-6 + 0.5e-9;
            let after: Vec<usize> = (0..p.x.len()).filter(|&k| p.x[k] >= tin).collect();
            if let Some(&k0) = after.first() {
                let xs = &p.x[k0..];
                let ys = &vo[k0..];
                put(&mut m, "tpd", x_at(xs, ys, lvl).map(|t| t - tin));
            }
        }
    }
    // output drive: 1 when the high output followed the 2 V raised pull-up (an open-drain / open-collector output)
    if let Some(p) = plots.get(2) {
        if let Some(vo) = p.get("v(bsout)") {
            let vout = vo.first().copied().unwrap_or(0.0);
            let vp = p.get("v(bsvp)").and_then(|v| v.first().copied()).unwrap_or(m.get("voh").copied().unwrap_or(5.0));
            put(&mut m, "od", Some(if vout > vp + 1.0 { 1.0 } else { 0.0 }));
        }
    }
    m
}

/// Switches cleanly: output swing of at least 60 % of the positive supply, high output within
/// 20 % of `vp`, threshold within 100 mV of the reference.
#[cfg(test)]
fn comparator_ok_at(m: &BTreeMap<String, f64>, vp: f64, vref: f64) -> bool {
    match (m.get("vol"), m.get("voh"), m.get("vth")) {
        (Some(l), Some(h), Some(t)) => comparator_swings(*l, *h, vp) && (*t - vref).abs() < 0.1,
        _ => false,
    }
}

/// Output swing of a comparator with the output levels `l` / `h`: rail to rail, or a TTL-level one (MAX9010-9014: VOH 2.7 V typ,
/// VOL 0.3 V typ, 4.5-5.5 V supply).
fn comparator_swings(l: f64, h: f64, vp: f64) -> bool {
    (h > 0.8 * vp && h - l > 0.6 * vp) || (h >= 2.4 && l <= 0.8 && h - l > 0.4 * vp)
}

/// `comparator_ok_at` for the bench the role list asks for:
/// - two inputs: threshold at the reference (`vref`), as `comparator_ok_at`;
/// - one signal input with an internal reference: the output swings between its two levels (either polarity) and the crossing lies inside
///   the sweep (50 mV from both ends), wherever the reference is;
/// - differential output: the pair changes sign with a difference of at least 250 mV on each side (LVDS 350 mV, LVPECL 800 mV), the
///   crossing at the reference.
pub fn comparator_ok_roles(m: &BTreeMap<String, f64>, vp: f64, vn: f64, roles: &[&str]) -> bool {
    let (Some(l), Some(h), Some(t)) = (m.get("vol").copied(), m.get("voh").copied(), m.get("vth").copied()) else { return false };
    match comparator_kind(roles) {
        CompKind::Normal => comparator_swings(l, h, vp) && (t - comparator_vref(vp, vn)).abs() < 0.1,
        CompKind::Single => {
            let (lo, hi) = comparator_sweep_range(vp, vn);
            comparator_swings(l.min(h), l.max(h), vp) && t > lo + 0.05 && t < hi - 0.05
        }
        CompKind::Diff => l * h < 0.0 && l.abs() >= 0.25 && h.abs() >= 0.25 && (t - comparator_vref(vp, vn)).abs() < 0.1,
    }
}

/// Adjust-pin divider (top from the output to the pin, bottom from the pin to ground) of the LM317 style bench: 240 Ω /
/// 720 Ω gives 5 V from a 1.25 V reference that sits between the output and the adjust pin.
pub const REG_DIV_LM317: (f64, f64) = (240.0, 720.0);
/// Divider for feedback-type regulators (the pin is compared with a 0.5-1.25 V reference to ground): four times the
/// reference, 2-5 V.
pub const REG_DIV_FB: (f64, f64) = (3000.0, 1000.0);

/// Linear regulator benches: line sweep with a 500 Ω load, load sweep at `vin_load`.
pub fn regulator_benches(roles: &[&str], vmax: f64, vin_load: f64) -> Vec<Bench> {
    regulator_benches_div(roles, vmax, vin_load, REG_DIV_LM317)
}

/// `regulator_benches` with the adjust-pin divider `div` (top, bottom) in ohms.
pub fn regulator_benches_div(roles: &[&str], vmax: f64, vin_load: f64, div: (f64, f64)) -> Vec<Bench> {
    let map = |r: &str| -> Option<String> {
        Some(match r {
            "in" | "en" => "bsin".into(),
            "out" | "sense" => "bsout".into(),
            "gnd" | "enl" => "0".into(),
            "adj" => "bsadj".into(),
            "pg" => "bspg".into(),
            _ => return None,
        })
    };
    let (nodes, mut extra) = pin_nodes(roles, &map);
    // floating pins (soft start, noise reduction, bypass): 1 GΩ instead of 1 MΩ
    for (i, r) in roles.iter().enumerate() {
        if *r == "float" {
            for e in extra.iter_mut() {
                if let El::R { name, r: val, .. } = e {
                    if *name == format!("RX{i}") {
                        *val = 1e9;
                    }
                }
            }
        }
    }
    if roles.contains(&"pg") {
        extra.push(res("RPG", "bsin", "bspg", 100e3));
    }
    let has_adj = roles.contains(&"adj");
    let mut els = vec![vsrc("VIN", "bsin", "0", Src::Dc(0.0)), res("RL", "bsout", "0", 500.0), El::Dut { nodes: nodes.clone() }];
    if has_adj {
        els.push(res("RA1", "bsout", "bsadj", div.0));
        els.push(res("RA2", "bsadj", "0", div.1));
    }
    els.extend(extra.clone());
    let mut load = vec![vsrc("VIN", "bsin", "0", Src::Dc(vin_load)), res("RL", "bsout", "0", 10e3), El::I { name: "ILOAD".into(), p: "bsout".into(), n: "0".into(), dc: 0.0, ac: false }, El::Dut { nodes }];
    if has_adj {
        load.push(res("RA1", "bsout", "bsadj", div.0));
        load.push(res("RA2", "bsadj", "0", div.1));
    }
    load.extend(extra);
    let s = vmax.signum();
    // 0.05 V steps up to 15 V, proportionally coarser for the 40 V sweeps
    let step = 0.05 * (vmax.abs() / 15.0).max(1.0) * s;
    vec![
        Bench { name: "line".into(), els, ana: Ana::Dc { src: "VIN".into(), start: 0.0, stop: vmax, step }, reltol: 1e-4 },
        Bench { name: "load".into(), els: load, ana: Ana::Dc { src: "ILOAD".into(), start: 0.0, stop: 0.1 * s, step: 0.002 * s }, reltol: 1e-4 },
    ]
}

/// A negative regulator's plots turned positive (sweep values, voltages and currents negated), so
/// `regulator_measures` reads them like a positive one.
pub fn negate_plot(p: &mut Plot) {
    for x in p.x.iter_mut() {
        *x = -*x;
    }
    for v in p.v.values_mut() {
        for x in v.iter_mut() {
            *x = -*x;
        }
    }
}

/// The output of the line sweep follows the input at the top of it, a drop below (a regulator whose output is higher than
/// the sweep can reach, or a pass-through): the sweep is worth repeating with a higher end.
pub fn regulator_tracks_input(plots: &[Plot]) -> bool {
    let Some(p) = plots.first() else { return false };
    let Some(vo) = p.get("v(bsout)") else { return false };
    let n = p.x.len();
    if n < 10 || vo.len() != n {
        return false;
    }
    let (xe, ye) = (p.x[n - 1], vo[n - 1]);
    if xe <= 0.0 || ye < 3.0 {
        return false;
    }
    // within 4 V of the input, rising with it over the top fifth
    let x0 = 0.8 * xe;
    match y_at(&p.x, vo, x0) {
        Some(y0) => xe - ye < 4.0 && (ye - y0) / (xe - x0) > 0.6,
        None => false,
    }
}

/// The sweep ends with the output following the input but holds no flat stretch anywhere (above 0.15 V): a rated-10-V model whose `.dc`
/// from 0 V sits at 0 V and then latches into its pass-through state (LT3020 ADJ), where single operating points hold the regulated level.
pub fn regulator_sweep_has_no_plateau(plots: &[Plot]) -> bool {
    regulator_tracks_input(plots) && plots.first().is_some_and(|p| regulator_plateau_above(p, 0.15).is_none())
}

/// The output collapses at the top of the sweep: under half of its highest value (a foldback or over-voltage shutdown above the part's
/// input rating; LT1584: the base-drive limit `71.9m - 6.4m * V(in,out)` reaches zero at 11.2 V across the pass element).
pub fn regulator_collapses_at_top(plots: &[Plot]) -> bool {
    let Some(p) = plots.first() else { return false };
    let Some(vo) = p.get("v(bsout)") else { return false };
    let n = p.x.len();
    if n < 10 || vo.len() != n {
        return false;
    }
    let ymax = vo.iter().cloned().fold(f64::MIN, f64::max);
    ymax > 0.9 && vo[n - 1] < 0.5 * ymax
}

/// The longest stretch of the line sweep where the output holds flat (slope under 0.03 V/V over 0.5 V steps of input,
/// above 0.45 V): (level, slope over the stretch, start, end of the stretch in input volts). A low-voltage LDO model
/// (LT3020, rated 10 V) regulates up to its rating and then lets the output follow the input, in LTspice as in ngspice,
/// so the top of a 15 V sweep says "not flat" although it regulates over most of it.
pub fn regulator_plateau(p: &Plot) -> Option<(f64, f64, f64, f64)> {
    regulator_plateau_above(p, 0.45)
}

/// `regulator_plateau` for outputs above `floor` volts (0.15 V reads a 0.2 V feedback reference behind a divider).
pub fn regulator_plateau_above(p: &Plot, floor: f64) -> Option<(f64, f64, f64, f64)> {
    let vo = p.get("v(bsout)")?;
    let n = p.x.len();
    if n < 10 || vo.len() != n {
        return None;
    }
    let (x0, x1) = (p.x[0], p.x[n - 1]);
    let flat_at = |x: f64| -> bool {
        let (a, b) = ((x - 0.25).max(x0), (x + 0.25).min(x1));
        match (y_at(&p.x, vo, a), y_at(&p.x, vo, b)) {
            (Some(ya), Some(yb)) if b > a => ya > floor && yb > floor && ((yb - ya) / (b - a)).abs() < 0.03,
            _ => false,
        }
    };
    let step = 0.05;
    let (mut best, mut start): (Option<(f64, f64)>, Option<f64>) = (None, None);
    let mut x = x0;
    while x <= x1 + 1e-9 {
        match (flat_at(x), start) {
            (true, None) => start = Some(x),
            (false, Some(s)) => {
                if best.map(|(a, b)| x - step - s > b - a).unwrap_or(true) {
                    best = Some((s, x - step));
                }
                start = None;
            }
            _ => {}
        }
        x += step;
    }
    if let Some(s) = start {
        if best.map(|(a, b)| x1 - s > b - a).unwrap_or(true) {
            best = Some((s, x1));
        }
    }
    let (a, b) = best?;
    let (ya, yb) = (y_at(&p.x, vo, a)?, y_at(&p.x, vo, b)?);
    let level = y_at(&p.x, vo, 0.5 * (a + b))?;
    Some((level, ((yb - ya) / (b - a).max(1e-9)).abs(), a, b))
}

/// Adjustable regulator families whose names carry a revision, not a voltage (`LM337-2`).
pub fn adjustable_family(name: &str) -> bool {
    let u = name.to_ascii_uppercase();
    ["LM117", "LM217", "LM317", "LM137", "LM237", "LM337", "LM138", "LM238", "LM338", "LM150", "LM250", "LM350"].iter().any(|p| u.starts_with(p))
}

/// Pins that only switching regulators / controllers have.
pub fn switching_pins(pins: &[String]) -> bool {
    pins.iter().any(|p| {
        let n = norm(p);
        let b = n.trim_end_matches(|c: char| c.is_ascii_digit());
        matches!(
            b,
            "sw" | "lx" | "ph" | "vsw" | "boot" | "bst" | "cb" | "hg" | "lg" | "ho" | "lo" | "gate" | "drv" | "dr" | "comp" | "rt" | "rtclk" | "sync" | "ilim" | "cs" | "isen" | "hs" | "hb" | "l1" | "l2"
            // inductor / switch-node and bootstrap pins (TPS6122x `L`, TPS533xx `LL` + `VBST`, TPS65218 `L1` ... `L4A`), the
            // MC33063 `SwC SwE DrC Ipk` / `SC SE TC` set, PWM controllers' `Ifb Osc Isense`
            | "l" | "ll" | "vbst" | "swc" | "swe" | "drc" | "ipk" | "sc" | "se" | "tc" | "cii" | "isense" | "ifb" | "osc" | "ton" | "fsw" | "dem" | "l4a" | "l4b"
            // off-line controllers with the power switch inside (NCP101x / NCP1200 `VCC FB DRAIN GND`, VIPer)
            | "drain"
        )
    })
}

/// A switching regulator or controller by its part number or its pins: TI SIMPLE SWITCHER and other LM25xx / LM26xx
/// converters, TPS5x / TPS6x, MC33063 / MC34063, UC384x / UC284x / UC384x PWM controllers, LT1073 ...
pub fn switching_part(mpn: &str, name: &str, pins: &[String]) -> bool {
    if switching_pins(pins) {
        return true;
    }
    [mpn, name].iter().any(|n| {
        let u = n.to_ascii_uppercase();
        let digits_after = |p: &str, k: usize| u.strip_prefix(p).map(|r| r.len() >= k && r.chars().take(k).all(|c| c.is_ascii_digit())).unwrap_or(false);
        digits_after("LM25", 2) || digits_after("LM26", 2) || digits_after("TPS5", 1) || digits_after("TPS6", 1) || digits_after("MC3406", 1) || digits_after("MC3306", 1) || digits_after("NCP12", 2) || digits_after("UC38", 2) || digits_after("UC28", 2) || digits_after("UC18", 2) || digits_after("UCC38", 2)
    })
}

/// Roles of the pins of a switching regulator from their names: input, ground, enable and so on as for a linear one, and the
/// switch node (PH, SW, LX, L ...) as the output when the part has no output pin. None without an input and a ground pin.
pub fn switching_roles(pins: &[String]) -> Option<Vec<&'static str>> {
    let named: Vec<Option<&'static str>> = pins.iter().map(|p| regulator_role(&norm(p))).collect();
    if !named.contains(&Some("in")) || !named.contains(&Some("gnd")) {
        return None;
    }
    let sw_node = |p: &str| {
        let n = norm(p);
        matches!(n.trim_end_matches(|c: char| c.is_ascii_digit()), "sw" | "lx" | "ph" | "vsw" | "swout" | "l" | "ll" | "swc" | "drain")
    };
    let out_pin = if named.contains(&Some("out")) { None } else { pins.iter().position(|p| sw_node(p)) };
    let mut roles: Vec<&'static str> = vec![];
    for (i, r) in named.iter().enumerate() {
        roles.push(match r {
            Some("out") | Some("in") | Some("gnd") | Some("en") | Some("enl") | Some("pg") | Some("float") => r.unwrap(),
            // feedback and sense pins hang on a divider from the output: with the switch node as the output they float
            Some("adj") | Some("sense") if out_pin.is_none() => r.unwrap(),
            _ if Some(i) == out_pin => "out",
            _ => "x",
        });
    }
    if out_pin.is_none() && !roles.contains(&"out") {
        return None;
    }
    Some(roles)
}

/// One operating point of a switching regulator or controller, retried when it fails on a missing solution: a controller whose
/// internal sources have no loop-free state with the input at 0 V (TI TPS54313 / LM2734: "singular matrix, check node ...#branch",
/// then "timestep too small") runs the same operating point with the input powered, and when no operating point exists at all as a
/// short start-up from zero initial conditions (the TI `_TRANS` models are built for transients, and `.op` stops on their ideal-source
/// loops where `.tran .. uic` runs). `t0` bounds the retries by the time the pool allows a job.
#[allow(clippy::too_many_arguments)]
fn switching_try(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, missing: &Option<(String, usize, usize)>, b: &Bench, tag: &str, t0: std::time::Instant, powered: bool) -> Outcome {
    // `powered`: the rerun after a hang. ngspice's operating point of LM21212 / LM2854 / LM5118 runs into gmin stepping for minutes
    // (a hang kills the worker, so there is no second try in it), while the start-up transient from zero initial conditions with the
    // input at 5 V takes 0.3 s: that goes first, the operating points after it.
    let seq: &[(f64, bool)] = if powered { &[(5.0, true), (5.0, false), (12.0, false)] } else { &[(0.0, false), (5.0, false), (12.0, false), (5.0, true)] };
    let mut o = Outcome::broken(job, "No bench ran.", "");
    for (k, &(vin, uic)) in seq.iter().enumerate() {
        if k > 0 && (o.status != "broken" || w.dead || w.last_fail_kind != "run" || t0.elapsed() > std::time::Duration::from_secs(90)) {
            break;
        }
        let mut bp = b.clone();
        if uic {
            bp.ana = Ana::TranUic { step: 20e-9, stop: 20e-6 };
            // the default tolerance: at 1e-4 the first steps of a TI start-up stall ("timestep too small" at 1e-19 s)
            bp.reltol = 1e-3;
        }
        for e in bp.els.iter_mut() {
            if let El::V { name: n, src, .. } = e {
                if n == "VIN" {
                    *src = Src::Dc(vin);
                }
            }
        }
        let o2 = w.run_status(job, lib, deck, conv, std::slice::from_ref(&bp), 'X', name, missing.clone());
        let _ = w.take_plots();
        if k == 0 {
            o = o2;
        } else if o2.status == "works" || o2.status == "converted" {
            debug_log(format!("regulator {name}: switching part{tag}, the first start failed, it runs with the input at {vin} V{}", if uic { " (start-up transient)" } else { "" }));
            o = o2;
        } else {
            debug_log(format!("regulator {name}: switching part{tag}, no start at {vin} V{} either: {}", if uic { " (start-up transient)" } else { "" }, o2.reason.chars().take(1200).collect::<String>()));
        }
    }
    o
}

pub fn regulator_measures(plots: &[Plot]) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    if let Some(p) = plots.first() {
        if let Some(vo) = p.get("v(bsout)") {
            let n = p.x.len();
            if n > 10 {
                let mut top: Vec<f64> = vo[(n * 9 / 10)..].to_vec();
                top.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let vnom = top[top.len() / 2];
                put(&mut m, "vout", Some(vnom));
                if vnom > 0.3 {
                    if let Some(vin_reg) = x_at(&p.x, vo, 0.98 * vnom) {
                        put(&mut m, "vdo", Some(vin_reg - vnom));
                    }
                    // line regulation above the drop-out: from 2 V over the output (an LM7810 is still in drop-out at
                    // 10.5 V, 70 % of the 15 V sweep, and read as "does not regulate"), at least the top 0.5 V
                    let b = p.x[n - 1];
                    let a0 = p.x[n * 7 / 10].min(b - 0.5);
                    let a = (vnom + 2.0).clamp(a0, b - 0.5);
                    if let (Some(ya), Some(yb)) = (y_at(&p.x, vo, a), y_at(&p.x, vo, b)) {
                        put(&mut m, "line_reg", Some(((yb - ya) / (b - a)).abs()));
                    }
                    if let Some(ii) = p.get("i(vin)") {
                        let vin_q = (vnom + 3.0).min(p.x[n - 1]);
                        let iin = y_at(&p.x, ii, vin_q).map(|i| -i);
                        let iout = y_at(&p.x, vo, vin_q).map(|v| v / 500.0);
                        if let (Some(a), Some(b)) = (iin, iout) {
                            // a linear regulator's ground current is not an amp or more: LT1121 / LT1521 / LT1529 draw 1e15 A from the
                            // input through their shutdown clamp (a source loop in the macro). That is no quiescent current, and it made
                            // their live-view fits miss by 100 %
                            if (a - b).abs() < 1.0 {
                                put(&mut m, "iq", Some((a - b).max(0.0)));
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(p) = plots.get(1) {
        if let Some(vo) = p.get("v(bsout)") {
            // ends of the load sweep, not `y_at(0.0)` / `y_at(0.1)`: the last point of a 50-step sweep is 0.1 +- an ulp and the
            // interpolation then found nothing (MC7812C: a regulator at 11.979 V "without" load regulation)
            if let (Some(&x0), Some(&x1), Some(&a), Some(&b)) = (p.x.first(), p.x.last(), vo.first(), vo.last()) {
                let di = (x1 - x0).abs();
                if di > 0.05 {
                    put(&mut m, "rout", Some(((a - b) / di).max(0.0)));
                    // over the first 10 mA: a low-current LDO (LT3008, 20 mA) is in its current limit at 100 mA
                    let x10 = x0 + 0.01 * (x1 - x0).signum();
                    if let Some(y10) = y_at(&p.x, vo, x10) {
                        put(&mut m, "rout10", Some(((a - y10) / 0.01).max(0.0)));
                    }
                }
            }
        }
    }
    m
}

/// Shunt reference (cathode via 2.2 kΩ from a swept supply, ref tied to cathode) or series
/// reference (input swept, 10 kΩ load).
pub fn reference_benches(roles: &[&str]) -> Vec<Bench> {
    reference_benches_to(roles, 15.0)
}

/// The line sweep of a reference from 0 to `vmax` (15 V; 30 V for references that need 12.5 V or more to regulate: AD584, REF102).
pub fn reference_benches_to(roles: &[&str], vmax: f64) -> Vec<Bench> {
    let shunt = roles.contains(&"k");
    let map = |r: &str| -> Option<String> {
        Some(match r {
            "k" => "bsk".into(),
            // a feedback pin of a series reference (LT6650: FB tied to OUT gives the 0.4 V reference) goes to the output
            "ref" => if roles.contains(&"k") { "bsk".into() } else { "bsout".into() },
            "a" | "gnd" => "0".into(),
            "in" => "bsin".into(),
            "out" => "bsout".into(),
            _ => return None,
        })
    };
    let (nodes, extra) = pin_nodes(roles, &map);
    // the open pins of a reference are its trim, temperature and noise pins: 1 MOhm to ground already moves the output
    // (REF5025 2.4832 V, open 2.5012 V), so they stay open as far as the bench can leave them
    let extra: Vec<El> = extra.into_iter().map(|el| if let El::R { name, a, b, .. } = el { El::R { name, a, b, r: 1e9 } } else { el }).collect();
    let mut e = if shunt {
        vec![vsrc("VIN", "bsin", "0", Src::Dc(0.0)), res("RS", "bsin", "bsk", 2.2e3), El::Dut { nodes }]
    } else {
        vec![vsrc("VIN", "bsin", "0", Src::Dc(0.0)), res("RL", "bsout", "0", 10e3), El::Dut { nodes }]
    };
    e.extend(extra);
    vec![Bench { name: "line".into(), els: e, ana: Ana::Dc { src: "VIN".into(), start: 0.0, stop: vmax, step: vmax / 300.0 }, reltol: 1e-4 }]
}

pub fn reference_measures(plots: &[Plot], shunt: bool) -> BTreeMap<String, f64> {
    reference_measures_to(plots, shunt, 15.0)
}

pub fn reference_measures_to(plots: &[Plot], shunt: bool, vmax: f64) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    if let Some(p) = plots.first() {
        let node = if shunt { "v(bsk)" } else { "v(bsout)" };
        if let Some(vo) = p.get(node) {
            let n = p.x.len();
            let mut top: Vec<f64> = vo[(n * 9 / 10)..].to_vec();
            top.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let v = top[top.len() / 2];
            put(&mut m, "vref", Some(v));
            // input voltage from which the output is within 1 % of it (drop-out of a series reference)
            if !shunt {
                if let Some(k) = vo.iter().position(|y| (y - v).abs() <= 0.01 * v.abs()) {
                    put(&mut m, "vin_min", Some(p.x[k]));
                }
            }
            // dynamic resistance / line regulation over the top third of the sweep (10 V -> 15 V)
            // (a sweep that ended early, LT6654: the last point it reached)
            let vend = p.x.last().copied().unwrap_or(vmax).min(vmax);
            let v0 = vend * 2.0 / 3.0;
            if let (Some(a), Some(b), true) = (y_at(&p.x, vo, v0), y_at(&p.x, vo, vend), vend > 3.0) {
                if shunt {
                    let ia = (v0 - a) / 2.2e3;
                    let ib = (vend - b) / 2.2e3;
                    if ib > ia {
                        put(&mut m, "rout", Some(((b - a) / (ib - ia)).max(0.0)));
                    }
                } else {
                    put(&mut m, "line_reg", Some(((b - a) / (vend - v0)).abs()));
                }
            }
        }
    }
    m
}

/// Generic subcircuit: every pin to ground through 1 MΩ, operating point.
pub fn generic_bench(npins: usize) -> Vec<Bench> {
    let mut e = vec![];
    let nodes: Vec<String> = (0..npins).map(|i| format!("bsp{i}")).collect();
    for (i, n) in nodes.iter().enumerate() {
        e.push(res(&format!("RT{i}"), n, "0", 1e6));
    }
    if npins == 0 {
        e.push(res("RT0", "bsp0", "0", 1e6));
    }
    e.push(El::Dut { nodes });
    vec![Bench { name: "op".into(), els: e, ana: Ana::Op, reltol: 1e-3 }]
}

// ---------------------------------------------------------------- fit + engine check

fn qm(kind: &str, fields: Map<String, Value>) -> Option<(String, Option<String>, BTreeMap<String, f64>)> {
    let q = bs_parts::quick::quick_model(kind, &fields).ok()?;
    let p: BTreeMap<String, f64> = q.p.iter().filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), x))).collect();
    Some((q.device, q.variant, p))
}

fn rel_err(ours: f64, theirs: f64, floor: f64) -> f64 {
    (ours - theirs).abs() / theirs.abs().max(floor)
}

/// Run the fitted engine part on the benches; returns the engine's measurements.
fn engine_measures(benches: &[Bench], ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, pinmap_nodes: &[usize], f: &dyn Fn(&[Plot]) -> BTreeMap<String, f64>) -> Result<BTreeMap<String, f64>, String> {
    let mut plots = vec![];
    for b in benches {
        match engine_bench(b, ty, variant, params, pinmap_nodes) {
            Ok(Some(p)) => plots.push(p),
            Ok(None) => {}
            // the optional high-current bench (bench::OPTIONAL_BENCH): a fitted part that does not run there keeps the others
            Err(_) if b.name == crate::bench::OPTIONAL_BENCH => plots.push(Plot::default()),
            Err(e) => return Err(e),
        }
    }
    Ok(f(&plots))
}

/// Debug trace of the op-amp / comparator fits: with `BSPICE_OPAMP_DEBUG` set, the line goes to stderr and, when
/// `BSPICE_OPAMP_LOGFILE` names a file, is appended there too (the generic driver does not pass a worker's stderr on).
pub fn opamp_debug(msg: &str) {
    if std::env::var_os("BSPICE_OPAMP_DEBUG").is_none() {
        return;
    }
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let msg = format!("{:.1} {} {msg}", T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64(), std::process::id());
    eprintln!("{msg}");
    if let Some(p) = std::env::var_os("BSPICE_OPAMP_LOGFILE") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            use std::io::Write;
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// `engine_measures` for the live-view families: the engine part on `benches` in its own pin order.
pub fn engine_measures_pub(benches: &[Bench], ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, f: &dyn Fn(&[Plot]) -> BTreeMap<String, f64>) -> Option<BTreeMap<String, f64>> {
    engine_measures(benches, ty, variant, params, &[0, 1, 2, 3, 4], f).ok()
}

/// One bench on the engine part: its plot (None for an AC bench without an AC source).
fn engine_bench(b: &Bench, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, pinmap_nodes: &[usize]) -> Result<Option<Plot>, String> {
    engine_bench_doc(b, &b.bsc(ty, variant, params, pinmap_nodes))
}

/// One bench on a live-view record (`equiv`), placed as the vendor's part with its own pins.
pub fn engine_record_bench(b: &Bench, equiv: &serde_json::Value) -> Result<Option<Plot>, String> {
    let n = b.els.iter().find_map(|e| if let El::Dut { nodes } = e { Some(nodes.len()) } else { None }).unwrap_or(0);
    let mut doc = b.bsc("subckt", None, &BTreeMap::new(), &(0..n).collect::<Vec<_>>());
    for p in doc["parts"].as_array_mut().into_iter().flatten().filter(|p| p["id"] == "DUT") {
        p["p"] = json!({ "model": "DUT", "equiv": equiv });
    }
    engine_bench_doc(b, &doc)
}

fn engine_bench_doc(b: &Bench, json: &serde_json::Value) -> Result<Option<Plot>, String> {
    let c = bs_engine::load(&json.to_string()).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
    let o = bs_engine::analysis::SimOptions { reltol: b.reltol, ..Default::default() };
    let mut p = Plot::default();
    match &b.ana {
        Ana::Dc { src, start, stop, step } => {
            let w = bs_engine::analysis::dc_sweep_with(&c, src, *start, *stop, *step, &o).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        Ana::Tran { step, stop } => {
            let w = bs_engine::analysis::tran_with(&c, *stop, *step, &o).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        Ana::Ac { f1, f2, ppd } => {
            let src = b.els.iter().find_map(|e| match e {
                El::V { name, src: Src::Ac(_), .. } => Some(name.clone()),
                El::I { name, ac: true, .. } => Some(name.clone()),
                _ => None,
            });
            let Some(src) = src else { return Ok(None) };
            let w = bs_engine::analysis::ac_with(&c, &src, *f1, *f2, *ppd, &o).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
            p.x = w.f.clone();
            for s in &w.series {
                let v: Vec<(f64, f64)> = s.mag_db.iter().zip(s.phase_deg.iter()).map(|(db, ph)| {
                    let mag = 10f64.powf(db / 20.0);
                    (mag * ph.to_radians().cos(), mag * ph.to_radians().sin())
                }).collect();
                p.c.insert(s.name.to_ascii_lowercase(), v);
            }
        }
        Ana::Op | Ana::TranUic { .. } => {}
    }
    Ok(Some(p))
}

fn finish_fit(ty: &str, variant: Option<String>, params: BTreeMap<String, f64>, pinmap: Vec<usize>, at: BTreeMap<String, f64>, theirs: &BTreeMap<String, f64>, ours: &BTreeMap<String, f64>, floors: &[(&str, f64)]) -> Fit {
    let mut err = BTreeMap::new();
    for (k, fl) in floors {
        if let (Some(a), Some(b)) = (ours.get(*k), theirs.get(*k)) {
            err.insert(k.to_string(), rel_err(*a, *b, *fl));
        }
    }
    let max_err = err.values().cloned().fold(0.0, f64::max);
    Fit { ty: ty.into(), variant, params, pinmap, at, err, max_err, norm: BTreeMap::new() }
}

/// The largest error of a figure of a discrete, reference or regulator fit. A fit with one figure over it does not run live.
pub const FIGURE_LIMIT: f64 = 0.10;

/// `finish_fit` with [`FIGURE_LIMIT`] on every figure of `floors`. Below its floor a figure is judged against the floor, so
/// the limit never gets smaller than a tenth of it. A figure the vendor model has and the fitted part never reaches (no
/// threshold, no breakdown) counts as read at zero.
#[allow(clippy::too_many_arguments)]
fn judged_fit(ty: &str, variant: Option<String>, params: BTreeMap<String, f64>, pinmap: Vec<usize>, theirs: &BTreeMap<String, f64>, ours: &BTreeMap<String, f64>, floors: &[(&str, f64)]) -> Fit {
    let mut f = finish_fit(ty, variant, params, pinmap, BTreeMap::new(), theirs, ours, floors);
    f.judge(figure_errors(theirs, ours, floors));
    f
}

/// The relative error of each figure of `floors` the vendor model gave.
fn figure_errors(theirs: &BTreeMap<String, f64>, ours: &BTreeMap<String, f64>, floors: &[(&str, f64)]) -> BTreeMap<String, f64> {
    floors.iter().filter_map(|(k, fl)| theirs.get(*k).map(|b| (k.to_string(), rel_err(ours.get(*k).copied().unwrap_or(0.0), *b, *fl)))).collect()
}

/// The figures of a regulator and their floors. 0.1 V of output voltage, 50 mV of dropout (the input sweep has 50 mV steps,
/// so 5 mV is what the reading resolves), 1 uA of supply current and 10 mOhm of output resistance (1 mV at 1 A).
const REG_FIGURES: [(&str, f64); 4] = [("vout", 0.1), ("vdo", 0.05), ("iq", 1e-6), ("rout", 1e-2)];
/// The figures of a reference and their floors, as [`REG_FIGURES`].
const REF_FIGURES: [(&str, f64); 2] = [("vref", 0.1), ("rout", 1e-2)];

/// Validate a subcircuit model: try role assignments until the class bench behaves, then fit.
#[allow(clippy::too_many_arguments)]
pub fn validate_ic(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, class: Class, name: &str, pins: &[String], missing: Option<(String, usize, usize)>) -> Outcome {
    if class == Class::Generic && !pins.is_empty() {
        // digital benches (crate::dbench): logic truth table / levels / tpd, 555 astable
        match job.kind.as_str() {
            "logic" => return crate::dbench::validate_logic(w, job, lib, deck, conv, name, pins, missing),
            "timer" => {
                if let Some(o) = crate::dbench::validate_timer(w, job, lib, deck, conv, name, pins, missing.clone()) {
                    return o;
                }
            }
            _ => {}
        }
    }
    if class == Class::Generic || pins.is_empty() {
        let b = generic_bench(pins.len());
        let mut o = w.run_status(job, lib, deck, conv, &b, 'X', name, missing);
        let _ = w.take_plots();
        o.m.clear();
        return o;
    }
    let (sfile, sline) = deck.origin.iter().rev().flatten().next().copied().map(|_| ()).map(|_| (0usize, 0usize)).unwrap_or((0, 0));
    let _ = (sfile, sline);
    let def_line = lib.subckts.iter().find(|s| s.name.eq_ignore_ascii_case(name) && s.parent.is_none()).map(|s| (s.file, s.line));
    let ladder = def_line.and_then(|(f, l)| {
        let mut c = header_comments(lib, f, l);
        c.extend(body_comments(lib, f, l));
        explicit_roles(&c, pins, class).or_else(|| node_list_roles(&c, pins, class)).or_else(|| node_row_roles(&c, pins, class)).or_else(|| two_row_roles(&c, pins, class)).or_else(|| bar_ladder_roles(&header_comments(lib, f, l), pins.len(), class)).or_else(|| ladder_roles(&header_comments(lib, f, l), pins.len())).or_else(|| short_ladder_roles(&header_comments(lib, f, l), pins.len(), class)).or_else(|| if class == Class::Regulator { regulator_designations(&c, pins) } else { None })
    });
    // numbered pins of an LTspice model: the symbol says which is which
    let sym_pins = effective_pin_names(name, pins, class).or_else(|| {
        // numbered pins whose header lists the names (`* PINOUT ORDER GNDF GNDS EN IN OUTS OUTF`)
        if !matches!(class, Class::Opamp | Class::Comparator | Class::Regulator | Class::Reference) || !pins.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
            return None;
        }
        let (f, l) = def_line?;
        let mut c = header_comments(lib, f, l);
        c.extend(body_comments(lib, f, l));
        pinout_order_names(&c, pins.len()).or_else(|| if class == Class::Regulator { regulator_name_row(&header_comments(lib, f, l), pins.len()) } else { None }).map(|n| canonical_pin_names(n, class))
    });
    // the symbol is LTspice's, drawn for LTspice's own model: a header that numbers this model's pins otherwise is what this model says
    let sym_pins = match (sym_pins, &ladder) {
        (Some(s), Some(h)) if matches!(class, Class::Opamp | Class::Comparator) && !symbol_fits_header(h, &s, class) => {
            debug_log(format!("roles {name}: the header's pins {h:?} disagree with the symbol's {s:?}: the header is used"));
            None
        }
        (s, _) => s,
    };
    let eff_pins: &[String] = sym_pins.as_deref().unwrap_or(pins);
    // the header or the symbol names the pins: a gain stage found by scanning other pins is a wrong reading, whatever it shows (PA04 below its minimum supply:
    // 0.37 V/V from the compensation pin with the supplies swapped)
    let pins_named = ladder.is_some() || sym_pins.is_some();
    // a model that says it is for transient analysis only: its gain stage is read from a transient (the DC and AC benches see nothing of a chopper)
    w.tran_only = class == Class::Opamp
        && def_line.is_some_and(|(f, l)| {
            let mut c = header_comments(lib, f, l);
            c.extend(body_comments(lib, f, l));
            gain::tran_only_text(&c)
        });
    let mut cands = candidates(class, eff_pins, ladder);
    // pins whose names say which is which: no other order is tried (HP4, MAX4091 `VCC VEE IN+ IN- OUT`)
    if class == Class::Opamp {
        cands = agree_with_names(cands, eff_pins, class);
    }
    cands = reorder_shutdown_orders(cands, name, class);
    // the pin orders the model's own header states (a `Pinout (Same as IC):` row on LT1015, the Maxim `connections:`
    // diagram on MAX954): both fit with those orders; try them first
    let hdr_comments: Vec<String> = def_line.map(|(f, l)| header_comments(lib, f, l)).unwrap_or_default();
    for r in header_pinout_orders(&hdr_comments, pins.len(), class).into_iter().rev() {
        if !cands.contains(&r) {
            cands.insert(0, r);
        }
    }
    // `ON/OFF` is active low on the LM2576 and active high on the LP2985 (`ON_OFF VIN VOUT BYPASS GND`: tied to ground it
    // stayed off, 0.006 V): every order with an active-low enable is followed by the same order with it high
    if class == Class::Regulator && cands.iter().any(|c| c.contains(&"enl")) {
        let mut v = Vec::with_capacity(cands.len() * 2);
        for c in cands {
            let hi = c.contains(&"enl").then(|| c.iter().map(|r| if *r == "enl" { "en" } else { *r }).collect::<Vec<_>>());
            v.push(c);
            v.extend(hi);
        }
        cands = v;
    }
    if class == Class::Reference {
        let ladders = def_line.map(|(f, l)| reference_ladders(&header_comments(lib, f, l), pins.len())).unwrap_or_default();
        for (k, r) in ladders.into_iter().enumerate() {
            cands.insert(k, r);
        }
        for (k, r) in reference_adjust_orders(name, pins).into_iter().enumerate() {
            cands.insert(k, r);
        }
    }
    if cands.is_empty() {
        let b = generic_bench(pins.len());
        let mut o = w.run_status(job, lib, deck, conv, &b, 'X', name, missing);
        let _ = w.take_plots();
        if o.status == "works" || o.status == "converted" {
            // only an operating point ran: no class behaviour shown, not a pass (mostly building blocks
            // filed under an IC kind)
            o.reason = format!("Runs ({}, operating point only), but no pin roles for the {} bench with {} pins ({}).", o.status, class.words(), pins.len(), pins.join(" "));
            o.status = "broken".into();
        }
        return o;
    }
    match class {
        Class::Opamp => {
            // supplies: split ±5 / ±15 / ±2.5 V, single 0-5 V (models that tie their reference to
            // ground), ±0.9 V (1.8 V parts), ±40 V (high-voltage amplifiers); a part whose header or
            // datasheet rates it below ±5 V (10 V total) is benched at the single 5 V supply first
            let header: Vec<String> = def_line.map(|(f, l)| header_comments(lib, f, l)).unwrap_or_default();
            let supplies = opamp_supply_order(name, &header);
            BENCH_RL.set(10e3);
            let t_job = std::time::Instant::now();
            let mut first_broken: Option<Outcome> = None;
            let mut first_ran: Option<Outcome> = None;
            let mut tries = 0usize;
            let mut probes = 0usize;
            let mut search_complete = false;
            let mut searched = false;
            // coarse input-range sweeps spent on this model
            const CM_SCANS: usize = 6;
            let mut cm_scans = 0usize;
            // a follower was found, but the part is no differential pair (the reason to report if nothing better turns up)
            // the pins are a fully differential amplifier's: no single output to close a follower on, and the follower on a wrong pair can hang
            // (the symbol's own names: `canonical_pin_names` turns +OUT and -OUT into the same `out`)
            let fda_pins = gain::fda_roles(eff_pins).or_else(|| {
                if !pins.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
                    return None;
                }
                symbol_pin_names(name).filter(|n| n.len() == pins.len()).and_then(|n| gain::fda_roles(&n))
            });
            if let Some(o) = fda_pins.and_then(|r| gain::fda_try(w, job, lib, deck, conv, name, &r, missing.clone())) {
                return o;
            }
            if !w.dead {
                for r in gain::fda_numbered(name, eff_pins.len()) {
                    if let Some(o) = gain::fda_try(w, job, lib, deck, conv, name, &r, missing.clone()) {
                        return o;
                    }
                    if w.dead {
                        break;
                    }
                }
            }
            let mut not_diff: Option<String> = None;
            // a follower was read in any pin order: the part is no gain amplifier, so the gain test is not asked again
            // (it runs on other supplies, and a bench on the off state of a bad order can hang ngspice)
            let mut followed = false;
            let mut gain_scanned = pins_named;
            // pins the name marks as compensation / not connected: a gain test never ties them to the output or a reference
            let never_tie: Vec<usize> = (0..eff_pins.len()).filter(|&i| pin_allow(&eff_pins[i], Class::Opamp) == Allow::Never).collect();
            if w.tran_only && !w.dead {
                // the follower and the open-loop benches read nothing from such a model: the gain stage, from a transient
                let b = opamp_benches_at(&cands[0], 5.0, -5.0, 1e-3);
                let o = w.run_status(job, lib, deck, conv, &b[..1], 'X', name, missing.clone());
                let _ = w.take_plots();
                if o.status != "broken" && o.status != "encrypted" && !w.dead {
                    let (dk, mode) = if o.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                    if let Some(h) = gain::gain_try(w, dk, mode, name, &cands, &never_tie, &gain::LEVELS[..2], false, std::time::Instant::now() + std::time::Duration::from_secs(60)) {
                        let mut out = gain::gain_outcome(o, &h, pins);
                        out.reason.push_str(" The model says it is for transient analysis only: the gain is read from a transient.");
                        w.tran_only = false;
                        return out;
                    }
                }
                w.tran_only = false;
            }
            // a gain stage on the part's pin orders (a netlist error or a hung ngspice ends the search for a follower, not the gain test;
            // the raw-text rerun of the pool reports its failures as load errors)
            macro_rules! gain_exit {
                () => {
                    if !w.dead && not_diff.is_none() && !followed {
                        if let Some(r) = first_ran.as_ref() {
                            let (dk, mode) = if r.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                            if let Some(h) = gain::gain_try(w, dk, mode, name, &cands, &never_tie, &gain::LEVELS[..2], false, std::time::Instant::now() + std::time::Duration::from_secs(30)) {
                                return gain::gain_outcome(r.clone(), &h, pins);
                            }
                        }
                    }
                };
            }
            'rounds: loop {
            for (si, (vp, vn)) in supplies.iter().copied().enumerate() {
                for roles in &cands {
                    // a pin order that hung ngspice on this supply in an earlier worker (`pool::hang_rerun`): a hang costs that try, not the search; a second
                    // hang on a supply costs the supply (a 5 V part on ±40 V: every rerun repeats all that came before, minutes per part)
                    let supply_key = format!("cand:{vp}/{vn}/{}", BENCH_RL.get());
                    let order_key = format!("{supply_key}:{roles:?}");
                    if w.skip.contains(&order_key) || w.skip.contains(&supply_key) {
                        continue;
                    }
                    let hang_key = if w.skip.iter().any(|s| s.starts_with(&supply_key)) { supply_key } else { order_key };
                    let benches = opamp_benches_at(roles, vp, vn, 1e-3);
                    let mid = (vp + vn) / 2.0;
                    let vs = (vp - vn) / 2.0;
                    // only the first guess gets the whole convergence ladder; the search over pin orders and
                    // supplies retries once (L1)
                    let first_guess = tries == 0;
                    tries += 1;
                    // relax level the follower needed to settle in its working operating point (0: the bench as written)
                    let mut lvl: u8 = 0;
                    // feedback resistor of a current-feedback follower (0: voltage feedback)
                    let mut rf: f64 = 0.0;
                    // input bias of the follower (mid-supply unless the input pair cannot reach it) and the points of the swing sweep
                    let mut cm: f64 = mid;
                    let mut pts: usize = 100;
                    #[allow(unused_assignments)]
                    let cheap_out: Option<Outcome>;
                    // a wrong pin order can make the 100-point sweep take minutes (or hang ngspice): the three
                    // points the follower is judged on come first
                    {
                        let d = if vs < 1.5 { 0.25 } else { 0.5 };
                        let mut cheap = benches[..1].to_vec();
                        cheap[0].ana = Ana::Dc { src: "VIN".into(), start: mid - d, stop: mid + d, step: d };
                        w.max_level = if first_guess { u8::MAX } else { 1 };
                        let t_cheap = std::time::Instant::now();
                        let oc = w.run_status(job, lib, deck, conv, &cheap, 'X', name, missing.clone());
                        w.max_level = u8::MAX;
                        let cheap_secs = t_cheap.elapsed().as_secs_f64();
                        let pc = w.take_plots();
                        if oc.status == "broken" || oc.status == "encrypted" {
                            // a netlist error does not depend on the pins and ends the search, but once a bench has run the failure belongs to this try
                            let load_error = w.last_fail_kind != "run" && first_ran.is_none();
                            debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: {} ({}) {}", oc.status, w.last_fail_kind, crate::parse::shorten(&real_error(&oc.reason), 400)));
                            if first_broken.is_none() {
                                first_broken = Some(oc);
                            }
                            if w.dead {
                                w.hang = Some(hang_key.clone());
                            }
                            if w.dead || load_error || first_broken.as_ref().map(|f| f.status == "encrypted").unwrap_or(false) {
                                gain_exit!();
                                return match first_ran {
                                    Some(r) => not_a_buffer(r, &cands, probes, search_complete, pins, first_broken.as_ref()),
                                    None => first_broken.unwrap(),
                                };
                            }
                            continue;
                        }
                        if first_ran.is_none() {
                            first_ran = Some(oc.clone());
                        }
                        let mut good = pc.as_ref().map(|p| buffer_ok_at(&p[0], mid, vs)).unwrap_or(false);
                        if !good {
                            debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: follower output {}", pc.as_ref().map(|p| buffer_points(&p[0], mid, vs)).unwrap_or_default()));
                            // the output is a straight, scaled copy of the input (a fixed-gain or instrumentation amplifier closed on itself settles at
                            // G / (1 + G) of the input): a gain stage on this pin order, at once
                            if !w.dead && not_diff.is_none() && pc.as_ref().is_some_and(|p| gain::scaled_copy(&p[0], mid, vs)) {
                                let (dk, mode) = if oc.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                                if let Some(h) = gain::gain_try(w, dk, mode, name, std::slice::from_ref(roles), &never_tie, &[(vp, vn)], true, std::time::Instant::now() + std::time::Duration::from_secs(20)) {
                                    return gain::gain_outcome(oc, &h, pins);
                                }
                            }
                        }
                        if !good && !w.dead {
                            // it runs but does not follow: some models settle in a wrong operating point (the first sweep point lands on
                            // a clamp's other branch, OPAx241; a self-biased CMOS stage stays in its zero-current state, NJU7098)
                            let conv_mode = oc.status == "converted";
                            let (dk, mode) = if conv_mode { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                            let d = if vs < 1.5 { 0.25 } else { 0.5 };
                            let mut lead = benches[..1].to_vec();
                            lead[0].ana = Ana::Dc { src: "VIN".into(), start: mid - 2.0 * d, stop: mid + d, step: d };
                            if let Some(p) = run_one(w, dk, &lead[0], name, mode) {
                                good = buffer_ok_at(&p, mid, vs);
                            }
                            // a current-feedback amplifier (THS3120) settles at relax level 2 as a voltage follower with no resistor in the feedback
                            // path, in a state that is no reading of the part: with the 1 kΩ resistor it follows at once, so that is asked first
                            if !good && !w.dead {
                                let mut cf = opamp_benches_rf(roles, vp, vn, 1e-3, 0.5, 1e3).remove(0);
                                cf.ana = cheap[0].ana.clone();
                                if let Some(p) = run_one(w, dk, &cf, name, mode) {
                                    if buffer_ok_at(&p, mid, vs) {
                                        good = true;
                                        rf = 1e3;
                                    }
                                }
                            }
                            // (an order with an enable pin tied high has a sibling with the pin at V-: if the part is off with it high, a relaxed solve can still
                            // invent a follower out of the off state - THS3120 at level 2, gain 0.69 - so the sibling is asked first)
                            let low_sibling = roles.contains(&"en") && {
                                let low: Vec<&'static str> = roles.iter().map(|x| if *x == "en" { "vn" } else { *x }).collect();
                                cands.iter().any(|c| *c == low)
                            };
                            if !good && !w.dead && !low_sibling {
                                if let Some(p) = run_at_level(w, dk, conv, &cheap[0], name, mode, 2) {
                                    if buffer_ok_at(&p, mid, vs) {
                                        good = true;
                                        lvl = 2;
                                    }
                                }
                            }
                        }
                        if !good && !w.dead {
                            // a current-feedback amplifier follows only with a resistor in the feedback path
                            let conv_mode = oc.status == "converted";
                            let (dk, mode) = if conv_mode { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                            let mut cf = opamp_benches_rf(roles, vp, vn, 1e-3, 0.5, 1e3).remove(0);
                            cf.ana = cheap[0].ana.clone();
                            if let Some(p) = run_one(w, dk, &cf, name, mode) {
                                if buffer_ok_at(&p, mid, vs) {
                                    good = true;
                                    rf = 1e3;
                                }
                            }
                        }
                        if !good && !w.dead && cm_scans < CM_SCANS && vs >= 1.5 && std::ptr::eq(roles, &cands[0]) {
                            // the input pair may not reach mid-supply (PMOS or NMOS pair on a 5 V supply): one coarse sweep over the whole supply range,
                            // then the follower is judged at the middle of the widest stretch where it follows
                            cm_scans += 1;
                            let conv_mode = oc.status == "converted";
                            let (dk, mode) = if conv_mode { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                            let sweep = opamp_benches_cm(roles, vp, vn, 1e-3, -0.1, 0.0, mid, 30).remove(0);
                            if let Some(p) = run_one(w, dk, &sweep, name, mode) {
                                let d = if vs < 1.5 { 0.25 } else { 0.5 };
                                let win = follower_window(&p, d);
                                debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: input range of the follower {win:?}"));
                                // a multiple of 0.25 V, so the three points of the check sit exactly on the sweep's grid
                                if let Some(c) = win.map(|c| (c * 4.0).round() / 4.0).filter(|c| (c - mid).abs() > 0.05) {
                                    let mut chk = opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, 0.0, c, 100).remove(0);
                                    chk.ana = Ana::Dc { src: "VIN".into(), start: c - d, stop: c + d, step: d };
                                    if let Some(p) = run_one(w, dk, &chk, name, mode) {
                                        debug_log(format!("opamp {name} supplies {vp}/{vn}: follower at input bias {c:.2} V: {}", buffer_points(&p, c, vs)));
                                        if buffer_ok_at(&p, c, vs) {
                                            good = true;
                                            cm = c;
                                        }
                                    }
                                }
                            }
                        }
                        debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: runs ({}) follower {good} (relax level {lvl}, rf {rf}, input bias {cm:.2} V)", oc.status));
                        if !good {
                            continue;
                        }
                        followed = true;
                        // a slow model: the 100-point sweep past the rails would run into the time limit, so it gets fewer points
                        // (the three cheap points took `cheap_secs`, loading the model included)
                        if cheap_secs > 0.24 {
                            pts = ((8.0 / (cheap_secs / 3.0)) as usize).clamp(12, 100);
                        }
                        cheap_out = Some(oc);
                    }
                    // the raw text of this model hung or crashed ngspice in the swing sweep (the pool reruns the job on the converted deck): the
                    // sweep stays inside the rails and has fewer points, since the points past a rail are where the input structures stall
                    // (the pool's rerun after a time-limit hit, `job.relax` 3, does the same: whatever hung in the first run was the over-rail
                    // sweep, and a hang kills the worker, so the sweep inside the rails goes first; LTC2058 comes back this way)
                    let inside_first = lvl == 0 && (job.relax >= 3 || job.raw_failed.as_ref().is_some_and(|(r, _, _)| r.contains("did not finish") || r.contains("No answer within") || r.contains("crashed the worker")));
                    let benches = if inside_first {
                        opamp_benches_cm(roles, vp, vn, 1e-3, -0.3, rf, cm, pts.min(40))
                    } else if rf > 0.0 || cm != mid || pts != 100 {
                        opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, rf, cm, pts)
                    } else {
                        benches
                    };
                    let (mut o, mut plots) = if lvl > 0 {
                        // the whole swing sweep at the relax level the follower needed
                        let o = cheap_out.clone().unwrap();
                        let (dk, mode) = if o.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                        match run_at_level(w, dk, conv, &benches[0], name, mode, lvl) {
                            Some(p) => (o, Some(vec![p])),
                            None => continue,
                        }
                    } else {
                        // the first guess gets the whole ladder, but the slow levels (2 and up: a reversed sweep, a capacitance on every
                        // node, then the split sweep) come after the sweep inside the rails below: for the rail-to-rail macros whose output
                        // stage lost its gate capacitance (ADA4000, LTC6085, LTC6268, LTC6406 ... after the VDMOS fix) and the LT fully
                        // differential amplifiers (LTC6404, LTC6403, LTC2058) those levels run into the time limit, a hang is fatal to the
                        // worker, and the retry inside the rails below never got its turn
                        w.max_level = if first_guess && inside_first { u8::MAX } else { 1 };
                        let o = w.run_status(job, lib, deck, conv, &benches[..1], 'X', name, missing.clone());
                        w.max_level = u8::MAX;
                        (o, w.take_plots())
                    };
                    let mut narrow = inside_first;
                    let full_ladder_left = first_guess && !inside_first && lvl == 0 && o.status == "broken" && w.last_fail_kind == "run" && !w.dead;
                    // inside-rail sweeps for this candidate: the first retry and the `!ok` retry below share the list
                    let half = (vp - vn) / 2.0;
                    let overs: Vec<f64> = if half >= 2.0 { vec![-0.3, -(half - 1.5)] } else { vec![-0.2] };
                    let mut tried_overs: Vec<f64> = Vec::new();
                    if o.status == "broken" && w.last_fail_kind == "run" && !w.dead && (first_guess || searched || followed) && lvl == 0 {
                        // driving the input 0.5 V past a rail does not converge for some models (input protection
                        // structures): judge the follower on a sweep that stays inside the rails. The read is
                        // accepted only when it still behaves like a follower at mid-supply: a sweep whose first
                        // point sits 0.3 V above the rail can settle in a wrong operating point (ADA4097 under
                        // load) while the cheap probe read the follower at mid-supply; the narrower sweep
                        // (-(half - 1.5): +-1.5 V) is then tried before giving up on the follower.
                        debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: over-rail swing {} ({}): retrying inside the rails", o.status, w.last_fail_kind));
                        for over in overs.iter().copied() {
                            tried_overs.push(over);
                            let nb = opamp_benches_cm(roles, vp, vn, 1e-3, over, 0.0, cm, pts);
                            w.max_level = 1;
                            let o2 = w.run_status(job, lib, deck, conv, &nb[..1], 'X', name, missing.clone());
                            w.max_level = u8::MAX;
                            let p2 = w.take_plots();
                            if o2.status != "broken" && o2.status != "encrypted" {
                                let ok2 = p2.as_ref().is_some_and(|p| buffer_ok_at(&p[0], cm, vs));
                                debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: inside-rail swing over {over:.2} V: runs ({}) follower {ok2}", o2.status));
                                o = o2;
                                plots = p2;
                                narrow = true;
                                if ok2 {
                                    break;
                                }
                            } else {
                                debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: inside-rail swing over {over:.2} V: {} ({}) {}", o2.status, w.last_fail_kind, crate::parse::shorten(&real_error(&o2.reason), 200)));
                            }
                            if w.dead {
                                break;
                            }
                        }
                    }
                    if full_ladder_left && o.status == "broken" && w.last_fail_kind == "run" && !w.dead {
                        // nothing inside the rails either: the slow levels of the over-rail sweep, as before
                        w.only_levels = vec![2, 5];
                        let o3 = w.run_status(job, lib, deck, conv, &benches[..1], 'X', name, missing.clone());
                        w.only_levels.clear();
                        let p3 = w.take_plots();
                        if o3.status != "broken" && o3.status != "encrypted" {
                            o = o3;
                            plots = p3;
                        }
                    }
                    if o.status == "broken" || o.status == "encrypted" {
                        // a netlist error does not depend on pins or supply; a dead ngspice cannot go on
                        let load_error = w.last_fail_kind != "run" && first_ran.is_none();
                        debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: swing sweep after a follower: {} ({}) {}", o.status, w.last_fail_kind, crate::parse::shorten(&real_error(&o.reason), 400)));
                        if first_broken.is_none() {
                            first_broken = Some(o);
                        }
                        if w.dead {
                            w.hang = Some(hang_key.clone());
                        }
                        if w.dead || load_error || first_broken.as_ref().map(|f| f.status == "encrypted").unwrap_or(false) {
                            gain_exit!();
                            return match first_ran {
                                Some(r) => not_a_buffer(r, &cands, probes, search_complete, pins, first_broken.as_ref()),
                                None => first_broken.unwrap(),
                            };
                        }
                        continue;
                    }
                    let mut ok = plots.as_ref().map(|p| buffer_ok_at(&p[0], cm, vs)).unwrap_or(false);
                    if !ok && !w.dead {
                        // the over-rail sweep is where a rail-to-rail input clamp stalls (ADA4097: the limiter diode's
                        // `vrev` below its limit, a load error in the swing bench): the cheap probe read the follower
                        // at mid-supply, so judge the same follower on a sweep inside the rails before giving up on it.
                        // The over-rail read is an extra: it may fail, it must not remove the fit. Every sweep of
                        // `overs` not already tried above is read here, and only a follower read at mid-supply counts.
                        for over in overs.iter().copied() {
                            if tried_overs.contains(&over) {
                                continue;
                            }
                            tried_overs.push(over);
                            let nb = opamp_benches_cm(roles, vp, vn, 1e-3, over, 0.0, cm, pts);
                            w.max_level = 1;
                            let o2 = w.run_status(job, lib, deck, conv, &nb[..1], 'X', name, missing.clone());
                            w.max_level = u8::MAX;
                            let p2 = w.take_plots();
                            let ok2 = p2.as_ref().is_some_and(|p| buffer_ok_at(&p[0], cm, vs));
                            debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: inside-rail retry over {over:.2} V: {} ({}) follower {ok2}", o2.status, w.last_fail_kind));
                            if o2.status != "broken" && o2.status != "encrypted" && ok2 && !w.dead {
                                o = o2;
                                plots = p2;
                                ok = true;
                                narrow = true;
                                break;
                            }
                            if w.dead {
                                break;
                            }
                        }
                    }
                    if first_ran.is_none() {
                        first_ran = Some(o.clone());
                    }
                    if !ok {
                        continue;
                    }
                    if rf > 0.0 {
                        // current-feedback follower: the swing sweep gives offset, output swing and supply current; the voltage-feedback
                        // open-loop benches and live-view fit do not apply
                        let mut o = o;
                        o.m = opamp_measures_cm(&plots.unwrap(), vp, vn, cm);
                        o.m.insert("vs".into(), vs);
                        o.m.insert("cfa_rf".into(), rf);
                        o.fit = None;
                        o.reason = format!("Current-feedback amplifier: follows with {rf:.0} Ω in the feedback path. No voltage-feedback fit.");
                        return o;
                    }
                    // full benches: open loop first for GBW, then the step sized from it
                    let mode_conv = o.status == "converted";
                    let use_deck = if mode_conv { &conv.deck } else { deck };
                    let mode = if mode_conv { crate::ng::Mode::Native } else { crate::ng::Mode::Ltpsa };
                    // class check: an op-amp's two inputs are a differential pair (open-loop gain from the inverting input equal and opposite
                    // to the one from the non-inverting input); a regulator whose reference pin follows the output is not
                    if lvl == 0 {
                        if let Some((ap, an, false)) = gain::differential_pair(w, use_deck, mode, name, roles, vp, vn, cm) {
                            debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: follows, but the inputs are no differential pair (open-loop gain {ap:.3} from +in, {an:.3} from -in)"));
                            not_diff.get_or_insert_with(|| format!("Not an op-amp: a pin pair follows (supplies {vp}/{vn} V), but the two inputs are no differential pair (open-loop gain {ap:.3} V/V from the non-inverting input, {an:.3} V/V from the inverting one, pins {}).", pins.join(" ")));
                            continue;
                        }
                    }
                    let pre = opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, 0.0, cm, pts);
                    let mut plots_all = plots.unwrap();
                    let mut ok_all = true;
                    // keep the plot slots of `opamp_measures_full` aligned: a failed open-loop / zout bench leaves an
                    // empty plot in its slot instead of shifting the step and the extra benches
                    for b in &pre[1..3] {
                        match run_graded(w, use_deck, conv, b, name, mode, lvl) {
                            Some(p) => plots_all.push(p),
                            None => {
                                ok_all = false;
                                plots_all.push(Plot::default());
                            }
                        }
                    }
                    let mut m = opamp_measures_cm(&plots_all, vp, vn, cm);
                    if narrow {
                        // the swing sweep stopped short of the rails: no output-swing numbers
                        for k in ["vout_max", "vout_min", "headroom"] {
                            m.remove(k);
                        }
                    }
                    let gbw = m.get("gbw").copied().unwrap_or(1e6);
                    let t_step = (20.0 / gbw).clamp(2e-6, 20e-3).max(4.0 / m.get("slew").copied().unwrap_or(1e9));
                    let st = opamp_benches_cm(roles, vp, vn, t_step, 0.5, 0.0, cm, pts);
                    let mut step_ok = false;
                    if ok_all {
                        if let Some(p) = run_graded(w, use_deck, conv, &st[3], name, mode, lvl) {
                            plots_all.push(p);
                            step_ok = true;
                        }
                    }
                    if !step_ok {
                        plots_all.push(Plot::default());
                    }
                    // CMRR and PSRR at 1 kHz and the output current limit. Only for a part that reads as a
                    // voltage-feedback op-amp (a crossing and at least 40 dB of open-loop gain); one plain run each
                    // with a short timeout and no convergence ladder, so a slow model cannot hold the worker (a
                    // missing bench leaves its slot empty and its measurement out of the norm)
                    if ok_all && m.get("gbw").is_some() && m.get("a0_db").is_some_and(|a| *a >= 40.0) {
                        let t_extra = std::time::Instant::now();
                        for b in &st[4..] {
                            let p = if t_extra.elapsed() < std::time::Duration::from_secs(20) && !w.dead {
                                let saved = w.timeout;
                                w.timeout = saved.min(std::time::Duration::from_secs(8));
                                let p = run_one(w, use_deck, b, name, mode);
                                w.timeout = saved;
                                p
                            } else {
                                None
                            };
                            plots_all.push(p.unwrap_or_default());
                        }
                        m = opamp_measures_full(&plots_all, vp, vn, cm);
                        if narrow {
                            for k in ["vout_max", "vout_min", "headroom"] {
                                m.remove(k);
                            }
                        }
                    }
                    let mut o = o;
                    o.m = m.clone();
                    if narrow {
                        o.m.insert("swing_narrow".into(), 1.0);
                    }
                    o.m.insert("vs".into(), vs);
                    if BENCH_RL.get() != 10e3 {
                        o.m.insert("rl".into(), BENCH_RL.get());
                    }
                    if cm != mid {
                        // the follower works with the input biased here, not at mid-supply
                        o.m.insert("input_bias".into(), cm);
                    }
                    if vn == 0.0 {
                        o.m.insert("single_supply".into(), vp);
                    }
                    o.fit = fit_opamp_at(&m, roles, vp, vn, cm, t_step, 0.0);
                    // a header that names the pin roles decides: a fit read on a different pin map must not become an
                    // approx record (LM124/TEMP: output read as a supply, the 65.6 MHz wrong reading); the op-amp family
                    // runs next on the same header and applies the same rule to its stand-in
                    if o.fit.is_some() && !roles_follow_header(&header, pins, roles) {
                        let stated = stated_pin_roles(&header, pins, Class::Opamp).unwrap_or_default();
                        debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: the header states {stated:?}: no behavioural fit"));
                        o.fit = None;
                        o.reason = format!(
                            "opamp-pins: pins not recognised: the header names the pin roles as {stated:?}, the bench used {roles:?}; no behavioural fit"
                        );
                    }
                    // the light load is for a real amplifier that cannot drive 10 kΩ, so it has to measure like one (LT6700-3, a comparator with a reference: a0 34 dB, Iq 12 pA)
                    if o.fit.is_none() && BENCH_RL.get() != 10e3 {
                        debug_log(format!("opamp {name} supplies {vp}/{vn} roles {roles:?}: follows on 1 MΩ, but no fit: no pass"));
                        continue;
                    }
                    if o.fit.is_none() && !o.reason.starts_with("opamp-pins") {
                        o.reason = "Runs and buffers, but the open-loop measurements were incomplete. No behavioural fit.".into();
                    }
                    return o;
                }
            // no follower on the first supply, and the ladder above the subcircuit names one input only (EL2005, MAX497): a closed-loop buffer
            if si == 0 && !w.dead && BENCH_RL.get() == 10e3 {
                let roles = def_line.and_then(|(f, l)| gain::buffer_roles(&header_comments(lib, f, l), pins.len()).or_else(|| gain::buffer_row_roles(&header_comments(lib, f, l), pins.len())));
                if let Some(o) = roles.and_then(|r| gain::buffer_try(w, job, lib, deck, conv, name, &r, pins, missing.clone())) {
                    return o;
                }
            }
            // no follower on the first supply: an instrumentation, current-sense, fixed-gain or power amplifier has no feedback pin to close a
            // unity-gain follower, so its pin orders are tried as a gain stage now (the other supplies of the follower search cost the
            // job its time: INA823 ran into the 150 s limit before it got here)
            if si == 0 && !w.dead && not_diff.is_none() && BENCH_RL.get() == 10e3 {
                if let Some(r) = first_ran.as_ref() {
                    let (dk, mode) = if r.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                    if let Some(h) = gain::gain_try(w, dk, mode, name, &cands, &never_tie, &gain::LEVELS[..2], false, std::time::Instant::now() + std::time::Duration::from_secs(30)) {
                        return gain::gain_outcome(r.clone(), &h, pins);
                    }
                    // pins that say nothing: the supplies and inputs of a gain stage from the quiescent current and the input sweeps (cheaper
                    // than the exhaustive follower search, which would use up the job's time)
                    if !gain_scanned {
                        gain_scanned = true;
                        if let Some(h) = gain::gain_scan(w, dk, mode, name, pins, std::time::Instant::now() + std::time::Duration::from_secs(30)) {
                            return gain::gain_outcome(r.clone(), &h, pins);
                        }
                    }
                }
            }
            // none of the conventional or named pin orders buffers at any supply: find the pins electrically (one search; a power
            // amplifier that needs ±15 V or more is not a part with unknown pins)
            if si + 1 == supplies.len() && !searched && !w.dead {
                searched = true;
                // the single supply is the one level the gain stage has not been tried on yet
                if let Some(r) = first_ran.as_ref().filter(|_| not_diff.is_none()) {
                    let (dk, mode) = if r.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                    if let Some(h) = gain::gain_try(w, dk, mode, name, &cands, &never_tie, &gain::LEVELS[2..], false, std::time::Instant::now() + std::time::Duration::from_secs(30)) {
                        return gain::gain_outcome(r.clone(), &h, pins);
                    }
                }
                let r = role_search_job(w, job, lib, deck, conv, name, pins, class, missing.clone());
                probes = r.probes;
                search_complete = r.complete;
                if !r.found.is_empty() {
                    cands = r.found;
                    continue 'rounds;
                }
            }
            }
            // nothing followed on 10 kΩ: once more on 1 MΩ, the load a micropower part's data sheet states
            if BENCH_RL.get() == 10e3 && first_ran.is_some() && not_diff.is_none() && !w.dead && t_job.elapsed().as_secs() < 90 {
                BENCH_RL.set(1e6);
                debug_log(format!("opamp {name}: nothing follows on 10 kΩ, trying 1 MΩ"));
                continue 'rounds;
            }
            break 'rounds;
            }
            match first_ran {
                Some(o) => {
                    let mut o = not_a_buffer(o, &cands, probes, search_complete, pins, first_broken.as_ref());
                    if let Some(msg) = not_diff {
                        o.reason = msg;
                    }
                    o
                }
                None => first_broken.unwrap_or_else(|| Outcome::broken(job, "No bench ran.", "")),
            }
        }
        Class::Comparator => {
            // the raw text of many TI comparators never converges in the threshold sweep: once the converted deck has run, the
            // job's later benches go to it directly
            w.skip_failed_raw = true;
            // single 5 V, split ±5 V, single 12 V, single 3.3 V and 1.8 V
            const SUPPLIES: [(f64, f64); 5] = [(5.0, 0.0), (5.0, -5.0), (12.0, 0.0), (3.3, 0.0), (1.8, 0.0)];
            let mut first_ran: Option<Outcome> = None;
            let mut first_broken: Option<Outcome> = None;
            let mut tries = 0usize;
            let mut probes = 0usize;
            let mut search_complete = false;
            let mut searched = false;
            'rounds: loop {
            'sup: for (si, (vp, vn)) in SUPPLIES.into_iter().enumerate() {
                for roles in &cands {
                    let benches = comparator_benches_at(roles, vp, vn);
                    let first_guess = tries == 0;
                    tries += 1;
                    // the coarse sweep's result when it switches cleanly
                    #[allow(unused_assignments)]
                    let mut cheap_pass: Option<(Outcome, BTreeMap<String, f64>)> = None;
                    // coarse threshold sweep first (26 points instead of 500): wrong pin orders cost little
                    {
                        let mut cheap = benches[..1].to_vec();
                        if let Ana::Dc { start, stop, step, .. } = &mut cheap[0].ana {
                            *step = if comparator_kind(roles) == CompKind::Single { (*stop - *start) / 125.0 } else { 0.04 };
                        }
                        w.max_level = if first_guess { u8::MAX } else { 1 };
                        // the 26-point sweep of a model that works takes milliseconds (LM311 9 ms): a raw text that has not finished
                        // in 8 s is one ngspice never converges on (TLV9042 held the worker 35 s before the converted deck ran in 1.4 s)
                        let saved_timeout = w.timeout;
                        w.timeout = saved_timeout.min(std::time::Duration::from_secs(8));
                        let oc = w.run_status(job, lib, deck, conv, &cheap, 'X', name, missing.clone());
                        w.timeout = saved_timeout;
                        w.max_level = u8::MAX;
                        let pc = w.take_plots();
                        if oc.status == "broken" || oc.status == "encrypted" {
                            let load_error = w.last_fail_kind != "run";
                            if first_broken.is_none() {
                                first_broken = Some(oc);
                            }
                            if w.dead || load_error || first_broken.as_ref().map(|f| f.status == "encrypted").unwrap_or(false) {
                                break 'sup;
                            }
                            continue;
                        }
                        let mc = pc.as_ref().map(|p| comparator_measures_for(p, roles)).unwrap_or_default();
                        if first_ran.is_none() {
                            let mut f = oc.clone();
                            f.m = mc.clone();
                            first_ran = Some(f);
                        }
                        if !comparator_ok_roles(&mc, vp, vn, roles) {
                            continue;
                        }
                        cheap_pass = Some((oc, mc));
                    }
                    w.max_level = if first_guess { u8::MAX } else { 1 };
                    // the threshold sweep and the step; the output-drive bench (index 2) runs on its own below so a
                    // model that cannot be pulled 2 V above V+ keeps its fit
                    let o = w.run_status(job, lib, deck, conv, &benches[..2], 'X', name, missing.clone());
                    w.max_level = u8::MAX;
                    let plots = w.take_plots();
                    if o.status == "broken" || o.status == "encrypted" {
                        let load_error = w.last_fail_kind != "run";
                        // the fine sweep or the step bench does not converge although the coarse sweep switches cleanly (MAX903: the
                        // latch's feedback): the threshold, levels and supply current are known, the timing is not
                        if let (Some((co, cm)), true) = (cheap_pass.take(), o.status == "broken" && w.last_fail_kind == "run" && !w.dead) {
                            let mut r = co;
                            r.m = cm;
                            r.m.insert("vp".into(), vp);
                            if vn != 0.0 {
                                r.m.insert("vn".into(), vn);
                            }
                            r.reason = format!("Switches cleanly on a coarse threshold sweep at {vp}/{vn} V. The fine sweep or step bench did not converge, so no propagation delay and no live-view fit.");
                            r.fit = None;
                            return r;
                        }
                        if first_broken.is_none() {
                            first_broken = Some(o);
                        }
                        if w.dead || load_error || first_broken.as_ref().map(|f| f.status == "encrypted").unwrap_or(false) {
                            break 'sup;
                        }
                        continue;
                    }
                    let mut plots = plots.unwrap_or_default();
                    let m = comparator_measures_for(&plots, roles);
                    if first_ran.is_none() {
                        let mut f = o.clone();
                        f.m = m.clone();
                        first_ran = Some(f);
                    }
                    if comparator_ok_roles(&m, vp, vn, roles) {
                        // Output-drive bench (optional): the output pulled up 2 V above V+ with the input high; an
                        // open-drain / open-collector output follows the pull-up, a push-pull output stays at V+.
                        // It runs only for a pin order that switches cleanly: a wrong order must not cost the worker
                        // (a model that hangs on the raised pull-up kills ngspice before the right order is tried),
                        // and a bench that fails or times out leaves only the open-drain figure out, never the fit.
                        if !w.dead {
                            let saved = w.timeout;
                            w.timeout = saved.min(std::time::Duration::from_secs(10));
                            let oo = w.run_status(job, lib, deck, conv, &benches[2..], 'X', name, missing.clone());
                            w.timeout = saved;
                            let po = w.take_plots();
                            if oo.status != "broken" && oo.status != "encrypted" {
                                if let Some(p) = po {
                                    plots.extend(p);
                                } else {
                                    plots.push(Plot::default());
                                }
                            } else {
                                plots.push(Plot::default());
                            }
                        } else {
                            plots.push(Plot::default());
                        }
                        let m = comparator_measures_for(&plots, roles);
                        let mut o = o;
                        o.m = m.clone();
                        o.m.insert("vp".into(), vp);
                        if vn != 0.0 {
                            o.m.insert("vn".into(), vn);
                        }
                        // the live comparator is fitted on a two-input part with a single output, at the supply the
                        // model switches at (the output levels, delay and supply current are measured there)
                        if comparator_kind(roles) != CompKind::Normal {
                            o.reason = match comparator_kind(roles) {
                                CompKind::Single => format!("Single-input comparator with an internal reference (switches at {:.3} V of a {}..{} V sweep at {vp}/{vn} V). No live-view fit.", m.get("vth").copied().unwrap_or(0.0), comparator_sweep_range(vp, vn).0, comparator_sweep_range(vp, vn).1),
                                _ => format!("Differential output pair judged on the difference (levels {:.2} / {:.2} V at {vp}/{vn} V). No live-view fit.", m.get("vol").copied().unwrap_or(0.0), m.get("voh").copied().unwrap_or(0.0)),
                            };
                        } else {
                            o.fit = fit_comparator_at(&m, roles, vp, vn);
                        }
                        return o;
                    }
                }
            if si + 1 == SUPPLIES.len() && !searched && !w.dead {
                searched = true;
                let r = role_search_job(w, job, lib, deck, conv, name, pins, class, missing.clone());
                probes = r.probes;
                search_complete = r.complete;
                if !r.found.is_empty() {
                    cands = r.found;
                    continue 'rounds;
                }
            }
            }
            break 'rounds;
            }
            match first_ran {
                Some(mut o) => {
                    let searched = if probes > 0 { format!(", plus {probes} electrical probes of supply and signal pins{}", if search_complete { "" } else { " (stopped at the time limit)" }) } else { String::new() };
                    o.reason = format!(
                        "Runs ({}), but no pin order tried switches cleanly at the reference with a 10 kΩ pull-up (5 V, ±5 V, 12 V, 3.3 V, 1.8 V supplies{searched}, pins {}).{}",
                        o.status,
                        pins.join(" "),
                        first_broken.as_ref().map(|b| format!(" Other benches failed: {}", crate::parse::shorten(&b.reason, 200))).unwrap_or_default()
                    );
                    o.status = "broken".into();
                    o.fit = None;
                    // a bench that crashed ngspice on the raw text: the pool reruns the job on the converted deck alone
                    o.retry = first_broken.as_ref().map(|b| b.retry).unwrap_or(false);
                    o
                }
                None => first_broken.unwrap_or_else(|| Outcome::broken(job, "No bench ran.", "")),
            }
        }
        Class::Regulator => {
            let mut first_ran: Option<Outcome> = None;
            let mut first_broken: Option<Outcome> = None;
            // the voltage in the name (LT1086-5, LM2596-3.3) holds for fixed parts even when a pin is called ADJ (the ground reference of
            // the 3-terminal LT108x / LT1117 parts); an adjustable part has no voltage in its name
            // (not for the adjustable families: LM337-2 is a model revision, not 2 V)
            let vnom = if adjustable_family(name) || adjustable_family(&job.mpn) { None } else { nominal_vout(name).or(nominal_vout(&job.mpn)) };
            // a fixed-voltage part that shares its symbol with the adjustable one (LT1580-2.5: `adj gnd sense out POWER CONTROL`, the adjust pin
            // is the tap of an internal divider): the same order with the adjust pin left open follows the named one
            if vnom.is_some() {
                if let Some(c0) = cands.first().filter(|c| c.contains(&"adj") && c.contains(&"gnd")) {
                    let twin: Vec<&'static str> = c0.iter().map(|r| if *r == "adj" { "float" } else { *r }).collect();
                    cands.insert(1, twin);
                }
            }
            let mut tries = 0usize;
            // a switching regulator or controller (SIMPLE SWITCHER, TPS5x / TPS6x, MC3406x, UC384x, ...) needs an inductor, a
            // diode and a feedback network that the DC bench does not have, and its transient models take minutes over a
            // 300-point sweep: its verdict is whether it runs, from one operating point
            if switching_part(&job.mpn, name, eff_pins) {
                let mut b = regulator_benches_div(&cands[0], 12.0, 8.0, REG_DIV_LM317).remove(0);
                b.name = "op".into();
                b.ana = Ana::Op;
                let t_sw = std::time::Instant::now();
                // the pin order above is a guess when the part has no output pin (TPS54313: PH, RT, PGND were taken for in, gnd, out and
                // the real VIN pin hung on 1 MΩ): the pins wired by their names, the switch node as the output. A first run keeps the
                // guess first (the 600 parts that pass with it are not touched) and wires by name when that fails; the rerun after a
                // hang (the guess held ngspice for the whole time limit: LM21212, LM2854, LM5118, NCP101x) starts with the names.
                let mut b2 = None;
                if let Some(sr) = switching_roles(eff_pins).filter(|sr| *sr != cands[0]) {
                    let mut bb = regulator_benches_div(&sr, 12.0, 8.0, REG_DIV_LM317).remove(0);
                    bb.name = "op".into();
                    bb.ana = Ana::Op;
                    b2 = Some(bb);
                }
                let by_name_first = b2.is_some() && (job.raw_failed.is_some() || job.relax > 0);
                let powered = job.raw_failed.is_some() || job.relax > 0;
                let mut o = if by_name_first {
                    switching_try(w, job, lib, deck, conv, name, &missing, b2.as_ref().unwrap(), " (pins wired by name)", t_sw, powered)
                } else {
                    switching_try(w, job, lib, deck, conv, name, &missing, &b, "", t_sw, powered)
                };
                if o.status == "broken" && !w.dead && w.last_fail_kind == "run" {
                    let (other, tag) = if by_name_first { (Some(&b), "") } else { (b2.as_ref(), " (pins wired by name)") };
                    if let Some(other) = other {
                        let o2 = switching_try(w, job, lib, deck, conv, name, &missing, other, tag, t_sw, powered);
                        if o2.status == "works" || o2.status == "converted" {
                            o = o2;
                        }
                    }
                }
                // the rerun after a hang that finds no start either (LM5118: "singular matrix" in the operating point and in the
                // start-up transient): the line sweep after it only hangs or crashes ngspice once more (LM5118 -1073741819) and ends
                // with the same verdict
                if powered && o.status == "broken" {
                    return o;
                }
                if o.status == "works" || o.status == "converted" {
                    let mut o = o;
                    o.reason = "Switching regulator or controller: it runs (operating point). The inductor, diode and feedback parts are external, so the DC bench cannot show it regulating. No live-view fit.".into();
                    o.fit = None;
                    return o;
                }
            }
            // attempts (sweep end, pin order, adjust divider): positive regulators first, then the same orders with a
            // negative input (LM337, 79xx). A pass that finds the output following the input queues a 40 V sweep for that
            // order (15, 18, 24 V parts cannot regulate under a 15 V input), and an adjustable order that holds a flat output
            // below 0.9 V with the LM317 divider (a 0.5-1.25 V feedback reference, TLV759 / LP5912 style) queues the 4x divider.
            let mut retried_hv = false;
            // the pool kills a job after 150 s: the extra passes only start while there is time for them
            let t_start = std::time::Instant::now();
            // pass 0 runs the vendor text; pass 1, only when pass 0 ran it ("works") without finding a regulating order, runs
            // the converted ngspice-native deck: ngspice's PSpice IF() smoothing and denormal noise at `V(x) > 0` break
            // some TI transient models that the converted (crisp ternary) deck runs correctly
            'passes: for pass in 0..2 {
            if pass == 1 && !(first_ran.as_ref().map(|f| f.status == "works").unwrap_or(false) && !w.dead && conv.unsupported().is_none() && !conv.rules.is_empty() && t_start.elapsed() < std::time::Duration::from_secs(70)) {
                break;
            }
            let mut queue: Vec<(f64, usize, (f64, f64))> = vec![];
            // the best pin order (the names, the header) with both signs of input first: a negative regulator (79xx) named
            // `Input Output Ground` is no longer judged after every wrong order of the positive sweep (one of them ends the
            // job when it crashes ngspice)
            for vmax in [15.0, -15.0] {
                queue.push((vmax, 0, REG_DIV_LM317));
            }
            for vmax in [15.0, -15.0] {
                for ci in 1..cands.len() {
                    queue.push((vmax, ci, REG_DIV_LM317));
                }
            }
            let (mut qi, mut hv_retries, mut fb_retries) = (0usize, 0usize, 0usize);
            let mut skip_sign: Option<f64> = None;
            while qi < queue.len() {
                let (vmax, ci, div) = queue[qi];
                qi += 1;
                if skip_sign == Some(vmax.signum()) {
                    continue;
                }
                let roles = &cands[ci];
                let benches = regulator_benches_div(roles, vmax, 8.0 * vmax.signum(), div);
                let (mut o, plots) = if pass == 0 {
                    w.max_level = if tries == 0 { u8::MAX } else { 1 };
                    tries += 1;
                    let o = w.run_status(job, lib, deck, conv, &benches[..1], 'X', name, missing.clone());
                    w.max_level = u8::MAX;
                    let plots = w.take_plots();
                    (o, plots)
                } else {
                    match run_one(w, &conv.deck, &benches[0], name, crate::ng::Mode::Native) {
                        Some(p) => (Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "converted".into(), rules: conv.rules.keys().cloned().collect(), ..Default::default() }, Some(vec![p])),
                        None => continue,
                    }
                };
                // the sweep itself fails on the named pin order (LT3020: a `.dc` from 0 V through its SCHMITT / AND A-devices): the
                // converted deck as operating points (below) before the next order
                let mut rescued: Option<Plot> = None;
                if o.status == "broken" && ci == 0 && !w.dead && w.last_fail_kind == "run" && conv.unsupported().is_none() && !conv.rules.is_empty() {
                    if let Some(p) = stepped_op_plot(w, &conv.deck, &benches[0], name, crate::ng::Mode::Native, t_start + std::time::Duration::from_secs(100)) {
                        if p.get("v(bsout)").is_some_and(|v| v.iter().any(|y| y.abs() > 0.3)) {
                            o = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "converted".into(), rules: conv.rules.keys().cloned().collect(), ..Default::default() };
                            rescued = Some(p);
                        }
                    }
                }
                if o.status == "broken" || o.status == "encrypted" {
                    let load_error = w.last_fail_kind != "run";
                    if first_broken.is_none() {
                        first_broken = Some(o);
                    }
                    if w.dead || load_error || first_broken.as_ref().map(|f| f.status == "encrypted").unwrap_or(false) {
                        skip_sign = Some(vmax.signum());
                        if w.dead || first_ran.is_none() {
                            break;
                        }
                    }
                    continue;
                }
                let mut plots = plots.unwrap_or_default();
                let mut stepped = false;
                if let Some(p) = rescued {
                    debug_log(format!("regulator {name} roles {roles:?} vmax {vmax}: sweep failed, stepped operating points used"));
                    plots = vec![p];
                    stepped = true;
                }
                // the named pin order reads 0 V along the whole sweep: the same sweep as operating points (A-device LDO models
                // latch off along `.dc`)
                let dead = |plots: &Vec<Plot>| plots.first().and_then(|p| p.get("v(bsout)")).is_some_and(|v| !v.is_empty() && v.iter().all(|y| y.abs() < 0.05));
                // first the same sweep on the converted deck (one run): its rewrites can be what turns the part on (NCP511's
                // bare start-up PULSE gets its settled DC value there), and stepped operating points on the raw text used up the
                // time the converted pass needs
                if !stepped && ci == 0 && !w.dead && o.status == "works" && conv.unsupported().is_none() && !conv.rules.is_empty() && dead(&plots) {
                    if let Some(p) = run_one(w, &conv.deck, &benches[0], name, crate::ng::Mode::Native) {
                        if p.get("v(bsout)").is_some_and(|v| v.iter().any(|y| y.abs() > 0.3)) {
                            debug_log(format!("regulator {name} roles {roles:?} vmax {vmax}: dead raw sweep, the converted deck runs"));
                            plots = vec![p];
                            o = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "converted".into(), rules: conv.rules.keys().cloned().collect(), ..Default::default() };
                        }
                    }
                }
                if !stepped && ci == 0 && !w.dead && dead(&plots) {
                    let (d, md) = if o.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
                    if let Some(p) = stepped_op_plot(w, d, &benches[0], name, md, t_start + std::time::Duration::from_secs(100)) {
                        if p.get("v(bsout)").is_some_and(|v| v.iter().any(|y| y.abs() > 0.3)) {
                            debug_log(format!("regulator {name} roles {roles:?} vmax {vmax}: dead sweep, stepped operating points used"));
                            plots = vec![p];
                            stepped = true;
                        }
                    }
                }
                // the sweep ends following the input with no flat stretch (a rated-10-V LDO model latched by the `.dc` from 0 V, LT3020 ADJ): the
                // converted deck as single operating points, kept when they hold a flat stretch
                if !stepped && ci == 0 && vmax > 0.0 && !w.dead && regulator_sweep_has_no_plateau(&plots) && conv.unsupported().is_none() && !conv.rules.is_empty() && t_start.elapsed() < std::time::Duration::from_secs(60) {
                    if let Some(p) = stepped_op_plot(w, &conv.deck, &benches[0], name, crate::ng::Mode::Native, t_start + std::time::Duration::from_secs(100)) {
                        if regulator_plateau_above(&p, 0.15).is_some_and(|(_, _, a, b)| b - a >= 3.0) {
                            debug_log(format!("regulator {name} roles {roles:?} vmax {vmax}: the sweep follows the input, stepped operating points of the converted deck used"));
                            plots = vec![p];
                            stepped = true;
                            o = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "converted".into(), rules: conv.rules.keys().cloned().collect(), ..Default::default() };
                        }
                    }
                }
                if vmax < 0.0 {
                    plots.iter_mut().for_each(negate_plot);
                }
                let mut m = regulator_measures(&plots);
                if first_ran.is_none() {
                    let mut f = o.clone();
                    f.m = m.clone();
                    first_ran = Some(f);
                }
                let vout = m.get("vout").copied().unwrap_or(0.0);
                let near_nom = vnom.map(|v| (vout - v).abs() <= 0.1 * v).unwrap_or(true);
                let flat = m.get("line_reg").map(|l| *l < 0.05).unwrap_or(false);
                // 0.9 V minimum: a diode / transistor clamp through the 500 Ω load also gives a flat 0.5-0.7 V; the top
                // limit is the sweep end less a volt (a pass-through reads the input less a drop)
                // A flat 0.45-0.9 V output also passes when it reaches 98 % of its value with 0.25-2 V of headroom: an
                // ultra-low-voltage LDO (TLV705075 0.75 V, TLV755 0.7 V). A diode clamp reaches its voltage with no
                // headroom, or (behind a series resistor) only at several volts of input.
                let low_ldo = !roles.contains(&"adj") && vout > 0.45 && vout <= 0.9 && m.get("vdo").map(|d| (0.25..=2.0).contains(d)).unwrap_or(false);
                let reg_ok = (vout > 0.9 || low_ldo) && vout < vmax.abs() - 1.0 && flat && near_nom;
                debug_log(format!("regulator {name} pass {pass} roles {roles:?} vmax {vmax} div {div:?}: vout {vout:.3} line_reg {:?} vdo {:?} flat {flat} near_nom {near_nom} (nominal {vnom:?}) reg_ok {reg_ok}", m.get("line_reg"), m.get("vdo")));
                // the output follows the input above the part's rating (LT3020 / LT3008 LTspice models, as in LTspice): a flat
                // stretch of 2 V at the nominal (3 V without one) starting within 3 V of the output regulates there
                let plateau = if reg_ok || !(regulator_tracks_input(&plots) || regulator_collapses_at_top(&plots)) {
                    None
                } else {
                    plots.first().and_then(regulator_plateau).filter(|&(lvl, _, a, b)| {
                        let need = if vnom.is_some() { 2.0 } else { 3.0 };
                        b - a >= need && lvl > 0.9 && a < lvl + 3.0 && vnom.map(|v| (lvl - v).abs() <= 0.05 * v).unwrap_or(true)
                    })
                };
                // the plateau's numbers replace the sweep-end ones (again after the load bench re-measures)
                let mut plateau_m: Vec<(&str, f64)> = vec![];
                if let Some((lvl, slope, _, b)) = plateau {
                    debug_log(format!("regulator {name} roles {roles:?}: plateau {lvl:.3} V up to {b:.2} V input, slope {slope:.4}"));
                    plateau_m = vec![("vout", lvl), ("line_reg", slope), ("vin_flat_max", b)];
                    if let Some(vin_reg) = plots.first().and_then(|p| p.get("v(bsout)").and_then(|vo| x_at(&p.x, vo, 0.98 * lvl))) {
                        plateau_m.push(("vdo", vin_reg - lvl));
                    }
                }
                for (k, v) in &plateau_m {
                    m.insert(k.to_string(), *v);
                }
                let vout = plateau.map(|p| p.0).unwrap_or(vout);
                if !reg_ok && plateau.is_none() {
                    // an adjustable order that holds a flat 0.15-0.9 V stretch of 3 V or more (LT3020 ADJ: a 0.2 V reference behind
                    // the 4x divider, 0.8 V, and the model rated 10 V lets the output follow the input above it) is read again with a
                    // divider that puts the stretch near 2 V, above the 0.9 V clamp limit
                    let low = if roles.contains(&"adj") && !flat && div.1 > 0.0 && fb_retries < 4 {
                        plots.first().and_then(|p| regulator_plateau_above(p, 0.15)).filter(|&(lvl, _, a, b)| lvl > 0.15 && lvl <= 0.9 && b - a >= 3.0 && a < lvl + 3.0)
                    } else {
                        None
                    };
                    if let Some((lvl, _, _, _)) = low {
                        let reff = lvl / (1.0 + div.0 / div.1);
                        let top = ((2.0 / reff - 1.0) * 1000.0).round().max(1000.0);
                        debug_log(format!("regulator {name} roles {roles:?}: flat {lvl:.3} V stretch below the 0.9 V limit, divider {top} / 1000 queued"));
                        fb_retries += 1;
                        queue.insert(qi, (vmax, ci, (top, 1000.0)));
                        continue;
                    }
                    if vmax.abs() < 30.0 && hv_retries < 4 && (regulator_tracks_input(&plots) || vout > 0.6 * vmax.abs()) {
                        hv_retries += 1;
                        retried_hv = true;
                        queue.insert(qi, (vmax.signum() * 40.0, ci, div));
                    } else if div == REG_DIV_LM317 && fb_retries < 4 && roles.contains(&"adj") && flat && vout > 0.15 && vout <= 0.9 {
                        fb_retries += 1;
                        queue.insert(qi, (vmax, ci, REG_DIV_FB));
                    }
                    continue;
                }
                let mode_conv = o.status == "converted";
                let use_deck = if mode_conv { &conv.deck } else { deck };
                let mode = if mode_conv { crate::ng::Mode::Native } else { crate::ng::Mode::Ltpsa };
                // an output above 60 % of the sweep end is mostly measured in its own drop-out ramp (LT1084-12 read 11.05 V under
                // a 15 V sweep): measure it again under 40 V
                let (mut vmax, mut vout) = (vmax, vout);
                if vmax.abs() < 30.0 && vout > 0.6 * vmax.abs() && plateau.is_none() && !stepped {
                    let hb =regulator_benches_div(roles, 40.0 * vmax.signum(), 8.0 * vmax.signum(), div);
                    if let Some(mut p) = run_one(w, use_deck, &hb[0], name, mode) {
                        if vmax < 0.0 {
                            negate_plot(&mut p);
                        }
                        let mut pl = vec![p];
                        let m2 = regulator_measures(&pl);
                        if let (Some(v2), true) = (m2.get("vout").copied(), m2.get("line_reg").map(|l| *l < 0.05).unwrap_or(false)) {
                            if v2 >= vout && vnom.map(|v| (v2 - v).abs() <= 0.1 * v).unwrap_or(true) {
                                plots = std::mem::take(&mut pl);
                                m = m2;
                                vmax = 40.0 * vmax.signum();
                                vout = v2;
                            }
                        }
                    }
                }
                // the load bench input stays inside a plateau (above it the output follows the input)
                let vin_load = plateau.map(|p| (vout + 3.0).min(p.3 - 0.3)).unwrap_or((vout + 3.0).min(vmax.abs()));
                let lb = regulator_benches_div(roles, vmax, vin_load * vmax.signum(), div);
                if let Some(mut p) = run_one(w, use_deck, &lb[1], name, mode) {
                    if vmax < 0.0 {
                        negate_plot(&mut p);
                    }
                    plots.push(p);
                    m = regulator_measures(&plots);
                    for (k, v) in &plateau_m {
                        m.insert(k.to_string(), *v);
                    }
                }
                // and it holds the output under load: below 10 Ω from 0 to 100 mA (a clamp or a resistive
                // path measures kΩ)
                debug_log(format!("regulator {name} roles {roles:?}: load bench rout {:?} vout {:?}", m.get("rout"), m.get("vout")));
                if !m.get("rout").map(|r| *r < 10.0).unwrap_or(false) {
                    // holds its output up to 10 mA and limits below 100 mA: a low-current LDO, its load regulation is the 10 mA one
                    match m.get("rout10").copied() {
                        Some(r10) if r10 < 10.0 => {
                            m.insert("rout".into(), r10);
                            m.insert("ilim_below_100m".into(), 1.0);
                        }
                        _ => continue,
                    }
                }
                let mut o = o;
                o.m = m.clone();
                if let Some(v) = vnom {
                    o.m.insert("vnom".into(), v);
                }
                if vmax < 0.0 {
                    o.m.insert("negative".into(), 1.0);
                    // the live regulator is positive-only
                    o.reason = "Negative regulator: regulates in the bench (values as magnitudes). No live-view fit.".into();
                } else if switching_part(&job.mpn, name, eff_pins) {
                    // 0.8.1: a switcher whose DC bench happened to settle (TPS61178 boost, LM5122 controller, NCP12xx) got the fit of a linear
                    // regulator (`reg` / `ldo`, vset 1.14 V for a boost converter): the live view then showed an LDO. It has no live-view fit
                    // and Simulate runs the vendor model, as every other switcher.
                    o.reason = "A switching regulator or controller: no live-view fit (a linear-regulator fit would be wrong), Simulate runs the vendor model.".into();
                } else {
                    o.fit = fit_regulator_at(&m, roles, vmax);
                }
                if pass == 1 {
                    o.reason = format!("{} Regulates in the converted ngspice-native deck only: ngspice's PSpice IF() smoothing keeps the raw vendor text from regulating.", o.reason).trim().to_string();
                }
                return o;
            }
            if w.dead || first_ran.is_none() {
                break 'passes;
            }
            }
            match first_ran {
                Some(mut o) => {
                    // it runs, but does not regulate in any pin order: not a pass
                    let what = if switching_part(&job.mpn, name, eff_pins) {
                        "a switching regulator or controller needs its inductor, diode and feedback parts. The DC bench cannot show it regulating"
                    } else {
                        "no pin order tried regulates"
                    };
                    let nom = vnom.map(|v| format!(", expected about {v} V from the part name")).unwrap_or_default();
                    let sweep = if retried_hv { "0 to ±15 V input, then to ±40 V where the output followed the input" } else { "0 to ±15 V input" };
                    let sym = if sym_pins.is_some() { format!(" (LTspice symbol pins {})", eff_pins.join(" ")) } else { String::new() };
                    // a switcher's DC output is whatever the unloaded switch node settles to (TPS54010_AVG 4.8 MV, TPS54336_AVG -2e10 V):
                    // no meaningful Vout, so none is stored (it showed in the library as the part's output voltage)
                    let switching = switching_part(&job.mpn, name, eff_pins);
                    let measured = if switching { "no meaningful Vout: the output of a switcher is its switch node".to_string() } else { o.m.get("vout").map(|v| format!("measured Vout {v:.3} V")).unwrap_or_else(|| "measured no output".into()) };
                    o.reason = format!("Runs ({}), but {what} (500 Ω load, {sweep}{nom}, pins {}{sym}, {measured}).", o.status, pins.join(" "));
                    if switching {
                        o.m.clear();
                    }
                    // a switching regulator / controller runs but cannot regulate without its inductor, diode and
                    // feedback network: that is the DC bench's limit, not a broken model (owner: nothing that works is
                    // retired). It keeps its run status, without a live-view fit.
                    if !switching_part(&job.mpn, name, eff_pins) {
                        o.status = "broken".into();
                    }
                    o.fit = None;
                    o
                }
                None => first_broken.unwrap_or_else(|| Outcome::broken(job, "No bench ran.", "")),
            }
        }
        Class::Reference => {
            let mut first: Option<Outcome> = None;
            // a pin order that gave a flat voltage in range, but not the one the part name says (voltage read, voltage named)
            let mut name_mismatch: Option<(f64, f64)> = None;
            for roles in &cands {
                let shunt = roles.contains(&"k");
                // 15 V sweep; a series reference that needs 12.5 V or more to regulate (AD584, AD587, REF102) is read again on a 30 V sweep
                // before the next pin order is tried (a wrong order can look flat at a fraction of a volt)
                let mut marginal: Option<Outcome> = None;
                for vmax in [15.0, 30.0] {
                    if vmax > 15.0 && shunt {
                        break;
                    }
                    let benches = reference_benches_to(roles, vmax);
                    let o = w.run_status(job, lib, deck, conv, &benches, 'X', name, missing.clone());
                    let plots = w.take_plots();
                    if o.status == "broken" || o.status == "encrypted" {
                        if first.is_none() {
                            return o;
                        }
                        break;
                    }
                    let m = plots.as_ref().map(|p| reference_measures_to(p, shunt, vmax)).unwrap_or_default();
                    if first.is_none() {
                        let mut f = o.clone();
                        f.m = m.clone();
                        first = Some(f);
                    }
                    let v = m.get("vref").copied().unwrap_or(0.0);
                    // a reference holds its voltage: shunt dynamic resistance below 100 Ω, series line
                    // regulation below 5 % per volt (a resistor or a pass-through is no reference)
                    let flat = if shunt { m.get("rout").map(|r| *r < 100.0).unwrap_or(false) } else { m.get("line_reg").map(|l| *l < 0.05).unwrap_or(false) };
                    // 0.3-0.5 V only for a part with a feedback pin (LT6650: 0.4 V)
                    let in_range = (v > 0.5 || (v > 0.3 && roles.contains(&"ref") && !shunt)) && v < 12.0;
                    // the name says the voltage (LT1004-2.5, REF3225, LM4040D20): a flat 0.8 V from a model that should give 2.5 V is a
                    // converted or fitted model that lost its reference, not a pass
                    let nom = reference_nominal(name).or_else(|| reference_nominal(&job.mpn));
                    let name_ok = nom.map(|n| (v - n).abs() <= (0.06 * n).max(0.05)).unwrap_or(true);
                    if let Some(n) = nom {
                        if !name_ok && in_range && flat {
                            debug_log(format!("reference {name} roles {roles:?}: reads {v:.3} V, the name says {n} V"));
                            name_mismatch = Some((v, n));
                        }
                    }
                    if in_range && flat && name_ok {
                        // an output still rising 2 % per volt over the top third of the 15 V sweep is in drop-out (AD587: 6.5 V of 10 V):
                        // the 30 V sweep decides, and this reading stands only when that finds nothing better
                        if vmax <= 15.0 && !shunt && m.get("line_reg").map(|l| *l >= 0.02).unwrap_or(false) {
                            let mut mo = o.clone();
                            mo.m = m.clone();
                            mo.fit = fit_reference(&m, roles);
                            marginal = Some(mo);
                            continue;
                        }
                        let mut o = o;
                        o.m = m.clone();
                        if vmax > 15.0 {
                            // the live part is benched on the 15 V sweep: its numbers are the 30 V ones
                            o.reason = format!("Regulates from about {:.1} V up (benched on a 30 V sweep). No live-view fit.", m.get("vin_min").copied().unwrap_or(vmax * 2.0 / 3.0));
                        } else {
                            o.fit = fit_reference(&m, roles);
                        }
                        return o;
                    }
                    // not flat but a plausible voltage still rising at the end of the sweep: drop-out, try the longer sweep
                    if !(vmax <= 15.0 && !shunt && v > 0.5 && v < 12.0) {
                        break;
                    }
                }
                if let Some(o) = marginal {
                    return o;
                }
                if w.dead {
                    break;
                }
            }
            let mut o = first.unwrap();
            o.reason = match name_mismatch {
                Some((v, n)) => format!("Runs ({}), but regulates at {v:.3} V in every pin order while the part name says {n} V (shunt from 2.2 kΩ, series into 10 kΩ, pins {}).", o.status, pins.join(" ")),
                None => format!("Runs ({}), but no pin order tried gives a reference voltage of 0.3-12 V (shunt from 2.2 kΩ, series into 10 kΩ, pins {}).", o.status, pins.join(" ")),
            };
            o.status = "broken".into();
            o.fit = None;
            o
        }
        _ => unreachable!(),
    }
}

/// The time-limit sentence at the end of a long failure text ("ngspice did not finish within 20 s."), which `shorten` would cut off:
/// the pool reads it (`pool::relax_rerun`) to run the job once more in a fresh worker at a coarse relax level.
fn timeout_tail(reason: &str) -> String {
    let key = "did not finish within";
    match reason.find(key) {
        Some(at) if !crate::parse::shorten(reason, 160).contains(key) => {
            let rest = &reason[at..];
            let end = rest.find(". ").map(|e| e + 1).unwrap_or(rest.len());
            format!(" ... ngspice {}", rest[..end].trim_end())
        }
        _ => String::new(),
    }
}

/// It runs, but is no unity-gain follower in any pin order and supply: not a pass.
fn not_a_buffer(mut o: Outcome, cands: &[Vec<&'static str>], probes: usize, complete: bool, pins: &[String], other: Option<&Outcome>) -> Outcome {
    let searched = if probes > 0 { format!(" and {probes} electrical probes of supply and signal pins{}", if complete { "" } else { " (stopped at the time limit)" }) } else { String::new() };
    o.reason = format!(
        "Runs ({}), but no pin order tried makes a unity-gain buffer (tried {} orders{searched} at ±5/±15/±2.5/±0.9/±40 V and 0-5 V, pins {}).{}",
        o.status,
        cands.len(),
        pins.join(" "),
        other.map(|b| format!(" Other orders failed: {}{}", crate::parse::shorten(&b.reason, 160), timeout_tail(&b.reason))).unwrap_or_default()
    );
    o.status = "broken".into();
    o.fit = None;
    o.m.clear();
    // a bench that crashed ngspice on the raw text: the pool reruns the job on the converted deck alone
    o.retry = other.map(|b| b.retry).unwrap_or(false);
    o
}

/// One bench at relax level `level` of `bench::relaxed` (gmin / rshunt / gear, a reversed sweep) outside the worker's own retry
/// ladder, which only steps up when a run fails: for a model that runs but settles in a wrong operating point.
fn run_at_level(w: &mut Worker, deck: &Deck, conv: &Converted, b: &Bench, name: &str, mode: crate::ng::Mode, level: u8) -> Option<Plot> {
    if w.dead {
        return None;
    }
    let model = if mode == crate::ng::Mode::Native { conv.native_name(name).to_string() } else { name.to_string() };
    let (nb, opts, rev, _) = crate::bench::relaxed(b, level)?;
    let lines = nb.spice_lines_opts('X', &model, &opts);
    let a = crate::validate::assemble(deck, &format!("bspice model bench {model} {}", b.name), &lines);
    match crate::ng::run(&a.lines, mode, w.timeout) {
        Ok(mut p) => {
            if rev {
                p.reverse();
            }
            Some(p)
        }
        Err(f) => {
            if f.fatal {
                w.dead = true;
            }
            None
        }
    }
}

/// `run_one` at the relax level the follower needed (0: the bench as written, with the worker's own retries).
fn run_graded(w: &mut Worker, deck: &Deck, conv: &Converted, b: &Bench, name: &str, mode: crate::ng::Mode, level: u8) -> Option<Plot> {
    if level == 0 {
        run_one(w, deck, b, name, mode)
    } else {
        run_at_level(w, deck, conv, b, name, mode, level)
    }
}

fn run_one(w: &mut Worker, deck: &Deck, b: &Bench, name: &str, mode: crate::ng::Mode) -> Option<Plot> {
    if w.dead {
        return None;
    }
    w.run_bench_named(deck, b, 'X', name, mode).ok()
}

/// A DC sweep run as one operating point per input value (0.25 V steps of a 15 V sweep), as the plot of the sweep. LT3008 /
/// LT3009 LTspice models (SCHMITT and digital A-devices) stay off along a `.dc` sweep and a slow ramp from 0 V, while each
/// operating point alone regulates (LT3008, 6 V in, 240 / 720 Ohm: 0.800 V, the 0.6 V reference).
fn stepped_op_plot(w: &mut Worker, deck: &Deck, b: &Bench, name: &str, mode: crate::ng::Mode, t_end: std::time::Instant) -> Option<Plot> {
    let Ana::Dc { src, start, stop, .. } = &b.ana else { return None };
    let n = 60;
    let (mut x, mut vo, mut ii) = (vec![], vec![], vec![]);
    for k in 0..=n {
        if std::time::Instant::now() > t_end {
            return None;
        }
        let v = start + (stop - start) * k as f64 / n as f64;
        let mut nb = b.clone();
        for e in nb.els.iter_mut() {
            if let El::V { name: vn, src: s, .. } = e {
                if vn.eq_ignore_ascii_case(src) {
                    *s = Src::Dc(v);
                }
            }
        }
        nb.ana = Ana::Op;
        let Some(p) = run_one(w, deck, &nb, name, mode) else { continue };
        if let Some(&y) = p.get("v(bsout)").and_then(|y| y.first()) {
            x.push(v);
            vo.push(y);
            ii.push(p.get("i(vin)").and_then(|i| i.first().copied()).unwrap_or(0.0));
        }
    }
    if x.len() < 20 {
        return None;
    }
    let mut p = Plot::default();
    p.x = x;
    p.v.insert("v(bsout)".into(), vo);
    p.v.insert("i(vin)".into(), ii);
    Some(p)
}

// ---------------------------------------------------------------- electrical pin-role search

/// `BSPICE_SEARCH_DEBUG=<file>`: append one line per probe of the pin-role search and per attempt of the regulator bench.
pub(crate) fn debug_log(msg: String) {
    if let Some(f) = std::env::var_os("BSPICE_SEARCH_DEBUG") {
        use std::io::Write;
        if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(fh, "{msg}");
        }
    }
}

/// Time the pin-role search may take per model (the pool kills a job after 150 s).
const SEARCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

/// What a pin's name allows it to be in an op-amp / comparator bench.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Allow {
    /// numbers, `net-_q1-pad2_`, anything the name says nothing about
    Any,
    /// the name says this role (`VCC` -> vp, `-INA` -> inn, `OUT2` -> out, `EN` -> en)
    Fixed(&'static str),
    /// an input of unknown polarity (`vin11`, `IN2`)
    Inputs,
    /// not one of the five core roles (`NC`, `NULL1`, `MUTE`, `COMP`): floats on 1 MΩ
    Never,
    /// a pin named for ground (`GND`, `COM`): the negative supply of a single-supply part, but only a reference pin the model
    /// may leave unused next to separate supplies (the Russian K140UD* `gnd 1 2 3 4 5`: the supplies are pins 3 and 4)
    VnOrGnd,
}

/// Name with a channel marker removed: `outa` / `out1` -> `out`, `ina+` / `in+1` -> `in+`, `-ina` -> `-in`.
fn strip_channel(n: &str) -> Vec<String> {
    let c: Vec<char> = n.chars().collect();
    let mut out = vec![];
    if c.len() < 3 {
        return out;
    }
    let marker = |ch: char| matches!(ch, 'a' | 'b' | '1' | '2');
    let last = c[c.len() - 1];
    if marker(last) {
        out.push(c[..c.len() - 1].iter().collect());
    }
    if matches!(last, '+' | '-') && marker(c[c.len() - 2]) {
        let mut s: String = c[..c.len() - 2].iter().collect();
        s.push(last);
        out.push(s);
    }
    if matches!(c[0], '+' | '-') && marker(last) {
        out.push(c[..c.len() - 1].iter().collect());
    }
    out
}

fn is_ground_name(name: &str) -> bool {
    matches!(norm(name).trim_end_matches(|c: char| c.is_ascii_digit()), "gnd" | "agnd" | "ground" | "com" | "vgnd" | "sgnd" | "pgnd" | "dgnd" | "gndpin")
}

fn pin_allow(name: &str, class: Class) -> Allow {
    let n = norm(name);
    if matches!(class, Class::Opamp | Class::Comparator) && is_ground_name(name) && name_role(name, class) == Some("vn") {
        return Allow::VnOrGnd;
    }
    if let Some(r) = name_role(name, class) {
        return Allow::Fixed(r);
    }
    for b in strip_channel(&n) {
        if let Some(r) = name_role(&b, class) {
            return Allow::Fixed(r);
        }
    }
    // fully differential outputs (`VOUT+`, `OUT-`, `VOP`, `VON`) are no single-ended output
    if matches!(n.as_str(), "vout+" | "vout-" | "out-" | "vop" | "von" | "outp" | "outn" | "voutp" | "voutn" | "out1+" | "out1-") {
        return Allow::Never;
    }
    let base = n.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, 'a' | 'b' | '+' | '-'));
    if (base == "vin" || base == "in") && n.len() > base.len() {
        return Allow::Inputs;
    }
    let digits_off = n.trim_end_matches(|c: char| c.is_ascii_digit());
    if matches!(digits_off, "nc" | "dnc" | "null" | "offset" | "offsetnull" | "mute" | "n" | "bal" | "balance" | "strobe" | "comp" | "bias" | "dis" | "disa" | "disb" | "unconnected") || n.starts_with("unconnected") {
        return Allow::Never;
    }
    Allow::Any
}

/// Supply current (A) when pin `a` is at `v1`, pin `b` at `v2` and every other pin on 1 MΩ to ground.
/// Also the current the other pins leak to ground through their 1 MΩ (a wrong pair leaves the real supply pin floating, and the current
/// finds its way out through it).
fn supply_current(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, n: usize, a: usize, b: usize, v1: f64, v2: f64) -> Option<(f64, f64)> {
    let mut els = vec![vsrc("VA", "bsa", "0", Src::Dc(v1)), vsrc("VB", "bsb", "0", Src::Dc(v2))];
    let mut nodes = vec![];
    for i in 0..n {
        if i == a {
            nodes.push("bsa".to_string());
        } else if i == b {
            nodes.push("bsb".to_string());
        } else {
            let x = format!("bsx{i}");
            els.push(res(&format!("RX{i}"), &x, "0", 1e6));
            nodes.push(x);
        }
    }
    els.push(El::Dut { nodes });
    let bench = Bench { name: "iq".into(), els, ana: Ana::Op, reltol: 1e-4 };
    let p = w.run_bench_named(deck, &bench, 'X', name, mode).ok()?;
    let i = p.get("i(va)").and_then(|v| v.first()).map(|i| i.abs()).filter(|i| i.is_finite())?;
    let leak: f64 = (0..n).filter(|&k| k != a && k != b).filter_map(|k| p.get(&format!("v(bsx{k})")).and_then(|v| v.first()).map(|v| v.abs() / 1e6)).sum();
    Some((i, leak))
}

/// Outcome of a pin-role search.
#[derive(Debug, Default)]
pub(crate) struct RoleSearch {
    /// Role lists that pass (first three).
    pub found: Vec<Vec<&'static str>>,
    /// Probe runs spent.
    pub probes: usize,
    /// Every assignment the name constraints allow was run (not stopped by the time limit, a dead ngspice, or
    /// a model that does not run at all).
    pub complete: bool,
}

/// `role_search` for a job: finds out whether the raw text or the converted deck runs (generic operating
/// point), then searches in that mode. The search leaves the worker's state as it found it.
#[allow(clippy::too_many_arguments)]
fn role_search_job(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, pins: &[String], class: Class, missing: Option<(String, usize, usize)>) -> RoleSearch {
    if w.dead {
        return RoleSearch::default();
    }
    let b = generic_bench(pins.len());
    let o = w.run_status(job, lib, deck, conv, &b, 'X', name, missing);
    let _ = w.take_plots();
    let modes: Vec<crate::ng::Mode> = match o.status.as_str() {
        "works" => vec![crate::ng::Mode::Ltpsa],
        "converted" => vec![crate::ng::Mode::Native],
        // every pin on 1 MOhm may be an operating point the model cannot find (comparators with positive feedback)
        // while the right pins converge: search the raw text, then the converted deck
        _ if w.last_fail_kind == "run" && !w.dead => {
            let mut v = vec![crate::ng::Mode::Ltpsa];
            if conv.unsupported().is_none() {
                v.push(crate::ng::Mode::Native);
            }
            v
        }
        _ => return RoleSearch::default(),
    };
    let saved = w.timeout;
    let mut best = RoleSearch::default();
    for mode in modes {
        let use_deck = if mode == crate::ng::Mode::Native { &conv.deck } else { deck };
        let r = role_search(w, use_deck, mode, name, pins, class, SEARCH_BUDGET);
        best.probes += r.probes;
        best.complete = r.complete;
        if !r.found.is_empty() || w.dead {
            best.found = r.found;
            break;
        }
    }
    w.timeout = saved;
    best
}

/// Pin-role search for op-amps and comparators whose pins give no usable names (numbered pins in an order
/// the conventional layouts miss, dual-channel packages, `net-_q1-pad2_` netlist pads): which pins are the
/// supplies is read from the quiescent current of each pin pair, then every (output, inverting input,
/// non-inverting input) assignment of the remaining pins is run through the follower (op-amp) or
/// threshold (comparator) check. Pins whose names say a role keep it. Two passes: ngspice options that give
/// up quickly on a hopeless operating point (most wrong assignments), then, when nothing passed, the default
/// options on the most plausible supply pairs.
pub(crate) fn role_search(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, pins: &[String], class: Class, budget: std::time::Duration) -> RoleSearch {
    let n = pins.len();
    if n < 5 || n > 14 || !matches!(class, Class::Opamp | Class::Comparator) {
        return RoleSearch::default();
    }
    let t0 = std::time::Instant::now();
    let allow: Vec<Allow> = pins.iter().map(|p| pin_allow(p, class)).collect();
    let dbg = std::env::var_os("BSPICE_SEARCH_DEBUG");
    let log = |msg: String| {
        if let Some(f) = &dbg {
            use std::io::Write;
            if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                let _ = writeln!(fh, "{msg}");
            }
        }
    };
    log(format!("role_search {name}: allow {allow:?}"));
    let saved_level = w.max_level;
    let saved_timeout = w.timeout;
    w.max_level = 0;
    // pass 1: fast, the whole space; pass 2: default options, three supply pairs, a few hundred probes
    w.timeout = saved_timeout.min(std::time::Duration::from_secs(4));
    // pass 0: the gain scan finds the output and the two inputs from a handful of input sweeps per supply pair instead of one probe per
    // assignment (n^3 of them: the hour-long searches of the 5-14 pin parts); the exhaustive passes follow only when it finds nothing
    // (a slow model, 0.3-1 s a probe like the Maxim MAX951 / MAX9000 amplifier + comparator + reference blocks, spent 40 % of the budget in
    // the scan without finishing one supply pair and left the exhaustive search too little: 24 parts that passed on the exhaustive
    // search alone went broken; the scan gets a fifth of the budget, the exhaustive search up to 85 %)
    let mut r = search_pass(w, deck, mode, name, pins, class, &allow, true, true, 4, t0 + budget.mul_f64(0.2), usize::MAX, &log);
    if r.found.is_empty() && !w.dead {
        let r1 = search_pass(w, deck, mode, name, pins, class, &allow, true, false, usize::MAX, t0 + budget.mul_f64(0.85), 60_000, &log);
        r.found = r1.found;
        r.probes += r1.probes;
        r.complete = r1.complete;
    }
    if r.found.is_empty() && !w.dead {
        w.timeout = saved_timeout.min(std::time::Duration::from_secs(10));
        let r2 = search_pass(w, deck, mode, name, pins, class, &allow, false, false, 3, t0 + budget, 400, &log);
        r.found = r2.found;
        r.probes += r2.probes;
    }
    w.max_level = saved_level;
    w.timeout = saved_timeout;
    w.fast_opts = false;
    log(format!("role_search {name}: found {:?} after {} probes, {:.1} s, complete {}", r.found, r.probes, t0.elapsed().as_secs_f64(), r.complete));
    r
}

/// Does this role assignment make a follower (op-amp) or a threshold switch (comparator) on one of the supplies `levels`? Op-amp: direct
/// feedback, then 1 kΩ in the feedback path (current-feedback amplifiers); the open loop must show gain from the input to the output
/// (the follower alone cannot tell the inverting input from the output).
fn probe_roles_ok(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, class: Class, roles: &[&'static str], levels: &[(f64, f64)], probes: &mut usize) -> bool {
    if class == Class::Opamp {
        for &(vp, vn) in levels {
            for rf in [0.0, 1e3] {
                if w.dead {
                    return false;
                }
                let mid = (vp + vn) / 2.0;
                let mut bn = opamp_benches_rf(roles, vp, vn, 1e-3, 0.5, rf).remove(0);
                // exactly the three points `buffer_ok_at` judges (±0.5 V around mid-supply)
                bn.ana = Ana::Dc { src: "VIN".into(), start: mid - 0.5, stop: mid + 0.5, step: 0.5 };
                *probes += 1;
                let buffers = w.run_bench_named(deck, &bn, 'X', name, mode).ok().map(|p| buffer_ok_at(&p, mid, (vp - vn) / 2.0)).unwrap_or(false);
                if !buffers {
                    continue;
                }
                let mut ol = opamp_benches_at(roles, vp, vn, 1e-3).remove(1);
                ol.ana = Ana::Ac { f1: 1.0, f2: 10.0, ppd: 1 };
                *probes += 1;
                if w.run_bench_named(deck, &ol, 'X', name, mode).ok().and_then(|p| p.cget("v(bsout)").and_then(|c| c.first().copied())).map(|c| c.0.hypot(c.1) > 10.0).unwrap_or(false) {
                    return true;
                }
            }
        }
        false
    } else {
        for &(vp, vn) in levels {
            if w.dead {
                return false;
            }
            let vr = comparator_vref(vp, vn);
            let mut bn = comparator_benches_at(roles, vp, vn).remove(0);
            bn.ana = if comparator_kind(roles) == CompKind::Single {
                let (lo, hi) = comparator_sweep_range(vp, vn);
                Ana::Dc { src: "VIN".into(), start: lo, stop: hi, step: (hi - lo) / 125.0 }
            } else {
                Ana::Dc { src: "VIN".into(), start: vr - 0.5, stop: vr + 0.5, step: 0.04 }
            };
            *probes += 1;
            if w.run_bench_named(deck, &bn, 'X', name, mode).ok().map(|p| comparator_ok_roles(&comparator_measures_for(&[p], roles), vp, vn, roles)).unwrap_or(false) {
                return true;
            }
        }
        false
    }
}

/// Bench of the gain scan: `a` / `b` on the supplies, every other pin on 100 kΩ to mid-supply except `x`, which a source sweeps through ±0.5 V
/// around mid-supply. Nodes: `bsa`, `bsb`, `bsp<i>`. `wide`: the swept pin runs over the whole supply range (a comparator with an internal
/// reference switches anywhere in it).
fn scan_bench_range(n: usize, a: usize, b: usize, x: usize, vp: f64, vn: f64, wide: bool) -> Bench {
    let mid = (vp + vn) / 2.0;
    let (lo, hi) = if wide { comparator_sweep_range(vp, vn) } else { (mid - 0.5, mid + 0.5) };
    let node = |i: usize| -> String {
        if i == a {
            "bsa".into()
        } else if i == b {
            "bsb".into()
        } else {
            format!("bsp{i}")
        }
    };
    let mut els = vec![vsrc("VA", "bsa", "0", Src::Dc(vp)), vsrc("VB", "bsb", "0", Src::Dc(vn))];
    let refnode = if mid != 0.0 {
        els.push(vsrc("VM", "bsm", "0", Src::Dc(mid)));
        "bsm"
    } else {
        "0"
    };
    for i in 0..n {
        if i == a || i == b {
            continue;
        }
        if i == x {
            els.push(vsrc("VIN", &node(i), "0", Src::Dc(lo)));
        } else {
            els.push(res(&format!("RX{i}"), &node(i), refnode, 1e5));
        }
    }
    els.push(El::Dut { nodes: (0..n).map(node).collect() });
    Bench { name: "scan".into(), els, ana: Ana::Dc { src: "VIN".into(), start: lo, stop: hi, step: if wide { (hi - lo) / 40.0 } else { 0.05 } }, reltol: 1e-4 }
}

/// Pins that swing by at least `min_swing` V while pin `x` sweeps: (pin, +1 when it rises with the input, -1 when it falls).
fn scan_responses(p: &Plot, n: usize, a: usize, b: usize, x: usize, min_swing: f64) -> Vec<(usize, i32)> {
    let mut v = vec![];
    for k in 0..n {
        if k == a || k == b || k == x {
            continue;
        }
        let Some(y) = p.get(&format!("v(bsp{k})")) else { continue };
        if y.len() < 3 || y.iter().any(|t| !t.is_finite()) {
            continue;
        }
        let (lo, hi) = y.iter().fold((f64::MAX, f64::MIN), |(l, h), &t| (l.min(t), h.max(t)));
        if hi - lo >= min_swing {
            v.push((k, if y[y.len() - 1] >= y[0] { 1 } else { -1 }));
        }
    }
    v
}

/// Output and input pins from input sweeps. For each supply pair (most plausible first) every pin that may be an input is swept through
/// ±0.5 V around mid-supply with the others on 100 kΩ to mid-supply; the pin that swings by 40 % of the supply span is an output, the
/// swept pin is its non-inverting input when the output rises and its inverting input when it falls. The roles found go through the same
/// check as the exhaustive search (`probe_roles_ok`). A dual package gives one role list per channel.
#[allow(clippy::too_many_arguments)]
fn scan_roles(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, pins: &[String], class: Class, allow: &[Allow], pairs: &[(usize, usize, f64)], deadline: std::time::Instant, wide: bool, log: &dyn Fn(String)) -> RoleSearch {
    let n = pins.len();
    // ±5 V (single 5 V), then ±15 V (12 V): power amplifiers do not run below ±10 V
    let levels: [(f64, f64); 2] = if class == Class::Opamp { [(5.0, -5.0), (15.0, -15.0)] } else { [(5.0, 0.0), (12.0, 0.0)] };
    let can = |i: usize, role: &str| can_role(allow[i], role);
    let mut probes = 0usize;
    let mut stopped = false;
    let mut found: Vec<Vec<&'static str>> = vec![];
    'pairs: for &(a, b, _) in pairs {
        for &(vp, vn) in &levels {
        // per output pin: the pins that raise it and the pins that lower it
        let mut outs: std::collections::BTreeMap<usize, (Vec<usize>, Vec<usize>)> = Default::default();
        for x in 0..n {
            if x == a || x == b || !(can(x, "inp") || can(x, "inn")) {
                continue;
            }
            if probes >= 200 || std::time::Instant::now() > deadline || w.dead {
                stopped = true;
                break 'pairs;
            }
            let key = format!("sc:{a},{b},{x},{vp}{}", if wide { "w" } else { "" });
            if w.skip.contains(&key) {
                continue;
            }
            probes += 1;
            let bn = scan_bench_range(n, a, b, x, vp, vn, wide);
            let r = w.run_bench_named(deck, &bn, 'X', name, mode);
            if w.dead {
                w.hang = Some(key);
                stopped = true;
                break 'pairs;
            }
            let Ok(p) = r else { continue };
            for (k, sign) in scan_responses(&p, n, a, b, x, 0.4 * (vp - vn)) {
                if !can(k, "out") {
                    continue;
                }
                let e = outs.entry(k).or_default();
                if sign > 0 && can(x, "inp") {
                    e.0.push(x);
                } else if sign < 0 && can(x, "inn") {
                    e.1.push(x);
                }
            }
        }
        log(format!("role_search {name}: {}scan supplies {a}/{b}: outputs {outs:?}", if wide { "wide " } else { "" }));
        let mut tried = 0usize;
        // wide sweep, comparator: an output driven by exactly one input pin is a single-input part with an internal reference
        if wide && class == Class::Comparator {
            for (out, (pos, neg)) in &outs {
                let mut ins: Vec<usize> = pos.iter().chain(neg.iter()).copied().collect();
                ins.sort_unstable();
                ins.dedup();
                if ins.len() != 1 || tried >= 6 || w.dead {
                    continue;
                }
                // every other pin must be explained (supply, ground, output, a named strobe or NC): a pin that could be a second input
                // and floats on 1 MOhm would let any two-input comparator pass with a threshold set by its bias current
                let unexplained = unexplained_pins(allow, &[a, b, *out, ins[0]]);
                if unexplained > 0 {
                    log(format!("role_search {name}: wide scan output {out} driven by pin {} only, {unexplained} pins unexplained: no single-input part", ins[0]));
                    continue;
                }
                tried += 1;
                let mut roles: Vec<&'static str> = (0..n)
                    .map(|i| if allow[i] == Allow::Fixed("en") { "en" } else if is_ground_name(&pins[i]) { "gnd" } else { "x" })
                    .collect();
                roles[a] = "vp";
                roles[b] = "vn";
                roles[*out] = "out";
                roles[ins[0]] = "sig";
                let key = format!("{roles:?}");
                if w.skip.contains(&key) {
                    continue;
                }
                let ok = probe_roles_ok(w, deck, mode, name, class, &roles, &[(vp, vn)], &mut probes);
                if w.dead {
                    w.hang = Some(key);
                }
                log(format!("scan candidate {roles:?} ok={ok}"));
                if ok {
                    found.push(roles);
                    if found.len() >= 3 {
                        break 'pairs;
                    }
                }
            }
        }
        for (out, (pos, neg)) in outs {
            for &inp in &pos {
                for &inn in &neg {
                    if tried >= 6 || w.dead {
                        break;
                    }
                    tried += 1;
                    let mut roles: Vec<&'static str> = (0..n)
                        .map(|i| if allow[i] == Allow::Fixed("en") { "en" } else if is_ground_name(&pins[i]) { "gnd" } else { "x" })
                        .collect();
                    roles[a] = "vp";
                    roles[b] = "vn";
                    roles[out] = "out";
                    roles[inn] = "inn";
                    roles[inp] = "inp";
                    let key = format!("{roles:?}");
                    if w.skip.contains(&key) {
                        continue;
                    }
                    let ok = probe_roles_ok(w, deck, mode, name, class, &roles, &[(vp, vn)], &mut probes);
                    if w.dead {
                        w.hang = Some(key);
                    }
                    log(format!("scan candidate {roles:?} ok={ok}"));
                    if ok {
                        found.push(roles);
                        if found.len() >= 3 {
                            break 'pairs;
                        }
                    }
                }
            }
        }
        if !found.is_empty() {
            break 'pairs;
        }
        }
    }
    RoleSearch { found, probes, complete: !stopped }
}

/// Pins outside `used` that the wide scan cannot explain: one that could be a second input (a number, `IN2`) and one whose name says a
/// core role (a named `OUT` left unused). Supplies, grounds, strobes and `NC` pins are explained.
fn unexplained_pins(allow: &[Allow], used: &[usize]) -> usize {
    (0..allow.len())
        .filter(|i| !used.contains(i))
        .filter(|&i| match allow[i] {
            Allow::Any | Allow::Inputs => true,
            Allow::Fixed(r) => matches!(r, "inp" | "inn" | "out" | "vp" | "vn"),
            Allow::Never | Allow::VnOrGnd => false,
        })
        .count()
}

fn can_role(a: Allow, role: &str) -> bool {
    match a {
        Allow::Any => true,
        Allow::Fixed(r) => r == role,
        Allow::Inputs => role == "inn" || role == "inp",
        Allow::Never => false,
        Allow::VnOrGnd => role == "vn",
    }
}

#[allow(clippy::too_many_arguments)]
fn search_pass(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, pins: &[String], class: Class, allow: &[Allow], fast: bool, scan: bool, max_pairs: usize, deadline: std::time::Instant, cap: usize, log: &dyn Fn(String)) -> RoleSearch {
    let n = pins.len();
    let can = |i: usize, role: &str| can_role(allow[i], role);
    let opamp = class == Class::Opamp;
    let (v1, v2) = if opamp { (5.0, -5.0) } else { (5.0, 0.0) };
    w.fast_opts = fast;
    let mut probes = 0usize;
    let mut stopped = false;
    macro_rules! over {
        () => {{
            if probes >= cap || std::time::Instant::now() > deadline || w.dead {
                stopped = true;
            }
            stopped
        }};
    }
    // supply pairs, the most plausible quiescent current (about 1 mA) first
    let mut pairs: Vec<(usize, usize, f64)> = vec![];
    'pairs: for a in 0..n {
        for b in 0..n {
            if a == b || !can(a, "vp") || !can(b, "vn") {
                continue;
            }
            if allow[a] == Allow::Fixed("vp") && allow[b] == Allow::Fixed("vn") {
                pairs.push((a, b, 1e-3));
                continue;
            }
            if over!() {
                break 'pairs;
            }
            let key = format!("sp:{a},{b}");
            if w.skip.contains(&key) {
                continue;
            }
            probes += 1;
            let sc = supply_current(w, deck, mode, name, n, a, b, v1, v2);
            if w.dead {
                w.hang = Some(key);
            }
            if let Some((i, leak)) = sc {
                if (1e-7..0.5).contains(&i) {
                    // a pair that leaks more than 20 % of its current out of the other pins is not the whole supply path: last
                    pairs.push((a, b, if leak > 0.2 * i { i * 1e3 } else { i }));
                }
            }
        }
    }
    log(format!("role_search {name}: {} supply pairs {:?} after {probes} probes", if fast { "fast" } else { "default-options" }, pairs));
    pairs.sort_by(|x, y| ((x.2 / 1e-3).ln().abs()).partial_cmp(&((y.2 / 1e-3).ln().abs())).unwrap_or(std::cmp::Ordering::Equal));
    pairs.truncate(max_pairs);
    if scan {
        let mut r = scan_roles(w, deck, mode, name, pins, class, allow, &pairs, deadline, false, log);
        // a comparator whose reference is inside the part (one signal pin) does not switch within ±0.5 V of mid-supply: sweep the supply range
        if r.found.is_empty() && class == Class::Comparator && !w.dead {
            let r2 = scan_roles(w, deck, mode, name, pins, class, allow, &pairs, deadline, true, log);
            r.found = r2.found;
            r.probes += r2.probes;
            r.complete = r.complete && r2.complete;
        }
        w.fast_opts = false;
        return RoleSearch { found: r.found, probes: probes + r.probes, complete: !stopped && r.complete };
    }
    let mut found: Vec<Vec<&'static str>> = vec![];
    'search: for (a, b, _) in pairs {
        for out in 0..n {
            if out == a || out == b || !can(out, "out") {
                continue;
            }
            for inn in 0..n {
                if [a, b, out].contains(&inn) || !can(inn, "inn") {
                    continue;
                }
                for inp in 0..n {
                    if [a, b, out, inn].contains(&inp) || !can(inp, "inp") {
                        continue;
                    }
                    if over!() {
                        break 'search;
                    }
                    let mut roles: Vec<&'static str> = (0..n)
                        .map(|i| if allow[i] == Allow::Fixed("en") { "en" } else if is_ground_name(&pins[i]) { "gnd" } else { "x" })
                        .collect();
                    roles[a] = "vp";
                    roles[b] = "vn";
                    roles[out] = "out";
                    roles[inn] = "inn";
                    roles[inp] = "inp";
                    let key = format!("{roles:?}");
                    if w.skip.contains(&key) {
                        continue;
                    }
                    probes += 1;
                    let ok = probe_roles_ok(w, deck, mode, name, class, &roles, if opamp { &[(5.0, -5.0), (5.0, 0.0)] } else { &[(5.0, 0.0)] }, &mut probes);
                    if w.dead {
                        w.hang = Some(key);
                    }
                    log(format!("probe {roles:?} fast={fast} ok={ok} dead={} fail={}", w.dead, w.last_fail_kind));
                    if ok {
                        found.push(roles);
                        if found.len() >= 3 {
                            break 'search;
                        }
                    }
                }
            }
        }
    }
    w.fast_opts = false;
    RoleSearch { found, probes, complete: !stopped }
}

/// Engine pin order of `ty` -> indices into the subckt role list.
fn pinmap_for(roles: &[&str], order: &[&str]) -> Option<Vec<usize>> {
    order.iter().map(|r| roles.iter().position(|x| x == r)).collect()
}

pub fn fit_regulator(m: &BTreeMap<String, f64>, roles: &[&str]) -> Option<Fit> {
    fit_regulator_at(m, roles, 15.0)
}

/// `fit_regulator` for a part benched with the input swept to `vmax` (a 40 V sweep for a 24 V regulator).
pub fn fit_regulator_at(m: &BTreeMap<String, f64>, roles: &[&str], vmax: f64) -> Option<Fit> {
    let vout = *m.get("vout")?;
    let mut params = BTreeMap::new();
    params.insert("vset".to_string(), vout);
    params.insert("vdo".to_string(), m.get("vdo").copied().unwrap_or(0.3).max(0.01));
    params.insert("rout".to_string(), m.get("rout").copied().unwrap_or(0.05).max(1e-4));
    params.insert("iq".to_string(), m.get("iq").copied().unwrap_or(1e-3));
    if let Some(l) = m.get("line_reg") {
        params.insert("psrr_db".to_string(), (-20.0 * l.max(1e-6).log10()).min(120.0));
    }
    // reg pins: in, out, gnd
    let pinmap = pinmap_for(roles, &["in", "out", "gnd"])?;
    let benches = regulator_benches(&["in", "out", "gnd"], vmax, (vout + 3.0).min(vmax));
    let p2: BTreeMap<String, f64> = params.clone();
    let mut ours = engine_measures(&benches, "reg", Some("ldo"), &p2, &[0, 1, 2], &|p| regulator_measures(p)).unwrap_or_default();
    // correction passes on the output voltage and the dropout: the engine's soft minimum of `vset` and `vin - vdo` reads
    // both a little off their parameters
    let mut params = params;
    for (key, name) in [("vout", "vset"), ("vdo", "vdo"), ("vdo", "vdo"), ("vdo", "vdo")] {
        let (Some(a), Some(b)) = (ours.get(key).copied(), m.get(key).copied()) else { continue };
        let mut p3 = params.clone();
        p3.insert(name.into(), if name == "vdo" { (params[name] + (b - a)).max(1e-3) } else { params[name] + (b - a) });
        if let Ok(o3) = engine_measures(&benches, "reg", Some("ldo"), &p3, &[0, 1, 2], &|p| regulator_measures(p)) {
            if o3.get(key).map(|x| (x - b).abs()).unwrap_or(f64::MAX) < (a - b).abs() {
                params = p3;
                ours = o3;
            }
        }
    }
    Some(judged_fit("reg", Some("ldo".into()), params, pinmap, m, &ours, &REG_FIGURES))
}

pub fn fit_reference(m: &BTreeMap<String, f64>, roles: &[&str]) -> Option<Fit> {
    let v = *m.get("vref")?;
    let shunt = roles.contains(&"k");
    let mut params = BTreeMap::new();
    params.insert("v".to_string(), v);
    params.insert("rout".to_string(), m.get("rout").copied().unwrap_or(0.1).max(1e-4));
    // vref pins: out, gnd (shunt: cathode, anode, ref)
    let (pinmap, variant) = if shunt {
        (pinmap_for(roles, &["k", "a", "ref"]).or_else(|| pinmap_for(roles, &["k", "a"]))?, Some("shunt".to_string()))
    } else {
        (pinmap_for(roles, &["out", "gnd"])?, None)
    };
    let our_roles: Vec<&str> = if shunt { if pinmap.len() == 3 { vec!["k", "a", "ref"] } else { vec!["k", "a"] } } else { vec!["in", "out", "gnd"] };
    let benches = reference_benches(&our_roles);
    let ours = if shunt {
        let order: Vec<usize> = (0..our_roles.len()).collect();
        engine_measures(&benches, "vref", variant.as_deref(), &params, &order, &|p| reference_measures(p, true)).unwrap_or_default()
    } else {
        // series: our vref has no input pin; pins out, gnd -> nodes 1, 2 of the role list
        engine_measures(&benches, "vref", None, &params, &[1, 2], &|p| reference_measures(p, false)).unwrap_or_default()
    };
    Some(judged_fit("vref", variant, params, pinmap, m, &ours, &REF_FIGURES))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_slew_ignores_what_the_input_edge_does() {
        let td = 1e-6;
        // 1 V/us ramp from -1 V to +1 V
        let t: Vec<f64> = (0..=4000).map(|k| td - 1e-9 + k as f64 * 1e-9).collect();
        let ramp = |x: f64| (-1.0 + (x - td).max(0.0) * 1e6).min(1.0);
        let plain: Vec<f64> = t.iter().map(|x| ramp(*x)).collect();
        assert!((step_slew(&t, &plain, td, -1.0, 1.0).unwrap() - 1e6).abs() < 1e4);
        // spike within the edge (AD743): the same ramp
        let spike: Vec<f64> = t.iter().map(|x| if *x > td && *x < td + 2e-9 { 0.9 } else { ramp(*x) }).collect();
        assert!((step_slew(&t, &spike, td, -1.0, 1.0).unwrap() - 1e6).abs() < 1e4);
        // jump to 65 % through input clamps (OP77), then the 1 V/us ramp
        let jump: Vec<f64> = t.iter().map(|x| if *x <= td { -1.0 } else { (0.3 + (*x - td) * 1e6).min(1.0) }).collect();
        assert!((step_slew(&t, &jump, td, -1.0, 1.0).unwrap() - 1e6).abs() < 1e4, "{:?}", step_slew(&t, &jump, td, -1.0, 1.0));
        // really edge-limited: nothing left after the edge, the edge is the figure
        let fast: Vec<f64> = t.iter().map(|x| if *x <= td { -1.0 } else { 1.0 }).collect();
        assert!(step_slew(&t, &fast, td, -1.0, 1.0).unwrap() > 1e9);
    }

    #[test]
    fn opamp_bench_and_fit_on_a_one_pole_macromodel() {
        bs_ngspice::require_ngspice!();
        // A0 = 1e5, pole 10 Hz -> GBW 1 MHz; output 50 Ω; supply current 1 mA
        let dir = std::env::temp_dir().join(format!("bs-models-op-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("op.lib");
        std::fs::write(
            &f,
            "* connections: non-inverting input
*  | inverting input
*  | | positive power supply
*  | | | negative power supply
*  | | | | output
             .subckt OP1 1 2 3 4 5
G1 0 10 1 2 1m
R1 10 0 1e8
C1 10 0 159.15p
E1 11 0 10 0 1
RO 11 5 50
IQ 3 4 1m
.ends
",
        )
        .unwrap();
        let job = Job { id: "t".into(), mpn: "OP1".into(), kind: "opamp".into(), ty: "subckt".into(), path: f, line: 6, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let mut w = Worker::new(vec![]);
        let o = w.validate(&job);
        assert_eq!(o.status, "works", "{o:?}");
        let gbw = o.m["gbw"];
        assert!((gbw / 1e6 - 1.0).abs() < 0.05, "gbw {gbw}");
        assert!((o.m["iq"] - 1e-3).abs() < 1e-5, "iq {:?}", o.m);
        let fit = o.fit.expect("fit");
        assert_eq!(fit.ty, "opamp");
        assert_eq!(fit.pinmap, vec![0, 1, 4, 2, 3]);
        assert!(fit.err["gbw"] < 0.05, "{:?}", fit.err);
    }


    /// A one-subcircuit library in a temp folder, validated as a regulator.
    fn regulator_outcome(tag: &str, lib: &str, name: &str) -> Option<Outcome> {
        if !bs_ngspice::testing::ngspice_present("bs-models ic.rs regulator_outcome") {
            return None;
        }
        let dir = std::env::temp_dir().join(format!("bs-models-reg-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("reg.lib");
        std::fs::write(&f, lib).unwrap();
        let line = lib.lines().position(|l| l.to_ascii_lowercase().starts_with(".subckt")).unwrap() + 1;
        let job = Job { id: "t".into(), mpn: name.into(), kind: "regulator".into(), ty: "subckt".into(), path: f, line, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let mut w = Worker::new(vec![]);
        Some(w.validate(&job))
    }

    #[test]
    fn regulator_above_the_15_v_sweep_is_benched_to_40_v() {
        // a 24 V regulator with a 1 V drop-out: under a 15 V sweep the output only follows the input (pass-through)
        let lib = ".subckt REG24 IN GND OUT
BO int GND V=min(24, max(V(IN,GND)-1, 0))
RO int OUT 0.1
IQ IN GND 1m
.ends
";
        let Some(o) = regulator_outcome("hv", lib, "REG24") else { return };
        assert_eq!(o.status, "works", "{o:?}");
        assert!((o.m["vout"] - 24.0).abs() < 0.5, "{:?}", o.m);
    }

    #[test]
    fn twelve_volt_regulator_is_not_read_in_its_dropout_ramp() {
        // 12 V, 0.7 V drop-out: under the 15 V sweep the median of the top 40 % reads 11 V
        let lib = ".subckt R12 IN GND OUT
BO int GND V=min(12, max(V(IN,GND)-0.7, 0))
RO int OUT 0.1
IQ IN GND 1m
.ends
";
        let Some(o) = regulator_outcome("r12", lib, "R12") else { return };
        assert_eq!(o.status, "works", "{o:?}");
        assert!((o.m["vout"] - 12.0).abs() < 0.1, "{:?}", o.m);
    }

    #[test]
    fn feedback_type_regulator_gets_the_four_times_divider() {
        // 0.6 V feedback reference: the LM317 divider (240 / 720) would read 0.8 V, below the 0.9 V clamp limit; 3k / 1k gives 2.4 V
        let lib = ".subckt FBREG IN FB OUT GND
BO int GND V=min(max(1e4*(0.6-V(FB,GND)), 0), max(V(IN,GND)-0.3, 0))
RO int OUT 0.1
RFB FB GND 1G
IQ IN GND 1m
.ends
";
        let Some(o) = regulator_outcome("fb", lib, "FBREG") else { return };
        assert_eq!(o.status, "works", "{o:?}");
        assert!((o.m["vout"] - 2.4).abs() < 0.1, "{:?}", o.m);
    }

    #[test]
    fn point_two_volt_reference_behind_the_divider_is_read_with_a_larger_one() {
        // LT3020 ADJ: 0.2 V reference, rated 10 V, follows the input above it. The 4x divider reads 0.8 V (below the 0.9 V limit)
        let lib = ".subckt LREG IN FB OUT GND
BO int GND V=V(IN,GND)>10 ? V(IN,GND)-0.3 : min(max(1e4*(0.2-V(FB,GND)), 0), max(V(IN,GND)-0.3, 0))
RO int OUT 0.1
RFB FB GND 1G
IQ IN GND 1m
.ends
";
        let Some(o) = regulator_outcome("lowref", lib, "LREG") else { return };
        assert!(o.status == "works" || o.status == "converted", "{o:?}");
        assert!((o.m["vout"] - 2.0).abs() < 0.15, "{:?}", o.m);
    }

    #[test]
    fn regulator_that_shuts_down_above_its_input_rating_is_read_on_its_plateau() {
        // LT1584: the base-drive limit (71.9m - 6.4m * V(in,out)) reaches zero at 11.2 V across the pass element, so the output
        // regulates from 4.5 V to 14.5 V of input and then collapses; the top of a 15 V sweep reads a collapsed output
        let lib = ".subckt FOLD IN GND OUT
BO int GND V=V(IN,GND)>13 ? 0 : min(3.3, max(V(IN,GND)-1, 0))
RO int OUT 0.1
IQ IN GND 1m
.ends
";
        let Some(o) = regulator_outcome("fold", lib, "FOLD") else { return };
        assert_eq!(o.status, "works", "{o:?}");
        assert!((o.m["vout"] - 3.3).abs() < 0.05, "{:?}", o.m);
    }

    #[test]
    fn ltc3025_version_digit_is_not_a_voltage() {
        assert_eq!(nominal_vout("LTC3025-1"), None);
        assert_eq!(nominal_vout("LTC3025-2"), Some(1.2));
        assert_eq!(nominal_vout("LTC3025-4"), Some(1.8));
        assert_eq!(nominal_vout("LT1584-3.3"), Some(3.3));
    }

    #[test]
    fn low_voltage_ldo_passes_and_a_diode_clamp_does_not() {
        // 0.75 V output, 0.9 V drop-out: reaches 98 % of it at 1.65 V input
        let lv = ".subckt LV IN OUT GND
BO int GND V=min(0.75, max(V(IN,GND)-0.9, 0))
RO int OUT 0.1
IQ IN GND 5u
.ends
";
        if let Some(o) = regulator_outcome("lv", lv, "LV") {
            assert_eq!(o.status, "works", "{o:?}");
            assert!((o.m["vout"] - 0.75).abs() < 0.03, "{:?}", o.m);
        }
        // a series resistor into a diode to ground: a flat 0.6-0.7 V with no headroom
        let clamp = ".subckt CL IN OUT GND
R1 IN OUT 10
D1 OUT GND DX
.model DX D(IS=1e-14)
.ends
";
        if let Some(o) = regulator_outcome("clamp", clamp, "CL") {
            assert_eq!(o.status, "broken", "{o:?}");
        }
        assert!(adjustable_family("LM337-2") && adjustable_family("lm317") && !adjustable_family("LM3940"));
    }

    #[test]
    fn adjust_pin_first_and_ground_pin_second_orders_are_tried() {
        let pins: Vec<String> = ["1", "2", "3"].iter().map(|s| s.to_string()).collect();
        let c = candidates(Class::Regulator, &pins, None);
        // LT1083 / LT1117: pin 1 ADJ or GND, 2 OUT, 3 IN
        assert!(c.contains(&vec!["gnd", "out", "in"]) && c.contains(&vec!["adj", "out", "in"]), "{c:?}");
        assert_eq!(c.len(), 12, "every order once");
        // AMS1117-ADJ: pins named ADJ OUT IN, no ground pin: the named order comes first
        let n: Vec<String> = ["ADJ", "OUT", "IN"].iter().map(|s| s.to_string()).collect();
        assert_eq!(candidates(Class::Regulator, &n, None)[0], vec!["adj", "out", "in"]);
    }

    #[test]
    fn a_header_that_numbers_the_pins_otherwise_wins_over_the_ltspice_symbol() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Micro-Cap linear.lib LT6010 (and LT1784): `* Node List: IN+(3) IN-(2) VCC(7) VEE(4) OUT(6) SHDN(8)` over `.SUBCKT LT6010 3 2 7 4 6 8`
        let pins = s(&["3", "2", "7", "4", "6", "8"]);
        let c = s(&["* Version 1.66 Copyright Linear Technology Corp. 5/14/04. All rights reserved. [Spice2]", "* Node List: IN+(3) IN-(2) VCC(7) VEE(4) OUT(6) SHDN(8)"]);
        let h = node_list_roles(&c, &pins, Class::Opamp).expect("node list");
        assert_eq!(h, vec!["inp", "inn", "vp", "vn", "out", "en"]);
        // LTspice's LT6010.asy is drawn for its LTC2.lib model: IN+ IN- OUT VCC VEE SHDN
        let sym = canonical_pin_names(s(&["IN+", "IN-", "OUT", "VCC", "VEE", "SHDN"]), Class::Opamp);
        assert!(!symbol_fits_header(&h, &sym, Class::Opamp));
        // the header's order comes first, its shut-down pin also at V- (LT6010: SHDN at V+ is off, floating or at V- on)
        let cands = candidates(Class::Opamp, &pins, Some(h.clone()));
        assert_eq!(cands[0], h);
        assert!(cands.iter().any(|r| r.as_slice() == ["inp", "inn", "vp", "vn", "out", "vn"]));
        // Micro-Cap maxim.lib MAX4231: `1 = IN+ 2 = VSS 3 = IN- 4 = OUT 5 = SHDN 6 = VDD`; MAX4231.asy In+ In- V+ V- OUT SHDN
        let pins = s(&["1", "2", "3", "4", "5", "6"]);
        let c = s(&["* Connections", "*      1  = IN+", "*      2  = VSS", "*      3  = IN-", "*      4  = OUT", "*      5  = SHDN", "*      6  = VDD"]);
        let h = explicit_roles(&c, &pins, Class::Opamp).expect("designations");
        assert_eq!(&h[..4], &["inp", "vn", "inn", "out"]);
        assert_eq!(h[5], "vp");
        let sym = canonical_pin_names(s(&["In+", "In-", "V+", "V-", "OUT", "SHDN"]), Class::Opamp);
        assert!(!symbol_fits_header(&h, &sym, Class::Opamp));
        // a symbol that agrees with the header is kept; pins only one of them names do not count
        assert!(symbol_fits_header(&["inp", "inn", "vp", "vn", "out", "x"], &canonical_pin_names(s(&["IN+", "IN-", "V+", "V-", "OUT", "SHDN"]), Class::Opamp), Class::Opamp));
        assert!(symbol_fits_header(&["inp", "inn", "vp", "vn", "out", "en"], &canonical_pin_names(s(&["IN+", "IN-", "V+", "V-", "OUT", "COMP"]), Class::Opamp), Class::Opamp));
    }

    #[test]
    fn an_op_amp_shutdown_pin_is_also_tried_at_the_negative_supply() {
        // ADA4097-1 `SD`: off at V+ and at 0 V on +-5 V, on at V-
        let pins: Vec<String> = ["IN+", "IN-", "V+", "V-", "OUT", "EN"].iter().map(|s| s.to_string()).collect();
        let c = candidates(Class::Opamp, &pins, None);
        let at = |r: &[&str]| c.iter().position(|x| x.as_slice() == r);
        let high = at(&["inp", "inn", "vp", "vn", "out", "en"]).expect("enable at V+");
        let low = at(&["inp", "inn", "vp", "vn", "out", "vn"]).expect("enable at V-");
        assert!(high < low);
    }

    #[test]
    fn ltspice_symbol_pins_name_numbered_pins() {
        let asy = "Version 4
SymbolType CELL
PIN -144 -48 LEFT 8
PINATTR PinName IN
PINATTR SpiceOrder 1
PIN 144 -48 RIGHT 8
PINATTR PinName OUT
PINATTR SpiceOrder 2
PIN 144 48 RIGHT 8
PINATTR PinName ADJ/SENSE
PINATTR SpiceOrder 3
PIN 0 112 BOTTOM 8
PINATTR PinName GND
PINATTR SpiceOrder 4
PIN -144 48 LEFT 8
PINATTR PinName _SHDN
PINATTR SpiceOrder 5
";
        let names = parse_asy_pins(asy).expect("pins");
        assert_eq!(names, vec!["IN", "OUT", "ADJ/SENSE", "GND", "_SHDN"]);
        let roles: Vec<Option<&str>> = names.iter().map(|n| symbol_role(n, Class::Regulator)).collect();
        assert_eq!(roles, vec![Some("in"), Some("out"), Some("adj"), Some("gnd"), Some("en")]);
        // a gap in SpiceOrder is no symbol of this model
        assert_eq!(parse_asy_pins("PIN 0 0 LEFT 8
PINATTR PinName A
PINATTR SpiceOrder 2
"), None);
        // LT3009-3.3.asy leaves out SpiceOrder 3 (an internal node of the model)
        assert_eq!(
            parse_asy_pins("PIN 0 0 LEFT 8\nPINATTR PinName IN\nPINATTR SpiceOrder 1\nPIN 1 0 LEFT 8\nPINATTR PinName OUT\nPINATTR SpiceOrder 2\nPIN 2 0 LEFT 8\nPINATTR PinName GND\nPINATTR SpiceOrder 4\nPIN 3 0 LEFT 8\nPINATTR PinName _SHDN\nPINATTR SpiceOrder 5\n"),
            Some(vec!["IN".into(), "OUT".into(), "NC".into(), "GND".into(), "_SHDN".into()])
        );
        // op-amp symbol
        assert_eq!(symbol_role("In+", Class::Opamp), Some("inp"));
        assert_eq!(symbol_role("V-", Class::Opamp), Some("vn"));
    }

    #[test]
    fn output_following_the_input_asks_for_a_longer_sweep() {
        let mk = |f: &dyn Fn(f64) -> f64| {
            let x: Vec<f64> = (0..=300).map(|i| i as f64 * 0.05).collect();
            let y: Vec<f64> = x.iter().map(|v| f(*v)).collect();
            let mut p = Plot::default();
            p.x = x;
            p.v.insert("v(bsout)".into(), y);
            p
        };
        // 24 V regulator under a 15 V sweep: output = input - 2 V
        assert!(regulator_tracks_input(&[mk(&|v| (v - 2.0).max(0.0))]));
        // a 5 V regulator: flat at the top
        assert!(!regulator_tracks_input(&[mk(&|v| (v - 0.5).clamp(0.0, 5.0))]));
        // a dead one
        assert!(!regulator_tracks_input(&[mk(&|_| 0.0)]));
        // LT3020-1.2 as in LTspice: 1.2 V from 1.5 V up to 10 V input, then the output follows the input
        let lt = mk(&|v| if v < 1.5 { v * 0.8 } else if v <= 10.0 { 1.2 } else { 1.2 + (v - 10.0) * 2.75 });
        assert!(regulator_tracks_input(&[lt.clone()]));
        let (lvl, slope, a, b) = regulator_plateau(&lt).expect("plateau");
        assert!((lvl - 1.2).abs() < 1e-6 && slope < 1e-3 && a < 2.0 && (b - 10.0).abs() < 0.5, "{lvl} {slope} {a} {b}");
        // a 24 V part under 15 V (input - 2 V) has none
        assert!(regulator_plateau(&mk(&|v| (v - 2.0).max(0.0))).is_none());
    }

    #[test]
    fn regulator_enable_and_feedback_pin_names() {
        // LP5907 `VEN`, TPS731xx `NR/FB`, LP2985 `ON_OFF` (read active low; the bench also tries it high)
        assert_eq!(name_role("VEN", Class::Regulator), Some("en"));
        assert_eq!(name_role("NR/FB", Class::Regulator), Some("adj"));
        assert_eq!(name_role("ON_OFF", Class::Regulator), Some("enl"));
        // LT1580 `POWER` / `CONTROL`
        assert_eq!(name_role("POWER", Class::Regulator), Some("in"));
        assert_eq!(name_role("CONTROL", Class::Regulator), Some("en"));
    }

    #[test]
    fn boost_and_controller_models_that_settle_in_the_dc_bench_are_still_switchers() {
        // the pin lists of the catalog entries that carried an LDO fit (0.8.1): none may be taken for a linear regulator
        let p = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tps61178 = p(&["AGND", "BST", "COMP", "DISDRV", "EN", "FB", "FREQ_SYNC", "ILIMIT", "PGND", "SW", "VCC", "VIN", "VOUT"]);
        let lm5122 = p(&["SLOPE", "RES", "FB", "HO", "LO", "SS", "SW", "PGND", "MODE", "AGND", "BST", "COMP", "SYNC_OUT", "SYNC_RT_IN", "CSN", "CSP", "VCC", "VIN", "UVLO", "OPT", "EP"]);
        assert!(switching_part("TPS61178_TRANS", "TPS61178_TRANS", &tps61178));
        assert!(switching_part("LM5122_TRANS", "LM5122_TRANS", &lm5122));
        assert!(!switching_part("TPS73001_TRANS", "TPS73001_TRANS", &p(&["EN", "FB", "IN", "NR", "OUT", "GND"])), "an LDO keeps its fit");
    }

    #[test]
    fn switching_parts_are_recognised_by_pins_and_by_part_number() {
        let p = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        assert!(switching_pins(&p(&["L", "VIN", "EN", "GND", "VOUT", "FB"])), "TPS6122x");
        assert!(switching_pins(&p(&["VREG", "EN", "RF", "VBST", "MODE", "LL_0", "LL_1", "VIN_0", "GND_0"])), "TPS53355");
        assert!(switching_pins(&p(&["SwC", "SwE", "Osc", "Com", "Inv", "Vcc", "Ipk", "DrC"])), "MC33063");
        assert!(!switching_pins(&p(&["IN", "EN", "OUT", "GND"])));
        let simple = p(&["VIN", "OUT", "GND", "FB", "ON_OFF_N"]);
        assert!(!switching_pins(&simple), "a SIMPLE SWITCHER has no switch-node pin name");
        for n in ["LM2576_TRANS", "LM2596_3P3_TRANS", "LM2574HV_TRANS", "LM2678_AVG", "TPS63031_TRANS", "TPS61220_TRANS", "MC33063A", "uc3843", "UC3845A1", "NCP1200A", "NCP1203D60"] {
            assert!(switching_part(n, n, &simple), "{n}");
        }
        for n in ["LP5907_3P3_TRANS", "LM317", "LM1117-3.3", "LT3008", "TLV75901P_TRANS", "LP2951_N_3P0_TRANS", "LM78L15", "LM2931"] {
            assert!(!switching_part(n, n, &p(&["IN", "EN", "OUT", "GND"])), "{n}");
        }
    }

    #[test]
    fn switching_parts_are_wired_by_their_pin_names() {
        let p = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        // TPS54313: no output pin, the switch node is the output; VIN and VBIAS are inputs, both grounds ground
        let r = switching_roles(&p(&["PH", "RT", "PGND", "PWRGD", "AGND", "VIN", "FSEL", "SS_ENA", "VSENSE", "BOOT", "VBIAS"])).unwrap();
        assert_eq!(r, vec!["out", "x", "gnd", "pg", "gnd", "in", "x", "x", "x", "x", "in"]);
        let r = switching_roles(&p(&["SGND", "PGND", "SS", "FB", "COMP", "SYNC", "AVIN", "EN", "SW", "PVIN", "PGOOD"])).unwrap();
        assert_eq!(r, vec!["gnd", "gnd", "float", "x", "x", "x", "in", "en", "out", "in", "pg"]);
        // an off-line controller with the switch inside: DRAIN is the switch node (and makes it a switching part)
        let ncp = p(&["VCC", "FB", "DRAIN", "GND"]);
        assert!(switching_pins(&ncp));
        assert_eq!(switching_roles(&ncp).unwrap(), vec!["in", "x", "out", "gnd"]);
        // a part with an output pin keeps it and its feedback divider
        assert_eq!(switching_roles(&p(&["VIN", "SW", "VOUT", "FB", "GND"])).unwrap(), vec!["in", "x", "out", "adj", "gnd"]);
        // no ground pin or no switch node and output: no wiring to offer
        assert!(switching_roles(&p(&["VIN", "SW", "FB"])).is_none());
        assert!(switching_roles(&p(&["VIN", "COMP", "FB", "GND"])).is_none());
    }

    #[test]
    fn feedback_divider_is_a_parameter_of_the_regulator_bench() {
        let roles = ["in", "adj", "out"];
        let find = |b: &Bench, n: &str| b.els.iter().find_map(|e| if let El::R { name, r, .. } = e { if name == n { Some(*r) } else { None } } else { None });
        let a = regulator_benches(&roles, 15.0, 8.0);
        assert_eq!((find(&a[0], "RA1"), find(&a[0], "RA2")), (Some(240.0), Some(720.0)));
        let b = regulator_benches_div(&roles, 40.0, 8.0, REG_DIV_FB);
        assert_eq!((find(&b[0], "RA1"), find(&b[1], "RA2")), (Some(3000.0), Some(1000.0)));
        // the 40 V sweep is coarser, same 300 points
        if let Ana::Dc { stop, step, .. } = &b[0].ana {
            assert_eq!(*stop, 40.0);
            assert!((*step - 0.05 * 40.0 / 15.0).abs() < 1e-9);
        } else {
            panic!("dc sweep");
        }
    }

    #[test]
    fn reference_ladder_picks_one_output_pin_at_a_time() {
        let c: Vec<String> = ["* Refer to \"README.DOC\" file for License Statement.  Use of this model", "*  NODE NUMBERS", "*              10.0 V", "*              |  5.0 V", "*              |  |  2.5 V", "*              |  |  |  GND", "*              |  |  |  |  STROBE", "*              |  |  |  |  |  VBG", "*              |  |  |  |  |  |  CAP", "*              |  |  |  |  |  |  |  VIN", "*              |  |  |  |  |  |  |  |"].iter().map(|x| x.to_string()).collect();
        let l = reference_ladders(&c, 8);
        // the 10 V output first (the others are divider taps), then 5 V and 2.5 V
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l[0], vec!["out", "x", "x", "gnd", "x", "x", "x", "in"]);
        assert_eq!(l[1], vec!["x", "out", "x", "gnd", "x", "x", "x", "in"]);
        assert_eq!(l[2], vec!["x", "x", "out", "gnd", "x", "x", "x", "in"]);
        assert!(reference_ladders(&c, 7).is_empty());
    }

    #[test]
    fn a_pinout_row_far_above_the_subcircuit_is_read() {
        let mut t = String::from("* other text\n* PINOUT R1 IN- IN+ V- R2 VO V+ R1\n* PINOUT  1  2   3   4  5  6 7   8\n");
        for k in 0..30 {
            t += &format!("* FEATURE {k}\n");
        }
        t += ".SUBCKT INA326T 1 2 3 4 5 6 7 8\n";
        let c = comments_above(&t, 34);
        assert_eq!((c.len(), c[0].as_str()), (27, "* PINOUT R1 IN- IN+ V- R2 VO V+ R1"));
        let pins: Vec<String> = (1..=8).map(|k| k.to_string()).collect();
        assert_eq!(role_candidates_from_text("INA326T", Class::Opamp, &pins, &c, &[])[0], vec!["x", "inn", "inp", "vn", "x", "out", "vp", "x"]);
    }

    #[test]
    fn a_pinout_row_without_the_word_order_names_the_pins() {
        // INA327: the nodes of the .SUBCKT line are the numbers under the names
        let c: Vec<String> = ["* BEGIN MODEL INA327", "* PINOUT R1_1 IN- IN+ V- EN R2 VO V+ R1_2", "* PINOUT 1    2   3   4  6  7  8  9  10"].iter().map(|s| s.to_string()).collect();
        let pins = pin_names(&["3", "2", "9", "4", "8", "6", "1", "10", "7"]);
        assert_eq!(role_candidates_from_text("INA327", Class::Opamp, &pins, &c, &[])[0], vec!["inp", "inn", "vp", "vn", "out", "en", "x", "x", "x"]);
        assert_eq!(application_links(&pin_labels(&c, &pins)), vec![(6, 7, 2e3)]);
        // nodes of their own: the order of the names
        let own: Vec<String> = (1..=9).map(|k| k.to_string()).collect();
        assert_eq!(role_candidates_from_text("INA327", Class::Opamp, &own, &c, &[])[0], vec!["x", "inn", "inp", "vn", "en", "x", "out", "vp", "x"]);
    }

    #[test]
    fn pinout_order_line_names_numbered_pins() {
        let c: Vec<String> = ["* PINOUT ORDER GNDF GNDS EN IN OUTS OUTF", "* PINOUT ORDER   1    2   3  4   5    6"].iter().map(|x| x.to_string()).collect();
        let n = pinout_order_names(&c, 6).unwrap();
        assert_eq!(n, vec!["GNDF", "GNDS", "EN", "IN", "OUTS", "OUTF"]);
        assert_eq!(canonical_pin_names(n, Class::Reference), vec!["gnd", "gnd", "in", "in", "out", "out"]);
        assert!(pinout_order_names(&c, 5).is_none());
    }

    #[test]
    fn output_ground_of_an_open_collector_comparator_is_a_ground_pin() {
        let c: Vec<String> = ["* CONNECTIONS:   NON-INVERTING INPUT", "*                | INVERTING INPUT", "*                | | POSITIVE POWER SUPPLY", "*                | | | NEGATIVE POWER SUPPLY", "*                | | | | OPEN COLLECTOR OUTPUT", "*                | | | | | OUTPUT GROUND", "*                | | | | | |"].iter().map(|x| x.to_string()).collect();
        assert_eq!(ladder_roles(&c, 6), Some(vec!["inp", "inn", "vp", "vn", "out", "gnd"]));
    }

    #[test]
    fn short_ladder_gives_the_maxim_comparator_pins() {
        let c: Vec<String> = ["*   ====>      REFER TO MAX962 DATA SHEET       <==== ", "*", "* connections:   +IN", "*                | -IN", "*                | | V+ ", "*                | | | V-", "*                | | | |       ", "*                | | | |  ", "*                | | | |    GND  QOUT QOUTCOMP ", "*                | | | |    |    |    | "].iter().map(|x| x.to_string()).collect();
        // "connections:   +IN": the first label follows a heading
        assert_eq!(ladder_labels(&c), vec!["+in", "-in", "v+", "v-", "gnd", "qout", "qoutcomp"]);
        let c2: Vec<String> = ["* connections:", "*   +IN", "*                | -IN", "*                | | V+ ", "*                | | | V-", "*                | | | | LE", "*                | | | | | GND QOUT QOUTCOMP"].iter().map(|x| x.to_string()).collect();
        assert_eq!(short_ladder_roles(&c2, 8, Class::Comparator), Some(vec!["inp", "inn", "vp", "vn", "x", "gnd", "out", "x"]));
        let cands = candidates(Class::Comparator, &(1..=8).map(|i| i.to_string()).collect::<Vec<_>>(), short_ladder_roles(&c2, 8, Class::Comparator));
        assert_eq!(cands[0], vec!["inp", "inn", "vp", "vn", "x", "gnd", "out", "x"]);
        // the first latch-enable guess: pin 5 to ground
        assert_eq!(cands[1], vec!["inp", "inn", "vp", "vn", "gnd", "gnd", "out", "x"]);
        assert!(cands.contains(&vec!["inp", "inn", "vp", "vn", "en", "gnd", "out", "en"]));
    }

    #[test]
    fn ttl_level_comparator_output_passes() {
        let m = |l: f64, h: f64| -> BTreeMap<String, f64> { [("vol".to_string(), l), ("voh".to_string(), h), ("vth".to_string(), 2.5)].into_iter().collect() };
        // MAX9011: VOH 2.9 V, VOL 0.5 V at 5 V
        assert!(comparator_ok_at(&m(0.5, 2.9), 5.0, 2.5));
        assert!(comparator_ok_at(&m(0.05, 5.0), 5.0, 2.5));
        // an output stuck half way, or one that does not swing, is no comparator
        assert!(!comparator_ok_at(&m(2.0, 3.0), 5.0, 2.5));
        assert!(!comparator_ok_at(&m(2.9, 2.9), 5.0, 2.5));
    }

    fn pin_names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn single_input_comparator_is_judged_on_the_swing_inside_the_sweep() {
        let m = |l: f64, h: f64, t: f64| -> BTreeMap<String, f64> { [("vol".to_string(), l), ("voh".to_string(), h), ("vth".to_string(), t)].into_iter().collect() };
        let roles = ["vp", "vn", "vn", "sig", "out"];
        assert_eq!(comparator_kind(&roles), CompKind::Single);
        // MAX9645: inverting, 0.2 V internal reference: high below it, low above it
        assert!(comparator_ok_roles(&m(5.0, 0.0, 0.2), 5.0, 0.0, &roles));
        // MAX9060: non-inverting, 1.236 V
        assert!(comparator_ok_roles(&m(0.05, 5.0, 1.236), 5.0, 0.0, &roles));
        // the same numbers on the two-input bench: the threshold is 2.5 V away from mid-supply
        assert!(!comparator_ok_roles(&m(0.05, 5.0, 1.236), 5.0, 0.0, &["inp", "inn", "vp", "vn", "out"]));
        // an output that never switches (both ends the same), or one that crosses at the end of the sweep, is no comparator
        assert!(!comparator_ok_roles(&m(5.0, 5.0, 2.5), 5.0, 0.0, &roles));
        assert!(!comparator_ok_roles(&m(0.05, 5.0, 0.0), 5.0, 0.0, &roles));
        // a swing of 0.3 V is no logic output
        assert!(!comparator_ok_roles(&m(2.4, 2.7, 1.0), 5.0, 0.0, &roles));
    }

    #[test]
    fn a_pin_tied_beside_the_supply_keeps_the_pin_ladder() {
        let lines = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        // OPA547: the current limit pin goes to V-
        let h = lines("* CONNECTIONS:  NON-INVERTING INPUT\n*  | INVERTING INPUT\n*  | | CURRENT LIMIT ADJUST\n*  | | | NEGATIVE POWER SUPPLY\n*  | | | | POSITIVE POWER SUPPLY\n*  | | | | | OUTPUT\n*  | | | | | | ENABLE/STATUS");
        assert_eq!(bar_ladder_roles(&h, 7, Class::Opamp).unwrap(), ["inp", "inn", "vn", "vn", "vp", "out", "en"]);
        // EL2022: the output transistors have supply pins of their own
        let h = lines("* Connections:  +input\n*  | -input\n*  |  |  +Vcc\n*  |  |  | Vcc coll   -\n*  |  |  |  |  -Vcc\n*  |  |  |  |  | -Vcc coll\n*  |  |  |  |  |  |  output");
        assert_eq!(bar_ladder_roles(&h, 7, Class::Opamp).unwrap(), ["inp", "inn", "vp", "vp", "vn", "vn", "out"]);
    }

    #[test]
    fn dual_channel_names_give_the_first_channel_its_roles() {
        // NJM4560 / NJM062: the names carry the channel (`-IN1`, `OUT1`); positional Boyle roles put the output on a supply and parked it at a rail
        let pins: Vec<String> = ["OUT1", "-IN1", "+IN1", "VEE", "+IN2", "-IN2", "OUT2", "VCC"].iter().map(|s| s.to_string()).collect();
        assert_eq!(candidates(Class::Opamp, &pins, None)[0], vec!["out", "inn", "inp", "vn", "x", "x", "x", "vp"]);
    }

    #[test]
    fn single_input_bench_sweeps_the_supply_range_without_a_reference() {
        let b = comparator_benches_at(&["vp", "vn", "vn", "sig", "out"], 5.0, 0.0);
        let thr = b[0].spice_lines('X', "DUT");
        assert!(thr.iter().any(|l| l.starts_with(".dc VIN 0 5 5e-3")), "{thr:?}");
        assert!(!thr.iter().any(|l| l.contains("VREF")), "{thr:?}");
        // the signal pin is the swept source, the other ground pin is the ground
        assert!(thr.iter().any(|l| l.starts_with("XDUT bsvp 0 0 bsinp bsout")), "{thr:?}");
        let step = b[1].spice_lines('X', "DUT");
        assert!(step.iter().any(|l| l.starts_with("VIN") && l.contains("PULSE(0 5 ")), "{step:?}");
        // split supplies sweep from the negative rail
        let b2 = comparator_benches_at(&["vp", "vn", "sig", "out"], 5.0, -5.0);
        assert!(b2[0].spice_lines('X', "DUT").iter().any(|l| l.starts_with(".dc VIN -5 5 ")));
    }

    #[test]
    fn follower_window_finds_the_input_range_of_a_one_sided_input_pair() {
        // PMOS-input shaped (NJU7019 on ±2.5 V): follows from the negative rail up to about 0 V, flat above
        let x: Vec<f64> = (0..=20).map(|k| -2.4 + 0.2 * k as f64).collect();
        let y: Vec<f64> = x.iter().map(|&v| if v <= 0.0 { v - 0.01 } else { 0.06 }).collect();
        let p = wave(x, &[("v(bsout)", y)]);
        let c = follower_window(&p, 0.5).expect("a stretch where it follows");
        assert!((-2.4..=-0.5).contains(&c) && (c + 1.2).abs() < 0.3, "{c}");
        // a part that never follows, and one that follows over less than 2 d
        let x: Vec<f64> = (0..=20).map(|k| -2.0 + 0.2 * k as f64).collect();
        assert!(follower_window(&wave(x.clone(), &[("v(bsout)", vec![0.0; 21])]), 0.5).is_none());
        let y: Vec<f64> = x.iter().map(|&v| if (v + 1.0).abs() < 0.3 { v } else { 3.0 }).collect();
        assert!(follower_window(&wave(x, &[("v(bsout)", y)]), 0.5).is_none());
    }

    #[test]
    fn follower_benches_take_the_input_bias_and_the_sweep_points() {
        let b = opamp_benches_cm(&["inp", "inn", "vp", "vn", "out"], 2.5, -2.5, 1e-3, 0.5, 0.0, -1.25, 20);
        let l = b[0].spice_lines('X', "DUT");
        assert!(l.iter().any(|s| s.starts_with("VIN") && s.contains("-1.25")), "{l:?}");
        assert!(l.iter().any(|s| s.starts_with(".dc VIN -3 3 0.3")), "{l:?}");
        // the default bench is the mid-supply one with 100 points
        let d = opamp_benches_rf(&["inp", "inn", "vp", "vn", "out"], 2.5, -2.5, 1e-3, 0.5, 0.0);
        assert!(d[0].spice_lines('X', "DUT").iter().any(|s| s.starts_with(".dc VIN -3 3 0.06")));
    }

    #[test]
    fn a_device_class_fit_read_on_a_header_named_pin_order_is_rejected() {
        // LM124/TEMP: the CONNECTIONS block names 1 non-inv, 2 inv, 3A V+, 4A V-, 5 out, 100 gnd; the op-amp bench
        // read the output as a supply and fitted the 65.6 MHz wrong reading. The header's pin map decides, as in the
        // op-amp family (a wrong pin map gives a wrong live part, worse than none).
        let header: Vec<String> = [
            "* CONNECTIONS: NON-INVERTING INPUT",
            "* | INVERTING INPUT",
            "* | | POSITIVE POWER SUPPLY",
            "* | | | NEGATIVE POWER SUPPLY",
            "* | | | | OUTPUT",
            "* | | | | | GND(REFERENCE)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let pins: Vec<String> = ["1", "2", "3A", "4A", "5", "100"].iter().map(|s| s.to_string()).collect();
        let stated = stated_pin_roles(&header, &pins, Class::Opamp).expect("the header states the roles");
        assert_eq!(stated, vec!["inp", "inn", "vp", "vn", "out", "gnd"]);
        assert!(roles_follow_header(&header, &pins, &stated), "the stated order is recognised");
        assert!(!roles_follow_header(&header, &pins, &["inp", "inn", "out", "vp", "vn", "x"]), "the wrong pin map is rejected");
        assert!(roles_follow_header(&[], &pins, &["inp", "inn", "out", "vp", "vn", "x"]), "a header that names no roles leaves the pins to the bench");
    }

    #[test]
    fn opamp_and_comparator_errors_are_ratios_of_the_limits() {
        // the limits: open-loop gain 3 dB, GBW 10 %, PM 10 deg, slew 15 %, supply current 20 %, offset 0.5 mV,
        // CMRR / PSRR 6 dB, swing 100 mV or 5 % of the supply, comparator delay 25 %, output levels 5 %
        assert_eq!(swing_limit(5.0, -5.0), 0.5); // 5 % of 10 V
        assert_eq!(swing_limit(1.0, -1.0), 0.1); // 5 % of 2 V is below 100 mV: 100 mV
        let v: BTreeMap<String, f64> = [
            ("a0_db", 100.0),
            ("gbw", 1e6),
            ("pm", 60.0),
            ("slew", 1e6),
            ("iq", 1e-3),
            ("vos", 1e-3),
            ("vout_max", 4.5),
            ("vout_min", -4.5),
            ("cmrr_db", 90.0),
            ("psrr_db", 80.0),
        ]
        .iter()
        .map(|(k, x)| (k.to_string(), *x))
        .collect();
        // each measurement exactly at its limit
        let o: BTreeMap<String, f64> = [
            ("a0_db", 103.0),
            ("gbw", 1.1e6),
            ("pm", 50.0),
            ("slew", 0.85e6),
            ("iq", 1.2e-3),
            ("vos", 1.5e-3), // 0.5 mV off: the absolute offset limit
            ("vout_max", 4.4), // 0.1 V low on a +-5 V supply (limit 0.5 V): 0.2 of the limit
            ("vout_min", -4.5),
            ("cmrr_db", 84.0),
            ("psrr_db", 74.0),
        ]
        .iter()
        .map(|(k, x)| (k.to_string(), *x))
        .collect();
        let n = opamp_norm(&o, &v, 5.0, -5.0);
        for k in ["a0_db", "gbw", "pm_deg", "slew", "iq", "vos_v", "cmrr_db", "psrr_db"] {
            assert!((n[k] - 1.0).abs() < 1e-9, "{k} = {}", n[k]);
        }
        // swing: 0.1 V off on a +-5 V supply is 0.1 / 0.5 = 0.2 of the limit; 0.15 V off at +-1 V is 1.5 of the 100 mV
        assert!((n["swing"] - 0.2).abs() < 1e-9, "swing {}", n["swing"]);
        let mut o2 = o.clone();
        o2.insert("vout_max".into(), 4.35);
        assert!((opamp_norm(&o2, &v, 1.0, -1.0)["swing"] - 1.5).abs() < 1e-9);
        // a missing measurement is not judged (the map has no entry)
        let mut v_no_cmrr = v.clone();
        v_no_cmrr.remove("cmrr_db");
        assert!(!opamp_norm(&o, &v_no_cmrr, 5.0, -5.0).contains_key("cmrr_db"));

        // comparator: delay 25 %, output levels 5 % of the supply (0.25 V at 5 V), threshold within the existing 100 mV
        let cv: BTreeMap<String, f64> = [("tpd", 100e-9), ("voh", 5.0), ("vol", 0.05), ("vth", 2.5)].iter().map(|(k, x)| (k.to_string(), *x)).collect();
        let co: BTreeMap<String, f64> = [("tpd", 125e-9), ("voh", 4.75), ("vol", 0.3), ("vth", 2.6)].iter().map(|(k, x)| (k.to_string(), *x)).collect();
        let cn = comparator_norm(&co, &cv, 5.0, 0.0);
        for k in ["tpd", "voh", "vol", "vth"] {
            assert!((cn[k] - 1.0).abs() < 1e-9, "{k} = {}", cn[k]);
        }
    }

    #[test]
    fn benches_read_cmrr_psrr_and_output_current() {
        // the three extra op-amp benches: CMRR at 1 kHz (difference amplifier on 100 kOhm), PSRR at 1 kHz (V+ AC 1 V),
        // output current into 2 Ohm to mid-supply
        let b = opamp_benches_cm(&["inp", "inn", "out", "vp", "vn"], 5.0, -5.0, 1e-3, 0.5, 0.0, 0.0, 100);
        assert_eq!(b.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["swing", "openloop", "zout", "step", "cmrr", "psrr", "isc"]);
        let cm = b[4].spice_lines('X', "DUT").join("\n");
        assert!(cm.contains("VCM bsvcm 0 DC 0 AC 1"), "{cm}");
        assert!(cm.contains("R1 bsvcm bsinp 1e5") && cm.contains("R4 bsout bsinn 1e5"), "{cm}");
        let ps = b[5].spice_lines('X', "DUT").join("\n");
        assert!(ps.contains("VP bsvp 0 DC 5 AC 1"), "{ps}");
        let isc = b[6].spice_lines('X', "DUT").join("\n");
        assert!(isc.contains("RL bsout bsmid 2") && isc.contains("VMID bsmid 0 DC 0"), "{isc}");
        // measures: CMRR 100 dB, PSRR 80 dB, output current 100 mA source / 50 mA sink from the 2 Ohm load
        let ac = |mag: f64| Plot { x: vec![1000.0, 10000.0], v: Default::default(), c: [("v(bsout)".to_string(), vec![(mag, 0.0); 2])].into_iter().collect(), warnings: vec![] };
        let iscp = Plot { x: vec![-1.0, 0.0, 1.0], v: [("v(bsout)".to_string(), vec![-0.1, 0.0, 0.2])].into_iter().collect(), c: Default::default(), warnings: vec![] };
        let plots = vec![Plot::default(), Plot::default(), Plot::default(), Plot::default(), ac(1e-5), ac(1e-4), iscp];
        let m = opamp_measures_full(&plots, 5.0, -5.0, 0.0);
        assert!((m["cmrr_db"] - 100.0).abs() < 1e-6, "{m:?}");
        assert!((m["psrr_db"] - 80.0).abs() < 1e-6, "{m:?}");
        assert!((m["isc"] - 0.1).abs() < 1e-9 && (m["isc_sink"] - 0.05).abs() < 1e-9, "{m:?}");
        // an ideal part (a common-mode error below 120 dB) is not recorded: the benches cannot resolve it
        let plots = vec![Plot::default(), Plot::default(), Plot::default(), Plot::default(), ac(1e-9), ac(2e-6), Plot::default()];
        let m = opamp_measures_full(&plots, 5.0, -5.0, 0.0);
        assert!(!m.contains_key("cmrr_db") && m.contains_key("psrr_db"), "{m:?}");
        assert!((m["psrr_db"] + 20.0 * (2e-6f64).log10()).abs() < 1e-6, "{m:?}");
        // the comparator's output-drive bench: pull-up 2 V above V+
        let c = comparator_benches_at(&["inp", "inn", "out", "vp", "vn"], 5.0, 0.0);
        assert_eq!(c.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["threshold", "step", "od"]);
        assert!(c[2].spice_lines('X', "DUT").join("\n").contains("VHI bsvhi 0 DC 7"), "{:?}", c[2].spice_lines('X', "DUT"));
        // PSpice-validated comparators keep two benches (their result slicing counts two per pin order)
        assert_eq!(comparator_benches(&["inp", "inn", "out", "vp", "vn"]).len(), 2);
    }

    #[test]
    fn coarse_swing_sweeps_still_reach_past_the_rails() {
        // The deck prints the step with 12 significant digits: 11/12 = 0.916666666667 is a hair too long, so
        // ngspice's (stop - start) / step gives 11 and the sweep ends at 4.583 V, below the 4.95 V output clamp.
        // An OPGND swing sweep at 12 points read vout_max 4.583 V against its 4.925 V rail that way; every sweep
        // that goes past the rails must actually pass them.
        for pts in [12usize, 13, 14, 16, 20, 30, 100] {
            let b = opamp_benches_cm(&["inp", "inn", "vp", "vn", "out"], 5.0, -5.0, 1e-3, 0.5, 0.0, 2.25, pts);
            let l = b[0].spice_lines('X', "DUT");
            let dc = l.iter().find(|s| s.starts_with(".dc VIN")).unwrap_or_else(|| panic!("no .dc line: {l:?}"));
            let t: Vec<f64> = dc.split_whitespace().skip(2).map(|x| x.parse().unwrap()).collect();
            let (start, stop, step) = (t[0], t[1], t[2]);
            let last = start + ((stop - start) / step).floor() * step;
            assert!(last >= 5.0 - 1e-9 && last <= stop + 1e-9, "pts {pts}: {dc} ends at {last}");
        }
    }

    fn wave(x: Vec<f64>, series: &[(&str, Vec<f64>)]) -> Plot {
        Plot { x, v: series.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(), c: Default::default(), warnings: vec![] }
    }

    #[test]
    fn differential_output_is_judged_on_the_difference() {
        // TLV3604 shaped: OUT+ 1.07 -> 1.44 V, OUT- 1.44 -> 1.07 V while the input crosses 2.5 V
        let x: Vec<f64> = (0..11).map(|i| 2.0 + 0.1 * i as f64).collect();
        let op: Vec<f64> = x.iter().map(|v| if *v < 2.5 { 1.07 } else { 1.44 }).collect();
        let on: Vec<f64> = x.iter().map(|v| if *v < 2.5 { 1.44 } else { 1.07 }).collect();
        let p = wave(x, &[("v(bsout)", op), ("v(bsoutn)", on)]);
        let roles = ["inp", "inn", "vp", "vn", "out", "outn"];
        assert_eq!(comparator_kind(&roles), CompKind::Diff);
        let m = comparator_measures_for(&[p.clone()], &roles);
        assert!((m["vol"] + 0.37).abs() < 1e-9 && (m["voh"] - 0.37).abs() < 1e-9, "{m:?}");
        assert!((m["vth"] - 2.5).abs() < 0.06, "{m:?}");
        assert!(comparator_ok_roles(&m, 5.0, 0.0, &roles));
        // the same plot judged on OUT+ alone is a 0.37 V swing: not a logic comparator
        let single = comparator_measures_for(&[p], &["inp", "inn", "vp", "vn", "out", "x"]);
        assert!(!comparator_ok_roles(&single, 5.0, 0.0, &["inp", "inn", "vp", "vn", "out", "x"]));
        // a pair that stays on one side (output stuck) does not pass
        let stuck: BTreeMap<String, f64> = [("vol".to_string(), 0.4), ("voh".to_string(), 0.8), ("vth".to_string(), 2.5)].into_iter().collect();
        assert!(!comparator_ok_roles(&stuck, 5.0, 0.0, &roles));
        // a difference of 50 mV is no LVDS / LVPECL swing
        let small: BTreeMap<String, f64> = [("vol".to_string(), -0.05), ("voh".to_string(), 0.05), ("vth".to_string(), 2.5)].into_iter().collect();
        assert!(!comparator_ok_roles(&small, 5.0, 0.0, &roles));
    }

    #[test]
    fn wide_scan_accepts_a_single_input_part_only_when_every_pin_is_explained() {
        // MAX9645: VCC GND GND IN OUT with IN the signal, OUT the output, VCC / GND on the supplies
        let allow = [Allow::Fixed("vp"), Allow::VnOrGnd, Allow::VnOrGnd, Allow::Any, Allow::Fixed("out")];
        assert_eq!(unexplained_pins(&allow, &[0, 1, 4, 3]), 0);
        // the same with a numbered pin left over: it could be the second input
        let allow = [Allow::Fixed("vp"), Allow::VnOrGnd, Allow::Any, Allow::Any, Allow::Fixed("out")];
        assert_eq!(unexplained_pins(&allow, &[0, 1, 4, 3]), 1);
        // TLV7041 sub-block `1 2 OUT VDD VSS`: pin 2 is a second input, and a named OUT left unused is no output
        let allow = [Allow::Any, Allow::Any, Allow::Fixed("out"), Allow::Fixed("vp"), Allow::Fixed("vn")];
        assert_eq!(unexplained_pins(&allow, &[3, 4, 1, 0]), 1);
        assert_eq!(unexplained_pins(&allow, &[3, 4, 2, 0]), 1);
    }

    #[test]
    fn header_pinout_rows_give_main_orders() {
        // LT1015: `* Pinout (Same as IC): INA REF INB LATCH OUTB GND OUTA V+` -> channel B: INB, REF, OUTB, GND, V+
        let lt = vec!["* Pinout (Same as IC): INA REF INB LATCH OUTB GND OUTA V+".to_string()];
        let pins: Vec<String> = (1..=8).map(|i| i.to_string()).collect();
        let o = header_pinout_orders(&lt, pins.len(), Class::Comparator);
        assert_eq!(o[0], vec!["x", "inn", "inp", "x", "out", "vn", "x", "vp"]);
        // MAX954: the Maxim connection diagram -> AMPIN+, AMPIN-, +V, -V, AMPOUT (in subckt pin order)
        let mx: Vec<String> = [
            "* connections:   AMPIN+(3)",
            "*                |  AMPIN-(2) COMPIN+(5)",
            "*                |  |         |   IN-(6) +V(8) -V(4)",
            "*                |  |         |    |     |     |",
            "*                |  |         |    |     |     |   AMPOUT(1)",
            "*                |  |         |    |     |     |   |   COMPOUT(7)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let o = header_pinout_orders(&mx, 8, Class::Comparator);
        assert_eq!(o[0], vec!["inp", "inn", "x", "x", "vp", "vn", "out", "x"]);
        // a header with no name row and no diagram gives nothing
        assert!(header_pinout_orders(&["* a plain model".to_string()], 8, Class::Comparator).is_empty());
    }

    #[test]
    fn lvpecl_and_single_input_pins_get_candidates() {
        // TLV3604: OUT- is the complementary output
        let pins = pin_names(&["IN+", "IN-", "VCC", "VEE", "OUT+", "OUT-"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert_eq!(c[0], vec!["inp", "inn", "vp", "vn", "out", "x"]);
        assert!(c.contains(&vec!["inp", "inn", "vp", "vn", "out", "outn"]), "{c:?}");
        // TLV3605: separate input / output supplies, latch pin, shutdown
        let pins = pin_names(&["IN+", "IN-", "LEHY", "SHDN", "VCCI", "VCCO", "VEE", "OUT+", "OUT-"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert_eq!(c[0], vec!["inp", "inn", "x", "en", "vp", "vp", "vn", "out", "x"]);
        assert!(c.iter().any(|r| r[8] == "outn" && r[2] == "gnd"), "{c:?}");
        // MAX9645: one signal pin IN, internal reference
        let pins = pin_names(&["VCC", "GND", "GND", "IN", "OUT"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert!(c.contains(&vec!["vp", "vn", "vn", "sig", "out"]), "{c:?}");
        // TLV6700: two channels (INA+ / INB-) with internal references: one of the inputs is the signal, the other floats or is tied
        let pins = pin_names(&["INA+", "INB-", "VDD", "GND", "OUTA", "OUTB"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert!(c.contains(&vec!["sig", "x", "vp", "vn", "out", "x"]), "{c:?}");
        assert!(c.contains(&vec!["x", "sig", "vp", "vn", "out", "x"]), "{c:?}");
        // TLV1805: SHDN is active high, so the tie-low order must be tried as well
        let pins = pin_names(&["IN+", "IN-", "SHDN", "V+", "V-", "OUT"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert_eq!(c[0], vec!["inp", "inn", "en", "vp", "vn", "out"]);
        assert!(c.contains(&vec!["inp", "inn", "gnd", "vp", "vn", "out"]), "{c:?}");
        // a behavioural comparator with one rail pin and no positive supply
        let pins = pin_names(&["out", "inp", "inm", "vss"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert!(c.contains(&vec!["out", "inp", "inn", "vn"]), "{c:?}");
        // an ordinary IN+ / IN- comparator gets no such variants
        let pins = pin_names(&["IN+", "IN-", "V+", "V-", "OUT"]);
        let c = candidates(Class::Comparator, &pins, None);
        assert!(c.iter().all(|r| !r.contains(&"sig") && !r.contains(&"outn")), "{c:?}");
    }

    #[test]
    fn numbered_regulator_pins_get_enable_and_sense_connected() {
        // LT176x: 1 OUT, 2 SENSE, 3 GND, 4 BYP, 5 SHDN, 8 IN (numbers in a different order of six): the first guess has the output on pin 1,
        // the input on the last, and a shut-down pin tied high is among the early orders
        let pins: Vec<String> = ["1", "2", "3", "4", "5", "6"].iter().map(|x| x.to_string()).collect();
        let c = candidates(Class::Regulator, &pins, None);
        assert!(c[0].contains(&"in") && c[0].contains(&"out") && c[0].contains(&"gnd"), "{:?}", c[0]);
        assert_eq!(c[0][0], "out");
        assert_eq!(c[0][5], "in");
        assert!(c.iter().take(60).any(|r| r.contains(&"en")), "no order ties a pin to the input");
    }

    #[test]
    fn nominal_vout_of_lt_ldo_names_with_underscore() {
        assert_eq!(nominal_vout("LT1761_33"), Some(3.3));
        assert_eq!(nominal_vout("LT1763_15"), Some(1.5));
        assert_eq!(nominal_vout("LT1962_25"), Some(2.5));
        assert_eq!(nominal_vout("LT1761_5"), Some(5.0));
        assert_eq!(nominal_vout("LT176150"), Some(5.0));
        assert_eq!(nominal_vout("LT176120"), Some(2.0));
        assert_eq!(nominal_vout("LP5907_3P8"), Some(3.8));
    }

    #[test]
    fn nominal_vout_of_78xx_and_79xx_names() {
        for (n, v) in [("MC7805C", 5.0), ("LM7812-1", 12.0), ("LM7815C", 15.0), ("LM7905-08", 5.0), ("LM7909-24", 9.0), ("UA7812C", 12.0), ("78L12", 12.0), ("MC78L05_IC", 5.0), ("7815", 15.0), ("LM7912C", 12.0)] {
            assert_eq!(nominal_vout(n), Some(v), "{n}");
        }
        // other numbers are no output voltage
        assert_eq!(nominal_vout("LT1784"), None);
        assert_eq!(nominal_vout("TPS7133Q"), None);
        assert_eq!(nominal_vout("LM317"), None);
    }

    #[test]
    fn ground_named_pin_may_be_an_unused_reference() {
        // `gnd` of the K140UD* models (`gnd 1 2 3 4 5`) sits next to separate supplies; the pin named GndPin stays a ground
        assert_eq!(pin_allow("gnd", Class::Opamp), Allow::VnOrGnd);
        // THS6212: a GND pin beside VEE is at 0 V, alone it is the negative supply
        let p = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let c = candidates(Class::Opamp, &p("D1_IN+ D1_OUT D1_FB D2_IN+ D2_OUT D2_FB VCC VEE BIAS-1 BIAS-2 GND"), None);
        assert!(c[0][6..] == ["vp", "vn", "x", "x", "gnd"], "{:?}", c[0]);
        assert_eq!(candidates(Class::Opamp, &p("IN+ IN- VCC GND OUT"), None)[0], ["inp", "inn", "vp", "vn", "out"]);
        assert!(can_role(Allow::VnOrGnd, "vn") && !can_role(Allow::VnOrGnd, "out"));
        assert_eq!(pin_allow("GndPin", Class::Opamp), Allow::Fixed("gnd"));
        assert_eq!(pin_allow("VCC", Class::Opamp), Allow::Fixed("vp"));
        // regulators keep their ground
        assert_eq!(pin_allow("gnd", Class::Regulator), Allow::Fixed("gnd"));
    }

    #[test]
    fn scan_response_reads_polarity_and_swing() {
        let mut p = Plot::default();
        p.x = (0..5).map(|i| i as f64).collect();
        p.v.insert("v(bsp3)".into(), vec![-4.9, -4.9, 0.0, 4.9, 4.9]);
        p.v.insert("v(bsp4)".into(), vec![4.9, 4.9, 0.0, -4.9, -4.9]);
        p.v.insert("v(bsp5)".into(), vec![0.0, 0.01, 0.02, 0.03, 0.04]);
        let r = scan_responses(&p, 6, 0, 1, 2, 4.0);
        assert_eq!(r, vec![(3, 1), (4, -1)]);
    }

    /// The gain scan finds the pins of a scrambled op-amp macromodel (`gnd` unused, supplies on 3 and 4, output on 5, inverting input on 1).
    #[test]
    fn gain_scan_finds_the_pins_of_a_numbered_model_with_a_ground_pin() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-models-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("scan.lib");
        std::fs::write(&f, ".subckt OPX gnd 1 2 3 4 5
G1 0 10 2 1 1m
R1 10 0 1e8
C1 10 0 159.15p
E1 11 0 10 0 1
RO 11 5 50
IQ 3 4 1m
.ends
").unwrap();
        let job = Job { id: "t".into(), mpn: "OPX".into(), kind: "opamp".into(), ty: "subckt".into(), path: f, line: 1, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let mut w = Worker::new(vec![]);
        let o = w.validate(&job);
        assert_eq!(o.status, "works", "{o:?}");
        assert!(o.m["gbw"] > 5e5, "{:?}", o.m);
        assert!(o.ms < 20_000, "{}", o.ms);
    }

    #[test]
    fn vtemp_pin_is_read_from_the_header() {
        let pins: Vec<String> = ["20", "10", "30", "50"].iter().map(|s| s.to_string()).collect();
        let c = vec!["*20=DRAIN 10=GATE 30=SOURCE 50=VTEMP".to_string()];
        assert_eq!(vtemp_pin_indices(&c, &pins), vec![3]);
        let c2 = vec!["* 50 = VTEMP".to_string(), "* 99=VTEMP".to_string()];
        assert_eq!(vtemp_pin_indices(&c2, &pins), vec![3]);
        assert!(vtemp_pin_indices(&["* nothing here".to_string()], &pins).is_empty());
    }

    #[test]
    fn reference_voltage_from_the_part_name() {
        for (n, v) in [("LT1004-2.5", 2.5), ("LT1004-1.2", 1.2), ("LM4040D20", 2.048), ("LM4040C25_TRANS", 2.5), ("LM4040_NA2P048", 2.048), ("LM4050A25_TRANS", 2.5), ("REF3225", 2.5), ("REF3220", 2.048), ("REF3312", 1.25), ("REF5045", 4.5), ("REF5010", 10.0), ("ref5010_2", 10.0), ("REF195", 5.0), ("REF194G_AD", 4.5), ("REF02A", 5.0), ("REF01", 10.0), ("ADR3425", 2.5), ("ADR4525", 2.5), ("LT1790-4096", 4.096), ("LT6656-2.5", 2.5), ("LT6654-3.3", 3.3), ("LT1021-10", 10.0), ("REF4132_2V5", 2.5)] {
            let got = reference_nominal(n).unwrap_or_else(|| panic!("{n}"));
            assert!((got - v).abs() < 1e-9, "{n}: {got}");
        }
        // adjustable, selectable and unnumbered parts say nothing
        for n in ["LM4041_N_ADJC1P233", "AD584", "TL431", "LT1009", "LP3470A263", "REF7025"] {
            assert!(reference_nominal(n).is_none(), "{n}: {:?}", reference_nominal(n));
        }
    }

    #[test]
    fn the_header_of_a_differential_amplifier_names_both_outputs() {
        let h = |rows: &[&str]| rows.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ths4503 = h(&["* connections:   non-inverting input", "*                | inverting input", "*                | | positive power supply", "*                | | | negative power supply", "*                | | | | outputn", "*                | | | | | outputp", "*                | | | | | | Vocm", "*                | | | | | | |"]);
        assert_eq!(gain::fda_ladder(&ths4503, 7), Some(vec!["inp", "inn", "vp", "vn", "outn", "out", "vocm"]));
        assert_eq!(bar_ladder_roles(&ths4503, 7, Class::Opamp), Some(vec!["inp", "inn", "vp", "vn", "x", "out", "x"]));
        let ths7530 = h(&["* CONNECTIONS:      NON-INVERTING INPUT", "*  | INVERTING INPUT", "*  |  | POSITIVE POWER SUPPLY", "*  |  |  | NEGATIVE POWER SUPPLY", "*  |  |  |  | NEGATIVE OUTPUT", "* |  |  |  |  |  POSITIVE OUTPUT", "* |  |  |  |  |  |  VOCM INPUT", "* |  |  |  |  |  |  |  GAIN INPUT", "* |  |  |  |  |  |  |  | "]);
        assert_eq!(bar_ladder_roles(&ths7530, 8, Class::Opamp), Some(vec!["inp", "inn", "vp", "vn", "x", "out", "x", "x"]));
        let lmh6554 = pin_names(&["vcc1", "vcc2", "vee1", "vee2", "vip", "vim", "vop", "vom", "fbp", "fbm", "vcm", "ven"]);
        assert_eq!(gain::fda_roles(&lmh6554), Some(vec!["vp", "vp", "vn", "vn", "inp", "inn", "out", "outn", "x", "x", "vocm", "en"]));
        // an op-amp's ladder has one output
        assert_eq!(gain::fda_ladder(&h(&["* non-inverting input", "* | inverting input", "* | | positive supply", "* | | | negative supply", "* | | | | output"]), 5), None);
    }

    #[test]
    fn an_amplifier_names_the_resistors_it_needs() {
        let header = |rows: &[&str]| rows.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let h = header(&["*      1  = RS+", "*      2  = RS-", "*      3  = SHDN", "*      4  = GND", "*      5  = OUT", "*      6  = FB", "*      7  = REFIN", "*      8  = VCC"]);
        let pins: Vec<String> = (1..=8).map(|k| k.to_string()).collect();
        let l = pin_labels(&h, &pins);
        assert_eq!((l[2].as_str(), l[5].as_str()), ("SHDN", "FB"));
        assert_eq!(stated_pin_roles(&h, &pins, Class::Opamp), Some(vec!["inp", "inn", "en", "vn", "out", "x", "x", "vp"]));
        assert_eq!(application_links(&l), vec![(4, 5, 10e3), (5, 6, 1e3)]);
        let own = pin_names(&["EN/CAL", "VDD", "VFG", "VIM", "VIP", "VOUT", "VREF", "VSS"]);
        assert_eq!(application_links(&pin_labels(&[], &own)), vec![(5, 2, 10e3), (2, 6, 1e3)]);
        assert_eq!(name_role("EN/CAL", Class::Opamp), Some("en"));
        for row in ["* PINOUT R1 IN- IN+ V- R2 VO V+ R1", "* PINOUT R1_1 IN- IN+ V- R2 VO V+ R1_2"] {
            assert_eq!(application_links(&pin_labels(&header(&[row]), &pins)), vec![(0, 7, 2e3)], "{row}");
        }
        // two line drivers, each with its own feedback
        let two = pin_names(&["T1IN+", "T1IN-", "SHDN", "T2IN-", "T2IN+", "GND", "T2OUT", "V+", "T1OUT", "GND"]);
        assert_eq!(feedback_links(&two), vec![(8, 1, 10e3), (6, 3, 10e3)]);
        let h = header(&["*      1 = T1IN+", "*      2 = T1IN-", "*      3 = SHDN", "*      4 = T2IN-", "*      5 = T2IN+", "*      6 = GND", "*      7 = T2OUT", "*      8 = V+", "*      9 = T1OUT", "*     10 = GND"]);
        let ten: Vec<String> = (1..=10).map(|k| k.to_string()).collect();
        assert_eq!(stated_pin_roles(&h, &ten, Class::Opamp), Some(vec!["inp", "inn", "en", "x", "x", "vn", "x", "vp", "out", "vn"]));
        // an op-amp needs none
        assert!(application_links(&pin_names(&["IN+", "IN-", "VCC", "VEE", "OUT"])).is_empty());
    }

    #[test]
    fn a_connections_row_names_the_pins_of_an_instrumentation_amplifier() {
        let c = vec!["* Ref. LT1101 data sheet".to_string(), "* Connections:    Gnd G10a(-)  V-  V+ (+) G10b Out".to_string()];
        let pins: Vec<String> = (1..=8).map(|k| k.to_string()).collect();
        let want = vec!["gnd", "x", "inn", "vn", "vp", "inp", "x", "out"];
        assert_eq!(stated_pin_roles(&c, &pins, Class::Opamp), Some(want.clone()));
        assert!(role_candidates_from_text("LT1101/LT", Class::Opamp, &pins, &c, &[]).contains(&want));
        assert_eq!(gain_strap_pins(&c, 8), vec![1, 6]);
        assert!(gain_strap_pins(&["* Connections: Gnd - V- V+ + Out".to_string()], 6).is_empty());
        // a row of other names, or of another length, states nothing
        for row in ["* Connections: + - V+V-O", "* Connections: Gnd a b c d e f g", "* Connections:"] {
            assert_eq!(connection_row_roles(&[row.to_string()], 8, Class::Opamp), None, "{row}");
        }
    }

    #[test]
    fn regulator_pins_from_name_equals_pin_designations() {
        let pins: Vec<String> = ["1", "2", "3", "5"].iter().map(|s| s.to_string()).collect();
        let c = vec!["*3.3Volt 150mA CMOS Low IQ Low-Dropout Voltage Regulator".to_string(), "*Terminal identifications:".to_string(), "*VIN=1 GND=2 ENABLE=3 VOUT=5".to_string()];
        assert_eq!(regulator_designations(&c, &pins), Some(vec!["in", "gnd", "en", "out"]));
        // a missing output pin is no designation
        assert_eq!(regulator_designations(&["*VIN=1 GND=2 ENABLE=3".to_string()], &pins), None);
        // the candidate list starts with it
        let cands = candidates(Class::Regulator, &pins, regulator_designations(&c, &pins));
        assert_eq!(cands[0], vec!["in", "gnd", "en", "out"]);
    }

    #[test]
    fn a_row_of_pin_names_above_the_subcircuit_gives_the_regulator_pins() {
        // LT1521 / LT1121 (LTC_ampliop.lib): the numbers 1 2 3 5 8 are OUT ADJ GND SDN IN; the LT1121 row has IN twice (a typo for OUT)
        let c: Vec<String> = ["*CCM    Thu May 20 16:37:25 1998", "*", "*                  OUT ADJ GND SDN IN"].iter().map(|s| s.to_string()).collect();
        assert_eq!(regulator_name_row(&c, 5), Some(["OUT", "ADJ", "GND", "SDN", "IN"].iter().map(|s| s.to_string()).collect()));
        let c: Vec<String> = ["*CCM 		Thu May 20 14:24:25 1998", "*", "*                  IN  ADJ GND SDN IN"].iter().map(|s| s.to_string()).collect();
        assert_eq!(regulator_name_row(&c, 5).unwrap()[0], "OUT");
        // not a row: the wrong count, a comment of prose, numbers
        assert_eq!(regulator_name_row(&c, 6), None);
        assert_eq!(regulator_name_row(&["* 3.3 V low dropout regulator".to_string()], 5), None);
        assert_eq!(regulator_name_row(&["* 1 2 3 4 5".to_string()], 5), None);
        // DAP (the die-attach pad) is ground
        assert_eq!(regulator_role("dap"), Some("gnd"));
    }

    #[test]
    fn terminal_definitions_of_the_linear_microcap_style_give_the_regulator_roles() {
        // LT1762: `*& NAME<tab>pin` lines above the subcircuit; the same numbers mean other things in LT1763
        let pins: Vec<String> = ["1", "2", "3", "4", "5", "8"].iter().map(|s| s.to_string()).collect();
        let c: Vec<String> = ["*& VIN \t\t8", "*& VOUT\t1", "*& SENSE \t2", "*& BYPASS\t3", "*& VGND\t4", "*& SHDN   \t5"].iter().map(|s| s.to_string()).collect();
        assert_eq!(regulator_designations(&c, &pins), Some(vec!["out", "sense", "float", "gnd", "en", "in"]));
    }

    #[test]
    fn a_ground_current_over_an_amp_is_no_quiescent_current() {
        let mut line = Plot::default();
        line.x = (0..=300).map(|i| i as f64 * 0.05).collect();
        let vo: Vec<f64> = line.x.iter().map(|&x| (x - 1.3).clamp(0.0, 5.0)).collect();
        line.v.insert("v(bsout)".into(), vo.clone());
        // LT1121-style macro: 1e15 A through the shutdown clamp
        line.v.insert("i(vin)".into(), vec![-1.3e15; line.x.len()]);
        assert!(!regulator_measures(&[line.clone()]).contains_key("iq"));
        // an ordinary regulator: the load current (5 V over 500 ohm) and 2 mA of ground current
        line.v.insert("i(vin)".into(), vo.iter().map(|v| -(v / 500.0 + 0.002)).collect());
        let iq = regulator_measures(&[line])["iq"];
        assert!((iq - 0.002).abs() < 1e-4, "{iq}");
    }

    #[test]
    fn load_regulation_is_read_from_the_ends_of_the_load_sweep() {
        let mut line = Plot::default();
        line.x = (0..=300).map(|i| i as f64 * 0.05).collect();
        line.v.insert("v(bsout)".into(), line.x.iter().map(|&x| (x - 1.3).clamp(0.0, 12.0)).collect());
        // a 50-step load sweep whose last point misses 0.1 by an ulp (0.002 * 50 accumulated)
        let mut load = Plot::default();
        load.x = (0..=50).map(|i| i as f64 * 0.002).collect();
        *load.x.last_mut().unwrap() = 0.1 - 1e-17 * 2.0 - 1.4e-17;
        load.v.insert("v(bsout)".into(), load.x.iter().map(|&i| 12.0 - 0.01 * i).collect());
        let m = regulator_measures(&[line, load]);
        let r = m["rout"];
        assert!((r - 0.01).abs() < 1e-6, "{m:?}");
    }

    #[test]
    fn the_current_limit_pin_of_an_apex_amplifier_is_the_output() {
        // PA41 / PA85 / PA141: `* PINOUT ORDER +IN -IN CL OUT +V -V COMP COMP`; the output stage reaches OUT through the resistor between CL and OUT
        assert_eq!(name_role("CL", Class::Opamp), Some("out"));
        assert_eq!(name_role("COMP", Class::Opamp), None);
        assert_eq!(pin_allow("COMP", Class::Opamp), Allow::Never);
    }

    /// HP4: pins whose names say which is which are fitted on those names only. MAX4091 (`VCC VEE IN+ IN- OUT`) was stored
    /// with pin map 0 1 4 2 3 (its input on VCC): the Boyle order seemed to follow on +-5 V, a supply the 6 V part cannot take,
    /// before the named order was tried on 5 V.
    #[test]
    fn named_pins_keep_only_the_orders_that_agree_with_their_names() {
        let p = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let max4091 = p("VCC VEE IN+ IN- OUT");
        let all = candidates(Class::Opamp, &max4091, None);
        assert!(all.iter().any(|c| *c == vec!["inp", "inn", "vp", "vn", "out"]), "the generic orders are generated: {all:?}");
        let kept = agree_with_names(all, &max4091, Class::Opamp);
        assert!(!kept.is_empty());
        for c in &kept {
            assert_eq!(&c[..5], &["vp", "vn", "inp", "inn", "out"], "{kept:?}");
        }
        assert_eq!(pinmap_for(&kept[0], &["inp", "inn", "out", "vp", "vn"]), Some(vec![2, 3, 4, 0, 1]));
        // a shut-down pin the names leave to the bench: its tie variants stay
        let max4323 = p("IN+ VEE IN- OUT SHDN VCC");
        let kept = agree_with_names(candidates(Class::Opamp, &max4323, None), &max4323, Class::Opamp);
        assert!(kept.iter().all(|c| c[0] == "inp" && c[1] == "vn" && c[2] == "inn" && c[3] == "out" && c[5] == "vp"), "{kept:?}");
        // numbered pins, or names that do not give every role once (ST `VP VM VCCP VCCN VS`): every candidate stays
        for pins in [p("1 2 3 4 5"), p("VP VM VCCP VCCN VS"), p("IN+ IN- V+ V- OUT GND")] {
            let all = candidates(Class::Opamp, &pins, None);
            assert_eq!(agree_with_names(all.clone(), &pins, Class::Opamp), all, "{pins:?}");
        }
    }

    #[test]
    fn roles() {
        let c = vec![
            "* connections:   non-inverting input".to_string(),
            "*                | inverting input".to_string(),
            "*                | | positive power supply".to_string(),
            "*                | | | negative power supply".to_string(),
            "*                | | | | output".to_string(),
        ];
        assert_eq!(ladder_roles(&c, 5), Some(vec!["inp", "inn", "vp", "vn", "out"]));
        // National-style designations inside the body, not in pin order (LM1875)
        let d: Vec<String> = ["* 5 --> - SUPPLY (VEE)", "* 4 --> + SUPPLY (VCC)", "* 6 --> OUTPUT", "* 2 --> (-) INPUT", "* 3 --> (+) INPUT"].iter().map(|s| s.to_string()).collect();
        let pins5: Vec<String> = ["3", "2", "4", "5", "6"].iter().map(|s| s.to_string()).collect();
        assert_eq!(explicit_roles(&d, &pins5, Class::Opamp), Some(vec!["inp", "inn", "vp", "vn", "out"]));
        // Maxim "* 1 = IN+" connection lists
        let mx: Vec<String> = ["*      1  = IN+", "*      2  = VSS", "*      3  = IN-", "*      4  = OUT ", "*      5  = VDD"].iter().map(|s| s.to_string()).collect();
        let p5: Vec<String> = (1..=5).map(|i| i.to_string()).collect();
        assert_eq!(explicit_roles(&mx, &p5, Class::Opamp), Some(vec!["inp", "vn", "inn", "out", "vp"]));
        // names over node numbers, not in pin order (CA3130A)
        let n: Vec<String> = ["*START OF DECK", "*     +IN -IN OUT +VSS CMP1 CMP2 -VSS", "*NODE: 1   36  15  20   11   6    12"].iter().map(|s| s.to_string()).collect();
        let pn: Vec<String> = ["1", "36", "15", "20", "12", "11", "6"].iter().map(|s| s.to_string()).collect();
        assert_eq!(node_row_roles(&n, &pn, Class::Opamp), Some(vec!["inp", "inn", "out", "vp", "vn", "x", "x"]));
        // names and pin numbers over two rows (MP108)
        let mp: Vec<String> = ["* PINOUT ORDER +IN -IN +ILIM -ILIM OUT +VB -VB", "*               1   2    5     4    3   6   7", "*              COMP COMP +VS -VS", "*                8    9   10  11"].iter().map(|s| s.to_string()).collect();
        let pm: Vec<String> = ["1", "2", "5", "4", "3", "6", "7", "8", "9", "10", "11"].iter().map(|s| s.to_string()).collect();
        assert_eq!(two_row_roles(&mp, &pm, Class::Opamp), Some(vec!["inp", "inn", "out", "out", "out", "vp", "vn", "x", "x", "vp", "vn"]));
        // a ground beside the negative supply (MAX4444)
        let g: Vec<String> = ["2 = VCC", "3 = IN-", "6 = IN+", "10 = REF", "12 = VEE", "15 = OUT", "16 = GND"].iter().map(|s| s.to_string()).collect();
        let pg: Vec<String> = [2, 3, 6, 10, 12, 15, 16].iter().map(|i: &i32| i.to_string()).collect();
        assert_eq!(explicit_roles(&g, &pg, Class::Opamp), Some(vec!["vp", "inn", "inp", "x", "vn", "out", "gnd"]));
        // a dual: the first channel, the other one's pins open (MAX4292)
        let dual: Vec<String> = ["1 = OUTA", "2 = INA-", "3 = INA+", "4 = VEE", "5 = INB+", "6 = INB-", "7 = OUTB", "8 = VCC"].iter().map(|s| s.to_string()).collect();
        let p8: Vec<String> = (1..=8).map(|i| i.to_string()).collect();
        assert_eq!(explicit_roles(&dual, &p8, Class::Opamp), Some(vec!["out", "inn", "inp", "vn", "x", "x", "x", "vp"]));
        // a shut-down pin is tied high, a supply on two pins is one supply (MAX4336, MAX4265)
        let sd: Vec<String> = ["1 = IN+", "2 = GND", "3 = IN-", "4 = OUT", "5 = SHDN_", "6 = VCC"].iter().map(|s| s.to_string()).collect();
        let p6: Vec<String> = (1..=6).map(|i| i.to_string()).collect();
        assert_eq!(explicit_roles(&sd, &p6, Class::Opamp), Some(vec!["inp", "vn", "inn", "out", "en", "vp"]));
        let two: Vec<String> = ["1  = DISABLE_", "2  = IN-", "3  = IN+", "4  = VEE", "5  = VEE", "6  = OUT", "7  = VCC", "8  = VCC"].iter().map(|s| s.to_string()).collect();
        assert_eq!(explicit_roles(&two, &p8, Class::Opamp), Some(vec!["en", "inn", "inp", "vn", "vn", "out", "vp", "vp"]));
        // no separator, pins out of numeric order (SGS-Thomson `1 3 2 4 5`)
        let st: Vec<String> = ["* CONNECTIONS :", "* 1 INVERTING INPUT", "* 2 NON-INVERTING INPUT", "* 3 OUTPUT", "* 4 POSITIVE POWER SUPPLY", "* 5 NEGATIVE POWER SUPPLY"].iter().map(|s| s.to_string()).collect();
        let order: Vec<String> = ["1", "3", "2", "4", "5"].iter().map(|s| s.to_string()).collect();
        assert_eq!(explicit_roles(&st, &order, Class::Opamp), Some(vec!["inn", "out", "inp", "vp", "vn"]));
        // one input in a pin row: a booster, a follower with a bias pin; an op-amp is not one
        assert_eq!(gain::buffer_row_roles(&["* PINOUT ORDER  IN COM CL OUT +V -V GAIN COMP".to_string()], 8), Some(vec!["inp", "gnd", "fb", "out", "vp", "vn", "fb", "x"]));
        assert_eq!(gain::buffer_row_roles(&["*LT1010CT PINOUT   IN   V+   V-   BIAS OUTPUT".to_string()], 5), Some(vec!["inp", "vp", "vn", "x", "out"]));
        assert_eq!(gain::buffer_row_roles(&["* PINOUT ORDER IN+ IN- V+ V- OUT".to_string()], 5), None);
        // the first driver of a two-driver part, Apex boost supplies
        assert_eq!(name_role("D1_FB", Class::Opamp), Some("inn"));
        assert_eq!(name_role("D2_FB", Class::Opamp), None);
        assert_eq!(name_role("-VB", Class::Opamp), Some("vn"));
        assert_eq!(name_role("PDBAR", Class::Opamp), Some("en"));
        // labels that say nothing keep their pin's place (AD624: 12 pins, the last three below the header)
        let ad624: Vec<String> = ["* Node assignments", "*", "*              rg1", "*              |  inverting input", "*              |  |  non-inverting input", "*              |  |  |  negative supply", "*              |  |  |  |   reference (ground usually)", "*              |  |  |  |   |   output", "*              |  |  |  |   |   |   positive supply", "*              |  |  |  |   |   |   |   rg2", "*              |  |  |  |   |   |   |   |  sense", "*              |  |  |  |   |   |   |   |  |"].iter().map(|s| s.to_string()).collect();
        assert_eq!(bar_ladder_roles(&ad624, 12, Class::Opamp), Some(vec!["x", "inn", "inp", "vn", "ref", "out", "vp", "x", "fb", "x", "x", "x"]));
        let p3 = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(reference_adjust_orders("LT1009", &p3(&["1", "2", "3"])), vec![vec!["k", "a", "x"]]);
        assert_eq!(reference_adjust_orders("LT1009XY", &p3(&["MINUS", "REF", "ADJ"])), vec![vec!["a", "k", "x"]]);
        assert_eq!(reference_adjust_orders("LM4041_N_ADJC1P233", &p3(&["FB", "V+", "V-"])), vec![vec!["a", "k", "a"]]);
        assert!(reference_adjust_orders("TL431", &p3(&["R", "A", "K"])).is_empty());
        // ADI series references named by package pins
        let r: Vec<String> = ["2", "3", "4", "6"].iter().map(|s| s.to_string()).collect();
        let c = candidates(Class::Reference, &r, None);
        assert!(c.contains(&vec!["in", "x", "gnd", "out"]) && c.contains(&vec!["in", "in", "gnd", "out"]), "{c:?}");
        let pins: Vec<String> = ["IN+", "IN-", "VCC", "VEE", "OUT"].iter().map(|s| s.to_string()).collect();
        let cands = candidates(Class::Opamp, &pins, None);
        assert_eq!(cands[0], vec!["inp", "inn", "vp", "vn", "out"]);
        assert_eq!(name_role("V-", Class::Opamp), Some("vn"));
        assert_eq!(pinmap_for(&["inp", "inn", "vp", "vn", "out"], &["inp", "inn", "out", "vp", "vn"]), Some(vec![0, 1, 4, 2, 3]));
    }
}
