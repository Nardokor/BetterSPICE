//! Accurate-mode decks: our circuit exported for ngspice with every part that carries a vendor
//! model replaced by the vendor definition (extracted with its dependencies) and an instance on the
//! part's nets in the model's pin order.
//!
//! Part contract (`.bsc` part `p`):
//! - `model`: the vendor `.subckt` or `.model` name,
//! - `lib`: the model file (absolute, or relative to `base_dir`), or `modelId`: a catalog id
//!   (`ui/public/catalog`), resolved to the file and name,
//! - `modelLine` (optional): line of the definition in the file (the catalog entry's), for files that define the
//!   name more than once,
//! - `pinmap` (optional): `pinmap[k]` = index of the subcircuit pin our pin k connects to (as in
//!   `model-params` fits); default identity. Subcircuit pins not reached by the map are tied to
//!   ground through 1 GΩ (with a warning).
//!
//! Discrete parts (diode, npn, nmos, ...) whose vendor model is a `.model` card keep their own
//! SPICE element (`D`, `Q`, `M`, `J`) with the vendor card instead of the exported default card.

use crate::catalog::{default_search_dirs, Catalog};
use crate::parse::{DefRef, Library};
use bs_engine::{Circuit, Diag};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Code of the note an ngspice run gives once when it holds loss-model parts.
pub const W_LOSS_IDEAL: &str = "W_LOSS_IDEAL";

/// The size a part sets on the instance line of its `.model` card: W, L and the junction geometry of a MOSFET, AREA of a diode, bipolar or
/// JFET, and M (parts in parallel). Only what the part itself holds, in SI units. It wins over the same value in the card, as in SPICE.
/// A VDMOS knows no W and L. Its `m`, like a diode's, is the grading coefficient of the junction and never the multiplier.
pub(crate) fn instance_size(p: &bs_engine::Part, prefix: char, vdmos: bool) -> Vec<(&'static str, f64)> {
    let vdmos = vdmos || bs_engine::devices::semi::is_vdmos(p);
    let get = |k: &str| Some(p.num(k, f64::NAN)).filter(|v| v.is_finite());
    let mut out = Vec::new();
    let mut put = |name, v: Option<f64>, zero_ok: bool| out.extend(v.filter(|v| *v > 0.0 || (zero_ok && *v == 0.0)).map(|v| (name, v)));
    if prefix == 'M' && !vdmos {
        put("L", get("l"), false);
        put("W", get("w"), false);
        for (name, k) in [("AD", "ad"), ("AS", "as"), ("PD", "pd"), ("PS", "ps"), ("NRD", "nrd"), ("NRS", "nrs")] {
            put(name, get(k), true);
        }
        put("M", get("mult").or_else(|| get("m")), false);
    } else {
        if prefix != 'M' {
            put("AREA", get("area"), false);
        }
        put("M", get("mult"), false);
    }
    out
}

/// The type of `.model name` in a deck, upper case.
fn model_type(lines: &[String], name: &str) -> Option<String> {
    lines.iter().find_map(|l| {
        let mut w = l.split(|c: char| c.is_whitespace() || c == '(').filter(|x| !x.is_empty());
        (w.next()?.eq_ignore_ascii_case(".model") && w.next()?.eq_ignore_ascii_case(name)).then(|| w.next().map(str::to_ascii_uppercase))?
    })
}

/// Is pin `k` of a subcircuit the case of a thermal model (volts = degC)? Left open by the symbol, it is held at 25 degC. A junction pin `Tj` is
/// an output and stays open, but a bare transistor (`d g s Tj`) has no case of its own: its junction is held.
pub(crate) fn held_at_25(pins: &[String], k: usize) -> bool {
    let case = |p: &String| matches!(p.to_ascii_lowercase().as_str(), "tcase" | "tc" | "t_case" | "tamb" | "ta" | "ttop" | "tbottom" | "tsolder_joint" | "tpad");
    pins.get(k).is_some_and(|p| case(p) || (p.eq_ignore_ascii_case("tj") && pins.len() == 4 && !pins.iter().any(case)))
}

/// Does this part run its vendor model? A part with its loss model on is an ideal switch, whatever model it carries.
pub fn has_vendor_model(p: &bs_engine::Part) -> bool {
    carries_vendor_model(p) && !bs_engine::devices::loss::wants(p)
}

/// Does this part name a vendor model, in use or not?
fn carries_vendor_model(p: &bs_engine::Part) -> bool {
    // a part that carries its own definition (p.modelText: an imported model or netlist) needs no file - for every
    // kind, not only `subckt`: that is what makes a discrete part imported from a maker's file run in Simulate
    p.p.get("model").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false) && (p.p.contains_key("lib") || p.p.contains_key("modelId") || edited_text(p).is_some())
        || p.p.get("modelId").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false)
}

/// True when Simulate must use the accurate path: a part has a vendor model, or is an
/// accurate-only kind (`subckt`).
pub fn needs_accurate(c: &Circuit) -> bool {
    c.parts.iter().any(|p| has_vendor_model(p) || p.kind == "subckt")
}

fn err(msg: String, fix: &str, part: &str) -> Diag {
    Diag::error(bs_engine::codes::E_MODEL, msg, fix).with_parts([part.to_string()])
}

fn warn(msg: String, fix: &str, part: &str) -> Diag {
    Diag::warning(bs_engine::codes::E_MODEL, msg, fix).with_parts([part.to_string()])
}

/// Resolve `(file, model name)` of a part (also used by the PSpice path, `crate::pspice`).
pub(crate) fn resolve_part(p: &bs_engine::Part, base_dir: &Path, cat: &mut Option<Option<Catalog>>) -> Result<(PathBuf, String), Diag> {
    resolve(p, base_dir, cat)
}

/// The vendor parts whose own model file (`p.lib`, written by hand or picked from disk) is not on this computer, as
/// E_MODEL errors that name the file and where it was looked for. Parts from the Model library (`libSource`, `modelId`)
/// are left out: on a computer without the library they run with their fitted models. Used by validate (it only
/// warned "runs in Simulate", D05) and before an accurate run, which otherwise prepared and retried a whole board first.
pub fn missing_model_files(c: &Circuit, base_dir: &Path) -> Vec<Diag> {
    let mut cat: Option<Option<Catalog>> = None;
    let mut out = Vec::new();
    for p in &c.parts {
        if !early_missing_check(p) {
            continue;
        }
        let model = p.p.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Err(d) = resolve_vendor(p, base_dir, &mut cat, model) {
            if file_missing(&d) {
                out.push(d.with_at(p.pins.first().copied()));
            }
        }
    }
    out
}

/// A resolve error that says the model file itself is not there, or is not read (`local.rs`).
fn file_missing(d: &Diag) -> bool {
    d.message.contains("was not found") || d.message.ends_with("is not on this computer. It is not read.")
}

/// The file-based vendor parts [`missing_model_files`] checks: their own model file has to be on this computer before
/// the deck is built. Parts from the Model library (`libSource`, `modelId`) are left out: on a computer without the
/// library they run with their fitted models; a part that runs an edited copy has no vendor file to look for.
fn early_missing_check(p: &bs_engine::Part) -> bool {
    has_vendor_model(p)
        && edited_text(p).is_none()
        && !p.p.contains_key("libSource")
        && p.p.get("lib").is_some_and(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
}

/// One resolve pass over a circuit's parts: `Some(Ok((file, model)))` for a part with a vendor model, `Some(Err(..))` for
/// its resolve error, `None` for the others. Parts that share a `lib` / `modelId` share one resolve: a board's 2 000
/// instances of one library were 2 000 catalog lookups and file searches. A part that runs an edited copy is not cached
/// (its temporary file is named after the part).
pub(crate) type ResolvedVendor = Vec<Option<Result<(PathBuf, String), Diag>>>;

pub(crate) fn resolve_vendor_parts(c: &Circuit, base_dir: &Path) -> ResolvedVendor {
    let mut cat: Option<Option<Catalog>> = None;
    let mut cache: std::collections::HashMap<String, (PathBuf, String)> = std::collections::HashMap::new();
    c.parts
        .iter()
        .map(|p| {
            if !has_vendor_model(p) {
                return None;
            }
            Some(resolve_cached(p, base_dir, &mut cat, &mut cache))
        })
        .collect()
}

/// [`resolve`] with a result cache for the parts that do not run an edited copy.
fn resolve_cached(p: &bs_engine::Part, base_dir: &Path, cat: &mut Option<Option<Catalog>>, cache: &mut std::collections::HashMap<String, (PathBuf, String)>) -> Result<(PathBuf, String), Diag> {
    if edited_text(p).is_some() {
        return resolve(p, base_dir, cat);
    }
    let field = |k: &str| p.p.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let key = format!("{}\u{1}{}\u{1}{}\u{1}{}", field("lib"), field("libSource"), field("modelId"), field("model"));
    if let Some((f, m)) = cache.get(&key) {
        return Ok((f.clone(), m.clone()));
    }
    let got = resolve(p, base_dir, cat)?;
    cache.insert(key, got.clone());
    Ok(got)
}

/// The entries of [`missing_model_files`], taken from the resolve pass already done for this run (no second pass).
fn missing_model_files_from(c: &Circuit, resolved: &ResolvedVendor) -> Vec<Diag> {
    let mut out = Vec::new();
    for (i, p) in c.parts.iter().enumerate() {
        if !early_missing_check(p) {
            continue;
        }
        if let Some(Err(d)) = &resolved[i] {
            if file_missing(d) {
                out.push(d.clone().with_at(p.pins.first().copied()));
            }
        }
    }
    out
}

/// Resolve `(file, model name)` of a part.
fn resolve(p: &bs_engine::Part, base_dir: &Path, cat: &mut Option<Option<Catalog>>) -> Result<(PathBuf, String), Diag> {
    let model = p.p.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
    // "Edit a copy of this model": the text the user changed is kept in the circuit (p.modelText) and Simulate runs it
    // instead of the vendor file, which stays untouched
    if let Some(text) = edited_text(p) {
        return edited_file(p, text, &model);
    }
    resolve_vendor(p, base_dir, cat, model)
}

/// The edited copy of a part's model (`p.modelText`), when it has one.
pub fn edited_text(p: &bs_engine::Part) -> Option<&str> {
    p.p.get("modelText").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty())
}

/// The copy written to a file ngspice and the library parser can read: the name carries a hash of the text, so the same
/// text is written once and an edit is a new file.
fn edited_file(p: &bs_engine::Part, text: &str, model: &str) -> Result<(PathBuf, String), Diag> {
    if model.is_empty() {
        return Err(err(format!("{}: p.modelText is set but p.model (the .subckt / .model name) is empty.", p.id), "Set the model name.", &p.id));
    }
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let id: String = p.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let dir = std::env::temp_dir().join("bspice-edited-models");
    let path = dir.join(format!("{id}-{h:016x}.lib"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, text)).map_err(|e| {
            err(format!("{}: the edited copy of {model} could not be written to {}: {e}.", p.id, path.display()), "Free some space or check the temporary folder. Or go back to the vendor model (Assign model).", &p.id)
        })?;
    }
    Ok((path, model.to_string()))
}

/// The vendor definition of a part's model with everything it needs, as the text "Edit a copy" starts from (nothing is
/// converted: this is the vendor's own text). `Ok((model name, text))`.
pub fn model_text_json(json: &str, part_id: &str, base_dir: &Path) -> Result<(String, String), Vec<Diag>> {
    // parsed, not checked: reading a model's text is not a run, so a circuit that cannot run yet (no ground, a part
    // not wired) still gives the copy to edit
    let c = bs_engine::parse(json)?;
    let Some(p) = c.parts.iter().find(|p| p.id == part_id) else {
        return Err(vec![err(format!("There is no part {part_id}."), "Select a part with a vendor model.", part_id)]);
    };
    if !carries_vendor_model(p) {
        return Err(vec![err(format!("{part_id} has no vendor model."), "Assign a model first (Assign model…).", part_id)]);
    }
    let mut cat: Option<Option<Catalog>> = None;
    // the vendor file, not an earlier copy
    let model = p.p.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (path, model) = resolve_vendor(p, base_dir, &mut cat, model).map_err(|d| vec![d])?;
    let mut lib = Library::with_search(default_search_dirs());
    lib.load_file(&path);
    let fid = lib.file_index(&path).unwrap_or(0);
    let at_line = p.p.get("modelLine").and_then(|v| v.as_u64()).and_then(|ln| lib.at_line(fid, ln as usize)).filter(|d| match *d {
        DefRef::Subckt(i) => lib.subckts[i].name.eq_ignore_ascii_case(&model),
        DefRef::Model(i) => lib.models[i].name.eq_ignore_ascii_case(&model),
    });
    let def = at_line.or_else(|| lib.find_subckt(&model, Some(fid)).map(DefRef::Subckt)).or_else(|| lib.find_model(&model, Some(fid)).map(DefRef::Model));
    let Some(def) = def else {
        return Err(vec![err(format!("{part_id}: no .subckt or .model named {model} in {}.", path.display()), "Check the model name.", part_id)]);
    };
    if let Some((line, m)) = &lib.files[fid].encrypted {
        return Err(vec![err(format!("{part_id}: {model} is encrypted ({m}, {}:{line}). There is no text to edit.", path.display()), "Pick an unencrypted model of the same part.", part_id)]);
    }
    let deck = crate::deck::closure_full(&mut lib, def);
    let mut text = format!("* Copy of {model} from {}: edit the values you want to change. The vendor file is not touched.{nl}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), nl = "\n");
    for l in &deck.lines {
        text.push_str(l);
        text.push('\n');
    }
    Ok((model, text))
}

fn resolve_vendor(p: &bs_engine::Part, base_dir: &Path, cat: &mut Option<Option<Catalog>>, model: String) -> Result<(PathBuf, String), Diag> {
    if let Some(lib) = p.p.get("lib").and_then(|v| v.as_str()) {
        // p.lib from the model library is relative to its catalog source root (`sub/LT1117.lib` in the LTspice
        // library, `gh-.../x.lib` in library/raw); a hand-written one is relative to the circuit file
        let rel = Path::new(lib);
        // a name that leads to another computer is read only when a model folder of the user lies there
        let here = |d: &Path| crate::local::resolve(d, lib).is_some();
        if !here(base_dir) && !cat.get_or_insert_with(|| Catalog::find_default().and_then(|d| Catalog::open(&d).ok())).as_ref().is_some_and(|c| c.roots.values().any(|r| here(r))) {
            return Err(err(format!("{}: model file {lib} is not on this computer. It is not read.", p.id), "Copy the file next to the circuit and set p.lib to it.", &p.id));
        }
        let mut tried: Vec<PathBuf> = Vec::new();
        if rel.is_absolute() {
            tried.push(rel.to_path_buf());
        } else {
            let c = cat.get_or_insert_with(|| Catalog::find_default().and_then(|d| Catalog::open(&d).ok()));
            if let (Some(c), Some(src)) = (c.as_ref(), p.p.get("libSource").and_then(|v| v.as_str())) {
                if let Some(r) = c.roots.get(src).filter(|r| here(r)) {
                    tried.push(r.join(rel));
                }
            }
            if here(base_dir) {
                tried.push(base_dir.join(rel));
            }
            if let Some(c) = c.as_ref() {
                for r in c.roots.values().filter(|r| here(r)) {
                    tried.push(r.join(rel));
                }
            }
            if let Some(la) = std::env::var_os("LOCALAPPDATA") {
                tried.push(PathBuf::from(la).join("LTspice").join("lib").join(rel));
            }
            if let Some(name) = rel.file_name() {
                for d in crate::catalog::default_search_dirs() {
                    tried.push(d.join(name));
                }
            }
        }
        let Some(path) = tried.iter().find(|q| q.is_file()).cloned() else {
            let list: Vec<String> = tried.iter().take(6).map(|q| q.display().to_string()).collect();
            // a model placed from the library (libSource) on a computer without the Model library package
            let no_library = p.p.get("libSource").is_some() && cat.as_ref().is_some_and(|c| c.is_none());
            return Err(err(
                if no_library {
                    format!("{}: model file {lib} (p.lib) comes from the BetterSPICE Model library, which is not installed on this computer. Looked in: {}.", p.id, list.join("; "))
                } else {
                    format!("{}: model file {lib} (p.lib) was not found. Looked in: {}.", p.id, list.join(", "))
                },
                if no_library {
                    "Install the BetterSPICE Model library (BetterSPICE-Model-Library setup on Windows, install-model-library.sh on Linux) and restart BetterSPICE. Or set p.lib to the full path of the .lib file."
                } else {
                    "Pick the model again from the library (Assign model), or set p.lib to the full path of the .lib file."
                },
                &p.id,
            ));
        };
        if model.is_empty() {
            return Err(err(format!("{}: p.lib is set but p.model (the .subckt / .model name) is empty.", p.id), "Set the model name.", &p.id));
        }
        return Ok((path, model));
    }
    let id = p.p.get("modelId").and_then(|v| v.as_str()).unwrap_or("");
    let c = cat.get_or_insert_with(|| Catalog::find_default().and_then(|d| Catalog::open(&d).ok()));
    let Some(c) = c.as_ref() else {
        return Err(err(
            format!("{}: the vendor model library is not installed with this copy of BetterSPICE: modelId {id} needs the model catalog (ui/public/catalog) and the vendor model files, and neither was found.", p.id),
            "Install the BetterSPICE Model library (BetterSPICE-Model-Library setup on Windows, install-model-library.sh on Linux), or point p.lib at the model file (Assign model, or download the .lib from the maker).",
            &p.id,
        ));
    };
    // an id the model audit dropped as a duplicate resolves to its keeper (aliases.json); the keeper's own definition
    // name is used then, since the old p.model may be spelled differently in the keeper's file
    if let Some((e, via_alias)) = c.find_id(id) {
        if let Some(path) = c.path_of(&e) {
            // the catalog lists every model it indexed, but the files are not installed everywhere (the
            // installer ships no vendor libraries): say so instead of an ngspice "cannot open" later
            if !path.is_file() {
                return Err(err(
                    format!("{}: the vendor model file for {} is not installed on this computer (expected at {}).", p.id, e.mpn, path.display()),
                    "Vendor model files come with the separate BetterSPICE Model library package: install it (or reinstall it if this file is missing), or download the model from the maker and set p.lib to it (Assign model).",
                    &p.id,
                ));
            }
            return Ok((path, if model.is_empty() || via_alias { e.mpn.clone() } else { model }));
        }
    }
    // an id the audit retired (or whose duplicate keeper it retired): say so, with the reason, instead of "not found"
    if let Some((r, via_alias)) = c.retired_of(id) {
        let alias = if via_alias { format!(" (modelId {id} is a duplicate of {}, which was retired)", r.id) } else { String::new() };
        return Err(err(
            format!("{}: retired: {}{alias}", p.id, r.sentence()),
            "Pick another model in Assign model: the reason above is why this one does not run. (A source checkout lists every retired entry and what was tried in library/broken/index.csv. This install does not carry that file.)",
            &p.id,
        ));
    }
    Err(err(format!("{}: modelId {id} is not in the model catalog.", p.id), "Pick the model again in Assign model.", &p.id))
}

/// Netlist for ngspice (no analysis cards, no `.end`) plus warnings. Errors when a vendor model
/// cannot be found or is encrypted.
pub fn prepare_accurate(c: &Circuit, base_dir: &Path) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    prepare_accurate_ac(c, base_dir, None)
}

/// Like [`prepare_accurate`], with `AC 1` on the source `ac_source` (for `.ac`).
pub fn prepare_accurate_ac(c: &Circuit, base_dir: &Path, ac_source: Option<&str>) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    prepare_inner(c, base_dir, ac_source, false)
}

/// `converted`: emit the converter's ngspice-native text of every vendor definition instead of the raw vendor text.
/// Models whose raw text ngspice rejects (status `converted` in model-status, 36 k catalog entries: LTspice `Rser=` on
/// inductors, PSpice `TABLE`, ...) only run this way; [`simulate_accurate`] falls back to it when the raw deck fails.
fn prepare_inner(c: &Circuit, base_dir: &Path, ac_source: Option<&str>, converted: bool) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    prepare_tapped(c, base_dir, ac_source, converted, &[])
}

/// A probed pin of a multi-pin part in an accurate run: the current into pin `pin` of `c.parts[part]`, read through a
/// zero-volt source `src` in series with that pin only, and returned under `names` (the result names the probes ask
/// for, `I(Q1.b)`). ngspice saves no pin currents of three-pin devices or subcircuits otherwise.
#[derive(Clone, Debug, PartialEq)]
pub struct PinTap {
    pub part: usize,
    pub pin: usize,
    pub names: Vec<String>,
    pub src: String,
}

/// The pins to tap: `I(<id>.<pin>)` in `probes` (the pin by the engine's name for it, any case, or by its number from 1)
/// and the circuit's own current probes with a `pin`, on parts with three or more pins. Each pin once, its names in the
/// order asked; the circuit's probes are named as the built-in engine names that pin (`I(Q1.b)`, `I(U1.Out)`).
pub fn pin_taps(c: &Circuit, probes: &[String]) -> Vec<PinTap> {
    let mut out: Vec<PinTap> = vec![];
    let norm = |s: &str| s.replace('\u{2212}', "-").to_ascii_lowercase();
    let mut add = |part: usize, pin: usize, name: String| {
        if let Some(t) = out.iter_mut().find(|t| t.part == part && t.pin == pin) {
            if !t.names.iter().any(|n| n == &name) {
                t.names.push(name);
            }
            return;
        }
        let id: String = c.parts[part].id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect();
        out.push(PinTap { part, pin, names: vec![name], src: format!("VBSPRB_{id}_{}", pin + 1) });
    };
    let find = |id: &str| c.parts.iter().position(|p| p.id == id).or_else(|| c.parts.iter().position(|p| p.id.eq_ignore_ascii_case(id)));
    for s in probes {
        let t = s.trim();
        let Some(inner) = t.strip_prefix("I(").or_else(|| t.strip_prefix("i(")).and_then(|x| x.strip_suffix(')')) else { continue };
        let Some((id, pin)) = inner.rsplit_once('.') else { continue };
        let Some(k) = find(id) else { continue };
        let p = &c.parts[k];
        if p.nets.len() < 3 {
            continue;
        }
        let by_name = (0..p.nets.len()).find(|&i| norm(&bs_engine::params::pin_name_of(p, i)) == norm(pin));
        let by_num = pin.parse::<usize>().ok().filter(|&n| n >= 1 && n <= p.nets.len()).map(|n| n - 1);
        if let Some(i) = by_name.or(by_num) {
            add(k, i, t.to_string());
        }
    }
    for pr in &c.file.probes {
        if pr.kind != "i" {
            continue;
        }
        let Some(k) = pr.part.as_deref().and_then(find) else { continue };
        let p = &c.parts[k];
        let i = pr.extra.get("pin").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if p.nets.len() < 3 || i >= p.nets.len() {
            continue;
        }
        add(k, i, format!("I({}.{})", p.id, bs_engine::params::pin_name_of(p, i)));
    }
    out
}

/// The node name of a tapped pin (the part's side of the zero-volt source).
fn tap_node(t: &PinTap) -> String {
    format!("{}_n", t.src.to_ascii_lowercase())
}

