//! Direct mapping of discrete `.model` cards onto the exact-class engine devices (docs/DEVICES.md):
//! D -> `diode` / `led`, NPN/PNP -> Gummel-Poon subset, NMOS/PMOS LEVEL 1 -> `nmos`/`pmos`,
//! NJF/PJF -> `njf`/`pjf`, VDMOS -> power MOSFET with body diode.
//!
//! `class`:
//! - `exact`: every parameter that changes the result is one the live model implements with
//!   ngspice's equations. Diode and BJT cards pass through whole under their ngspice names (aliases
//!   folded, TNOM in °C, no temperature pre-scaling: the engine does DIOtemp / BJTtemp itself), so
//!   the live view matches ngspice; the harness measures the deviation to prove it.
//! - `approx`: the live model drops parameters that matter (listed in `note`): diode LEVEL 3
//!   geometry, RSW, RTH0, PSpice IBVL/NBVL; BJT PTF, Kull quasi-saturation, RTH0; MOS/JFET
//!   terms. The harness records the measured deviation. Simulate still runs the vendor card in ngspice.
//! - `accurate-only`: the model is not representable (MOS LEVEL 2/3/BSIM, BJT LEVEL != 1, LTspice
//!   ideal diode, expression-valued parameters); only ngspice runs it.

use crate::expr::eval_const;
use crate::parse::Param;
use crate::text::spice_num;
use std::collections::{BTreeMap, HashMap};


#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Mapped {
    /// Engine device type (`diode`, `led`, `npn`, `pnp`, `nmos`, `pmos`, `njf`, `pjf`), empty when
    /// accurate-only.
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Engine parameter values (SI), only the ones that differ from ngspice defaults or are needed.
    pub params: BTreeMap<String, f64>,
    /// `exact` | `approx` | `accurate-only`.
    pub class: String,
    /// One sentence: what is not modelled live, or why it is accurate-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Mapped {
    fn accurate_only(note: impl Into<String>) -> Mapped {
        Mapped { ty: String::new(), variant: None, params: BTreeMap::new(), class: "accurate-only".into(), note: note.into() }
    }
}

/// Numeric parameter values of a model card (expressions evaluated with `env`). Keys lower case;
/// the last assignment wins. Returns Err(key) for an expression that cannot be evaluated.
pub fn numeric(params: &[Param], env: &HashMap<String, f64>) -> Result<BTreeMap<String, f64>, String> {
    Ok(numeric_list(params, env)?.into_iter().collect())
}

/// [`numeric`] in card order (aliases are folded later, the last one wins).
pub fn numeric_list(params: &[Param], env: &HashMap<String, f64>) -> Result<Vec<(String, f64)>, String> {
    let mut m = Vec::new();
    for p in params {
        let Some(v) = &p.value else { continue };
        let x = match spice_num(v) {
            Some(x) => x,
            // `VTO=-5.00-5` (a typo in 2N3993 / 2N3993A / JN3993): ngspice reads the number it finds first (-5.00) and ignores
            // the rest, the expression evaluator below would make it -10
            None if ngspice_number_prefix(v).is_some() => ngspice_number_prefix(v).unwrap_or(0.0),
            None => match eval_const(v, env) {
                Ok(x) => x,
                Err(_) => {
                    // strings (mfg=Vishay) are metadata, not parameters
                    if v.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && !v.contains('(') && !v.contains('{') {
                        continue;
                    }
                    return Err(p.key.clone());
                }
            },
        };
        m.push((p.key.to_ascii_lowercase(), x));
    }
    Ok(m)
}

/// A bare number followed by a stray `+n` / `-n` (`-5.00-5`): the leading number, as ngspice's INPevaluate reads it. None for
/// anything with braces, parentheses, blanks or identifiers, which are real expressions.
fn ngspice_number_prefix(v: &str) -> Option<f64> {
    ngspice_number_prefix_text(v).and_then(spice_num)
}

/// The text of the leading number in [`ngspice_number_prefix`] (`-5.00` of `-5.00-5`); the converter writes it back so the
/// converted card reads as ngspice reads the vendor text, not as the expression -10.
pub(crate) fn ngspice_number_prefix_text(v: &str) -> Option<&str> {
    let t = v.trim();
    // a character that belongs to no number ends it: `5.0E-9*` (54HC4016), `1.12011\par` (njl0281), `100\u{c2}` (2SK184), and a second
    // decimal point, `1.1.0054` (D382). ngspice 47 takes the number in front in every one of them
    let mut dot = false;
    let end = t.char_indices().find_map(|(i, c)| {
        let second = c == '.' && dot && t[..i].bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'+' | b'-'));
        dot |= c == '.';
        (second || !c.is_ascii() || c.is_ascii_control() || c == '\\' || (c == '*' && i + 1 == t.len())).then_some(i)
    });
    if let Some(e) = end.filter(|&e| e > 0) {
        return spice_num(&t[..e]).map(|_| &t[..e]);
    }
    if t.contains(['{', '(', ' ', '*', '/', '^']) {
        return None;
    }
    let b = t.as_bytes();
    // `1E-16.65` (C602LM): the number ends with the digits of its exponent
    if let Some(e) = t.find(['e', 'E']).filter(|&e| e > 0) {
        let d = e + 1 + usize::from(b.get(e + 1).is_some_and(|c| matches!(c, b'+' | b'-')));
        let end = d + b[d..].iter().take_while(|c| c.is_ascii_digit()).count();
        if end > d && b.get(end) == Some(&b'.') && b[end + 1..].iter().all(|c| c.is_ascii_digit()) {
            return spice_num(&t[..end]).map(|_| &t[..end]);
        }
    }
    let k = (1..b.len()).find(|&i| (b[i] == b'-' || b[i] == b'+') && !matches!(b[i - 1], b'e' | b'E' | b'+' | b'-'))?;
    // only digits after the sign, or nothing (`IKF=1+`, BYT16P-400): `5.00-5`, not `a-b`
    if !t[k + 1..].bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return None;
    }
    spice_num(&t[..k]).map(|_| &t[..k])
}

