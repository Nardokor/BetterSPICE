//! The user model record: one model file a user brought, read into the facts the part builder
//! needs - the definitions it holds, the one chosen, the part kind, the pins and their roles, the card values after the
//! subcircuit parameters are substituted, the embedded text and what the converter will rewrite.
//!
//! The record is not persisted on its own: the `.bspart` is the persisted form. Nothing here reads the disk: the caller
//! hands in a [`Library`] with the pile's files already loaded (and their includes resolvable), so the same code reads
//! a file, a zip member or a pasted model.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::convert::{convert, param_assignments};
use crate::deck::closure_full;
use crate::expr::eval_const;
use crate::map::{map_model, Mapped};
use crate::parse::{DefRef, Diag, Library, Param, Severity};
use crate::text::spice_num;
use crate::validate::discrete_subckt_class;

// ---------------------------------------------------------------- refusal codes (docs/MODELS.md, "Import a model file")

pub const E_MODEL_AMBIGUOUS: &str = "E_IMPORT_MODEL_AMBIGUOUS";
pub const E_MODEL_NOT_FOUND: &str = "E_IMPORT_MODEL_NOT_FOUND";
pub const E_MODEL_ENCRYPTED: &str = "E_IMPORT_MODEL_ENCRYPTED";
pub const E_MODEL_CARD: &str = "E_IMPORT_MODEL_CARD";
pub const E_MODEL_EXPR: &str = "E_IMPORT_MODEL_EXPR";
pub const E_MODEL_UNSUPPORTED: &str = "E_IMPORT_MODEL_UNSUPPORTED";
pub const E_MODEL_TYPE: &str = "E_IMPORT_MODEL_TYPE";
pub const E_MODEL_BIG: &str = "E_IMPORT_MODEL_BIG";
pub const E_MODEL_AKO: &str = "E_IMPORT_MODEL_AKO";

pub const W_MODEL_LIVE_NONE: &str = "W_IMPORT_MODEL_LIVE_NONE";
pub const W_MODEL_OTHER: &str = "W_IMPORT_MODEL_OTHER";
pub const W_PINS_BY_ORDER: &str = "W_IMPORT_PINS_BY_ORDER";

/// One imported model file.
#[derive(Clone, Debug, Default)]
pub struct UserSource {
    /// File name in the pile, no path.
    pub name: String,
    pub bytes: usize,
    /// `utf-8` / `utf-16le` / `latin-1` / ...
    pub encoding: String,
    /// `ltspice` / `pspice` / `hspice` / `generic` (the parser's vote).
    pub dialect: String,
    pub encrypted: bool,
}

/// One pin of the chosen model, in node order, with the engine role when the name says it.
#[derive(Clone, Debug, PartialEq)]
pub struct UserPin {
    pub name: String,
    /// `c`, `b`, `e`, `d`, `g`, `s`, `anode`, `cathode`; None when the name does not say.
    pub role: Option<String>,
}

/// One top-level definition of the file.
#[derive(Clone, Debug)]
pub struct Definition {
    pub name: String,
    /// `subckt` | `model`
    pub kind: String,
    /// Upper-case `.model` type of the card the definition uses (empty for a generic subcircuit).
    pub mtype: String,
    pub pins: Vec<String>,
    pub line: usize,
}

/// The card's values as the live engine reads them.
#[derive(Clone, Debug)]
pub struct LiveParams {
    /// Engine device: `npn`, `pnp`, `nmos`, `pmos`, `njf`, `pjf`, `diode`, `led`.
    pub device: String,
    /// `vdmos` for a VDMOS card.
    pub variant: Option<String>,
    pub params: BTreeMap<String, f64>,
    /// `exact` | `approx`.
    pub class: String,
    pub note: String,
}

/// The user model record.
#[derive(Clone, Debug)]
pub struct UserModel {
    pub source: UserSource,
    /// Every top-level definition of the file, in line order.
    pub defs: Vec<Definition>,
    /// Index into `defs` of the definition that is used.
    pub chosen: usize,
    /// Catalog kind: `npn`, `pnp`, `nmos`, `pmos`, `jfet`, `diode`, `zener`, `schottky`, `led`, `other`.
    pub kind: String,
    /// `.bspart` kind: `transistor.npn`, ..., `diode.zener`, `generic.subckt`.
    pub part_kind: String,
    /// Engine type: `npn`, ..., `subckt` (a plain `.model` card's engine part is `device`, and `model` is the card).
    pub device: String,
    /// The `.subckt` or `.model` name Simulate will instantiate.
    pub model: String,
    /// The inner `.model` name of a subcircuit, else the same as `model`.
    pub model_card: Option<String>,
    /// Pins in model (node) order.
    pub pins: Vec<UserPin>,
    /// Engine pin index -> node index (subcircuit models); None for a role that could not be settled.
    pub pinmap: Vec<Option<usize>>,
    /// Live-view values; None when the card only runs in Simulate (accurate-only).
    pub live: Option<LiveParams>,
    /// The card's numeric values (AKO expanded, expressions evaluated), under their card names: metadata a `.bspart`
    /// carries (`vceo`, `icrating`, `cjo`, ...) comes from here.
    pub card_values: BTreeMap<String, f64>,
    /// The parameter environment the card was evaluated in (global `.param` cards, the subcircuit's `params:`).
    pub environment: BTreeMap<String, f64>,
    /// Embedded model text (the provenance comment + the closure of the definition).
    pub text: String,
    pub text_sha256: String,
    pub text_bytes: usize,
    /// Converter rule -> count, what Simulate will rewrite.
    pub converter: Vec<(String, usize)>,
    /// Warnings the caller shows; refusals are `Err(Vec<Diag>)`.
    pub diags: Vec<Diag>,
}

impl UserModel {
    /// The MPN to record: the chosen definition name when it reads as a part number, else the file stem.
    pub fn mpn(&self) -> String {
        let def = self.defs.get(self.chosen).map(|d| d.name.clone()).unwrap_or_default();
        if is_part_number(&def) {
            return def;
        }
        Path::new(&self.source.name).file_stem().and_then(|s| s.to_str()).map(|s| s.to_string()).unwrap_or(def)
    }
    /// The engine pin names, in engine order.
    pub fn device_pins(&self) -> Vec<String> {
        engine_pins(&self.kind).iter().map(|s| s.to_string()).collect()
    }
    /// True when the live view has the card's values (not a model-only part).
    pub fn live_ready(&self) -> bool {
        self.live.is_some()
    }
}

fn file_name(lib: &Library, file: usize) -> String {
    lib.files
        .get(file)
        .and_then(|f| f.path.file_name())
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| lib.files.get(file).map(|f| f.display.clone()).unwrap_or_default())
}

fn err(code: &str, message: impl Into<String>, name: &str, line: usize) -> Diag {
    Diag::new(Severity::Error, code, message, name, line)
}

fn warn(code: &str, message: impl Into<String>, name: &str, line: usize) -> Diag {
    Diag::new(Severity::Warning, code, message, name, line)
}

fn def_name(lib: &Library, d: DefRef) -> String {
    match d {
        DefRef::Model(i) => lib.models[i].name.clone(),
        DefRef::Subckt(i) => lib.subckts[i].name.clone(),
    }
}

fn def_line(lib: &Library, d: DefRef) -> usize {
    match d {
        DefRef::Model(i) => lib.models[i].line,
        DefRef::Subckt(i) => lib.subckts[i].line,
    }
}

fn def_kind(_lib: &Library, d: DefRef) -> &'static str {
    match d {
        DefRef::Model(_) => "model",
        DefRef::Subckt(_) => "subckt",
    }
}

/// Every top-level definition of the file, in line order.
fn top_defs(lib: &Library, file: usize) -> Vec<DefRef> {
    let mut v: Vec<(usize, DefRef)> = Vec::new();
    for (i, m) in lib.models.iter().enumerate() {
        if m.file == file && m.parent.is_none() {
            v.push((m.line, DefRef::Model(i)));
        }
    }
    for (i, s) in lib.subckts.iter().enumerate() {
        if s.file == file && s.parent.is_none() {
            v.push((s.line, DefRef::Subckt(i)));
        }
    }
    v.sort_by_key(|(l, _)| *l);
    v.into_iter().map(|(_, d)| d).collect()
}

/// How many definition names a refusal names before it counts the rest. A vendor library file can hold thousands of
/// models (the shipped `standard.bjt` has 4,276): naming them all made a 37 kB error message.
const NAMES_SHOWN: usize = 12;

