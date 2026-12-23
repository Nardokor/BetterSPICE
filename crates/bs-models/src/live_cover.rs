//! `bspice models live-cover`: the live-view class of every catalog model, counts per class and kind, the stored
//! error against the vendor model and how many models are over their limit, plus what the engine's `auto_equiv`
//! maps from the pins and part number (`equiv_multi::engine_covers`) and the encrypted models that run live on a
//! built stand-in (the `encrypted live` column).
//!
//! Classes, in priority order ([`class_of`]):
//!
//! - `encrypted`: an encrypted catalog entry WITHOUT a live stand-in (an N-port placeholder or an accurate-only
//!   record is not a stand-in). A built stand-in counts as live: an encrypted entry with a model-params `exact` /
//!   `approx` record or a non-N-port model-equiv is classified by that stand-in and counted in the
//!   `encrypted live` column, so `encrypted` + `encrypted live` = the catalog's encrypted entries.
//! - `exact` / `approx`: the model-params record's `class` (the live view runs a direct-mapped or fitted device).
//!   This wins over a model-equiv record: 171 approx fits also carry an old N-port record.
//! - `equivalent` / `functional` / `placeholder`: from the model-equiv record (matched by catalog id across every
//!   kind's shard: a rekinded entry's record can still sit under its old kind). `nport` (a generic loading model of
//!   the pins, no function) is `placeholder` and is never live. Structural/electrical equivalents -- the two-terminal
//!   fit families (cap, ind, res, mov, diode), a power MOSFET or IGBT fit, a translated vendor network (`multi`
//!   whose units are not all functional blocks) -- are `equivalent`. Truth-table, sequential and timer blocks
//!   (`gate`, not/and/or/nand/nor/xor, `dff`, `counter4`, `tri`, `timer`, and `multi` packages of those) are
//!   `functional`. An N-port with a measured table/function payload is not a placeholder.
//! - `accurate-only`: a model-params record with class `accurate-only` and no model-equiv record. (An accurate-only
//!   entry that has an N-port record is `placeholder`, not `accurate-only`.)
//! - `none`: neither a model-params nor a model-equiv record and not encrypted.
//! - `non-part`: an id listed in the catalog's `non-parts.json`: helper / fragment / imported-netlist subcircuits
//!   (0/1 pins, helper names) and MOSFET thermal networks (thermal
//!   pins 50 40 100). `non-part` wins over every other class, placeholder / none / a stored equivalent included,
//!   and the model is never live; nobody removes the entry.
//!
//! Stored error and limit ([`verdict`]):
//!
//! - exact and direct-mapped approx store `dev.worst` in verification-tolerance units (`1.0` is at the tolerance;
//!   `dev.pass` is the verdict), so the limit is `1.0`.
//! - fitted approx store `fit_err` (relative error per measurement); the error is the largest measurement error.
//!   A fit is judged only when its record stores `limit` (and `over_limit`). A record with a normalised error map
//!   `norm` (error / its own limit per measurement, 1.0 = at the limit; the family interface) has error = worst
//!   ratio and limit = 1.0, with `over_limit` trusted as well. Before the family limits land, a fit keeps the best
//!   template and has no numeric limit.
//! - equivalents store `err` (and `max`, the second figure: worst impedance point / AC deviation). Records written
//!   through the family interface carry `limit` and `over_limit` and those are used; older records are judged
//!   against the limits the fitters kept them within: impedance `err <= 0.30` and `max <= 1.5`, diode `err <= 0.40`,
//!   varistor `err <= 0.15`, power MOSFET `err <= 0.35`, IGBT `err <= 0.50`, translated network `err <= 0.01` and
//!   `max <= 0.02`, functional blocks exact (`err = max = 0`).
//! - a placeholder's stored `err` is 0 by construction (the loading model is measured, not fitted); it is not a fit
//!   error, is never judged, and the model is never counted live or within a limit.
//!
//! `auto_equiv` (crates/bs-engine/src/devices/subckt.rs) maps a subcircuit with no `equiv` from its pin names and,
//! for regulators and current-sense amplifiers, its part number. A model mapped by it is counted in the
//! `auto_equiv` column; it is "caught at run time" when no stored fit (params exact / approx) or equivalent record
//! takes precedence, and "overridden" otherwise.

use crate::fit_error::FitError;
use crate::catalog::Catalog;
use crate::equiv_multi;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const USAGE: &str = "  bspice models live-cover [--json FILE] [--kind K|all] [--catalog DIR]
        the live-view class of every catalog model (exact, approx, equivalent, functional, placeholder, none,
        encrypted, accurate-only, non-part), counts per class and kind, the stored error against the vendor model
        and how many are over their limit, what the engine's auto_equiv maps from the pins and part number, the
        encrypted models that run live on a built stand-in (the encrypted live column; encrypted means
        encrypted without a stand-in), and the non-placeable entries listed in <catalog>/non-parts.json (class
        non-part, never live). --json FILE writes the report (compact JSON, one record per catalog model). A
        placeholder (N-port loading model) is never counted as live.";

/// Classes in report order.
pub const CLASSES: [LiveClass; 9] = [LiveClass::Exact, LiveClass::Approx, LiveClass::Equivalent, LiveClass::Functional, LiveClass::Placeholder, LiveClass::None, LiveClass::Encrypted, LiveClass::AccurateOnly, LiveClass::NonPart];

/// Catalog file holding the non-part list (`{non_parts: {<id>: reason}}`): entries that are not placeable parts
/// (helper / fragment / imported-netlist subcircuits and MOSFET thermal networks). live-cover counts those ids as
/// class `non-part` instead of placeholder / none / another class; nobody removes the entries.
pub const NON_PARTS_FILE: &str = "non-parts.json";

/// Equivalent types whose live part computes the part's function (truth table, state machine, timer): `functional`.
/// Everything else non-N-port is a structural/electrical equivalent (`equivalent`). New functional families (V4
/// controller, V7 timer, ...) belong here; new passive or transistor families need no entry.
const FUNCTIONAL_TYPES: &[&str] = &["gate", "not", "and", "or", "nand", "nor", "xor", "dff", "counter4", "tri", "timer"];

/// `equiv_multi/igbt.rs` `MAX_IGBT_RMS` (the module is private): the RMS of ln(Ic) limit a kept IGBT fit meets.
const IGBT_LIMIT: f64 = 0.5;

const PLACEHOLDER_NOTE: &str = "placeholder: the N-port loads the pins only and does not compute the part's function; its stored err 0 is not a fit error and it is not live";

/// Live-view class of one catalog model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LiveClass {
    Exact,
    Approx,
    Equivalent,
    Functional,
    Placeholder,
    None,
    Encrypted,
    AccurateOnly,
    /// Not a placeable part (helper / fragment / imported-netlist subcircuit or MOSFET thermal network), listed in
    /// the catalog's `non-parts.json`; never live.
    NonPart,
}

impl LiveClass {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveClass::Exact => "exact",
            LiveClass::Approx => "approx",
            LiveClass::Equivalent => "equivalent",
            LiveClass::Functional => "functional",
            LiveClass::Placeholder => "placeholder",
            LiveClass::None => "none",
            LiveClass::Encrypted => "encrypted",
            LiveClass::AccurateOnly => "accurate-only",
            LiveClass::NonPart => "non-part",
        }
    }

    pub fn index(self) -> usize {
        CLASSES.iter().position(|c| *c == self).unwrap_or(usize::MAX)
    }

    /// True for the classes that run in the live view: exact, approx, equivalent, functional. Never a placeholder.
    pub fn is_live(self) -> bool {
        matches!(self, LiveClass::Exact | LiveClass::Approx | LiveClass::Equivalent | LiveClass::Functional)
    }
}

impl std::fmt::Display for LiveClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The `equiv` object of a stored model-equiv record (`{equiv: {type, ...}}`), or the object itself when it is passed
/// directly. None when the record has no equivalent.
fn equiv_object(record: &Value) -> Option<&Value> {
    match record.get("equiv") {
        Some(v) if v.is_object() => Some(v),
        _ if record.get("type").and_then(Value::as_str).is_some() => Some(record),
        _ => None,
    }
}

fn equiv_type(record: Option<&Value>) -> Option<&str> {
    equiv_object(record?).and_then(|e| e.get("type")).and_then(Value::as_str).filter(|t| !t.is_empty())
}

fn is_functional_type(t: &str) -> bool {
    FUNCTIONAL_TYPES.contains(&t)
}

fn unit_is_functional(u: &Value) -> bool {
    u.get("type").and_then(Value::as_str).is_some_and(is_functional_type)
}

/// True for a `multi` package of functional units (several flip-flops / latches / counters, `seq.rs`): its units are
/// all `gate` records. A `multi` network (`network.rs`) has diode / R / C / L / source / transistor units.
fn multi_is_functional(record: &Value) -> bool {
    let Some(e) = equiv_object(record) else { return false };
    let Some(units) = e.get("units").and_then(Value::as_array).filter(|a| !a.is_empty()) else { return false };
    units.iter().all(unit_is_functional)
}

/// An N-port with a measured table or function payload computes the outputs (not a placeholder); a plain loading
/// N-port has only the conductance map `p: {g<a>_<b>: S}`.
fn nport_has_function(record: &Value) -> bool {
    let Some(e) = equiv_object(record) else { return false };
    let has = |o: &Value| ["table", "function", "outputs", "func"].iter().any(|k| o.get(*k).is_some_and(|v| !v.is_null()));
    has(e) || e.get("p").is_some_and(has)
}

fn parse_class(s: &str) -> Option<LiveClass> {
    Some(match s {
        "exact" => LiveClass::Exact,
        "approx" => LiveClass::Approx,
        "equivalent" => LiveClass::Equivalent,
        "functional" => LiveClass::Functional,
        "placeholder" => LiveClass::Placeholder,
        "none" => LiveClass::None,
        "encrypted" => LiveClass::Encrypted,
        "accurate-only" => LiveClass::AccurateOnly,
        _ => return None,
    })
}

/// True when a model-equiv record says it is a stand-in built from a datasheet (the family
/// interface): a built stand-in counts as live and may state its own class (a nominal capacitor or inductor built
/// from the maker's part-number code is `functional`, not `equivalent`).
fn built_record(record: &Value) -> bool {
    record.get("built_from_datasheet").and_then(Value::as_bool) == Some(true)
}

fn equiv_class(t: &str, record: &Value) -> LiveClass {
    // A live class stored on a record is read whatever built the record: a stand-in fitted from datasheet values
    // states its class, and a part built by rule (a nominal inductor from the maker's part-number code) states
    // `functional`. `built_from_datasheet` stays the separate question of where the values came from.
    if let Some(c) = record.get("class").and_then(Value::as_str).and_then(parse_class).filter(|c| c.is_live()) {
        return c;
    }
    if t == "nport" {
        // A loading N-port is a placeholder; a datasheet-built stand-in with a function payload (or a built
        // stand-in whose class was not stated) computes something and counts live.
        return if nport_has_function(record) || built_record(record) { LiveClass::Functional } else { LiveClass::Placeholder };
    }
    if t == "multi" {
        return if multi_is_functional(record) { LiveClass::Functional } else { LiveClass::Equivalent };
    }
    if is_functional_type(t) {
        LiveClass::Functional
    } else {
        LiveClass::Equivalent
    }
}

/// The class a model's stored records give it, before the encrypted flag is considered.
fn records_class(params: Option<&Value>, equiv: Option<&Value>) -> LiveClass {
    let pc = params.and_then(|p| p.get("class")).and_then(Value::as_str);
    if pc == Some("exact") {
        return LiveClass::Exact;
    }
    if pc == Some("approx") {
        return LiveClass::Approx;
    }
    if let Some(rec) = equiv {
        if let Some(t) = equiv_type(Some(rec)) {
            return equiv_class(t, rec);
        }
    }
    if pc == Some("accurate-only") {
        return LiveClass::AccurateOnly;
    }
    LiveClass::None
}

/// The live class of one catalog model from its `encrypted` flag, its stored records and the non-part list (the
/// single source of truth). `params` = model-params record, `equiv` = model-equiv
/// record, `non_part` = the id is listed in the catalog's `non-parts.json`.
///
/// `non-part` wins: a listed helper / fragment / thermal-network entry is counted non-part whatever records it has
/// (nobody removes the entry). A built stand-in counts as live: an encrypted entry with a live record (a
/// model-params exact/approx fit or a non-N-port model-equiv) is classified by that stand-in and counted in the
/// `encrypted live` column; `encrypted` means an encrypted entry WITHOUT a live stand-in (an N-port
/// placeholder or an accurate-only record is not a stand-in).
pub fn class_of(encrypted: bool, params: Option<&Value>, equiv: Option<&Value>, non_part: bool) -> LiveClass {
    if non_part {
        return LiveClass::NonPart;
    }
    let c = records_class(params, equiv);
    if encrypted && !c.is_live() {
        LiveClass::Encrypted
    } else {
        c
    }
}