/// Keys that never change a 27 °C DC / transient result (noise, metadata, temperature
/// coefficients when TNOM = 27, safe-operating-area limits).
fn harmless(k: &str) -> bool {
    matches!(
        k,
        "kf" | "af" | "nlev" | "gdsnoi" | "mfg" | "type" | "vpk" | "iave" | "vceo" | "icrating" | "qg" | "vds" | "ron" | "level" | "tnom" | "tref" | "eg" | "xti" | "xtb" | "tlev" | "tlevc"
            | "fv_max" | "bv_max" | "id_max" | "te_max" | "pd_max" | "vbe_max" | "vbc_max" | "vce_max" | "ic_max" | "ib_max" | "vgs_max" | "vgd_max" | "vds_max" | "vgsr_max" | "vgdr_max"
            | "idr_max" | "rth0" | "cth0" | "rthjc" | "rthca" | "cthj" | "rth_ext" | "derating" | "gap1" | "gap2" | "cta" | "ctp" | "ctc" | "cte" | "cts" | "tpb" | "tphp" | "tcv" | "tbv1"
            | "trs" | "trs1" | "trs2" | "ttt1" | "ttt2" | "tm1" | "tm2" | "tvj" | "vtotc" | "tcvth" | "betatce" | "bex" | "keg" | "xtitun" | "manufacturer" | "dev" | "lot" | "vrrm" | "ifsm" | "tikf" | "tikr" | "tbv" | "tbv2" | "trb" | "diss"
    ) || k.starts_with("t_")
        || (k.starts_with('t') && k.len() <= 6 && k[1..].chars().all(|c| c.is_ascii_alphanumeric()) && (k.ends_with('1') || k.ends_with('2')) && !matches!(k, "tm1" | "tt"))
}

/// Map a model card. `mtype` upper case (D, NPN, ...), `kind` the catalog kind (diode, zener, led,
/// schottky, npn, nmos, ...), `params` after AKO expansion.
///
/// A value that follows the temperature (`Rs={42.6+(TEMP-24)*0.81}`) is taken at 27 °C, the temperature of the card's
/// other values, and the note names it.
pub fn map_model(mtype: &str, kind: &str, params: &[Param], env: &HashMap<String, f64>) -> Mapped {
    if env.contains_key("temp") || numeric_list(params, env).is_ok() {
        return map_at(mtype, kind, params, env);
    }
    let mut at = env.clone();
    at.extend([("temp".to_string(), 27.0), ("temper".to_string(), 27.0)]);
    let mut m = map_at(mtype, kind, params, &at);
    let follow: Vec<String> = params.iter().filter(|p| numeric_list(std::slice::from_ref(p), env).is_err()).map(|p| p.key.to_ascii_uppercase()).collect();
    if m.class != "accurate-only" {
        m.note = format!("{}{}Taken at 27 °C: {}.", m.note, if m.note.is_empty() { "" } else { " " }, follow.join(", "));
    }
    m
}

fn map_at(mtype: &str, kind: &str, params: &[Param], env: &HashMap<String, f64>) -> Mapped {
    let list = match numeric_list(params, env) {
        Ok(l) => l,
        Err(k) => return Mapped::accurate_only(format!("Parameter {} is an expression that depends on circuit parameters.", k.to_ascii_uppercase())),
    };
    let m: BTreeMap<String, f64> = list.iter().cloned().collect();
    match mtype {
        "D" => map_diode(&list, &m, kind),
        "NPN" | "PNP" | "LPNP" => map_bjt(&list, &m, mtype),
        "NMOS" | "PMOS" => map_mos(&list, &m, mtype),
        "NJF" | "PJF" => map_jfet(&list, &m, mtype),
        "VDMOS" => map_vdmos(&list, &m, params),
        other => Mapped::accurate_only(format!("{other} models have no live-engine device.")),
    }
}