/// The list a refusal shows: the first [`NAMES_SHOWN`] names, then "and N more" instead of every name. Shared with the
/// pile-level `--model` refusal, which returns before this file's record is read.
pub fn name_list(names: &[String]) -> String {
    let mut s = names.iter().take(NAMES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > NAMES_SHOWN {
        s.push_str(&format!(" and {} more", names.len() - NAMES_SHOWN));
    }
    s
}

/// The definition the caller wants: `choose` by name, else the only one, else the one named like the file stem.
fn choose_definition(lib: &Library, file: usize, choose: Option<&str>, name: &str) -> Result<(DefRef, Vec<Definition>), Vec<Diag>> {
    let defs = top_defs(lib, file);
    let listed = |lib: &Library| -> Vec<Definition> {
        defs.iter()
            .map(|d| Definition {
                name: def_name(lib, *d),
                kind: def_kind(lib, *d).to_string(),
                mtype: match d {
                    DefRef::Model(i) => lib.models[*i].mtype.clone(),
                    DefRef::Subckt(_) => String::new(),
                },
                pins: match d {
                    DefRef::Model(_) => vec![],
                    DefRef::Subckt(i) => lib.subckts[*i].pins.clone(),
                },
                line: def_line(lib, *d),
            })
            .collect()
    };
    if defs.is_empty() {
        let encrypted = lib.files.get(file).and_then(|f| f.encrypted.clone());
        if let Some((line, marker)) = encrypted {
            return Err(vec![err(E_MODEL_ENCRYPTED, format!("{name} is encrypted ({marker}, line {line}). The text cannot be read or converted."), name, line)]);
        }
        return Err(vec![err(
            "E_IMPORT_MODEL_NONE",
            format!("{name} has no .model or .subckt card, so there is no model to import."),
            name,
            0,
        )]);
    }
    if let Some(want) = choose.map(str::trim).filter(|w| !w.is_empty()) {
        if let Some(d) = defs.iter().find(|d| def_name(lib, **d).eq_ignore_ascii_case(want)) {
            return Ok((*d, listed(lib)));
        }
        let names: Vec<String> = defs.iter().map(|d| def_name(lib, *d)).collect();
        return Err(vec![err(
            E_MODEL_NOT_FOUND,
            format!("{name}: no .model or .subckt named {want}. It has: {}.", name_list(&names)),
            name,
            0,
        )]);
    }
    if defs.len() == 1 {
        return Ok((defs[0], listed(lib)));
    }
    let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if let Some(d) = defs.iter().find(|d| !stem.is_empty() && def_name(lib, **d).eq_ignore_ascii_case(stem)) {
        return Ok((*d, listed(lib)));
    }
    let names: Vec<String> = defs.iter().map(|d| def_name(lib, *d)).collect();
    Err(vec![err(
        E_MODEL_AMBIGUOUS,
        format!("{name} holds {} models: {}. Choose one with --model <name>.", names.len(), name_list(&names)),
        name,
        def_line(lib, defs[0]),
    )])
}

/// Engine pin names of a catalog kind, in engine order.
pub fn engine_pins(kind: &str) -> Vec<&'static str> {
    match kind {
        "npn" | "pnp" => vec!["c", "b", "e"],
        "nmos" | "pmos" => vec!["d", "g", "s"],
        "jfet" => vec!["d", "g", "s"],
        "diode" | "zener" | "schottky" | "led" => vec!["anode", "cathode"],
        _ => vec![],
    }
}

/// `.bspart` kind of a catalog kind.
pub fn part_kind(kind: &str) -> &'static str {
    match kind {
        "npn" => "transistor.npn",
        "pnp" => "transistor.pnp",
        "nmos" => "transistor.nmos",
        "pmos" => "transistor.pmos",
        "jfet" => "transistor.jfet",
        "diode" => "diode.rectifier",
        "zener" => "diode.zener",
        "schottky" => "diode.schottky",
        "led" => "diode.led",
        _ => "generic.subckt",
    }
}

/// Engine device of a catalog kind.
/// Engine device of a catalog kind; a JFET takes its polarity from the card's own type (NJF / PJF).
fn engine_device_of(kind: &str, mtype: &str) -> &'static str {
    if kind == "jfet" {
        return if mtype.eq_ignore_ascii_case("PJF") { "pjf" } else { "njf" };
    }
    engine_device(kind)
}

fn engine_device(kind: &str) -> &'static str {
    match kind {
        "npn" => "npn",
        "pnp" => "pnp",
        "nmos" => "nmos",
        "pmos" => "pmos",
        "jfet" => "njf",
        "diode" | "zener" | "schottky" => "diode",
        "led" => "led",
        _ => "subckt",
    }
}

fn is_part_number(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

const ZENER_FAMILIES: &[&str] = &["BZX", "BZT", "BZV", "BZD", "BZY", "MMSZ", "MMBZ", "ZMM", "SMAJ", "SMBJ", "SMCJ", "P6KE", "1N47", "1N52", "1N53", "1N59"];
const SCHOTTKY_FAMILIES: &[&str] = &["BAT", "SS", "MBR", "SBR", "SB", "SR", "PMEG", "1N58", "1N57"];

/// The diode family a `D` card names: `type=` first, then the name families, then the evaluated breakdown pair. The
/// order is the catalog's (`tools/model-index/index.py classify_model`); the 1N4148 card (`BV=100 IBV=100u`) stays a
/// diode. `BV`/`IBV` are read after the subcircuit parameters are substituted, as the card route maps them, so a card
/// whose values are `{expressions}` classifies as the family `map_model` evaluates.
fn diode_family(card_name: &str, params: &[Param], env: &HashMap<String, f64>) -> &'static str {
    let get = |k: &str| params.iter().rev().find(|p| p.key == k).and_then(|p| p.value.as_deref());
    if let Some(t) = get("type") {
        let t = t.trim().to_ascii_lowercase();
        if t.contains("zener") {
            return "zener";
        }
        if t.contains("schottky") {
            return "schottky";
        }
        if t.contains("led") {
            return "led";
        }
    }
    let up = card_name.to_ascii_uppercase();
    if ZENER_FAMILIES.iter().any(|p| up.starts_with(p)) {
        return "zener";
    }
    if SCHOTTKY_FAMILIES.iter().any(|p| up.starts_with(p)) {
        return "schottky";
    }
    if up.starts_with("LED") {
        return "led";
    }
    let num = |k: &str| get(k).and_then(|v| eval_const(v, env).ok());
    if let (Some(bv), Some(ibv)) = (num("bv"), num("ibv")) {
        let evidence = bv < 60.0 || params.iter().any(|p| matches!(p.key.as_str(), "nbv" | "ibvl" | "izt" | "tbv1"));
        if bv > 0.0 && bv < 200.0 && ibv > 0.0 && evidence {
            return "zener";
        }
    }
    "diode"
}

/// Refuse a `.model` type that has no part in this import. `params` are the card's parameters with AKO expanded and
/// `env` the environment they are read in (the same ones the card route maps).
fn card_family(lib: &Library, ci: usize, name: &str, params: &[Param], env: &HashMap<String, f64>) -> Result<String, Vec<Diag>> {
    let m = &lib.models[ci];
    let kind = match m.mtype.as_str() {
        "NPN" => "npn",
        "PNP" | "LPNP" => "pnp",
        "NMOS" => "nmos",
        "PMOS" => "pmos",
        "VDMOS" => {
            if m.params.iter().any(|p| p.key == "pchan") {
                "pmos"
            } else {
                "nmos"
            }
        }
        "NJF" | "PJF" => "jfet",
        "D" => diode_family(&m.name, params, env),
        other => {
            return Err(vec![err(
                E_MODEL_TYPE,
                format!("{name}: {} is a .model of type {other}, which has no part type in this import.", m.name),
                name,
                m.line,
            )])
        }
    };
    Ok(kind.to_string())
}

/// The single device a subcircuit is (Q, M, J or D), when it is one. `Ok(None)` for a larger network, `Err(None)` for
/// more than one device, `Err(Some((letter, line)))` for an element an import does not follow.
fn single_device(lib: &Library, si: usize) -> Result<Option<char>, Option<(char, usize)>> {
    let s = &lib.subckts[si];
    let mut transistors = 0usize;
    let mut diodes = 0usize;
    let mut bad: Option<(char, usize)> = None;
    for c in &s.body {
        let w = c.text.split_whitespace().next().unwrap_or("");
        if w.starts_with('.') || w.is_empty() {
            continue;
        }
        let letter = w.chars().next().unwrap_or(' ').to_ascii_lowercase();
        match letter {
            'q' | 'm' | 'j' => transistors += 1,
            'd' => diodes += 1,
            'r' | 'c' | 'l' => {}
            _ => {
                if bad.is_none() {
                    bad = Some((letter, c.line));
                }
            }
        }
    }
    if let Some(b) = bad {
        return Err(Some(b));
    }
    if transistors > 1 || (transistors == 0 && diodes > 1) || (transistors == 0 && diodes == 0) {
        return Err(None);
    }
    if transistors == 1 {
        // the letter of that one transistor
        for c in &s.body {
            let w = c.text.split_whitespace().next().unwrap_or("");
            let letter = w.chars().next().unwrap_or(' ').to_ascii_lowercase();
            if matches!(letter, 'q' | 'm' | 'j') {
                return Ok(Some(letter.to_ascii_uppercase()));
            }
        }
    }
    Ok(Some('D'))
}

/// The model card a device element uses: the first token after the node list that names a model defined inside this
/// subcircuit, else a top-level model of the file, else a top-level model of an include.
fn element_card(lib: &Library, si: usize, letter: char) -> Option<(usize, String)> {
    let s = &lib.subckts[si];
    let this_file = s.file;
    for c in &s.body {
        let w = c.text.split_whitespace().next().unwrap_or("");
        let l = w.chars().next().unwrap_or(' ').to_ascii_uppercase();
        if l != letter || w.starts_with('.') {
            continue;
        }
        let toks: Vec<&str> = c.text.split_whitespace().collect();
        // Q and J: name + 3 nodes; D: name + 2; M: name + 3 (4 when the bulk node is written)
        let start = match letter {
            'D' => 3,
            'Q' | 'J' => 4,
            _ => 4,
        };
        let find = |name: &str| -> Option<usize> {
            if name.is_empty() {
                return None;
            }
            lib.models
                .iter()
                .position(|m| m.name.eq_ignore_ascii_case(name) && ((m.parent == Some(si)) || (m.parent.is_none() && m.file == this_file)))
                .or_else(|| if lib.models.iter().any(|m| m.name.eq_ignore_ascii_case(name) && m.parent.is_none()) {
                    lib.models.iter().position(|m| m.name.eq_ignore_ascii_case(name) && m.parent.is_none())
                } else {
                    None
                })
        };
        for t in toks.iter().skip(start) {
            if t.contains('=') {
                break;
            }
            if let Some(i) = find(t) {
                return Some((i, (*t).to_string()));
            }
        }
        // the last word before the parameters: the name in the refusal message
        let head: Vec<&&str> = toks.iter().skip(1).take_while(|t| !t.contains('=')).collect();
        let named = head.iter().rev().find(|t| spice_num(t).is_none() && !t.eq_ignore_ascii_case("off")).map(|t| (**t).to_string()).unwrap_or_default();
        return Some((usize::MAX, named));
    }
    None
}

