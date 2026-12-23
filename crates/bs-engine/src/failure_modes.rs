//! Failure modes and fault transforms (E2 stage 1).
//!
//! The mode table is `data/failure-modes.json`, embedded with `include_str!` and parsed once by
//! [`Table::builtin`]. It gives, per part kind, a list of failure modes with a share (the shares of one list sum to 1)
//! and a source for every row. The values are generic starting points. Three lists quote a published source: the film
//! resistor list (the DSIAC inquiry's Table 1, quoting MIL-HDBK-338B) and the ceramic and tantalum chip capacitor lists
//! (the same page, Table 6, quoting NAVSEA NSWC-Crane Capacitors (2004)). Every other row is our own estimate: it says
//! "Own estimate", names no handbook, and carries the note "published distribution not yet checked". Never a paid
//! failure-mode database.
//!
//! Resolution order for one part: its own top-level `fm` list, then its `family` note looked up in the table's
//! `families`, then its kind (with a `variant` list winning over the kind's default list), then nothing ("no failure
//! data"). A `family` entry that only names `from` (a kind whose list it borrows) is used for kinds the table does not
//! list; a part whose own kind has a list keeps it, because that list's pins and parameters fit the part. A part with an
//! unusable `fm` list is reported with no failure data and a note; it is never silently given the kind defaults.
//!
//! A [`Fault`] is a pure description of one injected failure and [`apply`] turns it into a new [`Circuit`] built from a
//! copy of the document: the caller's circuit is never changed. The transforms are:
//!
//! | mode | netlist change |
//! |---|---|
//! | `open` | the part's own `"bypass": "open"`: the part leaves the netlist (any pin count) |
//! | `short` | `"bypass": "short"`: a wire across a two-pin part |
//! | `pin_open` | the pin moves to a fresh point and a 100 MOhm resistor joins it to its old net |
//! | `pin_short` | a 10 mOhm resistor joins two pins of the part |
//! | `drift` | the parameter (`r`, `c`, `l`, `bf`, `vto`, `vos`, ...) is multiplied by a factor |
//! | `stuck_hi` / `stuck_lo` | the output pin moves away and its net is held to the part's rail (else a 5 V source) or to ground through 10 Ohm |
//! | `leak` | a resistor across a two-pin part (or from one pin to ground on a larger part) |
//! | `esr_up` | a capacitor's `esr` is multiplied by a factor |
//!
//! The added elements are `res`/`vdc`/`gnd` parts with ids `F1`, `F2`, ... and a top-level `"fault": true` note; they
//! export as ordinary `R`/`V` cards, so a transformed circuit runs in ngspice through the existing export.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::circuit::{BscFile, Circuit, Part, PartDef};
use crate::diag::{codes, Diag};

/// The embedded table (`crates/bs-engine/data/failure-modes.json`).
pub const FAILURE_MODES: &str = include_str!("../data/failure-modes.json");

/// The transforms this module implements, in table order.
pub const KNOWN_TRANSFORMS: &[&str] = &["open", "short", "pin_open", "pin_short", "drift", "stuck_hi", "stuck_lo", "leak", "esr_up"];

/// How far the shares of one list may be from 1 (rounding in the JSON).
pub const SHARE_TOL: f64 = 1e-9;

/// Multi-pin `pin_open`: resistance from the broken pin to its net.
pub const PIN_OPEN_OHM: f64 = 100e6;
/// `pin_short`: resistance between the two pins.
pub const PIN_SHORT_OHM: f64 = 1e-2;
/// `stuck_hi` / `stuck_lo`: the resistor the rail or ground sits behind.
pub const STUCK_OHM: f64 = 10.0;
/// `stuck_hi` on a part with no supply pin: the voltage of the added source.
pub const STUCK_HI_V: f64 = 5.0;
/// `leak` when a row gives no `ohm`.
pub const LEAK_OHM: f64 = 10e3;

// ------------------------------------------------------------------------------------------------ the table

/// One failure mode of a part kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModeRow {
    /// One of [`KNOWN_TRANSFORMS`].
    pub mode: String,
    /// Share of the kind's failures; the shares of one mode list sum to 1.
    #[serde(default)]
    pub share: f64,
    /// Where the figure comes from: one of the two published citations for the three quoted lists, or "Own estimate"
    /// with the note that no published distribution has been checked. Never a paid failure-mode database.
    #[serde(default)]
    pub source: String,
    /// `drift`: the parameter to change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// `drift` / `esr_up`: the multiplier (1.5 = 50 % high).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    /// `stuck_hi` / `stuck_lo` / `leak`: the pin the mode acts on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// `pin_open` (one run per pin) / `pin_short` (exactly two pins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<String>>,
    /// `leak`: the resistor in ohms (default [`LEAK_OHM`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ohm: Option<f64>,
    /// `pin_open`: `even` splits the row's share across the listed pins (the runner's job). It is the only accepted
    /// value, and only `pin_open` may carry it; anything else is refused by [`validate_table`], so a typo cannot be
    /// silently inert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<String>,
}

/// The mode list of one variant of a kind (winning over the kind's default list).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VariantModes {
    /// Generic rate in FIT at 40 C (ordering only), unless the kind's rate applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<f64>,
    #[serde(default)]
    pub modes: Vec<ModeRow>,
}

/// One part kind's modes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KindModes {
    /// The family this kind belongs to, for the report (not used for resolution: a part's own `family` note is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Generic rate in FIT (1e-9/h) at 40 C, for ordering only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<f64>,
    #[serde(default)]
    pub modes: Vec<ModeRow>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, VariantModes>,
}

/// One catalog family: either its own rows or `from` (the kind whose list it uses).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FamilyModes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<ModeRow>,
}

/// The transforms an overstress entry may name: what a destroyed part becomes when the rating the run went over is
/// exceeded (E3 stage 2, BRIEF-E3 section 3). A whole-part `short` is refused for a part with more than two pins, so a
/// transistor always takes `pin_short`.
pub const OVERSTRESS_MODES: &[&str] = &["open", "short", "pin_short"];

/// The rating keys an overstress entry may name: exactly the keys `stress::derate` can report a `SMOKE` on (the keys
/// `stress::limits` reads per kind), plus the polarised capacitor's derived `vreverse` margin.
pub const OVERSTRESS_KEYS: &[&str] = &["prated", "vwork", "iwork", "ifmax", "vrmax", "vmax", "imax", "pmax", "vreverse", "tjmax"];

/// One overstress entry: the transform a part takes when a rating the derating report finds it over is exceeded
/// (E3 stage 2). The table's entries name one of [`OVERSTRESS_MODES`] and carry a source; a part's own
/// `"overstress"` note uses the same shape and overrides the table for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverstressRow {
    /// One of [`OVERSTRESS_MODES`].
    pub mode: String,
    /// `pin_short`: the two pin names to join ("c", "e" / "d", "s").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<String>>,
    /// Where the behaviour comes from, under the table's own-estimate rule. A part's own note needs none.
    #[serde(default)]
    pub source: String,
}

impl OverstressRow {
    /// The failure-mode table row [`faults_for_row`] builds the fault from (the share is not used by a fault).
    fn as_mode_row(&self) -> ModeRow {
        ModeRow { mode: self.mode.clone(), share: 1.0, source: self.source.clone(), pins: self.pins.clone(), ..ModeRow::default() }
    }
}

/// The Arrhenius data of the table (failure analysis stage 3, E4b): the temperature the rates are given at and the
/// activation energy per kind (or `kind:variant`), each with the source of the value. Every entry is an own estimate:
/// the values are the plan's class defaults, no published activation energy has been read.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Arrhenius {
    /// The temperature the table's FIT values are given at, degC (40 for the built-in table).
    pub reference_c: f64,
    /// Activation energy in eV per kind or `kind:variant`; `0` is a temperature-independent kind.
    #[serde(default)]
    pub ea: BTreeMap<String, f64>,
    /// Where each activation energy comes from, per key of `ea`.
    #[serde(default)]
    pub source: BTreeMap<String, String>,
}

/// The highest activation energy the table may carry (eV).
pub const MAX_EA_EV: f64 = 2.0;

/// The whole failure-mode table.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Table {
    pub version: u32,
    #[serde(default)]
    pub about: String,
    /// The transforms the rows may name, exactly [`KNOWN_TRANSFORMS`].
    #[serde(default)]
    pub transforms: Vec<String>,
    #[serde(default)]
    pub kinds: BTreeMap<String, KindModes>,
    #[serde(default)]
    pub families: BTreeMap<String, FamilyModes>,
    /// E3 stage 2: the transform a destroyed part takes per kind (or `kind:variant`, which wins over the kind) and
    /// rating key. A kind that `stress::derate` cannot report a `SMOKE` for has no entry.
    #[serde(default)]
    pub overstress: BTreeMap<String, BTreeMap<String, OverstressRow>>,
    /// E4b: the fit reference temperature and the activation energy per kind, with a source each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrhenius: Option<Arrhenius>,
}

impl Table {
    /// The embedded table, parsed and validated once.
    pub fn builtin() -> &'static Table {
        static T: OnceLock<Table> = OnceLock::new();
        T.get_or_init(|| parse_table(FAILURE_MODES).unwrap_or_else(|e| panic!("failure-modes.json: {e}")))
    }

    /// The rows a part of this kind and variant resolves to (the variant list wins over the default list), and the
    /// rate those rows carry.
    pub fn rows_for(&self, kind: &str, variant: Option<&str>) -> Option<(&[ModeRow], Option<f64>)> {
        let km = self.kinds.get(kind)?;
        if let Some(v) = variant {
            if let Some(vm) = km.variants.get(v) {
                return Some((&vm.modes, vm.fit.or(km.fit)));
            }
        }
        Some((&km.modes, km.fit))
    }

    /// The overstress entry for a part of this kind and variant over this rating key: a `kind:variant` entry wins over
    /// the kind's, and `None` means the table does not expect that kind to smoke over that key.
    pub fn overstress(&self, kind: &str, variant: Option<&str>, key: &str) -> Option<&OverstressRow> {
        if let Some(v) = variant {
            if let Some(row) = self.overstress.get(&format!("{kind}:{v}")).and_then(|rows| rows.get(key)) {
                return Some(row);
            }
        }
        self.overstress.get(kind).and_then(|rows| rows.get(key))
    }

    /// The activation energy of a part kind (eV): a `kind:variant` entry wins over the kind's. `None` when the table has
    /// no value for the kind, so the probability model uses no acceleration for it.
    pub fn ea_for(&self, kind: &str, variant: Option<&str>) -> Option<f64> {
        let a = self.arrhenius.as_ref()?;
        if let Some(v) = variant {
            if let Some(ea) = a.ea.get(&format!("{kind}:{v}")) {
                return Some(*ea);
            }
        }
        a.ea.get(kind).copied()
    }

    /// The temperature the table's FIT values are given at (degC); 40 for a table without the block, so an older
    /// hand-written table keeps E4's numbers and no acceleration.
    pub fn reference_c(&self) -> f64 {
        self.arrhenius.as_ref().map_or(40.0, |a| a.reference_c)
    }
}

/// Why a failure-mode table was refused (kept short and textual: the validator test and a hand-edited file both read it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableError(String);

impl TableError {
    fn new(message: impl Into<String>) -> TableError {
        TableError(message.into())
    }
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TableError {}

/// `Err(TableError::new(message))` with the return type inferred (keeps the validator readable).
fn err<T>(message: impl Into<String>) -> Result<T, TableError> {
    Err(TableError::new(message))
}

/// Parse and validate a table (the embedded one, or a hand-written copy in a test).
pub fn parse_table(text: &str) -> Result<Table, TableError> {
    let t: Table = serde_json::from_str(text).map_err(|e| TableError::new(format!("not valid failure-mode JSON: {e}")))?;
    validate_table(&t)?;
    Ok(t)
}

fn pins_of_kind(kind: &str, variant: Option<&str>) -> Result<&'static [&'static str], TableError> {
    match crate::params::pin_names(kind, variant) {
        Some(p) if !p.is_empty() => Ok(p),
        Some(_) => Err(TableError::new(format!("{kind} has no pins, so it cannot carry a pin-level failure mode"))),
        None => Err(TableError::new(format!("{kind} is not a part type"))),
    }
}