/// Puts the zero-volt source of each tap `taps` on a built-in part into the exporter's text `base`: every element line
/// the part wrote (its own card names) gets the tapped pin's net replaced by the tap node in its node positions. A part
/// whose lines are not plain R / C / L / D / Q / M / J cards (behavioural sources, subcircuits), or with another pin on
/// the same net, is not tapped and named in a warning.
fn tap_exported(rest: &Circuit, base: &mut String, taps: &[(&PinTap, usize)], diags: &mut Vec<Diag>) {
    let ids = bs_engine::export::spice_ids(rest);
    for &(t, ri) in taps {
        let p = &rest.parts[ri];
        let net = bs_engine::export::spice_net_name(rest, p.nets[t.pin]);
        let mut one = rest.clone();
        let mut q = p.clone();
        q.id = ids[ri].clone();
        one.parts = vec![q];
        let own: BTreeSet<String> = bs_engine::export::card_names(&bs_engine::export::to_spice(&one)).into_iter().filter(|n| !n.starts_with('.')).collect();
        let shared = p.nets.iter().enumerate().any(|(i, &n)| i != t.pin && n == p.nets[t.pin] && !(matches!(p.kind.as_str(), "nmos" | "pmos") && i == 3 && t.pin == 2));
        let nodes = |name: &str| -> Option<usize> {
            match name.as_bytes().first()?.to_ascii_lowercase() {
                b'r' | b'c' | b'l' | b'd' => Some(2),
                b'q' | b'j' => Some(3),
                b'm' => Some(4),
                _ => None,
            }
        };
        let plain = !own.is_empty() && own.iter().all(|n| nodes(n).is_some());
        if shared || !plain {
            diags.push(warn(
                format!("{}: the current into pin {} is not available in the accurate (ngspice) run ({}).", p.id, bs_engine::params::pin_name_of(p, t.pin), if shared { "another pin of the part is on the same net" } else { "its ngspice model is not a plain device card" }),
                "Probe the current of a part in series with that pin instead.",
                &p.id,
            ));
            continue;
        }
        let node = tap_node(t);
        let mut hit = false;
        let lines: Vec<String> = base
            .lines()
            .map(|l| {
                let toks: Vec<&str> = l.split_whitespace().collect();
                let Some(first) = toks.first() else { return l.to_string() };
                if !own.contains(&first.to_ascii_lowercase()) {
                    return l.to_string();
                }
                let nn = nodes(first).unwrap_or(0);
                let mut changed = false;
                let toks: Vec<String> = toks
                    .iter()
                    .enumerate()
                    .map(|(k, s)| {
                        if k >= 1 && k <= nn && s.eq_ignore_ascii_case(&net) {
                            changed = true;
                            node.clone()
                        } else {
                            s.to_string()
                        }
                    })
                    .collect();
                if changed {
                    hit = true;
                    toks.join(" ")
                } else {
                    l.to_string()
                }
            })
            .collect();
        if hit {
            *base = lines.join("\n") + "\n";
            base.push_str(&format!("{} {net} {node} 0\n", t.src));
        }
    }
}

/// [`prepare_inner`] with zero-volt sources in series with the pins `taps` ([`pin_taps`]).
/// The converter rules as one sentence fragment, with `pi` named when the text uses it.
fn rules_text(rules: &std::collections::BTreeMap<String, usize>, text: &str) -> String {
    let mut v: Vec<String> = rules.keys().cloned().collect();
    if v.len() > 6 {
        let extra = v.len() - 6;
        v.truncate(6);
        v.push(format!("+{extra} more"));
    }
    let uses_pi = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == "pi");
    if uses_pi {
        v.push("pi -> 3.141592653589793".to_string());
    }
    if v.is_empty() {
        v.push("the vendor syntax rewritten".to_string());
    }
    v.join(", ")
}

/// The first thing ngspice said about the failed raw run, exact and short: `Undefined parameter [pi]` when that is
/// the failure, else ngspice's own first line (never the truncated log).
fn first_failure(e: &bs_ngspice::NgError) -> String {
    let all = format!("{} {}", e.message, e.log.join(" "));
    let low = all.to_ascii_lowercase();
    if let Some(i) = low.find("undefined parameter") {
        let tail = &all[i..];
        let end = tail.find(']').map(|b| b + 1).unwrap_or_else(|| tail.len().min(80));
        return tail[..end].trim().to_string();
    }
    for line in std::iter::once(e.message.clone()).chain(e.log.iter().cloned()) {
        let l = line.trim();
        if !l.is_empty() {
            return crate::parse::shorten(l, 140);
        }
    }
    "a failure ngspice did not name".to_string()
}

/// One part's conversion: (part id, model, dialect, rules) for the W_CONVERT note of the fallback run.
type ConvRules = Vec<(String, String, String, std::collections::BTreeMap<String, usize>)>;

/// A prepared accurate deck, with what the run needs from the same export pass: the element ids of the exported parts
/// (the `.save` filter, [`save_list_with_ids`]) and each vendor part's converter rules (the fallback run's note).
struct Prepared {
    deck: String,
    diags: Vec<Diag>,
    ids: Vec<String>,
    rules: ConvRules,
}

/// One vendor definition converted for the run: the converted deck, the name its instance calls it, the
/// converter rules that applied and whether the raw text has to be converted for ngspice.
struct ConvertedDeck {
    deck: std::rc::Rc<crate::deck::Deck>,
    inst_model: String,
    rules: std::collections::BTreeMap<String, usize>,
    required: Option<&'static str>,
    unsupported: bool,
}

/// [`crate::convert::convert`] with what the deck builder keeps of it.
fn converted_deck(lib: &Library, deck: &crate::deck::Deck, dialect: &str, model: &str) -> ConvertedDeck {
    let conv = crate::convert::convert(lib, deck, dialect);
    ConvertedDeck {
        inst_model: conv.native_name(model).to_string(),
        rules: conv.rules.clone(),
        required: conv.required(),
        unsupported: conv.unsupported().is_some(),
        deck: std::rc::Rc::new(conv.deck),
    }
}

/// The accurate deck with every vendor model in place (docs/ARCHITECTURE.md, Simulate). `converted`: emit the
/// converter's ngspice-native text of every vendor definition instead of the raw vendor text.
fn prepare_tapped(c: &Circuit, base_dir: &Path, ac_source: Option<&str>, converted: bool, taps: &[PinTap]) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    let resolved = resolve_vendor_parts(c, base_dir);
    let p = prepare_tapped_resolved(c, base_dir, ac_source, converted, taps, &resolved)?;
    Ok((p.deck, p.diags))
}

/// [`prepare_tapped`] for a run that already resolved its parts' models ([`resolve_vendor_parts`]): one resolve pass
/// for the whole run.
fn prepare_tapped_resolved(c: &Circuit, base_dir: &Path, ac_source: Option<&str>, converted: bool, taps: &[PinTap], resolved: &ResolvedVendor) -> Result<Prepared, Vec<Diag>> {
    prepare_tapped_inner(c, base_dir, ac_source, converted, taps, resolved)
}