/// JFET roles by pin name, as the bipolar/MOS branches of `validate::discrete_subckt_class` settle theirs. The helper
/// maps a JFET by its order only, so a header written `S G D` would take d/g/s by position; the record asks the names
/// first and falls back to the order when they do not say.
fn jfet_perm(pins: &[String]) -> Option<Vec<Option<usize>>> {
    let low: Vec<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let find = |names: &[&str]| {
        low.iter()
            .position(|p| names.contains(&p.as_str()))
            .or_else(|| {
                // numbered copies: d1 / d2
                low.iter().position(|p| names.iter().any(|n| p.strip_prefix(n).map(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)))
            })
            .or_else(|| {
                // long names: drainin, gate_int, source1 ...
                low.iter().position(|p| names.iter().any(|n| n.len() >= 4 && p.starts_with(n)))
            })
    };
    let (d, g, s) = (find(&["d", "drain", "dr"])?, find(&["g", "gate", "gt"])?, find(&["s", "source", "src", "sr"])?);
    if d == g || g == s || d == s {
        return None;
    }
    let mut perm = vec![None; pins.len()];
    perm[d] = Some(0);
    perm[g] = Some(1);
    perm[s] = Some(2);
    Some(perm)
}

fn roles_settled(kind: &str, pins: &[String]) -> bool {
    let low: Vec<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let has = |names: &[&str]| {
        low.iter().any(|p| {
            names.iter().any(|n| {
                *p == *n || (n.len() >= 4 && p.starts_with(*n)) || p.strip_prefix(*n).is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
            })
        })
    };
    match kind {
        "npn" | "pnp" => has(&["c", "collector", "col"]) && has(&["b", "base"]) && has(&["e", "emitter", "emi", "emtr"]),
        "nmos" | "pmos" => has(&["d", "drain", "dr"]) && has(&["g", "gate", "gt"]) && has(&["s", "source", "src", "sr"]),
        "jfet" => has(&["d", "drain", "dr"]) && has(&["g", "gate", "gt"]) && has(&["s", "source", "src", "sr"]),
        _ => true,
    }
}

/// What the classifier settles about the chosen definition.
struct Cls {
    kind: String,
    part_kind: String,
    device: String,
    pins: Vec<UserPin>,
    pinmap: Vec<Option<usize>>,
    /// The card the live view maps (a plain `.model`, or the inner `.model` of the single-device subcircuit).
    card: Option<usize>,
    /// The card's parameters with one level of AKO expanded (None for a generic subcircuit); the card route maps them.
    params: Option<Vec<Param>>,
    /// `model` = the `.subckt`/`.model` name; `model_card` = the inner card name.
    model: String,
    model_card: Option<String>,
}

fn classify(lib: &Library, def: DefRef, name: &str, env: &HashMap<String, f64>, diags: &mut Vec<Diag>) -> Result<Cls, Vec<Diag>> {
    match def {
        DefRef::Model(i) => {
            let params = card_params(lib, i, name)?;
            let kind = card_family(lib, i, name, &params, env)?;
            // a plain card has no node list: the part builder makes one package pin per engine pin
            Ok(Cls {
                part_kind: part_kind(&kind).to_string(),
                device: engine_device_of(&kind, &lib.models[i].mtype).to_string(),
                kind,
                pins: vec![],
                pinmap: vec![],
                card: Some(i),
                params: Some(params),
                model: lib.models[i].name.clone(),
                model_card: Some(lib.models[i].name.clone()),
            })
        }
        DefRef::Subckt(si) => {
            let s = &lib.subckts[si];
            if let Some((line, marker)) = &s.encrypted {
                return Err(vec![err(
                    E_MODEL_ENCRYPTED,
                    format!("{name} is encrypted ({marker}, line {line}). The text cannot be read or converted."),
                    name,
                    *line,
                )]);
            }
            let generic = |_why: Option<String>, diags: &mut Vec<Diag>| -> Cls {
                diags.push(warn(
                    W_MODEL_OTHER,
                    format!("{name}: this subcircuit is more than one device. The live view draws a box with its pins."),
                    name,
                    s.line,
                ));
                Cls {
                    kind: "other".to_string(),
                    part_kind: "generic.subckt".to_string(),
                    device: "subckt".to_string(),
                    pins: s.pins.iter().map(|p| UserPin { name: p.clone(), role: None }).collect(),
                    pinmap: (0..s.pins.len()).map(Some).collect(),
                    card: None,
                    params: None,
                    model: s.name.clone(),
                    model_card: None,
                }
            };
            let letter = match single_device(lib, si) {
                Ok(Some(l)) => l,
                Ok(None) => return Ok(generic(Some("the subcircuit holds no single device".into()), diags)),
                Err(None) => return Ok(generic(None, diags)),
                Err(Some((bad, line))) => return Ok(generic(Some(format!("the subcircuit holds a {bad} element at line {line}")), diags)),
            };
            let Some((ci, used_name)) = element_card(lib, si, letter) else {
                return Ok(generic(Some(format!("the subcircuit holds no {} element", letter.to_ascii_lowercase())), diags));
            };
            if ci == usize::MAX {
                let card_line = s.body.iter().find(|c| c.text.split_whitespace().next().unwrap_or("").to_ascii_uppercase().starts_with(letter)).map(|c| c.line).unwrap_or(s.line);
                return Err(vec![err(
                    E_MODEL_CARD,
                    format!("{name}:{card_line}: the {letter} element uses {used_name}, which is not defined in the file or its includes."),
                    name,
                    card_line,
                )]);
            }
            let params = card_params(lib, ci, name)?;
            let kind = card_family(lib, ci, name, &params, env)?;
            let header = s.pins.clone();
            if let Some((_, helper_perm)) = discrete_subckt_class(&kind, &header) {
                // the helper maps a JFET by order only; the record honours the pin names (S G D -> [2,1,0])
                let perm = if kind == "jfet" { jfet_perm(&header).unwrap_or(helper_perm) } else { helper_perm };
                let roles: Vec<String> = engine_pins(&kind).iter().map(|s| s.to_string()).collect();
                let mut pinmap = vec![None; roles.len()];
                for (node, role) in perm.iter().enumerate() {
                    if let Some(k) = role {
                        if *k < pinmap.len() && pinmap[*k].is_none() {
                            pinmap[*k] = Some(node);
                        }
                    }
                }
                if !roles_settled(&kind, &header) {
                    let order = engine_pins(&kind).iter().map(|r| r.to_ascii_uppercase()).collect::<Vec<_>>().join(", ");
                    diags.push(warn(
                        W_PINS_BY_ORDER,
                        format!("{name}: the pin names do not say which pin is which. Using the .subckt order {order}."),
                        name,
                        s.line,
                    ));
                }
                let pins = header
                    .iter()
                    .enumerate()
                    .map(|(node, p)| UserPin {
                        name: p.clone(),
                        role: perm.get(node).copied().flatten().and_then(|k| roles.get(k).cloned()),
                    })
                    .collect();
                let model_card = lib.models[ci].name.clone();
                return Ok(Cls {
                    part_kind: part_kind(&kind).to_string(),
                    device: engine_device_of(&kind, &lib.models[ci].mtype).to_string(),
                    kind,
                    pins,
                    pinmap,
                    card: Some(ci),
                    params: Some(params),
                    model: s.name.clone(),
                    model_card: Some(model_card),
                });
            }
            Ok(generic(Some(format!("the subcircuit has {} pins, which do not match one {} device", header.len(), kind)), diags))
        }
    }
}

/// The card's parameters with one level of AKO expanded.
fn card_params(lib: &Library, ci: usize, name: &str) -> Result<Vec<Param>, Vec<Diag>> {
    let m = &lib.models[ci];
    let Some(base) = m.ako.clone() else { return Ok(m.params.clone()) };
    // the base must be visible where the card is written: a top-level card of the file (or an include), or one inside
    // the same subcircuit. A `.model` inside another subcircuit is local to it and cannot be borrowed.
    let visible = |b: &crate::parse::ModelDef| b.parent.is_none() || b.parent == m.parent;
    let bi = lib.models.iter().position(|b| b.name.eq_ignore_ascii_case(&base) && b.file == m.file && visible(b)).or_else(|| {
        lib.models.iter().position(|b| b.name.eq_ignore_ascii_case(&base) && visible(b))
    });
    let Some(bi) = bi else {
        return Err(vec![err(E_MODEL_AKO, format!("{name}:{}: AKO base {base} is not in the file or its includes.", m.line), name, m.line)]);
    };
    let mut v = lib.models[bi].params.clone();
    v.extend(m.params.iter().cloned());
    Ok(v)
}