fn finish(ty: &str, variant: Option<&str>, params: BTreeMap<String, f64>, unsupported: Vec<String>, extra_note: &str) -> Mapped {
    let mut note = String::new();
    let class = if unsupported.is_empty() { "exact" } else { "approx" };
    if !unsupported.is_empty() {
        note = format!("Not in the live model: {}.", unsupported.join(", "));
    }
    if !extra_note.is_empty() {
        if !note.is_empty() {
            note.push(' ');
        }
        note.push_str(extra_note);
    }
    Mapped { ty: ty.into(), variant: variant.map(|s| s.to_string()), params, class: class.into(), note }
}

/// LTspice / PSpice metadata, noise and limit keys: never passed on to the live device.
fn metadata(k: &str) -> bool {
    matches!(k, "mfg" | "type" | "vpk" | "iave" | "vceo" | "icrating" | "qg" | "vds" | "manufacturer" | "dev" | "lot" | "vrrm" | "ifsm" | "diss" | "kf" | "af" | "level") || k.ends_with("_max")
}

/// Pass-through of a diode / BJT card: every numeric parameter the live model implements goes on
/// under its canonical ngspice name (aliases folded; the last assignment wins, as in ngspice).
/// Keys ngspice itself does not know are ignored by ngspice as well; they are only listed.
struct Pass {
    p: BTreeMap<String, f64>,
    ignored: Vec<String>,
}

fn pass_through(list: &[(String, f64)], mtype: &str, canon: fn(&str) -> &str, live: &[&str]) -> Pass {
    let ng = crate::convert::known_params(mtype, None).unwrap_or(&[]);
    let mut out = Pass { p: BTreeMap::new(), ignored: vec![] };
    for (k, v) in list {
        if metadata(k) || !v.is_finite() {
            continue;
        }
        let c = canon(k);
        if live.contains(&c) {
            out.p.insert(c.to_string(), *v);
        } else if !ng.contains(&k.as_str()) && !ng.contains(&c) && !matches!(c, "ibvl" | "nbvl") && !out.ignored.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            out.ignored.push(k.to_ascii_uppercase());
        }
        // other ngspice parameters the live model lacks are judged by the caller
    }
    out
}

fn ignored_note(ignored: &[String], dev: &str) -> String {
    if ignored.is_empty() {
        return String::new();
    }
    let mut s: Vec<String> = ignored.iter().take(8).cloned().collect();
    if ignored.len() > 8 {
        s.push(format!("+{} more", ignored.len() - 8));
    }
    format!("Not ngspice {dev} parameters (ngspice ignores them too): {}.", s.join(", "))
}

fn canon_diode(k: &str) -> &str {
    match k {
        "js" => "is",
        "isw" => "jsw",
        "vb" | "vrb" | "var" => "bv",
        "ib" => "ibv",
        "nz" => "nbv",
        "cj0" | "cj" => "cjo",
        "pb" => "vj",
        "mj" => "m",
        "cjsw" => "cjp",
        "vjsw" => "php",
        "ik" => "ikf",
        "ctc" => "cta",
        "tvj" => "tpb",
        "trs1" => "trs",
        "tbv1" => "tcv",
        "tref" => "tnom",
        o => o,
    }
}

/// Diode parameters the live engine implements with ngspice's equations (canonical names).
const DIODE_LIVE: &[&str] = &[
    "is", "jsw", "tnom", "rs", "trs", "trs2", "n", "ns", "tt", "ttt1", "ttt2", "cjo", "vj", "m", "tm1", "tm2", "cjp", "php", "mjsw", "ikf", "ikr", "ikp", "nbv", "area", "pj", "tlev", "tlevc", "eg",
    "gap1", "gap2", "xti", "cta", "ctp", "tpb", "tphp", "jtun", "jtunsw", "ntun", "xtitun", "keg", "fc", "fcs", "bv", "ibv", "tcv", "isr", "nr",
    // soft reverse recovery (ngspice 47, diode.rs since MD1)
    "vp",
];