/// The body of [`prepare_tapped`].
fn prepare_tapped_inner(c: &Circuit, base_dir: &Path, ac_source: Option<&str>, converted: bool, taps: &[PinTap], resolved: &ResolvedVendor) -> Result<Prepared, Vec<Diag>> {
    let mut diags = vec![];
    let mut errors = vec![];
    let mut cat: Option<Option<Catalog>> = None;
    let mut vendor: Vec<(usize, PathBuf, String)> = vec![];
    let mut conv_rules: ConvRules = vec![];
    // the app's preparation bar: vendor models found of all of them (the catalog and big libraries can take a while)
    let n_vendor = c.parts.iter().filter(|p| has_vendor_model(p)).count() as u32;
    bs_ngspice::prep::step_if_active(2, "finding the vendor models");
    let mut found = 0u32;
    for (i, p) in c.parts.iter().enumerate() {
        if has_vendor_model(p) {
            found += 1;
            bs_ngspice::prep::count(found - 1, n_vendor);
            let got = match resolved.get(i) {
                Some(Some(r)) => r.clone(),
                _ => resolve(p, base_dir, &mut cat),
            };
            match got {
                Ok((f, m)) => {
                    // a part with no vendor file of its own (an imported netlist's X / B block) has no vendor model to compare with
                    if edited_text(p).is_some() && (p.p.contains_key("lib") || p.p.contains_key("modelId")) {
                        diags.push(warn(format!("{}: runs an edited copy of {m} kept in the circuit, not the vendor model. The vendor file is untouched.", p.id), "Nothing to do. Assign model > Model text > Use the vendor model again goes back to the vendor's own text.", &p.id));
                    }
                    vendor.push((i, f, m))
                }
                Err(d) => errors.push(d),
            }
        } else if p.kind == "subckt" {
            errors.push(err(format!("{} is a subcircuit part without a vendor model (p.model / p.lib).", p.id), "Assign a model to it (Assign model…).", &p.id));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let lossy: Vec<String> = c.parts.iter().filter(|p| bs_engine::devices::loss::wants(p)).map(|p| p.id.clone()).collect();
    if !lossy.is_empty() {
        diags.push(Diag::warning(W_LOSS_IDEAL, "ngspice runs loss models as ideal switches, without losses.", "Read the losses in the live view.").with_parts(lossy));
    }
    // export everything else with the engine's exact-class exporter
    let mut rest = c.clone();
    let vset: BTreeSet<usize> = vendor.iter().map(|v| v.0).collect();
    rest.parts = c.parts.iter().enumerate().filter(|(i, _)| !vset.contains(i)).map(|(_, p)| p.clone()).collect();
    let (mut base, rest_ids) = bs_engine::export::to_spice_ac_ids(&rest, ac_source);
    // the `.save` filter's ids: the exported parts' own, and the element each vendor `.model` part is written as below
    let mut deck_ids = rest_ids;
    // probed pins of the built-in parts (the vendor parts' pins are tapped at their instance below)
    let rest_taps: Vec<(&PinTap, usize)> = taps.iter().filter(|t| !vset.contains(&t.part)).filter_map(|t| rest.parts.iter().position(|q| q.id == c.parts[t.part].id).map(|ri| (t, ri))).collect();
    if !rest_taps.is_empty() {
        tap_exported(&rest, &mut base, &rest_taps, &mut diags);
    }
    let mut out = String::new();
    out.push_str(&base);
    // the exporter writes a part it cannot express as a "* <id> (<kind>) on ...: not exported" comment; only those
    // are left out (wireseg, vfunc, vsquare, ifunc, tline and the rest are exported). One pass over the deck: a
    // scan of every line per part was quadratic in the board size.
    let not_exported: Vec<&str> = base.lines().filter(|l| l.ends_with("not exported")).collect();
    for p in &rest.parts {
        let tag = format!("* {} ({}) on ", bs_engine::export::comment_text(&p.id), p.kind);
        if not_exported.iter().any(|l| l.starts_with(&tag)) {
            diags.push(warn(
                format!("{} ({}) has no ngspice equivalent yet. It is left out of the accurate (ngspice) run, so the nets it drives float there.", p.id, p.kind),
                "Drive those nets with ngspice-ready parts (sources, vendor models), or use the live view for this circuit.",
                &p.id,
            ));
        }
    }
    // vendor instances must not repeat a card name either (ids `U1` and `u1`, `S1/U1` and `S1_U1`)
    let mut taken: BTreeSet<String> = bs_engine::export::card_names(&base).into_iter().collect();
    // each net's SPICE name, built once: a pin-safe name vector per part was the deck build's largest cost
    let net_names = bs_engine::export::spice_net_names(c);
    // vendor definitions (one library per file) and instances. Each library keeps its own file index, so a part does not
    // canonicalize its file path again
    let mut libs: Vec<(PathBuf, Library, usize)> = vec![];
    let mut lib_ix: std::collections::HashMap<PathBuf, usize> = std::collections::HashMap::new();
    // one extraction and one conversion per (file, definition): 2 000 instances of a model parsed and converted the same
    // deck 2 000 times. A deck with a missing definition is not cached: a later part's closure may resolve
    // more of the library, and that result is the one the errors must name.
    let mut closures: std::collections::HashMap<(usize, usize, DefRef), std::rc::Rc<crate::deck::Deck>> = std::collections::HashMap::new();
    let mut conversions: std::collections::HashMap<(usize, usize, DefRef, String), std::rc::Rc<ConvertedDeck>> = std::collections::HashMap::new();
    // the definition chosen for (file, model, modelLine), so a catalog file is searched once per model, not once per part
    let mut defs_at: std::collections::HashMap<(usize, usize, String, Option<u64>), Option<DefRef>> = std::collections::HashMap::new();
    // each library's definitions in a namespace of their own (crate::namespace): TI's OPA2990 and TLV9061 both define
    // VNSE_0, VOS_SRC_0, ... differently, and ngspice kept the first and failed the second ("Mismatch: 5 formal but 0
    // actual params"). Key: file|model -> the name its instance calls
    let mut ns = crate::namespace::Namespaces::new();
    ns.seed(&out);
    let mut emitted: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut defs = String::new();
    let mut inst = String::new();
    for (i, path, model) in &vendor {
        let p = &c.parts[*i];
        let li = match lib_ix.get(path) {
            Some(&k) => k,
            None => {
                let mut lib = Library::with_search(default_search_dirs());
                let fid = lib.load_file(path).unwrap_or(0);
                libs.push((path.clone(), lib, fid));
                lib_ix.insert(path.clone(), libs.len() - 1);
                libs.len() - 1
            }
        };
        let (_, lib, fid) = &mut libs[li];
        let fid = *fid;
        let lib = &mut *lib;
        // `modelLine` (the catalog entry's line) picks the definition the user chose when a file defines the name more
        // than once (2,873 catalog entries: a broken MAX9922 at line 4, the working one at line 8); else the first one
        let line = p.p.get("modelLine").and_then(|v| v.as_u64());
        let def = match defs_at.get(&(li, fid, model.to_ascii_lowercase(), line)) {
            Some(d) => *d,
            None => {
                let at_line = line.and_then(|ln| lib.at_line(fid, ln as usize)).filter(|d| match *d {
                    DefRef::Subckt(i) => lib.subckts[i].name.eq_ignore_ascii_case(model),
                    DefRef::Model(i) => lib.models[i].name.eq_ignore_ascii_case(model),
                });
                let d = at_line.or_else(|| lib.find_subckt(model, Some(fid)).map(DefRef::Subckt)).or_else(|| lib.find_model(model, Some(fid)).map(DefRef::Model));
                // only a found definition is cached: a missing one may appear after another part's closure loads
                // more of the library, and that result is the one the error must name
                if d.is_some() {
                    defs_at.insert((li, fid, model.to_ascii_lowercase(), line), d);
                }
                d
            }
        };
        let Some(def) = def else {
            errors.push(err(format!("{}: no .subckt or .model named {} in {}.", p.id, model, path.display()), "Check the model name (bspice models parse <file> lists them).", &p.id));
            continue;
        };
        if let Some((line, m)) = &lib.files[fid].encrypted {
            errors.push(err(format!("{}: {} is encrypted ({m}, {}:{line}). ngspice cannot run it.", p.id, model, path.display()), "Pick an unencrypted model of the same part (the catalog lists PSpice versions too).", &p.id));
            continue;
        }
        // LTspice subcircuits use standard.bjt / .dio / ... models without an .include (Q2N2222, 1N4148)
        let deck_rc = match closures.get(&(li, fid, def)) {
            Some(d) => d.clone(),
            None => {
                let d = crate::deck::closure_full(lib, def);
                if d.missing.is_empty() {
                    let d = std::rc::Rc::new(d);
                    closures.insert((li, fid, def), d.clone());
                    d
                } else {
                    std::rc::Rc::new(d)
                }
            }
        };
        let deck: &crate::deck::Deck = &deck_rc;
        let lib: &Library = lib;
        if !deck.implicit.is_empty() {
            diags.push(warn(
                format!("{}: {} uses {} from LTspice's standard library (loaded implicitly, as LTspice does).", p.id, model, deck.implicit.join(", ")),
                "Nothing to do. Add the vendor's own model file to the folder to use it instead.",
                &p.id,
            ));
        }
        // dependencies the vendor file uses without defining them, found by the resolver (the same ones validation used)
        if !deck.resolved.is_empty() {
            let list: Vec<String> = deck.resolved.iter().map(|r| format!("{} from {} ({})", r.name, lib.display(r.file), r.how)).collect();
            diags.push(warn(
                format!("{}: {} uses models its file does not define. Taken from: {}.", p.id, model, list.join(", ")),
                "Nothing to do. Put the vendor's own library next to the model file to use it instead.",
                &p.id,
            ));
        }
        if let Some((f, l, m)) = &deck.encrypted {
            errors.push(err(format!("{}: {} contains an encrypted block ({m}, {}:{l}).", p.id, model, lib.display(*f)), "Pick an unencrypted model of the same part.", &p.id));
            continue;
        }
        if let Some((n, f, l)) = deck.missing.first() {
            errors.push(err(format!("{}: {} uses `{n}` ({}:{l}), defined nowhere in the file or its includes.", p.id, model, lib.display(*f)), "Add the missing library to the model folder.", &p.id));
            continue;
        }
        // a card ngspice is known to fail on as written (crate::convert::NGSPICE_REQUIRED_RULES, AOS VDMOS ksubthres)
        // runs converted from the start: the first run no longer fails with "timestep too small" before the fallback
        // HJ6: the converted deck renames `.model` cards whose names read as numbers (13003 -> m_13003,
        // convert::Converted::model_renames); the instance line has to use the new name with that deck, or ngspice
        // stops with "could not find a valid modelname" (3,709 catalog .model entries start with a digit)
        let (deck, inst_model) = {
            let conv = match conversions.get(&(li, fid, def, model.clone())) {
                Some(c) => c.clone(),
                None => {
                    let c = std::rc::Rc::new(converted_deck(lib, deck, lib.files[fid].features.dialect(), model));
                    conversions.insert((li, fid, def, model.clone()), c.clone());
                    c
                }
            };
            let dialect = lib.files[fid].features.dialect().to_string();
            if converted {
                conv_rules.push((p.id.clone(), model.clone(), dialect, conv.rules.clone()));
                (conv.deck.clone(), conv.inst_model.clone())
            } else {
                match conv.required {
                    Some(_) if !conv.unsupported => {
                        let text = conv.deck.lines.join("\n");
                        conv_rules.push((p.id.clone(), model.clone(), dialect, conv.rules.clone()));
                        diags.push(Diag::warning(
                            "W_CONVERT",
                            format!(
                                "{}: Simulate converted {} from {} syntax to ngspice: {}. The vendor text in the part is unchanged.",
                                p.id,
                                model,
                                lib.files[fid].features.dialect(),
                                rules_text(&conv.rules, &text)
                            ),
                            "Nothing to do. docs/MODELS.md lists what is rewritten.",
                        ).with_parts([p.id.clone()]));
                        (conv.deck.clone(), conv.inst_model.clone())
                    }
                    _ => (deck_rc.clone(), model.clone()),
                }
            }
        };
        let key = format!("{}|{}", path.display(), model.to_ascii_lowercase());
        let root_name = match emitted.get(&key) {
            Some(n) => n.clone(),
            None => {
                let (kind, root) = match def {
                    DefRef::Subckt(_) => (crate::namespace::Kind::Subckt, model.clone()),
                    DefRef::Model(_) => (crate::namespace::Kind::Model, inst_model.clone()),
                };
                let added = ns.add(&deck.lines, kind, &root);
                defs.push_str(&format!("* vendor model {} from {}{}\n", model, path.display(), if converted { " (converted to ngspice syntax)" } else { "" }));
                if !added.renamed.is_empty() {
                    let list: Vec<String> = added.renamed.iter().take(6).map(|(_, o, n)| format!("{o} -> {n}")).collect();
                    let more = if added.renamed.len() > 6 { format!(" and {} more", added.renamed.len() - 6) } else { String::new() };
                    defs.push_str(&format!("* {} names of this library renamed in this deck (another library defines them differently): {}{more}\n", added.renamed.len(), list.join(", ")));
                }
                for l in &added.lines {
                    defs.push_str(l);
                    defs.push('\n');
                }
                emitted.insert(key, added.root.clone());
                added.root
            }
        };
        let mut nets: Vec<String> = p.nets.iter().map(|&n| net_names[n].clone()).collect();
        // a probed pin connects through its zero-volt source (pin_taps)
        let npins = nets.len();
        for t in taps.iter().filter(|t| t.part == *i && t.pin < npins) {
            let node = tap_node(t);
            inst.push_str(&format!("{} {} {node} 0\n", t.src, nets[t.pin]));
            nets[t.pin] = node;
        }
        let id_clean: String = p.id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect();
        match def {
            DefRef::Model(mi) => {
                let mt = lib.models[mi].mtype.clone();
                let prefix = match mt.as_str() {
                    "D" => 'D',
                    "NPN" | "PNP" | "LPNP" => 'Q',
                    "NMOS" | "PMOS" | "VDMOS" => 'M',
                    "NJF" | "PJF" => 'J',
                    other => {
                        errors.push(err(format!("{}: {} is a .model of type {other}, which is not a device the part can instantiate.", p.id, model), "Use a D/NPN/PNP/NMOS/PMOS/VDMOS/NJF/PJF model.", &p.id));
                        continue;
                    }
                };
                let mut nodes = nets.clone();
                if prefix == 'M' && mt != "VDMOS" && nodes.len() == 3 {
                    nodes.push(nodes[2].clone()); // bulk to source
                }
                if prefix == 'M' && mt == "VDMOS" {
                    nodes.truncate(3);
                }
                let id_clean = free_name(&mut taken, prefix, &id_clean);
                // the element a vendor `.model` part gets in the deck (`DD1`), so its current is saved as before
                deck_ids.push(format!("{prefix}{id_clean}"));
                // the card that runs can be another type than the vendor's text (the converter)
                let vdmos = mt == "VDMOS" || model_type(&deck.lines, &inst_model).is_some_and(|t| t == "VDMOS");
                let size: String = instance_size(p, prefix, vdmos).iter().map(|(k, v)| format!(" {k}={v:e}")).collect();
                inst.push_str(&format!("{prefix}{id_clean} {} {root_name}{size}\n", nodes.join(" ")));
            }
            DefRef::Subckt(si) => {
                let id_clean = free_name(&mut taken, 'X', &id_clean);
                let npins = lib.subckts[si].pins.len();
                let map: Vec<usize> = match p.p.get("pinmap").and_then(|v| v.as_array()) {
                    Some(a) => a.iter().filter_map(|x| x.as_u64().map(|u| u as usize)).collect(),
                    None => (0..nets.len().min(npins)).collect(),
                };
                let mut nodes: Vec<Option<String>> = vec![None; npins];
                for (k, &sp) in map.iter().enumerate() {
                    if sp < npins && k < nets.len() {
                        nodes[sp] = Some(nets[k].clone());
                    } else if sp >= npins {
                        errors.push(err(format!("{}: pinmap[{k}] = {sp} but {} has only {npins} pins.", p.id, model), "Fix the pin map in Assign model.", &p.id));
                    }
                }
                let mut ties = vec![];
                let mut case_pins = vec![];
                let pin_names = lib.subckts[si].pins.clone();
                let nodes: Vec<String> = nodes
                    .into_iter()
                    .enumerate()
                    .map(|(k, n)| {
                        n.unwrap_or_else(|| {
                            let nn = format!("{id_clean}_nc{k}");
                            // power-MOSFET thermal node (Infineon `drain gate source Tj Tcase`: volts = °C): the case
                            // held at 25 °C like the validation benches; on 1 GΩ it floated and the models diverged
                            // (V(D) = 4.8e10 V, "out of range for ^")
                            if held_at_25(&pin_names, k) {
                                case_pins.push(pin_names[k].clone());
                                inst.push_str(&format!("V{id_clean}_TC{k} {nn} 0 25\n"));
                            } else {
                                ties.push(format!("R{id_clean}_NC{k} {nn} 0 1e9\n"));
                            }
                            nn
                        })
                    })
                    .collect();
                if !case_pins.is_empty() {
                    diags.push(warn(
                        format!("{}: thermal pin {} of {} held at 25 °C (ideal heatsink).", p.id, case_pins.join(", "), model),
                        "Draw the part with its own pins to model the heatsink.",
                        &p.id,
                    ));
                }
                if !ties.is_empty() {
                    diags.push(warn(
                        format!("{}: {} subcircuit pin(s) of {} are not connected by the pin map. Tied to ground through 1 GΩ.", p.id, ties.len(), model),
                        "Check the pin map if the part has enable / supply pins.",
                        &p.id,
                    ));
                }
                // a gate output drawn onto ground must not end the app
                let mut nodes = nodes;
                if nodes.iter().any(|n| n == "0") {
                    let out = crate::validate::digital_output_pins(&deck, &model);
                    let own = format!("{id_clean}_gnd");
                    for (n, _) in nodes.iter_mut().zip(out).filter(|(n, d)| *d && *n == "0") {
                        *n = own.clone();
                    }
                    if nodes.contains(&own) {
                        inst.push_str(&format!("R{id_clean}_GND {own} 0 1e-6\n"));
                    }
                }
                inst.push_str(&format!("X{id_clean} {} {root_name}\n", nodes.join(" ")));
                for t in ties {
                    inst.push_str(&t);
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    out.push_str("* vendor-model instances\n");
    out.push_str(&inst);
    out.push_str(&defs);
    Ok(Prepared { deck: out, diags, ids: deck_ids, rules: conv_rules })
}

/// `id`, or `id_2`, `id_3`, ... when `<prefix><id>` is the name of a card already in the deck. Notes the name as taken.
pub(crate) fn free_name(taken: &mut BTreeSet<String>, prefix: char, id: &str) -> String {
    let mut name = id.to_string();
    let mut k = 2;
    while !taken.insert(format!("{prefix}{name}").to_ascii_lowercase()) {
        name = format!("{id}_{k}");
        k += 1;
    }
    name
}

/// `prepare_accurate` + analysis cards + `.end`.
pub fn accurate_deck(c: &Circuit, base_dir: &Path, analyses: &[&str]) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    let (mut s, d) = prepare_accurate(c, base_dir)?;
    for a in analyses {
        s.push_str(a);
        s.push('\n');
    }
    s.push_str(".end\n");
    Ok((s, d))
}

/// The netlist File > Export SPICE netlist writes for a circuit with vendor models: the deck Simulate runs, without an
/// analysis card. `None` when the circuit has no such part (the plain export is the same netlist then). The lines the
/// run leaves out of model text (`.control` blocks and the rest, [`bs_ngspice::without_deck_scripts`]) are comments
/// here too.
pub fn export_deck_json(json: &str, base_dir: &Path) -> Result<Option<String>, Vec<Diag>> {
    // a circuit that does not load (no ground, a bad file) has no deck to splice: the app's plain export reads it
    // again and says the real cause. Returning the load errors here showed up as "The vendor models could not be read".
    let Ok(c) = bs_engine::load(json) else { return Ok(None) };
    if !needs_accurate(&c) {
        return Ok(None);
    }
    Ok(Some(bs_ngspice::without_deck_scripts(&accurate_deck(&c, base_dir, &[])?.0)))
}

/// One ngspice option assignment from a circuit file (`rshunt=1e10`): a letter-led name, `=`, a plain value.
fn option_word(w: &str) -> bool {
    let Some((k, v)) = w.split_once('=') else { return false };
    k.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !v.is_empty()
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
}

/// Code of the warning that a run needed [`aided_card`]'s convergence aids (and of the note that they did not help).
pub const W_CONVERGENCE_AIDS: &str = "W_CONVERGENCE_AIDS";

/// Code of the note that a transient rang numerically and was run again with Gear integration ([`trap_ringing`]).
pub const W_TRAP_RINGING: &str = "W_TRAP_RINGING";

/// Trapezoidal ringing in a transient: a node voltage that reverses direction at every time point for a long stretch
/// (30 points or more, each step above 0.1 % of the node's range and 1 mV). The trapezoidal rule leaves that
/// point-to-point oscillation undamped at a stiff node (a hard-switched MOSFET's switch node), so it is a numerical
/// artefact, not the circuit: its frequency follows the time step (UCC27211 + AON2392 half-bridge with 10 Ω gates:
/// 64 reversals per 1.3 µs on-time at a 20 ns step, about 550 at 2 ns, flat under Gear). Oscillators and edges never
/// reverse at consecutive points. Returns the worst node and its run length.
pub fn trap_ringing(w: &bs_ngspice::NgWaves) -> Option<(String, usize)> {
    if !w.analysis.eq_ignore_ascii_case("tran") {
        return None;
    }
    let mut best: Option<(String, usize)> = None;
    for s in w.series.iter().filter(|s| s.unit == "V" || s.name.starts_with("V(")) {
        let v = &s.values;
        if v.len() < 50 {
            continue;
        }
        let (lo, hi) = v.iter().filter(|x| x.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
        if !(hi > lo) {
            continue;
        }
        let floor = ((hi - lo) * 1e-3).max(1e-3);
        let (mut run, mut longest) = (0usize, 0usize);
        for k in 1..v.len() - 1 {
            let (d1, d2) = (v[k] - v[k - 1], v[k + 1] - v[k]);
            if d1 * d2 < 0.0 && d1.abs() > floor && d2.abs() > floor {
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
        if longest >= 30 && best.as_ref().map_or(true, |b| longest > b.1) {
            best = Some((s.name.clone(), longest));
        }
    }
    best
}

/// A run that ended for good: the user pressed Cancel, or the operating point went past bs_ngspice's time limit
/// (`NG_OP_STALLED`). Neither is retried: a retry would only wait out the same limit again.
/// Two decks that differ only in the comment lines naming the vendor models ("* vendor model X from ... (converted ...)").
/// A model whose card ngspice cannot run as written is converted from the start (`prepare_tapped`, W_CONVERT), so the raw and
/// the converted deck are then the same text and running the second one again only repeats the failure of the first.
fn same_deck(a: &str, b: &str) -> bool {
    let body = |t: &str| -> Vec<String> { t.lines().filter(|l| !l.starts_with("* vendor model ")).map(|l| l.to_string()).collect() };
    body(a) == body(b)
}

fn is_final(e: &bs_ngspice::NgError) -> bool {
    e.code == "NG_CANCELLED" || e.code == "NG_OP_STALLED" || e.code == "NG_MEMORY"
}

/// The error of a run that stops the retries ([`is_final`]): E_MEMORY for a run stopped by the memory budget
/// (bs_ngspice::budget, the CLI and MCP), else E_MODEL.
fn final_diag(e: &bs_ngspice::NgError) -> Vec<Diag> {
    let code = if e.code == "NG_MEMORY" { "E_MEMORY" } else { bs_engine::codes::E_MODEL };
    vec![Diag::error(code, e.message.clone(), e.fix.clone())]
}

/// The kind of convergence failure an ngspice run ended with; None for anything else (a syntax error, a missing
/// model, a cancel), which convergence aids cannot fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvFail {
    /// "Timestep too small" in a transient.
    Timestep,
    /// No DC operating point: no convergence, iteration limit, singular matrix, gmin and source stepping failed.
    OpPoint,
    /// The transient stopped advancing (bs_ngspice's watchdog, `NG_STALLED`): timestep control trapped at a hard edge.
    Stalled,
}

/// Classify a failed ngspice run (only failed runs: a run that finishes logs "gmin stepping failed" too).
pub fn convergence_failure(e: &bs_ngspice::NgError) -> Option<ConvFail> {
    if is_final(e) {
        return None;
    }
    if e.code == "NG_STALLED" {
        return Some(ConvFail::Stalled);
    }
    let t = format!("{} {}", e.message, e.log.join(" ")).to_ascii_lowercase();
    if t.contains("timestep too small") {
        Some(ConvFail::Timestep)
    } else if t.contains("singular matrix")
        || t.contains("no convergence")
        || t.contains("iteration limit")
        || t.contains("operating point")
        || t.contains("op failed")
        || (t.contains("gmin stepping failed") && t.contains("source stepping failed"))
    {
        Some(ConvFail::OpPoint)
    } else {
        None
    }
}

/// The analysis card with ngspice's standard convergence aids for `fails`, and the aids in words. Timestep: Gear
/// integration, 100 Newton iterations per time point (itl4, default 10) and a maximum step a tenth of the setup's.
/// Operating point: 1 TΩ from every node to ground (rshunt: a pA per volt, it ends floating-node singular matrices)
/// and 500 DC iterations (itl1, default 100). Not gminsteps / srcsteps: ngspice 47 switches from dynamic to the older
/// spice3 gmin stepping when gminsteps is set, and 100 source steps lost operating points the defaults found (TLV9001
/// LDO, 2026-10-31). None when no aid applies to this card.
pub fn aided_card(card: &str, fails: &[ConvFail]) -> Option<(String, Vec<String>)> {
    let mut lines: Vec<String> = card.lines().map(|l| l.to_string()).collect();
    let last = lines.pop()?;
    let mut opts: Vec<&str> = vec![];
    let mut words: Vec<String> = vec![];
    let mut last_new = last.clone();
    let tran = last.starts_with(".tran");
    if fails.contains(&ConvFail::OpPoint) || (!tran && !fails.is_empty()) {
        opts.extend(["rshunt=1e12", "itl1=500"]);
        words.push("1 TΩ from every node to ground (rshunt=1e12)".into());
        words.push("500 DC iterations (itl1=500)".into());
    }
    if tran && fails.contains(&ConvFail::Timestep) {
        let mut t: Vec<String> = last.split_whitespace().map(|s| s.to_string()).collect();
        // `.tran step stop 0 tmax [uic]` as simulate_accurate writes it
        let tmax = t.get(4).and_then(|s| crate::text::spice_num(s)).filter(|v| *v > 0.0)?;
        t[4] = crate::text::fmt_num(tmax / 10.0);
        last_new = t.join(" ");
        if !card.contains("method=gear") {
            opts.push("method=gear");
            words.push("Gear integration (method=gear)".into());
        }
        opts.push("itl4=100");
        words.push("100 iterations per time point (itl4=100)".into());
        words.push(format!("maximum step {} instead of {}", eng(tmax / 10.0, "s"), eng(tmax, "s")));
    }
    // a stall: the timestep control chases pA currents at a hard switching edge. Gear, itl4, trtol, a smaller step and
    // reltol=1e-4 left the UCC27211 (HS at 24 V) stuck in its raw PSpice text or its conversion, or both; looser
    // absolute tolerances (1 nA, 10 µV, as bs-verify uses for switching converters) ran both in 1 s
    if tran && fails.contains(&ConvFail::Stalled) && !card.contains("abstol=") && !card.contains("vntol=") {
        opts.extend(["abstol=1e-9", "vntol=1e-5"]);
        words.push("looser absolute tolerances (abstol=1 nA, vntol=10 µV)".into());
    }
    if opts.is_empty() {
        return None;
    }
    lines.push(format!(".options {}", opts.join(" ")));
    lines.push(last_new);
    Some((lines.join("\n"), words))
}

/// `x` with an SI prefix and `unit` (2.158 ms, 20 µs).
fn eng(x: f64, unit: &str) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} {unit}");
    }
    let pre = [(1e-15, "f"), (1e-12, "p"), (1e-9, "n"), (1e-6, "µ"), (1e-3, "m"), (1.0, ""), (1e3, "k"), (1e6, "M"), (1e9, "G")];
    let (s, p) = pre.iter().rev().find(|(s, _)| x.abs() >= *s * 0.999_999).copied().unwrap_or((1e-15, "f"));
    let v = x / s;
    // four significant digits (2.158 ms, 20 µs)
    let digits = (v.abs().log10().floor() as i32 + 1).clamp(1, 4);
    let txt = format!("{:.*}", (4 - digits) as usize, v);
    let txt = txt.trim_end_matches('0').trim_end_matches('.');
    format!("{txt} {p}{unit}")
}

/// The part an ngspice name points at: an instance (`q1`, `qm_q1-instance q1`), a node or element inside a vendor
/// subcircuit instance (`xu1.57`, `q.xu1.q3`). Matches the exporter's element names (the id, or a letter + the id).
pub fn part_of_ngspice_name(c: &Circuit, name: &str) -> Option<String> {
    let n = name.replace(['"', '\\'], "").trim().to_ascii_uppercase();
    let n = n.strip_prefix("NODE ").unwrap_or(&n).to_string();
    let n = n.rsplit("-INSTANCE ").next().unwrap_or(&n).trim().to_string();
    let clean = |id: &str| -> String { id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect() };
    let ids: Vec<(String, String)> = c.parts.iter().map(|p| (p.id.clone(), clean(&p.id))).collect();
    for seg in n.split('.').filter(|s| s.len() > 1) {
        if let Some((id, _)) = ids.iter().find(|(_, k)| k == seg) {
            return Some(id.clone());
        }
        if let Some((id, _)) = ids.iter().find(|(_, k)| seg.len() == k.len() + 1 && seg.starts_with(|ch: char| ch.is_ascii_alphabetic()) && &seg[1..] == k) {
            return Some(id.clone());
        }
    }
    None
}

/// Short words for an ngspice failure ("timestep too small at 2.158 ms near Q1"), the parts it names and the time.
pub fn failure_summary(c: &Circuit, e: &bs_ngspice::NgError) -> (String, Vec<String>, Option<f64>) {
    let all: Vec<String> = std::iter::once(e.message.clone()).chain(e.log.iter().cloned()).flat_map(|l| l.split(" | ").map(|s| s.to_string()).collect::<Vec<_>>()).collect();
    let low = |s: &str| s.to_ascii_lowercase();
    if let Some(l) = all.iter().find(|l| low(l).contains("timestep too small")) {
        let time = l.split("time = ").nth(1).and_then(|s| s.split(',').next()).and_then(|s| s.trim().parse::<f64>().ok());
        let who = l.split("trouble with ").nth(1).map(|s| s.trim().to_string());
        let part = who.as_deref().and_then(|w| part_of_ngspice_name(c, w));
        let near = match (&part, &who) {
            (Some(p), _) => format!(" near {p}"),
            (None, Some(w)) => format!(" near {}", w.replace(['"', '\\'], "")),
            _ => String::new(),
        };
        let at = time.map(|t| format!(" at {}", eng(t, "s"))).unwrap_or_default();
        return (format!("timestep too small{at}{near}"), part.into_iter().collect(), time);
    }
    if let Some(l) = all.iter().find(|l| low(l).contains("singular matrix")) {
        let node = l.split("check node ").nth(1).map(|s| s.split_whitespace().next().unwrap_or("").to_string()).filter(|s| !s.is_empty());
        let part = node.as_deref().and_then(|w| part_of_ngspice_name(c, w));
        return (format!("singular matrix{}", node.map(|n| format!(" at node {n}")).unwrap_or_default()), part.into_iter().collect(), None);
    }
    let t = low(&all.join(" "));
    if t.contains("no convergence") || t.contains("iteration limit") || t.contains("operating point") || (t.contains("gmin stepping failed") && t.contains("source stepping failed")) {
        return ("no DC operating point (gmin and source stepping failed)".into(), vec![], None);
    }
    (crate::parse::shorten(&e.message, 160), vec![], None)
}

fn spice_src(id: &str) -> String {
    let up: String = id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect();
    if up.starts_with('V') || up.starts_with('I') {
        up
    } else {
        format!("V{up}")
    }
}

/// `.save` cards for an accurate deck: every node of the circuit itself and the current of each of its parts (`i(V1)`,
/// `@R1[i]`), never the nodes and sources inside the vendor subcircuits. Without them ngspice keeps every vector of
/// every subcircuit instance: the 15 INA240A1 + 5 TLV9062 demo returned 3856 vectors (3800 of them model internals,
/// 433 MB as JSON) where the circuit has 56. `ac`: device currents (`@R1[i]`) are not saved in an AC run (ngspice has
/// them for DC / transient only); source and inductor branches are.
///
/// A part's current is the current of its own element (`CB`, `L1`, `DD1`, the UI's spiceNames.ts `spiceElem`): the
/// elements the exporter adds inside a part are not saved. A capacitor's ESR resistor and an inductor's DCR carry the
/// part's own current again, and a MOSFET's gate capacitors and body diode or a transformer's coupling sources and
/// winding pieces are pieces of its model that no probe or result name reaches. The mains flyback example kept 27
/// such currents beside 90 vectors of its own, 5.16 million points each (1.1 GB). Every voltage source stays (a
/// circuit's sources, the probe taps, verify's sense sources, a transformer's sense sources).
pub fn save_cards(c: &Circuit, deck: &str, ac: bool) -> String {
    cards(&save_list(c, deck, ac))
}

/// `.save` lines for vectors in ngspice syntax (`v(out)`, `i(v1)`, `@r2[i]`), 12 per line.
fn cards(v: &[String]) -> String {
    let mut out = String::new();
    for chunk in v.chunks(12) {
        out.push_str(".save ");
        out.push_str(&chunk.join(" "));
        out.push('\n');
    }
    out
}

/// What [`save_cards`] saves, in ngspice syntax: the circuit's nets, then its element currents.
pub fn save_list(c: &Circuit, deck: &str, ac: bool) -> Vec<String> {
    save_list_inner(c, deck, ac, None)
}

/// [`save_list`] for a run whose deck build already exported the circuit ([`prepare_tapped_resolved`]): its element ids
/// are used as they are, instead of a second export pass only to learn which saved currents belong to the circuit's
/// parts.
pub fn save_list_with_ids(c: &Circuit, deck: &str, ac: bool, ids: &[String]) -> Vec<String> {
    save_list_inner(c, deck, ac, Some(ids))
}

fn save_list_inner(c: &Circuit, deck: &str, ac: bool, ids: Option<&[String]>) -> Vec<String> {
    let nets = bs_engine::export::spice_net_names(c);
    let mut tokens: BTreeSet<String> = BTreeSet::new();
    let mut saves: Vec<String> = vec![];
    let mut depth = 0usize;
    for line in deck.lines() {
        let l = line.trim();
        let low = l.to_ascii_lowercase();
        if low.starts_with(".subckt") {
            depth += 1;
            continue;
        }
        if low.starts_with(".ends") {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth > 0 || l.is_empty() || l.starts_with('*') || l.starts_with('.') || l.starts_with('+') {
            continue;
        }
        let mut it = l.split_whitespace();
        let Some(name) = it.next() else { continue };
        for t in it {
            tokens.insert(t.to_ascii_lowercase());
        }
        let lname = name.to_ascii_lowercase();
        match lname.as_bytes()[0] {
            b'v' | b'l' | b'e' | b'h' => saves.push(format!("i({lname})")),
            // (an R or C whose value is an expression of the circuit, `q='...v(a,0)...'` for a DC-bias capacitor, `r='...'`,
            // has no `[i]` vector in ngspice: saving it next to another device current crashed ngspice 47 with an
            // access violation, `bspice tran` died with exit 139)
            b'r' | b'c' if !ac && !behavioural_value(&low) => saves.push(format!("@{lname}[i]")),
            b'd' if !ac => saves.push(format!("@{lname}[id]")),
            _ => {}
        }
    }
    let mut v: Vec<String> = nets.iter().skip(1).filter(|n| tokens.contains(&n.to_ascii_lowercase())).map(|n| format!("v({n})")).collect();
    v.dedup();
    let own = match ids {
        Some(ids) => cleaned_elements(ids.iter().cloned()),
        None => part_elements(c),
    };
    v.extend(saves.into_iter().filter(|s| own_current(s, &own)));
    v
}

/// Whether the element line (lower case) gives its value as an expression of the circuit's own voltages or currents
/// (`q='..v(a,0)..'`, `c='..'`, `r='..i(v1)..'`, `time`), a behavioural R / C in ngspice.
fn behavioural_value(low: &str) -> bool {
    let body = low.split_whitespace().skip(3).collect::<Vec<_>>().join(" ");
    if !body.contains('\'') && !body.contains('{') {
        return false;
    }
    let b = body.as_bytes();
    let at_word = |i: usize| i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
    ["v(", "i(", "time", "q=", "@"].iter().any(|k| body.match_indices(k).any(|(i, _)| at_word(i)))
}

/// The deck ids of the circuit's parts, lower case and cleaned up as the exporter writes them (`bs_engine::export::elem`
/// without the letter).
fn part_elements(c: &Circuit) -> BTreeSet<String> {
    cleaned_elements(bs_engine::export::spice_ids(c))
}

/// [`part_elements`] of ids already computed by an export pass.
fn cleaned_elements(ids: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    ids.into_iter().map(|id| id.to_ascii_lowercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect()).collect()
}

/// Whether the saved vector `s` (`i(v1)`, `@rcb_esr[i]`) is the current of a part of the circuit (see [`save_list`]): a
/// voltage source, or an element named after a part, as `<id>` or `<letter><id>` (`r1`, `dd1` for a vendor-model
/// diode D1), or a transformer's winding inductor `l<id>_p` / `l<id>_s`.
fn own_current(s: &str, own: &BTreeSet<String>) -> bool {
    let name = s.strip_prefix("i(").and_then(|x| x.strip_suffix(')')).or_else(|| s.strip_prefix('@').and_then(|x| x.split('[').next())).unwrap_or(s);
    if name.starts_with('v') || own.contains(name) {
        return true;
    }
    let rest = &name[1.min(name.len())..];
    own.contains(rest) || (name.starts_with('l') && (rest.strip_suffix("_p").or_else(|| rest.strip_suffix("_s")).is_some_and(|id| own.contains(id))))
}

/// Values (points x vectors) above which a run saves only the probed signals: about 120 MB of result JSON. The
/// desktop UI receives the result as one JSON string, and V8 strings stop at about 512 MB (a 100 ms transient of the
/// ref-buffer demo at its 0.5 us step, 94 vectors, would be ~400 MB).
pub const SAVE_BUDGET: f64 = 6.0e6;

/// The `.save` list for a run of about `points` points: everything ([`save_list`]) when it fits [`SAVE_BUDGET`], else
/// only the vectors named in `probes` (the UI's probed signals, as result names `V(OUT)` / `I(R2)`), matched
/// case-insensitively. Returns (list, true when narrowed to the probes).
pub fn save_for_run(full: Vec<String>, probes: &[String], points: f64) -> (Vec<String>, bool) {
    if points * full.len() as f64 <= SAVE_BUDGET || probes.is_empty() {
        return (full, false);
    }
    let mut keep: Vec<String> = vec![];
    for p in probes {
        let u = p.to_ascii_lowercase();
        let hit = full.iter().find(|f| {
            let f = f.to_ascii_lowercase();
            if let Some(n) = u.strip_prefix("v(").and_then(|s| s.strip_suffix(')')) {
                return f == format!("v({n})");
            }
            if let Some(e) = u.strip_prefix("i(").and_then(|s| s.strip_suffix(')')) {
                return f == format!("i({e})") || f == format!("@{e}[i]") || f == format!("@{e}[id]");
            }
            false
        });
        if let Some(h) = hit {
            if !keep.contains(h) {
                keep.push(h.clone());
            }
        }
    }
    if keep.is_empty() || keep.len() >= full.len() {
        return (full, false);
    }
    (keep, true)
}

/// Points an analysis card produces, roughly: `.tran step stop` about stop / step (ngspice adds points at edges),
/// `.dc src a b st` (b - a) / st, `.ac dec n f1 f2` n per decade; 1 for anything else.
pub fn estimated_points(card: &str) -> f64 {
    // the analysis line is the last one (an `.options` line may come first)
    let t: Vec<&str> = card.lines().last().unwrap_or("").split_whitespace().collect();
    let n = |i: usize| t.get(i).and_then(|s| crate::text::spice_num(s)).unwrap_or(f64::NAN);
    let p = match t.first().map(|s| s.to_ascii_lowercase()) {
        Some(c) if c == ".tran" => 1.5 * n(2) / n(1),
        Some(c) if c == ".dc" => ((n(3) - n(2)) / n(4)).abs() + 1.0,
        Some(c) if c == ".ac" => n(2) * (n(4) / n(3)).log10().max(0.0) + 1.0,
        _ => 1.0,
    };
    if p.is_finite() { p.max(1.0) } else { 1.0 }
}

/// Accurate-mode Simulate: `.bsc` JSON -> vendor-model deck -> ngspice. `analysis`: op | tran |
/// ac | dc with `params` like the live Simulate (`stop`, `maxStep`, `source`, `fStart`, `fStop`,
/// `ptsPerDec`, `start`, `step`; `probes`: the probed signals as result names, kept alone when a long run would
/// otherwise return too much). Returns `{engine, analysis, netlist, waves, diags}` or Diags.
pub fn simulate_accurate(json: &str, analysis: &str, params: &serde_json::Value, base_dir: &Path) -> Result<serde_json::Value, Vec<Diag>> {
    // step 1 of the preparation the app shows (bs_ngspice::prep); cleared when the run ends
    let _prep = bs_ngspice::prep::Guard::start();
    // a model file that is not there fails at once, before the deck is prepared and retried (D05). The parts are
    // resolved once here and the deck build reuses that pass: the same errors, in the same order.
    let resolved = match bs_engine::load(json) {
        Ok(c) => {
            let r = resolve_vendor_parts(&c, base_dir);
            let missing = missing_model_files_from(&c, &r);
            if !missing.is_empty() {
                return Err(missing);
            }
            Some(r)
        }
        Err(_) => None,
    };
    let resolved = resolved.as_ref();
    if !matches!(analysis.to_ascii_lowercase().as_str(), "tran" | "transient") {
        return simulate_accurate_run(json, analysis, params, base_dir, resolved);
    }
    // the maximum step: a typed one (in the call or saved in the file) is used as it is. Auto (none given, or
    // `autoStep: true` with the app's resolved Auto value) uses the source limits only, and a run that fails in ngspice
    // runs once more at 0.3.8's step: the LM5116 buck example failed at 40 ns and ran at 1 us
    let given = |k: &str| params.get(k).is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()));
    let step_given = ["maxStep", "max_step", "tstep"].iter().any(|k| given(k));
    let auto_flag = params.get("autoStep").and_then(|v| v.as_bool()).unwrap_or(false);
    let Ok(c) = bs_engine::load(json) else { return simulate_accurate_run(json, analysis, params, base_dir, resolved) };
    let sim = c.file.sim.simulate.clone().unwrap_or_default();
    if !auto_flag && (step_given || sim.max_step.is_some()) {
        return simulate_accurate_run(json, analysis, params, base_dir, resolved);
    }
    let num = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(crate::text::spice_num)));
    let stop = num(params.get("stop").or(params.get("tstop"))).or(sim.stop);
    let step = if step_given { num(["maxStep", "max_step", "tstep"].iter().find_map(|k| params.get(*k))) } else { stop.map(|s| bs_engine::autostep::default_max_step_ngspice(&c, s)) };
    let (Some(stop), Some(step)) = (stop.filter(|s| *s > 0.0 && s.is_finite()), step.filter(|s| *s > 0.0 && s.is_finite())) else {
        return simulate_accurate_run(json, analysis, params, base_dir, resolved);
    };
    let mut p = params.clone();
    if !p.is_object() {
        p = serde_json::json!({});
    }
    p["maxStep"] = serde_json::json!(step);
    let first = match simulate_accurate_run(json, analysis, &p, base_dir, resolved) {
        Ok(v) => return Ok(v),
        Err(d) => d,
    };
    let old = bs_engine::autostep::step_038(stop);
    // (a run the memory budget stopped is not run again: a larger step does not make ngspice's edge points fewer)
    if first.iter().any(|d| d.message.contains("Simulation cancelled") || d.code == "E_MEMORY") || !(old > step * (1.0 + 1e-9)) {
        return Err(first);
    }
    p["maxStep"] = serde_json::json!(old);
    // in a fresh ngspice: after the failed run this process's ngspice may no longer load the deck (the LM5116 buck's
    // converted deck at 2 us: "Undefined parameter [l]" here, while a new process ran it)
    match bs_ngspice::in_fresh_workers(|| simulate_accurate_run(json, analysis, &p, base_dir, resolved)) {
        Ok(mut v) => {
            let d = Diag::warning(
                W_AUTO_STEP_FALLBACK,
                format!("The Auto maximum step ({}) failed in ngspice, so the run repeated at {}.", eng(step, "s"), eng(old, "s")),
                "Nothing to do if the result looks right.",
            );
            if let Some(a) = v.get_mut("diags").and_then(|x| x.as_array_mut()) {
                a.insert(0, serde_json::to_value(&d).unwrap_or(serde_json::Value::Null));
            } else {
                v["diags"] = serde_json::json!([d]);
            }
            Ok(v)
        }
        Err(again) => {
            let mut out = first;
            let why = again.iter().find(|d| d.severity == bs_engine::Severity::Error).or(again.first()).map(|d| d.message.clone()).unwrap_or_default();
            out.push(Diag::error(
                W_AUTO_STEP_FALLBACK,
                format!("The Auto maximum step ({}) failed in ngspice, and the run repeated at {} failed too: {why}", eng(step, "s"), eng(old, "s")),
                "The first error above names the cause.",
            ));
            Err(out)
        }
    }
}

/// An Auto maximum step that failed in ngspice and ran again at 0.3.8's step (simulate_accurate).
pub const W_AUTO_STEP_FALLBACK: &str = "W_AUTO_STEP_FALLBACK";

fn simulate_accurate_run(json: &str, analysis: &str, params: &serde_json::Value, base_dir: &Path, resolved: Option<&ResolvedVendor>) -> Result<serde_json::Value, Vec<Diag>> {
    let mut v = simulate_accurate_tapped(json, analysis, params, base_dir, resolved)?;
    // the probed pins' zero-volt sources go under the probes' names (`I(VBSPRB_Q1_2)` -> `I(Q1.b)`)
    if let Ok(c) = bs_engine::load(json) {
        name_taps(&mut v, &pin_taps(&c, &probe_names(params)));
    }
    Ok(v)
}

/// The result object of an ngspice run: `{engine, analysis, netlist, waves, diags}`. The waves' columns move into an open
/// `bs_cols::Scope` (NgWaves::into_value), so a run of gigabytes is not held twice.
fn ng_result(analysis: &str, netlist: impl serde::Serialize, w: bs_ngspice::NgWaves, diags: impl serde::Serialize) -> serde_json::Value {
    let mut v = serde_json::json!({ "engine": "ngspice", "analysis": analysis, "netlist": netlist, "diags": diags });
    // ngspice's TXL line is for transients only: its AC analysis passes nothing on (-233 dB behind one foot of cable)
    let txl = analysis == "ac" && v["netlist"].as_str().is_some_and(|t| t.to_ascii_lowercase().lines().any(|l| l.starts_with(".model") && l.contains(" txl(")));
    if let (true, Some(d)) = (txl, v["diags"].as_array_mut()) {
        d.push(serde_json::json!(Diag::warning(bs_engine::codes::E_MODEL, "AC result of this line is not reliable: its model has a shunt conductance.", "Use a transient run.")));
    }
    v["waves"] = w.into_value();
    v
}

/// `params.probes`: the probed signals as result names.
fn probe_names(params: &serde_json::Value) -> Vec<String> {
    match params.get("probes") {
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
        // `bspice tran --probes V(OUT),I(L1)` hands the list over as one text: split at the commas outside brackets
        // (an auto-named net holds one, `V(N@8,0)`), as the built-in engine's list is read
        Some(serde_json::Value::String(t)) => {
            let (mut out, mut depth, mut cur) = (vec![], 0i32, String::new());
            for ch in t.chars() {
                match ch {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    ',' if depth <= 0 => {
                        out.push(std::mem::take(&mut cur));
                        continue;
                    }
                    _ => {}
                }
                cur.push(ch);
            }
            out.push(cur);
            out.into_iter().map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()
        }
        _ => vec![],
    }
}

/// Renames the series of each tap's source in a run result (`waves.series`) to the tap's names (a copy per extra
/// name), in pin order after the other series, so a pin-0 lookup by the prefix `I(Q1.` finds pin 0 first. One pass over
/// the series, not a `remove` per tap (each remove shifted the rest: quadratic in the taps).
fn name_taps(v: &mut serde_json::Value, taps: &[PinTap]) {
    let Some(series) = v.get_mut("waves").and_then(|w| w.get_mut("series")).and_then(|s| s.as_array_mut()) else { return };
    let mut sorted: Vec<&PinTap> = taps.iter().collect();
    sorted.sort_by_key(|t| (t.part, t.pin));
    if sorted.is_empty() {
        return;
    }
    // the tap each source name belongs to, and a copy per extra name
    let mut want: std::collections::HashMap<String, usize> = std::collections::HashMap::with_capacity(sorted.len());
    for (i, t) in sorted.iter().enumerate() {
        want.entry(format!("i({})", t.src.to_ascii_lowercase())).or_insert(i);
    }
    let mut found: Vec<Option<serde_json::Value>> = (0..sorted.len()).map(|_| None).collect();
    let mut kept: Vec<serde_json::Value> = Vec::with_capacity(series.len());
    for s in series.drain(..) {
        let hit = s.get("name").and_then(|n| n.as_str()).and_then(|n| want.get(&n.to_ascii_lowercase()).copied());
        match hit {
            Some(i) if found[i].is_none() => found[i] = Some(s),
            _ => kept.push(s),
        }
    }
    *series = kept;
    for (t, s) in sorted.iter().zip(found) {
        let Some(s) = s else { continue };
        for n in &t.names {
            let mut x = s.clone();
            x["name"] = serde_json::json!(n);
            series.push(x);
        }
    }
}

fn simulate_accurate_tapped(json: &str, analysis: &str, params: &serde_json::Value, base_dir: &Path, resolved: Option<&ResolvedVendor>) -> Result<serde_json::Value, Vec<Diag>> {
    let c = bs_engine::load(json)?;
    let own_resolved;
    let resolved: &ResolvedVendor = match resolved {
        Some(r) => r,
        None => {
            own_resolved = resolve_vendor_parts(&c, base_dir);
            &own_resolved
        }
    };
    // Cadence-encrypted vendor models: the whole circuit runs in PSpice (crate::pspice), one engine per run
    if crate::pspice::needs_pspice_resolved(&c, resolved) {
        return crate::pspice::simulate_pspice_resolved(&c, analysis, params, base_dir, resolved);
    }
    let num = |keys: &[&str]| keys.iter().find_map(|k| params.get(*k)).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(crate::text::spice_num)));
    let text = |keys: &[&str]| keys.iter().find_map(|k| params.get(*k)).and_then(|v| v.as_str()).map(|s| s.to_string());
    let first_src = || c.parts.iter().find(|p| matches!(p.kind.as_str(), "vsin" | "vdc" | "vpulse" | "isin" | "idc")).map(|p| p.id.clone());
    let bad = |m: &str| vec![Diag::error(bs_engine::codes::E_PARAM, m.to_string(), "Pass the missing analysis parameter.")];
    // a value that is given and is not a number is an error, as in the built-in engine's path (bs_cli::sim::num_strict):
    // `stop: "abc"` silently ran to the file's stop time, and `stop: -1` reached ngspice as a card it cannot explain
    let strict = |keys: &[&str]| -> Result<Option<f64>, Vec<Diag>> {
        let Some((k, v)) = keys.iter().find_map(|k| params.get(*k).map(|v| (*k, v))) else { return Ok(None) };
        match v {
            serde_json::Value::Null => Ok(None),
            serde_json::Value::String(s) if s.trim().is_empty() => Ok(None),
            _ => num(&[k]).filter(|x| x.is_finite()).map(Some).ok_or_else(|| vec![Diag::error(bs_engine::codes::E_PARAM, format!("The {analysis} parameter `{k}` is {v}, which is not a finite number."), "Use a number, optionally with an SI suffix: 10m, 1u, 4.7k, 1meg.")]),
        }
    };
    let param_err = |m: String, fix: &str| vec![Diag::error(bs_engine::codes::E_PARAM, m, fix)];
    let (card, ac) = match analysis.to_ascii_lowercase().as_str() {
        "op" | "dc_op" => {
            // the setup's convergence aids: gmin stepping / source stepping off
            let off = |k: &str| text(&[k]).is_some_and(|s| s.eq_ignore_ascii_case("off"));
            let mut o = String::new();
            if off("gmin") {
                o.push_str(".options gminsteps=0\n");
            }
            if off("srcStep") {
                o.push_str(".options srcsteps=0\n");
            }
            (format!("{o}.op"), None)
        }
        "tran" | "transient" => {
            let sim = c.file.sim.simulate.clone().unwrap_or_default();
            let stop = strict(&["stop", "tstop"])?.or(sim.stop).ok_or_else(|| bad("Transient needs a stop time."))?;
            // no step given: the app's Auto maximum step, from the circuit (bs_engine::autostep)
            let step = strict(&["maxStep", "max_step", "tstep"])?.or(sim.max_step).unwrap_or_else(|| bs_engine::autostep::default_max_step_ngspice(&c, stop));
            if !(stop > 0.0 && stop.is_finite()) || !(step > 0.0 && step.is_finite()) {
                return Err(param_err(format!("Transient stop ({stop} s) and max step ({step} s) must both be positive and finite."), "Use a positive stop time and max step, for example stop 10m, max step 1u."));
            }
            // the setup's integration method (trap | gear | be = first-order gear) and "start from initial conditions";
            // without them in the call, the circuit file's sim.simulate.method / .uic
            let file_text = |k: &str| sim.extra.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
            let method = match text(&["method"]).or_else(|| file_text("method")).unwrap_or_default().to_ascii_lowercase().as_str() {
                "gear" => ".options method=gear\n",
                "be" | "euler" => ".options method=gear maxord=1\n",
                _ => "",
            };
            let yes = |v: Option<&serde_json::Value>| match v {
                Some(serde_json::Value::Bool(b)) => Some(*b),
                Some(serde_json::Value::String(s)) => Some(s.eq_ignore_ascii_case("yes") || s == "true"),
                _ => None,
            };
            // a circuit file that says uic needs it (no reliable operating point): the panel's "no" does not undo it
            let uic = yes(params.get("uic")) == Some(true) || yes(sim.extra.get("uic")) == Some(true);
            // sim.simulate.options: ngspice option assignments the circuit needs ("rshunt=1e10 reltol=1e-4"). Only
            // name=value words pass, so a file cannot add other cards (.control, shell) to the deck
            let opts: Vec<String> = file_text("options").map(|s| s.split_whitespace().filter(|w| option_word(w)).map(|w| w.to_string()).collect()).unwrap_or_default();
            let opts = if opts.is_empty() { String::new() } else { format!(".options {}\n", opts.join(" ")) };
            (format!("{method}{opts}.tran {} {} 0 {}{}", crate::text::fmt_num(step), crate::text::fmt_num(stop), crate::text::fmt_num(step), if uic { " uic" } else { "" }), None)
        }
        "ac" => {
            let src = text(&["source", "src"]).or_else(first_src).ok_or_else(|| bad("AC needs a source part."))?;
            let f1 = strict(&["fStart", "fstart", "f_start"])?.unwrap_or(1.0);
            let f2 = strict(&["fStop", "fstop", "f_stop"])?.unwrap_or(1e6);
            let ppd = strict(&["ptsPerDec", "ppd", "pts_per_dec"])?.unwrap_or(20.0);
            if !(f1 > 0.0 && f2 > f1) {
                return Err(param_err(format!("AC sweep needs 0 < fStart < fStop, got fStart {f1} Hz, fStop {f2} Hz."), "Use for example fStart 1, fStop 1meg."));
            }
            if ppd < 1.0 {
                return Err(param_err(format!("AC points per decade must be at least 1, got {ppd}."), "Use for example 20."));
            }
            (format!(".ac dec {} {} {}", ppd as u32, crate::text::fmt_num(f1), crate::text::fmt_num(f2)), Some(src))
        }
        "dc" => {
            let src = text(&["source", "src"]).ok_or_else(|| bad("DC sweep needs a source part."))?;
            let a = strict(&["start"])?.ok_or_else(|| bad("DC sweep needs start."))?;
            let b = strict(&["stop"])?.ok_or_else(|| bad("DC sweep needs stop."))?;
            let st = strict(&["step"])?.unwrap_or((b - a) / 100.0);
            if st == 0.0 || (b - a) / st < 0.0 {
                return Err(param_err(format!("DC sweep step {st} does not move from {a} to {b}."), "Use a non-zero step with the same sign as stop - start."));
            }
            // under the id the deck gives it (`v1` beside a `V1` is `V1_2`); the vendor parts are not in the exporter's list
            let mut rest = c.clone();
            rest.parts.retain(|p| !has_vendor_model(p));
            (format!(".dc {} {} {} {}", spice_src(&bs_engine::export::spice_id(&rest, &src)), crate::text::fmt_num(a), crate::text::fmt_num(b), crate::text::fmt_num(st)), None)
        }
        other => return Err(bad(&format!("Unknown analysis `{other}` (op, tran, ac, dc)."))),
    };
    // probed pins of multi-pin parts: a zero-volt source in series with each (pin_taps)
    let taps = pin_taps(&c, &probe_names(params));
    let Prepared { mut deck, mut diags, ids, .. } = prepare_tapped_resolved(&c, base_dir, ac.as_deref(), false, &taps, resolved)?;
    // a long run saves only the probed signals (params.probes, result names) so the result stays transferable
    let probes: Vec<String> = probe_names(params);
    let points = estimated_points(&card);
    let full = save_list_with_ids(&c, &deck, ac.is_some(), &ids);
    let total = full.len();
    // `keepAll`: the desktop app packs the result's columns (src-tauri packed.rs), so the JSON-size budget does not
    // apply and every vector is kept unless the user asked to keep less
    let keep_all = params.get("keepAll").and_then(|v| v.as_bool()).unwrap_or(false);
    // `keepLess`: the user chose Keep less (the app, after a run stopped at its memory limit or before a big run): only
    // the probed signals, each at every step, whatever the estimate says (ngspice's points are not known before the run)
    let keep_less = !keep_all && params.get("keepLess").and_then(|v| v.as_bool()).unwrap_or(false);
    let (mut list, narrowed) = if keep_all { (full, false) } else { save_for_run(full, &probes, if keep_less { f64::INFINITY } else { points }) };
    // the taps' currents are kept even when a long run keeps only the probes
    for t in &taps {
        let i = format!("i({})", t.src.to_ascii_lowercase());
        if narrowed && deck.lines().any(|l| l.split_whitespace().next().is_some_and(|f| f.eq_ignore_ascii_case(&t.src))) && !list.contains(&i) {
            list.push(i);
        }
    }
    if narrowed && keep_less {
        diags.push(Diag::warning(
            "W_SAVE_PROBES",
            format!("Keep less: only the {} probed signals were kept, each at every step, not all {total} nets and currents.", list.len()),
            "Click a net or part to add its trace. To keep every signal, shorten the run or raise the maximum step.",
        ));
    } else if narrowed {
        diags.push(Diag::warning(
            "W_SAVE_PROBES",
            format!("Long run (about {} points): only the {} probed signals were kept, not all {total} nets and currents.", points.round(), list.len()),
            "Click a net or part to add its trace, or shorten the run or raise the maximum step to keep everything.",
        ));
    }
    deck.push_str(&cards(&list));
    deck.push_str(&card);
    deck.push_str("
.end
");
    // the part ngspice names and the time it stopped go with the error (Diagnostics highlights the part)
    let fail = |e: &bs_ngspice::NgError| {
        let (_, parts, time) = failure_summary(&c, e);
        let mut d = Diag::error(bs_engine::codes::E_MODEL, format!("ngspice (accurate mode) failed: {}", if e.log.is_empty() { e.message.clone() } else { e.log.join(" | ") }), e.fix.clone()).with_parts(parts);
        d.time = time;
        d
    };
    // PSpice digital U-devices: ngspice's own ps-mode translation ignores the IO models and the digital
    // supply (0-3.3 V outputs); the conversion (crate::digital) honours them, so it runs first
    if deck.lines().any(crate::digital::is_udevice) {
        if let Ok(Prepared { deck: mut conv, diags: d2, .. }) = prepare_tapped_resolved(&c, base_dir, ac.as_deref(), true, &taps, resolved) {
            conv.push_str(&cards(&list));
            conv.push_str(&card);
            conv.push_str("\n.end\n");
            let first = bs_ngspice::run_ngspice(&conv, None);
            // Cancel during this run must not start the raw deck below
            if let Err(e) = &first {
                if is_final(&e) {
                    return Err(final_diag(&e));
                }
            }
            if let Ok(w) = first {
                let kept: Vec<Diag> = diags.iter().filter(|d| d.code == "W_SAVE_PROBES").cloned().collect();
                let mut diags = d2;
                diags.extend(kept);
                diags.push(Diag::warning(
                    bs_engine::codes::E_MODEL,
                    "PSpice digital U-devices ran as XSPICE digital primitives with their IO models.".to_string(),
                    "Nothing to do. docs/MODELS.md lists what is rewritten.",
                ));
                return Ok(ng_result(analysis, conv, w, diags));
            }
        }
    }
    let mut raw_head: Option<String> = None;
    let w = match bs_ngspice::run_ngspice(&deck, None) {
        Ok(w) => w,
        // the user pressed Cancel (bs_ngspice::cancel): say so, not "failed", and don't retry
        Err(e) if is_final(&e) => return Err(final_diag(&e)),
        Err(e) => {
            // the raw vendor text failed: run the converter's ngspice-native text (what validation calls `converted`)
            let Prepared { deck: mut conv, diags: d2, rules: conversions, .. } = prepare_tapped_resolved(&c, base_dir, ac.as_deref(), true, &taps, resolved)?;
            conv.push_str(&cards(&list));
            conv.push_str(&card);
            conv.push_str("\n.end\n");
            // a run that stalled at a switching edge stalls the converted text the same way: straight to the aided retry
            let same = same_deck(&deck, &conv);
            let second = if e.code == "NG_STALLED" || same { Err(e.clone()) } else { bs_ngspice::run_ngspice(&conv, None) };
            match second {
                Ok(w) => {
                    let kept: Vec<Diag> = diags.iter().filter(|d| d.code == "W_SAVE_PROBES").cloned().collect();
                    diags = d2;
                    diags.extend(kept);
                    let mut names: Vec<String> = conversions.iter().map(|(_, m, _, _)| m.clone()).collect();
                    names.dedup();
                    let models_txt = if names.is_empty() {
                        "the vendor model".to_string()
                    } else if names.len() > 3 {
                        format!("{} models", names.len())
                    } else {
                        names.join(", ")
                    };
                    let mut dialects: Vec<String> = conversions.iter().map(|(_, _, d, _)| d.clone()).collect();
                    dialects.dedup();
                    let dialect_txt = if dialects.is_empty() { "vendor".to_string() } else { dialects.join(" / ") };
                    let mut rules: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                    for (_, _, _, r) in &conversions {
                        for (k, v) in r {
                            *rules.entry(k.clone()).or_insert(0) += v;
                        }
                    }
                    let parts_txt = match conversions.len() {
                        0 => "the vendor model".to_string(),
                        1 => conversions[0].0.clone(),
                        n => format!("{n} parts"),
                    };
                    diags.push(Diag::warning(
                        "W_CONVERT",
                        format!(
                            "{parts_txt}: Simulate converted {models_txt} from {dialect_txt} syntax to ngspice: {}. The vendor text in the part is unchanged. The raw text stopped at {}.",
                            rules_text(&rules, &conv),
                            first_failure(&e)
                        ),
                        "Nothing to do. docs/MODELS.md lists what is rewritten.",
                    ));
                    // the raw text failed on its operating point: when the converted text's comes from ngspice's
                    // fallback, the DC state is looked for in both (settled_op)
                    let t = format!("{} {}", e.message, e.log.join(" ")).to_ascii_lowercase();
                    if t.contains("operating point") {
                        raw_head = deck.strip_suffix(&format!("{card}\n.end\n")).map(|h| h.to_string());
                    }
                    deck = conv;
                    w
                }
                Err(e2) if is_final(&e2) => return Err(final_diag(&e2)),
                Err(e2) => {
                    // a transient whose operating point cannot be found (vendor op-amp / current-sense models at 0 V
                    // common mode): run it again from 0 V, like a power-up, instead of failing
                    let op_failed = |x: &bs_ngspice::NgError| format!("{} {}", x.message, x.log.join(" ")).to_ascii_lowercase().contains("operating point");
                    let tail = format!("{card}\n.end\n");
                    // no DC operating point at all, ngspice's transient-op fallback stopped too (a user circuit of two
                    // OPA2990 followers and a TLV9061: "singular matrix", then "timestep too small"): the DC operating
                    // point by Newton iteration from a power-up of the circuit (dc_start), for op, tran and dc alike
                    if card.lines().last().is_some_and(|l| start_kind(l).is_some()) && (op_failed(&e) || op_failed(&e2)) {
                        for (text, converted) in [(&deck, false), (&conv, true)] {
                            if converted && same {
                                continue;
                            }
                            let Some(head) = text.strip_suffix(&tail) else { continue };
                            if let Some((run, w, note)) = dc_start(head, &card, None, true)? {
                                if converted {
                                    let kept: Vec<Diag> = diags.iter().filter(|d| d.code == "W_SAVE_PROBES").cloned().collect();
                                    diags = d2.clone();
                                    diags.extend(kept);
                                }
                                diags.extend(note);
                                return Ok(ng_result(analysis, run, w, diags));
                            }
                        }
                    }
                    if card.lines().last().is_some_and(|l| l.starts_with(".tran") && !l.ends_with(" uic")) && (op_failed(&e) || op_failed(&e2)) {
                        for (text, converted) in [(&deck, false), (&conv, true)] {
                            if converted && same {
                                continue;
                            }
                            let Some(head) = text.strip_suffix(&tail) else { continue };
                            let retry = format!("{head}{card} uic\n.end\n");
                            match bs_ngspice::run_ngspice(&retry, None) {
                                Ok(w) => {
                                    if converted {
                                        let kept: Vec<Diag> = diags.iter().filter(|d| d.code == "W_SAVE_PROBES").cloned().collect();
                                        diags = d2.clone();
                                        diags.extend(kept);
                                    }
                                    diags.push(Diag::warning(
                                        bs_engine::codes::E_MODEL,
                                        "ngspice found no DC operating point, so Simulate started the transient from 0 V.".to_string(),
                                        "Nothing to do. To start from 0 V every time, set Start from initial conditions to yes.",
                                    ));
                                    return Ok(ng_result(analysis, retry, w, diags));
                                }
                                Err(e3) if is_final(&e3) => return Err(final_diag(&e3)),
                                Err(_) => {}
                            }
                        }
                    }
                    // a convergence failure (timestep too small, no operating point): one more run with ngspice's
                    // standard convergence aids (aided_card), on the deck that failed that way. Only runs that failed
                    // every way above get here, so a circuit that already ran never changes
                    let fails: Vec<ConvFail> = [&e, &e2].iter().filter_map(|x| convergence_failure(x)).collect();
                    let mut aid_note: Option<Diag> = None;
                    let (text, converted) = if convergence_failure(&e).is_some() { (&deck, false) } else { (&conv, true) };
                    if let (Some(head), Some((aided, words))) = (text.strip_suffix(&tail), aided_card(&card, &fails)) {
                        let retry = format!("{head}{aided}\n.end\n");
                        let first = if converted { &e2 } else { &e };
                        let (why, parts, time) = failure_summary(&c, first);
                        match bs_ngspice::run_ngspice(&retry, None) {
                            Ok(w) => {
                                if converted {
                                    let kept: Vec<Diag> = diags.iter().filter(|d| d.code == "W_SAVE_PROBES").cloned().collect();
                                    diags = d2.clone();
                                    diags.extend(kept);
                                }
                                let tran = card.lines().last().is_some_and(|l| l.starts_with(".tran"));
                                let setup = if tran && fails.contains(&ConvFail::Timestep) {
                                    let step = card.lines().last().and_then(|l| l.split_whitespace().nth(4)).and_then(crate::text::spice_num).unwrap_or(0.0);
                                    let gear = if card.contains("method=gear") { "" } else { "Integration method to Gear and " };
                                    format!("To run this way from the start, set {gear}Maximum step to {} in Setup (F6).", eng(step / 10.0, "s"))
                                } else if fails.contains(&ConvFail::Stalled) {
                                    "To run this way from the start, add abstol=1e-9 vntol=1e-5 to the circuit's simulate options (sim.simulate.options).".to_string()
                                } else {
                                    "Check for nodes without a DC path to ground and for supplies outside the parts' ranges. The 1 TΩ shunts hide floating nodes.".to_string()
                                };
                                let mut d = Diag::warning(
                                    W_CONVERGENCE_AIDS,
                                    format!("ngspice stopped on the first run ({why}), so Simulate ran it again with convergence aids: {}. The result is from that run.", words.join(", ")),
                                    format!("Nothing to do if the result looks right. {setup}"),
                                )
                                .with_parts(parts);
                                // the Fix convergence button writes the same two settings into the setup
                                if tran && fails.contains(&ConvFail::Timestep) {
                                    let step = card.lines().last().and_then(|l| l.split_whitespace().nth(4)).and_then(crate::text::spice_num).unwrap_or(0.0);
                                    if step > 0.0 {
                                        d = d.with_apply(serde_json::json!({ "method": "gear", "maxStep": step / 10.0 }));
                                    }
                                }
                                d.time = time;
                                diags.push(d);
                                return Ok(ng_result(analysis, retry, w, diags));
                            }
                            Err(e3) if is_final(&e3) => return Err(final_diag(&e3)),
                            Err(e3) => {
                                aid_note = Some(Diag::error(
                                    W_CONVERGENCE_AIDS,
                                    format!("Simulate also ran it again with convergence aids ({}). ngspice stopped again: {}.", words.join(", "), failure_summary(&c, &e3).0),
                                    "See the likely cause in the Analysis view. The full ngspice log is in the first error.",
                                ));
                            }
                        }
                    }
                    // parts left out of the deck (no ngspice export: a dead-time block, a PWM generator) are the likely
                    // cause when the nets they drive float ("singular matrix: check node hin"): say so first
                    let mut out: Vec<Diag> = diags.iter().filter(|d| d.message.contains("it is left out of the accurate (ngspice) run")).cloned().collect();
                    out.extend([fail(&e), Diag::error(bs_engine::codes::E_MODEL, format!("The converted model failed too: {}", fail(&e2).message), e2.fix.clone())]);
                    out.extend(aid_note);
                    return Err(out);
                }
            }
        }
    };
    // an operating point from ngspice's transient-op fallback is the state 10 us after power-up, not the DC state of a
    // circuit that settles slower (settled_op)
    let (deck, w) = match settled_op(deck, &card, w, raw_head.as_deref())? {
        (deck, w, Some(note)) => {
            diags.push(note);
            (deck, w)
        }
        (deck, w, None) => (deck, w),
    };
    // trapezoidal ringing (trap_ringing): run it again with Gear, unless the setup chose the integration method
    if card.lines().last().is_some_and(|l| l.starts_with(".tran")) && !card.contains("method=") {
        if let Some((node, n)) = trap_ringing(&w) {
            let tail = format!("{card}\n.end\n");
            if let Some(head) = deck.strip_suffix(&tail) {
                let retry = format!("{head}.options method=gear\n{tail}");
                // the trapezoidal result is not held while the Gear run makes its own: side by side they held two long
                // runs (the mains flyback example: 2.3 GB of trapezoidal result beside the Gear run, 5.9 GB at the end).
                // The rare Gear failure runs the same trapezoidal deck again for the same result
                drop(w);
                match bs_ngspice::run_ngspice(&retry, None) {
                    Ok(w2) => {
                        diags.push(Diag::warning(
                            W_TRAP_RINGING,
                            format!("ngspice's trapezoidal integration rang at {node}, reversing at every time step, {n} steps in a row. That is numerical, not the circuit. Simulate ran it again with Gear. The result is from that run."),
                            "Nothing to do. To always use Gear, set the integration method in Setup (F6).",
                        ));
                        return Ok(ng_result(analysis, retry, w2, diags));
                    }
                    Err(e) if is_final(&e) => return Err(final_diag(&e)),
                    // Gear failed where trapezoidal ran: the trapezoidal result, and say it rings
                    Err(_) => {
                        let w = match bs_ngspice::run_ngspice(&deck, None) {
                            Ok(w) => w,
                            Err(e) if is_final(&e) => return Err(final_diag(&e)),
                            Err(e) => return Err(vec![fail(&e)]),
                        };
                        diags.push(Diag::warning(
                            W_TRAP_RINGING,
                            format!("ngspice's trapezoidal integration rang at {node}, reversing at every time step, {n} steps in a row. That is numerical, not the circuit. A Gear re-run failed, so the result still has it."),
                            "Set the integration method to Gear and a smaller maximum step in Setup (F6).",
                        ));
                        return Ok(ng_result(analysis, deck, w, diags));
                    }
                }
            }
        }
    }
    Ok(ng_result(analysis, deck, w, diags))
}