/// The files whose top-level `.param` cards are in scope for a definition written in `file`: the file itself and the
/// files its `.include` / `.inc` / `.lib <file>` cards name, as far as they are loaded. A sibling file the caller put
/// in the same [`Library`] is not in scope: the design's environment is "the file's global `.param` constants".
fn param_scope(lib: &Library, file: usize) -> HashSet<usize> {
    let mut seen: HashSet<usize> = HashSet::new();
    let mut todo = vec![file];
    while let Some(f) = todo.pop() {
        if !seen.insert(f) {
            continue;
        }
        for g in lib.globals.iter().filter(|g| g.file == f) {
            let mut it = g.text.split_whitespace();
            let word = it.next().unwrap_or("").to_ascii_lowercase();
            if !matches!(word.as_str(), ".include" | ".inc" | ".lib") {
                continue;
            }
            // `.lib <file> <section>` also names a file; `.lib <section>` alone names none and finds nothing
            let Some(target) = it.next() else { continue };
            let target = target.trim_matches(|c| c == '"' || c == '\'');
            if let Some(p) = lib.find_include(f, target) {
                if let Some(i) = lib.file_index(&p) {
                    todo.push(i);
                }
            }
        }
    }
    seen
}

/// The parameter environment of a definition: the globals of its file (and those of the files it includes), then (for a
/// subcircuit) its `params:` in header order, then the `.param` cards in its body.
fn environment(lib: &Library, def: DefRef) -> HashMap<String, f64> {
    let mut env: HashMap<String, f64> = HashMap::new();
    let file = match def {
        DefRef::Model(i) => lib.models[i].file,
        DefRef::Subckt(i) => lib.subckts[i].file,
    };
    let scope = param_scope(lib, file);
    let put = |text: &str, env: &mut HashMap<String, f64>| {
        for (k, v) in param_assignments(text) {
            if let Ok(x) = eval_const(&v, env) {
                env.insert(k.to_lowercase(), x);
            }
        }
    };
    for g in &lib.globals {
        if scope.contains(&g.file) && g.text.to_ascii_lowercase().starts_with(".param") {
            put(&g.text, &mut env);
        }
    }
    if let DefRef::Subckt(si) = def {
        let s = &lib.subckts[si];
        for p in &s.params {
            if let Some(v) = &p.value {
                if let Ok(x) = eval_const(v, &env) {
                    env.insert(p.key.to_lowercase(), x);
                }
            }
        }
        for c in &s.body {
            if c.text.to_ascii_lowercase().starts_with(".param") {
                put(&c.text, &mut env);
            }
        }
    }
    env
}

/// The first name an expression uses that is not a number, a constant or a function: for the refusal message.
fn first_unknown(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_alphabetic() || c[i] == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect();
            let lw = w.to_ascii_lowercase();
            let call = c.get(i).copied() == Some('(');
            if !call && !matches!(lw.as_str(), "pi" | "e") {
                return w;
            }
            continue;
        }
        i += 1;
    }
    src.trim().to_string()
}

/// Check the card's expressions: an undefined name is refused, a circuit-dependent one is left to `map_model`
/// (accurate-only). The skip test is the card route's own rule ([`crate::map::numeric_list`]): a number, an expression
/// it evaluates, or a metadata string it skips (`mfg=ACME-Corp`, `type=npn`) is not an error.
fn check_expressions(card: &crate::parse::ModelDef, params: &[Param], env: &HashMap<String, f64>, name: &str) -> Result<(), Vec<Diag>> {
    for p in params {
        let Some(v) = &p.value else { continue };
        if crate::map::numeric_list(std::slice::from_ref(p), env).is_ok() {
            continue;
        }
        let tight: String = v.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
        if tight.contains("v(") || tight.contains("i(") {
            // a behavioural value: accurate-only, the card cannot be a live device
            continue;
        }
        let token = first_unknown(v);
        return Err(vec![err(
            E_MODEL_EXPR,
            format!("{name}:{}: {} = {v} uses {token}, which is not a number in this file.", card.line, p.key.to_ascii_uppercase()),
            name,
            card.line,
        )]);
    }
    Ok(())
}

/// How many bytes an embedded model may take.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;

/// The dialect the record and the part name. The parser's vote counts PSpice `params:` (a vendor LTspice file scores
/// `pspice` for it, survey §10.1); a file whose cards use `{...}` and no PSpice-only construct is LTspice in practice.
/// The converter keeps using the parser's own vote, so a wrong guess here never changes a converted deck.
fn record_dialect(vote: &str, deck: &crate::deck::Deck) -> String {
    if vote != "pspice" {
        return if vote == "generic" { "spice3".to_string() } else { vote.to_string() };
    }
    let text = deck.lines.join("\n").to_ascii_lowercase();
    let pspice_only = ["value=", "table ", "poly(", "laplace", "gain=", ".probe", "ako:"].iter().any(|m| text.contains(m));
    if text.contains('{') && !pspice_only {
        "ltspice".to_string()
    } else {
        vote.to_string()
    }
}

/// Read the chosen definition of one file into the record. `choose` names a definition (`--model`); otherwise the
/// only definition, or the one named like the file stem, is taken and several definitions are a refusal.
pub fn read(lib: &mut Library, file: usize, choose: Option<&str>) -> Result<UserModel, Vec<Diag>> {
    let name = file_name(lib, file);
    if let Some((line, marker)) = lib.files.get(file).and_then(|f| f.encrypted.clone()) {
        return Err(vec![err(E_MODEL_ENCRYPTED, format!("{name} is encrypted ({marker}, line {line}). The text cannot be read or converted."), &name, line)]);
    }
    let (def, defs) = choose_definition(lib, file, choose, &name)?;
    let mut diags: Vec<Diag> = Vec::new();
    // the environment the card is read in, computed before the kind is settled: the classifier evaluates the same
    // `BV`/`IBV` values the card route maps, so a zener card written `BV={VZ}` classifies `zener`, not `diode`
    let env = environment(lib, def);
    let mut cls = classify(lib, def, &name, &env, &mut diags)?;
    let model_card = cls.model_card.clone();
    let ci = cls.card;

    // the card values after the subcircuit parameters are substituted
    let mut live: Option<LiveParams> = None;
    let mut card_values: BTreeMap<String, f64> = BTreeMap::new();
    if let Some(ci) = ci {
        let params = cls.params.take().expect("the classifier keeps the chosen card's parameters");
        {
            let card = &lib.models[ci];
            if card.encrypted {
                return Err(vec![err(E_MODEL_ENCRYPTED, format!("{name}:{}: the model card is encrypted. The text cannot be read or converted.", card.line), &name, card.line)]);
            }
            check_expressions(card, &params, &env, &name)?;
        }
        let (mtype, kind) = (lib.models[ci].mtype.clone(), cls.kind.clone());
        card_values = crate::map::numeric(&params, &env).unwrap_or_default();
        let mapped: Mapped = map_model(&mtype, &kind, &params, &env);
        if mapped.class == "accurate-only" {
            let mut message = format!("{name}: this model has no live-view parameters (its card is not a Gummel-Poon BJT, a MOS level 1-3, a level-1 JFET or a diode the live engine represents). Simulate runs the vendor text.");
            // `live` stays None: this warning is the only place the map's reason reaches the user
            if !mapped.note.is_empty() {
                message.push(' ');
                message.push_str(&mapped.note);
            }
            diags.push(warn(W_MODEL_LIVE_NONE, message, &name, lib.models[ci].line));
        } else {
            live = Some(LiveParams { device: if mapped.ty.is_empty() { cls.device.clone() } else { mapped.ty.clone() }, variant: mapped.variant.clone(), params: mapped.params, class: mapped.class, note: mapped.note });
        }
    }

    // the embedded text: the definition and everything it uses
    let root = def;
    let deck = closure_full(lib, root);
    if let Some((f, l, m)) = &deck.encrypted {
        let fname = file_name(lib, *f);
        return Err(vec![err(E_MODEL_ENCRYPTED, format!("{fname}:{l}: the model body is encrypted ({m}). The text cannot be read or converted."), &name, *l)]);
    }
    if let Some((missing, f, l)) = deck.missing.first() {
        let fname = file_name(lib, *f);
        return Err(vec![err(
            E_MODEL_CARD,
            format!("{fname}:{l}: {missing} is used but defined nowhere in the file or its includes."),
            &name,
            *l,
        )]);
    }
    let provenance = format!(
        "* {} from {}: the vendor definition, imported for Simulate.",
        cls.model, name
    );
    let mut text = provenance;
    text.push('\n');
    for l in &deck.lines {
        text.push_str(l);
        text.push('\n');
    }
    let text_bytes = text.len();
    if text_bytes > MAX_TEXT_BYTES {
        return Err(vec![err(
            E_MODEL_BIG,
            format!("{name}: the model text is {} kB, over the 256 kB limit.", text_bytes / 1000),
            &name,
            deck.origin.first().and_then(|o| o.as_ref().map(|(_, l)| *l)).unwrap_or(0),
        )]);
    }
    let text_sha256 = sha256_hex(text.as_bytes());

    // what the converter will rewrite; the conversion keeps the parser's own vote (the record names the dialect below)
    let vote = lib.files.get(file).map(|f| f.features.dialect()).unwrap_or("generic").to_string();
    let convert_dialect = if vote == "generic" { "spice3".to_string() } else { vote.clone() };
    let conv = convert(lib, &deck, &convert_dialect);
    if let Some(d) = conv.unsupported() {
        let line = deck.origin.iter().flatten().map(|(_, l)| *l).next().unwrap_or(0);
        return Err(vec![err(E_MODEL_UNSUPPORTED, format!("{name}:{line}: {}.", d.message.trim_end_matches('.')), &name, line)]);
    }
    let converter: Vec<(String, usize)> = conv.rules.iter().map(|(k, v)| (k.clone(), *v)).collect();

    let source_enc = lib.files.get(file).map(|f| f.encoding.name()).unwrap_or("utf-8");
    let dialect = record_dialect(&vote, &deck);
    let source = UserSource {
        name: name.clone(),
        // the caller sets this from the pile entry it read (the record never sees the raw bytes)
        bytes: 0,
        encoding: source_enc.to_string(),
        dialect: dialect.clone(),
        encrypted: false,
    };
    let chosen = defs.iter().position(|d| d.name.eq_ignore_ascii_case(&cls.model) && d.kind == def_kind(lib, root)).unwrap_or(0);
    Ok(UserModel {
        source,
        defs,
        chosen,
        kind: cls.kind,
        part_kind: cls.part_kind,
        device: cls.device,
        model: cls.model,
        model_card,
        pins: cls.pins,
        pinmap: cls.pinmap,
        live,
        card_values,
        environment: env.iter().map(|(k, v)| (k.clone(), *v)).collect(),
        text,
        text_sha256,
        text_bytes,
        converter,
        diags,
    })
}