fn map_diode(list: &[(String, f64)], m: &BTreeMap<String, f64>, kind: &str) -> Mapped {
    const IDEAL: &[&str] = &["ron", "roff", "vfwd", "vrev", "rrev", "ilimit", "revilimit", "epsilon", "revepsilon"];
    if m.keys().any(|k| IDEAL.contains(&k.as_str()) && k != "ron") || (m.contains_key("ron") && m.contains_key("roff")) {
        return Mapped::accurate_only("LTspice ideal (piecewise-linear) diode: runs as XSPICE sidiode in ngspice only.");
    }
    let level = m.get("level").copied().unwrap_or(1.0);
    if level != 1.0 && level != 3.0 {
        return Mapped::accurate_only(format!("Diode LEVEL={level} is not an ngspice diode level."));
    }
    let mut pass = pass_through(list, "D", canon_diode, DIODE_LIVE);
    // ngspice defaults written out (the live LED otherwise starts from its colour defaults)
    for (k, d) in [("is", 1e-14), ("n", 1.0), ("rs", 0.0)] {
        pass.p.entry(k.into()).or_insert(d);
    }
    let mut unsupported = vec![];
    // IKF / IKR = 0 mean "no high-injection knee" in ngspice (used only when > 0); the engine wants them absent for
    // that and rejected 1,133 diode/zener/schottky cards ("ikf = 0 is out of range")
    for k in ["ikf", "ikr"] {
        if pass.p.get(k) == Some(&0.0) {
            pass.p.remove(k);
        }
    }
    // a grading coefficient above 1 (445 cards, e.g. D02CZ3_9 M = 1.548, varactors up to 12.6) runs as ngspice runs it (it
    // does not limit M); the live diode took only up to 0.999 before MD1 and the card was clamped there
    if level == 3.0 {
        unsupported.push("LEVEL 3 geometry (W/L, metal/poly capacitances)".to_string());
    }
    let nz = |k: &str| m.get(k).map(|v| *v != 0.0 && v.is_finite()).unwrap_or(false);
    if nz("rsw") {
        unsupported.push("RSW".into());
    }
    if nz("rth0") {
        unsupported.push("RTH0 self-heating".into());
    }
    if nz("ibvl") {
        unsupported.push("PSpice IBVL/NBVL low-level breakdown (ngspice ignores it too)".into());
    }
    let (ty, variant) = match kind {
        "led" => ("led", None),
        "zener" => ("diode", Some("zener")),
        "schottky" => ("diode", Some("schottky")),
        _ => ("diode", None),
    };
    finish(ty, variant, pass.p, unsupported, &ignored_note(&pass.ignored, "diode"))
}

fn canon_bjt(k: &str) -> &str {
    match k {
        "va" => "vaf",
        "vb" => "var",
        "ik" => "ikf",
        "c2" => "ise",
        "c4" => "isc",
        "nk" => "nkf",
        "pe" => "vje",
        "me" => "mje",
        "pc" => "vjc",
        "mc" => "mjc",
        "csub" | "ccs" => "cjs",
        "ps" => "vjs",
        "ms" => "mjs",
        "trb" => "trb1",
        "trc" => "trc1",
        "tre" => "tre1",
        "tref" => "tnom",
        o => o,
    }
}

/// Gummel-Poon parameters the live engine implements with ngspice's equations (canonical names).
const BJT_LIVE: &[&str] = &[
    "subs", "tnom", "is", "ibe", "ibc", "bf", "nf", "vaf", "ikf", "nkf", "ise", "ne", "br", "nr", "var", "ikr", "isc", "nc", "rb", "irb", "rbm", "re", "rc", "cje", "vje", "mje", "tf", "xtf", "vtf",
    "itf", "ptf", "cjc", "vjc", "mjc", "xcjc", "tr", "cjs", "vjs", "mjs", "xtb", "eg", "xti", "fc", "iss", "ns", "tlev", "tlevc", "area", "areab", "areac", "tbf1", "tbf2", "tbr1", "tbr2",
    "tikf1", "tikf2", "tikr1", "tikr2", "tirb1", "tirb2", "tnc1", "tnc2", "tne1", "tne2", "tnf1", "tnf2", "tnr1", "tnr2", "trb1", "trb2", "trc1", "trc2", "tre1", "tre2", "trm1", "trm2",
    "tvaf1", "tvaf2", "tvar1", "tvar2", "ctc", "cte", "cts", "tvjc", "tvje", "tvjs", "titf1", "titf2", "ttf1", "ttf2", "ttr1", "ttr2", "tmje1", "tmje2", "tmjc1", "tmjc2", "tmjs1", "tmjs2",
    "tns1", "tns2", "tis1", "tis2", "tise1", "tise2", "tisc1", "tisc2", "tiss1", "tiss2",
];

fn map_bjt(list: &[(String, f64)], m: &BTreeMap<String, f64>, mtype: &str) -> Mapped {
    let ty = if mtype == "NPN" { "npn" } else { "pnp" };
    let level = m.get("level").copied().unwrap_or(1.0);
    if level != 1.0 {
        return Mapped::accurate_only(format!("BJT LEVEL={level} (not Gummel-Poon) is not in the live engine. Simulate runs it in ngspice."));
    }
    let mut pass = pass_through(list, "NPN", canon_bjt, BJT_LIVE);
    for (k, d) in [("is", 1e-16), ("bf", 100.0), ("br", 1.0)] {
        pass.p.entry(k.into()).or_insert(d);
    }
    let mut unsupported = vec![];
    let nz = |k: &str| m.get(k).map(|v| *v != 0.0 && v.is_finite()).unwrap_or(false);
    if pass.p.get("ptf").map(|v| *v != 0.0).unwrap_or(false) {
        unsupported.push("PTF excess phase".to_string());
    }
    if nz("rco") {
        unsupported.push("Kull quasi-saturation (RCO/VO/GAMMA/QCO)".into());
    }
    if nz("rth0") {
        unsupported.push("RTH0 self-heating".into());
    }
    if let Some(t) = pass.p.get("tlev") {
        if !matches!(*t as i32, 0 | 1 | 3) {
            unsupported.push(format!("TLEV={t}"));
        }
    }
    finish(ty, None, pass.p, unsupported, &ignored_note(&pass.ignored, "BJT"))
}