/// Diagnostic code: the operating point came from ngspice's transient-op fallback and Simulate ran that power-up
/// transient on until the circuit settled ([`settled_op`]).
pub const W_OP_SETTLED: &str = "W_OP_SETTLED";

/// The largest node-voltage difference between point `ka` of `a` and point `kb` of `b` over the circuit's own nets (no
/// subcircuit-internal nodes), when it is above `abs + rel * |v|`: `(signal, value in a, value in b)`.
pub fn op_difference(a: &bs_ngspice::NgWaves, ka: usize, b: &bs_ngspice::NgWaves, kb: usize, abs: f64, rel: f64) -> Option<(String, f64, f64)> {
    let mut best: Option<(String, f64, f64, f64)> = None;
    for s in &a.series {
        let n = s.name.as_str();
        let node = n.len() > 3 && n[..2].eq_ignore_ascii_case("v(") && n.ends_with(')') && !n.contains('.') && !n.contains(':') && !n.contains(',');
        if !node {
            continue;
        }
        let Some(t) = b.get(n) else { continue };
        let (Some(&va), Some(&vb)) = (s.values.get(ka), t.values.get(kb)) else { continue };
        if !va.is_finite() || !vb.is_finite() {
            continue;
        }
        let d = (va - vb).abs();
        if d > abs + rel * va.abs().max(vb.abs()) && best.as_ref().is_none_or(|x| d > x.3) {
            best = Some((n.to_string(), va, vb, d));
        }
    }
    best.map(|(n, a, b, _)| (n, a, b))
}

