//! Bill of materials: `bspice bom <file.bsc>` and the MCP `get_bom` tool.
//!
//! One row per group of identical parts. The sheets are flattened (the engine's `hier::flatten`, the same prefixes the
//! editor uses), so a part inside a sheet instance carries its designator with the instance prefix (`S1/R3`), and equal
//! parts of different sheets share one row.
//!
//! ## The grouping rule
//!
//! Two parts are identical when their type and variant, every parameter in `p` (a numeric parameter compared by the
//! number the engine reads, so `1k`, `1000` and `"1k"` are the same value; every other value as written), their part
//! number, manufacturer, package, tolerance and bypass state are equal. Pins, ids, the drawing (`symbol`, `symPins`,
//! `sliders`) and the top-level rating notes (`prated`, `vmax`, ...) are not part of the identity. A row's designators
//! are in the circuit's order: the root parts first, then each sheet instance depth-first.
//!
//! ## The exclusion rule (what is not a real part)
//!
//! Left out, and counted in the result's `excluded` list with the reason:
//!
//! - `gnd`: a ground symbol (net 0 or an isolated ground domain), not a fitted part;
//! - `label`: a net label placed as a part;
//! - `probe`: an ideal meter (kind `v`, `i` or `vd`): it measures without loading the circuit and is not fitted;
//! - `net_tie`: a drawing aid that joins two nets, not a part;
//! - the ideal sources used as stimulus or supply: `vdc`, `vsin`, `vpulse`, `vpwl`, `vfunc`, `vsquare`, `idc`, `isin`
//!   and `ifunc` (a real source is a `battery`, which is listed);
//! - the ideal controlled sources `vcvs`, `vccs`, `ccvs`, `cccs` and the behavioural source `bsrc`.
//!
//! The `.bsc` `labels`, `probes`, `power`, `graphics` and `wires` lists hold no parts and never make a row.
//!
//! ## Where the columns come from
//!
//! - `type`: the part type, with its variant in parentheses when it has one (`diode (zener)`, `gate (and2)`);
//! - `value` with its unit: the value the part is ordered by, from its own parameter and the engine's defaults:
//!   `res`/`pot` `r` in Ω, `cap` `c` in F, `ind` `l` in H, `fuse` its rated or trip current in A (a thermal fuse its
//!   opening temperature), `battery` `v`, `vref` `v`, `reg` `vset`, `xtal`/`resonator`/`xo` `freq`, an LED its colour and
//!   a zener or TVS diode its `bv`. Every other type has no single value and shows an empty one;
//! - `partNumber`: `p.mpn` (or `p.partNumber` / `p.part_number`), else the part library's canonical MPN when the part's
//!   `p.model` (or `p.title`, or an alias) names a part in `parts/library`, else empty. A model name is not a part
//!   number: a vendor average-model name resolves to the part it decorates (`LM5116_AVG`, `LM5116_AVG2` and
//!   `TPS40195AVG` name `LM5116` and `TPS40195`), and a model that names no library part leaves the column empty;
//! - `manufacturer`: `p.manufacturer` / `p.mfr`, else the `identity.manufacturer` of the part library's entry matched by
//!   the model (or an alias); empty when neither has one;
//! - `package`: `p.package` / `p.footprint`, else the `package.name` of that part library entry; empty when unknown;
//! - `tolerance`: `p.tol` in percent (`1 %`); empty when the part does not set one (the engine's per-kind default is not
//!   an ordering tolerance);
//! - `notes`: the part's own `note`/`notes` text, `not fitted, bypass open|short` for a bypassed part (docs/
//!   ARCHITECTURE.md keeps a bypassed part in the BOM), `vendor model: <p.lib>` for a part with a model library file,
//!   `no part chosen, model <name>` (or `, title <name>` when the part has only a title) for a part whose model names
//!   no library part, and `no part chosen` for a part with no value and no part number either.
//!
//! The part library is the shipped `parts/` tree (`BSPICE_PARTS`, else next to the executable, else above the working
//! directory); the user parts folder is not read, so a BOM does not depend on one machine's user library. The circuit's
//! sheet files are read from the circuit's folder, as every other command reads them.

use crate::diag::DiagJson;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The CSV header, in the column order [`Bom::to_csv`] writes.
pub const CSV_HEADER: &str = "designators,quantity,type,value,partNumber,manufacturer,package,tolerance,notes";

/// One row: a group of identical parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BomRow {
    /// The part ids of the group, in the circuit's order (`R1`, `S1/R1`, `S2/R1` ...).
    pub designators: Vec<String>,
    pub quantity: usize,
    /// The part type, with its variant in parentheses when it has one.
    pub part_type: String,
    /// The value with its unit ("10 kΩ"), empty for a part with no single value.
    pub value: String,
    /// The vendor part number when the part has one.
    pub part_number: String,
    pub manufacturer: String,
    /// The footprint / package when known.
    pub package: String,
    /// The tolerance in percent ("1 %"), empty when the part does not set one.
    pub tolerance: String,
    pub notes: Vec<String>,
}

/// The parts left out of the BOM by the exclusion rule, one entry per type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excluded {
    pub part_type: String,
    pub quantity: usize,
    pub reason: &'static str,
}

/// One BOM of one circuit.
#[derive(Clone, Debug, Default)]
pub struct Bom {
    /// The file as the caller named it (for an upload: the provided name).
    pub file: String,
    pub name: String,
    /// Every part of the flattened circuit, the excluded ones included.
    pub parts: usize,
    pub rows: Vec<BomRow>,
    pub excluded: Vec<Excluded>,
}