/// The manufacturer in the first comment lines: `(c) <maker>`, `Copyright ... <maker>`, or the `www.<maker>.com` domain.
pub fn manufacturer(text: &str) -> Option<String> {
    for raw in text.lines().take(40) {
        let l = raw.trim();
        if !l.starts_with('*') {
            continue;
        }
        let c = l.trim_start_matches('*').trim();
        let low = c.to_ascii_lowercase();
        for key in ["(c)", "copyright", "\u{00a9}"] {
            if let Some(i) = low.find(key) {
                let rest = c[i + key.len()..].trim().trim_start_matches(':').trim();
                let rest = rest.trim_start_matches("by ").trim();
                if !rest.is_empty() {
                    let word: String = rest.chars().take(60).collect();
                    // `(c) Diotec Semiconductor AG` -> the whole tail up to the end of the line
                    return Some(word.trim_end_matches(['.', ',']).to_string());
                }
            }
        }
        for word in c.split_whitespace() {
            let w = word.trim_matches(|ch: char| matches!(ch, '(' | ')' | ',' | '.' | ';' | ':'));
            let wl = w.to_ascii_lowercase();
            if let Some(rest) = wl.strip_prefix("www.") {
                if let Some(dom) = rest.split('.').next() {
                    if dom.len() >= 2 {
                        let mut name: String = dom.chars().collect();
                        if let Some(f) = name.get_mut(0..1) {
                            f.make_ascii_uppercase();
                        }
                        return Some(name);
                    }
                }
            }
        }
    }
    None
}

/// The description in the first comment line that is a sentence: `* SPICE model NPN bipolar transistor QDEMO` gives
/// `NPN bipolar transistor QDEMO` (the "SPICE model" lead-in and the asterisks are dropped).
pub fn description(text: &str) -> Option<String> {
    for raw in text.lines().take(40) {
        let l = raw.trim();
        if !l.starts_with('*') {
            continue;
        }
        let c = l.trim_start_matches('*').trim();
        if c.is_empty() || c.chars().all(|ch| ch.is_ascii_digit() || ch.is_ascii_punctuation() || ch.is_whitespace()) {
            continue;
        }
        let low = c.to_ascii_lowercase();
        if low.contains("www.") || low.starts_with("http://") || low.starts_with("https://") {
            continue;
        }
        let mut d = c.replace("***", " ").replace('*', " ");
        d = d.split_whitespace().collect::<Vec<_>>().join(" ");
        if d.to_ascii_lowercase().starts_with("spice model ") {
            d = d["spice model ".len()..].to_string();
        }
        if d.is_empty() {
            continue;
        }
        let short: String = d.chars().take(120).collect();
        return Some(short.trim().to_string());
    }
    None
}