fn canon_jfet(k: &str) -> &str {
    match k {
        "vt0" => "vto",
        "tref" => "tnom",
        o => o,
    }
}

/// JFET level 1 parameters the live engine implements with ngspice's equations (jfet.rs: the Sydney University B
/// parameter, series RD / RS, the gate diode with N, depletion capacitances with PB / FC, and the temperature
/// terms TCV / VTOTC, BEX / BETATCE, XTI / EG, TNOM).
const JFET_LIVE: &[&str] = &["vto", "beta", "lambda", "rd", "rs", "cgs", "cgd", "pb", "is", "n", "fc", "b", "tnom", "tcv", "vtotc", "bex", "betatce", "xti", "eg"];

fn map_jfet(list: &[(String, f64)], m: &BTreeMap<String, f64>, mtype: &str) -> Mapped {
    let pj = mtype == "PJF";
    // LEVEL 2 is the Parker-Skellern JFET (ngspice jfet2): not in the live engine
    if let Some(l) = m.get("level") {
        if *l == 2.0 {
            return Mapped::accurate_only("JFET LEVEL=2 (Parker-Skellern) is not in the live engine. Simulate runs it in ngspice.");
        }
    }
    let mut pass = pass_through(list, "NJF", canon_jfet, JFET_LIVE);
    // ngspice defaults written out (the engine's BETA default is 1 mA/V^2, ngspice's is 0.1 mA/V^2)
    for (k, d) in [("vto", -2.0), ("beta", 1e-4), ("lambda", 0.0), ("is", 1e-14)] {
        pass.p.entry(k.into()).or_insert(d);
    }
    // engine pjf vto is the p-channel value (export writes -vto)
    if pj {
        if let Some(v) = pass.p.get_mut("vto") {
            *v = -*v;
        }
    }
    // a non-positive junction potential, grading or series term the engine rejects is judged by ngspice's own defaults
    if pass.p.get("pb").map(|v| *v <= 0.0).unwrap_or(false) {
        pass.p.remove("pb");
    }
    let mut unsupported = vec![];
    // ngspice parameters the live model lacks (noise and metadata are harmless; PSpice ALPHA / VK / ISR / NR / M are not
    // ngspice JFET parameters and ngspice ignores them too)
    let ng = crate::convert::known_params("NJF", None).unwrap_or(&[]);
    for k in m.keys() {
        let c = canon_jfet(k);
        if ng.contains(&k.as_str()) && !JFET_LIVE.contains(&c) && !harmless(k) && !metadata(k) && !pass.ignored.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            unsupported.push(k.to_ascii_uppercase());
        }
    }
    finish(if pj { "pjf" } else { "njf" }, None, pass.p, unsupported, &ignored_note(&pass.ignored, "JFET"))
}

fn canon_mos(k: &str) -> &str {
    match k {
        "vt0" => "vto",
        "u0" => "uo",
        "delvt0" => "delvto",
        "tref" => "tnom",
        o => o,
    }
}

/// MOSFET level 1/2/3 model parameters the live engine implements with ngspice's equations, plus
/// PSpice model-card L/W (instance defaults; they go onto the live instance `l` / `w`).
const MOS_LIVE: &[&str] = &[
    "level", "vto", "kp", "gamma", "phi", "lambda", "rd", "rs", "rsh", "cbd", "cbs", "is", "pb", "cgso", "cgdo", "cgbo", "cj", "mj", "cjsw", "mjsw", "js", "tox", "ld", "uo", "fc", "nsub", "tpg",
    "nss", "delta", "uexp", "ucrit", "vmax", "xj", "neff", "nfs", "theta", "eta", "kappa", "xl", "wd", "xw", "delvto", "tnom", "l", "w",
];