impl Bom {
    /// The JSON result of `bspice bom --format json` and of the `get_bom` MCP tool.
    pub fn to_json(&self) -> Value {
        let excl: usize = self.excluded.iter().map(|e| e.quantity).sum();
        serde_json::json!({
            "file": self.file,
            "name": self.name,
            "counts": {"parts": self.parts, "rows": self.rows.len(), "excluded": excl, "real": self.parts - excl},
            "rows": self.rows.iter().map(row_json).collect::<Vec<Value>>(),
            "excluded": self.excluded.iter().map(|e| serde_json::json!({"type": e.part_type, "quantity": e.quantity, "reason": e.reason})).collect::<Vec<Value>>(),
        })
    }

    /// The CSV table: [`CSV_HEADER`] then one line per row. Designators are joined with `, `, notes with `; `; a field
    /// holding a comma, quote or line break is quoted RFC 4180 style ([`crate::textout::csv_field`]).
    pub fn to_csv(&self) -> String {
        let mut out = String::from(CSV_HEADER);
        out.push('\n');
        for r in &self.rows {
            let fields = [
                r.designators.join(", "),
                r.quantity.to_string(),
                r.part_type.clone(),
                r.value.clone(),
                r.part_number.clone(),
                r.manufacturer.clone(),
                r.package.clone(),
                r.tolerance.clone(),
                r.notes.join("; "),
            ];
            let line: Vec<String> = fields.iter().map(|f| crate::textout::csv_field(f).into_owned()).collect();
            out.push_str(&line.join(","));
            out.push('\n');
        }
        out
    }
}

fn row_json(r: &BomRow) -> Value {
    serde_json::json!({
        "designators": r.designators,
        "quantity": r.quantity,
        "type": r.part_type,
        "value": r.value,
        "partNumber": r.part_number,
        "manufacturer": r.manufacturer,
        "package": r.package,
        "tolerance": r.tolerance,
        "notes": r.notes,
    })
}

/// Why a part is not a real BOM part, or `None` for a part to list. This is the written exclusion rule of the module
/// docs, in one place.
pub fn not_real(kind: &str) -> Option<&'static str> {
    match kind {
        "gnd" => Some("a ground symbol"),
        "label" => Some("a net label"),
        "probe" => Some("a probe, an ideal meter"),
        "net_tie" => Some("a net tie, a drawing aid"),
        "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "idc" | "isin" | "ifunc" => Some("an ideal source used as stimulus"),
        "vcvs" | "vccs" | "ccvs" | "cccs" | "bsrc" => Some("an ideal controlled source"),
        "dnet" => Some("an ideal digital network"),
        _ => None,
    }
}

/// One `.bspart` of the shipped part library: what a BOM adds to a part whose model names it.
#[derive(Clone, Debug, Default)]
pub struct LibraryPart {
    pub mpn: String,
    pub manufacturer: String,
    pub package: String,
    /// MPN and aliases, lower case: the names a part's `p.model` may use for it.
    keys: Vec<String>,
}

/// The shipped part library (`parts/**/*.bspart`), read once per BOM.
#[derive(Clone, Debug, Default)]
pub struct Library {
    parts: Vec<LibraryPart>,
}

impl Library {
    /// Read every `.bspart` under `dir` (recursively). A file that cannot be read or is not JSON is skipped: a broken
    /// library part never fails a BOM.
    pub fn load(dir: &Path) -> Library {
        let mut files = Vec::new();
        collect_bspart(dir, &mut files);
        let mut parts = Vec::new();
        for f in files {
            let Ok(text) = crate::fsx::read_text(&f) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            let id = &v["identity"];
            let mpn = id["mpn"].as_str().unwrap_or("").trim().to_string();
            if mpn.is_empty() {
                continue;
            }
            let mut keys = vec![mpn.to_ascii_lowercase()];
            if let Some(aliases) = id["aliases"].as_array() {
                for a in aliases.iter().filter_map(Value::as_str) {
                    let a = a.trim();
                    if !a.is_empty() {
                        keys.push(a.to_ascii_lowercase());
                    }
                }
            }
            parts.push(LibraryPart {
                mpn,
                manufacturer: id["manufacturer"].as_str().unwrap_or("").trim().to_string(),
                package: v["package"]["name"].as_str().unwrap_or("").trim().to_string(),
                keys,
            });
        }
        Library { parts }
    }

    /// The shipped library above the executable or the working directory (`BSPICE_PARTS` wins), else `None`.
    pub fn find_default() -> Option<Library> {
        crate::parts_cmd::find_parts_dir().map(|d| Library::load(&d))
    }

    fn find(&self, name: &str) -> Option<&LibraryPart> {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        self.parts.iter().find(|p| p.keys.iter().any(|k| *k == key))
    }
}

/// The names a model or title may be known by in the part library, lower case: the name itself, then the name with an
/// average-model suffix removed ([`strip_avg_suffix`]). A vendor model's `.subckt` is often named after the part with a
/// marker of the model flavour (`LM5116_AVG`, `TPS40195AVG`); the part that can be ordered is the bare name.
fn model_keys(name: &str) -> Vec<String> {
    let base = name.trim().to_ascii_lowercase();
    let mut keys = vec![base.clone()];
    if let Some(stem) = strip_avg_suffix(&base) {
        keys.push(stem);
    }
    keys
}