// ---------------------------------------------------------------- SHA-256 (the record's text hash; no new dependency)

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74,
    0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d,
    0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e,
    0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 of `bytes` as 64 lower-case hex characters.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bits = (bytes.len() as u64).wrapping_mul(8);
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bits.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, c) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn lib_of(name: &str, text: &str) -> (Library, usize) {
        let mut lib = Library::new();
        let fid = lib.load_text(Path::new(name), text);
        (lib, fid)
    }

    const DIOTEC_LIKE: &str = "* SPICE model NPN bipolar transistor ***QDEMO***\n* Use the symbol file ***QDEMO.asy***\n* (c) Diotec Semiconductor AG\n* www.diotec.com\n.subckt QDEMO  C  B  E  params: Vceo=45 Vcbo=50 Vebo=5 Ic=800m hfe=630 Ices=2n Vbe=1200m ft=100Meg Ccbo=3.5p Cebo=9p Rc=1 Rb=.1 Re=.1 Eg=1.11 Xti=3\nQ  C B E  Transistor\n.model Transistor NPN(Is={Ices/2} Bf={hfe} Bvcbo={Vcbo} Bvbe={-Vebo} Vceo={Vceo} Vje={Vbe} Tf={1/(2*pi*ft)} Eg={Eg} Xti={Xti} Icrating={Ic} Cjc={Ccbo*2} Cje={Cebo*2} Rc={Rc} Rb={Rb} Re={Re} mfg=Diotec type=npn foo=1 bar=2)\n.ends\n";

    #[test]
    fn sha256_matches_the_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(&"a".repeat(1000).into_bytes()), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn diotec_like_npn_subckt_is_classified() {
        let (mut lib, fid) = lib_of("QDEMO.lib", DIOTEC_LIKE);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "npn");
        assert_eq!(m.part_kind, "transistor.npn");
        assert_eq!(m.device, "npn");
        assert_eq!(m.model, "QDEMO");
        assert_eq!(m.model_card.as_deref(), Some("Transistor"));
        assert_eq!(m.pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["C", "B", "E"]);
        assert_eq!(m.pins.iter().map(|p| p.role.clone().unwrap()).collect::<Vec<_>>(), vec!["c", "b", "e"]);
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        let live = m.live.as_ref().expect("live values");
        assert_eq!(live.class, "exact");
        assert_eq!(live.params.get("bf"), Some(&630.0));
        assert_eq!(live.params.get("is"), Some(&1e-9));
        assert_eq!(live.params.get("vje"), Some(&1.2));
        assert_eq!(live.params.get("tf"), Some(&1.5915494309189535e-9));
        assert_eq!(live.params.get("cjc"), Some(&7e-12));
        assert_eq!(live.params.get("cje"), Some(&1.8e-11));
        assert_eq!(live.params.get("rc"), Some(&1.0));
        assert_eq!(live.params.get("rb"), Some(&0.1));
        assert_eq!(live.params.get("re"), Some(&0.1));
        assert_eq!(live.params.get("eg"), Some(&1.11));
        assert_eq!(live.params.get("xti"), Some(&3.0));
        assert!(live.note.contains("FOO") && live.note.contains("BAR"), "{}", live.note);
        assert_eq!(m.defs.len(), 1);
        assert_eq!(m.defs[0].name, "QDEMO");
        assert_eq!(m.defs[0].line, 5);
        assert_eq!(m.mpn(), "QDEMO");
        assert!(m.diags.is_empty(), "{:?}", m.diags);
        assert_eq!(m.source.name, "QDEMO.lib");
    }

    #[test]
    fn plain_npn_card() {
        let (mut lib, fid) = lib_of("Q2N2222.lib", ".model Q2N2222 NPN(Is=1e-14 Bf=200)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "npn");
        assert_eq!(m.device, "npn");
        assert_eq!(m.model, "Q2N2222");
        assert!(m.pins.is_empty());
        assert!(m.pinmap.is_empty());
        assert_eq!(m.live.as_ref().unwrap().params.get("bf"), Some(&200.0));
        assert!(m.text.contains(".model Q2N2222"), "{}", m.text);
        assert!(m.text.starts_with("* Q2N2222 from Q2N2222.lib"), "{}", m.text);
    }

    #[test]
    fn pnp_and_lpnp() {
        for t in ["PNP", "LPNP"] {
            let text = format!(".model QX {t}(Is=1e-15 Bf=100)\n");
            let (mut lib, fid) = lib_of("qx.lib", &text);
            let m = read(&mut lib, fid, None).expect("the record");
            assert_eq!(m.kind, "pnp", "{t}");
            assert_eq!(m.device, "pnp", "{t}");
        }
    }

    #[test]
    fn mosfet_levels() {
        for (level, kind) in [("1", "nmos"), ("2", "nmos"), ("3", "nmos"), ("8 Tox=4n", "nmos")] {
            let text = format!(".model MX NMOS(Level={level} Vto=2 Kp=1m)\n");
            let (mut lib, fid) = lib_of("mx.lib", &text);
            let m = read(&mut lib, fid, None).expect("the record");
            assert_eq!(m.kind, kind);
            assert!(m.live.is_some(), "level {level}");
        }
        // BSIM4, by its number, its version or its parameters, and a LEVEL=8 card that does not say which BSIM it is
        for card in ["Level=14 Vto=1", "Level=8 Version=4.1", "Level=8 Toxe=2n", "Level=8 Vth0=0.4"] {
            let (mut lib, fid) = lib_of("mx14.lib", &format!(".model MX NMOS({card})\n"));
            let m = read(&mut lib, fid, None).expect("the record");
            assert_eq!(m.kind, "nmos");
            assert!(m.live.is_none(), "{card}");
            assert!(m.diags.iter().any(|d| d.code == W_MODEL_LIVE_NONE));
        }
        // VDMOS by pchan
        let (mut lib, fid) = lib_of("vd.lib", ".model V1 VDMOS(nchan Vto=3 Kp=2)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "nmos");
        assert_eq!(m.live.as_ref().and_then(|l| l.variant.clone()).as_deref(), Some("vdmos"));
        let (mut lib, fid) = lib_of("vdp.lib", ".model V2 VDMOS(pchan Vto=-3 Kp=2)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "pmos");
    }

    #[test]
    fn jfet_polarity() {
        let (mut lib, fid) = lib_of("nj.lib", ".model J1 NJF(Vto=-2 Beta=1m)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.device, "njf");
        let (mut lib, fid) = lib_of("pj.lib", ".model J2 PJF(Vto=2 Beta=1m)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.device, "pjf");
    }

    #[test]
    fn diode_zener_refinements() {
        let cases: [(&str, &str); 8] = [
            (".model DZ D(type=zener BV=5.1 IBV=5m)", "zener"),
            (".model D1N4148 D(Is=2.52n Rs=.568 N=1.752 BV=100 IBV=100u)", "diode"),
            (".model DZ2 D(Is=1n BV=5.1 IBV=5m)", "zener"),
            (".model DZ3 D(Is=1n BV=100 IBV=1u NBV=3)", "zener"),
            (".model DS D(type=schottky Is=1n)", "schottky"),
            (".model DL D(type=led Is=1n N=2)", "led"),
            (".model BZX84C5V1 D(Is=1n BV=5.1 IBV=5m)", "zener"),
            (".model 1N4148 D(Is=2.52n)", "diode"),
        ];
        for (card, want) in cases {
            let (mut lib, fid) = lib_of("d.lib", &format!("{card}\n"));
            let m = read(&mut lib, fid, None).expect("the record");
            assert_eq!(m.kind, want, "{card}");
            assert_eq!(m.device, if want == "led" { "led" } else { "diode" }, "{card}");
        }
    }

    #[test]
    fn pin_names_or_order() {
        let text = ".subckt X E C B\nQ1 C B E QMOD\n.model QMOD NPN(Bf=100)\n.ends\n";
        let (mut lib, fid) = lib_of("ecb.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.pinmap, vec![Some(1), Some(2), Some(0)]);
        assert_eq!(m.pins[0].name, "E");
        assert_eq!(m.pins[0].role.as_deref(), Some("e"));
        // numbered pins: identity fallback and the warning
        let text = ".subckt Y 1 2 3\nQ1 1 2 3 QMOD\n.model QMOD NPN(Bf=100)\n.ends\n";
        let (mut lib, fid) = lib_of("num.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        assert!(m.diags.iter().any(|d| d.code == W_PINS_BY_ORDER), "{:?}", m.diags);
        // thermal pin kept, not mapped
        let text = ".subckt T C B E Tj\nQ1 C B E QMOD\n.model QMOD NPN(Bf=100)\n.ends\n";
        let (mut lib, fid) = lib_of("tj.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.pins.len(), 4);
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn second_device_is_generic() {
        let text = ".subckt X A B C\nQ1 B C A QMOD\nQ2 A B C QMOD\n.model QMOD NPN(Bf=100)\n.ends\n";
        let (mut lib, fid) = lib_of("two.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "other");
        assert_eq!(m.part_kind, "generic.subckt");
        assert_eq!(m.device, "subckt");
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        assert!(m.diags.iter().any(|d| d.code == W_MODEL_OTHER));
        // Q + D (body diode) is still one transistor
        let text = ".subckt X C B E\nQ1 C B E QMOD\nD1 E C DBODY\n.model QMOD NPN(Bf=100)\n.model DBODY D(Is=1n)\n.ends\n";
        let (mut lib, fid) = lib_of("body.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "npn");
    }

    #[test]
    fn several_definitions_need_a_choice() {
        let text = ".subckt A C B E\nQ1 C B E QA\n.model QA NPN(Bf=100)\n.ends\n.subckt B C B E\nQ1 C B E QB\n.model QB NPN(Bf=200)\n.ends\n";
        let (mut lib, fid) = lib_of("two.lib", text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_AMBIGUOUS);
        assert!(e[0].message.contains("A") && e[0].message.contains("B"), "{}", e[0].message);
        let m = read(&mut lib, fid, Some("B")).expect("the chosen record");
        assert_eq!(m.model, "B");
        assert_eq!(m.live.as_ref().unwrap().params.get("bf"), Some(&200.0));
        let e = read(&mut lib, fid, Some("C")).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_NOT_FOUND);
    }

    #[test]
    fn a_library_file_with_many_models_gets_a_short_refusal() {
        // a vendor library can hold thousands of models (the shipped standard.bjt has 4,276); the refusal names a dozen
        // and counts the rest instead of making a 37 kB message
        let mut text = String::new();
        for i in 0..100 {
            text.push_str(&format!(".model M{i} NPN(Bf=100)\n"));
        }
        let (mut lib, fid) = lib_of("many.lib", &text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_AMBIGUOUS);
        assert!(e[0].message.len() < 400, "{} bytes: {}", e[0].message.len(), e[0].message);
        assert!(e[0].message.contains("holds 100 models"), "{}", e[0].message);
        assert!(e[0].message.contains("and 88 more"), "{}", e[0].message);
        assert!(!e[0].message.contains("M99"), "the tail is not named: {}", e[0].message);
        // a wrong --model lists the same way
        let e = read(&mut lib, fid, Some("NOPE")).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_NOT_FOUND);
        assert!(e[0].message.len() < 400, "{}", e[0].message);
        assert!(e[0].message.contains("and 88 more"), "{}", e[0].message);
    }

    #[test]
    fn undefined_parameter_is_refused() {
        let text = ".model QX NPN(Bf={missing} Is=1n)\n";
        let (mut lib, fid) = lib_of("bad.lib", text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_EXPR);
        assert!(e[0].message.contains("BF") && e[0].message.contains("missing"), "{}", e[0].message);
    }

    #[test]
    fn circuit_dependent_card_is_model_only() {
        let text = ".model QX NPN(Bf={V(1)*2} Is=1n)\n";
        let (mut lib, fid) = lib_of("beh.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert!(m.live.is_none());
        assert!(m.diags.iter().any(|d| d.code == W_MODEL_LIVE_NONE));
    }

    #[test]
    fn encrypted_body_is_refused() {
        let text = ".subckt X C B E\nQ1 C B E QMOD\n$CDNENCSTART abc\n$CDNENCFINISH\n.model QMOD NPN(Bf=1)\n.ends\n";
        let (mut lib, fid) = lib_of("enc.lib", text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_ENCRYPTED, "{:?}", e);
    }

    #[test]
    fn ako() {
        let text = ".model BASE NPN(Is=1n Bf=100)\n.model DER ako:BASE NPN(Bf=200)\n";
        let (mut lib, fid) = lib_of("ako.lib", text);
        let m = read(&mut lib, fid, Some("DER")).expect("the record");
        let live = m.live.as_ref().unwrap();
        assert_eq!(live.params.get("bf"), Some(&200.0), "the card wins");
        assert_eq!(live.params.get("is"), Some(&1e-9), "the base fills the rest");
        let text = ".model DER ako:NOPE NPN(Bf=200)\n";
        let (mut lib, fid) = lib_of("ako2.lib", text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_AKO);
    }

    #[test]
    fn global_param_is_used() {
        let text = ".param x=2\n.model QX NPN(Bf={x} Is=1n)\n";
        let (mut lib, fid) = lib_of("g.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.live.as_ref().unwrap().params.get("bf"), Some(&2.0));
    }

    #[test]
    fn text_is_self_contained() {
        let (mut lib, fid) = lib_of("QDEMO.lib", DIOTEC_LIKE);
        let m = read(&mut lib, fid, None).expect("the record");
        assert!(m.text.contains(".subckt QDEMO"));
        assert!(m.text.contains(".model Transistor NPN"));
        assert!(m.text.contains(".ends"));
        assert!(!m.text.to_ascii_lowercase().contains(".include"), "{}", m.text);
        assert!(!m.text.contains("C:\\") && !m.text.contains("D:\\"));
        assert_eq!(m.text_bytes, m.text.len());
        assert_eq!(m.text_sha256, sha256_hex(m.text.as_bytes()));
        // stable: the same file read twice gives the same hash
        let (mut lib2, fid2) = lib_of("QDEMO.lib", DIOTEC_LIKE);
        assert_eq!(read(&mut lib2, fid2, None).unwrap().text_sha256, m.text_sha256);
        assert_eq!(m.converter.iter().any(|(r, _)| r.contains("unknown params removed")), true, "{:?}", m.converter);
        assert_eq!(m.source.dialect, "ltspice");
    }

    #[test]
    fn text_cap() {
        // 20,000 body cards of about 15 bytes each take the extracted text over the 256 kB cap
        let mut text = String::from(".subckt BIG C B E\nQ1 C B E QMOD\n");
        for i in 0..20_000 {
            text.push_str(&format!("R{i} C B 1k\n"));
        }
        text.push_str(".model QMOD NPN(Bf=100)\n.ends\n");
        let (mut lib, fid) = lib_of("big.lib", &text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_BIG, "{:?}", e);
    }

    #[test]
    fn a_card_without_a_part_type_is_refused() {
        let (mut lib, fid) = lib_of("sw.lib", ".model SW1 SW(Vt=1 Vh=0.1)\n");
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_TYPE);
        assert!(e[0].message.contains("SW"), "{}", e[0].message);
    }

    #[test]
    fn a_missing_card_is_refused() {
        let text = ".subckt X C B E\nQ1 C B E NOPE\n.ends\n";
        let (mut lib, fid) = lib_of("nocard.lib", text);
        let e = read(&mut lib, fid, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_CARD);
        assert!(e[0].message.contains("NOPE"), "{}", e[0].message);
    }

    #[test]
    fn identity_help() {
        assert_eq!(manufacturer(DIOTEC_LIKE).as_deref(), Some("Diotec Semiconductor AG"));
        assert_eq!(description(DIOTEC_LIKE).as_deref(), Some("NPN bipolar transistor QDEMO"));
        assert_eq!(manufacturer("* no maker here\n"), None);
        // a maker domain in a comment
        assert_eq!(manufacturer("* www.acme.com\n").as_deref(), Some("Acme"));
        assert_eq!(description(".model X NPN(Bf=1)\n"), None);
        // a `*` comment that is only a rule is not a description
        assert_eq!(description("* ----------\n* www.acme.com\n* a 3-pin regulator\n").as_deref(), Some("a 3-pin regulator"));
    }

    #[test]
    fn zener_family_from_an_evaluated_breakdown_pair() {
        // BV/IBV are subcircuit parameters: the classifier evaluates them as the card route maps them
        let text = ".subckt Z A K params: VZ=5.1 IZ=5m\nD1 A K DCARD\n.model DCARD D(Is=1n BV={VZ} IBV={IZ})\n.ends\n";
        let (mut lib, fid) = lib_of("z.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "zener", "{:?}", m.diags);
        assert_eq!(m.part_kind, "diode.zener");
        assert_eq!(m.device, "diode");
        assert_eq!(m.pinmap, vec![Some(0), Some(1)]);
        let live = m.live.as_ref().expect("live values");
        assert_eq!((live.params.get("bv"), live.params.get("ibv"), live.variant.as_deref()), (Some(&5.1), Some(&5e-3), Some("zener")));
        // the same card over a global .param
        let text = ".param vz=6.2\n.model DZ D(Is=1n BV={vz} IBV=5m)\n";
        let (mut lib, fid) = lib_of("gz.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "zener");
        assert_eq!(m.live.as_ref().unwrap().params.get("bv"), Some(&6.2));
        // a circuit-dependent BV has no value to classify: it stays a diode and the card is accurate-only
        let text = ".model DB D(Is=1n BV={V(1)*2} IBV=5m)\n";
        let (mut lib, fid) = lib_of("vb.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "diode");
        assert!(m.live.is_none());
    }

    #[test]
    fn another_files_global_param_does_not_leak() {
        // one Library holding the whole pile: a.lib uses x, which only b.lib defines
        let mut lib = Library::new();
        let a = lib.load_text(Path::new("a.lib"), ".model QA NPN(Bf={x} Is=1n)\n");
        let _b = lib.load_text(Path::new("b.lib"), ".param x=9\n");
        let e = read(&mut lib, a, None).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_EXPR, "{e:?}");
        assert!(e[0].message.contains("x"), "{}", e[0].message);
        // the file's own .param is in scope; the other file's is still not
        let mut lib = Library::new();
        let a = lib.load_text(Path::new("a.lib"), ".param x=7\n.model QA NPN(Bf={x} Is=1n)\n");
        let _b = lib.load_text(Path::new("b.lib"), ".param x=9\n");
        let m = read(&mut lib, a, None).expect("the file's own param is in scope");
        assert_eq!(m.live.as_ref().unwrap().params.get("bf"), Some(&7.0));
    }

    #[test]
    fn metadata_strings_are_not_expression_errors() {
        // the card route skips a string that is not a number; a hyphenated maker must not refuse the import
        let (mut lib, fid) = lib_of("meta.lib", ".model QX NPN(Is=1n Bf=100 mfg=ACME-Corp type=npn)\n");
        let m = read(&mut lib, fid, None).expect("metadata strings are skipped");
        assert_eq!(m.live.as_ref().unwrap().params.get("bf"), Some(&100.0));
        let (mut lib, fid) = lib_of("meta2.lib", ".model QX NPN(Bf=100 mfg=ACME.Semiconductor.AG)\n");
        assert_eq!(read(&mut lib, fid, None).expect("a dotted maker").live.unwrap().params.get("bf"), Some(&100.0));
    }

    #[test]
    fn the_model_only_warning_names_the_map_note() {
        let (mut lib, fid) = lib_of("mx14.lib", ".model MX NMOS(Level=14 Vto=1)\n");
        let m = read(&mut lib, fid, None).expect("the record");
        assert!(m.live.is_none());
        let w = m.diags.iter().find(|d| d.code == W_MODEL_LIVE_NONE).expect("the warning");
        assert!(w.message.contains("LEVEL=14"), "{}", w.message);
    }

    #[test]
    fn a_jfet_subckt_maps_by_its_pin_names() {
        let text = ".subckt J S G D\nJ1 D G S JM\n.model JM NJF(Vto=-2 Beta=1m)\n.ends\n";
        let (mut lib, fid) = lib_of("sgd.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.kind, "jfet");
        assert_eq!(m.pinmap, vec![Some(2), Some(1), Some(0)]);
        assert_eq!(m.pins[0].role.as_deref(), Some("s"));
        assert!(!m.diags.iter().any(|d| d.code == W_PINS_BY_ORDER), "{:?}", m.diags);
        // numbered pins do not say the roles: the order fallback and its warning
        let text = ".subckt J 1 2 3\nJ1 1 2 3 JM\n.model JM NJF(Vto=-2 Beta=1m)\n.ends\n";
        let (mut lib, fid) = lib_of("jnum.lib", text);
        let m = read(&mut lib, fid, None).expect("the record");
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        assert!(m.diags.iter().any(|d| d.code == W_PINS_BY_ORDER));
    }

    #[test]
    fn an_ako_base_inside_another_subckt_is_not_borrowed() {
        let text = ".subckt OTHER C B E\nQ1 C B E QB\n.model BASE NPN(Bf=200)\n.ends\n.model DER ako:BASE NPN(Bf=100)\n";
        let (mut lib, fid) = lib_of("ako3.lib", text);
        let e = read(&mut lib, fid, Some("DER")).unwrap_err();
        assert_eq!(e[0].code, E_MODEL_AKO, "{e:?}");
        // a top-level base in the same file is visible
        let text = ".model BASE NPN(Is=1n Bf=100)\n.model DER ako:BASE NPN(Bf=200)\n";
        let (mut lib, fid) = lib_of("ako4.lib", text);
        let m = read(&mut lib, fid, Some("DER")).expect("the top-level base is visible");
        let live = m.live.as_ref().expect("live values");
        assert_eq!(live.params.get("bf"), Some(&200.0));
        assert_eq!(live.params.get("is"), Some(&1e-9));
    }
}

/// Further cases of the import record: the full card value set and the environment the builder reads, the other pin
/// orders, the generic box over an `X` card, the remaining refusals and the file-stem choice, the diode families with
/// their evidence, and the definition list with its helpers. They use the record's public API only.
#[cfg(test)]
mod extra_tests {
    use super::*;

    const DIOTEC: &str = "\
* SPICE model NPN bipolar transistor ***QDEMO***
* Use the symbol file ***QDEMO.asy***
* (c) Diotec Semiconductor AG
* www.diotec.com
* 2017-12-13
.subckt QDEMO  C  B  E  params: Vceo=45 Vcbo=50 Vebo=5 Ic=800m hfe=630 Ices=2n Vbe=1200m ft=100Meg Ccbo=3.5p Cebo=9p Rc=1 Rb=.1 Re=.1 Eg=1.11 Xti=3
* the twelve datasheet parameters in the comment block
Q  C B E  Transistor
.model Transistor NPN(Is={Ices/2} Bf={hfe} Bvcbo={Vcbo} Bvbe={-Vebo} Vceo={Vceo} Vje={Vbe} Tf={1/(2*pi*ft)} Eg={Eg} Xti={Xti} Icrating={Ic} Cjc={Ccbo*2} Cje={Cebo*2} Rc={Rc} Rb={Rb} Re={Re} mfg=Diotec type=npn foo=1 bar=2)
.ends
";

    fn lib_of(name: &str, text: &str) -> (Library, usize) {
        let mut lib = Library::new();
        let fid = lib.load_text(Path::new(name), text);
        (lib, fid)
    }

    fn read_one(name: &str, text: &str) -> UserModel {
        let (mut lib, fid) = lib_of(name, text);
        match read(&mut lib, fid, None) {
            Ok(m) => m,
            Err(d) => panic!("refused {name}: {d:?}"),
        }
    }

    fn read_choose(name: &str, text: &str, choose: &str) -> UserModel {
        let (mut lib, fid) = lib_of(name, text);
        match read(&mut lib, fid, Some(choose)) {
            Ok(m) => m,
            Err(d) => panic!("refused {name}: {d:?}"),
        }
    }

    fn refuse(name: &str, text: &str) -> Vec<Diag> {
        let (mut lib, fid) = lib_of(name, text);
        match read(&mut lib, fid, None) {
            Ok(m) => panic!("accepted {name}: {m:?}"),
            Err(d) => d,
        }
    }

    #[test]
    fn diotec_like_record_full_parameter_set() {
        let m = read_one("QDEMO.lib", DIOTEC);
        assert_eq!((m.kind.as_str(), m.part_kind.as_str(), m.device.as_str()), ("npn", "transistor.npn", "npn"));
        assert_eq!(m.model, "QDEMO");
        assert_eq!(m.model_card.as_deref(), Some("Transistor"));
        assert_eq!(m.pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["C", "B", "E"]);
        assert_eq!(m.pins.iter().map(|p| p.role.clone().unwrap_or_default()).collect::<Vec<_>>(), vec!["c", "b", "e"]);
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        let live = m.live.as_ref().expect("live values");
        assert_eq!((live.device.as_str(), live.class.as_str(), live.variant.as_deref()), ("npn", "exact", None));
        assert_eq!(live.params.len(), 12, "{:?}", live.params);
        assert_eq!(live.params["is"], 1e-9);
        assert_eq!(live.params["bf"], 630.0);
        assert_eq!(live.params["br"], 1.0);
        assert_eq!(live.params["vje"], 1.2);
        assert!((live.params["tf"] - 1.5915494309189535e-9).abs() <= 1e-18);
        assert_eq!(live.params["eg"], 1.11);
        assert_eq!(live.params["xti"], 3.0);
        assert_eq!(live.params["cjc"], 7e-12);
        assert_eq!(live.params["cje"], 1.8e-11);
        assert_eq!(live.params["rc"], 1.0);
        assert_eq!(live.params["rb"], 0.1);
        assert_eq!(live.params["re"], 0.1);
        assert!(live.note.contains("BVCBO") && live.note.contains("BVBE"), "{}", live.note);
        assert!(m.diags.is_empty(), "{:?}", m.diags);
        // the card values and the environment the part builder's electrical fields read
        assert_eq!(m.card_values["vceo"], 45.0);
        assert_eq!(m.card_values["icrating"], 0.8);
        assert_eq!(m.environment["ft"], 1e8);
        assert_eq!(m.environment["hfe"], 630.0);
        // provenance and the self-contained text
        assert_eq!((m.source.name.as_str(), m.source.encoding.as_str(), m.source.dialect.as_str()), ("QDEMO.lib", "utf-8", "ltspice"));
        assert!(m.text.contains(".subckt QDEMO") && m.text.contains(".model Transistor NPN("));
        assert!(!m.text.to_ascii_lowercase().contains(".include"));
        assert!(!m.text.contains("C:\\") && !m.text.contains("D:\\"));
        assert_eq!(m.text_bytes, m.text.len());
        assert_eq!(m.text_sha256, sha256_hex(m.text.as_bytes()));
        assert!(m.converter.iter().any(|(r, _)| r.contains("unknown params removed")), "{:?}", m.converter);
    }

    #[test]
    fn pin_maps_for_the_other_pin_orders() {
        // E C B
        let m = read_one("ecb.lib", ".subckt X E C B\nQ1 C B E Q\n.model Q NPN(Bf=100)\n.ends\n");
        assert_eq!(m.pinmap, vec![Some(1), Some(2), Some(0)]);
        // a diode header K A
        let m = read_one("ka.lib", ".subckt X K A\nD1 K A DM\n.model DM D(Is=1n)\n.ends\n");
        assert_eq!(m.pinmap, vec![Some(1), Some(0)]);
        assert_eq!(m.pins[0].role.as_deref(), Some("cathode"));
        // a 4-pin MOSFET keeps the bulk node but maps d g s
        let m = read_one("mos4.lib", ".subckt M D G S B\nM1 D G S B DM\n.model DM NMOS(Level=1 Vto=2 Kp=1m)\n.ends\n");
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        assert_eq!(m.pins.len(), 4);
        assert_eq!(m.pins[3].role, None);
    }

    #[test]
    fn the_generic_box_and_the_x_card() {
        // one transistor wins over a body diode and a gate resistor
        let m = read_one("body.lib", ".subckt X C B E\nQ1 C B E Q\nD1 E C DB\n.model Q NPN(Bf=100)\n.model DB D(Is=1n)\n.ends\n");
        assert_eq!(m.kind, "npn");
        // an X card is never followed: the box keeps the file's pins and embeds its target
        let text = ".subckt X C B E\nQ1 C B E Q\nX1 C B E HELPER\n.model Q NPN(Bf=100)\n.ends\n.subckt HELPER C B E\nQ9 C B E Q2\n.model Q2 NPN(Bf=100)\n.ends\n";
        let m = read_choose("x.lib", text, "X");
        assert_eq!((m.kind.as_str(), m.part_kind.as_str(), m.device.as_str()), ("other", "generic.subckt", "subckt"));
        assert_eq!(m.pinmap, vec![Some(0), Some(1), Some(2)]);
        assert!(m.live.is_none());
        assert!(m.diags.iter().any(|d| d.code == W_MODEL_OTHER));
        assert!(m.text.contains(".subckt HELPER"));
    }

    #[test]
    fn the_other_refusals_and_the_stem_pick() {
        // an LTspice encrypted file header
        let d = refuse("enc.lib", "LTspice Encrypted File\nbytes\n");
        assert_eq!(d[0].code, E_MODEL_ENCRYPTED);
        // an undefined value with no circuit reference
        let d = refuse("bad.lib", ".model Q NPN(Bf=2*foo Is=1n)\n");
        assert_eq!(d[0].code, E_MODEL_EXPR);
        assert!(d[0].message.contains("foo"), "{}", d[0].message);
        // a type with no part
        let d = refuse("r.lib", ".model R1 R(Value=1k)\n");
        assert_eq!(d[0].code, E_MODEL_TYPE);
        // the file-stem pick among several definitions
        let text = ".subckt A C B E\nQ1 C B E QA\n.model QA NPN(Bf=100)\n.ends\n.subckt B C B E\nQ1 C B E QB\n.model QB NPN(Bf=200)\n.ends\n";
        let m = read_one("B.lib", text);
        assert_eq!(m.model, "B");
        assert_eq!(m.chosen, 1);
    }

    #[test]
    fn diode_families_and_the_1n4148_regression() {
        // the 1N4148 card with BV=100 IBV=100u stays a diode
        let m = read_one("d.lib", ".model D1N4148 D(Is=2.52n Rs=.568 N=1.752 BV=100 IBV=100u)\n");
        assert_eq!(m.kind, "diode");
        // the zener evidence beyond BV < 60: IZT
        let m = read_one("d.lib", ".model DZ D(Is=1n BV=100 IBV=1u IZT=5m)\n");
        assert_eq!(m.kind, "zener");
        // the name families
        for (card, kind) in [
            (".model BZX84C5V1 D(Is=1n BV=5.1 IBV=5m)", "zener"),
            (".model BAT54 D(Is=1n)", "schottky"),
            (".model LED1 D(Is=1n N=2)", "led"),
        ] {
            let m = read_one("d.lib", &format!("{card}\n"));
            assert_eq!(m.kind, kind, "{card}");
        }
        // VDMOS polarity and the live variant
        let m = read_one("vd.lib", ".model V1 VDMOS(pchan Vto=-3 Kp=2)\n");
        assert_eq!((m.kind.as_str(), m.device.as_str()), ("pmos", "pmos"));
        assert_eq!(m.live.as_ref().and_then(|l| l.variant.clone()).as_deref(), Some("vdmos"));
        // a level 14 card is model-only with the warning
        let m = read_one("mx14.lib", ".model MX NMOS(Level=14 Vto=1)\n");
        assert!(m.live.is_none());
        assert!(m.diags.iter().any(|d| d.code == W_MODEL_LIVE_NONE));
    }

    #[test]
    fn definitions_lines_tables_and_helpers() {
        // definitions: line order, chosen index, line numbers
        let text = ".subckt A C B E\nQ1 C B E QA\n.model QA NPN(Bf=100)\n.ends\n.model B NPN(Bf=200)\n";
        let m = read_choose("two.lib", text, "B");
        assert_eq!(m.defs.len(), 2);
        assert_eq!(m.chosen, 1);
        assert_eq!(m.defs[0].line, 1);
        assert_eq!(m.defs[1].line, 5);
        assert_eq!((m.defs[0].kind.as_str(), m.defs[1].kind.as_str()), ("subckt", "model"));
        assert_eq!(m.defs[0].pins, vec!["C", "B", "E"]);
        assert!(m.defs[1].pins.is_empty());
        assert_eq!(m.defs[1].mtype, "NPN");
        // the kind tables
        assert_eq!(engine_pins("npn"), vec!["c", "b", "e"]);
        assert_eq!(engine_pins("zener"), vec!["anode", "cathode"]);
        assert_eq!(part_kind("other"), "generic.subckt");
        assert_eq!(part_kind("zener"), "diode.zener");
        // a plain card has no pins; the engine pins come from the kind
        let m = read_one("q.lib", ".model Q2N2222 NPN(Is=1e-14 Bf=200)\n");
        assert!(m.pins.is_empty() && m.pinmap.is_empty());
        assert_eq!(m.device_pins(), vec!["c", "b", "e"]);
        assert_eq!(m.mpn(), "Q2N2222");
        assert!(m.live_ready());
    }
}