fn positive(what: &str, value: f64) -> Result<(), TableError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(TableError::new(format!("{what} is {value}; it must be a positive number")))
    }
}

fn pin_listed(pins: &[&str], name: &str) -> bool {
    pins.iter().any(|p| p.eq_ignore_ascii_case(name.trim()))
}

/// The pins of an overstress table key: `"res"`, or `"diode:zener"` for a variant entry.
fn overstress_kind_pins<'a>(kind_key: &'a str) -> Result<(&'a str, Option<&'a str>, &'static [&'static str]), TableError> {
    let (kind, variant) = match kind_key.split_once(':') {
        Some((kind, variant)) => (kind.trim(), Some(variant.trim())),
        None => (kind_key.trim(), None),
    };
    if kind.is_empty() {
        return err(format!("overstress: {kind_key:?} names no part kind"));
    }
    let pins = crate::params::pin_names(kind, variant).ok_or_else(|| TableError::new(format!("overstress: {kind_key} is not a part type")))?;
    Ok((kind, variant, pins))
}

/// The source rule for an overstress entry, the same own-estimate policy as the mode table: a published citation only
/// when a worker has read the page (none has yet), else "Own estimate" with the not-yet-checked note.
fn check_overstress_source(what: &str, source: &str) -> Result<(), TableError> {
    let low = source.trim().to_ascii_lowercase();
    if low.is_empty() {
        return err(format!("{what}: it has no source"));
    }
    if !low.contains("own estimate") {
        return err(format!("{what}: the source {source:?} is not a published citation, so it must say \"Own estimate\""));
    }
    if !low.contains("published distribution not yet checked") {
        return err(format!("{what}: an own estimate must say \"published distribution not yet checked\""));
    }
    for handbook in ["mil-", "dsiac", "nswc", "navsea", "crane", "handbook", "quoting"] {
        if low.contains(handbook) {
            return err(format!("{what}: an own estimate must not name {handbook:?}"));
        }
    }
    Ok(())
}

/// One overstress entry: a known transform, the pins it needs, and (in the table) a source.
fn check_overstress_row(what: &str, row: &OverstressRow, pins: &[&str], require_source: bool) -> Result<(), TableError> {
    if !OVERSTRESS_MODES.contains(&row.mode.as_str()) {
        return err(format!("{what}: \"{}\" is not an overstress transform. Use open, short or pin_short", row.mode));
    }
    if require_source {
        check_overstress_source(what, &row.source)?;
    }
    let named = row.pins.as_deref().filter(|p| !p.is_empty());
    match row.mode.as_str() {
        "open" => {
            if named.is_some() {
                return err(format!("{what}: \"open\" takes no pins"));
            }
        }
        "short" => {
            if named.is_some() {
                return err(format!("{what}: \"short\" takes no pins"));
            }
            if pins.len() != 2 {
                return err(format!("{what}: \"short\" needs a two-pin part, but this kind has {} pins. Use pin_short", pins.len()));
            }
        }
        _ => {
            let named = row.pins.as_deref().filter(|p| p.len() == 2).ok_or_else(|| TableError::new(format!("{what}: \"pin_short\" needs exactly two pins")))?;
            for name in named {
                if !pin_listed(pins, name) {
                    return err(format!("{what}: \"pin_short\" names pin {name}, which this kind has no pin for"));
                }
            }
        }
    }
    Ok(())
}

/// Every overstress entry a hand-edited table gives. The built-in table's coverage of exactly the kinds and rating keys
/// `stress::derate` can smoke is pinned by `the_overstress_table_covers_every_smokeable_rating`.
fn validate_overstress(t: &Table) -> Result<(), TableError> {
    for (kind_key, rows) in &t.overstress {
        let (_kind, _variant, pins) = overstress_kind_pins(kind_key)?;
        if rows.is_empty() {
            return err(format!("overstress: {kind_key} has no entries"));
        }
        for (key, row) in rows {
            if !OVERSTRESS_KEYS.contains(&key.as_str()) {
                return err(format!("overstress: {kind_key} names rating {key:?}, which no derating report produces"));
            }
            check_overstress_row(&format!("overstress {kind_key} {key}"), row, pins, true)?;
        }
    }
    Ok(())
}

/// One mode list: shares sum to 1, known modes, a source (table rows) and the fields each transform needs, with pin
/// names that exist on the kind.
fn check_modes(what: &str, rows: &[ModeRow], transforms: &[String], pins: Option<&[&str]>, require_source: bool) -> Result<(), TableError> {
    if rows.is_empty() {
        return err(format!("{what} has no modes"));
    }
    let sum: f64 = rows.iter().map(|r| r.share).sum();
    if (sum - 1.0).abs() > SHARE_TOL {
        return err(format!("{what}: the shares sum to {sum}, not 1"));
    }
    let mut seen: Vec<&str> = Vec::new();
    for r in rows {
        if !KNOWN_TRANSFORMS.contains(&r.mode.as_str()) {
            return err(format!("{what}: \"{}\" is not a known transform", r.mode));
        }
        if !transforms.iter().any(|m| m == &r.mode) {
            return err(format!("{what}: \"{}\" is not in the transforms list", r.mode));
        }
        if seen.contains(&r.mode.as_str()) {
            return err(format!("{what}: \"{}\" appears twice", r.mode));
        }
        seen.push(&r.mode);
        if !(r.share.is_finite() && r.share > 0.0) {
            return err(format!("{what}: the share of \"{}\" is {}; it must be above 0", r.mode, r.share));
        }
        if require_source && r.source.trim().is_empty() {
            return err(format!("{what}: \"{}\" has no source", r.mode));
        }
        if let Some(f) = r.factor {
            positive(&format!("{what}: the factor of \"{}\"", r.mode), f)?;
        }
        if let Some(o) = r.ohm {
            positive(&format!("{what}: the ohm of \"{}\"", r.mode), o)?;
        }
        match r.mode.as_str() {
            "pin_open" => {
                if r.pins.as_ref().is_none_or(Vec::is_empty) {
                    return err(format!("{what}: \"pin_open\" names no pins"));
                }
            }
            "pin_short" => {
                if r.pins.as_ref().is_none_or(|p| p.len() != 2) {
                    return err(format!("{what}: \"pin_short\" needs exactly two pins"));
                }
            }
            "drift" => {
                if r.param.as_deref().is_none_or(|p| p.trim().is_empty()) {
                    return err(format!("{what}: \"drift\" names no parameter"));
                }
                if r.factor.is_none() {
                    return err(format!("{what}: \"drift\" has no factor"));
                }
            }
            "esr_up" => {
                if r.factor.is_none() {
                    return err(format!("{what}: \"esr_up\" has no factor"));
                }
            }
            "stuck_hi" | "stuck_lo" => {
                if r.pin.as_deref().is_none_or(|p| p.trim().is_empty()) {
                    return err(format!("{what}: \"{}\" names no output pin", r.mode));
                }
            }
            _ => {}
        }
        // `split` is only the pin_open share split, and only "even" exists (the runner always splits evenly), so a
        // typo or a split on another mode must be refused here rather than read as if it did something.
        if let Some(split) = &r.split {
            if r.mode != "pin_open" {
                return err(format!("{what}: \"{}\" has a split, but only \"pin_open\" splits a share", r.mode));
            }
            if split.trim() != "even" {
                return err(format!("{what}: \"{}\" has split \"{split}\"; only \"even\" is supported", r.mode));
            }
        }
        if let Some(names) = pins {
            if let Some(pin) = &r.pin {
                if !pin_listed(names, pin) {
                    return err(format!("{what}: \"{}\" names pin {pin}, which this kind has no pin for", r.mode));
                }
            }
            for pin in r.pins.iter().flatten() {
                if !pin_listed(names, pin) {
                    return err(format!("{what}: \"{}\" names pin {pin}, which this kind has no pin for", r.mode));
                }
            }
        }
    }
    Ok(())
}

/// The Arrhenius block's rules: a finite reference in the engine's temperature range, an activation energy from 0 to
/// [`MAX_EA_EV`] for every key that is a kind or a `kind:variant` the table has, a source per key under the table's
/// own-estimate policy, and a value for every kind that carries a `fit` (so a new kind cannot silently skip
/// temperature).
fn validate_arrhenius(t: &Table) -> Result<(), TableError> {
    let Some(a) = &t.arrhenius else {
        // a table without the block is an older table: no acceleration, E4's numbers
        return Ok(());
    };
    if !(a.reference_c.is_finite() && a.reference_c >= crate::temperature::RANGE.0 && a.reference_c <= crate::temperature::RANGE.1) {
        return err(format!("arrhenius.referenceC is {}; it must be a temperature from {} to {} degC", a.reference_c, crate::temperature::RANGE.0, crate::temperature::RANGE.1));
    }
    for (key, ea) in &a.ea {
        let known = if let Some((kind, variant)) = key.split_once(':') {
            t.kinds.get(kind).is_some_and(|km| km.variants.contains_key(variant))
        } else {
            t.kinds.contains_key(key)
        };
        if !known {
            return err(format!("arrhenius.ea names {key}, which is not a kind (or kind:variant) of the table"));
        }
        if !(ea.is_finite() && (0.0..=MAX_EA_EV).contains(ea)) {
            return err(format!("arrhenius.ea {key} is {ea}; it must be an activation energy from 0 to {MAX_EA_EV} eV"));
        }
        match a.source.get(key).map(String::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => {
                let lower = s.to_ascii_lowercase();
                if !lower.contains("own estimate") {
                    return err(format!("arrhenius.source {key} must say \"Own estimate\" (no published value has been read)"));
                }
                if !lower.contains("published activation energy not yet checked") {
                    return err(format!("arrhenius.source {key} must say \"published activation energy not yet checked\""));
                }
            }
            _ => return err(format!("arrhenius.source has no entry for {key}")),
        }
    }
    for (kind, km) in &t.kinds {
        if km.fit.is_some() && !a.ea.contains_key(kind) {
            return err(format!("kind {kind} has a fit but no arrhenius.ea entry, so its temperature factor is not defined"));
        }
        for variant in km.variants.keys() {
            if t.ea_for(kind, Some(variant)).is_none() {
                return err(format!("kind {kind} variant {variant} has no arrhenius.ea entry"));
            }
        }
    }
    Ok(())
}

/// Every rule a hand-edited table must satisfy before the engine uses it.
pub fn validate_table(t: &Table) -> Result<(), TableError> {
    if t.version != 1 {
        return err(format!("version {} is not 1", t.version));
    }
    if t.about.trim().is_empty() {
        return err("about is empty");
    }
    if t.transforms.len() != KNOWN_TRANSFORMS.len() || !KNOWN_TRANSFORMS.iter().all(|m| t.transforms.iter().any(|x| x == m)) {
        return err(format!("transforms must be exactly {KNOWN_TRANSFORMS:?}"));
    }
    if t.kinds.is_empty() {
        return err("no kinds");
    }
    for (kind, km) in &t.kinds {
        if kind == "gnd" {
            return err("gnd cannot fail");
        }
        let names = pins_of_kind(kind, None)?;
        check_modes(&format!("kind {kind}"), &km.modes, &t.transforms, Some(names), true)?;
        if let Some(f) = km.fit {
            positive(&format!("kind {kind}: fit"), f)?;
        }
        if let Some(fam) = &km.family {
            if !t.families.contains_key(fam) {
                return err(format!("kind {kind}: family {fam} is not in families"));
            }
        }
        for (variant, vm) in &km.variants {
            let names = pins_of_kind(kind, Some(variant))?;
            check_modes(&format!("kind {kind} variant {variant}"), &vm.modes, &t.transforms, Some(names), true)?;
            if let Some(f) = vm.fit {
                positive(&format!("kind {kind} variant {variant}: fit"), f)?;
            }
        }
    }
    for (family, fm) in &t.families {
        match (&fm.from, fm.modes.is_empty()) {
            (Some(k), true) => {
                if !t.kinds.contains_key(k) {
                    return err(format!("family {family}: from {k} is not a kind"));
                }
            }
            (Some(_), false) => return err(format!("family {family}: give either from or modes, not both")),
            (None, false) => check_modes(&format!("family {family}"), &fm.modes, &t.transforms, None, true)?,
            (None, true) => return err(format!("family {family}: give from or modes")),
        }
        if let Some(f) = fm.fit {
            positive(&format!("family {family}: fit"), f)?;
        }
    }
    validate_overstress(t)?;
    validate_arrhenius(t)?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------ resolution

/// Where a part's modes came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModeSource {
    /// The part's own top-level `fm` list.
    Part,
    /// Its `family` note, looked up in the table's `families`.
    Family,
    /// Its kind (maybe its `variant` list).
    Kind,
    /// No failure data.
    None,
}