/// The orderable name behind a vendor average-model name: `lm5116_avg` and `lm5116_avg2` give `lm5116`,
/// `tps40195avg` gives `tps40195`. `None` when the name does not end in an average-model marker: `AVG`, optionally
/// followed by a number and optionally preceded by one `_` (`_AVG`, `_AVG2`, `AVG2`).
fn strip_avg_suffix(key: &str) -> Option<String> {
    let digits = key.len() - key.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let stem = key[..key.len() - digits].strip_suffix("avg")?;
    let stem = stem.strip_suffix('_').unwrap_or(stem);
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn collect_bspart(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    v.sort();
    for p in v {
        if p.is_dir() {
            collect_bspart(&p, out);
        } else if p.extension().map(|x| x == "bspart").unwrap_or(false) {
            out.push(p);
        }
    }
}

/// Build the BOM of a `.bsc` text. `base` is the folder its sheet `file`s resolve against, `shown` the name the result
/// reports, and `lib` the part library for part numbers, manufacturers and packages (None: only what the parts carry).
pub fn build(text: &str, base: &Path, shown: &str, lib: Option<&Library>) -> Result<Bom, Vec<DiagJson>> {
    let file = bs_engine::circuit::parse_file(text).map_err(conv)?;
    let flat = flatten(file, base)?;
    let mut bom = Bom { file: shown.to_string(), name: flat.name.clone(), parts: flat.parts.len(), ..Default::default() };
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut excluded: BTreeMap<String, Excluded> = BTreeMap::new();
    for p in &flat.parts {
        if let Some(reason) = not_real(&p.kind) {
            let e = excluded.entry(p.kind.clone()).or_insert_with(|| Excluded { part_type: p.kind.clone(), quantity: 0, reason });
            e.quantity += 1;
            continue;
        }
        let row = row_of(p, lib);
        let key = row_key(p, &row);
        match index.get(&key) {
            Some(&i) => {
                let first = &row.designators[0];
                bom.rows[i].designators.push(first.clone());
                bom.rows[i].quantity += 1;
                for n in row.notes {
                    if !bom.rows[i].notes.contains(&n) {
                        bom.rows[i].notes.push(n);
                    }
                }
            }
            None => {
                index.insert(key, bom.rows.len());
                bom.rows.push(row);
            }
        }
    }
    bom.excluded = excluded.into_values().collect();
    Ok(bom)
}

/// The BOM of a `.bsc` file on disk: its sheet files are read from its folder.
pub fn from_path(path: &Path) -> Result<Bom, Vec<DiagJson>> {
    let text = crate::fsx::read_text(path).map_err(|m| {
        vec![DiagJson::error("E_FILE", m, "Pass an existing .bsc circuit file.")]
    })?;
    let base = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let shown = path.to_string_lossy().replace('\\', "/");
    let lib = Library::find_default();
    build(&text, base, &shown, lib.as_ref())
}

/// Resolve the sheet `file`s and flatten the hierarchy; a sheet that cannot be read is an error (the BOM would be
/// incomplete), never a silent skip.
pub(crate) fn flatten(mut file: bs_engine::BscFile, base: &Path) -> Result<bs_engine::BscFile, Vec<DiagJson>> {
    let mut d = bs_engine::hier::resolve_sheet_files(&mut file, base, 0);
    if bs_engine::diag::has_errors(&d) {
        return Err(conv(d));
    }
    if !bs_engine::hier::is_hier(&file) {
        return Ok(file);
    }
    let (flat, fd, _) = bs_engine::hier::flatten(&file);
    d.extend(fd);
    if bs_engine::diag::has_errors(&d) {
        return Err(conv(d));
    }
    Ok(flat)
}

pub(crate) fn conv(d: Vec<bs_engine::Diag>) -> Vec<DiagJson> {
    d.into_iter().map(diag_json).collect()
}

/// One engine diagnostic in the CLI's JSON shape (shared with the EasyEDA Pro export).
pub(crate) fn diag_json(x: bs_engine::Diag) -> DiagJson {
    DiagJson {
        severity: match x.severity {
            bs_engine::Severity::Error => "Error".into(),
            bs_engine::Severity::Warning => "Warning".into(),
        },
        code: x.code.to_string(),
        message: x.message,
        fix: x.fix,
        parts: x.parts,
        at: x.at,
        time: x.time,
        apply: x.apply,
    }
}

/// The identity of a row: type, every parameter, part number, manufacturer, package, tolerance and bypass state. A
/// numeric parameter is compared by the number the engine reads (`1k` and `1000` are the same value), every other
/// parameter by its JSON text.
fn row_key(p: &bs_engine::PartDef, row: &BomRow) -> String {
    let mut params = String::new();
    for (k, v) in &p.p {
        params.push_str(k);
        params.push('\u{1e}');
        params.push_str(&canon_param(&p.kind, k, v));
        params.push('\u{1f}');
    }
    let bypass = p.extra.get("bypass").and_then(Value::as_str).unwrap_or("");
    format!("{}\u{1f}{params}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{bypass}", row.part_type, row.part_number, row.manufacturer, row.package, row.tolerance)
}

/// A parameter as the identity of a part: a numeric parameter by the engine's number (one spelling per value: `1`,
/// `1.0` and `"1"` are equal, `-0.0` is `0`), every other value by its JSON text. `tol` is always numeric (percent,
/// docs/DEVICES.md), also where the editor's catalog does not list it as a parameter.
fn canon_param(kind: &str, key: &str, v: &Value) -> String {
    if key == "tol" || crate::doc::param_is_numeric(kind, key) {
        let x = match v {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::String(s) => bs_engine::params::part_value(kind, key, s),
            _ => None,
        };
        if let Some(x) = x.filter(|x| x.is_finite()) {
            let x = if x == 0.0 { 0.0 } else { x };
            return format!("={x:?}");
        }
    }
    format!("{v}")
}

/// The columns of one part that another writer (the EasyEDA Pro export) needs, without the row bookkeeping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartColumns {
    /// The part type, with its variant in parentheses when it has one.
    pub part_type: String,
    /// The value with its unit (module docs), empty for a part with no single value.
    pub value: String,
    pub part_number: String,
    pub manufacturer: String,
    pub package: String,
}