/// Read the catalog's non-part list (`<dir>/non-parts.json`, `{non_parts: {<id>: <reason>}}`). A catalog without the
/// file has no non-parts; a file that exists but cannot be read or has no `non_parts` object is an error (a broken
/// list would silently move hundreds of models back to placeholder / none).
pub fn load_non_parts(dir: &std::path::Path) -> Result<BTreeMap<String, String>, FitError> {
    let p = dir.join(NON_PARTS_FILE);
    let txt = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("Cannot read {}: {e}.", p.display()).into()),
    };
    let v: Value = serde_json::from_str(&txt).map_err(|e| format!("{} is not JSON: {e}.", p.display()))?;
    let m = v.get("non_parts").and_then(Value::as_object).ok_or_else(|| format!("{} has no `non_parts` object.", p.display()))?;
    let mut out = BTreeMap::new();
    for (id, why) in m {
        let why = why.as_str().ok_or_else(|| format!("{}: the reason of {id} is not a string.", p.display()))?;
        out.insert(id.clone(), why.to_string());
    }
    Ok(out)
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if s.eq_ignore_ascii_case("inf") || s.eq_ignore_ascii_case("infinity") => Some(f64::INFINITY),
        Value::String(s) if s.eq_ignore_ascii_case("-inf") || s.eq_ignore_ascii_case("-infinity") => Some(f64::NEG_INFINITY),
        _ => None,
    }
}

/// The largest numeric value of a per-measurement error map (`fit_err`), or a plain number.
fn max_error(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Object(m) => {
            let mut mx: Option<f64> = None;
            for x in m.values() {
                if let Some(f) = num(Some(x)) {
                    mx = Some(match mx {
                        Some(a) if a.total_cmp(&f).is_ge() => a,
                        _ => f,
                    });
                }
            }
            mx
        }
        other => num(Some(other)),
    }
}

/// True when the stored error misses the limit: `err > limit`, or, when the family has a second figure, `max > limit_max`.
/// A limit of 0 means an exact match: any non-zero error (or second figure) is over.
fn exceeds(limit: Option<f64>, limit_max: Option<f64>, error: Option<f64>, error_max: Option<f64>) -> bool {
    let o1 = match (limit, error) {
        (Some(l), Some(e)) => {
            if l > 0.0 {
                e > l
            } else {
                e > 0.0
            }
        }
        _ => false,
    };
    let o2 = match (limit_max, error_max) {
        (Some(lm), Some(m)) => {
            if lm > 0.0 {
                m > lm
            } else {
                m > 0.0
            }
        }
        _ => false,
    };
    let o3 = limit == Some(0.0) && error_max.is_some_and(|m| m > 0.0);
    o1 || o2 || o3
}

/// The limits a stored record without `limit` / `over_limit` is judged against. `multi_func` = a `multi` package of
/// functional units (`seq.rs`); otherwise `multi` is a translated network.
fn family_limits(t: &str, multi_func: bool) -> (Option<f64>, Option<f64>) {
    match t {
        "cap" | "ind" | "res" => (Some(crate::equiv::MAX_Z_RMS), Some(crate::equiv::MAX_Z_PEAK)),
        "diode" => (Some(crate::equiv::MAX_I_ERR), None),
        "mov" => (Some(crate::equiv::MAX_V_ERR), None),
        "nmos" | "pmos" => (Some(equiv_multi::MAX_MOS_RMS), None),
        "igbt" => (Some(IGBT_LIMIT), None),
        "multi" => {
            if multi_func {
                (Some(0.0), None)
            } else {
                (Some(equiv_multi::network::MAX_DC_ERR), Some(equiv_multi::network::MAX_AC_ERR))
            }
        }
        t if is_functional_type(t) => (Some(0.0), None),
        _ => (None, None),
    }
}

/// The stored error and limit of one model.
#[derive(Clone, Debug, Default)]
struct Verdict {
    /// `engine` (exact), `direct map` (approx with `dev`), the fit type (`opamp`, `nmos`, ...), the equivalent
    /// family (`cap`, `diode`, `multi (network)`, ...), `nport`, or empty for none / encrypted / accurate-only.
    family: String,
    /// `tol` = engine deviation in verification-tolerance units (`1.0` = at the tolerance); `rel` = relative error
    /// against the vendor model (`0.01` = 1 %); empty = no stored live error.
    unit: &'static str,
    error: Option<f64>,
    error_max: Option<f64>,
    limit: Option<f64>,
    limit_max: Option<f64>,
    judged: bool,
    over_limit: bool,
}

fn verdict(class: LiveClass, params: Option<&Value>, equiv: Option<&Value>) -> Verdict {
    match class {
        LiveClass::Exact => {
            let (error, pass) = match params.and_then(|p| p.get("dev")).filter(|d| d.is_object()) {
                Some(d) => (num(d.get("worst")), d.get("pass").and_then(Value::as_bool)),
                None => (None, None),
            };
            let over = match pass {
                Some(p) => !p,
                None => error.is_some_and(|e| e > 1.0),
            };
            Verdict { family: "engine".into(), unit: "tol", error, error_max: None, limit: Some(1.0), limit_max: None, judged: true, over_limit: over }
        }
        LiveClass::Approx => {
            // A fit whose record carries a normalised error map (`norm`: error / its own limit per measurement, 1.0 =
            // at the limit) is judged directly: error = worst ratio, limit = 1.0 (or the stored `limit`), and a stored
            // `over_limit` can flag a figure the map does not hold.
            if let Some(nv) = params.and_then(|p| p.get("norm")).filter(|v| v.is_object()) {
                let error = max_error(Some(nv));
                let stored_limit = num(params.and_then(|p| p.get("limit"))).filter(|l| *l >= 0.0);
                let over_flag = params.and_then(|p| p.get("over_limit")).and_then(Value::as_bool);
                let limit = stored_limit.or(Some(1.0));
                let judged = error.is_some() || over_flag.is_some();
                let over = over_flag.unwrap_or(false) || exceeds(limit, None, error, None);
                let family = params.and_then(|p| p.get("type")).and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or("fit").to_string();
                return Verdict { family, unit: "rel", error, error_max: None, limit, limit_max: None, judged, over_limit: over };
            }
            // A behavioural fit (`fit_err` per measurement) is the live parameters; record its largest measurement error.
            if let Some(fe) = params.and_then(|p| p.get("fit_err")).filter(|v| !v.is_null()) {
                // An empty fit_err map is the stored "largest measurement error 0.0 %" (no measurement differed).
                let error = if fe.as_object().is_some_and(|m| m.is_empty()) { Some(0.0) } else { max_error(Some(fe)) };
                let stored_limit = num(params.and_then(|p| p.get("limit"))).filter(|l| *l >= 0.0);
                let limit_max = num(params.and_then(|p| p.get("limit_max")));
                let over_flag = params.and_then(|p| p.get("over_limit")).and_then(Value::as_bool);
                let judged = stored_limit.is_some() || over_flag.is_some();
                let over = over_flag.unwrap_or(false) || exceeds(stored_limit, limit_max, error, None);
                let family = params.and_then(|p| p.get("type")).and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or("fit").to_string();
                Verdict { family, unit: "rel", error, error_max: None, limit: stored_limit, limit_max, judged, over_limit: over }
            } else {
                // A direct map of the card (the mapped class is approx because some parameters are not implemented):
                // the engine deviation on the benches is stored as `dev` in tolerance units.
                let (error, pass) = match params.and_then(|p| p.get("dev")).filter(|d| d.is_object()) {
                    Some(d) => (num(d.get("worst")), d.get("pass").and_then(Value::as_bool)),
                    None => (None, None),
                };
                let over = match pass {
                    Some(p) => !p,
                    None => error.is_some_and(|e| e > 1.0),
                };
                let family = params.and_then(|p| p.get("type")).and_then(Value::as_str).filter(|t| !t.is_empty()).map_or_else(|| "direct map".to_string(), |t| format!("direct map ({t})"));
                Verdict { family, unit: "tol", error, error_max: None, limit: Some(1.0), limit_max: None, judged: true, over_limit: over }
            }
        }
        LiveClass::Equivalent | LiveClass::Functional => {
            let Some(record) = equiv else { return Verdict::default() };
            let t = equiv_type(Some(record)).unwrap_or("?");
            let multi_func = t == "multi" && multi_is_functional(record);
            // A datasheet-built stand-in names its own family (`datasheet-<subfamily>`) so it is never mixed with
            // the fitted families; otherwise the equivalent type is the family.
            let family = match record.get("family").and_then(Value::as_str).filter(|f| !f.is_empty()) {
                Some(f) if built_record(record) => f.to_string(),
                _ if t == "multi" => {
                    if multi_func {
                        "multi (gate)".to_string()
                    } else {
                        "multi (network)".to_string()
                    }
                }
                _ => t.to_string(),
            };
            // `err`, `max`, `limit` and `over_limit` sit at the top level of the stored record
            // (`{equiv: {...}, err, max, band, how, limit?, over_limit?}`); a bare equiv object carries them itself.
            let (e, em, stored_limit, stored_limit_max) = (num(record.get("err")), num(record.get("max")), num(record.get("limit")), num(record.get("limit_max")));
            let over_flag = record.get("over_limit").and_then(Value::as_bool);
            // A functional block (truth table, state machine, timer, or a datasheet-built nominal value) is exact
            // unless the record stores its own limit; the structural types use their family limits.
            let (rule_l, rule_lm) = if class == LiveClass::Functional { (Some(0.0), None) } else { family_limits(t, multi_func) };
            let limit = stored_limit.filter(|l| *l >= 0.0).or(rule_l);
            // The second limit of `multi` is the AC limit of a translated network. A record with its own `limit` is judged
            // by that: its `err` is the worst figure over its limit, and `max` is no AC error of a network.
            let limit_max = stored_limit_max.or(if t == "multi" && stored_limit.is_some() { None } else { rule_lm });
            // A stored over_limit is the family's verdict (it can include a figure the record does not keep, e.g. the
            // Rds(on) error of a power-MOSFET fit); the error comparison covers records that only store err / limit.
            let over = over_flag.unwrap_or(false) || exceeds(limit, limit_max, e, em);
            let judged = over_flag.is_some() || limit.is_some();
            Verdict { family, unit: "rel", error: e, error_max: em, limit, limit_max, judged, over_limit: over }
        }
        LiveClass::Placeholder => {
            // Never live: the stored err 0 is a loading-model deviation, not a fit error, and is not judged.
            let family = equiv_type(equiv).unwrap_or("nport").to_string();
            Verdict { family, unit: "", error: None, error_max: None, limit: None, limit_max: None, judged: false, over_limit: false }
        }
        LiveClass::NonPart => Verdict { family: "non-part".into(), ..Default::default() },
        LiveClass::AccurateOnly | LiveClass::None | LiveClass::Encrypted => Verdict::default(),
    }
}

/// One catalog model.
#[derive(Clone, Debug)]
pub struct ModelCover {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    pub class: LiveClass,
    pub family: String,
    pub unit: &'static str,
    pub error: Option<f64>,
    pub error_max: Option<f64>,
    pub limit: Option<f64>,
    pub limit_max: Option<f64>,
    pub judged: bool,
    pub over_limit: bool,
    /// Pins and part name map onto the engine's `auto_equiv` families (whether or not a stored record exists).
    pub auto_equiv: bool,
    /// `auto_equiv` is the live model at run time: no stored fit or equivalent takes precedence.
    pub auto_equiv_caught: bool,
    /// An encrypted catalog entry that runs live on a built stand-in (params exact/approx or a non-N-port
    /// equivalent): counted in its stand-in class and in the `encrypted live` column. An encrypted entry
    /// without a stand-in is class `encrypted` and not built.
    pub encrypted_live: bool,
    /// Validation status (`works`, `converted`, `broken`) from model-status, when stored.
    pub status: Option<String>,
    /// Why a model is over its limit, why it is not live and has no error, or the accurate-only note.
    pub note: String,
}

/// Counts of one catalog kind.
#[derive(Clone, Debug)]
pub struct KindCover {
    pub kind: String,
    pub total: usize,
    pub classes: [usize; 9],
    pub auto_equiv_mapped: usize,
    pub auto_equiv_caught: usize,
    /// Encrypted catalog entries of this kind that run live on a built stand-in (counted in `classes` by the stand-in).
    pub encrypted_live: usize,
    pub over_limit: usize,
}