impl ModeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ModeSource::Part => "part",
            ModeSource::Family => "family",
            ModeSource::Kind => "kind",
            ModeSource::None => "none",
        }
    }
}

/// The modes of one part of a circuit, with where they came from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartModes {
    pub part: String,
    pub kind: String,
    /// The part's `family` note, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    pub source: ModeSource,
    /// Generic rate in FIT (the part's `fit` note, else the family's or kind's table rate). The mission-time probability's
    /// rate; a part's own `fit: 0` is kept and means "declared not to fail".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<f64>,
    pub modes: Vec<ModeRow>,
    /// Why a part has no failure data (a broken `fm` list), for the report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// E4b: the activation energy of the part's kind (or `kind:variant`), eV; `None` when the table has no value for it
    /// (the probability model then uses no acceleration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ea: Option<f64>,
    /// E4b: the temperature the part's rate is estimated at, degC: its own model temperature (`temp` / `t_amb`) when it
    /// has a usable one, else the circuit temperature (`sim.temp`), else `None` (the table's reference). The block's
    /// explicit `temperature` wins over this when `fmea::run` builds the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
}

/// Drawing aids that are not BOM parts and never fail.
pub fn is_drawing_part(kind: &str) -> bool {
    matches!(kind, "gnd" | "probe" | "label" | "net_tie")
}

/// Resolve every part of a circuit to its failure modes, in part order, skipping ground symbols and drawing aids.
pub fn resolve(c: &Circuit) -> Vec<PartModes> {
    let t = Table::builtin();
    let mut out = Vec::new();
    for (i, p) in c.parts.iter().enumerate() {
        if is_drawing_part(&p.kind) {
            continue;
        }
        out.push(resolve_one(c, i, p, t));
    }
    out
}

fn numeric(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::params::parse_value(s),
        _ => None,
    }
}

fn part_modes(c: &Circuit, p: &Part, t: &Table, family: Option<String>, fit: Option<f64>, source: ModeSource, rate: Option<f64>, modes: Vec<ModeRow>, note: Option<String>) -> PartModes {
    PartModes {
        part: p.id.clone(),
        kind: p.kind.clone(),
        family,
        source,
        fit: fit.or(rate),
        modes,
        note,
        ea: t.ea_for(&p.kind, p.variant.as_deref()),
        temperature: part_temperature(c, p),
    }
}

/// The temperature a part's rate is estimated at before the block's explicit temperature: its own model temperature
/// (`temp`, or `t_amb` for a thermal part) when it has a usable one, else the circuit temperature (`sim.temp`). `None`
/// means the table's reference (40 C), which is also what a plain part of a circuit without `sim.temp` gets.
fn part_temperature(c: &Circuit, p: &Part) -> Option<f64> {
    let own = ["temp", "t_amb"].iter().find_map(|key| match p.p.get(*key) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => crate::params::parse_value(s),
        _ => None,
    });
    own.filter(|t| t.is_finite() && *t >= crate::temperature::RANGE.0 && *t <= crate::temperature::RANGE.1)
        .or_else(|| crate::temperature::circuit_temp(&c.file))
}

fn resolve_one(c: &Circuit, i: usize, p: &Part, t: &Table) -> PartModes {
    let fp = c.file.parts.get(i).filter(|fp| fp.id == p.id);
    let note_of = |key: &str| fp.and_then(|f| f.extra.get(key));
    let family = note_of("family").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    // a part's own rate: 0 is allowed and means "declared not to fail" (E4); a negative or non-finite note falls back
    // to the family's or kind's table rate, the way a missing one does
    let fit = note_of("fit").and_then(numeric).filter(|f| f.is_finite() && *f >= 0.0);
    // 1. the part's own list
    if let Some(v) = note_of("fm") {
        match serde_json::from_value::<Vec<ModeRow>>(v.clone()) {
            Ok(rows) if rows.is_empty() => return part_modes(c, p, t, family, fit, ModeSource::None, None, Vec::new(), Some("Its \"fm\" list is empty.".into())),
            Ok(rows) => {
                let names = crate::params::pin_names_of(p).unwrap_or_default();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                match check_modes("its \"fm\" list", &rows, &t.transforms, Some(refs.as_slice()), false) {
                    Ok(()) => return part_modes(c, p, t, family, fit, ModeSource::Part, None, rows, None),
                    Err(e) => return part_modes(c, p, t, family, None, ModeSource::None, None, Vec::new(), Some(format!("Its \"fm\" list is not used: {e}."))),
                }
            }
            Err(e) => return part_modes(c, p, t, family, None, ModeSource::None, None, Vec::new(), Some(format!("Its \"fm\" list is not usable: {e}."))),
        }
    }
    // 2. the catalog family: its own row list wins; a family that names `from` only fills in for a kind the table does
    // not list (the part's own kind list is more specific than another kind's list borrowed by the family, and its pin
    // names fit the part)
    if let Some(fam) = &family {
        if let Some(fm) = t.families.get(fam) {
            if !fm.modes.is_empty() {
                return part_modes(c, p, t, family, fit.or(fm.fit), ModeSource::Family, None, fm.modes.clone(), None);
            }
            if let Some(from) = &fm.from {
                if !t.kinds.contains_key(p.kind.as_str()) {
                    if let Some((rows, kind_fit)) = t.rows_for(from, p.variant.as_deref()) {
                        return part_modes(c, p, t, family, fit.or(fm.fit), ModeSource::Family, kind_fit, rows.to_vec(), None);
                    }
                }
            }
        }
    }
    // 3. the kind (and its variant)
    if let Some((rows, kind_fit)) = t.rows_for(&p.kind, p.variant.as_deref()) {
        return part_modes(c, p, t, family, fit, ModeSource::Kind, kind_fit, rows.to_vec(), None);
    }
    // 4. nothing
    part_modes(c, p, t, family, fit, ModeSource::None, None, Vec::new(), None)
}

// ------------------------------------------------------------------------------------------------ faults

/// One injected failure, acting on a copy of the circuit ([`apply`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The part leaves the netlist (`"bypass": "open"`): any pin count.
    Open { part: String },
    /// A wire across a two-pin part (`"bypass": "short"`).
    Short { part: String },
    /// One pin is broken: 100 MOhm from it to its old net.
    PinOpen { part: String, pin: usize },
    /// A 10 mOhm resistor between two pins (`a` to `b`).
    PinShort { part: String, a: usize, b: usize },
    /// A parameter multiplied by `factor` (`key` is a device parameter such as `r`, `bf`, `vto`; an empty key uses the
    /// tolerance table's key for the kind).
    Drift { part: String, key: String, factor: f64 },
    /// The output pin is held high: its net joins the part's rail through 10 Ohm (or a 5 V source when the part has no
    /// rail pin).
    StuckHi { part: String, pin: usize },
    /// The output pin is held low: its net joins ground through 10 Ohm.
    StuckLo { part: String, pin: usize },
    /// A resistor of `ohm` across a two-pin part, or from `pin` to ground on a part with more pins.
    Leak { part: String, pin: usize, ohm: f64 },
    /// A capacitor's `esr` multiplied by `factor`.
    EsrUp { part: String, factor: f64 },
}

impl Fault {
    pub fn mode(&self) -> &'static str {
        match self {
            Fault::Open { .. } => "open",
            Fault::Short { .. } => "short",
            Fault::PinOpen { .. } => "pin_open",
            Fault::PinShort { .. } => "pin_short",
            Fault::Drift { .. } => "drift",
            Fault::StuckHi { .. } => "stuck_hi",
            Fault::StuckLo { .. } => "stuck_lo",
            Fault::Leak { .. } => "leak",
            Fault::EsrUp { .. } => "esr_up",
        }
    }

    pub fn part(&self) -> &str {
        match self {
            Fault::Open { part }
            | Fault::Short { part }
            | Fault::PinOpen { part, .. }
            | Fault::PinShort { part, .. }
            | Fault::Drift { part, .. }
            | Fault::StuckHi { part, .. }
            | Fault::StuckLo { part, .. }
            | Fault::Leak { part, .. }
            | Fault::EsrUp { part, .. } => part,
        }
    }

    pub fn open(part: impl Into<String>) -> Fault {
        Fault::Open { part: part.into() }
    }
    pub fn short(part: impl Into<String>) -> Fault {
        Fault::Short { part: part.into() }
    }
    pub fn pin_open(part: impl Into<String>, pin: usize) -> Fault {
        Fault::PinOpen { part: part.into(), pin }
    }
    pub fn pin_short(part: impl Into<String>, a: usize, b: usize) -> Fault {
        Fault::PinShort { part: part.into(), a, b }
    }
    pub fn drift(part: impl Into<String>, key: impl Into<String>, factor: f64) -> Fault {
        Fault::Drift { part: part.into(), key: key.into(), factor }
    }
    pub fn stuck_hi(part: impl Into<String>, pin: usize) -> Fault {
        Fault::StuckHi { part: part.into(), pin }
    }
    pub fn stuck_lo(part: impl Into<String>, pin: usize) -> Fault {
        Fault::StuckLo { part: part.into(), pin }
    }
    pub fn leak(part: impl Into<String>, pin: usize, ohm: f64) -> Fault {
        Fault::Leak { part: part.into(), pin, ohm }
    }
    pub fn esr_up(part: impl Into<String>, factor: f64) -> Fault {
        Fault::EsrUp { part: part.into(), factor }
    }
}

/// A row-specific E_PARAM for one part.
fn row_error(p: &Part, row: &ModeRow, what: &str) -> Diag {
    Diag::error(
        codes::E_PARAM,
        format!("{}: the \"{}\" failure mode {what}.", p.id, row.mode),
        "Use a failure-mode row the part's pins and parameters fit, or give it an \"fm\" list.",
    )
    .with_parts([p.id.clone()])
}

/// The faults a table row means for one part (a `pin_open` row with several pins gives one fault per pin). The caller
/// splits the row's share and runs each fault; an error here means the row does not fit this part.
pub fn faults_for_row(p: &Part, row: &ModeRow) -> Result<Vec<Fault>, Diag> {
    let part = p.id.clone();
    let need_pin = |name: Option<&str>, what: &str| -> Result<usize, Diag> {
        let name = name.filter(|s| !s.trim().is_empty()).ok_or_else(|| row_error(p, row, &format!("{what} names no pin")))?;
        pin_index(p, name).ok_or_else(|| row_error(p, row, &format!("{what} names pin {name}, which {} has no pin for", p.id)))
    };
    Ok(match row.mode.as_str() {
        "open" => vec![Fault::Open { part }],
        "short" => vec![Fault::Short { part }],
        "pin_open" => {
            let pins = row.pins.as_deref().filter(|p| !p.is_empty()).ok_or_else(|| row_error(p, row, "names no pins"))?;
            let mut v = Vec::with_capacity(pins.len());
            for name in pins {
                let pin = pin_index(p, name).ok_or_else(|| row_error(p, row, &format!("names pin {name}, which {} has no pin for", p.id)))?;
                v.push(Fault::PinOpen { part: part.clone(), pin });
            }
            v
        }
        "pin_short" => {
            let pins = row.pins.as_deref().filter(|p| p.len() == 2).ok_or_else(|| row_error(p, row, "needs exactly two pins"))?;
            let a = pin_index(p, &pins[0]).ok_or_else(|| row_error(p, row, &format!("names pin {}, which {} has no pin for", pins[0], p.id)))?;
            let b = pin_index(p, &pins[1]).ok_or_else(|| row_error(p, row, &format!("names pin {}, which {} has no pin for", pins[1], p.id)))?;
            vec![Fault::PinShort { part, a, b }]
        }
        "drift" => {
            let key = row.param.clone().filter(|k| !k.trim().is_empty()).ok_or_else(|| row_error(p, row, "names no parameter"))?;
            let factor = row.factor.ok_or_else(|| row_error(p, row, "has no factor"))?;
            vec![Fault::Drift { part, key, factor }]
        }
        "stuck_hi" => vec![Fault::StuckHi { part, pin: need_pin(row.pin.as_deref(), "stuck_hi")? }],
        "stuck_lo" => vec![Fault::StuckLo { part, pin: need_pin(row.pin.as_deref(), "stuck_lo")? }],
        "leak" => {
            let pin = match row.pin.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(name) => pin_index(p, name).ok_or_else(|| row_error(p, row, &format!("names pin {name}, which {} has no pin for", p.id)))?,
                None => 0,
            };
            vec![Fault::Leak { part, pin, ohm: row.ohm.unwrap_or(LEAK_OHM) }]
        }
        "esr_up" => {
            let factor = row.factor.ok_or_else(|| row_error(p, row, "has no factor"))?;
            vec![Fault::EsrUp { part, factor }]
        }
        _ => return Err(row_error(p, row, "is not a transform this engine has")),
    })
}