/// The part's type, value, part number, manufacturer and package: the same rules as a BOM row (module docs), shared
/// with the EasyEDA Pro export so a part carries the same data both ways. A part's own MPN is used as written; a model
/// or title only finds a library part, and a model name never becomes the part number.
pub fn columns_of(p: &bs_engine::PartDef, lib: Option<&Library>) -> PartColumns {
    let kind = p.kind.as_str();
    let variant = p.variant.as_deref().unwrap_or("");
    // what the part itself says about the part number, the maker and the package (in `p` and in the top-level keys)
    let explicit_mpn = text_of(&p.p, &p.extra, &["mpn", "partNumber", "part_number"]);
    let model = text_of(&p.p, &p.extra, &["model"]);
    let title = text_of(&p.p, &p.extra, &["title"]);
    let hit = lookup(lib, &[explicit_mpn]).or_else(|| lookup_model(lib, &[model, title]));
    PartColumns {
        part_type: if variant.is_empty() { kind.to_string() } else { format!("{kind} ({variant})") },
        value: value_of(kind, variant, &p.p),
        part_number: explicit_mpn.map(str::to_string).or_else(|| hit.map(|h| h.mpn.clone())).unwrap_or_default(),
        manufacturer: text_of(&p.p, &p.extra, &["manufacturer", "mfr"]).map(str::to_string).or_else(|| hit.map(|h| h.manufacturer.clone())).unwrap_or_default(),
        package: text_of(&p.p, &p.extra, &["package", "footprint"]).map(str::to_string).or_else(|| hit.map(|h| h.package.clone())).unwrap_or_default(),
    }
}

fn row_of(p: &bs_engine::PartDef, lib: Option<&Library>) -> BomRow {
    let c = columns_of(p, lib);
    let mut notes = notes_of(&p.p, &p.extra);
    // nothing to order by: name the model, or say plainly that no part is chosen
    if c.part_number.is_empty() {
        let note = match text_of(&p.p, &p.extra, &["model"]) {
            Some(model) => Some(format!("no part chosen, model {model}")),
            None => match text_of(&p.p, &p.extra, &["title"]) {
                Some(title) => Some(format!("no part chosen, title {title}")),
                None if c.value.is_empty() => Some("no part chosen".to_string()),
                None => None,
            },
        };
        if let Some(n) = note.filter(|n| !notes.contains(n)) {
            notes.push(n);
        }
    }
    BomRow {
        designators: vec![p.id.clone()],
        quantity: 1,
        part_type: c.part_type,
        value: c.value,
        part_number: c.part_number,
        manufacturer: c.manufacturer,
        package: c.package,
        tolerance: tolerance_of(p.kind.as_str(), &p.p),
        notes,
    }
}

fn lookup<'a>(lib: Option<&'a Library>, keys: &[Option<&str>]) -> Option<&'a LibraryPart> {
    let lib = lib?;
    keys.iter().flatten().find_map(|k| lib.find(k))
}

/// The library part a model or title names: an exact match first, else the name with an average-model suffix removed
/// ([`model_keys`]): `LM5116_AVG` and `LM5116_AVG2` name the `LM5116` entry, `TPS40195AVG` the `TPS40195` one.
fn lookup_model<'a>(lib: Option<&'a Library>, names: &[Option<&str>]) -> Option<&'a LibraryPart> {
    if let Some(hit) = lookup(lib, names) {
        return Some(hit);
    }
    let lib = lib?;
    names.iter().flatten().find_map(|n| model_keys(n).iter().skip(1).find_map(|k| lib.find(k)))
}

/// A non-empty string of `p` or the part's top-level keys, in the order the keys are given.
fn text_of<'a>(p: &'a Map<String, Value>, extra: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        for m in [p, extra] {
            if let Some(s) = m.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                return Some(s);
            }
        }
    }
    None
}

/// A numeric parameter the way the engine reads it (`Part::num`): a number, a bool as 0/1, or text parsed with the
/// part's own rules (`4k7` on a resistor).
fn num(kind: &str, p: &Map<String, Value>, key: &str, default: f64) -> f64 {
    match p.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::String(s)) => bs_engine::params::part_value(kind, key, s).filter(|v| v.is_finite()).unwrap_or(default),
        _ => default,
    }
}

/// Is the parameter set (as `Part::has`: an emptied text field is not)?
fn has(p: &Map<String, Value>, key: &str) -> bool {
    matches!(p.get(key), Some(v) if !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))
}

fn eng(v: f64, unit: &str) -> String {
    bs_engine::diag::eng(v, unit)
}