fn map_mos(list: &[(String, f64)], m: &BTreeMap<String, f64>, mtype: &str) -> Mapped {
    let level = m.get("level").copied().unwrap_or(1.0);
    if matches!(level as i64, 7 | 8 | 49) {
        // the file's dialect is not known here: a LEVEL=8 card that does not say which BSIM it is stays with ngspice
        let keys: Vec<String> = list.iter().map(|(k, _)| k.to_ascii_lowercase()).collect();
        if crate::moslevel::ngspice_level(level, keys.iter().map(String::as_str), m.get("version").copied(), "pspice") == Some(14) {
            return Mapped::accurate_only("BSIM4 MOSFETs are not in the live engine. Simulate runs them in ngspice.");
        }
        return map_bsim3(list, m, mtype);
    }
    if !matches!(level as i64, 1..=3) || level.fract() != 0.0 {
        return Mapped::accurate_only(format!("MOSFET LEVEL={} is not in the live engine (levels 1-3). Simulate runs it in ngspice.", level));
    }
    let pm = mtype == "PMOS";
    let ty = if pm { "pmos" } else { "nmos" };
    // `m` is the live instance multiplier and RG/RB/RDS/N are not level 1-3 parameters: never passed
    let list: Vec<(String, f64)> = list.iter().filter(|(k, _)| !matches!(k.as_str(), "m" | "mult")).cloned().collect();
    let mut pass = pass_through(&list, mtype, canon_mos, MOS_LIVE);
    if level != 1.0 {
        pass.p.insert("level".into(), level);
    } else {
        pass.p.remove("level");
        // ngspice defaults written out (the live level 1 otherwise uses the legacy part defaults)
        if !pass.p.contains_key("vto") && !pass.p.contains_key("nsub") {
            pass.p.insert("vto".into(), 0.0);
        }
        if !pass.p.contains_key("kp") && !pass.p.contains_key("tox") {
            pass.p.insert("kp".into(), 2e-5);
        }
        pass.p.entry("lambda".into()).or_insert(0.0);
    }
    let vto = pass.p.get("vto").copied().unwrap_or(0.0);
    let dep = if pm { vto > 0.0 } else { vto < 0.0 };
    finish(ty, if dep { Some("dep") } else { Some("4pin") }, pass.p, vec![], &ignored_note(&pass.ignored, &format!("MOS level {level}")))
}

/// BSIM3v3 card: every parameter the live device has, under its ngspice name.
fn map_bsim3(list: &[(String, f64)], m: &BTreeMap<String, f64>, mtype: &str) -> Mapped {
    use bs_engine::devices::semi::bsim3::{known, Bsim3Model};
    if let Some(why) = Bsim3Model::refused(|k| m.get(k).copied()) {
        return Mapped::accurate_only(format!("BSIM3 card with {why} is not in the live engine. Simulate runs it in ngspice."));
    }
    let mut p = BTreeMap::new();
    let mut ignored = vec![];
    for (k, v) in list.iter().filter(|(k, v)| !metadata(k) && v.is_finite() && !matches!(k.as_str(), "m" | "mult")) {
        let k = k.to_ascii_lowercase();
        if known(&k) {
            p.insert(k, *v);
        } else if !ignored.contains(&k.to_ascii_uppercase()) {
            ignored.push(k.to_ascii_uppercase());
        }
    }
    // 49: BSIM3v3 in every ngspice mode (`moslevel.rs`)
    p.insert("level".into(), 49.0);
    finish(if mtype == "PMOS" { "pmos" } else { "nmos" }, Some("4pin"), p, vec![], &ignored_note(&ignored, "BSIM3"))
}

fn canon_vdmos(k: &str) -> &str {
    match k {
        "vth0" => "vto",
        "cj0" | "cj" => "cjo",
        "mj" => "m",
        "bex" => "mu",
        "vtotc" => "tcvth",
        "tref" => "tnom",
        o => o,
    }
}

/// VDMOS parameters the live engine implements with ngspice's equations (canonical names).
const VDMOS_LIVE: &[&str] = &[
    "vto", "kp", "phi", "lambda", "theta", "rd", "rs", "rg", "rds", "rq", "vq", "mtriode", "subshift", "ksubthres", "cgdmin", "cgdmax", "a", "cgs", "is", "n", "rb", "cjo", "vj", "m", "fc", "tt",
    "bv", "ibv", "nbv", "eg", "xti", "mu", "tcvth", "texp0", "texp1", "trd1", "trd2", "trg1", "trg2", "trs1", "trs2", "trb1", "trb2", "tksubthres1", "tksubthres2", "tm1", "tm2", "ttt1", "ttt2",
    "tnom",
];