/// One row of the stored-error / limit table: a class and family (e.g. `exact` / `engine`, `equivalent` / `cap`).
#[derive(Clone, Debug)]
pub struct FamilyRow {
    pub class: LiveClass,
    pub family: String,
    pub unit: &'static str,
    pub models: usize,
    pub error: usize,
    pub judged: usize,
    pub over_limit: usize,
    pub limit: Option<f64>,
    pub limit_max: Option<f64>,
    /// The judged records of this row carry different limits (show `varies` instead of one number).
    pub limit_varies: bool,
    pub median: Option<f64>,
    pub max: Option<f64>,
}

/// The `auto_equiv` column: models the engine maps from their pins and part number.
#[derive(Clone, Debug, Default)]
pub struct AutoSummary {
    pub mapped: usize,
    /// Mapped and no stored fit or equivalent takes precedence: `auto_equiv` is their live model at run time.
    pub caught: usize,
    /// Mapped but a stored fit or equivalent record takes precedence.
    pub overridden: usize,
    pub mapped_by_class: [usize; 9],
    pub caught_by_class: [usize; 9],
    pub overridden_by_class: [usize; 9],
}

/// How many stored records the report read and how many belong to catalog entries of the kinds asked for.
/// `model-status` and `model-params` are read per kind; `model-equiv` is read across every kind and looked up by
/// catalog id (a record can sit under the kind an entry had before a rekind), so its counts cover the whole catalog.
#[derive(Clone, Debug, Default)]
pub struct RecordStats {
    pub status_records: usize,
    pub status_matched: usize,
    pub params_records: usize,
    pub params_matched: usize,
    pub equiv_records: usize,
    pub equiv_matched: usize,
    /// model-equiv records whose id is not any catalog entry.
    pub equiv_stale: usize,
    /// model-equiv records matched to an entry of a different kind than the shard they are filed under.
    pub equiv_cross_kind: usize,
    /// of the covered entries, how many found their model-equiv record under another kind.
    pub equiv_cross_used: usize,
}

/// The whole cover report.
#[derive(Clone, Debug, Default)]
pub struct Cover {
    pub catalog: PathBuf,
    pub total: usize,
    pub classes: [usize; 9],
    /// Encrypted catalog entries with a built stand-in (counted in `classes` by the stand-in class).
    pub encrypted_live: usize,
    /// How many of those stand-ins were built from a datasheet; the others were fitted to runs of the vendor model.
    pub from_datasheet: usize,
    /// The stand-in class of those built models.
    pub built_by_class: [usize; 9],
    /// Non-part list: ids listed in the catalog's `non-parts.json`, matched to catalog entries, and not in the catalog.
    pub non_parts_listed: usize,
    pub non_parts_matched: usize,
    pub non_parts_missing: usize,
    /// How many covered non-part entries carry each reason.
    pub non_part_reasons: BTreeMap<String, usize>,
    pub kinds: Vec<KindCover>,
    pub families: Vec<FamilyRow>,
    pub auto: AutoSummary,
    pub records: RecordStats,
    pub models: Vec<ModelCover>,
}