/// Pin index of a named pin of a part (case-insensitive), `None` when the part has no such pin.
pub fn pin_index(p: &Part, name: &str) -> Option<usize> {
    crate::params::pin_names_of(p)?.iter().position(|n| n.eq_ignore_ascii_case(name.trim()))
}

// ------------------------------------------------------------------------------------------------ overstress

/// The part's own `"overstress"` note, when it has one (a top-level part field, like `fm`).
fn part_overstress_note<'a>(c: &'a Circuit, p: &Part) -> Option<&'a Value> {
    c.file.parts.iter().find(|fp| fp.id == p.id).and_then(|fp| fp.extra.get("overstress"))
}

/// The overstress entries a part sets itself: `"overstress": {"prated": {"mode": "short"}}`, the way `fm` overrides its
/// mode list. A broken note is a request error, never silently replaced by the table.
pub fn part_overstress(c: &Circuit, p: &Part) -> Result<BTreeMap<String, OverstressRow>, Diag> {
    let Some(value) = part_overstress_note(c, p) else { return Ok(BTreeMap::new()) };
    let rows: BTreeMap<String, OverstressRow> = serde_json::from_value(value.clone()).map_err(|e| {
        Diag::error(codes::E_PARAM, format!("{}: its \"overstress\" note is not usable: {e}.", p.id), "Write it as {\"<rating>\": {\"mode\": \"open\" | \"short\" | \"pin_short\", \"pins\": [\"c\", \"e\"]}}.")
            .with_parts([p.id.clone()])
    })?;
    let names = crate::params::pin_names_of(p).unwrap_or_default();
    let pins: Vec<&str> = names.iter().map(String::as_str).collect();
    for (key, row) in &rows {
        if !OVERSTRESS_KEYS.contains(&key.as_str()) {
            return Err(Diag::error(
                codes::E_PARAM,
                format!("{}: its \"overstress\" names rating {key:?}, which no derating report produces.", p.id),
                format!("Use one of: {}.", OVERSTRESS_KEYS.join(", ")),
            )
            .with_parts([p.id.clone()]));
        }
        if let Err(e) = check_overstress_row(&format!("{} overstress {key}", p.id), row, &pins, false) {
            return Err(Diag::error(codes::E_PARAM, format!("{e}."), format!("Give {} an overstress entry its pins can carry.", p.id)).with_parts([p.id.clone()]));
        }
    }
    Ok(rows)
}

/// Check the `"overstress"` note of every part once per call: a broken note refuses the request with its part named.
pub fn check_overstress_overrides(c: &Circuit) -> Result<(), Vec<Diag>> {
    let mut diags = Vec::new();
    for p in &c.parts {
        if let Err(d) = part_overstress(c, p) {
            diags.push(d);
        }
    }
    if diags.is_empty() {
        Ok(())
    } else {
        Err(diags)
    }
}

/// The transform a destroyed part takes for the rating the run went over: its own `"overstress"` note wins over the
/// table, and a kind/key the table does not cover is an error (never a silent "no damage").
pub fn overstress_fault(c: &Circuit, p: &Part, key: &str) -> Result<Fault, Diag> {
    let own = part_overstress(c, p)?;
    let row = match own.get(key) {
        Some(row) => row.as_mode_row(),
        None => Table::builtin().overstress(&p.kind, p.variant.as_deref(), key).map(OverstressRow::as_mode_row).ok_or_else(|| {
            Diag::error(
                codes::E_PARAM,
                format!("{}: no overstress mode for its \"{key}\" rating. The cascade cannot follow the damage.", p.id),
                "Give the part its own \"overstress\" note for that rating.",
            )
            .with_parts([p.id.clone()])
        })?,
    };
    faults_for_row(p, &row)?.into_iter().next().ok_or_else(|| {
        Diag::error(codes::E_PARAM, format!("{}: the overstress mode for \"{key}\" built no transform.", p.id), "Use open, short or pin_short in the overstress entry.").with_parts([p.id.clone()])
    })
}

// ------------------------------------------------------------------------------------------------ transforms

/// The parameter `drift` changes when the fault gives no key: the tolerance table's key for the kind, else the first
/// key the kind takes from [`crate::tolerance::EXTRA_TOLS`].
pub fn drift_key(kind: &str) -> Option<&'static str> {
    if let Some(k) = crate::tolerance::tol_key(kind) {
        return Some(k);
    }
    crate::tolerance::EXTRA_TOLS.iter().find(|e| e.kinds.contains(&kind)).map(|e| e.key)
}

/// Apply one fault to a copy of `c`. The returned circuit is netlisted, at the circuit temperature, with the pre-solve
/// checks in [`Circuit::diags`] (errors created by the fault itself, such as a floating net, do not stop it: the
/// caller decides what a failed fault run means). The input circuit and its document are not changed.
pub fn apply(c: &Circuit, fault: &Fault) -> Result<Circuit, Diag> {
    let mut file = c.file.clone();
    apply_to_file(c, &mut file, fault)?;
    let mut out = crate::circuit::netlist(file);
    crate::temperature::apply(&mut out);
    let mut d = crate::checks::check(&out);
    if let Some(td) = crate::temperature::check(&out.file) {
        d.push(td);
    }
    out.diags = d;
    Ok(out)
}

fn part_error(part: &str, why: &str, fix: &str) -> Diag {
    Diag::error(codes::E_PARAM, format!("{part}: {why}"), fix).with_parts([part.to_string()])
}

fn find_part(file: &BscFile, id: &str) -> Result<usize, Diag> {
    file.parts.iter().position(|p| p.id == id).ok_or_else(|| {
        part_error(id, "the circuit has no such part to fail (it may be bypassed already)", "Use a part id that is in the circuit and not bypassed.")
    })
}

fn pin_point(file: &BscFile, i: usize, pin: usize) -> Result<[i32; 2], Diag> {
    let p = &file.parts[i];
    p.pins.get(pin).copied().ok_or_else(|| {
        part_error(&p.id, &format!("it has no pin {pin} (it has {} pins)", p.pins.len()), "Use a pin index from 0 to the part's pin count minus one.")
    })
}

/// Grid points far from any part pin, wire end, label or power flag, for injected elements.
fn fresh_points(file: &BscFile, n: usize) -> Vec<[i32; 2]> {
    let mut used: HashSet<[i32; 2]> = HashSet::new();
    for p in &file.parts {
        for q in &p.pins {
            used.insert(*q);
        }
    }
    for w in &file.wires {
        used.insert([w[0], w[1]]);
        used.insert([w[2], w[3]]);
    }
    for l in &file.labels {
        used.insert(l.at);
    }
    for pw in &file.power {
        used.insert(pw.at);
    }
    let mut out = Vec::with_capacity(n);
    let mut k = 0i32;
    while out.len() < n {
        let q = [100_000 + 10 * k, 100_000];
        k += 1;
        if used.insert(q) {
            out.push(q);
        }
    }
    out
}