fn map_vdmos(list: &[(String, f64)], m: &BTreeMap<String, f64>, params: &[Param]) -> Mapped {
    let pch = params.iter().any(|p| p.key == "pchan");
    let ty = if pch { "pmos" } else { "nmos" };
    let mut pass = pass_through(list, "VDMOS", canon_vdmos, VDMOS_LIVE);
    // the live engine uses ngspice's weak-inversion equation and overflows the same way: same value as the converter
    if let Some(k) = pass.p.get_mut("ksubthres") {
        *k = crate::convert::vdmos_ksubthres(*k);
    }
    let mut unsupported = vec![];
    let nz = |k: &str| m.get(k).map(|v| *v != 0.0 && v.is_finite()).unwrap_or(false);
    if nz("rthjc") || nz("cthj") {
        unsupported.push("self-heating (RTHJC/CTHJ thermal network)".to_string());
    }
    if nz("vp") {
        unsupported.push("body-diode VP soft reverse recovery".into());
    }
    finish(ty, Some("vdmos"), pass.p, unsupported, &ignored_note(&pass.ignored, "VDMOS"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_model_card;

    fn mapc(card: &str, kind: &str) -> Mapped {
        let (_, t, _, p) = parse_model_card(card).unwrap();
        map_model(&t, kind, &p, &HashMap::new())
    }

    #[test]
    fn a_number_ends_at_the_first_character_that_is_none() {
        for (t, want) in [("5.0000E-9*", 5e-9), ("0.333*", 0.333), ("1.12011\\par", 1.12011), ("100\u{c2}", 100.0), ("100u\u{7f}", 1e-4), ("1.1.0054", 1.1), (".3.5V", 0.3), ("5.00-5", 5.0), ("1E-16.65", 1e-16)] {
            assert_eq!(ngspice_number_prefix(t), Some(want), "{t}");
        }
        for t in ["2*3", "a*", "{x}", "1.5k"] {
            assert_eq!(ngspice_number_prefix(t), None, "{t}");
        }
    }

    /// GAP05SLT_220, BAS70H: values that follow the temperature stand at 27 °C, and the note names them.
    #[test]
    fn a_card_value_that_follows_the_temperature_is_taken_at_27_degrees() {
        let m = mapc(".model GAP D(IS=14.067f N=1.376 Rs={42.6+(TEMP-24)*0.81} BV=9000 IBV=1m)", "schottky");
        assert!((m.params["rs"] - 45.03).abs() < 1e-9 && m.note.contains("27 °C: RS."), "{m:?}");
        let m = mapc(".model BAS D(is=3.22n n=1.018 BV=77 ibv={40n*exp((Temp-25)/12.5)} rs={20+100m*pwrs((temp-25),2)})", "schottky");
        assert!((m.params["rs"] - 20.4).abs() < 1e-9 && (m.params["ibv"] / 40e-9 - (2.0f64 / 12.5).exp()).abs() < 1e-9, "{m:?}");
        assert_eq!(mapc(".model D D(IS={ISX})", "diode").class, "accurate-only");
    }

    #[test]
    fn diode_ikf_zero_and_large_m() {
        // RD36FB3-style cards: IKF=0 is "no knee" in ngspice; D02CZ3_9: M=1.548
        let m = mapc(".model RD36 D(IS=1n N=1.5 IKF=0 BV=36 IBV=1m)", "zener");
        assert_eq!(m.class, "exact", "{m:?}");
        assert!(!m.params.contains_key("ikf"), "{m:?}");
        let m = mapc(".model D02 D(IS=1n CJO=100p M=1.548)", "zener");
        assert_eq!(m.class, "exact", "{m:?}");
        assert_eq!(m.params["m"], 1.548);
    }

    #[test]
    fn diode_exact_and_approx() {
        let m = mapc(".model D1N4148 D(IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n BV=100 IBV=100u)", "diode");
        assert_eq!(m.class, "exact", "{m:?}");
        assert_eq!(m.params["is"], 2.52e-9);
        assert_eq!(m.params["cjo"], 4e-12);
        assert_eq!(m.params["bv"], 100.0);
        let m = mapc(".model BAT D(IS=1u N=1 ISR=1n IKF=0.1 mfg=Vishay type=schottky)", "schottky");
        assert_eq!(m.class, "exact", "{m:?}");
        assert_eq!((m.params["isr"], m.params["ikf"]), (1e-9, 0.1));
        assert!(!m.params.contains_key("mfg"));
        assert_eq!(m.variant.as_deref(), Some("schottky"));
        // aliases fold onto the ngspice name, the last assignment wins
        let m = mapc(".model Z D(IS=1n VB=5.1 BV=5.6 CJ=1p MJ=.3 IBVL=1m NBVL=10 FOO=3)", "zener");
        assert_eq!((m.params["bv"], m.params["cjo"], m.params["m"]), (5.6, 1e-12, 0.3));
        assert_eq!(m.class, "approx");
        assert!(m.note.contains("IBVL") && m.note.contains("FOO"), "{}", m.note);
        let m = mapc(".model R D(IS=1n RSW=2 VP=1)", "diode");
        // VP (soft reverse recovery) runs in the live diode since MD1: passed on, only RSW is approximate
        assert!(m.class == "approx" && m.note.contains("RSW") && !m.note.contains("VP") && m.params["vp"] == 1.0, "{m:?}");
        let m = mapc(".model I D(Ron=1 Roff=1meg Vfwd=.6)", "diode");
        assert_eq!(m.class, "accurate-only");
        // TNOM passes through in °C (the engine scales like DIOtemp)
        let m = mapc(".model T D(IS=1e-14 N=1 TNOM=25 XTI=2 EG=0.69 TRS=1m)", "diode");
        assert_eq!((m.params["is"], m.params["tnom"], m.params["xti"], m.params["eg"]), (1e-14, 25.0, 2.0, 0.69));
        assert_eq!(m.class, "exact", "{m:?}");
        let m = mapc(".model L3 D(LEVEL=3 IS=1n)", "diode");
        assert_eq!(m.class, "approx");
    }

    #[test]
    fn bjt_mos_jfet() {
        let m = mapc(".model Q2N2222 NPN(IS=14.34f BF=255.9 VAF=74.03 NE=1.307 ISE=14.34f IKF=.2847 RC=1 CJC=7.306p TF=411.1p mfg=Philips)", "npn");
        assert_eq!(m.class, "exact", "{m:?}");
        assert_eq!((m.params["ise"], m.params["ikf"], m.params["rc"], m.params["tf"]), (14.34e-15, 0.2847, 1.0, 411.1e-12));
        let m = mapc(".model QK NPN(IS=1e-15 BF=100 VA=50 C2=1e-13 RCO=10 VO=2 GAMMA=1e-11 PTF=30 TNOM=25)", "npn");
        assert_eq!((m.params["vaf"], m.params["ise"], m.params["tnom"]), (50.0, 1e-13, 25.0));
        assert!(m.class == "approx" && m.note.contains("Kull") && m.note.contains("PTF"), "{m:?}");
        let m = mapc(".model Q1 NPN BF 20 RB 100 TF .1NS CJC 2PF", "npn");
        assert_eq!((m.params["bf"], m.params["rb"], m.params["cjc"]), (20.0, 100.0, 2e-12));
        let m = mapc(".model QS NPN(IS=1e-15 BF=150 VAF=80 CJE=1p CJC=1p)", "npn");
        assert_eq!(m.class, "exact", "{m:?}");
        let m = mapc(".model M1 NMOS(LEVEL=1 VTO=2 KP=50u LAMBDA=0.02 RG=3 L=2u W=1m)", "nmos");
        assert_eq!(m.class, "exact", "{m:?}");
        assert_eq!((m.params["kp"], m.params["l"], m.params["w"]), (50e-6, 2e-6, 1e-3));
        assert!(!m.params.contains_key("rg") && !m.params.contains_key("level"));
        let m = mapc(".model M3 NMOS(LEVEL=3 VTO=2 THETA=.1 TOX=50n)", "nmos");
        assert_eq!((m.class.as_str(), m.params["level"], m.params["theta"]), ("exact", 3.0, 0.1));
        assert!(!m.params.contains_key("kp"));
        let m = mapc(".model M8 NMOS(LEVEL=7 VTH0=0.6 TOX=9n)", "nmos");
        assert_eq!((m.class.as_str(), m.params["level"], m.params["vth0"]), ("exact", 49.0, 0.6));
        for card in [".model M8 NMOS(LEVEL=8 CAPMOD=0)", ".model M14 NMOS(LEVEL=14)"] {
            assert_eq!(mapc(card, "nmos").class, "accurate-only", "{card}");
        }
        let m = mapc(".model J1 PJF(VTO=-2 BETA=1m)", "jfet");
        assert_eq!(m.ty, "pjf");
        assert_eq!(m.params["vto"], 2.0);
        // a full vendor JFET card: every ngspice level-1 parameter the engine implements goes on, PSpice-only terms do not
        let m = mapc(".model J2 NJF(Beta=1.517m Betatce=-500m Rd=1 Rs=2 Lambda=2.045m Vto=-846.7m Vtotc=-2.5m Is=181.3f Isr=1.747p N=1.2 Nr=2 Xti=3 Alpha=2.543u Vk=152.2 Cgd=4p M=311.4m Pb=500m Fc=500m Cgs=4.627p B=1.5 Kf=1.43e-2f Af=1)", "jfet");
        assert_eq!((m.ty.as_str(), m.class.as_str()), ("njf", "exact"), "{m:?}");
        for (k, v) in [("rd", 1.0), ("rs", 2.0), ("n", 1.2), ("b", 1.5), ("cgs", 4.627e-12), ("cgd", 4e-12), ("pb", 0.5), ("fc", 0.5), ("betatce", -0.5), ("vtotc", -2.5e-3), ("xti", 3.0), ("vto", -0.8467)] {
            assert!((m.params[k] - v).abs() <= 1e-12 * v.abs().max(1.0), "{k}: {m:?}");
        }
        assert!(!m.params.contains_key("alpha") && !m.params.contains_key("vk") && !m.params.contains_key("isr"), "{m:?}");
        assert!(m.note.contains("ALPHA") && m.note.contains("ISR"), "{m:?}");
        // 2N3993 writes VTO=-5.00-5; ngspice reads -5.00
        let m = mapc(".model J4 PJF(VTO=-5.00-5 BETA=7M)", "jfet");
        assert_eq!(m.params["vto"], 5.0, "{m:?}");
        let m = mapc(".model J3 NJF(LEVEL=2 VTO=-2 BETA=1m)", "jfet");
        assert_eq!(m.class, "accurate-only");
        let m = mapc(".model V1 VDMOS(Vto=-3 Kp=10 Rd=10m Bex=-2 m=.4 pchan)", "pmos");
        assert_eq!((m.ty.as_str(), m.class.as_str(), m.variant.as_deref()), ("pmos", "exact", Some("vdmos")));
        assert_eq!((m.params["vto"], m.params["mu"], m.params["m"]), (-3.0, -2.0, 0.4));
        let m = mapc(".model V2 VDMOS(Vto=3 Kp=10 Rthjc=1 VP=1)", "nmos");
        assert_eq!(m.class, "approx", "{m:?}");
    }
}