/// Did this operating point come from ngspice's transient-op fallback? ngspice tries Newton iteration, then gmin stepping,
/// then source stepping (ngspice CKTop), and when the last of them fails it runs a transient from power-up (all nodes at
/// 0 V, every source at its value) for 10 us and returns the state it reaches: the run succeeds after the warning that the
/// last enabled method failed.
pub fn from_transient_op(w: &bs_ngspice::NgWaves, card: &str) -> bool {
    let has = |s: &str| w.warnings.iter().any(|l| l.to_ascii_lowercase().contains(s));
    if card.contains("srcsteps=0") {
        !card.contains("gminsteps=0") && has("gmin stepping failed")
    } else {
        has("source stepping failed")
    }
}

/// The circuit's own independent sources (top level, outside every `.subckt`) at their DC value: `V1 a 0 DC 0.5 PULSE(...)`
/// becomes `V1 a 0 DC 0.5`, the value ngspice's operating point uses. Other lines are kept as they are.
pub fn dc_sources(deck: &str) -> String {
    const WAVES: &[&str] = &["pulse", "sin", "pwl", "exp", "sffm", "am", "trnoise", "trrandom"];
    let mut depth = 0usize;
    let mut out = String::with_capacity(deck.len());
    for l in deck.lines() {
        let low = l.trim_start().to_ascii_lowercase();
        let w = low.split_whitespace().next().unwrap_or("");
        if w == ".subckt" {
            depth += 1;
        } else if w == ".ends" {
            depth = depth.saturating_sub(1);
        }
        let mut line = l.to_string();
        if depth == 0 && (low.starts_with('v') || low.starts_with('i')) {
            let toks: Vec<&str> = low.split_whitespace().collect();
            if let Some(k) = toks.iter().position(|t| *t == "dc") {
                // the first token after `DC <value>` that starts a waveform: cut the line there
                let after_value = toks.iter().skip(k + 2).position(|t| WAVES.iter().any(|wv| t.starts_with(wv) && t[wv.len()..].starts_with(['(', ' ']) || *t == *wv));
                if let Some(j) = after_value {
                    let keep = k + 2 + j;
                    let mut cut = 0;
                    let mut seen = 0;
                    for (i, ch) in l.char_indices() {
                        let ws = ch.is_whitespace();
                        let prev_ws = i == 0 || l[..i].ends_with(char::is_whitespace);
                        if !ws && prev_ws {
                            if seen == keep {
                                cut = i;
                                break;
                            }
                            seen += 1;
                        }
                    }
                    if cut > 0 {
                        line = l[..cut].trim_end().to_string();
                    }
                }
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The analyses whose start is a DC operating point, and so ngspice's transient-op fallback.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Start {
    Op,
    Tran,
    Dc,
    Ac,
}

fn start_kind(last: &str) -> Option<Start> {
    let l = last.trim();
    if l == ".op" {
        Some(Start::Op)
    } else if l.starts_with(".tran") && !l.ends_with(" uic") {
        Some(Start::Tran)
    } else if l.starts_with(".dc ") {
        Some(Start::Dc)
    } else if l.starts_with(".ac ") {
        Some(Start::Ac)
    } else {
        None
    }
}

/// The deck without its `.save` cards, so that ngspice keeps every vector, the nodes inside the vendor subcircuits too.
fn save_everything(head: &str) -> String {
    head.lines().filter(|l| !l.trim_start().to_ascii_lowercase().starts_with(".save")).map(|l| format!("{l}\n")).collect()
}

/// `.nodeset` (or `.ic`) cards that hold every node voltage of point `k` of `w`, the nodes inside the vendor subcircuits
/// too. Newton iteration starts there. The circuit's own nodes alone are not enough: an OPA2990 stage given its exact
/// operating point on its own nodes fell back to ngspice's transient op again, and converged at once with every node.
pub fn state_cards(w: &bs_ngspice::NgWaves, k: usize, word: &str) -> String {
    let mut items: Vec<String> = vec![];
    for s in &w.series {
        let n = s.name.as_str();
        if !(n.len() > 3 && n[..2].eq_ignore_ascii_case("v(") && n.ends_with(')')) {
            continue;
        }
        let node = &n[2..n.len() - 1];
        if node.is_empty() || node == "0" || node.contains(['#', '(', ')', ',', '=', ' ', '{', '}']) {
            continue;
        }
        let Some(v) = s.values.get(k).copied().filter(|v| v.is_finite()) else { continue };
        items.push(format!("V({node})={v:e}"));
    }
    let mut out = String::new();
    for c in items.chunks(8) {
        out.push_str(word);
        out.push(' ');
        out.push_str(&c.join(" "));
        out.push('\n');
    }
    out
}

/// The circuit's own independent sources (top level) ramped from 0 to their DC value over `ramp` seconds:
/// `V1 a 0 DC 5` becomes `V1 a 0 DC 0 PWL(0 0 1m 5)`. Sources at 0 and values that are not numbers are kept.
pub fn ramp_sources(deck: &str, ramp: f64) -> String {
    let mut depth = 0usize;
    let mut out = String::with_capacity(deck.len() + 64);
    for l in deck.lines() {
        let low = l.trim_start().to_ascii_lowercase();
        let w = low.split_whitespace().next().unwrap_or("");
        if w == ".subckt" {
            depth += 1;
        } else if w == ".ends" {
            depth = depth.saturating_sub(1);
        }
        let mut line = l.to_string();
        if depth == 0 && (low.starts_with('v') || low.starts_with('i')) {
            let toks: Vec<&str> = l.split_whitespace().collect();
            // `V1 a 0 DC 5 ...`, or `V1 a 0 5`
            let dc = toks.iter().position(|t| t.eq_ignore_ascii_case("dc"));
            let at = dc.map(|k| k + 1).or(if toks.len() == 4 { Some(3) } else { None });
            if let Some(k) = at {
                if let Some(v) = toks.get(k).and_then(|t| crate::text::spice_num(t)).filter(|v| *v != 0.0 && v.is_finite()) {
                    let f = crate::text::fmt_num;
                    let mut t: Vec<String> = toks[..k].iter().map(|s| s.to_string()).collect();
                    if dc.is_none() {
                        t.push("DC".into());
                    }
                    t.push("0".into());
                    t.extend(toks[k + 1..].iter().map(|s| s.to_string()));
                    t.push(format!("PWL(0 0 {} {})", f(ramp), f(v)));
                    line = t.join(" ");
                }
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The deck with source `name` (top level) at `value`: where a DC sweep starts.
fn with_source_dc(deck: &str, name: &str, value: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut done = false;
    let mut out = String::with_capacity(deck.len());
    for l in deck.lines() {
        let low = l.trim_start().to_ascii_lowercase();
        let w = low.split_whitespace().next().unwrap_or("").to_string();
        if w == ".subckt" {
            depth += 1;
        } else if w == ".ends" {
            depth = depth.saturating_sub(1);
        }
        let mut line = l.to_string();
        if depth == 0 && !done && w.eq_ignore_ascii_case(name) {
            let mut toks: Vec<String> = l.split_whitespace().map(|s| s.to_string()).collect();
            match toks.iter().position(|t| t.eq_ignore_ascii_case("dc")) {
                Some(k) if k + 1 < toks.len() => toks[k + 1] = value.to_string(),
                _ if toks.len() >= 4 && crate::text::spice_num(&toks[3]).is_some() => toks[3] = value.to_string(),
                _ => return None,
            }
            line = toks.join(" ");
            done = true;
        }
        out.push_str(&line);
        out.push('\n');
    }
    done.then_some(out)
}

/// One `.op` run that starts Newton iteration at point `k` of `seed` ([`state_cards`]): the DC operating point, when
/// ngspice finds it without its transient-op fallback.
fn op_from(all: &str, op_card: &str, seed: &bs_ngspice::NgWaves, k: usize) -> Result<Option<bs_ngspice::NgWaves>, Vec<Diag>> {
    // Newton iteration (and gmin stepping) from the seed only: source stepping starts again from 0 V, where the seed is
    // lost, and took 63 s to fail on a user circuit of two OPA2990 followers and a TLV9061 (2.8 s without it)
    let card = format!(".options srcsteps=0\n{op_card}");
    let run = format!("{all}{}{card}\n.end\n", state_cards(seed, k, ".nodeset"));
    match bs_ngspice::run_ngspice(&run, None) {
        Ok(w) if !from_transient_op(&w, &card) => Ok(Some(w)),
        Ok(_) => Ok(None),
        Err(e) if is_final(&e) => Err(final_diag(&e)),
        Err(_) => Ok(None),
    }
}

/// A DC state of the circuit: by Newton iteration (an operating point ngspice converged on), or the end of a power-up
/// transient that settled where Newton iteration from it did not converge.
enum DcState {
    /// The `.op` result (every vector) and where Newton iteration started.
    Newton(bs_ngspice::NgWaves, String),
    /// The settled end state (every vector, one point) and the length of the power-up run.
    Settled(bs_ngspice::NgWaves, f64),
}

/// The last point of a transient as a one-point result (an operating point).
fn end_state(t: &bs_ngspice::NgWaves) -> bs_ngspice::NgWaves {
    let n = t.x.len();
    let series = t
        .series
        .iter()
        .filter(|s| !s.name.eq_ignore_ascii_case("time"))
        .map(|s| bs_ngspice::NgSeries { name: s.name.clone(), raw: s.raw.clone(), unit: s.unit.clone(), values: vec![s.values.get(n.saturating_sub(1)).copied().unwrap_or(f64::NAN)], imag: None })
        .collect();
    let mut w = bs_ngspice::NgWaves::default();
    w.analysis = "op".into();
    w.plot = t.plot.clone();
    w.series = series;
    w.warnings = t.warnings.clone();
    w
}

/// The DC operating point of `all` (a deck without analysis card that saves every vector, [`save_everything`]) where
/// ngspice's own `.op` falls back to its transient op. TI's macromodels (OPA2990, TLV9061: an integrator clamped by a
/// switch of 10 mohm / 1 Tohm over 10 mV) defeat Newton iteration from the usual start at some bias points in PSpice
/// too (PSpice 23.1 with its default options: "Convergence problem in bias point calculation" on an OPA2990 follower at
/// 2 V on 5 V with 10 kohm, and on a user circuit of two OPA2990 followers and a TLV9061), and in ngspice at more of
/// them. From a state near the answer Newton iteration converges, so it starts, in turn, from
/// 1. ngspice's own fallback state (10 us after power-up), every node,
/// 2. the end of a power-up transient with the circuit's sources ramped from 0 (over 1 ms, run 3 ms, then 10 ms, run
///    30 ms), Gear then trapezoidal (a step of every source at once stopped the user circuit's power-up at 0.93 us with
///    "timestep too small", ramped it ran in 0.9 s); the 30 ms one only when the 3 ms one did not switch,
/// 3. the power-up run on until it settles ([`settle_state`]), when `settle`.
fn find_dc_state(all: &str, op_card: &str, settle: bool) -> Result<(Option<DcState>, Option<bs_ngspice::NgWaves>), Vec<Diag>> {
    let run = format!("{all}{op_card}\n.end\n");
    let mut fallback = None;
    match bs_ngspice::run_ngspice(&run, None) {
        Ok(w) if !from_transient_op(&w, op_card) => return Ok((Some(DcState::Newton(w, "the usual start".into())), None)),
        Ok(w) => {
            if let Some(op) = op_from(all, op_card, &w, 0)? {
                return Ok((Some(DcState::Newton(op, "ngspice's fallback state (10 µs after power-up)".into())), Some(w)));
            }
            fallback = Some(w);
        }
        Err(e) if is_final(&e) => return Err(final_diag(&e)),
        Err(_) => {}
    }
    let src = dc_sources(all);
    let f = crate::text::fmt_num;
    let mut switching = false;
    for (ramp, stop) in [(1e-3, 3e-3), (1e-2, 3e-2)] {
        if switching {
            // the shorter power-up switched (more points than SETTLE_POINTS, settle_state's own rule for a circuit that
            // never settles) and Newton iteration from its end did not converge: a ten times longer one ends mid-cycle too.
            // FX5: the UC3843 boost and SEPIC examples' 30 ms power-ups took 143 s and 134 s (981,365 and 975,552 points)
            // before every Simulate, then Newton failed from them as well (0.7.1 went straight to the 0 V start)
            break;
        }
        let ramped = ramp_sources(&src, ramp);
        // Gear first: the end state is what counts, and trapezoidal integration crawled on a ramped OPA2990 supply (over
        // 100 s for 3 ms, where Gear took 0.2 s)
        for method in [".options method=gear\n", ""] {
            let run = format!("{ramped}{method}.tran {} {} 0 {} uic\n.end\n", f(stop / 1500.0), f(stop), f(stop / 300.0));
            match bs_ngspice::run_ngspice(&run, None) {
                Ok(t) if t.x.len() > 1 && t.x.last().is_some_and(|x| *x >= stop * 0.999) => {
                    if let Some(op) = op_from(all, op_card, &end_state(&t), 0)? {
                        return Ok((Some(DcState::Newton(op, format!("a power-up of the circuit (its sources ramped from 0 over {})", eng(ramp, "s")))), fallback));
                    }
                    switching = t.x.len() > SETTLE_POINTS;
                    break;
                }
                Ok(_) => {}
                // a helper run over the memory budget (it keeps every node and current: the UC3843 boost example's 30 ms
                // power-up made 981,365 points) is a start this circuit cannot have, not the end of the user's run: that
                // run is held to the budget itself (FX5)
                Err(e) if e.code == "NG_MEMORY" => break,
                Err(e) if is_final(&e) => return Err(final_diag(&e)),
                Err(_) => {}
            }
        }
    }
    let state = match if settle { settle_state(all)? } else { None } {
        Some((s, stop)) => match op_from(all, op_card, &s, 0)? {
            Some(op) => Some(DcState::Newton(op, format!("the settled power-up ({})", eng(stop, "s")))),
            None => Some(DcState::Settled(s, stop)),
        },
        None => None,
    };
    Ok((state, fallback))
}

/// The most points a settling power-up ([`settle_state`]) may make: more is a switching or oscillating circuit.
const SETTLE_POINTS: usize = 5000;

/// The power-up transient of `all` (its sources at their DC values from 0 s, uic) run on (0.1 s, 0.3 s, 1 s, 3 s, ...
/// up to 100 s) until its end state agrees with the end state of the run before it (1 s at the least): the settled
/// state (one point) and the length. None for a circuit that does not settle (oscillators, converters: many points).
fn settle_state(all: &str) -> Result<Option<(bs_ngspice::NgWaves, f64)>, Vec<Diag>> {
    // an operating point holds every source at its DC value: a pulse or sine source would make the run a waveform (a
    // 40 us pulse over 1 s is 25,000 periods) instead of a power-up that settles
    let head = dc_sources(all);
    // 0.1 s, 0.3 s, 1 s, 3 s, ... (steps of three: an OPA2990 circuit's 1 s and 3 s runs agree where its 10 s run stops
    // with "timestep too small" both ways), and nothing shorter than 1 s counts as settled: filters inside the models
    // are slow (100 ms in OPA2990, 50 ms in TLV9061), and an OPA2990 run of 3 ms agreed with one of 1 ms to 7 uV with
    // 0.33 mV still to go
    let lengths: Vec<f64> = (0..7).map(|i| 0.1 * (if i % 2 == 0 { 1.0 } else { 3.0 }) * 10f64.powi(i / 2)).collect();
    let mut prev: Option<bs_ngspice::NgWaves> = None;
    for &stop in &lengths {
        let f = crate::text::fmt_num;
        // the first steps from power-up are the hard ones: a short first step whatever the length (a 0.1 s run with a
        // 200 us first step stopped with "timestep too small" at 0.3 us where the 10 ms and 1 s runs went through)
        // trapezoidal first, then Gear: the end state is what counts, and each method stops on some of these power-ups
        // ("timestep too small": trapezoidal an OPA2990 run of 10 s at 8.8 s, which Gear ran in 237 points to the same
        // state within 5 uV, Gear another OPA2990 circuit's 1 s run at 1.6 us, which trapezoidal ran)
        let card = format!(".tran {} {} 0 {} uic\n.end\n", f((stop / 500.0).min(2e-6)), f(stop), f(stop / 50.0));
        let mut got = None;
        for method in ["", ".options method=gear\n"] {
            // a run past SETTLE_POINTS is a switching circuit, given up below once its run has ended: it is stopped there
            // now, as that run would be given up (FX5: the UC3843 boost example's 0.1 s power-up switched at 100 kHz for
            // minutes holding every node and current, and its projected size stopped the whole Simulate with E_MEMORY)
            match bs_ngspice::budget::with_max_points(SETTLE_POINTS as u64, || bs_ngspice::run_ngspice(&format!("{head}{method}{card}"), None)) {
                Ok(t) => {
                    got = Some(t);
                    break;
                }
                Err(e) if e.code == "NG_POINTS" || e.code == "NG_MEMORY" => return Ok(None),
                Err(e) if is_final(&e) => return Err(final_diag(&e)),
                Err(_) => {}
            }
        }
        let Some(t) = got else { continue };
        let n = t.x.len();
        // a switching or oscillating circuit makes many points and never settles
        if n < 3 || n > SETTLE_POINTS {
            return Ok(None);
        }
        let op = end_state(&t);
        // settled: the end state agrees with the end state of the run before (a third or a tenth as long), to 5 uV +
        // 5e-6 of each node's value (settled runs agree to 1 nV, a trapezoidal and a Gear run to 4 uV). Stillness over the
        // run's own last half is not enough: a slow filter inside a model (50 ms in TLV9061, 100 ms in OPA2990) moves its
        // output by 20 uV over the second half of a 1 ms run and by 0.9 mV more until it has settled, and a looser
        // 20 uV + 2e-5 took a 10 ms run of OPA2990 for settled with 0.3 mV still to go.
        let same = stop > 0.99 && prev.as_ref().is_some_and(|p| op_difference(&op, 0, p, 0, 5e-6, 5e-6).is_none());
        if same {
            return Ok(Some((op, stop)));
        }
        prev = Some(op);
    }
    Ok(None)
}

/// `w` with only the series named in `like` (the vectors the user's deck saves), or the circuit's own nodes and
/// currents when there is no `like`.
fn saved_like(mut w: bs_ngspice::NgWaves, like: Option<&bs_ngspice::NgWaves>) -> bs_ngspice::NgWaves {
    match like {
        Some(l) => w.series.retain(|s| l.series.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name))),
        None => w.series.retain(|s| !s.name.contains('.') && !s.name.contains('#')),
    }
    w.invalidate_name_index();
    w
}

/// The start of an operating point, a transient or a DC sweep when ngspice's own DC operating point is its transient-op
/// fallback (`ng`: that result) or failed (`ng` None): the DC operating point [`find_dc_state`] finds, run in the
/// user's deck `head` (no analysis card) with `card`. An operating point is that result. A transient or a DC sweep
/// starts Newton iteration there (`.nodeset` of every node), or is held there (`.ic`, no uic) where that falls back
/// again. `(deck that ran, result, warning)`. None when no DC state was found.
fn dc_start(head: &str, card: &str, ng: Option<&bs_ngspice::NgWaves>, settle: bool) -> Result<Option<(String, bs_ngspice::NgWaves, Option<Diag>)>, Vec<Diag>> {
    let lines: Vec<&str> = card.lines().collect();
    let Some((last, opts)) = lines.split_last() else { return Ok(None) };
    let Some(kind) = start_kind(last) else { return Ok(None) };
    let opts: String = opts.iter().map(|l| format!("{l}\n")).collect();
    // a DC sweep starts at its first value
    let op_head = match kind {
        Start::Dc => {
            let t: Vec<&str> = last.split_whitespace().collect();
            match (t.get(1), t.get(2)) {
                (Some(name), Some(v)) => match with_source_dc(head, name, v) {
                    Some(h) => h,
                    None => return Ok(None),
                },
                _ => return Ok(None),
            }
        }
        _ => head.to_string(),
    };
    let op_card = format!("{opts}.op");
    let (state, fallback) = find_dc_state(&save_everything(&op_head), &op_card, settle)?;
    let Some(state) = state else { return Ok(None) };
    let (seed, how, newton) = match state {
        DcState::Newton(w, how) => (w, how, true),
        DcState::Settled(w, stop) => (w, format!("a power-up of the circuit run on until it settled ({})", eng(stop, "s")), false),
    };
    let what = match kind {
        Start::Op => "DC operating point",
        Start::Tran => "DC operating point to start the transient from",
        Start::Dc => "DC operating point to start the DC sweep from",
        Start::Ac => "DC operating point to linearize the AC analysis at",
    };
    let first = match ng {
        Some(_) => "Its fallback, the state 10 µs after power-up, is not the DC state of this circuit",
        None => "Its fallback, a transient from power-up, stopped as well",
    };
    let fix = "Nothing to do if the result looks right. TI op-amp models need this at some bias points in PSpice too, and slow parts of a circuit (a large capacitor behind a resistor, a slow filter inside a model) settle later than the 10 µs ngspice waits.";
    let end = match kind {
        Start::Op => "",
        Start::Tran => ", and the transient starts there",
        Start::Dc => ", and the sweep starts there",
        Start::Ac => ", and the AC analysis is linearized there",
    };
    let found = if newton { format!("Simulate found it by Newton iteration from {how}{end}") } else { format!("Simulate shows the end of {how}{end}. Newton iteration from there did not converge either") };
    // the warning names the node of the circuit that moved most between ngspice's fallback state and the DC state (both
    // operating points), when it moved by more than 10 mV + 1 %. Without a fallback state (ngspice failed) it always
    // comes, with the first node's value
    let note = || -> Option<Diag> {
        // where ngspice's own run started: for a transient or a DC sweep its first point (`ng`), for an operating point
        // its fallback state in this text, else in the text that ran first (`ng`: the converted text's, when this is
        // the raw text and its own operating point failed). An AC result holds no operating point
        let fb = match kind {
            Start::Op => fallback.as_ref().or(ng),
            Start::Tran | Start::Dc => ng.or(fallback.as_ref()),
            Start::Ac => fallback.as_ref(),
        };
        match (ng, fb) {
            (Some(_), Some(fb)) => op_difference(fb, 0, &seed, 0, 0.01, 0.01).map(|(sig, va, vb)| {
                Diag::warning(W_OP_SETTLED, format!("ngspice found no {what} by Newton iteration, gmin stepping or source stepping. {first}: {sig} was {} there. {found}: {sig} is {}.", eng(va, "V"), eng(vb, "V")), fix)
            }),
            (Some(_), None) => None,
            (None, _) => {
                let sig = seed.series.iter().find(|s| s.name.len() > 3 && s.name[..2].eq_ignore_ascii_case("v(") && !s.name.contains('.')).map(|s| (s.name.clone(), s.values.first().copied().unwrap_or(f64::NAN)));
                let at = sig.map(|(n, v)| format!(" ({n} is {} there)", eng(v, "V"))).unwrap_or_default();
                Some(Diag::warning(W_OP_SETTLED, format!("ngspice found no {what} by Newton iteration, gmin stepping or source stepping. {first}. {found}{at}."), fix))
            }
        }
    };
    let tail = format!("{card}\n.end\n");
    match kind {
        Start::Op => {
            // the result in the user's deck (its .save list)
            let run = format!("{head}{}{tail}", state_cards(&seed, 0, ".nodeset"));
            if newton {
                match bs_ngspice::run_ngspice(&run, None) {
                    Ok(w) if !from_transient_op(&w, card) => {
                        let d = note();
                        return Ok(Some((run, w, d)));
                    }
                    Ok(_) => {}
                    Err(e) if is_final(&e) => return Err(final_diag(&e)),
                    Err(_) => {}
                }
            }
            let d = note();
            let op = saved_like(seed, ng);
            Ok(Some((run, op, d)))
        }
        Start::Tran | Start::Dc | Start::Ac => {
            // Newton iteration from the state, else the start held at it (`.ic` holds the operating point of a
            // transient or a DC sweep, not of an AC analysis)
            let words: &[(&str, bool)] = if kind == Start::Ac { &[(".nodeset", true)] } else { &[(".nodeset", true), (".ic", false)] };
            for &(word, check) in words {
                let run = format!("{head}{}{tail}", state_cards(&seed, 0, word));
                match bs_ngspice::run_ngspice(&run, None) {
                    Ok(w) if !check || !from_transient_op(&w, card) => {
                        let d = note();
                        return Ok(Some((run, w, d)));
                    }
                    Ok(_) => {}
                    Err(e) if is_final(&e) => return Err(final_diag(&e)),
                    Err(_) => {}
                }
            }
            Ok(None)
        }
    }
}

/// An analysis whose DC start came from ngspice's transient-op fallback ([`from_transient_op`]): its start is the state
/// 10 us after power-up, not the DC state of a circuit that settles slower or that Newton iteration did not reach. A TI
/// OPA2990 whose 21 V supply comes through 100 ohm onto 3.3 uF (330 us) gave 21 V x (1 - exp(-10 us / 330 us)) = 0.63 V
/// on its supply pin, 204 mA in the resistor and the capacitors, where the DC state has 20.97 V and 0.25 mA (2 x 120 uA
/// quiescent current and the loads), and a transient started at 0.63 V and charged the rail during the run. The start
/// is the DC operating point [`dc_start`] finds. `(deck that ran, result, warning when the start moved by more than
/// 10 mV + 1 %)`. Without one, ngspice's answer stands, with a warning when one of the circuit's own capacitors still
/// carries current in it.
fn settled_op(deck: String, card: &str, w: bs_ngspice::NgWaves, raw_head: Option<&str>) -> Result<(String, bs_ngspice::NgWaves, Option<Diag>), Vec<Diag>> {
    let last = card.lines().last().unwrap_or("").trim();
    if start_kind(last).is_none() || !from_transient_op(&w, card) {
        return Ok((deck, w, None));
    }
    let tail = format!("{card}\n.end\n");
    let Some(head) = deck.strip_suffix(&tail).map(|h| h.to_string()) else { return Ok((deck, w, None)) };
    // with the raw text to try as well, the long settling runs are left to it
    if let Some(found) = dc_start(&head, card, Some(&w), raw_head.is_none())? {
        return Ok(found);
    }
    // `deck` is the converted text and the vendor's raw text failed on its operating point: the raw text's DC state (a
    // user circuit of two OPA2990 followers and a TLV9061: the converted text's power-ups stopped at 30 us with
    // "timestep too small" at an output clamp switch, the raw text's ran)
    if let Some(raw) = raw_head {
        if let Some(found) = dc_start(raw, card, Some(&w), true)? {
            return Ok(found);
        }
    }
    // no DC state found: ngspice's answer stands, and when one of the circuit's own capacitors still carries current in
    // its start, it is no DC state, so say so
    let cap = w
        .series
        .iter()
        .filter(|s| s.raw.len() > 5 && s.raw[..2].eq_ignore_ascii_case("@c") && s.raw.to_ascii_lowercase().ends_with("[i]"))
        .filter_map(|s| s.values.first().map(|v| (s.raw[1..s.raw.len() - 3].to_ascii_uppercase(), v.abs())))
        .filter(|(_, i)| i.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let note = cap.filter(|(_, i)| *i > 1e-6).map(|(id, i)| {
        Diag::warning(
            W_OP_SETTLED,
            format!(
                "ngspice found no DC operating point. The result starts from the state 10 µs after power-up, not a DC state: {id} still carries {}. Simulate found no DC state from power-up either.",
                eng(i, "A")
            ),
            "Treat the start as unsettled. A transient from power-up shows where the circuit goes.",
        )
        .with_parts([id])
    });
    Ok((deck, w, note))
}

#[cfg(test)]
mod tests {
    /// The vendor question asked on the parsed file ([`super::needs_accurate_file`]) is the one asked on the circuit
    /// `bs_engine::parse` builds ([`super::needs_accurate`]) for every shape a deck takes it: a vendor subcircuit, a
    /// discrete vendor `.model`, a part with its own text, a bypassed part (which leaves the netlist), an inline sheet and
    /// a file with power flags (both of which the netlist flattens), and a plain circuit.
    #[test]
    fn the_vendor_question_on_the_file_is_the_one_on_the_parsed_circuit() {
        let cases: &[(&str, bool)] = &[
            (r#"{"bsc":1,"parts":[]}"#, false),
            (r#"{"bsc":1,"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}},{"id":"G","type":"gnd","pins":[[0,4]]}]}"#, false),
            // a vendor subcircuit (accurate-only kind)
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"BUF","lib":"v.lib"}}]}"#, true),
            // a discrete part with a vendor .model card
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"model":"DV","lib":"v.lib"}}]}"#, true),
            // a catalog model id, a model only in the catalog
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"model":"DV","modelId":"1N4148"}}]}"#, true),
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"modelId":"1N4148"}}]}"#, true),
            // the edited copy of a model is its own vendor definition
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"npn","pins":[[0,0]],"p":{"model":"Q","modelText":".model Q npn"}}]}"#, true),
            // a bypassed part leaves the netlist, so it cannot ask for the accurate path
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"BUF","lib":"v.lib"},"bypass":"open"}]}"#, false),
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"model":"DV","lib":"v.lib"},"bypass":"short"}]}"#, false),
            // ... except where the bypass is an error and the part stays in the circuit
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0],[8,0],[8,4]],"p":{"model":"BUF","lib":"v.lib"},"bypass":"short"}]}"#, true),
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"BUF","lib":"v.lib"},"bypass":"opne"}]}"#, true),
            (r#"{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"BUF","lib":"v.lib"},"bypass":null}]}"#, true),
            // a part whose loss model is on is an ideal switch: its vendor model does not run
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"model":"DV","lib":"v.lib","loss_model":1}}]}"#, false),
            (r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[8,0]],"p":{"model":"DV","lib":"v.lib","loss_model":0}}]}"#, true),
            // power flags make a file hierarchical (the netlist flattens it) without changing a part
            (r#"{"bsc":1,"power":[{"net":"VCC","at":[0,0]}],"parts":[{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}]}"#, false),
            // an inline sheet carries its own parts into the netlist
            (r#"{"bsc":1,"parts":[],"sheets":[{"id":"S1","name":"s","at":[0,0],"size":[8,6],"pins":[],"doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}]}}]}"#, false),
            (r#"{"bsc":1,"parts":[],"sheets":[{"id":"S1","name":"s","at":[0,0],"size":[8,6],"pins":[],"doc":{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"BUF","lib":"v.lib"}}]}}]}"#, true),
        ];
        for (json, want) in cases {
            let f = bs_engine::circuit::parse_file(json).unwrap_or_else(|d| panic!("{json}: {d:#?}"));
            let c = bs_engine::parse(json).unwrap_or_else(|d| panic!("{json}: {d:#?}"));
            assert_eq!(super::needs_accurate_file(&f), *want, "the file: {json}");
            assert_eq!(super::needs_accurate(&c), *want, "the circuit: {json}");
        }
    }

    #[test]
    fn export_deck_holds_the_vendor_definition() {
        let dir = std::env::temp_dir().join(format!("bs_export_deck_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.subckt BUF in out vcc vee\nE1 out 0 in 0 1\nR1 vcc vee 10k\n.ends\n").unwrap();
        let json = r#"{"bsc":1,"name":"x","sim":{},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"G1","type":"gnd","pins":[[0,4]]},
          {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,4],[0,4]],"p":{"model":"BUF","lib":"v.lib","pinmap":[0,1,2,3]}}],"wires":[],"labels":[],"probes":[]}"#;
        let deck = super::export_deck_json(json, &dir).unwrap().expect("a vendor part needs the deck");
        assert!(deck.to_ascii_uppercase().contains(".SUBCKT BUF"), "{deck}");
        assert!(!deck.contains("not exported"), "{deck}");
        let plain = r#"{"bsc":1,"name":"x","sim":{},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"G1","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[],"probes":[]}"#;
        assert!(super::export_deck_json(plain, &dir).unwrap().is_none());
        // UX-5: no ground is not a vendor-model problem; the plain export names it
        let nognd = r#"{"bsc":1,"name":"x","sim":{},"parts":[{"id":"R1","type":"res","pins":[[0,0],[8,0]],"p":{"r":1000}}],"wires":[],"labels":[],"probes":[]}"#;
        assert!(super::export_deck_json(nognd, &dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The size a part sets goes on the instance line of its `.model` card (it was left out: W=200u L=2u ran as 100u / 100u). A diode's and a
    /// VDMOS's `m` is the grading coefficient and stays off the line, and a VDMOS gets no W and L.
    #[test]
    fn the_size_of_a_part_goes_on_the_instance_line() {
        let line = |ty: &str, card: &str, p: &str| {
            let json = format!(r#"{{"bsc":1,"name":"t","sim":{{}},"parts":[{{"id":"G","type":"gnd","pins":[[0,8]]}},{{"id":"A1","type":"{ty}","pins":[[0,0],[0,4],[0,8]],"p":{{"model":"CX","modelText":"{card}"{p}}}}}],"wires":[],"labels":[],"probes":[]}}"#);
            let json = if ty == "diode" { json.replace("[0,0],[0,4],[0,8]", "[0,0],[0,8]") } else { json };
            let deck = super::export_deck_json(&json, std::path::Path::new(".")).unwrap().expect("a card of its own needs the deck");
            let l = deck.lines().find(|l| l.split_whitespace().any(|w| w == "CX") && !l.starts_with(['.', '*'])).unwrap_or_else(|| panic!("{deck}"));
            l.split_once(" CX").unwrap().1.trim().to_string()
        };
        let mos = ".model CX NMOS(LEVEL=1 VTO=1 KP=100u)";
        assert_eq!(line("nmos", mos, r#","w":2e-4,"l":2e-6"#), "L=2e-6 W=2e-4");
        // typed with a unit
        let typed = line("nmos", mos, r#","w":"200u","l":"2u""#);
        let got: Vec<f64> = typed.split(' ').map(|t| t.split_once('=').unwrap().1.parse().unwrap()).collect();
        assert!(got.len() == 2 && (got[0] / 2e-6 - 1.0).abs() < 1e-9 && (got[1] / 2e-4 - 1.0).abs() < 1e-9, "{typed}");
        assert_eq!(line("nmos", mos, r#","w":1e-5,"ad":1e-10,"as":0,"pd":2e-5,"ps":3e-5,"nrd":0.5,"nrs":0,"m":4"#), "W=1e-5 AD=1e-10 AS=0e0 PD=2e-5 PS=3e-5 NRD=5e-1 NRS=0e0 M=4e0");
        // the instance wins over the card, as in SPICE
        assert_eq!(line("pmos", ".model CX PMOS(LEVEL=1 VTO=-1 W=5u L=1u)", r#","w":7e-6"#), "W=7e-6");
        // nothing set, nothing written
        assert_eq!(line("nmos", mos, r#","vto":1,"kp":1e-4"#), "");
        assert_eq!(line("nmos", ".model CX VDMOS(VTO=2 KP=10 M=0.5)", r#","w":2e-4,"l":2e-6,"m":0.5"#), "");
        assert_eq!(line("nmos", mos, r#","vdmos":1,"w":2e-4,"l":2e-6,"m":0.5"#), "");
        assert_eq!(line("diode", ".model CX D(IS=1e-14 M=0.4)", r#","m":0.4,"area":7"#), "AREA=7e0");
        assert_eq!(line("npn", ".model CX NPN(BF=100)", r#","area":10,"mult":2"#), "AREA=1e1 M=2e0");
        assert_eq!(line("njf", ".model CX NJF(VTO=-2)", r#","area":5"#), "AREA=5e0");
    }

    /// Level 1 by hand: Id = KP / 2 * W / L * (Vgs - VTO)^2 = 80 mA at 5 V.
    #[test]
    fn a_transistor_with_a_card_runs_with_its_width_and_length() {
        bs_ngspice::require_ngspice!();
        let json = r#"{"bsc":1,"name":"t","sim":{},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{"v":5}},{"id":"G","type":"gnd","pins":[[0,8]]},{"id":"R1","type":"res","pins":[[0,0],[8,0]],"p":{"r":1}},
          {"id":"M1","type":"nmos","pins":[[8,0],[0,0],[0,8]],"p":{"model":"CMN","w":2e-4,"l":2e-6,"modelText":".model CMN NMOS(LEVEL=1 VTO=1 KP=100u)"}}],"wires":[],"labels":[{"name":"D","at":[8,0]}],"probes":[]}"#;
        let r = super::simulate_accurate(json, "op", &serde_json::json!({}), std::path::Path::new(".")).unwrap();
        let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
        let v = w.get("V(D)").unwrap().values[0];
        assert!(((5.0 - v) - 0.08).abs() < 1e-4, "drain at {v} V behind 1 Ohm");
    }

    /// Which pins of a thermal model are held at 25 degC when the symbol leaves them out.
    #[test]
    fn the_case_of_a_thermal_model_is_held() {
        let held = |pins: &str| {
            let p: Vec<String> = pins.split(' ').map(|s| s.to_string()).collect();
            (0..p.len()).filter(|&k| super::held_at_25(&p, k)).map(|k| p[k].clone()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(held("drain gate source Tj Tcase"), "Tcase");
        assert_eq!(held("drain gate source Tj Ttop Tbottom"), "Ttop Tbottom");
        assert_eq!(held("drain gate source Tj Tsolder_joint"), "Tsolder_joint");
        assert_eq!(held("drain gate source Tj Tpad"), "Tpad");
        assert_eq!(held("d g s Tj"), "Tj");
        // an IC computes its own junction temperature, and a GaN transistor its own rise
        assert_eq!(held("CL DIAG_EN GND IN OUT VS TH TJ"), "");
        assert_eq!(held("gatein drainin sourcein T1"), "");
        let json = r#"{"bsc":1,"name":"t","sim":{},"parts":[{"id":"G","type":"gnd","pins":[[0,8]]},{"id":"M1","type":"nmos","pins":[[0,0],[0,4],[0,8]],"p":{"model":"TX","pinmap":[0,1,2],
          "modelText":".subckt TX drain gate source Tj Ttop Tbottom\nR1 drain source 1k\nR2 gate source 1k\nR3 Tj Ttop 1\nR4 Tj Tbottom 1\n.ends"}}],"wires":[],"labels":[],"probes":[]}"#;
        let deck = super::export_deck_json(json, std::path::Path::new(".")).unwrap().unwrap();
        assert!(deck.contains("VM1_TC4 M1_nc4 0 25") && deck.contains("VM1_TC5 M1_nc5 0 25") && deck.contains("RM1_NC3 M1_nc3 0 1e9"), "{deck}");
    }

    /// The written netlist is the deck Simulate runs: a `.control` block in a part's own model text (inside its
    /// subcircuit and after it) is a comment there too, and the subcircuit itself stays.
    #[test]
    fn export_deck_leaves_out_control_blocks() {
        let dir = std::env::temp_dir().join(format!("bs_export_ctl_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = ".subckt LOAD a b\nR1 a b 4k\n.control\necho inside\n.endc\n.ends\n.control\necho after\n.endc\n";
        let json = format!(r#"{{"bsc":1,"name":"t","sim":{{}},"parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{{"v":8}}}},{{"id":"G","type":"gnd","pins":[[0,8]]}},
          {{"id":"U1","type":"subckt","pins":[[0,0],[0,8]],"p":{{"model":"LOAD","pinmap":[0,1],"modelText":{}}}}}],"wires":[],"labels":[],"probes":[]}}"#, serde_json::to_string(text).unwrap());
        let deck = super::export_deck_json(&json, &dir).unwrap().expect("a part with its own model text needs the deck");
        // ngspice runs the lines from a `.control` card to `.endc` as commands (first word, any case, any indent)
        let card = |l: &str| l.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        assert!(!deck.lines().any(|l| card(l).starts_with(".control") || card(l).starts_with(".endc") || card(l) == "echo"), "{deck}");
        assert!(deck.lines().any(|l| l.trim() == "R1 a b 4k") && deck.contains("XU1"), "{deck}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Probed pins of multi-pin parts get a zero-volt source in series with that pin only: a vendor subcircuit pin (after
    /// its pin map), a vendor .model transistor and a built-in transistor the exporter writes; asked by name or number.
    #[test]
    fn probed_pins_are_tapped_in_series() {
        let dir = std::env::temp_dir().join(format!("bs_pin_taps_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.subckt BUF in out vcc vee\nE1 out 0 in 0 1\nR1 vcc vee 10k\n.ends\n.model QV NPN(BF=200)\n").unwrap();
        let json = r#"{"bsc":1,"name":"x","sim":{},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"G1","type":"gnd","pins":[[0,4]]},
          {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,4],[2,4]],"p":{"model":"BUF","lib":"v.lib","pinmap":[0,1,3,2]}},
          {"id":"Q2","type":"npn","pins":[[8,0],[0,0],[0,4]],"p":{"model":"QV","lib":"v.lib"}},
          {"id":"Q1","type":"npn","pins":[[8,0],[0,0],[0,4]],"p":{}}],"wires":[],"labels":[],
          "probes":[{"label":"I b","kind":"i","part":"Q1","pin":1},{"label":"I vee","kind":"i","part":"U1","pin":3}]}"#;
        let c = bs_engine::load(json).unwrap();
        let taps = super::pin_taps(&c, &["I(Q2.e)".into(), "I(Q1.2)".into(), "I(R9.a)".into(), "V(OUT)".into()]);
        let got: Vec<(String, usize, Vec<String>)> = taps.iter().map(|t| (c.parts[t.part].id.clone(), t.pin, t.names.clone())).collect();
        assert_eq!(
            got,
            vec![("Q2".into(), 2, vec!["I(Q2.e)".to_string()]), ("Q1".into(), 1, vec!["I(Q1.2)".to_string(), "I(Q1.b)".to_string()]), ("U1".into(), 3, vec!["I(U1.4)".to_string()])]
        );
        let (deck, diags) = super::prepare_tapped(&c, &dir, None, false, &taps).unwrap();
        let low = deck.to_ascii_lowercase();
        let line = |first: &str| low.lines().find(|l| l.split_whitespace().next() == Some(first)).unwrap_or_else(|| panic!("no {first} in {deck}")).to_string();
        // built-in Q1: base (pin 2) through the source, collector and emitter as they were
        assert_eq!(line("vbsprb_q1_2"), "vbsprb_q1_2 n_0_0 vbsprb_q1_2_n 0");
        assert!(line("q1").starts_with("q1 n_8_0 vbsprb_q1_2_n 0 "), "{deck}");
        // vendor .model Q2: emitter (ground) through the source
        assert_eq!(line("vbsprb_q2_3"), "vbsprb_q2_3 0 vbsprb_q2_3_n 0");
        assert!(line("qq2").starts_with("qq2 n_8_0 n_0_0 vbsprb_q2_3_n "), "{deck}");
        // subcircuit U1: part pin 4 is subcircuit pin 3 (vcc) by the pin map; part pin 3 (vee, ground) stays as it was
        assert_eq!(line("vbsprb_u1_4"), "vbsprb_u1_4 n_2_4 vbsprb_u1_4_n 0");
        assert_eq!(line("xu1"), "xu1 n_0_0 n_8_0 vbsprb_u1_4_n 0 buf");
        assert!(!diags.iter().any(|d| d.message.contains("not available")), "{diags:?}");
        // the series of a source goes under the probes' names, in pin order after the rest
        let mut v = serde_json::json!({"waves": {"series": [{"name": "I(VBSPRB_Q1_2)", "values": [1.0]}, {"name": "V(OUT)", "values": [2.0]}]}});
        super::name_taps(&mut v, &taps);
        let names: Vec<&str> = v["waves"]["series"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["V(OUT)", "I(Q1.2)", "I(Q1.b)"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Edit a copy of this model": p.modelText runs instead of the vendor file, which is not touched; the text comes back
    /// from model_text_json; a warning says the copy ran.
    #[test]
    fn an_edited_copy_runs_instead_of_the_vendor_file() {
        let dir = std::env::temp_dir().join(format!("bs_edited_copy_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vendor = "* vendor
.subckt LOAD a b
R1 a b 4k
.ends
";
        std::fs::write(dir.join("v.lib"), vendor).unwrap();
        let mk = |extra: &str| format!(r#"{{"bsc":1,"name":"t","sim":{{}},"parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{{"v":8}}}},{{"id":"G","type":"gnd","pins":[[0,8]]}},
          {{"id":"U1","type":"subckt","pins":[[0,0],[0,8]],"p":{{"model":"LOAD","lib":"v.lib","pinmap":[0,1]{extra}}}}}],"wires":[],"labels":[],"probes":[]}}"#);
        let (name, text) = model_text_json(&mk(""), "U1", &dir).unwrap_or_else(|d| panic!("{d:?}"));
        assert_eq!(name, "LOAD");
        assert!(text.contains("R1 a b 4k") && text.contains(".subckt LOAD"), "{text}");
        let edited = text.replace("4k", "1k");
        let json = mk(&format!(r#","modelText":{}"#, serde_json::to_string(&edited).unwrap()));
        let c = bs_engine::load(&json).unwrap_or_else(|d| panic!("{d:?}"));
        let (deck, diags) = prepare_accurate(&c, &dir).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(deck.contains("R1 a b 1k") && !deck.contains("R1 a b 4k"), "{deck}");
        assert!(diags.iter().any(|d| d.message.contains("edited copy")), "{diags:?}");
        let (deck, diags) = prepare_accurate(&bs_engine::load(&mk("")).unwrap(), &dir).unwrap();
        assert!(deck.contains("R1 a b 4k") && !diags.iter().any(|d| d.message.contains("edited copy")), "{deck}");
        assert_eq!(std::fs::read_to_string(dir.join("v.lib")).unwrap(), vendor, "the vendor file is untouched");
        // reading the model text is not a run: a circuit that cannot run yet (no ground, a part not wired) still gives
        // its copy to edit
        let unrunnable = r#"{"bsc":1,"name":"t","sim":{},"parts":[{"id":"U1","type":"subckt","pins":[[0,0],[0,8]],"p":{"model":"LOAD","lib":"v.lib","pinmap":[0,1]}}],"wires":[],"labels":[],"probes":[]}"#;
        assert!(bs_engine::load(unrunnable).is_err(), "the circuit itself does not load (no ground)");
        let (name, text) = model_text_json(unrunnable, "U1", &dir).unwrap_or_else(|d| panic!("model text of a circuit with no ground: {d:?}"));
        assert_eq!(name, "LOAD");
        assert!(text.contains("R1 a b 4k"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// HU1: an imported netlist's X / B parts are `subckt` parts that carry their definition in p.modelText and have no
    /// vendor file. Simulate refused them ("a subcircuit part without a vendor model") although the import report says
    /// Simulate runs them as written.
    #[test]
    fn a_subckt_with_its_own_text_runs_without_a_vendor_file() {
        let dir = std::env::temp_dir().join(format!("bs_own_text_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = ".subckt LOAD a b
R1 a b 4k
.ends
";
        let json = format!(r#"{{"bsc":1,"name":"t","sim":{{}},"parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{{"v":8}}}},{{"id":"G","type":"gnd","pins":[[0,8]]}},
          {{"id":"U1","type":"subckt","pins":[[0,0],[0,8]],"p":{{"model":"LOAD","pinmap":[0,1],"modelText":{}}}}}],"wires":[],"labels":[],"probes":[]}}"#, serde_json::to_string(text).unwrap());
        let c = bs_engine::load(&json).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(has_vendor_model(&c.parts.iter().find(|p| p.id == "U1").unwrap()));
        let (deck, diags) = prepare_accurate(&c, &dir).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(deck.contains("R1 a b 4k") && deck.contains("XU1"), "{deck}");
        assert!(!diags.iter().any(|d| d.message.contains("edited copy")), "no vendor file, so no edited copy of one: {diags:?}");
        // without the text it is still an error
        let bare = json.replace("modelText", "title");
        let c = bs_engine::load(&bare).unwrap();
        assert!(prepare_accurate(&c, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// Ids that clean up to one name stopped ngspice with "device already exists": here two plain resistors, two sources
    /// (one of them swept) and two vendor subcircuits.
    #[test]
    fn parts_whose_ids_clean_up_alike_run_in_ngspice() {
        let dir = std::env::temp_dir().join(format!("bs-acc-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.subckt LOAD a b\nR1 a b 4k\n.ends\n.model DV D(IS=1n)\n").unwrap();
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": [
            {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 8]], "p": {"v": 10}},
            {"id": "v1", "type": "vdc", "pins": [[20, 0], [0, 8]], "p": {"v": 2}},
            {"id": "R1", "type": "res", "pins": [[0, 0], [4, 0]], "p": {"r": 1000}},
            {"id": "r1", "type": "res", "pins": [[4, 0], [0, 8]], "p": {"r": 3000}},
            {"id": "R9", "type": "res", "pins": [[20, 0], [24, 0]], "p": {"r": 1000}},
            {"id": "U1", "type": "subckt", "pins": [[24, 0], [0, 8]], "p": {"model": "LOAD", "lib": "v.lib", "pinmap": [0, 1]}},
            {"id": "u1", "type": "subckt", "pins": [[24, 0], [0, 8]], "p": {"model": "LOAD", "lib": "v.lib", "pinmap": [0, 1]}},
            {"id": "D1", "type": "diode", "pins": [[24, 0], [28, 0]], "p": {"model": "DV", "lib": "v.lib"}},
            {"id": "d1", "type": "diode", "pins": [[28, 0], [0, 8]], "p": {"model": "DV", "lib": "v.lib"}},
            {"id": "G", "type": "gnd", "pins": [[0, 8]]}], "wires": [], "labels": [{"name": "OUT", "at": [4, 0]}, {"name": "B", "at": [24, 0]}]})
        .to_string();
        let c = bs_engine::load(&doc).unwrap_or_else(|d| panic!("{d:?}"));
        let (deck, _) = prepare_accurate(&c, &dir).unwrap_or_else(|d| panic!("{d:?}"));
        let names = bs_engine::export::card_names(&deck);
        let mut u = names.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), names.len(), "{deck}");
        assert!(deck.lines().any(|l| l.starts_with("XU1_2 ")) && deck.lines().any(|l| l.starts_with("DD1_2 ")), "{deck}");
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            let r = simulate_accurate(&doc, "op", &serde_json::json!({}), &dir).unwrap_or_else(|d| panic!("{d:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            assert!((w.get("V(OUT)").unwrap().values[0] - 7.5).abs() < 1e-6, "{:?}", w.get("V(OUT)"));
            // the swept source is the second one, under its new name: only V(B)'s side moves
            let r = simulate_accurate(&doc, "dc", &serde_json::json!({"source": "v1", "start": 1, "stop": 2, "step": 1}), &dir).unwrap_or_else(|d| panic!("{d:?}"));
            assert!(r["netlist"].as_str().unwrap().contains(".dc V1_2 "), "{}", r["netlist"]);
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            assert_eq!(w.get("V(OUT)").unwrap().values.len(), 2);
            assert!((w.get("V(OUT)").unwrap().values[1] - 7.5).abs() < 1e-6);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bad numbers are refused before a deck exists, as in the built-in engine's path.
    #[test]
    fn analysis_parameters_are_checked() {
        let doc = r#"{"bsc":1,"name":"t","sim":{"simulate":{"stop":1e-3}},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        use serde_json::json;
        for (an, p, want) in [
            ("tran", json!({"stop": "abc"}), "`stop`"),
            ("tran", json!({"stop": "inf"}), "`stop`"),
            ("tran", json!({"stop": -1}), "positive"),
            ("tran", json!({"maxStep": 0}), "positive"),
            ("tran", json!({"maxStep": "x"}), "`maxStep`"),
            ("ac", json!({"source": "V1", "fStop": "x"}), "`fStop`"),
            ("ac", json!({"source": "V1", "fStart": 10, "fStop": 1}), "0 < fStart"),
            ("ac", json!({"source": "V1", "fStart": 0}), "0 < fStart"),
            ("ac", json!({"source": "V1", "ptsPerDec": 0}), "at least 1"),
            ("dc", json!({"source": "V1", "start": "a", "stop": 1}), "`start`"),
            ("dc", json!({"source": "V1", "start": 0, "stop": 1, "step": 0}), "does not move"),
            ("dc", json!({"source": "V1", "start": 0, "stop": 1, "step": -1}), "does not move"),
        ] {
            let e = simulate_accurate(doc, an, &p, Path::new(".")).expect_err(&format!("{an} {p}"));
            assert!(e[0].code == "E_PARAM" && e[0].message.contains(want), "{an} {p}: {:?}", e[0]);
        }
    }

    #[test]
    fn file_options_pass_only_assignments() {
        assert!(option_word("rshunt=1e10") && option_word("reltol=1e-4") && option_word("itl4=100"));
        for w in ["rshunt", "=1", "a=", "a=1;shell", "a=$x", ".control=1", "a=1\n.control"] {
            assert!(!option_word(w), "{w}");
        }
    }

    #[test]
    fn trapezoidal_ringing_is_told_from_real_signals() {
        let waves = |vals: Vec<f64>| {
            let mut w = bs_ngspice::NgWaves::default();
            w.analysis = "tran".into();
            w.plot = "tran1".into();
            w.x_name = "time".into();
            w.x = (0..vals.len()).map(|k| k as f64 * 1e-8).collect();
            w.series = vec![bs_ngspice::NgSeries { name: "V(SW)".into(), raw: "sw".into(), unit: "V".into(), values: vals, imag: None }];
            w
        };
        // a switch node at 23.6 V that flips +/-0.3 V at every step for 64 steps (trapezoidal ringing)
        let mut ring: Vec<f64> = (0..200).map(|k| if k < 40 { 0.0 } else { 23.6 }).collect();
        for k in 60..124 {
            ring[k] += if k % 2 == 0 { 0.3 } else { -0.3 };
        }
        assert_eq!(trap_ringing(&waves(ring)).map(|(n, l)| (n, l >= 30)), Some(("V(SW)".into(), true)));
        // a sine with 20 points per period, a square wave, an AC analysis: none of them rings
        assert!(trap_ringing(&waves((0..400).map(|k| (k as f64 * 0.314).sin()).collect())).is_none());
        assert!(trap_ringing(&waves((0..400).map(|k| if (k / 25) % 2 == 0 { 0.0 } else { 5.0 }).collect())).is_none());
        let mut ac = waves((0..200).map(|k| if k % 2 == 0 { 1.0 } else { -1.0 }).collect());
        ac.analysis = "ac".into();
        assert!(trap_ringing(&ac).is_none());
    }

    #[test]
    fn convergence_aids_and_failure_words() {
        let ng = |log: &[&str]| bs_ngspice::NgError { code: "NG_RUN", message: "ngspice simulation failed".into(), fix: String::new(), log: log.iter().map(|s| s.to_string()).collect() };
        let ts = ng(&["Warning: Dynamic gmin stepping failed", "doAnalyses: TRAN:  Timestep too small; time = 0.00215845, timestep = 2.5e-16: trouble with qm_q1-instance q1", "run simulation(s) aborted"]);
        assert_eq!(convergence_failure(&ts), Some(ConvFail::Timestep));
        assert_eq!(convergence_failure(&ng(&["Warning: singular matrix:  check node mid"])), Some(ConvFail::OpPoint));
        assert_eq!(convergence_failure(&ng(&["Error on line 3 :", "unknown subckt: x1 a b nosuch"])), None);
        assert_eq!(convergence_failure(&bs_ngspice::NgError { code: "NG_CANCELLED", ..ts.clone() }), None);
        assert_eq!(convergence_failure(&bs_ngspice::NgError { code: "NG_OP_STALLED", message: "operating point".into(), ..ts.clone() }), None);
        // timestep: Gear, itl4 and a tenth of the maximum step; the setup's own options and uic stay
        let (card, words) = aided_card(".options reltol=1e-4\n.tran 2e-4 4e-1 0 2e-4 uic", &[ConvFail::Timestep]).unwrap();
        assert_eq!(card, ".options reltol=1e-4\n.options method=gear itl4=100\n.tran 2e-4 4e-1 0 2e-5 uic");
        assert!(words.iter().any(|w| w.contains("20 µs instead of 200 µs")), "{words:?}");
        // a setup that already asks for Gear is not told twice
        let (card, _) = aided_card(".options method=gear\n.tran 1e-6 1e-3 0 1e-6", &[ConvFail::Timestep]).unwrap();
        assert!(card.ends_with(".options itl4=100\n.tran 1e-6 1e-3 0 1e-7"), "{card}");
        // operating point: shunts and iterations; the setup's own options stay
        let (card, _) = aided_card(".options gminsteps=0\n.op", &[ConvFail::OpPoint]).unwrap();
        assert_eq!(card, ".options gminsteps=0\n.options rshunt=1e12 itl1=500\n.op");
        assert!(aided_card(".tran 1e-6 1e-3 0 1e-6", &[]).is_none());
        // a stalled transient (bs_ngspice watchdog): looser absolute tolerances, unless the setup sets its own
        assert_eq!(convergence_failure(&bs_ngspice::NgError { code: "NG_STALLED", ..ts.clone() }), Some(ConvFail::Stalled));
        let (card, words) = aided_card(".tran 1e-8 1.2e-5 0 1e-8", &[ConvFail::Stalled]).unwrap();
        assert_eq!(card, ".options abstol=1e-9 vntol=1e-5\n.tran 1e-8 1.2e-5 0 1e-8");
        assert!(words.iter().any(|w| w.contains("abstol=1 nA")), "{words:?}");
        assert!(aided_card(".options abstol=1e-10\n.tran 1e-8 1.2e-5 0 1e-8", &[ConvFail::Stalled]).is_none());
        assert_eq!(eng(0.00215845, "s"), "2.158 ms");
        // names in ngspice's words map back to the part
        let c = bs_engine::parse(r#"{"bsc":1,"name":"x","parts":[
          {"id":"Q1","type":"pnp","pins":[[0,0],[2,0],[4,0]]},{"id":"U1","type":"subckt","pins":[[0,0]]},{"id":"RD","type":"res","pins":[[0,0],[4,0]],"p":{"r":1}}],"wires":[],"labels":[]}"#).unwrap();
        assert_eq!(part_of_ngspice_name(&c, "qm_q1-instance q1").as_deref(), Some("Q1"));
        assert_eq!(part_of_ngspice_name(&c, "node \\\"xu1.57\\\"").as_deref(), Some("U1"));
        assert_eq!(part_of_ngspice_name(&c, "rrd").as_deref(), Some("RD"));
        assert_eq!(part_of_ngspice_name(&c, "node \"drive\""), None);
        let (s, parts, t) = failure_summary(&c, &ts);
        assert_eq!((s.as_str(), parts, t), ("timestep too small at 2.158 ms near Q1", vec!["Q1".to_string()], Some(0.00215845)));
        let (s, _, _) = failure_summary(&c, &ng(&["Timestep too small; time = 1e-3, timestep = 1e-16: trouble with node \"drive\""]));
        assert_eq!(s, "timestep too small at 1 ms near node drive");
    }

    /// A detector with its comparator defined inside its own subcircuit, on a ground raised by 2 V: 3.8 V above that ground is
    /// under its 4.2 V threshold, so the output is low. Simulate gave the full 3.8 V, as ngspice tied the GND pin to node 0.
    #[test]
    fn a_detector_on_a_raised_ground_switches_at_its_own_threshold() {
        if !bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("bs-models-raised-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("v.lib"),
            "* vendor\n.subckt DET OUT VDD GND\n.subckt CMP p n y GND\nE1 y GND VALUE={5*(1+tanh(1000*(V(p,GND)-V(n,GND))))}\n.ends CMP\nR1 VDD m 32meg\nR2 m GND 10meg\nVR ref GND 1\nX1 ref m g GND CMP\nM1 OUT g GND GND MN L=1u W=2m\n.model MN NMOS(LEVEL=1 VTO=1 KP=2e-5)\n.ends DET\n",
        )
        .unwrap();
        // (supply above the part's ground, output above the part's ground)
        for gnd in [0.0, 2.0, -3.0] {
            for (vdd, high) in [(3.8, false), (4.6, true)] {
                let json = format!(
                    r#"{{"bsc":1,"name":"d","parts":[
                      {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":{}}}}},
                      {{"id":"V2","type":"vdc","pins":[[8,8],[0,4]],"p":{{"v":{gnd}}}}},
                      {{"id":"U1","type":"subckt","pins":[[8,0],[0,0],[8,8]],"p":{{"model":"DET","lib":"v.lib","pinmap":[0,1,2]}}}},
                      {{"id":"R1","type":"res","pins":[[0,0],[8,0]],"p":{{"r":100000}}}},
                      {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[{{"name":"OUT","at":[8,0]}}]}}"#,
                    vdd + gnd
                );
                let r = simulate_accurate(&json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
                let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
                let v = w.get("V(OUT)").unwrap().values[0] - gnd;
                let want = if high { vdd } else { 0.0 };
                assert!((v - want).abs() < 0.01, "ground at {gnd} V, supply {vdd} V above it: output {v} V, not {want} V");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A switch card without its Voff (ROHM's detectors) ended the process. 5 V through 1 kOhm into the switch: closed (1 Ohm)
    /// above Von = 0.5 V, open (1 GOhm) at the default Voff = 0 V.
    #[test]
    fn a_switch_card_without_a_threshold_runs() {
        if !bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("bs-models-voff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.subckt SWT a c com\n.model S VSWITCH roff=1000meg ron=1 von=0.5\nS1 a com c com S\nR1 c com 1meg\n.ends\n").unwrap();
        for (ctl, want) in [(1.0, 5.0 / 1001.0), (0.0, 5.0)] {
            let json = format!(
                r#"{{"bsc":1,"name":"s","parts":[
                  {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},
                  {{"id":"V2","type":"vdc","pins":[[16,0],[0,4]],"p":{{"v":{ctl}}}}},
                  {{"id":"R1","type":"res","pins":[[0,0],[8,0]],"p":{{"r":1000}}}},
                  {{"id":"U1","type":"subckt","pins":[[8,0],[16,0],[0,4]],"p":{{"model":"SWT","lib":"v.lib","pinmap":[0,1,2]}}}},
                  {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[{{"name":"OUT","at":[8,0]}}]}}"#
            );
            let r = simulate_accurate(&json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            let v = w.get("V(OUT)").unwrap().values[0];
            assert!((v - want).abs() < 1e-3, "control {ctl} V: output {v} V, not {want} V");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A gate whose output is drawn onto ground: ngspice's heap was corrupt after the run and the next Simulate ended the app.
    #[test]
    fn a_gate_output_on_ground_does_not_end_the_process() {
        if !bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("bs-models-gateshort-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.subckt INV in out\nainv in out ls_inv\n.model ls_inv d_inverter(rise_delay=12n fall_delay=8n)\n.ends\n").unwrap();
        let json = r#"{"bsc":1,"name":"g","sim":{"simulate":{"stop":2e-6,"maxStep":1e-8}},"parts":[
          {"id":"V1","type":"vpulse","pins":[[0,0],[0,4]],"p":{"v1":0,"v2":3.3,"width":5e-7,"period":1e-6,"rise":1e-9,"fall":1e-9}},
          {"id":"U1","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"INV","lib":"v.lib","pinmap":[0,1]}},
          {"id":"U2","type":"subckt","pins":[[0,0],[8,0]],"p":{"model":"INV","lib":"v.lib","pinmap":[0,1]}},
          {"id":"R1","type":"res","pins":[[8,0],[0,4]],"p":{"r":1000}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"OUT","at":[8,0]}]}"#;
        for _ in 0..3 {
            let r = simulate_accurate(json, "tran", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            let out = w.get("V(OUT)").expect("V(OUT)");
            assert!(out.values.iter().cloned().fold(0.0, f64::max) > 3.2);
        }
    }

    /// A capacitor with a DC-bias curve (`cbias`, exported as `q='...v(a,0)...'`) next to a vendor subcircuit: Simulate
    /// takes the ngspice path, and `.save @c1[i] @r2[i]` (a device current of a behavioural capacitor followed by another)
    /// made ngspice 47 crash with an access violation (`bspice tran`: Segmentation fault, exit 139).
    #[test]
    fn a_dc_bias_capacitor_next_to_a_vendor_part_does_not_crash_ngspice() {
        let dir = std::env::temp_dir().join(format!("bs-models-cbias-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor
.subckt BUF in out vcc vee
E1 out 0 in 0 1
R1 vcc vee 10k
.ends
").unwrap();
        let json = r#"{"bsc":1,"name":"cb","sim":{"simulate":{"stop":2e-4,"maxStep":1e-6}},"parts":[
          {"id":"V1","type":"vpulse","pins":[[0,0],[0,4]],"p":{"v1":0,"v2":2,"width":5e-5,"period":1e-4,"rise":1e-6,"fall":1e-6}},
          {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,4],[0,4]],"p":{"model":"BUF","lib":"v.lib","pinmap":[0,1,2,3]}},
          {"id":"R2","type":"res","pins":[[8,0],[16,0]],"p":{"r":100}},
          {"id":"C1","type":"cap","pins":[[16,0],[0,4]],"p":{"c":1e-6,"cbias":[[0,1],[1,0.8],[2,0.5]]}},
          {"id":"R3","type":"res","pins":[[16,0],[0,4]],"p":{"r":1000}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"OUT","at":[16,0]}]}"#;
        let c = bs_engine::parse(json).unwrap();
        assert!(needs_accurate(&c));
        let (deck, _) = accurate_deck(&c, &dir, &[".op"]).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(deck.contains("q='"), "the capacitor must be exported as a charge expression: {deck}");
        // no device current of the behavioural capacitor is asked for
        let saves = save_list(&c, &deck, false);
        assert!(!saves.iter().any(|s| s == "@c1[i]"), "{saves:?}");
        assert!(saves.iter().any(|s| s == "@r2[i]") && saves.iter().any(|s| s == "@r3[i]"), "{saves:?}");
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            let r = simulate_accurate(json, "tran", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            let out = w.get("V(OUT)").expect("V(OUT)");
            assert!(out.values.len() > 20 && out.values.iter().cloned().fold(0.0, f64::max) > 1.0, "{} points", out.values.len());
            assert!(w.get("I(R2)").is_some_and(|s| !s.values.is_empty()));
        }
        // the plain resistor / capacitor lines keep their current
        assert!(!behavioural_value("c1 a 0 1u") && !behavioural_value("r1 a b 'rval*2'") && !behavioural_value("c1 a b {cval}"));
        assert!(behavioural_value("c1 a 0 q='1u*v(a,0)'") && behavioural_value("r1 a 0 r='1k*(1+i(v1))'"));
    }

    #[test]
    fn replaces_vendor_parts() {
        let dir = std::env::temp_dir().join(format!("bs-models-acc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor\n.model DV D(IS=1n N=1.5)\n.subckt BUF in out vcc vee\nE1 out 0 in 0 1\nR1 vcc vee 10k\n.ends\n").unwrap();
        let json = r#"{"bsc":1,"name":"acc","parts":[
          {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
          {"id":"D1","type":"diode","pins":[[0,0],[4,0]],"p":{"model":"DV","lib":"v.lib"}},
          {"id":"R1","type":"res","pins":[[4,0],[0,4]],"p":{"r":1000}},
          {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,4],[0,4]],"p":{"model":"BUF","lib":"v.lib","pinmap":[0,1,2,3]}},
          {"id":"R2","type":"res","pins":[[8,0],[0,4]],"p":{"r":1000}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"OUT","at":[8,0]}]}"#;
        let c = bs_engine::parse(json).unwrap();
        assert!(needs_accurate(&c));
        let (deck, d) = accurate_deck(&c, &dir, &[".op"]).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(d.is_empty(), "{d:?}");
        assert!(deck.contains("DD1 "), "{deck}");
        assert!(deck.contains(" DV\n"), "{deck}");
        assert!(deck.contains(".model DV D(IS=1n N=1.5)"), "{deck}");
        assert!(deck.contains("XU1 ") && deck.contains(" BUF\n") && deck.contains(".subckt BUF"), "{deck}");
        assert!(!deck.contains("DM_D1"), "{deck}");
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            let w = bs_ngspice::run_ngspice(&deck, None).unwrap_or_else(|e| panic!("{e}\n{deck}"));
            // U1 buffers V1 (1 V) into R2
            let v = w.get("V(OUT)").unwrap_or_else(|| panic!("no V(OUT) in {deck}")).values[0];
            assert!((v - 1.0).abs() < 1e-6, "{v}");
        }
        // .save: the circuit's nets and element currents only, same values as a full run
        let saves = save_cards(&c, &deck, false);
        assert!(saves.contains("v(OUT)") && saves.contains("@r2[i]") && saves.contains("i(v1)") && saves.contains("@dd1[id]"), "{saves}");
        assert!(!saves.to_ascii_lowercase().contains("e1"), "subcircuit element saved: {saves}");
        // the pieces the exporter adds inside a part (an ESR, a DCR) carry no current of their own: not saved (F16)
        let esr = json.replacen("\"id\":\"R2\",\"type\":\"res\",\"pins\":[[8,0],[0,4]],\"p\":{\"r\":1000}", "\"id\":\"C2\",\"type\":\"cap\",\"pins\":[[8,0],[0,4]],\"p\":{\"c\":1e-6,\"esr\":0.05}},{\"id\":\"L3\",\"type\":\"ind\",\"pins\":[[8,0],[0,4]],\"p\":{\"l\":1e-3,\"dcr\":0.1}", 1);
        let c2 = bs_engine::parse(&esr).unwrap();
        let (deck2, _) = accurate_deck(&c2, &dir, &[".op"]).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(deck2.contains("RC2_ESR ") && deck2.contains("RL3_DCR "), "{deck2}");
        let saves2 = save_list(&c2, &deck2, false);
        assert!(saves2.contains(&"@c2[i]".to_string()) && saves2.contains(&"i(l3)".to_string()) && saves2.contains(&"@dd1[id]".to_string()) && saves2.contains(&"i(v1)".to_string()), "{saves2:?}");
        assert!(!saves2.iter().any(|x| x.contains("_esr") || x.contains("_dcr")), "{saves2:?}");
        assert!(save_cards(&c, &deck, true).find('@').is_none(), "AC run saves no device currents");
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            let json_t = json.replacen("\"name\":\"acc\"", "\"name\":\"acc\",\"sim\":{\"simulate\":{\"stop\":1e-3,\"maxStep\":1e-5}}", 1);
            let r = simulate_accurate(&json_t, "tran", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            let names: Vec<&str> = w.series.iter().map(|s| s.name.as_str()).collect();
            assert!(names.iter().all(|n| !n.contains('.')), "{names:?}");
            let out = w.get("V(OUT)").unwrap_or_else(|| panic!("{names:?}")).values.clone();
            let ir2 = w.get("I(R2)").unwrap_or_else(|| panic!("no I(R2) in {names:?}")).values.clone();
            assert!(w.get("I(V1)").is_some() && w.get("I(DD1)").is_some(), "{names:?}");
            assert!(out.iter().zip(&ir2).all(|(v, i)| (v / 1000.0 - i).abs() < 1e-9), "I(R2) = V(OUT) / 1k");
            // the same deck without .save: identical node voltages
            let full = bs_ngspice::run_ngspice(&r["netlist"].as_str().unwrap().lines().filter(|l| !l.starts_with(".save")).collect::<Vec<_>>().join("\n"), None).unwrap();
            assert_eq!(full.get("V(OUT)").unwrap().values, out);
            // AC and DC runs with the .save cards
            let a = simulate_accurate(json, "ac", &serde_json::json!({"source": "V1", "fStart": 10, "fStop": 1e3}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(a["waves"].clone()).unwrap();
            assert!(w.get("V(OUT)").is_some() && w.x.len() > 10, "{:?}", w.series.iter().map(|s| &s.name).collect::<Vec<_>>());
            let dc = simulate_accurate(json, "dc", &serde_json::json!({"source": "V1", "start": 0, "stop": 2, "step": 0.5}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(dc["waves"].clone()).unwrap();
            let o = &w.get("V(OUT)").expect("V(OUT) in the DC sweep").values;
            assert!((o[o.len() - 1] - 2.0).abs() < 1e-6 && w.get("I(R2)").is_some(), "{o:?}");
        }
        // a long run keeps only the probed signals (and says so); a short one keeps everything
        assert!((estimated_points(".tran 1e-6 1e0 0 1e-6") - 1.5e6).abs() < 1.0);
        assert!((estimated_points(".dc V1 0 5 0.5") - 11.0).abs() < 1e-9);
        assert!((estimated_points(".ac dec 20 1e0 1e6") - 121.0).abs() < 1e-9);
        assert!((estimated_points(".options method=gear\n.tran 1e-6 1e0 0 1e-6 uic") - 1.5e6).abs() < 1.0);
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            // the setup's integration method and "start from initial conditions" reach the deck
            let short = json.replacen("\"name\":\"acc\"", "\"name\":\"acc\",\"sim\":{\"simulate\":{\"stop\":1e-3,\"maxStep\":1e-5}}", 1);
            let g = simulate_accurate(&short, "tran", &serde_json::json!({"method": "gear", "uic": "yes"}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let deck = g["netlist"].as_str().unwrap();
            assert!(deck.contains(".options method=gear\n.tran") && deck.contains(" uic\n"), "{deck}");
            let o = simulate_accurate(json, "op", &serde_json::json!({"gmin": "off", "srcStep": "off"}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            assert!(o["netlist"].as_str().unwrap().contains(".options gminsteps=0\n.options srcsteps=0\n.op"), "{}", o["netlist"]);
            let b = simulate_accurate(&short, "tran", &serde_json::json!({"method": "be"}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            assert!(b["netlist"].as_str().unwrap().contains("maxord=1"));
            let t = simulate_accurate(&short, "tran", &serde_json::json!({"method": "trap", "uic": "no"}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            assert!(!t["netlist"].as_str().unwrap().contains(".options method") && !t["netlist"].as_str().unwrap().contains(" uic"));
        }
        // a `--probes` text splits at the commas outside brackets; an array is read as it is
        assert_eq!(probe_names(&serde_json::json!({"probes": "V(OUT), I(R2),V(N@8,0)"})), vec!["V(OUT)", "I(R2)", "V(N@8,0)"]);
        assert_eq!(probe_names(&serde_json::json!({"probes": ["V(OUT)", "I(R2)"]})), vec!["V(OUT)", "I(R2)"]);
        assert!(probe_names(&serde_json::json!({})).is_empty());
        let full = save_list(&c, &deck, false);
        let probes = vec!["V(out)".to_string(), "I(R2)".to_string(), "V(NOPE)".to_string()];
        assert_eq!(save_for_run(full.clone(), &probes, 10.0), (full.clone(), false));
        let (k, narrowed) = save_for_run(full.clone(), &probes, 1e7);
        assert!(narrowed && k == vec!["v(OUT)".to_string(), "@r2[i]".to_string()], "{k:?}");
        assert_eq!(save_for_run(full.clone(), &[], 1e7), (full, false), "no probes: keep everything");
        if bs_ngspice::testing::ngspice_present("bs-models accurate.rs test") {
            let long = json.replacen("\"name\":\"acc\"", "\"name\":\"acc\",\"sim\":{\"simulate\":{\"stop\":1,\"maxStep\":1e-6}}", 1);
            let r = simulate_accurate(&long, "tran", &serde_json::json!({"probes": ["V(OUT)", "I(R2)"]}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
            let names: Vec<&str> = w.series.iter().map(|s| s.name.as_str()).collect();
            assert_eq!(names.len(), 2, "{names:?}");
            assert!(w.get("V(OUT)").is_some() && w.get("I(R2)").is_some(), "{names:?}");
            assert!(r["diags"].as_array().unwrap().iter().any(|d| d["code"] == "W_SAVE_PROBES"), "{}", r["diags"]);
            // Keep less (`keepLess`, the app): the probes only, at every step, also for a short run the estimate calls small
            let short = json.replacen("\"name\":\"acc\"", "\"name\":\"acc\",\"sim\":{\"simulate\":{\"stop\":1e-3,\"maxStep\":1e-5}}", 1);
            let all = simulate_accurate(&short, "tran", &serde_json::json!({"probes": ["V(OUT)", "I(R2)"]}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let wa: bs_ngspice::NgWaves = serde_json::from_value(all["waves"].clone()).unwrap();
            assert!(wa.series.len() > 2, "a short run keeps every signal");
            let less = simulate_accurate(&short, "tran", &serde_json::json!({"probes": ["V(OUT)", "I(R2)"], "keepLess": true}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let wl: bs_ngspice::NgWaves = serde_json::from_value(less["waves"].clone()).unwrap();
            assert_eq!(wl.series.len(), 2, "{:?}", wl.series.iter().map(|s| &s.name).collect::<Vec<_>>());
            assert_eq!(wl.x, wa.x, "every step is kept");
            assert_eq!(wl.get("V(OUT)").unwrap().values, wa.get("V(OUT)").unwrap().values, "the same values");
            let d = less["diags"].as_array().unwrap().iter().find(|d| d["code"] == "W_SAVE_PROBES").expect("says so");
            assert!(d["message"].as_str().unwrap().starts_with("Keep less: only the 2 probed signals were kept, each at every step"), "{d}");
            // the command line hands `--probes` over as one text (`bspice tran --probes V(OUT),I(R2)`): the same two signals
            let text = simulate_accurate(&short, "tran", &serde_json::json!({"probes": "V(OUT),I(R2)", "keepLess": true}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let wt: bs_ngspice::NgWaves = serde_json::from_value(text["waves"].clone()).unwrap();
            assert_eq!(wt.series.len(), 2, "probes as one text: {:?}", wt.series.iter().map(|s| &s.name).collect::<Vec<_>>());
            // keepAll wins
            let both = simulate_accurate(&short, "tran", &serde_json::json!({"probes": ["V(OUT)"], "keepLess": true, "keepAll": true}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
            let wb: bs_ngspice::NgWaves = serde_json::from_value(both["waves"].clone()).unwrap();
            assert_eq!(wb.series.len(), wa.series.len());
        }
        // missing model: exact message
        let bad = json.replace("\"model\":\"DV\"", "\"model\":\"NOPE\"");
        let c = bs_engine::parse(&bad).unwrap();
        let e = prepare_accurate(&c, &dir).unwrap_err();
        assert!(e[0].message.contains("NOPE") && e[0].message.contains("v.lib"), "{:?}", e[0]);
    }
}

/// [`needs_accurate`] on `.bsc` JSON.
pub fn needs_accurate_json(json: &str) -> Result<bool, Vec<Diag>> {
    Ok(needs_accurate(&bs_engine::parse(json)?))
}

/// Does a parsed `.bsc` document need the vendor (ngspice) route? The same answer [`needs_accurate`] gives for the circuit
/// `bs_engine::parse` builds from it, without that netlist: the parts the netlist keeps (a bypassed part leaves it) and the
/// parts of the inline sheets a hierarchical file is flattened from. A command that asks the vendor question once on its
/// one parse can then load the same document or hand it to the accurate path.
pub fn needs_accurate_file(f: &bs_engine::BscFile) -> bool {
    let flat;
    let file = if f.sheets.is_empty() {
        // flatten without sheets only clones the parts it already has (power flags and global labels change no part)
        f
    } else {
        flat = bs_engine::hier::flatten(f).0;
        &flat
    };
    file.parts.iter().any(|p| netlist_keeps(p) && has_vendor_model_def(p))
}

/// The part `netlist` keeps: `take_bypassed` removes every part with a valid `bypass` setting (except a ground symbol and
/// a short on a part that does not have two pins, which are errors and stay in the circuit).
fn netlist_keeps(p: &bs_engine::PartDef) -> bool {
    let Some(v) = p.bypass_raw() else { return true };
    let mode = v.as_str();
    if mode != Some(bs_engine::circuit::BYPASS_OPEN) && mode != Some(bs_engine::circuit::BYPASS_SHORT) {
        return true;
    }
    if p.kind == "gnd" {
        return true;
    }
    if mode == Some(bs_engine::circuit::BYPASS_SHORT) && p.pins.len() != 2 {
        return true;
    }
    false
}

/// [`has_vendor_model`] on the file's part (the parameters are the same before and after netlisting: `with_spice_names`
/// only adds the source parameter aliases).
fn has_vendor_model_def(p: &bs_engine::PartDef) -> bool {
    let model = p.p.get("model").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
    let edited = p.p.get("modelText").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
    let named = (model && (p.p.contains_key("lib") || p.p.contains_key("modelId") || edited))
        || p.p.get("modelId").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
    (named && !bs_engine::devices::loss::wants_def(p)) || p.kind == "subckt"
}