/// The value a part is ordered by, with its unit (module docs).
pub(crate) fn value_of(kind: &str, variant: &str, p: &Map<String, Value>) -> String {
    match kind {
        "res" => eng(num(kind, p, "r", 1000.0), "Ω"),
        "pot" => eng(num(kind, p, "r", 10000.0), "Ω"),
        "cap" => eng(num(kind, p, "c", 1e-6), "F"),
        "ind" => eng(num(kind, p, "l", 1e-3), "H"),
        "fuse" => match variant {
            "thermal" => eng(num(kind, p, "t_open", 98.0), "°C"),
            "thermostat" => format!("{} / {}", eng(num(kind, p, "t_open", 70.0), "°C"), eng(num(kind, p, "t_close", num(kind, p, "t_open", 70.0) - 15.0), "°C")),
            "" => eng(num(kind, p, "itrip", 1.0), "A"),
            _ => {
                let speed = match variant {
                    "veryfast" => " FF",
                    "fast" => " F",
                    "slow" => " T",
                    _ => "",
                };
                format!("{}{speed}", eng(num(kind, p, "irated", 1.0), "A"))
            }
        },
        "battery" => eng(num(kind, p, "v", 3.7), "V"),
        "vref" => eng(num(kind, p, "v", 2.5), "V"),
        "reg" => eng(num(kind, p, "vset", 5.0), "V"),
        "led" => p.get("color").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("red").to_string(),
        "xtal" | "resonator" | "xo" => {
            if has(p, "freq") {
                eng(num(kind, p, "freq", 0.0), "Hz")
            } else {
                String::new()
            }
        }
        "diode" if variant == "zener" || variant.starts_with("tvs") => {
            if has(p, "bv") {
                eng(num(kind, p, "bv", 0.0), "V")
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

/// The tolerance as text: `p.tol` is a percent, written like a datasheet does ("1 %", "0.1 %"), never with an
/// engineering prefix (a 0.1 % part must not read "100 m%").
fn tolerance_of(kind: &str, p: &Map<String, Value>) -> String {
    match p.get("tol") {
        Some(Value::Number(n)) => n.as_f64().map(pct_text).unwrap_or_default(),
        Some(Value::String(s)) => {
            let s = s.trim();
            match bs_engine::params::part_value(kind, "tol", s) {
                Some(v) if v.is_finite() => pct_text(v),
                _ => s.to_string(),
            }
        }
        _ => String::new(),
    }
}

/// A percent as text: "1 %", "0.25 %"; a value too small to print in four decimals keeps its exponent.
fn pct_text(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-4 {
        return format!("{v:.2e} %");
    }
    let s = format!("{v:.4}");
    format!("{} %", s.trim_end_matches('0').trim_end_matches('.'))
}

/// The notes of one part: the bypass state, its own note text, and the vendor model's file. Duplicates are dropped.
fn notes_of(p: &Map<String, Value>, extra: &Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    match extra.get("bypass") {
        Some(Value::String(m)) if m == "open" => push("not fitted, bypass open".into()),
        Some(Value::String(m)) if m == "short" => push("not fitted, bypass short".into()),
        Some(Value::String(m)) => push(format!("not fitted, bypass {m}")),
        Some(v) if !v.is_null() => push(format!("bypass: {v}")),
        _ => {}
    }
    for m in [p, extra] {
        match m.get("note").or_else(|| m.get("notes")) {
            Some(Value::String(s)) => push(s.trim().to_string()),
            Some(Value::Array(a)) => {
                for s in a.iter().filter_map(Value::as_str) {
                    push(s.trim().to_string());
                }
            }
            _ => {}
        }
    }
    if let Some(lib) = text_of(p, extra, &["lib"]) {
        push(format!("vendor model: {lib}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The repository root: `crates/bs-cli` -> `../..`.
    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn shipped_library() -> Library {
        Library::load(&repo().join("parts"))
    }

    fn build_str(text: &str) -> Bom {
        build(text, Path::new("."), "test.bsc", None).unwrap_or_else(|d| panic!("{d:?}"))
    }

    fn doc(parts: &str) -> String {
        format!("{{\"bsc\":1,\"name\":\"t\",\"parts\":[{parts}],\"wires\":[],\"labels\":[],\"probes\":[]}}")
    }

    fn rows(b: &Bom) -> Vec<Value> {
        b.rows.iter().map(row_json).collect()
    }

    /// The exclusion rule in one place: every kind it drops, with the reason the docs list, and a real part kept.
    #[test]
    fn bom_excludes_the_non_real_parts_by_the_written_rule() {
        let cases = [
            ("gnd", "a ground symbol"),
            ("label", "a net label"),
            ("probe", "a probe, an ideal meter"),
            ("net_tie", "a net tie, a drawing aid"),
            ("vdc", "an ideal source used as stimulus"),
            ("vsin", "an ideal source used as stimulus"),
            ("vpulse", "an ideal source used as stimulus"),
            ("vpwl", "an ideal source used as stimulus"),
            ("vfunc", "an ideal source used as stimulus"),
            ("vsquare", "an ideal source used as stimulus"),
            ("idc", "an ideal source used as stimulus"),
            ("isin", "an ideal source used as stimulus"),
            ("ifunc", "an ideal source used as stimulus"),
            ("vcvs", "an ideal controlled source"),
            ("vccs", "an ideal controlled source"),
            ("ccvs", "an ideal controlled source"),
            ("cccs", "an ideal controlled source"),
            ("bsrc", "an ideal controlled source"),
            ("dnet", "an ideal digital network"),
        ];
        for (kind, reason) in cases {
            assert_eq!(not_real(kind), Some(reason), "{kind}");
        }
        for kind in ["res", "cap", "ind", "diode", "led", "nmos", "battery", "conn", "tp", "fiducial", "gate"] {
            assert_eq!(not_real(kind), None, "{kind} is a real part");
        }
        let text = doc(
            r#"{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
               {"id":"C1","type":"cap","pins":[[0,0],[0,4]],"p":{"c":1e-7}},
               {"id":"B1","type":"battery","pins":[[4,0],[4,4]],"p":{"v":3.7}},
               {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
               {"id":"G1","type":"gnd","pins":[[4,4]]},
               {"id":"P1","type":"probe","pins":[[0,0]]},
               {"id":"L1","type":"label","pins":[[0,0]]},
               {"id":"N1","type":"net_tie","pins":[[0,0],[4,0]]}"#,
        );
        let b = build_str(&text);
        assert_eq!(b.parts, 8);
        assert_eq!(b.rows.len(), 3, "{:?}", b.rows);
        assert_eq!(b.rows.iter().map(|r| r.designators[0].as_str()).collect::<Vec<_>>(), ["R1", "C1", "B1"]);
        assert_eq!(b.to_json()["counts"], json!({"parts": 8, "rows": 3, "excluded": 5, "real": 3}));
        let excluded = b.to_json()["excluded"].clone();
        assert_eq!(
            excluded,
            json!([
                {"type": "gnd", "quantity": 1, "reason": "a ground symbol"},
                {"type": "label", "quantity": 1, "reason": "a net label"},
                {"type": "net_tie", "quantity": 1, "reason": "a net tie, a drawing aid"},
                {"type": "probe", "quantity": 1, "reason": "a probe, an ideal meter"},
                {"type": "vdc", "quantity": 1, "reason": "an ideal source used as stimulus"}
            ]),
            "grouped by type, in type-name order"
        );
    }

    /// Same type, variant, parameters, part number, manufacturer, package, tolerance and bypass state: one row, every
    /// designator in it. A different value, tolerance or bypass state is its own row.
    #[test]
    fn bom_groups_identical_parts_and_keeps_different_ones_apart() {
        let text = doc(
            r#"{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
               {"id":"R2","type":"res","pins":[[4,0],[8,0]],"p":{"r":"1k"}},
               {"id":"R3","type":"res","pins":[[8,0],[12,0]],"p":{"r":2000}},
               {"id":"R4","type":"res","pins":[[12,0],[16,0]],"p":{"r":1000,"tol":1}},
               {"id":"R6","type":"res","pins":[[20,0],[24,0]],"p":{"r":1000,"tol":"1%"}},
               {"id":"R5","type":"res","pins":[[16,0],[20,0]],"p":{"r":1000},"bypass":"open"},
               {"id":"C1","type":"cap","pins":[[0,4],[4,4]],"p":{"c":1e-7}},
               {"id":"C2","type":"cap","pins":[[4,4],[8,4]],"p":{"c":1e-7}}"#,
        );
        let b = build_str(&text);
        assert_eq!(b.rows.len(), 5, "{:?}", b.rows);
        assert_eq!(b.rows[0].designators, ["R1", "R2"], "1k text and 1000 are the same value");
        assert_eq!(b.rows[0].quantity, 2);
        assert_eq!(b.rows[0].value, "1 kΩ");
        assert_eq!(b.rows[1].value, "2 kΩ");
        assert_eq!(b.rows[2].designators, ["R4", "R6"], "tol 1 and 1% are the same tolerance");
        assert_eq!(b.rows[2].tolerance, "1 %");
        assert_eq!(b.rows[3].designators, ["R5"]);
        assert_eq!(b.rows[3].notes, ["not fitted, bypass open"], "a bypassed part stays in the BOM");
        assert_eq!(b.rows[4].designators, ["C1", "C2"]);
        assert_eq!(b.rows[4].value, "100 nF");
    }

    /// A tolerance is a percent as a datasheet writes it: a 0.1 % part must not read "100 m%".
    #[test]
    fn bom_tolerance_is_written_as_a_percent() {
        assert_eq!(pct_text(1.0), "1 %");
        assert_eq!(pct_text(0.1), "0.1 %");
        assert_eq!(pct_text(0.25), "0.25 %");
        assert_eq!(pct_text(5.0), "5 %");
        assert_eq!(pct_text(1e-6), "1.00e-6 %");
        let text = doc(r#"{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000,"tol":0.1}},
                         {"id":"C1","type":"cap","pins":[[0,4],[4,4]],"p":{"c":1e-7,"tol":"2.5"}}"#);
        let rows = rows(&build_str(&text));
        assert_eq!(rows[0]["tolerance"], json!("0.1 %"), "a number");
        assert_eq!(rows[1]["tolerance"], json!("2.5 %"), "text");
    }

    /// `bspice bom --format csv`: exactly the documented header and rows; a list of designators is quoted.
    #[test]
    fn bom_csv_has_the_documented_shape() {
        let text = doc(
            r#"{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":4700,"tol":1,"mpn":"RC0603FR-074K7L","manufacturer":"Yageo","package":"0603"}},
               {"id":"R2","type":"res","pins":[[4,0],[8,0]],"p":{"r":4700,"tol":1,"mpn":"RC0603FR-074K7L","manufacturer":"Yageo","package":"0603"}},
               {"id":"C1","type":"cap","pins":[[0,4],[4,4]],"p":{"c":1e-6}},
               {"id":"G1","type":"gnd","pins":[[8,4]]}"#,
        );
        let b = build_str(&text);
        assert_eq!(
            b.to_csv(),
            "designators,quantity,type,value,partNumber,manufacturer,package,tolerance,notes\n\
             \"R1, R2\",2,res,4.7 kΩ,RC0603FR-074K7L,Yageo,0603,1 %,\n\
             C1,1,cap,1 µF,,,,,\n"
        );
    }

    /// The shipped part library gives a part its manufacturer, package and canonical MPN: `p.model` (the MPN a placed
    /// `.bspart` carries, or a vendor model's name) is matched against the MPNs and aliases, case-insensitively. A model
    /// that names no library part is never a part number: it goes in the notes and the row says no part is chosen.
    #[test]
    fn bom_reads_the_part_library_for_part_number_manufacturer_and_package() {
        let text = doc(
            r#"{"id":"U1","type":"reg","variant":"ldo","pins":[[0,0],[0,4],[4,0]],"p":{"model":"uc3843"}},
               {"id":"D1","type":"diode","variant":"schottky","pins":[[0,4],[4,4]],"p":{"model":"UC3843BN"}},
               {"id":"R1","type":"res","pins":[[4,0],[4,4]],"p":{"r":1000,"model":"no-such-part"}}"#,
        );
        let lib = shipped_library();
        let b = build(&text, Path::new("."), "test.bsc", Some(&lib)).unwrap();
        let rows = rows(&b);
        assert_eq!(rows[0]["partNumber"], json!("UC3843"), "the library's canonical MPN");
        assert_eq!(rows[0]["manufacturer"], json!("Texas Instruments"));
        assert_eq!(rows[0]["package"], json!("PDIP-8"));
        assert_eq!(rows[1]["partNumber"], json!("UC3843"), "an alias finds the same library part");
        assert_eq!(rows[2]["partNumber"], json!(""), "a model name is not a part number");
        assert_eq!(rows[2]["manufacturer"], json!(""));
        assert_eq!(rows[2]["package"], json!(""));
        assert_eq!(rows[2]["notes"], json!(["no part chosen, model no-such-part"]), "the model is named in the notes");
    }

    /// A vendor model's `.subckt` name often carries the model flavour: the orderable part is the name without it.
    /// `LM5116_AVG`, `LM5116_AVG2` and the glued `TPS40195AVG` / `TPS40210Avg` give the bare part; a name with no such
    /// marker, or one that leaves nothing (`AVG`), is not stripped.
    #[test]
    fn bom_resolves_average_model_suffixes_to_the_orderable_part() {
        assert_eq!(strip_avg_suffix("lm5116_avg").as_deref(), Some("lm5116"));
        assert_eq!(strip_avg_suffix("lm5116_avg2").as_deref(), Some("lm5116"), "a numbered average model");
        assert_eq!(strip_avg_suffix("tps40195avg").as_deref(), Some("tps40195"), "the marker glued to the name");
        assert_eq!(strip_avg_suffix("tps40210avg").as_deref(), Some("tps40210"));
        assert_eq!(strip_avg_suffix("lm5116"), None);
        assert_eq!(strip_avg_suffix("avg"), None, "nothing to order");
        assert_eq!(model_keys("LM5116_AVG"), ["lm5116_avg", "lm5116"], "the name itself, then the part behind it");
        assert_eq!(model_keys(" SFH615A_4 "), ["sfh615a_4"], "a model suffix that is not an average model stays");

        let lib = Library {
            parts: vec![
                LibraryPart { mpn: "LM5116".into(), manufacturer: "Texas Instruments".into(), package: "HTSSOP-20".into(), keys: vec!["lm5116".into()] },
                LibraryPart { mpn: "UC3843".into(), manufacturer: "Texas Instruments".into(), package: "PDIP-8".into(), keys: vec!["uc3843".into()] },
            ],
        };
        for model in ["LM5116_AVG", "LM5116_AVG2", "lm5116_avg"] {
            let p = bs_engine::circuit::parse_file(&doc(&format!(
                r#"{{"id":"U1","type":"subckt","pins":[[0,0],[0,4]],"p":{{"model":"{model}"}}}}"#
            )))
            .unwrap()
            .parts
            .remove(0);
            let c = columns_of(&p, Some(&lib));
            assert_eq!((c.part_number.as_str(), c.manufacturer.as_str(), c.package.as_str()), ("LM5116", "Texas Instruments", "HTSSOP-20"), "{model}");
        }
        // an explicit MPN is used as written and is not suffix-stripped; a model that matches nothing never becomes one
        let p = bs_engine::circuit::parse_file(&doc(
            r#"{"id":"U1","type":"subckt","pins":[[0,0],[0,4]],"p":{"mpn":"LM5116_AVG","model":"LM5116_AVG"}}"#,
        ))
        .unwrap()
        .parts
        .remove(0);
        assert_eq!(columns_of(&p, Some(&lib)).part_number, "LM5116_AVG", "the part's own MPN is kept");
        let p = bs_engine::circuit::parse_file(&doc(
            r#"{"id":"U1","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"SFH615A_4"}}"#,
        ))
        .unwrap()
        .parts
        .remove(0);
        let c = columns_of(&p, Some(&lib));
        assert_eq!((c.part_number.as_str(), c.manufacturer.as_str()), ("", ""), "no orderable part: no part name");
    }

    /// A part is never left without a word about a missing part: a model that names no library part is named in the
    /// notes, and a row with no value and no part number says no part is chosen. A passive ordered by its value says
    /// nothing (its value is the part).
    #[test]
    fn bom_says_when_no_part_is_chosen() {
        let text = doc(
            r#"{"id":"U1","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"SFH615A_4","lib":"microcap-12/On_Semi.lib"}},
               {"id":"M2","type":"nmos","variant":"power","pins":[[0,4],[4,4],[4,0]],"p":{"vto":3,"kp":8}},
               {"id":"R1","type":"res","pins":[[4,0],[8,0]],"p":{"r":1000}},
               {"id":"X1","type":"subckt","pins":[[8,0],[8,4]],"p":{"mpn":"LM5116_AVG"}}"#,
        );
        let lib = shipped_library();
        let b = build(&text, Path::new("."), "test.bsc", Some(&lib)).unwrap();
        let rows = rows(&b);
        assert_eq!(rows[0]["partNumber"], json!(""), "an unknown vendor model is not a part number");
        assert_eq!(rows[0]["notes"], json!(["vendor model: microcap-12/On_Semi.lib", "no part chosen, model SFH615A_4"]));
        assert_eq!(rows[1]["notes"], json!(["no part chosen"]), "no value and no part");
        assert_eq!(rows[2]["notes"], json!([]), "the value orders the part");
        assert_eq!(rows[3]["partNumber"], json!("LM5116_AVG"), "a part's own MPN is used as written, never suffix-stripped");
        assert_eq!(rows[3]["manufacturer"], json!(""), "and it is not silently matched to a library part");
    }

    /// A sheet instance is flattened with its designators: equal parts of two sheets are one row listing `S1/...` and
    /// `S2/...`, and a sheet file given by `file` is read from the circuit's folder.
    #[test]
    fn bom_flattens_sheets_with_their_designators() {
        let dir = std::env::temp_dir().join(format!("bs-bom-sheets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("child.bsc"),
            r#"{"bsc":1,"name":"child","parts":[
                {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
                {"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{"c":1e-7}},
                {"id":"G1","type":"gnd","pins":[[4,4]]}],"wires":[],"labels":[]}"#,
        )
        .unwrap();
        let text = r#"{"bsc":1,"name":"root","parts":[
            {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
            {"id":"G1","type":"gnd","pins":[[4,4]]}],"wires":[],"labels":[],
            "sheets":[
             {"id":"S1","name":"one","file":"child.bsc","at":[20,0],"size":[10,10],"pins":[]},
             {"id":"S2","name":"two","file":"child.bsc","at":[40,0],"size":[10,10],"pins":[]}]}"#;
        let b = build(text, &dir, "root.bsc", None).unwrap_or_else(|d| panic!("{d:?}"));
        let rows = rows(&b);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0]["designators"], json!(["R1", "S1/R1", "S2/R1"]), "the root part and both sheet instances");
        assert_eq!(rows[0]["quantity"], json!(3));
        assert_eq!(rows[1]["designators"], json!(["S1/C1", "S2/C1"]), "a part only the sheets have lists its two instances");
        assert_eq!(b.to_json()["counts"], json!({"parts": 8, "rows": 2, "excluded": 3, "real": 5}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sheet file that cannot be read is a diagnostic and no BOM (an incomplete BOM would be worse than none).
    #[test]
    fn bom_refuses_a_missing_sheet_file() {
        let text = r#"{"bsc":1,"name":"root","parts":[],"wires":[],"labels":[],
            "sheets":[{"id":"S1","name":"gone","file":"gone.bsc","at":[20,0],"size":[10,10],"pins":[]}]}"#;
        let d = build(text, Path::new("."), "root.bsc", None).unwrap_err();
        assert!(d.iter().any(|x| x.is_error() && x.message.contains("gone.bsc")), "{d:?}");
    }

    /// A real example with a vendor (library) part: the exact rows, with the library's maker and package on the chip.
    #[test]
    fn bom_example_with_a_library_part_has_the_exact_rows() {
        let path = repo().join("examples/vendor-chip-regulators/boost-uc3843-12v-24v-current-limit.bsc");
        let text = crate::fsx::read_text(&path).unwrap();
        let lib = shipped_library();
        let b = build(&text, path.parent().unwrap(), "boost-uc3843-12v-24v-current-limit.bsc", Some(&lib)).unwrap();
        assert_eq!(
            b.to_json()["rows"],
            json!([
                {"designators": ["CIN"], "quantity": 1, "type": "cap", "value": "100 µF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["L1"], "quantity": 1, "type": "ind", "value": "100 µH", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["M1"], "quantity": 1, "type": "nmos (power)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["RG"], "quantity": 1, "type": "res", "value": "10 Ω", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RGS", "R2", "RT"], "quantity": 3, "type": "res", "value": "10 kΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RCS"], "quantity": 1, "type": "res", "value": "330 mΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["D1"], "quantity": 1, "type": "diode", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["CO"], "quantity": 1, "type": "cap", "value": "220 µF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RL"], "quantity": 1, "type": "res", "value": "24 Ω", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["R1"], "quantity": 1, "type": "res", "value": "86.6 kΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["U1"], "quantity": 1, "type": "subckt", "value": "", "partNumber": "UC3843", "manufacturer": "Texas Instruments", "package": "PDIP-8", "tolerance": "", "notes": ["vendor model: bordodynov/lib/lib/sub/UC3843.sub"]},
                {"designators": ["CT"], "quantity": 1, "type": "cap", "value": "1.5 nF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["CR"], "quantity": 1, "type": "cap", "value": "100 nF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RCP"], "quantity": 1, "type": "res", "value": "47 kΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["CCP"], "quantity": 1, "type": "cap", "value": "2.2 nF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["CHF"], "quantity": 1, "type": "cap", "value": "100 pF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RSL"], "quantity": 1, "type": "res", "value": "4.7 kΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["CSL"], "quantity": 1, "type": "cap", "value": "1 nF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["RF"], "quantity": 1, "type": "res", "value": "1 kΩ", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["CF"], "quantity": 1, "type": "cap", "value": "220 pF", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []}
            ])
        );
        assert_eq!(b.to_json()["counts"], json!({"parts": 33, "rows": 20, "excluded": 11, "real": 22}));
        assert_eq!(b.to_json()["excluded"], json!([
            {"type": "gnd", "quantity": 10, "reason": "a ground symbol"},
            {"type": "vdc", "quantity": 1, "reason": "an ideal source used as stimulus"}
        ]));
    }

    /// A real example with sheets: every sheet instance's parts are in the rows under their instance designator.
    #[test]
    fn bom_example_with_sheets_has_the_exact_rows() {
        let path = repo().join("examples/combinational-logic/alu-slice-1bit.bsc");
        let text = crate::fsx::read_text(&path).unwrap();
        let b = build(&text, path.parent().unwrap(), "alu-slice-1bit.bsc", None).unwrap();
        assert_eq!(
            b.to_json()["rows"],
            json!([
                {"designators": ["S1/GA", "S1/FA1", "S1/FA2"], "quantity": 3, "type": "gate (and2)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S1/GO", "S1/FO1"], "quantity": 2, "type": "gate (or2)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S1/GX", "S1/FX1", "S1/FX2"], "quantity": 3, "type": "gate (xor2)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S1/RDC", "S2/RDF"], "quantity": 2, "type": "res", "value": "330 Ω", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["S1/DC"], "quantity": 1, "type": "led", "value": "red", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []},
                {"designators": ["S2/N0", "S2/N1"], "quantity": 2, "type": "gate (inv)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S2/M0", "S2/M1", "S2/M2", "S2/M3"], "quantity": 4, "type": "gate (and3)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S2/OF"], "quantity": 1, "type": "gate (or4)", "value": "", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": ["no part chosen"]},
                {"designators": ["S2/DF"], "quantity": 1, "type": "led", "value": "green", "partNumber": "", "manufacturer": "", "package": "", "tolerance": "", "notes": []}
            ])
        );
        assert_eq!(b.to_json()["counts"], json!({"parts": 31, "rows": 9, "excluded": 12, "real": 19}));
        assert_eq!(
            b.to_json()["excluded"],
            json!([
                {"type": "gnd", "quantity": 7, "reason": "a ground symbol"},
                {"type": "vsquare", "quantity": 5, "reason": "an ideal source used as stimulus"}
            ])
        );
    }
}