fn params(pairs: &[(&str, f64)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
}

/// Add one `res`/`vdc`/`gnd` part for a fault with a deterministic free id and a `"fault": true` note.
fn inject(file: &mut BscFile, kind: &str, pins: Vec<[i32; 2]>, p: Map<String, Value>) -> String {
    let mut k = 1u32;
    let id = loop {
        let id = format!("F{k}");
        if !file.parts.iter().any(|x| x.id == id) {
            break id;
        }
        k += 1;
    };
    let mut extra = Map::new();
    extra.insert("fault".into(), Value::Bool(true));
    file.parts.push(PartDef { id: id.clone(), kind: kind.to_string(), variant: None, pins, p, extra });
    id
}

/// Move one pin of a part to a fresh point; returns (the old point, the new point).
fn move_pin(file: &mut BscFile, i: usize, pin: usize) -> Result<([i32; 2], [i32; 2]), Diag> {
    let old = pin_point(file, i, pin)?;
    let newp = fresh_points(file, 1)[0];
    file.parts[i].pins[pin] = newp;
    Ok((old, newp))
}

/// The part's positive supply pin, where its kind has one.
fn rail_pin(def: &PartDef) -> Option<usize> {
    let candidates: &[&str] = match def.kind.as_str() {
        "opamp" | "comparator" => &["v+"],
        "reg" => &["in"],
        "ldo" => &["IN"],
        "timer555" | "timer556" => &["vcc"],
        "gatedrv" | "pwmctl" | "ledctl" | "chgctl" | "supervisor" => &["VDD", "VIN"],
        "hsctl" => &["VIN"],
        "hbridge" => &["VM"],
        _ => &[],
    };
    (0..def.pins.len()).find(|&k| {
        let name = crate::params::pin_name(&def.kind, def.variant.as_deref(), k);
        candidates.iter().any(|c| c.eq_ignore_ascii_case(&name))
    })
}

fn set_bypass(file: &mut BscFile, i: usize, mode: &str) {
    file.parts[i].extra.insert("bypass".into(), Value::String(mode.to_string()));
}

fn apply_to_file(c: &Circuit, file: &mut BscFile, fault: &Fault) -> Result<(), Diag> {
    match fault {
        Fault::Open { part } => {
            let i = find_part(file, part)?;
            if file.parts[i].kind == "gnd" {
                return Err(part_error(part, "a ground symbol cannot fail open", "Give every ground symbol an id that is not failed."));
            }
            set_bypass(file, i, crate::circuit::BYPASS_OPEN);
        }
        Fault::Short { part } => {
            let i = find_part(file, part)?;
            if file.parts[i].kind == "gnd" {
                return Err(part_error(part, "a ground symbol cannot fail short", "Give every ground symbol an id that is not failed."));
            }
            if file.parts[i].pins.len() != 2 {
                return Err(part_error(
                    part,
                    &format!("it has {} pins, so a short across the whole part is not a two-pin bypass", file.parts[i].pins.len()),
                    "Use \"pin_short\" with two pin indices for a multi-pin part.",
                ));
            }
            set_bypass(file, i, crate::circuit::BYPASS_SHORT);
        }
        Fault::PinOpen { part, pin } => {
            let i = find_part(file, part)?;
            let (old, newp) = move_pin(file, i, *pin)?;
            inject(file, "res", vec![newp, old], params(&[("r", PIN_OPEN_OHM)]));
        }
        Fault::PinShort { part, a, b } => {
            let i = find_part(file, part)?;
            if a == b {
                return Err(part_error(part, "the two pins of a pin-to-pin short are the same pin", "Give two different pin indices."));
            }
            let (pa, pb) = (pin_point(file, i, *a)?, pin_point(file, i, *b)?);
            if pa == pb {
                return Err(part_error(part, "the two pins sit on the same point, so they are already one net", "Give two pins that are not wired together."));
            }
            inject(file, "res", vec![pa, pb], params(&[("r", PIN_SHORT_OHM)]));
        }
        Fault::Drift { part, key, factor } => {
            if !(factor.is_finite() && *factor > 0.0) {
                return Err(part_error(part, &format!("the drift factor {factor} is not a positive number"), "Give a factor above 0 (1.5 = 50 % high)."));
            }
            let p = c.part(part).ok_or_else(|| part_error(part, "the circuit has no such part to fail", "Use a part id that is in the circuit."))?;
            let key = if key.trim().is_empty() { drift_key(&p.kind).unwrap_or("").to_string() } else { key.clone() };
            if key.is_empty() {
                return Err(part_error(part, "its kind has no drift key", "Give the parameter key in the fault, or use another mode."));
            }
            let nominal = p.num(&key, f64::NAN);
            if !nominal.is_finite() || nominal == 0.0 {
                return Err(part_error(
                    part,
                    &format!("it has no {key} value to drift (an engine default or 0 is not a value this transform changes)"),
                    &format!("Set {key} on {part}, or use another failure mode for it."),
                ));
            }
            let i = find_part(file, part)?;
            file.parts[i].p.insert(key.clone(), serde_json::json!(nominal * factor));
        }
        Fault::StuckHi { part, pin } => {
            let i = find_part(file, part)?;
            let old = pin_point(file, i, *pin)?;
            match rail_pin(&file.parts[i]).filter(|&r| r != *pin) {
                Some(rail) => {
                    let rail_point = pin_point(file, i, rail)?;
                    let newp = fresh_points(file, 1)[0];
                    file.parts[i].pins[*pin] = newp;
                    inject(file, "res", vec![old, rail_point], params(&[("r", STUCK_OHM)]));
                }
                None => {
                    let pts = fresh_points(file, 3);
                    let (newp, g, m) = (pts[0], pts[1], pts[2]);
                    file.parts[i].pins[*pin] = newp;
                    inject(file, "gnd", vec![g], Map::new());
                    inject(file, "vdc", vec![m, g], params(&[("v", STUCK_HI_V)]));
                    inject(file, "res", vec![old, m], params(&[("r", STUCK_OHM)]));
                }
            }
        }
        Fault::StuckLo { part, pin } => {
            let i = find_part(file, part)?;
            let old = pin_point(file, i, *pin)?;
            let pts = fresh_points(file, 2);
            let (newp, g) = (pts[0], pts[1]);
            file.parts[i].pins[*pin] = newp;
            inject(file, "gnd", vec![g], Map::new());
            inject(file, "res", vec![old, g], params(&[("r", STUCK_OHM)]));
        }
        Fault::Leak { part, pin, ohm } => {
            if !(ohm.is_finite() && *ohm > 0.0) {
                return Err(part_error(part, &format!("the leak resistance {ohm} is not a positive number"), "Give a resistance above 0 ohm."));
            }
            let i = find_part(file, part)?;
            let a = pin_point(file, i, *pin)?;
            if file.parts[i].pins.len() == 2 {
                let other = 1 - (*pin).min(1);
                let b = pin_point(file, i, other)?;
                inject(file, "res", vec![a, b], params(&[("r", *ohm)]));
            } else {
                let g = fresh_points(file, 1)[0];
                inject(file, "gnd", vec![g], Map::new());
                inject(file, "res", vec![a, g], params(&[("r", *ohm)]));
            }
        }
        Fault::EsrUp { part, factor } => {
            if !(factor.is_finite() && *factor > 0.0) {
                return Err(part_error(part, &format!("the ESR factor {factor} is not a positive number"), "Give a factor above 1 (10 = ten times the ESR)."));
            }
            let p = c.part(part).ok_or_else(|| part_error(part, "the circuit has no such part to fail", "Use a part id that is in the circuit."))?;
            let esr = p.num("esr", 0.0);
            if !esr.is_finite() || esr <= 0.0 {
                return Err(part_error(part, "it has no ESR to raise (esr is absent or 0)", "Set esr on the capacitor, or use another failure mode."));
            }
            let i = find_part(file, part)?;
            file.parts[i].p.insert("esr".into(), serde_json::json!(esr * factor));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OpResult;

    const DIVIDER: &str = r#"{"bsc":1,"name":"div","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
        {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
        {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000}},
        {"id":"G","type":"gnd","pins":[[0,10]]}],
      "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;

    /// V1 5 V; RC 1 k from V+ to C; RB 100 k from V+ to B; Q1 npn; E to ground.
    const BJT: &str = r#"{"bsc":1,"name":"bjt-switch","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,20]],"p":{"v":5}},
        {"id":"RC","type":"res","pins":[[0,0],[20,0]],"p":{"r":1000}},
        {"id":"RB","type":"res","pins":[[0,0],[20,10]],"p":{"r":100000}},
        {"id":"Q1","type":"npn","pins":[[20,0],[20,10],[20,20]]},
        {"id":"G","type":"gnd","pins":[[0,20]]}],
      "wires":[[20,20,0,20]],"labels":[{"name":"C","at":[20,0]}],"probes":[]}"#;

    /// A 1 V follower on +-5 V rails.
    const FOLLOWER: &str = r#"{"bsc":1,"name":"follower","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,20]],"p":{"v":1}},
        {"id":"VP","type":"vdc","pins":[[10,0],[10,20]],"p":{"v":5}},
        {"id":"VN","type":"vdc","pins":[[20,0],[20,20]],"p":{"v":-5}},
        {"id":"U1","type":"opamp","pins":[[0,0],[30,0],[30,10],[10,0],[20,0]]},
        {"id":"G","type":"gnd","pins":[[0,20]]}],
      "wires":[[10,20,0,20],[20,20,0,20],[30,10,30,0]],"labels":[{"name":"OUT","at":[30,10]}],"probes":[]}"#;

    fn load(json: &str) -> Circuit {
        crate::load(json).unwrap_or_else(|d| panic!("{d:?}"))
    }

    fn op(c: &Circuit) -> OpResult {
        crate::analysis::op(c).unwrap_or_else(|d| panic!("{d:?}"))
    }

    fn v_at(c: &Circuit, o: &OpResult, at: [i32; 2]) -> f64 {
        let n = c.net_at(at).unwrap_or_else(|| panic!("no connected point {at:?}"));
        o.node_v[n]
    }

    fn faulted(c: &Circuit, f: &Fault) -> (Circuit, OpResult) {
        let fc = apply(c, f).unwrap_or_else(|d| panic!("{d:?}"));
        let o = op(&fc);
        (fc, o)
    }

    /// Evidence for the ngspice round trip (plan 3.6 A): with `BSPICE_FAULT_DUMP_DIR` set, every transformed circuit a
    /// test builds is also written there as a `.bsc`, so `bspice verify <dir> --all` can compare it with ngspice.
    fn dump(name: &str, c: &Circuit) {
        let Ok(dir) = std::env::var("BSPICE_FAULT_DUMP_DIR") else { return };
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("cannot create {dir}: {e}"));
        let path = std::path::Path::new(&dir).join(format!("{name}.bsc"));
        std::fs::write(&path, serde_json::to_string_pretty(&c.file).unwrap()).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
    }

    fn assert_v(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() < 1e-6, "{what}: {got} V, want {want} V");
    }

    #[test]
    fn builtin_table_is_valid_and_complete() {
        let t = Table::builtin();
        assert_eq!(t.version, 1);
        assert!(t.kinds.len() >= 15, "only {} kinds", t.kinds.len());
        for m in KNOWN_TRANSFORMS {
            assert!(t.transforms.iter().any(|x| x == m), "transforms is missing {m}");
        }
        // every kind is a real part type with pins, and every family points at a real kind
        for kind in t.kinds.keys() {
            assert!(crate::params::pin_names(kind, None).is_some_and(|p| !p.is_empty()), "kind {kind} is not a part type");
        }
        for fam in t.families.values() {
            if let Some(from) = &fam.from {
                assert!(t.kinds.contains_key(from), "family from {from} is not a kind");
            }
        }
    }

    const TINY: &str = r#"{"version":1,"about":"tiny","transforms":["open","short","pin_open","pin_short","drift","stuck_hi","stuck_lo","leak","esr_up"],"kinds":{"res":{"modes":[{"mode":"open","share":0.5,"source":"s"},{"mode":"short","share":0.5,"source":"s"}]}},"families":{}}"#;

    /// A one-kind table with a `pin_open` row that uses `split`, for the split validation.
    const TINY_PIN: &str = r#"{"version":1,"about":"tiny","transforms":["open","short","pin_open","pin_short","drift","stuck_hi","stuck_lo","leak","esr_up"],"kinds":{"res":{"modes":[{"mode":"pin_open","share":0.5,"pins":["1"],"split":"even","source":"s"},{"mode":"open","share":0.5,"source":"s"}]}},"families":{}}"#;

    #[test]
    fn broken_tables_are_refused() {
        assert!(parse_table(TINY).is_ok());
        assert!(parse_table(TINY_PIN).is_ok(), "a pin_open row with split \"even\" is valid");
        let cases: [(String, &str); 8] = [
            (TINY.replace("\"share\":0.5,\"source\":\"s\"},{\"mode\":\"short\"", "\"share\":0.4,\"source\":\"s\"},{\"mode\":\"short\""), "sum"),
            (TINY.replace("\"mode\":\"short\"", "\"mode\":\"explode\""), "known transform"),
            (TINY.replace("\"kinds\":{\"res\"", "\"kinds\":{\"nope\""), "not a part type"),
            (TINY.replace("{\"mode\":\"short\",\"share\":0.5,\"source\":\"s\"}", "{\"mode\":\"open\",\"share\":0.5,\"source\":\"s\"}"), "twice"),
            (TINY.replace("\"source\":\"s\"", "\"source\":\"\""), "no source"),
            (TINY.replace("{\"mode\":\"short\",\"share\":0.5,\"source\":\"s\"}", "{\"mode\":\"drift\",\"share\":0.5,\"source\":\"s\",\"param\":\"r\"}"), "no factor"),
            (TINY_PIN.replace("\"split\":\"even\"", "\"split\":\"odd\""), "only \"even\""),
            (TINY_PIN.replace("{\"mode\":\"open\",\"share\":0.5,\"source\":\"s\"}", "{\"mode\":\"open\",\"share\":0.5,\"split\":\"even\",\"source\":\"s\"}"), "only \"pin_open\""),
        ];
        for (bad, want) in cases {
            let e = parse_table(&bad).expect_err("a broken table was accepted").to_string();
            assert!(e.contains(want), "error {e:?} does not mention {want:?}");
        }
    }

    #[test]
    fn resolution_order_part_family_kind_none() {
        let json = r#"{"bsc":1,"name":"order","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"family":"resistor"},
            {"id":"R2","type":"res","pins":[[10,0],[20,0]],"p":{"r":1000},"fit":0,"fm":[{"mode":"open","share":1.0}]},
            {"id":"R3","type":"res","pins":[[20,0],[20,10]],"p":{"r":1000},"fit":0},
            {"id":"P1","type":"pptc","pins":[[10,0],[10,20]],"p":{},"family":"resistor"},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[20,10,0,10],[10,20,0,10]],"probes":[]}"#;
        let c = crate::parse(json).unwrap_or_else(|d| panic!("{d:?}"));
        let all = resolve(&c);
        assert_eq!(all.len(), 5, "ground is not a BOM part");
        let r1 = all.iter().find(|p| p.part == "R1").unwrap();
        assert_eq!((r1.source, r1.modes.len(), r1.fit), (ModeSource::Kind, 3, Some(2.0)), "a kind the table lists keeps its own list");
        let r2 = all.iter().find(|p| p.part == "R2").unwrap();
        assert_eq!(r2.source, ModeSource::Part, "a part's own fm list wins and needs no source");
        assert_eq!(r2.modes.iter().map(|m| m.mode.as_str()).collect::<Vec<_>>(), vec!["open"]);
        assert_eq!(r2.fit, Some(0.0), "a part's own fit: 0 is kept (declared not to fail), not replaced by the kind's rate");
        let r3 = all.iter().find(|p| p.part == "R3").unwrap();
        assert_eq!((r3.source, r3.fit), (ModeSource::Kind, Some(0.0)), "an own fit: 0 wins over the kind's 2.0 FIT");
        let p1 = all.iter().find(|p| p.part == "P1").unwrap();
        assert_eq!((p1.source, p1.modes.len(), p1.fit), (ModeSource::Family, 3, Some(2.0)), "a family fills in for a kind the table does not list");
        let v1 = all.iter().find(|p| p.part == "V1").unwrap();
        assert_eq!((v1.source, v1.modes.len()), (ModeSource::None, 0));
        // a part's own broken list is reported, never replaced by the kind defaults
        let mut bad = crate::parse(json).unwrap_or_else(|d| panic!("{d:?}"));
        bad.file.parts[2].extra.insert("fm".into(), serde_json::json!([{"mode":"open","share":0.5,"source":"broken"}]));
        let all = resolve(&bad);
        let r2 = all.iter().find(|p| p.part == "R2").unwrap();
        assert_eq!((r2.source, r2.modes.len()), (ModeSource::None, 0));
        assert!(r2.note.as_deref().unwrap_or("").contains("sum"), "{:?}", r2.note);
    }

    #[test]
    fn every_table_row_maps_to_a_fault() {
        let t = Table::builtin();
        for (kind, km) in &t.kinds {
            let mk = |variant: Option<&str>, count: usize| Part {
                id: "X1".into(),
                kind: kind.clone(),
                variant: variant.map(str::to_string),
                pins: (0..count as i32).map(|k| [k * 10, 0]).collect(),
                nets: (0..count).collect(),
                p: Map::new(),
            };
            let n = crate::params::pin_names(kind, None).map(|p| p.len()).unwrap_or(0);
            let p = mk(None, n);
            for row in &km.modes {
                let fs = faults_for_row(&p, row).unwrap_or_else(|d| panic!("{kind} {}: {d:?}", row.mode));
                assert!(!fs.is_empty(), "{kind} {} gave no fault", row.mode);
                for f in fs {
                    assert_eq!(f.mode(), row.mode);
                }
            }
            for (variant, vm) in &km.variants {
                let n = crate::params::pin_names(kind, Some(variant)).map(|p| p.len()).unwrap_or(0);
                let p = mk(Some(variant), n);
                for row in &vm.modes {
                    faults_for_row(&p, row).unwrap_or_else(|d| panic!("{kind} variant {variant} {}: {d:?}", row.mode));
                }
            }
        }
    }

    /// E3: every kind and rating key P4's derating report can smoke has an overstress transform, the resistor opens (the
    /// brief's mode), every transistor takes a `pin_short` (a whole-part short is refused above two pins), and every
    /// entry carries a source under the own-estimate rule. A kind that can never smoke has no entry. A regulator smokes
    /// only past its junction temperature.
    #[test]
    fn the_overstress_table_covers_every_smokeable_rating() {
        struct Want(&'static str, Option<&'static str>, &'static [&'static str], &'static str, &'static [&'static str]);
        let wants = [
            Want("res", None, &["prated"], "open", &[]),
            Want("pot", None, &["prated"], "open", &[]),
            Want("ind", None, &["iwork"], "open", &[]),
            Want("cap", None, &["vwork", "vreverse"], "short", &[]),
            Want("diode", None, &["ifmax", "vrmax", "tjmax"], "short", &[]),
            Want("diode", Some("zener"), &["prated", "ifmax"], "short", &[]),
            Want("led", None, &["ifmax"], "open", &[]),
            Want("npn", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["c", "e"]),
            Want("pnp", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["c", "e"]),
            Want("nmos", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["d", "s"]),
            Want("pmos", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["d", "s"]),
            Want("njf", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["d", "s"]),
            Want("pjf", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["d", "s"]),
            Want("igbt", None, &["vmax", "imax", "pmax", "tjmax"], "pin_short", &["c", "e"]),
            Want("reg", None, &["tjmax"], "pin_short", &["in", "out"]),
        ];
        let t = Table::builtin();
        for w in wants {
            for key in w.2 {
                let row = t.overstress(w.0, w.1, key).unwrap_or_else(|| panic!("no overstress entry for {} {:?} {key}", w.0, w.1));
                assert_eq!(row.mode, w.3, "{} {:?} {key}", w.0, w.1);
                let pins = row.pins.clone().unwrap_or_default();
                assert_eq!(pins, w.4.iter().map(|s| s.to_string()).collect::<Vec<_>>(), "{} {:?} {key}: the pins", w.0, w.1);
                check_overstress_source(&format!("{} {:?} {key}", w.0, w.1), &row.source).unwrap_or_else(|e| panic!("{e}"));
            }
        }
        // a polarised capacitor's derived reverse margin falls back to the cap entry
        assert_eq!(t.overstress("cap", Some("polarized"), "vreverse").map(|r| r.mode.as_str()), Some("short"));
        // only the smokeable kinds are listed
        for kind_key in t.overstress.keys() {
            let (kind, _variant, _pins) = overstress_kind_pins(kind_key).unwrap_or_else(|e| panic!("{e}"));
            assert!(
                matches!(kind, "res" | "pot" | "ind" | "cap" | "diode" | "led" | "npn" | "pnp" | "nmos" | "pmos" | "njf" | "pjf" | "igbt" | "reg"),
                "overstress names {kind}, which the derating report cannot smoke"
            );
        }
        for kind in ["fuse", "reg", "ldo", "opamp", "comparator", "conn", "switch", "relay", "opto", "vref"] {
            assert!(t.overstress(kind, None, "prated").is_none(), "{kind} can never smoke, so it must have no overstress entry");
        }
    }

    /// The overstress transform of a destroyed part: the table's entry, a part's own `"overstress"` override (the way
    /// `fm` overrides a mode list), and a broken override refused with the part named instead of silently replaced.
    #[test]
    fn overstress_faults_and_the_part_override() {
        let c = load(
            r#"{"bsc":1,"name":"ov","parts":[
                {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
                {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"prated":0.05},
                {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000},"prated":0.05,"overstress":{"prated":{"mode":"short"}}},
                {"id":"G","type":"gnd","pins":[[0,10]]}],
              "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#,
        );
        // the table: a resistor opens, a transistor's voltage rating joins collector to emitter
        let r1 = c.part("R1").unwrap_or_else(|| panic!("no R1"));
        assert!(matches!(overstress_fault(&c, r1, "prated"), Ok(Fault::Open { part }) if part == "R1"));
        let q1 = Part { id: "Q1".into(), kind: "npn".into(), variant: None, pins: vec![[20, 0], [20, 4], [20, 8]], nets: vec![0, 0, 0], p: Map::new() };
        assert!(matches!(overstress_fault(&c, &q1, "vmax"), Ok(Fault::PinShort { a: 0, b: 2, .. })), "an npn over vmax shorts c to e");
        // the part's own note wins over the table
        let r2 = c.part("R2").unwrap_or_else(|| panic!("no R2"));
        assert!(matches!(overstress_fault(&c, r2, "prated"), Ok(Fault::Short { part }) if part == "R2"));
        assert!(overstress_fault(&c, r1, "vmax").is_err(), "a resistor has no vmax overstress entry");
        check_overstress_overrides(&c).unwrap_or_else(|d| panic!("{d:#?}"));
        // a broken note is refused with the part named, and does not fall back to the table
        let mut bad = c.clone();
        if let Some(fp) = bad.file.parts.iter_mut().find(|fp| fp.id == "R2") {
            fp.extra.insert("overstress".into(), serde_json::json!({"prated": {"mode": "explode"}}));
        }
        let e = check_overstress_overrides(&bad).expect_err("a broken overstress note must be refused");
        assert!(e[0].parts.iter().any(|p| p == "R2") && e[0].message.contains("R2"), "{e:#?}");
        // the table validator refuses a source-less entry and a pin_short on a two-pin part
        let bad_source = TINY.replace("\"families\":{}", "\"families\":{},\"overstress\":{\"res\":{\"prated\":{\"mode\":\"short\",\"source\":\"\"}}}");
        let e = parse_table(&bad_source).expect_err("an overstress entry with no source was accepted").to_string();
        assert!(e.contains("source"), "{e}");
        let bad_pins = TINY.replace("\"families\":{}", "\"families\":{},\"overstress\":{\"res\":{\"prated\":{\"mode\":\"pin_short\",\"pins\":[\"c\",\"e\"],\"source\":\"Own estimate; published distribution not yet checked.\"}}}");
        let e = parse_table(&bad_pins).expect_err("a pin_short on a two-pin part was accepted").to_string();
        assert!(e.contains("pin c") || e.contains("no pin"), "{e}");
    }

    /// The variant lists resolve through [`Table::rows_for`] (polarized and zener are read here; the tantalum chip list
    /// is pinned by `the_three_quoted_lists_print_the_published_percentages`): the variant list wins over the kind's
    /// default list, the variant's own `fit` wins else the kind's applies, and every list sums to 1. This is
    /// the branch `faults_for_row` cannot show: it gets the rows that `rows_for` returned.
    #[test]
    fn variant_lists_resolve_through_rows_for() {
        let t = Table::builtin();
        // capacitor polarized: the aluminium electrolytic list, with its own rate
        let (cap, cap_fit) = t.rows_for("cap", Some("polarized")).expect("the polarized capacitor variant");
        assert_eq!(cap_fit, Some(2.0), "the variant's own fit wins over the kind's 1.0");
        assert_eq!(cap.iter().map(|r| r.mode.as_str()).collect::<Vec<_>>(), vec!["short", "open", "esr_up"]);
        assert_eq!(cap.iter().map(|r| r.factor).collect::<Vec<_>>(), vec![None, None, Some(10.0)], "the ESR row's factor");
        assert!((cap.iter().map(|r| r.share).sum::<f64>() - 1.0).abs() < SHARE_TOL, "the variant's shares sum to 1");
        assert!(cap.iter().all(|r| !r.source.trim().is_empty()));
        let (ceramic, ceramic_fit) = t.rows_for("cap", None).expect("the cap default list");
        assert_eq!(ceramic_fit, Some(1.0));
        // the row order is the source mapping's choice, not the contract: compare the mode set, so the table's
        // source percentages can be re-ordered without failing this resolution test
        let mut ceramic_modes: Vec<&str> = ceramic.iter().map(|r| r.mode.as_str()).collect();
        ceramic_modes.sort_unstable();
        assert_eq!(ceramic_modes, vec!["drift", "open", "short"], "the variant list must not be the default list");
        // diode zener: its variant carries no fit, so the kind's rate applies
        let (zener, zener_fit) = t.rows_for("diode", Some("zener")).expect("the zener variant");
        assert_eq!(zener_fit, Some(1.0), "a variant without a fit falls back to the kind's rate");
        assert_eq!(zener.iter().map(|r| r.mode.as_str()).collect::<Vec<_>>(), vec!["short", "open", "drift"]);
        let drift = zener.iter().find(|r| r.mode == "drift").expect("the zener drift row");
        assert_eq!((drift.param.as_deref(), drift.factor), (Some("bv"), Some(0.9)));
        assert!((zener.iter().map(|r| r.share).sum::<f64>() - 1.0).abs() < SHARE_TOL, "the zener's shares sum to 1");
        assert!(zener.iter().all(|r| !r.source.trim().is_empty()));
        // an unknown variant falls back to the kind's list; an unknown kind has no data
        let (fallback, _) = t.rows_for("cap", Some("no-such-variant")).expect("the kind's list");
        assert_eq!(
            fallback.iter().map(|r| r.mode.as_str()).collect::<Vec<_>>(),
            ceramic.iter().map(|r| r.mode.as_str()).collect::<Vec<_>>(),
            "an unknown variant falls back to the kind's list"
        );
        assert!(t.rows_for("no-such-kind", None).is_none());
    }

    #[test]
    fn divider_open_and_short_match_the_hand_values() {
        let c = load(DIVIDER);
        let (c1, o) = faulted(&c, &Fault::open("R1"));
        dump("divider_r1_open", &c1);
        assert_v(v_at(&c1, &o, [10, 0]), 0.0, "R1 open: R2 holds OUT at ground");
        let (c2, o) = faulted(&c, &Fault::short("R1"));
        dump("divider_r1_short", &c2);
        assert_v(v_at(&c2, &o, [10, 0]), 10.0, "R1 short: OUT is the source");
        let (c3, o) = faulted(&c, &Fault::open("R2"));
        dump("divider_r2_open", &c3);
        assert_v(v_at(&c3, &o, [10, 0]), 10.0, "R2 open: OUT is the source through R1");
        let (c4, o) = faulted(&c, &Fault::short("R2"));
        dump("divider_r2_short", &c4);
        assert_v(v_at(&c4, &o, [10, 0]), 0.0, "R2 short: OUT is ground");
        // the copy is what changed: the source circuit still gives 5 V
        assert_v(v_at(&c, &op(&c), [10, 0]), 5.0, "the input circuit is untouched");
    }

    #[test]
    fn bjt_switch_pin_open_and_short() {
        let c = load(BJT);
        let (c1, o) = faulted(&c, &Fault::open("Q1"));
        dump("bjt_q1_open", &c1);
        assert_v(v_at(&c1, &o, [20, 0]), 5.0, "Q1 removed: no collector current");
        // base open: 100 MOhm still lets a few tens of nA through, so the collector is at almost 5 V
        let (c2, o) = faulted(&c, &Fault::pin_open("Q1", 1));
        dump("bjt_base_open", &c2);
        let vc = v_at(&c2, &o, [20, 0]);
        assert!(vc > 4.9, "base open: V(C) = {vc} V, want almost 5 V");
        // C-E short: the 10 mOhm resistor takes the collector to about 50 uV (5 mA through 10 mOhm)
        let (c3, o) = faulted(&c, &Fault::pin_short("Q1", 0, 2));
        dump("bjt_ce_short", &c3);
        let vc = v_at(&c3, &o, [20, 0]);
        assert!(vc.abs() < 1e-3, "C-E short: V(C) = {vc} V, want about 50 uV");
        // a whole-part short is only defined for two pins
        let e = apply(&c, &Fault::short("Q1")).expect_err("a three-pin short must be refused");
        assert_eq!(e.code, codes::E_PARAM);
        assert!(e.message.contains("3 pins"), "{e:?}");
    }

    #[test]
    fn drift_times_one_and_a_half_on_r() {
        let c = load(DIVIDER);
        let (c2, o) = faulted(&c, &Fault::drift("R1", "r", 1.5));
        dump("divider_r1_drift", &c2);
        assert_v(v_at(&c2, &o, [10, 0]), 4.0, "10 * R2 / (1.5 R1 + R2)");
        // an empty key takes the tolerance table's key for the kind
        let (c3, o) = faulted(&c, &Fault::drift("R2", "", 0.5));
        assert_v(v_at(&c3, &o, [10, 0]), 10.0 * 500.0 / 1500.0, "R2 x0.5");
        let e = apply(&c, &Fault::drift("R1", "c", 1.5)).expect_err("R1 has no c");
        assert_eq!(e.code, codes::E_PARAM);
    }

    #[test]
    fn stuck_output_on_an_opamp_follower() {
        let c = load(FOLLOWER);
        let vn = v_at(&c, &op(&c), [30, 10]);
        assert!((vn - 1.0).abs() < 1e-4, "nominal follower output {vn} V, want 1 V (open-loop gain 1e5)");
        let (c2, o) = faulted(&c, &Fault::stuck_hi("U1", 2));
        dump("follower_stuck_hi", &c2);
        assert_v(v_at(&c2, &o, [30, 10]), 5.0, "stuck high to the +5 V rail through 10 ohm");
        let (c3, o) = faulted(&c, &Fault::stuck_lo("U1", 2));
        dump("follower_stuck_lo", &c3);
        assert_v(v_at(&c3, &o, [30, 10]), 0.0, "stuck low to ground through 10 ohm");
    }

    #[test]
    fn leak_esr_and_errors() {
        let c = load(DIVIDER);
        let (c2, o) = faulted(&c, &Fault::leak("R2", 0, 500.0));
        dump("divider_r2_leak", &c2);
        let parallel = 1000.0 * 500.0 / 1500.0;
        assert_v(v_at(&c2, &o, [10, 0]), 10.0 * parallel / (1000.0 + parallel), "a 500 ohm leak across R2");
        // a cap with an ESR: esr x10 is a value change on the copy
        let cap = r#"{"bsc":1,"name":"cap","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":1}},
            {"id":"C1","type":"cap","pins":[[0,0],[10,0]],"p":{"c":1e-6,"esr":0.1}},
            {"id":"R1","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],"wires":[[10,10,0,10]],"probes":[]}"#;
        let c = load(cap);
        let fc = apply(&c, &Fault::esr_up("C1", 10.0)).unwrap();
        dump("cap_esr_up", &fc);
        let p = fc.part("C1").unwrap();
        assert!((p.num("esr", 0.0) - 1.0).abs() < 1e-12, "esr 0.1 x10");
        let e = apply(&c, &Fault::esr_up("R1", 10.0)).expect_err("R1 has no ESR");
        assert!(e.message.contains("no ESR"), "{e:?}");
        // a missing part is a clear error, not a panic
        assert!(apply(&c, &Fault::open("NOPE")).is_err());
    }

    #[test]
    fn the_transforms_leave_the_input_document_alone() {
        let c = load(DIVIDER);
        let before = serde_json::to_string(&c.file).unwrap();
        for f in [Fault::open("R1"), Fault::short("R2"), Fault::pin_open("R1", 0), Fault::drift("R1", "r", 1.5)] {
            let _ = apply(&c, &f).unwrap();
            assert_eq!(serde_json::to_string(&c.file).unwrap(), before, "{f:?} changed the source document");
        }
    }

    /// The ngspice round trip (plan 3.6 A) needs a transformed document on disk: set `BSPICE_FAULT_DUMP` to a path and
    /// this test writes it there. The test itself always checks that the document loads again and that the exported deck
    /// holds the injected cards.
    #[test]
    fn transformed_document_loads_and_exports() {
        let c = load(BJT);
        let fc = apply(&c, &Fault::pin_open("Q1", 1)).unwrap();
        let moved = fc.part("Q1").unwrap();
        assert_eq!(moved.nets[1], fc.net_at(moved.pins[1]).unwrap(), "the moved pin is on a net");
        let json = serde_json::to_string_pretty(&fc.file).unwrap();
        let again = crate::load(&json).unwrap_or_else(|d| panic!("the transformed document does not load: {d:?}"));
        assert_eq!(again.parts.len(), fc.parts.len());
        let deck = crate::export::to_spice_deck(&again, &[".op"]);
        assert!(deck.contains("1e8"), "the 100 Mohm resistor is not in the deck:\n{deck}");
        assert!(deck.contains(".op") && deck.ends_with(".end\n"), "{deck}");
        assert!(deck.contains("Q1"), "the transistor is not in the deck:\n{deck}");
        if let Ok(path) = std::env::var("BSPICE_FAULT_DUMP") {
            std::fs::write(&path, &json).unwrap_or_else(|e| panic!("cannot write {path}: {e}"));
        }
    }

    #[test]
    fn injected_parts_are_marked_and_ids_free() {
        let c = load(BJT);
        let fc = apply(&c, &Fault::pin_short("Q1", 0, 2)).unwrap();
        let injected: Vec<&PartDef> = fc.file.parts.iter().filter(|p| p.extra.get("fault").and_then(Value::as_bool).unwrap_or(false)).collect();
        assert_eq!(injected.len(), 1);
        assert_eq!(injected[0].kind, "res");
        // a second injected element gets the next free id
        let fc2 = apply(&fc, &Fault::pin_short("Q1", 1, 2)).unwrap();
        assert!(fc2.file.parts.iter().any(|p| p.id == "F2"), "ids are not unique");
    }

    // --------------------------------------------------------------------------------- the sources and the shares

    /// The percentage a source states for its row: `our share 12.5 %` and, when the mapping needs arithmetic,
    /// `(= 100-53-35)` right after it. Returns the stated percentage and the expression, if any.
    fn stated_share(source: &str) -> Result<(f64, Option<String>), String> {
        let lower = source.to_ascii_lowercase();
        let at = lower.find("our share ").ok_or_else(|| "it has no \"our share X %\" clause".to_string())?;
        let rest = &source[at + "our share ".len()..];
        let number_end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        let number = &rest[..number_end];
        let percent: f64 = number.parse().map_err(|_| format!("{number:?} is not a share number"))?;
        let after = rest[number_end..].trim_start();
        let after = after.strip_prefix('%').ok_or_else(|| "the share number is not followed by %".to_string())?;
        let after = after.trim_start();
        let expr = match after.strip_prefix("(= ") {
            Some(body) => {
                // The mapping may hold its own parentheses, e.g. "(= (77-17)/2)": find the wrapper's closing one.
                let mut depth = 1i32;
                let mut end = None;
                for (i, c) in body.char_indices() {
                    match c {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(i);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let end = end.ok_or_else(|| "the (= ...) mapping is not closed".to_string())?;
                Some(body[..end].trim().to_string())
            }
            None => None,
        };
        Ok((percent, expr))
    }

    /// The percentage arithmetic a source may state in `(= ...)`: numbers, `+ - * /` and parentheses, all in percent.
    fn eval_percent(expr: &str) -> Result<f64, String> {
        struct Parser<'a> {
            text: &'a [u8],
            at: usize,
        }
        impl Parser<'_> {
            fn skip(&mut self) {
                while self.at < self.text.len() && self.text[self.at].is_ascii_whitespace() {
                    self.at += 1;
                }
            }
            fn peek(&mut self) -> Option<u8> {
                self.skip();
                self.text.get(self.at).copied()
            }
            fn sum(&mut self) -> Result<f64, String> {
                let mut value = self.product()?;
                loop {
                    match self.peek() {
                        Some(b'+') => {
                            self.at += 1;
                            value += self.product()?;
                        }
                        Some(b'-') => {
                            self.at += 1;
                            value -= self.product()?;
                        }
                        _ => return Ok(value),
                    }
                }
            }
            fn product(&mut self) -> Result<f64, String> {
                let mut value = self.factor()?;
                loop {
                    match self.peek() {
                        Some(b'*') => {
                            self.at += 1;
                            value *= self.factor()?;
                        }
                        Some(b'/') => {
                            self.at += 1;
                            let divisor = self.factor()?;
                            if divisor == 0.0 {
                                return Err("division by zero".into());
                            }
                            value /= divisor;
                        }
                        _ => return Ok(value),
                    }
                }
            }
            fn factor(&mut self) -> Result<f64, String> {
                match self.peek() {
                    Some(b'-') => {
                        self.at += 1;
                        Ok(-self.factor()?)
                    }
                    Some(b'+') => {
                        self.at += 1;
                        self.factor()
                    }
                    Some(b'(') => {
                        self.at += 1;
                        let value = self.sum()?;
                        if self.peek() != Some(b')') {
                            return Err("a ( has no )".into());
                        }
                        self.at += 1;
                        Ok(value)
                    }
                    Some(c) if c.is_ascii_digit() || c == b'.' => {
                        let start = self.at;
                        while self.at < self.text.len() && (self.text[self.at].is_ascii_digit() || self.text[self.at] == b'.') {
                            self.at += 1;
                        }
                        let number = std::str::from_utf8(&self.text[start..self.at]).map_err(|_| "a number is not UTF-8".to_string())?;
                        number.parse().map_err(|_| format!("{number:?} is not a number"))
                    }
                    other => Err(format!("unexpected {other:?} in the mapping")),
                }
            }
        }
        let mut parser = Parser { text: expr.as_bytes(), at: 0 };
        let value = parser.sum()?;
        parser.skip();
        if parser.at != parser.text.len() {
            return Err(format!("{expr:?}: trailing {:?}", &expr[parser.at..]));
        }
        Ok(value)
    }

    /// Every `<N> % each` clause of a source (the split of a `pin_open` row across its pins).
    fn each_percent(source: &str) -> Vec<f64> {
        let mut found = Vec::new();
        let mut rest = source;
        while let Some(at) = rest.find(" % each") {
            let before = &rest[..at];
            let start = before.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |k| k + 1);
            if let Ok(value) = before[start..].parse() {
                found.push(value);
            }
            rest = &rest[at + " % each".len()..];
        }
        found
    }

    /// The two published citations the table may quote (the reviewer's 22:15 correction): the DSIAC inquiry's Table 1
    /// for film resistors, and its Table 6 for the ceramic and tantalum chip capacitors.
    const FILM_CITATION: &str = "DSIAC Technical Inquiry, Film Resistor and Capacitor Failure Modes and Distributions (2018), Table 1, quoting MIL-HDBK-338B";
    const CAPACITOR_CITATION: &str = "DSIAC Technical Inquiry, Film Resistor and Capacitor Failure Modes and Distributions (2018), Table 6, quoting NAVSEA NSWC-Crane Capacitors (2004)";

    /// One row's source rule: it either quotes one of the two published DSIAC citations or says "own estimate"; an own
    /// estimate names no handbook and carries the note "published distribution not yet checked"; every row states
    /// `our share <share> %`; a stated `(= ...)` mapping must evaluate to that number; and a `split: "even"` row must
    /// give `<share / pins> % each`.
    fn check_row_source(what: &str, row: &ModeRow) -> Result<(), String> {
        let source = row.source.as_str();
        let label = format!("{what} \"{}\": source {source:?}", row.mode);
        let low = source.to_ascii_lowercase();
        let published = source.contains(FILM_CITATION) || source.starts_with(CAPACITOR_CITATION);
        let own = low.contains("own estimate");
        match (published, own) {
            (true, true) => return Err(format!("{label} quotes a published source and also calls itself an own estimate")),
            (false, false) => {
                return Err(format!("{label} neither quotes one of the DSIAC citations nor says \"own estimate\""));
            }
            (false, true) => {
                if !low.contains("published distribution not yet checked") {
                    return Err(format!("{label} is an own estimate but does not say \"published distribution not yet checked\""));
                }
                for handbook in ["mil-", "dsiac", "nswc", "navsea", "crane", "handbook", "quoting", "table "] {
                    if low.contains(handbook) {
                        return Err(format!("{label} is an own estimate but names {handbook:?}"));
                    }
                }
            }
            (true, false) => {
                if low.contains("published distribution not yet checked") {
                    return Err(format!("{label} quotes a published source but says the distribution was not checked"));
                }
            }
        }
        let (stated, expr) = stated_share(source).map_err(|e| format!("{label}: {e}"))?;
        let share_percent = row.share * 100.0;
        if (stated - share_percent).abs() > 1e-9 {
            return Err(format!("{label}: the source says our share {stated} % but the row share is {share_percent} %"));
        }
        if let Some(expr) = expr {
            let value = eval_percent(&expr).map_err(|e| format!("{label}: mapping {expr:?}: {e}"))?;
            if (value - stated).abs() > 1e-9 {
                return Err(format!("{label}: mapping {expr:?} gives {value} %, not the stated {stated} %"));
            }
        }
        if row.split.as_deref() == Some("even") {
            let pins = row.pins.as_ref().map_or(0, Vec::len);
            if pins < 2 {
                return Err(format!("{label}: split even needs at least two pins"));
            }
            let each = each_percent(source);
            if each.is_empty() {
                return Err(format!("{label}: a split row must state \"<N> % each\""));
            }
            let want = stated / pins as f64;
            for got in each {
                if (got - want).abs() > 1e-6 {
                    return Err(format!("{label}: states {got} % each, but {stated} / {pins} = {want} %"));
                }
            }
        }
        Ok(())
    }

    /// Every row of a table (kinds, variants, explicit family lists), checked; returns how many rows were checked.
    fn check_all_sources(t: &Table) -> Result<usize, String> {
        let mut checked = 0;
        for (kind, km) in &t.kinds {
            for row in &km.modes {
                check_row_source(&format!("kind {kind}"), row)?;
                checked += 1;
            }
            for (variant, vm) in &km.variants {
                for row in &vm.modes {
                    check_row_source(&format!("kind {kind} variant {variant}"), row)?;
                    checked += 1;
                }
            }
        }
        for (family, fm) in &t.families {
            for row in &fm.modes {
                check_row_source(&format!("family {family}"), row)?;
                checked += 1;
            }
        }
        Ok(checked)
    }

    /// Every row of the table, a kind's or a variant's list in turn (the families hold no rows today).
    fn all_rows(t: &Table) -> Vec<(&str, Option<&str>, &ModeRow)> {
        let mut out = Vec::new();
        for (kind, km) in &t.kinds {
            for row in &km.modes {
                out.push((kind.as_str(), None, row));
            }
            for (variant, vm) in &km.variants {
                for row in &vm.modes {
                    out.push((kind.as_str(), Some(variant.as_str()), row));
                }
            }
        }
        for (family, fm) in &t.families {
            for row in &fm.modes {
                out.push((family.as_str(), None, row));
            }
        }
        out
    }

    /// A source must never credit a handbook with a number it does not print: every one of the table's rows states its
    /// own share (and its mapping arithmetic), and the test checks the two agree. Three lists (9 rows) quote a published
    /// source; the other 70 rows are own estimates with the "published distribution not yet checked" note.
    /// `a_changed_share_or_mapping_is_refused` seeds the failures.
    #[test]
    fn every_source_states_its_share() {
        let t = Table::builtin();
        let checked = check_all_sources(t).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(checked, 79, "the table has {checked} rows; every one must carry a checked source");
        let rows = all_rows(t);
        assert_eq!(rows.len(), checked);
        let published = rows.iter().filter(|(_, _, r)| r.source.contains(FILM_CITATION) || r.source.starts_with(CAPACITOR_CITATION)).count();
        let own = rows.iter().filter(|(_, _, r)| r.source.to_ascii_lowercase().contains("own estimate")).count();
        assert_eq!((published, own), (9, 70), "three quoted lists (9 rows) and 70 own estimates");
        // the withdrawn text is gone: no section 7.8 reference in the header or in a row, and 338B is quoted only by
        // the film resistor citation (the header names the citation once and the three rows carry it)
        assert!(!t.about.to_ascii_lowercase().contains("7.8"), "the header still cites the withdrawn section");
        for (kind, variant, row) in rows {
            let low = row.source.to_ascii_lowercase();
            assert!(!low.contains("7.8"), "{kind} {variant:?} \"{}\": cites section 7.8", row.mode);
            if low.contains("338b") {
                assert!(
                    row.source.contains(FILM_CITATION),
                    "{kind} {variant:?} \"{}\": a 338B claim outside the film resistor citation",
                    row.mode
                );
            }
        }
        assert_eq!(FAILURE_MODES.to_ascii_lowercase().matches("338b").count(), 4, "the header plus the three film rows name 338B");
    }

    fn find_row<'a>(t: &'a Table, kind: &str, variant: Option<&str>, mode: &str) -> &'a ModeRow {
        let km = t.kinds.get(kind).unwrap_or_else(|| panic!("no kind {kind}"));
        let rows = match variant {
            Some(variant) => &km.variants.get(variant).unwrap_or_else(|| panic!("no kind {kind} variant {variant}")).modes,
            None => &km.modes,
        };
        rows.iter().find(|r| r.mode == mode).unwrap_or_else(|| panic!("no {kind} {mode} row"))
    }

    /// The reviewer's 22:15 correction names the only three lists that may quote a published source: film resistor
    /// open 59 / parameter drift 36 / short 5, ceramic capacitor open 22 / short 49 / value change 29, and tantalum chip
    /// open 32 / short 57 / value change 11. This pins those exact percentages and each list's citation, so the
    /// withdrawn figures cannot come back.
    #[test]
    fn the_three_quoted_lists_print_the_published_percentages() {
        let t = Table::builtin();
        let has = |kind: &str, variant: Option<&str>, mode: &str, text: &str| {
            let row = find_row(t, kind, variant, mode);
            assert!(row.source.contains(text), "{kind} {mode} does not quote {text:?}: {:?}", row.source);
        };
        // film resistor: the DSIAC inquiry's Table 1, quoting MIL-HDBK-338B
        for (mode, text) in [("open", "open 59 %"), ("drift", "parameter drift 36 %"), ("short", "short 5 %")] {
            has("res", None, mode, FILM_CITATION);
            has("res", None, mode, text);
        }
        // ceramic capacitor and tantalum chip: the same page, Table 6, quoting NAVSEA NSWC-Crane Capacitors (2004)
        for (mode, text) in [("open", "open 22 %"), ("short", "short 49 %"), ("drift", "value change 29 %")] {
            has("cap", None, mode, CAPACITOR_CITATION);
            has("cap", None, mode, text);
        }
        for (mode, text) in [("open", "open 32 %"), ("short", "short 57 %"), ("drift", "value change 11 %")] {
            has("cap", Some("tantalum"), mode, CAPACITOR_CITATION);
            has("cap", Some("tantalum"), mode, text);
        }
        // the three lists are the only published ones: no fourth list may quote a citation
        let published: Vec<(&str, Option<&str>, &str)> = all_rows(t)
            .into_iter()
            .filter(|(_, _, r)| r.source.contains(FILM_CITATION) || r.source.starts_with(CAPACITOR_CITATION))
            .map(|(kind, variant, row)| (kind, variant, row.mode.as_str()))
            .collect();
        assert_eq!(published.len(), 9, "three quoted lists of three rows each: {published:?}");
        let mut lists: Vec<(&str, Option<&str>)> = published.iter().map(|(kind, variant, _)| (*kind, *variant)).collect();
        lists.sort_unstable();
        lists.dedup();
        assert_eq!(lists, vec![("cap", None), ("cap", Some("tantalum")), ("res", None)], "the only published lists");
    }

    /// The seeded red for `every_source_states_its_share`: a share changed without its source, a changed mapping byte,
    /// an own estimate that names a handbook, an own estimate that drops the "published distribution not yet checked"
    /// note, and a source with no stated share are each refused.
    #[test]
    fn a_changed_share_or_mapping_is_refused() {
        let mut t = Table::builtin().clone();
        t.kinds.get_mut("res").expect("res").modes[0].share = 0.60;
        let e = check_all_sources(&t).expect_err("a share that no longer matches its source was accepted");
        assert!(e.contains("res") && e.contains("59"), "{e}");

        let mut t = Table::builtin().clone();
        let row = &mut t.kinds.get_mut("res").expect("res").modes[0];
        assert!(row.source.contains("our share 59 %"), "the seeded row changed: {:?}", row.source);
        row.source = row.source.replace("our share 59 %", "our share 59 % (= 59+1)");
        let e = check_all_sources(&t).expect_err("mapping arithmetic that does not add up was accepted");
        assert!(e.contains("res") && e.contains("mapping"), "{e}");

        let mut t = Table::builtin().clone();
        let row = &mut t.kinds.get_mut("gate").expect("gate").modes[0];
        row.source = "Own estimate, see MIL-HDBK-338B: output stuck high; published distribution not yet checked. our share 40 %".into();
        let e = check_all_sources(&t).expect_err("an own estimate that named a handbook was accepted");
        assert!(e.contains("gate"), "{e}");

        let mut t = Table::builtin().clone();
        let row = &mut t.kinds.get_mut("pot").expect("pot").modes[0];
        assert!(row.source.contains("; published distribution not yet checked."), "the seeded row changed: {:?}", row.source);
        row.source = row.source.replace("; published distribution not yet checked", "");
        let e = check_all_sources(&t).expect_err("an own estimate without the not-checked note was accepted");
        assert!(e.contains("pot") && e.contains("published distribution"), "{e}");

        let mut t = Table::builtin().clone();
        let row = &mut t.kinds.get_mut("relay").expect("relay").modes[0];
        row.source = "Own estimate: fails to operate; published distribution not yet checked.".into();
        let e = check_all_sources(&t).expect_err("a source with no stated share was accepted");
        assert!(e.contains("relay"), "{e}");
    }
}