impl Cover {
    pub fn count(&self, c: LiveClass) -> usize {
        self.classes[c.index()]
    }
    pub fn live(&self) -> usize {
        CLASSES.iter().filter(|c| c.is_live()).map(|c| self.count(*c)).sum()
    }
    pub fn not_live(&self) -> usize {
        self.total - self.live()
    }
    pub fn over_limit(&self) -> usize {
        self.families.iter().map(|r| r.over_limit).sum()
    }
    pub fn judged(&self) -> usize {
        self.families.iter().map(|r| r.judged).sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LimitSeen(Option<u64>, Option<u64>);

impl LimitSeen {
    fn of(limit: Option<f64>, limit_max: Option<f64>) -> LimitSeen {
        LimitSeen(limit.map(f64::to_bits), limit_max.map(f64::to_bits))
    }
}

#[derive(Default)]
struct FamAcc {
    models: usize,
    error: usize,
    judged: usize,
    over: usize,
    vals: Vec<f64>,
    limit_seen: Option<LimitSeen>,
    limit_varies: bool,
}

impl FamAcc {
    fn observe_limit(&mut self, limit: Option<f64>, limit_max: Option<f64>) {
        let seen = LimitSeen::of(limit, limit_max);
        match &self.limit_seen {
            None => self.limit_seen = Some(seen),
            Some(prev) if *prev != seen => self.limit_varies = true,
            _ => {}
        }
    }
}

/// Cover the catalog kinds `kinds` (each kind read once; every model of the kinds asked for is covered).
pub fn cover(cat: &Catalog, kinds: &[String]) -> Result<Cover, FitError> {
    let mut out = Cover { catalog: cat.dir.clone(), ..Default::default() };
    let mut fam: BTreeMap<(usize, String, &'static str), FamAcc> = BTreeMap::new();
    let status_dir = cat.dir.join("model-status");
    let params_dir = cat.dir.join("model-params");
    let equiv_dir = cat.dir.join("model-equiv");
    // The non-part list is part of the catalog (`non-parts.json`): listed ids are counted non-part, not placeholder /
    // none / another class. A catalog without the file has no non-parts.
    let non_parts = load_non_parts(&cat.dir)?;
    out.non_parts_listed = non_parts.len();
    let all_kinds = cat.kinds();
    let covered: std::collections::BTreeSet<&str> = kinds.iter().map(|s| s.as_str()).collect();
    let full = all_kinds.len() == covered.len() && all_kinds.iter().all(|k| covered.contains(k.as_str()));
    // model-equiv is read across every kind and matched by catalog id: a rekinded entry's record can still sit in
    // the shard of the kind it had before (only model-status and model-params are moved by `models reshard`).
    let mut all_equiv: BTreeMap<String, (String, Value)> = BTreeMap::new();
    for k in &all_kinds {
        for (id, v) in crate::pool::load_shards(&equiv_dir, k) {
            all_equiv.insert(id, (k.clone(), v));
        }
    }
    // Every catalog id and its kind, for the stale / cross-kind record counts (the whole catalog, also with --kind).
    let mut id_kind: BTreeMap<String, String> = BTreeMap::new();
    if !full {
        for k in &all_kinds {
            for e in cat.entries(k)? {
                id_kind.insert(e.id, k.clone());
            }
        }
    }
    let mut cross_used = 0usize;
    for kind in kinds {
        let entries = cat.entries(kind)?;
        // Load one kind's status and params at a time so its records do not sit beside every other kind's.
        let status = crate::pool::load_shards(&status_dir, kind);
        let params = crate::pool::load_shards(&params_dir, kind);
        let mut kc = KindCover { kind: kind.clone(), total: 0, classes: [0; 9], auto_equiv_mapped: 0, auto_equiv_caught: 0, encrypted_live: 0, over_limit: 0 };
        let (mut p_match, mut e_match, mut s_match) = (0usize, 0usize, 0usize);
        for e in &entries {
            if full {
                id_kind.insert(e.id.clone(), kind.clone());
            }
            let p = params.get(&e.id);
            let q = all_equiv.get(&e.id).map(|(_, v)| v);
            let st = status.get(&e.id);
            if let Some((sk, _)) = all_equiv.get(&e.id) {
                if sk != kind {
                    cross_used += 1;
                }
            }
            p_match += usize::from(p.is_some());
            e_match += usize::from(q.is_some());
            s_match += usize::from(st.is_some());
            let non_part = non_parts.get(&e.id);
            let class = class_of(e.encrypted, p, q, non_part.is_some());
            let built = e.encrypted && class.is_live();
            let v = verdict(class, p, q);
            // A non-part entry is not a placeable part: it is not counted in auto_equiv either.
            let mapped = non_part.is_none() && e.is_subckt() && equiv_multi::engine_covers(&e.mpn, &e.pins);
            // At run time a stored fit (params exact / approx) or a model-equiv record is attached to the placed
            // part and auto_equiv is not consulted; an encrypted entry with a stored fit is placed as the fit too.
            let stored_fit = matches!(p.and_then(|x| x.get("class")).and_then(Value::as_str), Some("exact") | Some("approx"));
            let caught = mapped && !stored_fit && equiv_type(q).is_none();
            let mut note = String::new();
            if class == LiveClass::NonPart {
                note = non_part.cloned().unwrap_or_default();
                *out.non_part_reasons.entry(note.clone()).or_insert(0) += 1;
                out.non_parts_matched += 1;
            } else if class == LiveClass::Placeholder {
                note = PLACEHOLDER_NOTE.to_string();
            } else if class == LiveClass::AccurateOnly {
                if let Some(n) = p.and_then(|x| x.get("note")).and_then(Value::as_str) {
                    note = n.to_string();
                }
            } else if v.over_limit {
                note = match (v.error, v.limit) {
                    (Some(err), Some(_)) if v.unit == "tol" => format!("engine deviation exceeds the verification tolerance ({})", fmt_num_err(err)),
                    (Some(err), Some(l)) => format!("over limit: {} > {}", fmt_num_err(err), fmt_num(l)),
                    _ => "over limit".to_string(),
                };
            }
            let m = ModelCover {
                id: e.id.clone(),
                mpn: e.mpn.clone(),
                kind: kind.clone(),
                class,
                family: v.family.clone(),
                unit: v.unit,
                error: v.error,
                error_max: v.error_max,
                limit: v.limit,
                limit_max: v.limit_max,
                judged: v.judged,
                over_limit: v.over_limit,
                auto_equiv: mapped,
                auto_equiv_caught: caught,
                encrypted_live: built,
                status: st.and_then(|s| s.get("s")).and_then(Value::as_str).map(str::to_string),
                note,
            };
            let ci = class.index();
            kc.total += 1;
            kc.classes[ci] += 1;
            if mapped {
                kc.auto_equiv_mapped += 1;
                out.auto.mapped += 1;
                out.auto.mapped_by_class[ci] += 1;
            }
            if caught {
                kc.auto_equiv_caught += 1;
                out.auto.caught += 1;
                out.auto.caught_by_class[ci] += 1;
            }
            if mapped && !caught {
                out.auto.overridden += 1;
                out.auto.overridden_by_class[ci] += 1;
            }
            if built {
                kc.encrypted_live += 1;
                out.encrypted_live += 1;
                out.built_by_class[ci] += 1;
                if q.is_some_and(built_record) {
                    out.from_datasheet += 1;
                }
            }
            if v.over_limit {
                kc.over_limit += 1;
            }
            let key = (ci, v.family.clone(), v.unit);
            let acc = fam.entry(key).or_default();
            acc.models += 1;
            if let Some(err) = v.error {
                acc.error += 1;
                acc.vals.push(err);
            }
            if v.judged {
                acc.judged += 1;
            }
            if v.over_limit {
                acc.over += 1;
            }
            acc.observe_limit(v.limit, v.limit_max);
            out.models.push(m);
        }
        out.total += kc.total;
        for i in 0..CLASSES.len() {
            out.classes[i] += kc.classes[i];
        }
        out.records.status_records += status.len();
        out.records.status_matched += s_match;
        out.records.params_records += params.len();
        out.records.params_matched += p_match;
        out.records.equiv_matched += e_match;
        out.kinds.push(kc);
    }
    // model-equiv statistics over the whole catalog (the records were all read for the by-id lookup).
    let mut matched = 0usize;
    let mut cross = 0usize;
    for (id, (shard_kind, _)) in &all_equiv {
        if let Some(k) = id_kind.get(id) {
            matched += 1;
            if k != shard_kind {
                cross += 1;
            }
        }
    }
    out.records.equiv_records = all_equiv.len();
    out.records.equiv_matched = matched;
    out.records.equiv_stale = all_equiv.len().saturating_sub(matched);
    out.records.equiv_cross_kind = cross;
    out.records.equiv_cross_used = cross_used;
    // Listed non-part ids that are not catalog entries (the whole catalog was indexed in `id_kind`).
    out.non_parts_missing = non_parts.keys().filter(|id| !id_kind.contains_key(*id)).count();
    for ((ci, family, unit), mut acc) in fam {
        acc.vals.sort_by(|a, b| a.total_cmp(b));
        let (median, max) = if acc.vals.is_empty() {
            (None, None)
        } else {
            let n = acc.vals.len();
            let med = if n % 2 == 1 { acc.vals[n / 2] } else { (acc.vals[n / 2 - 1] + acc.vals[n / 2]) / 2.0 };
            (Some(med), acc.vals.last().copied())
        };
        let (limit, limit_max) = match &acc.limit_seen {
            Some(LimitSeen(Some(l), lm)) => (Some(f64::from_bits(*l)), (*lm).map(f64::from_bits)),
            _ => (None, None),
        };
        out.families.push(FamilyRow {
            class: CLASSES[ci],
            family,
            unit,
            models: acc.models,
            error: acc.error,
            judged: acc.judged,
            over_limit: acc.over,
            limit,
            limit_max,
            limit_varies: acc.limit_varies,
            median,
            max,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------------ numbers

/// A short number for the error tables: 0, 4 decimals, or 2-digit scientific for very small / large values; `inf`.
fn fmt_num_err(x: f64) -> String {
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf".into() } else { "inf".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    let a = x.abs();
    if a >= 1e4 || a < 1e-4 {
        format!("{x:.2e}")
    } else {
        let s = format!("{x:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// A limit as printed in the table: `0.30`, `1.5`, `0 (exact)`, `1.0` (tolerance).
fn fmt_num(x: f64) -> String {
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf".into() } else { "inf".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    if x == 1.0 {
        return "1.0".into();
    }
    if x == x.round() && x.abs() < 1e6 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

fn limit_text(limit: Option<f64>, limit_max: Option<f64>, varies: bool, unit: &str) -> String {
    if varies {
        return "varies".into();
    }
    let Some(l) = limit else { return "-".into() };
    if l == 0.0 {
        return "0 (exact)".into();
    }
    match limit_max {
        Some(m) => format!("{} (max {})", fmt_num(l), fmt_num(m)),
        None => {
            if unit == "tol" && l == 1.0 {
                "1.0 (tolerance)".into()
            } else {
                fmt_num(l)
            }
        }
    }
}

/// A stored error value in JSON: finite numbers stay numbers, infinity is `"inf"`, absent is null.
fn json_num(x: Option<f64>) -> Value {
    match x {
        Some(v) if v.is_finite() => json!(v),
        Some(v) if v.is_infinite() => json!(if v.is_sign_negative() { "-inf" } else { "inf" }),
        _ => Value::Null,
    }
}

fn classes_json(counts: &[usize; 9]) -> Value {
    let mut m = Map::new();
    for (i, c) in CLASSES.iter().enumerate() {
        m.insert(c.as_str().into(), json!(counts[i]));
    }
    Value::Object(m)
}

fn model_json(m: &ModelCover) -> Value {
    let mut o = Map::new();
    o.insert("mpn".into(), json!(m.mpn));
    o.insert("kind".into(), json!(m.kind));
    o.insert("class".into(), json!(m.class.as_str()));
    o.insert("live".into(), json!(m.class.is_live()));
    o.insert("family".into(), if m.family.is_empty() { Value::Null } else { json!(m.family) });
    if !m.unit.is_empty() {
        o.insert("unit".into(), json!(m.unit));
    }
    o.insert("error".into(), json_num(m.error));
    o.insert("error_max".into(), json_num(m.error_max));
    o.insert("limit".into(), json_num(m.limit));
    o.insert("limit_max".into(), json_num(m.limit_max));
    o.insert("judged".into(), json!(m.judged));
    o.insert("over_limit".into(), json!(m.over_limit));
    o.insert("auto_equiv".into(), json!(m.auto_equiv));
    o.insert("auto_equiv_caught".into(), json!(m.auto_equiv_caught));
    o.insert("encrypted_live".into(), json!(m.encrypted_live));
    if let Some(s) = &m.status {
        o.insert("status".into(), json!(s));
    }
    if !m.note.is_empty() {
        o.insert("note".into(), json!(m.note));
    }
    Value::Object(o)
}

const ABOUT: &str = "Live-view cover of the model catalog: class of every model (exact, approx, equivalent, functional, placeholder, none, encrypted, accurate-only, non-part), stored error against the vendor model, limit and over-limit verdict, what the engine's auto_equiv maps from the pins and part number, the encrypted models that run live on a built stand-in (encrypted_live; encrypted means encrypted without a stand-in, so encrypted + encrypted_live = the catalog's encrypted entries), and the non-placeable entries listed in the catalog's non-parts.json (class non-part, never live). A placeholder (N-port loading model) is never live. See docs/MODELS.md.";

const LIMIT_RULES: &[&str] = &[
    "exact and direct-mapped approx: error = dev.worst in verification-tolerance units, limit 1.0, over limit when dev.pass is false",
    "fitted approx: with a normalised map norm, error = worst ratio (error / its limit), limit 1.0 (or the stored limit), over when over_limit or err > limit; else error = largest fit_err, judged only when the record stores limit (and over_limit); a fit without a numeric limit is shown but not judged",
    "cap / ind / res: err <= 0.30 and max <= 1.5; diode: err <= 0.40; mov: err <= 0.15; power MOSFET: err <= 0.35; IGBT: err <= 0.50; translated network without its own limit: err <= 0.01 and max <= 0.02; functional block: err = max = 0 (exact)",
    "a model-equiv record that stores limit / over_limit is judged by those; over_limit is trusted (it can include a figure the record does not keep, e.g. a power MOSFET's Rds(on) error)",
    "placeholder, accurate-only, none, encrypted and non-part: no live error, never judged, never live; a placeholder's stored err 0 is not a fit error",
    "non-part: ids in the catalog's non-parts.json (helper / fragment / imported-netlist subcircuits and MOSFET thermal networks, thermal pins 50 40 100) are counted non-part instead of placeholder / none / another class; a stored N-port or equivalent on a listed id is ignored; nobody removes the entry",
    "a built stand-in counts as live: an encrypted entry with a params exact/approx fit or a non-N-port equivalent is classified by that stand-in and counted in encrypted_live; encrypted means encrypted without a live stand-in, so encrypted + encrypted_live = the catalog's encrypted entries",
    "auto_equiv: mapped = pins and part number match equiv_multi::engine_covers; caught at run time = no stored fit (params exact/approx) or model-equiv record takes precedence",
];

impl Cover {
    pub fn to_json(&self) -> Value {
        let mut kinds = Map::new();
        for k in &self.kinds {
            kinds.insert(
                k.kind.clone(),
                json!({
                    "total": k.total,
                    "classes": classes_json(&k.classes),
                    "live": k.classes[LiveClass::Exact.index()] + k.classes[LiveClass::Approx.index()] + k.classes[LiveClass::Equivalent.index()] + k.classes[LiveClass::Functional.index()],
                    "auto_equiv": { "mapped": k.auto_equiv_mapped, "caught_at_run_time": k.auto_equiv_caught, "overridden": k.auto_equiv_mapped - k.auto_equiv_caught },
                    "encrypted_live": k.encrypted_live,
                    "non_part": k.classes[LiveClass::NonPart.index()],
                    "over_limit": k.over_limit,
                }),
            );
        }
        let fams: Vec<Value> = self
            .families
            .iter()
            .map(|r| {
                json!({
                    "class": r.class.as_str(),
                    "family": r.family,
                    "unit": if r.unit.is_empty() { Value::Null } else { json!(r.unit) },
                    "models": r.models,
                    "error": r.error,
                    "judged": r.judged,
                    "over_limit": r.over_limit,
                    "limit": json_num(r.limit),
                    "limit_max": json_num(r.limit_max),
                    "limit_varies": r.limit_varies,
                    "median": json_num(r.median),
                    "max": json_num(r.max),
                })
            })
            .collect();
        let mut models = BTreeMap::new();
        for m in &self.models {
            models.insert(m.id.clone(), model_json(m));
        }
        let mut by_class = Map::new();
        for c in CLASSES {
            by_class.insert(c.as_str().into(), json!(self.count(c)));
        }
        let over_by_class: Map<String, Value> = CLASSES
            .iter()
            .map(|c| (c.as_str().to_string(), json!(self.families.iter().filter(|r| r.class == *c).map(|r| r.over_limit).sum::<usize>())))
            .collect();
        let mut built_by_kind = Map::new();
        let mut non_part_by_kind = Map::new();
        for k in &self.kinds {
            if k.encrypted_live > 0 {
                built_by_kind.insert(k.kind.clone(), json!(k.encrypted_live));
            }
            if k.classes[LiveClass::NonPart.index()] > 0 {
                non_part_by_kind.insert(k.kind.clone(), json!(k.classes[LiveClass::NonPart.index()]));
            }
        }
        let non_part_by_reason: Map<String, Value> = self.non_part_reasons.iter().map(|(why, n)| (why.clone(), json!(n))).collect();
        let encrypted_total = self.count(LiveClass::Encrypted) + self.encrypted_live;
        json!({
            "about": ABOUT,
            "generated": crate::cli::now_utc(),
            "catalog": self.catalog.display().to_string(),
            "total": self.total,
            "classes": Value::Object(by_class),
            "live": self.live(),
            "not_live": self.not_live(),
            "over_limit": {
                "models": self.over_limit(),
                "judged": self.judged(),
                "by_class": over_by_class,
            },
            "auto_equiv": {
                "mapped": self.auto.mapped,
                "caught_at_run_time": self.auto.caught,
                "overridden": self.auto.overridden,
                "mapped_by_class": classes_json(&self.auto.mapped_by_class),
                "caught_by_class": classes_json(&self.auto.caught_by_class),
                "overridden_by_class": classes_json(&self.auto.overridden_by_class),
            },
            "encrypted_live": {
                "models": self.encrypted_live,
                "from_datasheet": self.from_datasheet,
                "by_class": classes_json(&self.built_by_class),
                "by_kind": Value::Object(built_by_kind),
                "note": "encrypted catalog entries that run live on a built stand-in (a model-params exact/approx fit or a non-N-port model-equiv); counted in their stand-in class. encrypted class + encrypted live = the catalog's encrypted entries.",
            },
            "encrypted": {
                "catalog_entries": encrypted_total,
                "without_standin": self.count(LiveClass::Encrypted),
                "encrypted_live": self.encrypted_live,
                "note": "encrypted without a stand-in (class encrypted) + encrypted live = encrypted catalog entries",
            },
            "non_part": {
                "models": self.count(LiveClass::NonPart),
                "listed": self.non_parts_listed,
                "matched": self.non_parts_matched,
                "not_in_catalog": self.non_parts_missing,
                "file": NON_PARTS_FILE,
                "by_kind": Value::Object(non_part_by_kind),
                "by_reason": Value::Object(non_part_by_reason),
                "note": "ids listed in the catalog's non-parts.json (helper / fragment / imported-netlist subcircuits and MOSFET thermal networks); counted non-part instead of placeholder / none / another class and never live. Nobody removes entries here.",
            },
            "records": {
                "catalog_entries": self.total,
                "model_status": { "records": self.records.status_records, "matched": self.records.status_matched },
                "model_params": { "records": self.records.params_records, "matched": self.records.params_matched },
                "model_equiv": {
                    "records": self.records.equiv_records,
                    "matched": self.records.equiv_matched,
                    "stale": self.records.equiv_stale,
                    "cross_kind": self.records.equiv_cross_kind,
                    "cross_kind_used": self.records.equiv_cross_used,
                    "note": "model-equiv shards are all read and matched by catalog id: a record can sit under the kind an entry had before a rekind (models reshard moves model-status and model-params only)",
                },
            },
            "limit_rules": LIMIT_RULES,
            "kinds": Value::Object(kinds),
            "families": fams,
            "models": Value::Object(models.into_iter().collect()),
        })
    }
}

// ------------------------------------------------------------------------------------------------------ text

fn class_table(c: &Cover) -> String {
    let mut s = String::new();
    s.push_str("live classes:\n");
    s.push_str(&format!("{:<14} {:>7} {:>8}  {}\n", "class", "models", "share", "live"));
    for cl in CLASSES {
        let n = c.count(cl);
        let share = if c.total == 0 { 0.0 } else { 100.0 * n as f64 / c.total as f64 };
        s.push_str(&format!("{:<14} {:>7} {:>7.1}%  {}\n", cl.as_str(), n, share, if cl.is_live() { "yes" } else { "no" }));
    }
    let live = c.live();
    let lshare = if c.total == 0 { 0.0 } else { 100.0 * live as f64 / c.total as f64 };
    s.push_str(&format!("{:<14} {:>7} {:>7.1}%  exact + approx + equivalent + functional\n", "live total", live, lshare));
    let nl = c.not_live();
    let nshare = if c.total == 0 { 0.0 } else { 100.0 * nl as f64 / c.total as f64 };
    s.push_str(&format!("{:<14} {:>7} {:>7.1}%  placeholder + none + encrypted + accurate-only + non-part\n", "not live", nl, nshare));
    let eqf = c.count(LiveClass::Equivalent) + c.count(LiveClass::Functional);
    s.push_str(&format!("  equivalent + functional: {eqf} (the live models that are not params exact / approx)\n"));
    let enc = c.count(LiveClass::Encrypted);
    let built = c.encrypted_live;
    let brk = CLASSES.iter().enumerate().filter(|(i, _)| c.built_by_class[*i] > 0).map(|(i, cl)| format!("{} {}", cl.as_str(), c.built_by_class[i])).collect::<Vec<_>>().join(", ");
    s.push_str(&format!("  encrypted: {enc} without a stand-in (class encrypted)\n"));
    s.push_str(&format!("  encrypted live: {built} encrypted catalog models run on a stand-in ({brk}), {} of them built from a datasheet\n", c.from_datasheet));
    s.push_str(&format!("  encrypted without a stand-in + encrypted live = {enc} + {built} = {} encrypted catalog entries\n", enc + built));
    let np = c.count(LiveClass::NonPart);
    s.push_str(&format!("  non-part: {np} not placeable parts (helper / fragment / imported-netlist subcircuits and MOSFET thermal networks) from {NON_PARTS_FILE}; never live, counted instead of placeholder / none / another class\n"));
    s
}

fn auto_lines(c: &Cover) -> String {
    let a = &c.auto;
    let mut s = String::new();
    s.push_str(&format!("auto_equiv: {} models map from their pins and part number (equiv_multi::engine_covers)\n", a.mapped));
    let breakdown = |counts: &[usize; 9]| -> String {
        CLASSES.iter().enumerate().filter(|(i, _)| counts[*i] > 0).map(|(i, cl)| format!("{} {}", cl.as_str(), counts[i])).collect::<Vec<_>>().join(", ")
    };
    s.push_str(&format!("  caught at run time (no stored fit or equivalent takes precedence): {} ({})\n", a.caught, breakdown(&a.caught_by_class)));
    s.push_str(&format!("  overridden by a stored record: {} ({})\n", a.overridden, breakdown(&a.overridden_by_class)));
    s
}

fn family_table(c: &Cover) -> String {
    let mut s = String::new();
    s.push_str("stored error and limits:\n");
    s.push_str("  tol = engine deviation in verification-tolerance units (1.0 = at the tolerance; dev.pass is the verdict)\n");
    s.push_str("  rel = relative error against the vendor model (0.01 = 1 %)\n");
    s.push_str(&format!("  {:<13} {:<20} {:>7} {:>6} {:>4} {:<16} {:>7} {:>7} {:>10} {:>10}\n", "class", "family", "models", "error", "unit", "limit", "judged", "over", "median", "max"));
    for r in &c.families {
        let limit = limit_text(r.limit, r.limit_max, r.limit_varies, r.unit);
        let med = r.median.map_or("-".to_string(), fmt_num_err);
        let max = r.max.map_or("-".to_string(), fmt_num_err);
        s.push_str(&format!(
            "  {:<13} {:<20} {:>7} {:>6} {:>4} {:<16} {:>7} {:>7} {:>10} {:>10}\n",
            r.class.as_str(),
            if r.family.is_empty() { "-" } else { r.family.as_str() },
            r.models,
            r.error,
            if r.unit.is_empty() { "-" } else { r.unit },
            limit,
            r.judged,
            r.over_limit,
            med,
            max
        ));
    }
    let over: Vec<String> = CLASSES.iter().filter_map(|cl| {
        let n: usize = c.families.iter().filter(|r| r.class == *cl).map(|r| r.over_limit).sum();
        (n > 0).then(|| format!("{} {}", cl.as_str(), n))
    }).collect();
    s.push_str(&format!("  over limit: {} of {} judged models ({})\n", c.over_limit(), c.judged(), if over.is_empty() { "none".to_string() } else { over.join(", ") }));
    s.push_str("  placeholder (N-port): not live, never judged; its stored err 0 is a loading-model deviation, not a fit error\n");
    s
}

fn kind_table(c: &Cover) -> String {
    let mut s = String::new();
    s.push_str("per kind:\n");
    let widths: Vec<usize> = CLASSES.iter().map(|cl| cl.as_str().len().max(7)).collect();
    let mut head = format!("{:<11} {:>7} ", "kind", "total");
    for (i, cl) in CLASSES.iter().enumerate() {
        head.push_str(&format!("{:>w$} ", cl.as_str(), w = widths[i]));
    }
    head.push_str(&format!("{:>11} {:>19} {:>8}\n", "auto_equiv", "encrypted live", "over"));
    s.push_str(&head);
    let row = |name: &str, total: usize, classes: &[usize; 9], auto: usize, built: usize, over: usize| -> String {
        let mut r = format!("{name:<11} {total:>7} ");
        for (i, _) in CLASSES.iter().enumerate() {
            r.push_str(&format!("{:>w$} ", classes[i], w = widths[i]));
        }
        r.push_str(&format!("{auto:>11} {built:>19} {over:>8}\n"));
        r
    };
    for k in &c.kinds {
        s.push_str(&row(&k.kind, k.total, &k.classes, k.auto_equiv_caught, k.encrypted_live, k.over_limit));
    }
    s.push_str(&row("all", c.total, &c.classes, c.auto.caught, c.encrypted_live, c.over_limit()));
    s.push_str("  auto_equiv = mapped from pins and part number with no stored fit or equivalent taking precedence;\n");
    s.push_str("  see the auto_equiv lines above for the mapped total and the records that override it\n");
    s.push_str("  encrypted live = encrypted catalog models that run live on a built stand-in, counted in their\n");
    s.push_str("  stand-in class; with the encrypted class they add up to the catalog's encrypted entries\n");
    s.push_str(&format!("  non-part = ids in the catalog's {NON_PARTS_FILE} (helper / fragment / imported-netlist subcircuits and\n"));
    s.push_str("  MOSFET thermal networks), counted non-part instead of placeholder / none / another class; never live\n");
    s
}

fn records_line(c: &Cover) -> String {
    let r = &c.records;
    format!(
        "records: model-status {} (matched {}), model-params {} (matched {}); model-equiv {} (matched {}, {} stale ids; {} filed under another kind, {} used by the covered kinds)\n",
        r.status_records,
        r.status_matched,
        r.params_records,
        r.params_matched,
        r.equiv_records,
        r.equiv_matched,
        r.equiv_stale,
        r.equiv_cross_kind,
        r.equiv_cross_used
    )
}

pub fn print_cover(c: &Cover) {
    println!("models live-cover: {} models in {} kinds, catalog {}", c.total, c.kinds.len(), c.catalog.display());
    println!();
    print!("{}", class_table(c));
    println!();
    print!("{}", auto_lines(c));
    println!();
    print!("{}", family_table(c));
    println!();
    print!("{}", kind_table(c));
    println!();
    print!("{}", records_line(c));
}

// ------------------------------------------------------------------------------------------------------ command

fn opt<'a>(opts: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    opts.iter().rev().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str())
}

fn flag(opts: &[(String, String)], flags: &[String], name: &str) -> bool {
    flags.iter().any(|f| f == name) || opts.iter().any(|(k, v)| k == name && (v == "1" || v == "true" || v.is_empty()))
}

fn catalog(opts: &[(String, String)]) -> Result<Catalog, FitError> {
    let dir = match opt(opts, &["catalog"]) {
        Some(d) => PathBuf::from(d),
        None => Catalog::find_default().ok_or("No ui/public/catalog/categories.json above the working directory. Pass --catalog <dir>.")?,
    };
    Ok(Catalog::open(&dir)?)
}

fn kinds(cat: &Catalog, opts: &[(String, String)]) -> Vec<String> {
    match opt(opts, &["kind", "k"]) {
        None | Some("all") => {
            let order = ["diode", "zener", "schottky", "led", "npn", "pnp", "jfet", "nmos", "pmos", "opamp", "comparator", "reference", "regulator", "timer", "logic", "other"];
            let mut v: Vec<String> = order.iter().filter(|k| cat.files.contains_key(**k)).map(|s| s.to_string()).collect();
            for k in cat.kinds() {
                if !v.contains(&k) {
                    v.push(k);
                }
            }
            v
        }
        Some(k) => k.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
    }
}

/// `bspice models live-cover [--json FILE] [--kind K|all] [--catalog DIR]`.
pub fn cmd(opts: &[(String, String)], flags: &[String]) -> i32 {
    if flag(opts, flags, "help") || flag(opts, flags, "h") {
        println!("{USAGE}");
        return 0;
    }
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models live-cover: {e}");
            return 1;
        }
    };
    let ks = kinds(&cat, opts);
    if ks.is_empty() {
        eprintln!("bspice models live-cover: no kind to cover (the catalog lists none).");
        return 1;
    }
    let cov = match cover(&cat, &ks) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models live-cover: {e}");
            return 1;
        }
    };
    let json_file = opt(opts, &["json"]);
    if let Some(f) = json_file {
        let txt = match serde_json::to_string(&cov.to_json()) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("bspice models live-cover: cannot encode the report: {e}");
                return 1;
            }
        };
        if let Err(e) = std::fs::write(f, txt) {
            eprintln!("bspice models live-cover: cannot write {f}: {e}");
            return 1;
        }
        eprintln!("models live-cover: report {f}");
    } else if flag(opts, flags, "json") {
        match serde_json::to_string(&cov.to_json()) {
            Ok(t) => {
                println!("{t}");
                return 0;
            }
            Err(e) => {
                eprintln!("bspice models live-cover: cannot encode the report: {e}");
                return 1;
            }
        }
    }
    print_cover(&cov);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn entry(id: &str, mpn: &str, encrypted: bool, pins: &[&str]) -> Value {
        json!({ "id": id, "mpn": mpn, "kind": "other", "encrypted": encrypted, "pins": pins, "file": "x.lib", "line": 1, "source": "raw", "type": "subckt" })
    }

    /// Write a planted catalog: `models` (one JSON entry each), and `{id: record}` maps for model-status,
    /// model-params and model-equiv under kind `other`.
    fn plant(models: &[Value], status: &[(&str, Value)], params: &[(&str, Value)], equiv: &[(&str, Value)]) -> tempfile::TempDir {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("model-status")).unwrap();
        std::fs::create_dir_all(dir.path().join("model-params")).unwrap();
        std::fs::create_dir_all(dir.path().join("model-equiv")).unwrap();
        std::fs::write(dir.path().join("categories.json"), json!({ "sources": {}, "files": { "other": ["models-other.json"] } }).to_string()).unwrap();
        std::fs::write(dir.path().join("models-other.json"), Value::Array(models.to_vec()).to_string()).unwrap();
        for (name, rows) in [("model-status", status), ("model-params", params), ("model-equiv", equiv)] {
            let mut m = Map::new();
            for (id, v) in rows {
                m.insert((*id).to_string(), v.clone());
            }
            std::fs::write(dir.path().join(name).join("other.json"), json!({ "kind": "other", "models": Value::Object(m) }).to_string()).unwrap();
        }
        dir
    }

    fn open(dir: &tempfile::TempDir) -> Catalog {
        Catalog::open(dir.path()).expect("catalog")
    }

    fn find<'a>(c: &'a Cover, id: &str) -> &'a ModelCover {
        c.models.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("no model {id}"))
    }

    /// One model of each class: exact, approx, equivalent, functional, placeholder, none, encrypted, accurate-only,
    /// non-part. The placeholder also carries accurate-only params and `err: 0.0` (it must stay placeholder, never
    /// live). The two encrypted entries cover both cases of the class rule: `x1` has a built stand-in (an approx
    /// fit) and is counted live in `approx` + `encrypted live`; `x2` has no stand-in and is `encrypted`.
    /// Three non-part entries cover both non-part kinds and the classes they override: `np1` would be a placeholder
    /// (N-port), `np2` would be none (no records), `np3` is a MOSFET thermal network that would be an equivalent
    /// (cap record) - all three are counted non-part, not placeholder / none / equivalent, and are not live.
    #[test]
    fn planted_catalog_has_one_model_of_each_class() {
        let dir = plant(
            &[
                entry("e1", "EXACT1", false, &["A", "K"]),
                entry("a1", "APPROX1", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("q1", "CAP1", false, &["1", "2"]),
                entry("g1", "GATE1", false, &["A", "B", "Y"]),
                entry("p1", "PLACE1", false, &["IN", "OUT", "GND"]),
                entry("n1", "2N5060", false, &["A", "K", "G"]),
                entry("x1", "ENC1", true, &["IN", "OUT", "GND"]),
                entry("x2", "ENC2", true, &["IN", "OUT", "GND"]),
                entry("t1", "ACC1", false, &["D", "G", "S"]),
                entry("np1", "HELPER1", false, &["A", "K"]),
                entry("np2", "ONE_PIN", false, &["IN"]),
                entry("np3", "014LTHM_FC", false, &["50", "40", "100"]),
            ],
            &[("e1", json!({ "s": "works" })), ("g1", json!({ "s": "converted" }))],
            &[
                ("e1", json!({ "class": "exact", "type": "diode", "params": {}, "dev": { "pass": true, "worst": 0.25 } })),
                ("a1", json!({ "class": "approx", "type": "opamp", "params": {}, "fit_err": { "gbw": 0.04, "slew": 0.02 }, "note": "Behavioural fit from the vendor subcircuit benches. Largest measurement error 4.0 %." })),
                // accurate-only params on the placeholder: the N-port record must win and the model is not live
                ("p1", json!({ "class": "accurate-only", "type": "", "params": {}, "note": "no live fit" })),
                // a built stand-in on an encrypted entry: counts live, classified by the stand-in, encrypted live
                ("x1", json!({ "class": "approx", "type": "reg", "params": {}, "fit_err": { "vout": 0.01 } })),
                ("t1", json!({ "class": "accurate-only", "type": "", "params": {}, "note": "Parameter IS is an expression that depends on circuit parameters." })),
            ],
            &[
                ("q1", json!({ "equiv": { "type": "cap", "p": { "c": 1e-6, "esr": 0.03 } }, "err": 0.05, "max": 0.2, "band": [100.0, 1e6], "how": "capacitor 1 uF" })),
                ("g1", json!({ "equiv": { "type": "gate", "variant": "lut2x1", "p": { "family": "hc" }, "pins": [0, 1, 2] }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "truth table" })),
                // the placeholder's stored err is 0.0: it must not be read as a fit error or a live model
                ("p1", json!({ "equiv": { "type": "nport", "p": { "g0_n": 1e-9 } }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model measured at 5 V" })),
                // a non-part's N-port and a thermal network's equivalent: both must be overridden by the list
                ("np1", json!({ "equiv": { "type": "nport", "p": {} }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model" })),
                ("np3", json!({ "equiv": { "type": "cap", "p": {} }, "err": 0.05, "max": 0.1, "band": [0.0, 0.0], "how": "capacitor" })),
            ],
        );
        // the non-part list (with one id that is not in the catalog: counted as missing)
        std::fs::write(
            dir.path().join(NON_PARTS_FILE),
            json!({ "non_parts": {
                "np1": "helper/fragment name",
                "np2": "not a placeable part: 0/1 pins",
                "np3": "not a placeable part: thermal network (power-MOSFET thermal RC, pins 50 40 100)",
                "gone": "not a placeable part: 0/1 pins"
            } })
            .to_string(),
        )
        .unwrap();
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");

        assert_eq!(cov.total, 12, "9 classes + the encrypted entry with a stand-in + 2 extra non-parts");
        for cl in CLASSES {
            let want = match cl {
                LiveClass::Approx => 2,
                LiveClass::NonPart => 3,
                _ => 1,
            };
            assert_eq!(cov.count(cl), want, "class {cl}: {:?}", cov.classes);
        }
        assert_eq!(cov.live(), 5, "exact + approx (2: plain + built) + equivalent + functional; non-parts are not live");
        assert_eq!(cov.not_live(), 7, "placeholder + none + encrypted (without a stand-in) + accurate-only + 3 non-part");
        assert_eq!(cov.encrypted_live, 1, "one encrypted model with a built stand-in");
        assert_eq!(cov.built_by_class[LiveClass::Approx.index()], 1);
        assert_eq!(cov.count(LiveClass::Encrypted) + cov.encrypted_live, 2, "encrypted without stand-in + encrypted live = encrypted catalog entries");
        assert_eq!((cov.non_parts_listed, cov.non_parts_matched, cov.non_parts_missing), (4, 3, 1));
        assert_eq!(cov.non_part_reasons.len(), 3);
        let k = &cov.kinds[0];
        assert_eq!(k.kind, "other");
        assert_eq!(k.total, 12);
        assert_eq!(k.classes, [1, 2, 1, 1, 1, 1, 1, 1, 3], "one of each class, the built approx, 3 non-part in kind other");
        assert_eq!(k.encrypted_live, 1);

        // exact: dev 0.25 of the tolerance, within
        let e = find(&cov, "e1");
        assert_eq!(e.class, LiveClass::Exact);
        assert!(e.class.is_live());
        assert_eq!((e.error, e.limit, e.judged, e.over_limit), (Some(0.25), Some(1.0), true, false));
        assert_eq!(e.unit, "tol");
        assert_eq!(e.status.as_deref(), Some("works"));

        // approx fit: largest fit_err 0.04, no stored limit -> shown, not judged
        let a = find(&cov, "a1");
        assert_eq!(a.class, LiveClass::Approx);
        assert_eq!((a.error, a.limit, a.judged, a.over_limit), (Some(0.04), None, false, false));
        assert_eq!(a.unit, "rel");
        assert_eq!(a.family, "opamp");

        // equivalent: cap err 0.05, limit 0.30 / max 1.5
        let q = find(&cov, "q1");
        assert_eq!(q.class, LiveClass::Equivalent);
        assert_eq!((q.error, q.error_max, q.limit, q.limit_max, q.judged, q.over_limit), (Some(0.05), Some(0.2), Some(0.30), Some(1.5), true, false));

        // functional: truth table, exact
        let g = find(&cov, "g1");
        assert_eq!(g.class, LiveClass::Functional);
        assert_eq!((g.error, g.limit, g.judged, g.over_limit), (Some(0.0), Some(0.0), true, false));
        assert_eq!(g.status.as_deref(), Some("converted"));

        // placeholder: nport, never live, err 0.0 ignored, accurate-only params do not win
        let p = find(&cov, "p1");
        assert_eq!(p.class, LiveClass::Placeholder);
        assert!(!p.class.is_live());
        assert_eq!((p.error, p.error_max, p.limit, p.judged, p.over_limit), (None, None, None, false, false));
        assert!(p.note.contains("placeholder"), "{}", p.note);

        // none: no records; its pins (A K G) and name (2N5060) are an auto_equiv SCR
        let n = find(&cov, "n1");
        assert_eq!(n.class, LiveClass::None);
        assert!(!n.class.is_live());
        assert!(n.auto_equiv && n.auto_equiv_caught, "auto_equiv must catch the SCR: {n:?}");

        // encrypted with a built stand-in: counts live in the stand-in class, encrypted live; its fit_err is
        // shown and, with no stored limit, not judged
        let x = find(&cov, "x1");
        assert_eq!(x.class, LiveClass::Approx);
        assert!(x.encrypted_live && x.class.is_live());
        assert_eq!((x.error, x.limit, x.judged, x.over_limit), (Some(0.01), None, false, false));
        assert_eq!(x.family, "reg");

        // encrypted without a stand-in: the encrypted class, not live, no built flag, no live error
        let x2 = find(&cov, "x2");
        assert_eq!(x2.class, LiveClass::Encrypted);
        assert!(!x2.encrypted_live && !x2.class.is_live());
        assert_eq!((x2.error, x2.judged, x2.over_limit), (None, false, false));

        // accurate-only with no equivalent: not live, its note is kept
        let t = find(&cov, "t1");
        assert_eq!(t.class, LiveClass::AccurateOnly);
        assert_eq!((t.error, t.judged, t.over_limit), (None, false, false));
        assert!(t.note.contains("Parameter IS"), "{}", t.note);

        // non-part: the list wins over the record. np1 would be a placeholder (N-port), np2 would be none,
        // np3 would be an equivalent (cap) - all three are non-part, never live, no error, and their reason is kept.
        let n1 = find(&cov, "np1");
        assert_eq!(n1.class, LiveClass::NonPart);
        assert!(!n1.class.is_live() && !n1.encrypted_live && !n1.auto_equiv);
        assert_eq!((n1.error, n1.judged, n1.over_limit), (None, false, false));
        assert_eq!(n1.note, "helper/fragment name");
        let n2 = find(&cov, "np2");
        assert_eq!(n2.class, LiveClass::NonPart, "no record: non-part, not none");
        assert_eq!(n2.note, "not a placeable part: 0/1 pins");
        let n3 = find(&cov, "np3");
        assert_eq!(n3.class, LiveClass::NonPart, "a thermal network with a cap record: non-part, not equivalent");
        assert!(!n3.class.is_live());
        assert_eq!((n3.error, n3.judged, n3.over_limit), (None, false, false), "the stored equivalent's error is ignored");
        assert_eq!(n3.note, "not a placeable part: thermal network (power-MOSFET thermal RC, pins 50 40 100)");
        assert_eq!(n3.family, "non-part");
        let npr = cov.families.iter().find(|r| r.class == LiveClass::NonPart).expect("non-part row");
        assert_eq!((npr.family.as_str(), npr.models, npr.error, npr.judged, npr.over_limit), ("non-part", 3, 0, 0, 0));

        // auto_equiv: only the SCR; caught at run time; nothing overridden; non-part entries are not counted
        assert_eq!((cov.auto.mapped, cov.auto.caught, cov.auto.overridden), (1, 1, 0));
        assert_eq!(k.auto_equiv_mapped, 1);
        assert_eq!(k.auto_equiv_caught, 1);
        assert_eq!(cov.over_limit(), 0);
        assert_eq!(cov.records.params_matched, 5);
        assert_eq!(cov.records.equiv_matched, 5);

        // the command writes the same report as JSON and prints the table; --kind other is accepted
        let jf = dir.path().join("cover.json");
        let opts = vec![("catalog".to_string(), dir.path().display().to_string()), ("json".to_string(), jf.display().to_string())];
        assert_eq!(cmd(&opts, &[]), 0);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&jf).unwrap()).unwrap();
        assert_eq!(v["total"], 12);
        assert_eq!(v["live"], 5);
        assert_eq!(v["not_live"], 7);
        for cl in CLASSES {
            let want = match cl {
                LiveClass::Approx => 2,
                LiveClass::NonPart => 3,
                _ => 1,
            };
            assert_eq!(v["classes"][cl.as_str()], want, "json class {cl}");
        }
        assert_eq!(v["encrypted_live"]["models"], 1);
        assert_eq!(v["encrypted_live"]["by_class"]["approx"], 1);
        assert_eq!(v["encrypted_live"]["by_kind"]["other"], 1);
        assert_eq!(v["encrypted"]["catalog_entries"], 2);
        assert_eq!(v["encrypted"]["without_standin"], 1);
        assert_eq!(v["encrypted"]["encrypted_live"], 1);
        assert_eq!(v["non_part"]["models"], 3);
        assert_eq!(v["non_part"]["listed"], 4);
        assert_eq!(v["non_part"]["matched"], 3);
        assert_eq!(v["non_part"]["not_in_catalog"], 1);
        assert_eq!(v["non_part"]["file"], "non-parts.json");
        assert_eq!(v["non_part"]["by_kind"]["other"], 3);
        assert_eq!(v["non_part"]["by_reason"]["not a placeable part: 0/1 pins"], 1);
        assert_eq!(v["non_part"]["by_reason"]["not a placeable part: thermal network (power-MOSFET thermal RC, pins 50 40 100)"], 1);
        assert_eq!(v["models"]["np1"]["class"], "non-part");
        assert_eq!(v["models"]["np1"]["live"], false);
        assert_eq!(v["models"]["np1"]["error"], Value::Null);
        assert_eq!(v["models"]["np1"]["judged"], false);
        assert_eq!(v["models"]["np3"]["class"], "non-part");
        assert_eq!(v["models"]["np3"]["family"], "non-part");
        assert_eq!(v["models"]["np3"]["note"], "not a placeable part: thermal network (power-MOSFET thermal RC, pins 50 40 100)");
        assert_eq!(v["models"]["x1"]["class"], "approx");
        assert_eq!(v["models"]["x1"]["encrypted_live"], true);
        assert_eq!(v["models"]["x2"]["class"], "encrypted");
        assert_eq!(v["models"]["x2"]["encrypted_live"], false);
        assert_eq!(v["auto_equiv"]["mapped"], 1);
        assert_eq!(v["auto_equiv"]["caught_at_run_time"], 1);
        assert_eq!(v["models"]["p1"]["class"], "placeholder");
        assert_eq!(v["models"]["p1"]["live"], false);
        assert_eq!(v["models"]["p1"]["error"], Value::Null);
        assert_eq!(v["models"]["p1"]["over_limit"], false);
        assert_eq!(v["models"]["n1"]["auto_equiv_caught"], true);
        assert_eq!(v["models"]["q1"]["limit"], 0.30);
        assert_eq!(v["kinds"]["other"]["classes"]["functional"], 1);
        assert_eq!(v["kinds"]["other"]["classes"]["non-part"], 3);
        assert_eq!(v["kinds"]["other"]["non_part"], 3);
        assert_eq!(v["kinds"]["other"]["encrypted_live"], 1);
        assert_eq!(v["over_limit"]["models"], 0);
    }

    /// The encrypted class rule: only a built stand-in counts. A params exact/approx fit or a non-N-port
    /// equivalent makes an encrypted entry live, classified by the stand-in and counted `encrypted live`;
    /// accurate-only params or an N-port loading record are not stand-ins, so the entry stays `encrypted`.
    #[test]
    fn encrypted_models_without_a_live_standin_stay_encrypted() {
        let dir = plant(
            &[entry("e_acc", "E1", true, &["A", "K"]), entry("e_np", "E2", true, &["A", "K"]), entry("e_eq", "E3", true, &["1", "2"]), entry("e_ex", "E4", true, &["A", "K"]), entry("e_code", "E5", true, &["1", "2"])],
            &[],
            &[
                ("e_acc", json!({ "class": "accurate-only", "type": "", "params": {}, "note": "no live fit" })),
                ("e_ex", json!({ "class": "exact", "type": "diode", "params": {}, "dev": { "pass": true, "worst": 0.1 } })),
            ],
            &[
                ("e_np", json!({ "equiv": { "type": "nport", "p": {} }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model" })),
                ("e_eq", json!({ "equiv": { "type": "cap", "p": {} }, "err": 0.05, "max": 0.1, "band": [0.0, 0.0], "how": "capacitor" })),
                // a datasheet-built stand-in from the maker's part-number code: a nominal capacitor, class functional,
                // its own family; it counts live and encrypted live, not as equivalent by its `cap` type
                ("e_code", json!({ "equiv": { "type": "cap", "p": { "c": 1e-8 } }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "nominal value from the part number", "built_from_datasheet": true, "class": "functional", "family": "datasheet-cap" })),
            ],
        );
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");
        let m = |id: &str| find(&cov, id);
        assert_eq!(m("e_acc").class, LiveClass::Encrypted, "accurate-only is not a stand-in");
        assert!(!m("e_acc").encrypted_live);
        assert_eq!(m("e_np").class, LiveClass::Encrypted, "an N-port loading record is not a stand-in");
        assert!(!m("e_np").encrypted_live && !m("e_np").class.is_live());
        assert_eq!(m("e_np").error, None);
        assert_eq!(m("e_eq").class, LiveClass::Equivalent);
        assert!(m("e_eq").encrypted_live && m("e_eq").class.is_live());
        assert_eq!(m("e_ex").class, LiveClass::Exact);
        assert!(m("e_ex").encrypted_live && m("e_ex").class.is_live());
        // a record that states built_from_datasheet and its class: the stated class wins over the equiv type
        assert_eq!(m("e_code").class, LiveClass::Functional);
        assert!(m("e_code").encrypted_live && m("e_code").class.is_live());
        assert_eq!(m("e_code").family, "datasheet-cap");
        assert_eq!((m("e_code").error, m("e_code").limit, m("e_code").judged, m("e_code").over_limit), (Some(0.0), Some(0.0), true, false));
        assert_eq!(cov.count(LiveClass::Encrypted), 2);
        assert_eq!(cov.encrypted_live, 3);
        assert_eq!(cov.from_datasheet, 1, "only the part-number capacitor; the other two were fitted to the vendor model");
        assert_eq!(cov.built_by_class[LiveClass::Equivalent.index()], 1);
        assert_eq!(cov.built_by_class[LiveClass::Exact.index()], 1);
        assert_eq!(cov.built_by_class[LiveClass::Functional.index()], 1);
        assert_eq!(cov.count(LiveClass::Encrypted) + cov.encrypted_live, 5, "encrypted without stand-in + encrypted live = encrypted catalog entries");
        let k = &cov.kinds[0];
        assert_eq!(k.encrypted_live, 3);
        assert_eq!(k.classes[LiveClass::Encrypted.index()], 2);
        assert_eq!(k.classes[LiveClass::Functional.index()], 1);
        let v = cov.to_json();
        assert_eq!(v["encrypted_live"]["models"], 3);
        assert_eq!(v["encrypted_live"]["by_class"]["exact"], 1);
        assert_eq!(v["encrypted_live"]["by_class"]["equivalent"], 1);
        assert_eq!(v["encrypted_live"]["by_class"]["functional"], 1);
        assert_eq!(v["encrypted"]["catalog_entries"], 5);
        assert_eq!(v["encrypted"]["without_standin"], 2);
        assert_eq!(v["encrypted"]["encrypted_live"], 3);
        assert_eq!(v["models"]["e_np"]["class"], "encrypted");
        assert_eq!(v["models"]["e_eq"]["encrypted_live"], true);
        assert_eq!(v["models"]["e_code"]["class"], "functional");
        assert_eq!(v["models"]["e_code"]["family"], "datasheet-cap");
        assert_eq!(v["models"]["e_code"]["encrypted_live"], true);
    }

    /// The stored error and the limit verdict: engine tolerance, fit limits, equivalent family limits, stored
    /// `limit` / `over_limit`, and a placeholder that is never judged.
    #[test]
    fn stored_errors_and_over_limit_use_the_family_limits() {
        let dev = |pass: bool, worst: f64| json!({ "class": "exact", "type": "diode", "params": {}, "dev": { "pass": pass, "worst": worst } });
        let fit = |limit: Option<f64>, over: Option<bool>, err: f64, ty: &str| {
            let mut v = json!({ "class": "approx", "type": ty, "params": {}, "fit_err": { "m": err } });
            if let Some(l) = limit {
                v["limit"] = json!(l);
            }
            if let Some(o) = over {
                v["over_limit"] = json!(o);
            }
            v
        };
        let eq = |ty: &str, err: f64, max: f64, extra: Value| {
            let mut e = json!({ "equiv": { "type": ty, "p": {} }, "err": err, "max": max, "band": [0.0, 0.0], "how": "fit" });
            if let Value::Object(m) = extra {
                for (k, v) in m {
                    e[k] = v;
                }
            }
            e
        };
        let dir = plant(
            &[
                entry("c_over", "C1", false, &["1", "2"]),
                entry("c_max", "C2", false, &["1", "2"]),
                entry("c_ok", "C3", false, &["1", "2"]),
                entry("c_stored", "C4", false, &["1", "2"]),
                entry("d_over", "D1", false, &["A", "K"]),
                entry("m_over", "M1", false, &["A", "K"]),
                entry("q_over", "Q1", false, &["D", "G", "S"]),
                entry("i_over", "I1", false, &["C", "G", "E"]),
                entry("n_dc", "N1", false, &["A", "K", "C"]),
                entry("n_ac", "N2", false, &["A", "K", "C"]),
                entry("n_ok", "N3", false, &["A", "K", "C"]),
                entry("g_ok", "G1", false, &["A", "B", "Y"]),
                entry("g_over", "G2", false, &["A", "B", "Y"]),
                entry("e_over", "E1", false, &["A", "K"]),
                entry("e_ok", "E2", false, &["A", "K"]),
                entry("a_over", "A1", false, &["IN", "OUT", "GND"]),
                entry("a_ok", "A2", false, &["IN", "OUT", "GND"]),
                entry("f_nolimit", "F1", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("f_over", "F2", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("f_ok", "F3", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("nrm_over", "N1", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("nrm_ok", "N2", false, &["IN+", "IN-", "OUT", "V+", "V-"]),
                entry("p1", "P1", false, &["IN", "OUT", "GND"]),
                entry("mass", "MO1", false, &["D", "G", "S"]),
                entry("ms_over", "MO2", false, &["D", "G", "S"]),
            ],
            &[],
            &[
                ("e_over", dev(false, 1.5)),
                ("e_ok", dev(true, 0.5)),
                ("a_over", json!({ "class": "approx", "type": "reg", "params": {}, "dev": { "pass": false, "worst": 2.0 } })),
                ("a_ok", json!({ "class": "approx", "type": "reg", "params": {}, "dev": { "pass": true, "worst": 0.5 } })),
                ("f_nolimit", fit(None, None, 0.2, "opamp")),
                ("f_over", fit(Some(0.1), Some(true), 0.2, "opamp")),
                ("f_ok", fit(Some(0.1), Some(false), 0.05, "opamp")),
                // a fit with the normalised map (error / its own limit; 1.0 = at the limit): worst ratio 1.2 is over
                ("nrm_over", json!({ "class": "approx", "type": "opamp", "params": {}, "fit_err": { "gbw": 0.1, "pm_deg": 12.0 }, "norm": { "gbw": 0.5, "pm": 1.2 }, "over_limit": true })),
                ("nrm_ok", json!({ "class": "approx", "type": "opamp", "params": {}, "fit_err": { "gbw": 0.05, "pm_deg": 4.0 }, "norm": { "gbw": 0.5, "pm": 0.4 }, "over_limit": false })),
                ("p1", json!({ "class": "accurate-only", "type": "", "params": {}, "note": "no fit" })),
                ("ms_over", json!({ "class": "approx", "type": "nmos", "params": {}, "fit_err": { "rms": 0.1 }, "limit": 0.35, "over_limit": true })),
            ],
            &[
                ("c_over", eq("cap", 0.31, 0.2, json!({}))),
                ("c_max", eq("cap", 0.10, 2.0, json!({}))),
                ("c_ok", eq("cap", 0.10, 0.5, json!({}))),
                // stored limit 0.20 and max 3.0: the family's peak limit (1.5) still applies
                ("c_stored", eq("cap", 0.10, 3.0, json!({ "limit": 0.20 }))),
                ("d_over", eq("diode", 0.41, 0.41, json!({}))),
                ("m_over", eq("mov", 0.16, 0.16, json!({}))),
                ("q_over", eq("nmos", 0.36, 0.2, json!({ "equiv": { "type": "nmos", "variant": "power", "p": {} } }))),
                ("i_over", eq("igbt", 0.51, 0.3, json!({}))),
                ("n_dc", eq("multi", 0.02, 0.0, json!({ "equiv": { "type": "multi", "units": [{ "type": "diode", "p": {}, "pins": [0, 1] }] } }))),
                ("n_ac", eq("multi", 0.005, 0.03, json!({ "equiv": { "type": "multi", "units": [{ "type": "res", "p": {}, "pins": [0, 1] }] } }))),
                ("n_ok", eq("multi", 0.005, 0.01, json!({ "equiv": { "type": "multi", "units": [{ "type": "diode", "p": {}, "pins": [0, 1] }] } }))),
                ("g_ok", eq("gate", 0.0, 0.0, json!({ "equiv": { "type": "gate", "variant": "lut2x1", "p": {} } }))),
                ("g_over", eq("gate", 0.001, 0.0, json!({ "equiv": { "type": "gate", "variant": "lut2x1", "p": {} } }))),
                ("mass", eq("nmos", 0.1, 0.2, json!({ "equiv": { "type": "nmos", "variant": "power", "p": {} }, "over_limit": true }))),
                ("p1", json!({ "equiv": { "type": "nport", "p": {} }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model" })),
            ],
        );
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");

        let over = |id: &str, want: bool| {
            let m = find(&cov, id);
            assert_eq!(m.over_limit, want, "{id}: {m:?}");
            assert!(m.judged, "{id} should be judged: {m:?}");
        };
        over("c_over", true);
        over("c_max", true);
        over("c_ok", false);
        over("c_stored", true);
        over("d_over", true);
        over("m_over", true);
        over("q_over", true);
        over("i_over", true);
        over("n_dc", true);
        over("n_ac", true);
        over("n_ok", false);
        over("g_ok", false);
        over("g_over", true);
        over("e_over", true);
        over("e_ok", false);
        over("a_over", true);
        over("a_ok", false);
        over("f_over", true);
        over("f_ok", false);
        over("nrm_over", true);
        over("nrm_ok", false);
        over("mass", true);
        over("ms_over", true);

        // normalised map: error = worst ratio (1.2), limit 1.0; the in-limit fit has error 0.5
        let no = find(&cov, "nrm_over");
        assert_eq!((no.error, no.limit, no.judged, no.over_limit), (Some(1.2), Some(1.0), true, true));
        let nk = find(&cov, "nrm_ok");
        assert_eq!((nk.error, nk.limit, nk.judged, nk.over_limit), (Some(0.5), Some(1.0), true, false));

        // a fit without a stored limit is shown (error 0.2) but not judged
        let f = find(&cov, "f_nolimit");
        assert_eq!(f.class, LiveClass::Approx);
        assert_eq!((f.error, f.limit, f.judged, f.over_limit), (Some(0.2), None, false, false));

        // placeholder: accurate-only params + nport, err 0.0 -> not live, no error, not judged, never over
        let p = find(&cov, "p1");
        assert_eq!(p.class, LiveClass::Placeholder);
        assert_eq!((p.error, p.limit, p.judged, p.over_limit), (None, None, false, false));

        // the over-limit count covers the judged live models only
        let expected_over = ["c_over", "c_max", "c_stored", "d_over", "m_over", "q_over", "i_over", "n_dc", "n_ac", "g_over", "e_over", "a_over", "f_over", "nrm_over", "mass", "ms_over"].len();
        assert_eq!(cov.over_limit(), expected_over);
        assert_eq!(cov.judged(), cov.models.iter().filter(|m| m.judged).count());
        // the exact and direct-map rows use the tolerance unit and limit 1.0
        let ex = cov.families.iter().find(|r| r.class == LiveClass::Exact).expect("exact row");
        assert_eq!((ex.unit, ex.limit, ex.error, ex.judged, ex.over_limit), ("tol", Some(1.0), 2, 2, 1));
        let dm = cov.families.iter().find(|r| r.class == LiveClass::Approx && r.family.starts_with("direct map")).expect("direct map row");
        assert_eq!((dm.unit, dm.limit, dm.error, dm.judged, dm.over_limit), ("tol", Some(1.0), 2, 2, 1));
        // JSON keeps infinity / absent as null and the limits as numbers
        let v = cov.to_json();
        assert_eq!(v["models"]["f_nolimit"]["judged"], false);
        assert_eq!(v["models"]["f_nolimit"]["error"], 0.2);
        assert_eq!(v["models"]["p1"]["error"], Value::Null);
        assert_eq!(v["over_limit"]["models"], expected_over);
    }

    /// A network record written through `EquivOut::record()` keeps its `over_limit` flag: `live_cover` judges it over
    /// its limit (not a fit within its limit), while the same record without the flag is within limit. This is what
    /// keeps a `too slow live` or over-bench network out of the live fits when the record is read back from the catalog.
    #[test]
    fn a_stored_over_limit_record_is_not_a_live_fit() {
        let o = crate::equiv::EquivOut {
            id: "n1".into(),
            mpn: "NET1".into(),
            kind: "other".into(),
            status: "fit".into(),
            family: "network".into(),
            equiv: Some(json!({ "type": "multi", "nodes": 0, "units": [{ "type": "res", "pins": [1, 2], "p": { "r": 10.0 } }] })),
            err: 0.001,
            max: 0.001,
            band: (0.0, 0.0),
            limit: 1.0,
            over_limit: true,
            how: "Measured on the vendor model. The vendor's own network, 1 element, DC 0.01 %, AC 0.01 %, unpowered check, over the limit, live 0.2 ms/step.".into(),
            ..Default::default()
        };
        let record = o.record();
        assert_eq!(record["over_limit"], json!(true), "record() must store over_limit: {record}");
        // what record() stored before the fix: the same record without the flag (err 0.001 <= limit 1.0)
        let mut unflagged = record.clone();
        unflagged.as_object_mut().unwrap().remove("over_limit");
        let over_dir = plant(&[entry("n1", "NET1", false, &["IN", "OUT", "GND"])], &[], &[], &[("n1", record)]);
        let cov_over = cover(&open(&over_dir), &["other".to_string()]).expect("cover");
        let m = find(&cov_over, "n1");
        assert_eq!(m.class, LiveClass::Equivalent);
        assert!(m.judged && m.over_limit, "a stored over_limit is the verdict: {m:?}");
        assert!(m.note.contains("over limit"), "{}", m.note);
        assert_eq!(cov_over.over_limit(), 1);
        let plain_dir = plant(&[entry("n1", "NET1", false, &["IN", "OUT", "GND"])], &[], &[], &[("n1", unflagged)]);
        let cov_plain = cover(&open(&plain_dir), &["other".to_string()]).expect("cover");
        let p = find(&cov_plain, "n1");
        assert!(p.judged && !p.over_limit, "without the flag the same record is within its limit: {p:?}");
        assert_eq!(cov_plain.over_limit(), 0);
    }

    /// A live `class` stored on any model-equiv record is read, not only on datasheet-built ones: a nominal
    /// inductor built from the maker's part-number code is `functional` in the coverage report, as it is in the
    /// automatic run; `encrypted_live` and `from_datasheet` stay false (the values did not come from a datasheet).
    #[test]
    fn a_live_class_on_any_record_is_read() {
        let dir = plant(
            &[entry("ind1", "IND1", false, &["1", "2"]), entry("cap1", "CAP1", false, &["1", "2"])],
            &[],
            &[],
            &[
                ("ind1", json!({ "equiv": { "type": "ind", "p": { "l": 1e-5 } }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "nominal value from the part number", "class": "functional", "family": "partnum-inductor", "built_from_datasheet": false })),
                ("cap1", json!({ "equiv": { "type": "cap", "p": {} }, "err": 0.01, "max": 0.01, "band": [0.0, 0.0], "how": "fit", "class": "equivalent", "built_from_datasheet": false })),
            ],
        );
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");
        assert_eq!(find(&cov, "ind1").class, LiveClass::Functional, "a live class on a record built by rule is read");
        assert_eq!(find(&cov, "cap1").class, LiveClass::Equivalent);
        assert_eq!(cov.encrypted_live, 0, "not a datasheet-built stand-in");
        assert_eq!(cov.from_datasheet, 0, "not a datasheet-built stand-in");
        assert!(!find(&cov, "ind1").encrypted_live);
    }

    /// The AC limit of a translated network is not laid on a `multi` record of another family, which has its own limit.
    #[test]
    fn the_network_ac_limit_judges_networks_only() {
        let units = json!({ "type": "multi", "units": [{ "type": "res", "p": { "r": 1.0 }, "pins": [0, 1] }] });
        let rec = |err: f64, max: f64, limit: Option<f64>, family: &str| {
            let mut v = json!({ "equiv": units.clone(), "err": err, "max": max, "how": "x", "family": family });
            if let Some(l) = limit {
                v["limit"] = json!(l);
            }
            v
        };
        let ids = ["sup", "sup_over", "net", "net_over"];
        let dir = plant(
            &ids.map(|i| entry(i, i, false, &["1", "2", "3"])),
            &[],
            &[],
            &[
                ("sup", rec(0.6, 0.6, Some(1.0), "datasheet-supervisor")),
                ("sup_over", rec(1.2, 0.01, Some(1.0), "datasheet-supervisor")),
                ("net", rec(0.005, 0.01, None, "network")),
                ("net_over", rec(0.005, 0.03, None, "network")),
            ],
        );
        let cov = cover(&open(&dir), &["other".to_string()]).expect("cover");
        assert_eq!(ids.map(|i| find(&cov, i).over_limit), [false, true, false, true]);
    }

    /// The auto_equiv column: a mapped model with no stored fit or equivalent is caught at run time; a stored fit
    /// or N-port record overrides it (and is counted as overridden, not caught).
    #[test]
    fn auto_equiv_column_counts_maps_and_overrides() {
        let dir = plant(
            &[
                // SCR from pin names: no record -> auto_equiv is the live model
                entry("scr", "2N5060", false, &["A", "K", "G"]),
                // INA180A1 pins: auto_equiv knows it, but the stored N-port record is attached to the part -> overridden
                entry("ina", "INA180A1", false, &["INP", "INN", "VCC", "GND", "OUT"]),
                // AMS1117-3.3: auto_equiv knows the fixed regulator, but an approx fit takes precedence -> overridden
                entry("ams", "AMS1117-3.3", false, &["IN", "OUT", "GND"]),
                // encrypted fixed regulator: no record -> auto_equiv catches it at run time
                entry("enc", "LM7805", true, &["IN", "OUT", "GND"]),
                // encrypted with a stored fit: the fit is placed instead -> overridden
                entry("encfit", "LM7806", true, &["IN", "OUT", "GND"]),
                // a plain 2-pin part: not an auto_equiv family
                entry("cap", "C1", false, &["1", "2"]),
            ],
            &[],
            &[
                ("ams", json!({ "class": "approx", "type": "reg", "params": {}, "fit_err": { "vout": 0.01 }, "note": "fit" })),
                ("encfit", json!({ "class": "approx", "type": "reg", "params": {}, "fit_err": { "vout": 0.01 }, "note": "fit" })),
            ],
            &[
                ("ina", json!({ "equiv": { "type": "nport", "p": { "g0_n": 1e-9 } }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model" })),
            ],
        );
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");

        let m = |id: &str| find(&cov, id);
        assert!(m("scr").auto_equiv && m("scr").auto_equiv_caught);
        assert!(m("ina").auto_equiv && !m("ina").auto_equiv_caught, "nport record overrides auto_equiv: {:?}", m("ina"));
        assert!(m("ams").auto_equiv && !m("ams").auto_equiv_caught, "approx fit overrides auto_equiv: {:?}", m("ams"));
        assert!(m("enc").auto_equiv && m("enc").auto_equiv_caught, "encrypted regulator without a fit is caught: {:?}", m("enc"));
        assert!(m("encfit").auto_equiv && !m("encfit").auto_equiv_caught, "encrypted with a fit is placed as the fit: {:?}", m("encfit"));
        assert!(!m("cap").auto_equiv);
        assert_eq!((cov.auto.mapped, cov.auto.caught, cov.auto.overridden), (5, 2, 3));
        assert_eq!(cov.auto.caught_by_class[LiveClass::None.index()], 1);
        assert_eq!(cov.auto.caught_by_class[LiveClass::Encrypted.index()], 1);
        assert_eq!(cov.auto.overridden_by_class[LiveClass::Placeholder.index()], 1);
        assert_eq!(cov.auto.overridden_by_class[LiveClass::Approx.index()], 2, "the AMS1117 fit and the encrypted regulator's fit");
        assert_eq!(cov.auto.overridden_by_class[LiveClass::Encrypted.index()], 0);
        // the class of the overridden models is the stored-record class, not changed by auto_equiv; an encrypted
        // entry with a fit is classified by its stand-in and counted encrypted live
        assert_eq!(m("ina").class, LiveClass::Placeholder);
        assert_eq!(m("ams").class, LiveClass::Approx);
        assert_eq!(m("enc").class, LiveClass::Encrypted);
        assert!(!m("enc").encrypted_live);
        assert_eq!(m("encfit").class, LiveClass::Approx);
        assert!(m("encfit").encrypted_live);
        assert_eq!(cov.encrypted_live, 1);
        let k = &cov.kinds[0];
        assert_eq!((k.auto_equiv_mapped, k.auto_equiv_caught), (5, 2));
        let v = cov.to_json();
        assert_eq!(v["auto_equiv"]["mapped"], 5);
        assert_eq!(v["auto_equiv"]["caught_at_run_time"], 2);
        assert_eq!(v["auto_equiv"]["overridden"], 3);
        assert_eq!(v["kinds"]["other"]["auto_equiv"]["caught_at_run_time"], 2);
    }

    /// A model-equiv record filed under the kind an entry had before a rekind is still found by catalog id (the
    /// catalog's model-equiv shards are matched by id, unlike model-status / model-params); stale ids are counted.
    #[test]
    fn model_equiv_is_matched_by_id_across_kinds_and_stale_ids_are_counted() {
        let dir = tempdir().unwrap();
        for d in ["model-status", "model-params", "model-equiv"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("categories.json"), json!({ "sources": {}, "files": { "other": ["models-other.json"], "opamp": ["models-opamp.json"] } }).to_string()).unwrap();
        let mut op = entry("e2", "OP1", false, &["IN+", "IN-", "OUT", "V+", "V-"]);
        op["kind"] = json!("opamp");
        std::fs::write(dir.path().join("models-other.json"), Value::Array(vec![entry("e1", "M1", false, &["A", "K"])]).to_string()).unwrap();
        std::fs::write(dir.path().join("models-opamp.json"), Value::Array(vec![op]).to_string()).unwrap();
        // e1 is filed as kind `other` now, but its record sits in the old `opamp` shard; `gone` is not in the catalog
        std::fs::write(
            dir.path().join("model-equiv").join("opamp.json"),
            json!({ "kind": "opamp", "models": {
                "e1": { "equiv": { "type": "cap", "p": {} }, "err": 0.05, "max": 0.1, "band": [0.0, 0.0], "how": "capacitor" },
                "gone": { "equiv": { "type": "nport", "p": {} }, "err": 0.0, "max": 0.0, "band": [0.0, 0.0], "how": "generic loading model" }
            } }).to_string(),
        )
        .unwrap();
        std::fs::write(dir.path().join("model-equiv").join("other.json"), json!({ "kind": "other", "models": {} }).to_string()).unwrap();
        let cat = open(&dir);
        let cov = cover(&cat, &["other".to_string()]).expect("cover");
        assert_eq!(cov.total, 1, "only the covered kind is counted");
        let m = find(&cov, "e1");
        assert_eq!(m.class, LiveClass::Equivalent, "the record filed under another kind is found by id");
        assert_eq!((m.error, m.limit, m.over_limit), (Some(0.05), Some(0.30), false));
        assert_eq!((cov.records.equiv_records, cov.records.equiv_matched, cov.records.equiv_stale), (2, 1, 1));
        assert_eq!((cov.records.equiv_cross_kind, cov.records.equiv_cross_used), (1, 1));
        let v = cov.to_json();
        assert_eq!(v["records"]["model_equiv"]["cross_kind"], 1);
        assert_eq!(v["records"]["model_equiv"]["cross_kind_used"], 1);
        assert_eq!(v["records"]["model_equiv"]["stale"], 1);
    }
}
