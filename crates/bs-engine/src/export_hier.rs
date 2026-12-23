//! Hierarchical ngspice netlist export (tracker item P17).
//!
//! [`to_spice_hier`] writes a deck in which every sheet *definition* used by a `.bsc` document becomes one
//! `.subckt` and every sheet *placement* becomes one `X` line, instead of the flat deck that
//! [`crate::export::to_spice`] writes after `hier::flatten`.
//!
//! # API
//!
//! ```ignore
//! pub fn to_spice_hier(src: &str, base: &Path) -> Result<String, Vec<Diag>>
//! ```
//!
//! * `src` is the **raw** `.bsc` text, before flattening: the hierarchy is read from the document's `sheets` /
//!   `ports` / `globals` / `power` fields, not from a loaded `Circuit` (loading flattens, `hier.rs`).
//! * `base` is the folder a sheet `file` is relative to, exactly as `bs_engine::load_path` uses it (`load_path`
//!   passes the folder of the `.bsc` file). `to_spice_hier` loads every sheet file into its `doc` itself
//!   (`hier::resolve_sheet_files`). Use `Path::new(".")` for a document whose sheets are all embedded.
//! * On success the deck has **no analysis lines and no `.end`**: like the flat CLI deck (`bspice export-spice`
//!   writes `to_spice`, not `to_spice_deck`), the caller appends `.op` / `.tran ...` / `.end` (or passes it to the
//!   ngspice bridge, which adds `.end`). This answers D13 for the CLI worker; a WASM / app caller that wants the
//!   `to_spice_deck` shape appends its analyses and `.end` itself.
//! * On refusal the `Diag`s are the ones that stopped the export; each names the sheet and the pin / part
//!   (for example `Sheet S1 (Stage) has a pin VCC ...`, or `U1 (LM358)`).
//!
//! # What is written
//!
//! * One `.subckt <name> <pins...>` per **canonical sheet content** (not per placement): two placements of the
//!   same child document, even one embedded and one loaded from a `file`, share one definition and get two `X`
//!   lines. The canonical content is the child document serialised without `name`, `category`, `description`,
//!   `sim`, `graphics` and `probes` (the fields that do not change the deck), so two placements of the same
//!   file and two structurally equal embedded documents are one definition (D2).
//! * Definition names: the sheet `name`, trimmed and sanitised to `[A-Za-z0-9_]` (every other character becomes
//!   `_`; a name that starts with a digit gets an `N` in front, an empty name becomes `Sheet_<instance id>`).
//!   The first definition with a base name keeps it; a second, *different* content with the same base name
//!   (also one whose sanitised name collides) gets `_2`, then `_3`. Names are compared case-insensitively (SPICE
//!   names are), so `Stage` and `STAGE` are one base name (D3).
//! * The pins of a definition are the placement's **sheet pins in their declared order** that reach inside the
//!   sheet: a pin that names a child `port`, or a pin whose name is a label inside the child (the engine's
//!   "a module needs no port drawn on the wire" rule, `hier.rs`). A pin that reaches nothing inside connects
//!   nothing in the flat deck either and is left out of the subcircuit. All placements of one definition must
//!   have the same pin set; a child port with no pin, and two placements of one content with different
//!   port/label pin sets, are refused with a `Diag` naming the sheet (D4).
//! * Pin names are sanitised the same way and made unique (`_2`); a pin named `0`, `GND` (any case) or one whose
//!   internal net is the ground net is a ground pin: it is written as node `0` in the `X` line and is not a
//!   formal of the `.subckt`, as in the flat deck (`spice_net_names`). A pin whose name is a global label /
//!   power flag / isolated-ground domain of the sheet is **refused** (D4: the two would be one node inside the
//!   sheet and the `.subckt` would silently unify a formal with a global).
//! * Global labels and power flags **inside a sheet** become **extra ports** on the `.subckt`, named
//!   `G_<sanitised name>` (D5; never `.global`, which would let a formal of the same name unify with the
//!   global). This applies to every global name used anywhere below the sheet, not only at its own level, so an
//!   inner global is passed up through every enclosing definition and joined once at the top level; the names are
//!   sorted so a definition's interface does not depend on placement order. Isolated-ground domain names are
//!   globals in the engine and travel the same way. A power flag with a voltage (`v`) keeps its `PWR_<net>`
//!   source: it is hoisted to the top level, one source per net, exactly as the flat deck writes it (D6).
//! * Isolated-ground barriers (`r_iso` / `c_iso`, the 1 GOhm ones): the flat first symbol of each domain carries
//!   the barrier; the hierarchical deck writes that barrier **once, at the top level**, and never inside a
//!   `.subckt` (a sheet placed twice would otherwise put two barriers in parallel). The name and node are the
//!   flat deck's, so the deck has the same barrier as the flat one (D6).
//! * Open-input ties (`R_LOGIC_OPEN_<net> ... 1e9`): whether a net gets one is decided on the **flat** circuit,
//!   as the flat deck does (a net that only logic inputs touch, D8), so the two decks tie the same nets. Where the
//!   tie is written depends on how far the net reaches:
//!   * a net **local to a definition** (no sheet port on it) gets the tie **inside that `.subckt`**, on the body's
//!     own node name. Node 0 is global, so the tie is right for every placement; and because the net does not
//!     cross a port, each placement expands to its own net, exactly one tie per flat net, as the flat deck has.
//!   * a net that **reaches a sheet port** has its tie written **once at the level where the net is complete**:
//!     the top level when it reaches the top (the tie uses the `X` line's node name, the flat deck's name for the
//!     net), else inside the enclosing definition whose body holds the complete net. Writing a port net's tie
//!     inside the definition that *uses* the port instead would add one tie per placement and could put several
//!     1 GOhm ties in parallel on a net the flat deck ties once.
//!   * if a tied net cannot be mapped to one such level (a malformed tree), the export is **refused** with a
//!     `Diag` naming the sheet and the net, never written at a guessed level. No valid circuit seen so far takes
//!     this path: the level is derived from the flattened tree (the part paths and the `P|`/`G|` join keys), and
//!     every tied net of a valid tree has exactly one complete level.
//!   The tie element is a resistor from the node to 0; inside a body its id is deduplicated against the body's
//!   cards (`R_LOGIC_OPEN_<node>`, else `_2`), at the top it is the flat deck's own line.
//! * Vendor (`subckt`) parts: refused anywhere in the document with a `Diag` naming the part and, inside a
//!   sheet, the sheet; the accurate deck path is flat and stays that way (D10).
//! * Nested sheets are supported: the definitions are written side by side (SPICE does not nest `.subckt`
//!   blocks) and a definition's body holds `X` lines for the sheets inside it. ngspice accepts a definition
//!   after its use (checked on the vendored ngspice-47, survey section 6), so the definitions come last.
//! * A `.subckt` body is written with this module's own card writer from the **definition's own netlist**: it
//!   reuses `export::part_lines` and `export::spice_ids` (one documented visibility seam in `export.rs`) and
//!   gives the body's parts the circuit temperature, so the cards are the flat deck's cards for that sheet. It
//!   leaves out the flat title lines, the `.temp` card (once, at the top), the flat ids' instance prefixes (a
//!   definition's ids are subcircuit-local; the deck keeps them plain) and the flat deck's top-level tie lines;
//!   the body writes the ties of its own local nets (above) under the body's node names.
//!   `.model` cards of a body stay inside its `.subckt`, which ngspice-47 scopes per definition (survey,
//!   section 6); two definitions may therefore both define the same model name.
//! * A top-level circuit without sheets still gets a valid deck: the root cards are the flat deck's cards with
//!   the flat deck's node names, and for a plain circuit (no sheets, no globals/power) `to_spice_hier` returns
//!   exactly [`crate::export::to_spice`]'s text (the unit test pins that down).
//!
//! # Flat deck / hierarchical deck node mapping (D9, for the flat-vs-hier proof)
//!
//! * A top-level net keeps its flat deck name (`spice_net_names` on the flat circuit, e.g. `VCC`, `S1_VIN`,
//!   `S1_N_12_0`). Root parts are written with those names, and the `X` lines connect to them.
//! * A net **inside** a definition is named from that definition's own (unflattened) netlist: local labels,
//!   ports and unnamed-net coordinates, sanitised to `[A-Za-z0-9_]`. The flat deck prefixes the same net with
//!   the instance path (`S1/`), so for placement `S1`, flat `S1_VOUT` is `XS1.VOUT`, flat `S1_N_12_0` is
//!   `XS1.N_12_0`; for a nested placement `S1/S2`, flat `S1_S2_VOUT` is `XS1.XS2.VOUT` (ngspice shows
//!   subcircuit internal nodes as `V(X1.MID)`, survey section 6).
//! * A net that crosses a port boundary is the `X` line's node at the parent level and the formal pin's node
//!   inside: flat `S1_VIN` -> top node `S1_VIN` -> `XS1.VIN` inside. A global inside a sheet is the same node at
//!   every level it crosses (e.g. `VCC` at the top, `XS1.G_VCC` inside); the extra-port formal has the `G_`
//!   prefix, so the flat name `VCC` maps to `XS1.G_VCC`.
//! * An exported element's own internal nodes carry its element name, and the flat deck's element name has the
//!   instance prefix after the element letter: part `F0` in sheet `S1` is `AF0` inside the definition and
//!   `AS1_F0` in the flat deck, so flat `AS1_F0_S0` is `XS1.AF0_S0` (strip `<instance>_` after the leading
//!   element letter, not before it). ngspice adds bookkeeping nodes of its own for some primitives
//!   (`a.xs1.af0_dac#branch_1_0`); they are compared through the element they belong to.
//! * A name can gain a `_2` suffix when two different nets of one definition would sanitise to one name; the
//!   rule is the flat `spice_net_names` rule (case-insensitive uniqueness), applied per definition.
//! * When two pins (or a pin and a global) of one sheet are one net inside the sheet, the `.subckt` declares
//!   both pins: only the first one's node carries that net in the body, the other is a declared terminal that
//!   the `X` lines join. Every placement passes the same node to both terminals at the top level (the flat
//!   deck joins the two parent nets too, since it sees the same internal tie), and a nested body passes two of
//!   its own nets that the enclosing `X` line joins further up; the expansion therefore makes them one node,
//!   as in the flat deck. No element is added: a 0 V source between the two would be a shorted source once the
//!   terminals are the same expanded node, which ngspice refuses (checked on the vendored ngspice-47).
//!
//! Checked on the vendored ngspice-47 while this module was written (evidence in the worker report): the 21
//! hierarchical `examples/**/*.bsc` export and `.op` runs on 16 of them, exactly the 16 whose flat deck runs
//! (the other 5 fail on the flat deck too, from the `gate` parts the flat exporter leaves out); over those 16,
//! 616 node voltages map flat <-> hierarchical and all match within 1e-6 relative.
//!
//! # Refusals (all as a `Diag` naming the sheet and the pin / part)
//!
//! * a vendor (`subckt`) part anywhere (D10);
//! * a pin / port that shadows a global label, power flag or isolated-domain name of its sheet (D4);
//! * duplicate sheet ids in one level, empty sheet ids, a sheet without a document, more than 16 levels;
//! * a child port with no matching pin, a pin set that differs between two placements of one definition,
//!   duplicate port names, empty pin / port / global names; bus-named (`D[0..7]`) pins are not connection
//!   points in the engine and are left out;
//! * a circuit the flat loader refuses (the flat `from_file` checks run first, so `--hier` never accepts a
//!   circuit the flat export would reject).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde_json::Map;

use crate::circuit::{self, BscFile, Circuit, LabelDef, PartDef, SheetDef};
use crate::diag::{codes, Diag};
use crate::export;
use crate::hier;

/// Write a hierarchical ngspice deck for the raw `.bsc` document `src` (see the module docs for the signature,
/// the emitted deck and every rule). No analysis lines and no `.end`; `base` is the folder sheet `file`s are
/// relative to, as in `bs_engine::load_path`.
pub fn to_spice_hier(src: &str, base: &Path) -> Result<String, Vec<Diag>> {
    // (1) the raw document: the hierarchy is only in the pre-flatten file
    let mut raw = circuit::parse_file(src)?;
    let load = hier::resolve_sheet_files(&mut raw, base, 0);
    if crate::diag::has_errors(&load) {
        return Err(load);
    }
    // (2) the exporter's own restrictions (vendor parts, pin/global shadowing, ids, pins)
    let mut diags = Vec::new();
    validate_tree(&raw, "", 0, &mut diags);
    if crate::diag::has_errors(&diags) {
        return Err(diags);
    }
    // (3) the flat circuit: it supplies the top-level net names, the root cards, the hoisted barriers/power
    // sources and the flat open-input ties; it also runs the same checks `load_path` runs for the flat export
    let flat = crate::from_file(raw.clone())?;
    let mut b = Builder::new(raw, flat);
    b.build(&mut diags)?;
    if crate::diag::has_errors(&diags) {
        return Err(diags);
    }
    b.render()
}

// ---------------------------------------------------------------------------------------------------------------
// small helpers

fn model_name(p: &PartDef) -> Option<String> {
    ["model", "modelId", "value"]
        .iter()
        .find_map(|k| p.p.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn sheet_label(path: &str, name: &str) -> String {
    let n = name.trim();
    if n.is_empty() {
        path.to_string()
    } else {
        format!("{path} ({n})")
    }
}

fn is_ground_name(n: &str) -> bool {
    n == "0" || n.eq_ignore_ascii_case("gnd")
}

/// SPICE-safe node / definition name: `[A-Za-z0-9_]`, anything else `_`; empty becomes `_`, a leading digit gets
/// an `N` in front (a node token that starts with a digit would read as a node number in SPICE).
fn sanitize(s: &str) -> String {
    let mut out: String = s
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() {
        out.push('_');
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'N');
    }
    out
}

/// A name made unique in `used` (case-insensitively, as SPICE names are): the name itself, else `<name>_2`, `_3`.
fn unique_name(used: &mut HashSet<String>, base: &str) -> String {
    let base = if base.is_empty() { "_" } else { base };
    let mut cand = base.to_string();
    let mut k = 2;
    while !used.insert(cand.to_ascii_lowercase()) {
        cand = format!("{base}_{k}");
        k += 1;
    }
    cand
}

/// The instance path of a flattened part id: `S1/S2/R1` -> `S1/S2`; a top-level part -> `""`.
fn instance_path(id: &str) -> &str {
    id.rfind('/').map_or("", |i| &id[..i])
}

/// The parent of an instance path: `S1/S2` -> `S1`; a top-level placement -> `""`.
fn parent_path(path: &str) -> String {
    path.rfind('/').map_or(String::new(), |i| path[..i].to_string())
}

/// How many sheet instances a path holds: `""` -> 0, `S1` -> 1, `S1/S2` -> 2.
fn path_depth(path: &str) -> usize {
    if path.is_empty() {
        0
    } else {
        path.split('/').count()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// validation of the raw document

fn validate_tree(doc: &BscFile, path: &str, depth: usize, diags: &mut Vec<Diag>) {
    if path.is_empty() {
        check_parts(doc, None, diags);
    }
    let mut ids: HashSet<String> = HashSet::new();
    for sh in &doc.sheets {
        let id = sh.id.trim();
        let parent = if path.is_empty() { "the top level".to_string() } else { format!("sheet {path}") };
        if id.is_empty() {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("A sheet on {parent} has no id."),
                "Give every sheet an id such as S1.".to_string(),
            ));
            continue;
        }
        let here = if path.is_empty() { id.to_string() } else { format!("{path}/{id}") };
        if !ids.insert(id.to_string()) {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Two sheets on {parent} have the id {id}."),
                "Give one of the two sheets another id.".to_string(),
            ));
        }
        let Some(child) = sh.doc.as_deref() else {
            diags.push(Diag::error(
                codes::E_MODEL,
                match &sh.file {
                    Some(f) => format!("Sheet {here} refers to {f}, which is not loaded."),
                    None => format!("Sheet {here} has no document."),
                },
                format!("Embed the child document in sheet {here} or put its file next to the parent file."),
            ));
            continue;
        };
        let title = sheet_label(&here, &sh.name);
        let mut pins: HashSet<String> = HashSet::new();
        for p in &sh.pins {
            let nm = p.name.trim();
            if nm.is_empty() {
                diags.push(Diag::error(
                    codes::E_MODEL,
                    format!("Sheet {title} has a pin with no name."),
                    "Give the pin a name.".to_string(),
                ));
            } else if !pins.insert(nm.to_string()) {
                diags.push(Diag::error(
                    codes::E_MODEL,
                    format!("Sheet {title} has two pins named {nm}."),
                    format!("Rename one of the {nm} pins."),
                ));
            }
        }
        check_parts(child, Some(&title), diags);
        check_ports(child, &title, diags);
        if depth >= 16 {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {title} is nested more than 16 levels deep."),
                format!("Remove the recursive sheet {title}."),
            ));
            continue;
        }
        validate_tree(child, &here, depth + 1, diags);
    }
}

fn check_parts(doc: &BscFile, sheet: Option<&str>, diags: &mut Vec<Diag>) {
    for p in &doc.parts {
        if p.kind != "subckt" {
            continue;
        }
        let name = model_name(p).map(|m| format!(" ({m})")).unwrap_or_default();
        let msg = match sheet {
            Some(s) => format!("Sheet {s} holds the vendor model part {}{name}.", p.id),
            None => format!("{}{name} is a vendor model part at the top level.", p.id),
        };
        diags.push(
            Diag::error(
                codes::E_MODEL,
                format!("{msg} Hierarchical export does not write vendor models."),
                "Export without --hier.".to_string(),
            )
            .with_parts([p.id.clone()])
            .with_at(p.pins.clone()),
        );
    }
}

/// Names that are global inside one sheet: `globals`, non-ground `power` and isolated-ground domain names. Ground
/// names are excluded (a pin named `GND` is a ground pin, not a shadowing one).
fn own_globals(doc: &BscFile) -> HashSet<String> {
    let mut out = HashSet::new();
    for g in &doc.globals {
        let nm = g.name.trim();
        if !nm.is_empty() && !hier::is_bus_name(nm) && !is_ground_name(nm) {
            out.insert(nm.to_string());
        }
    }
    for pw in &doc.power {
        let nm = pw.net.trim();
        if !pw.is_ground() && !nm.is_empty() && !hier::is_bus_name(nm) {
            out.insert(nm.to_string());
        }
    }
    for p in &doc.parts {
        if p.kind == "gnd" {
            if let Some(d) = circuit::gnd_domain(&p.p) {
                out.insert(d);
            }
        }
    }
    out
}

fn check_ports(doc: &BscFile, sheet: &str, diags: &mut Vec<Diag>) {
    let globals = own_globals(doc);
    let mut seen: HashSet<String> = HashSet::new();
    for po in &doc.ports {
        let nm = po.name.trim();
        if nm.is_empty() {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {sheet} has a port with no name."),
                "Give the port a name or remove it.".to_string(),
            ));
        } else if hier::is_bus_name(nm) {
            // a bus name never joins a net (rule 8), so it is not a connection point of the sheet:
            // nothing to refuse, and it is not a formal pin
        } else if !seen.insert(nm.to_string()) {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {sheet} has two ports named {nm}."),
                format!("Rename one of the {nm} ports."),
            ));
        } else if globals.contains(nm) {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {sheet} has the pin {nm}, which is also a global label or power flag inside the sheet."),
                format!("Rename the pin or the global label {nm}. A .subckt pin cannot be a global."),
            ));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// canonical content, interfaces and definitions

/// The netlist-relevant content of a child document, as a stable string. The fields that do not change the deck
/// (`name`, `category`, `description`, `sim`, `graphics`, `probes`) are cleared; everything else - parts with
/// their settings (including `bypass` and symbol data), wires, labels, ports, globals, power, nested sheets and
/// the `extra` keys such as `symbols` - is kept, because it changes the netlist.
fn canonical_content(f: &BscFile) -> String {
    let mut q = f.clone();
    q.name.clear();
    q.category.clear();
    q.description.clear();
    q.sim = Default::default();
    q.graphics.clear();
    q.probes.clear();
    serde_json::to_string(&q).unwrap_or_default()
}

/// A pin of a definition: the placement's sheet pin name and the child grid point it connects to (a port, or a
/// label of the same name inside the child).
#[derive(Clone)]
struct Face {
    name: String,
    at: [i32; 2],
}

/// One `.subckt` definition: a canonical child document, the interface found for its first placement, the
/// non-ground global names that cross it, and the written body.
struct Defn {
    name: String,
    child: BscFile,
    faces: Vec<Face>,
    extras: Vec<String>,
    formals: Vec<String>,
    slots: Vec<Slot>,
    body: String,
}

/// All the non-ground global / power / isolated-domain names used by `doc` or any sheet below it, sorted. This is
/// the set of names a definition must pass as extra ports so that a global declared in a deep sheet is still one
/// net at the top.
fn subtree_globals(doc: &BscFile) -> Vec<String> {
    fn walk(doc: &BscFile, set: &mut BTreeSet<String>) {
        for g in &doc.globals {
            let nm = g.name.trim();
            if !nm.is_empty() && !hier::is_bus_name(nm) && !is_ground_name(nm) {
                set.insert(nm.to_string());
            }
        }
        for pw in &doc.power {
            let nm = pw.net.trim();
            if !pw.is_ground() && !nm.is_empty() && !hier::is_bus_name(nm) {
                set.insert(nm.to_string());
            }
        }
        for p in &doc.parts {
            if p.kind == "gnd" {
                if let Some(d) = circuit::gnd_domain(&p.p) {
                    set.insert(d);
                }
            }
        }
        for sh in &doc.sheets {
            if let Some(c) = sh.doc.as_deref() {
                walk(c, set);
            }
        }
    }
    let mut set = BTreeSet::new();
    walk(doc, &mut set);
    set.into_iter().collect()
}

/// The interface a placement gives its definition: the sheet pins in declared order that reach a child port
/// (preferred) or a child label of the same name. A pin that matches neither reaches nothing inside the sheet,
/// as in the flat deck, and is not a formal. A child port with no pin is a `Diag` here (a port is a connection
/// point of the definition, so it must be on every placement); so is a pin that shadows a global of the sheet.
fn faces_of(sh: &SheetDef, child: &BscFile, title: &str, diags: &mut Vec<Diag>) -> Vec<Face> {
    let globals = own_globals(child);
    let usable = |l: &LabelDef| -> bool {
        let nm = l.name.trim();
        !nm.is_empty() && !hier::is_bus_name(nm)
    };
    let ports: Vec<&LabelDef> = child.ports.iter().filter(|p| usable(p)).collect();
    for po in &ports {
        let nm = po.name.trim();
        if !sh.pins.iter().any(|p| p.name.trim() == nm) {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {title} has no pin for its child's port {nm}."),
                format!("Add a pin named {nm} to the sheet, or remove the port from the child document."),
            ));
        }
    }
    let mut out: Vec<Face> = Vec::new();
    for pin in &sh.pins {
        let nm = pin.name.trim();
        if nm.is_empty() || hier::is_bus_name(nm) || out.iter().any(|f| f.name == nm) {
            continue;
        }
        let face = if let Some(po) = ports.iter().find(|po| po.name.trim() == nm) {
            Some(Face { name: nm.to_string(), at: po.at })
        } else {
            child.labels.iter().find(|l| usable(l) && l.name.trim() == nm).map(|l| Face { name: nm.to_string(), at: l.at })
        };
        let Some(face) = face else { continue };
        if globals.contains(nm) {
            diags.push(Diag::error(
                codes::E_MODEL,
                format!("Sheet {title} has the pin {nm}, which is also a global label or power flag inside the sheet."),
                format!("Rename the pin or the global label {nm}. A .subckt pin cannot be a global."),
            ));
            continue;
        }
        out.push(face);
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// one definition's body

/// A boundary of a definition inside its body netlist: a pin or an extra port, the node it is given.
#[derive(Clone)]
struct Slot {
    /// the pin / global name as written in the sheet (for lookups in the parent)
    raw: String,
    /// the node name inside the `.subckt` ("0" for a ground pin)
    node: String,
    /// the body net this boundary is on (the tie rule must never tie a boundary net inside the body)
    net: usize,
    ground: bool,
    extra: bool,
}

/// The body netlist of one definition and the naming decided for it.
struct Plan {
    bc: Circuit,
    names: Vec<String>,
    slots: Vec<Slot>,
    extra_nets: HashMap<String, usize>,
}

/// The child document as a plain circuit at its own level: ports, globals and power flags become labels (so the
/// engine's own netlister, one-name-per-sheet rule and ground rule apply), nested sheet pins become the pins of
/// the `X` lines this module writes, and a global used only below this sheet gets a private label so its extra
/// port has a net to connect an inner `X` line to.
fn prepare_def(def: &Defn) -> (BscFile, HashMap<String, [i32; 2]>) {
    let child = &def.child;
    let mut prep = child.clone();
    prep.sheets.clear();
    prep.ports.clear();
    prep.globals.clear();
    prep.power.clear();
    let mut extra_points: HashMap<String, [i32; 2]> = HashMap::new();
    fn label(prep: &mut BscFile, name: &str, at: [i32; 2], keys: Vec<String>, rank: i64) {
        let mut extra = Map::new();
        extra.insert("keys".into(), serde_json::json!(keys));
        extra.insert("rank".into(), serde_json::Value::from(rank));
        prep.labels.push(LabelDef { name: name.to_string(), at, extra });
    }
    // ports are labels of the sheet's own namespace (the flat `L|<port>` key)
    for po in &child.ports {
        let nm = po.name.trim();
        if nm.is_empty() || hier::is_bus_name(nm) {
            continue;
        }
        let keys = if is_ground_name(nm) { vec!["GROUND".to_string()] } else { vec![format!("L|{nm}")] };
        label(&mut prep, &po.name, po.at, keys, 2);
    }
    // the sheet's own globals and power flags: global across sheets in the flat deck, here one node inside the
    // definition (the extra port joins the copies at the parent)
    for g in &child.globals {
        let nm = g.name.trim();
        if nm.is_empty() || hier::is_bus_name(nm) {
            continue;
        }
        let keys = if is_ground_name(nm) { vec!["GROUND".to_string()] } else { vec![format!("L|{nm}")] };
        label(&mut prep, &g.name, g.at, keys, 1);
    }
    for pw in &child.power {
        let nm = pw.net.trim();
        if nm.is_empty() || hier::is_bus_name(nm) {
            continue;
        }
        let keys = if pw.is_ground() || is_ground_name(nm) { vec!["GROUND".to_string()] } else { vec![format!("L|{nm}")] };
        label(&mut prep, &pw.net, pw.at, keys, 3);
    }
    // the pins of the nested sheets: connection points of the parent's body, never names of the parent's net
    for sh in &child.sheets {
        for sp in &sh.pins {
            let nm = sp.name.trim();
            if nm.is_empty() || hier::is_bus_name(nm) {
                continue;
            }
            let key = format!("P|{}:{nm}", sh.id.trim());
            label(&mut prep, &format!("{}/{}", sh.id.trim(), nm), sh.pin_at(sp), vec![key], -1);
        }
    }
    // every non-ground global of the subtree must be a net of this body, even when only a descendant uses it
    for (i, name) in def.extras.iter().enumerate() {
        if let Some(at) = extra_anchor(child, name) {
            extra_points.insert(name.clone(), at);
            continue;
        }
        let at = [9_000_000 + (i as i32) * 8, 9_000_000];
        label(&mut prep, &format!("HIER_{name}"), at, vec![format!("HIER|{name}")], 1);
        extra_points.insert(name.clone(), at);
    }
    (prep, extra_points)
}

/// Where a global name is written in one sheet: a global label, a power flag, or an isolated-ground symbol.
fn extra_anchor(doc: &BscFile, name: &str) -> Option<[i32; 2]> {
    for g in &doc.globals {
        if g.name.trim() == name && !hier::is_bus_name(name) {
            return Some(g.at);
        }
    }
    for pw in &doc.power {
        if !pw.is_ground() && pw.net.trim() == name {
            return Some(pw.at);
        }
    }
    for p in &doc.parts {
        if p.kind == "gnd" {
            if let Some(d) = circuit::gnd_domain(&p.p) {
                if d == name {
                    return p.pins.first().copied();
                }
            }
        }
    }
    None
}

fn plan_def(def: &Defn, temp: Option<f64>) -> Plan {
    let (prep, extra_points) = prepare_def(def);
    let mut bc = circuit::netlist(prep);
    if let Some(t) = temp {
        for p in &mut bc.parts {
            crate::temperature::apply_part(p, t);
        }
    }
    let mut names = export::spice_net_names(&bc);
    let mut bounds: Vec<(String, usize, bool)> = Vec::new();
    for f in &def.faces {
        let n = bc.net_at(f.at).expect("a label was placed at every formal pin");
        bounds.push((f.name.clone(), n, false));
    }
    let mut extra_nets: HashMap<String, usize> = HashMap::new();
    for name in &def.extras {
        let at = extra_points[name];
        let n = bc.net_at(at).expect("a label was placed at every extra port");
        extra_nets.insert(name.clone(), n);
        bounds.push((name.clone(), n, true));
    }
    let mut used: HashSet<String> = HashSet::new();
    let mut primary: HashMap<usize, usize> = HashMap::new();
    let mut slots: Vec<Slot> = Vec::new();
    for (raw, net, extra) in bounds {
        let base = if extra { format!("G_{}", sanitize(&raw)) } else { sanitize(&raw) };
        let node = unique_name(&mut used, &base);
        if net == 0 {
            slots.push(Slot { raw, node: "0".to_string(), net, ground: true, extra });
            continue;
        }
        if primary.contains_key(&net) {
            // another pin of the same net: a declared terminal; the X lines join it to the first one
            slots.push(Slot { raw, node, net, ground: false, extra });
        } else {
            primary.insert(net, slots.len());
            names[net] = node.clone();
            slots.push(Slot { raw, node, net, ground: false, extra });
        }
    }
    // the internal names of the body: the flat deck's `spice_net_names` rule, kept unique against the formals
    for n in 1..names.len() {
        if primary.contains_key(&n) {
            continue;
        }
        let base = if names[n].is_empty() { format!("n{n}") } else { names[n].clone() };
        names[n] = unique_name(&mut used, &base);
    }
    names[0] = "0".to_string();
    Plan { bc, names, slots, extra_nets }
}

// ---------------------------------------------------------------------------------------------------------------
// writing

fn write_body(def: &Defn, plan: &Plan, plans: &[Plan], by_content: &HashMap<String, usize>, defs: &[Defn], ties: &[String]) -> Result<String, Vec<Diag>> {
    let mut out = String::new();
    for b in &plan.bc.bypassed {
        let how = if b.mode == circuit::BYPASS_SHORT { "short: its pins are joined, no element" } else { "open: left out" };
        out.push_str(&format!("* {} bypassed ({how})\n", export::comment_text(&b.id)));
    }
    let mut cards = String::new();
    let mut models = String::new();
    let ids = export::spice_ids(&plan.bc);
    for (p, id) in plan.bc.parts.iter().zip(ids.iter()) {
        let mut q = p.clone();
        q.id = id.clone();
        if q.kind == "gnd" {
            // the domain barrier was written once at the top level (D6), never inside a definition
            q.p.remove("_iso");
            q.p.remove("r_iso");
            q.p.remove("c_iso");
        }
        export::part_lines(&plan.names, &q, &mut cards, &mut models, false);
    }
    out.push_str(&cards);
    let mut used: HashSet<String> = export::card_names(&cards).into_iter().collect();
    // the placements of the sheets inside this definition
    for sh in &def.child.sheets {
        let Some(child) = sh.doc.as_deref() else { continue };
        let Some(&j) = by_content.get(&canonical_content(child)) else {
            return Err(vec![Diag::error(
                codes::E_MODEL,
                format!("Sheet {} has no definition.", sh.id.trim()),
                "Report this circuit and export the flat netlist for it.".to_string(),
            )]);
        };
        let inner = &plans[j];
        let mut nodes: Vec<String> = Vec::new();
        for slot in &inner.slots {
            if slot.ground {
                nodes.push("0".to_string());
            } else if slot.extra {
                let Some(&n) = plan.extra_nets.get(&slot.raw) else {
                    return Err(vec![Diag::error(
                        codes::E_MODEL,
                        format!("The global {} of sheet {} is not a port of its parent sheet.", slot.raw, sh.id.trim()),
                        "Report this circuit and export the flat netlist for it.".to_string(),
                    )]);
                };
                nodes.push(plan.names[n].clone());
            } else {
                let Some(pin) = sh.pins.iter().find(|p| p.name.trim() == slot.raw) else {
                    return Err(vec![Diag::error(
                        codes::E_MODEL,
                        format!("Sheet {} has no pin {}.", sh.id.trim(), slot.raw),
                        "Give the sheet the pin its child definition needs.".to_string(),
                    )]);
                };
                let Some(n) = plan.bc.net_at(sh.pin_at(pin)) else {
                    return Err(vec![Diag::error(
                        codes::E_MODEL,
                        format!("The pin {} of sheet {} reaches no net.", slot.raw, sh.id.trim()),
                        "Report this circuit and export the flat netlist for it.".to_string(),
                    )]);
                };
                nodes.push(plan.names[n].clone());
            }
        }
        let mut id = export::elem(sh.id.trim(), 'X');
        let base = id.clone();
        let mut k = 2;
        while used.contains(&id.to_ascii_lowercase()) {
            id = format!("{base}_{k}");
            k += 1;
        }
        used.insert(id.to_ascii_lowercase());
        if nodes.is_empty() {
            out.push_str(&format!("{id} {}\n", defs[j].name));
        } else {
            out.push_str(&format!("{id} {} {}\n", nodes.join(" "), defs[j].name));
        }
    }
    // two pins of one sheet that are one net inside it: both are declared formals; the X lines above already
    // join their terminals, and an extra element there would be a shorted source in ngspice
    // the local open-input ties of this body (module docs): a 1 GOhm resistor from the net to node 0, which is
    // global, so the one body is right for every placement of the definition
    for node in ties {
        let mut id = format!("R_LOGIC_OPEN_{node}");
        let base = id.clone();
        let mut k = 2;
        while used.contains(&id.to_ascii_lowercase()) {
            id = format!("{base}_{k}");
            k += 1;
        }
        used.insert(id.to_ascii_lowercase());
        out.push_str(&format!("{id} {node} 0 1e9\n"));
    }
    out.push_str(&models);
    Ok(out)
}

/// The power flags with a voltage in the whole tree, in flatten order (a sheet's own flags before its children's),
/// one per net. Two flags of one net with different voltages are an error, as in `circuit.rs`'s `power_sources`.
fn collect_power(doc: &BscFile, out: &mut Vec<(String, [i32; 2], f64)>, diags: &mut Vec<Diag>) {
    for pw in &doc.power {
        let Some(v) = circuit::power_flag_voltage(pw) else { continue };
        let net = pw.net.trim().to_string();
        match out.iter().find(|o| o.0 == net) {
            None => out.push((net, pw.at, v)),
            Some(o) if (o.2 - v).abs() > 1e-12 * o.2.abs().max(v.abs()).max(1.0) => {
                diags.push(
                    Diag::error(
                        codes::E_PARAM,
                        format!(
                            "The power flags of net {net} give it two voltages: {} at ({}, {}) and {} at ({}, {}).",
                            crate::diag::eng(o.2, "V"),
                            o.1[0],
                            o.1[1],
                            crate::diag::eng(v, "V"),
                            pw.at[0],
                            pw.at[1]
                        ),
                        format!("Give every flag of {net} the same voltage, or rename one of them."),
                    )
                    .with_at([o.1, pw.at]),
                );
            }
            Some(_) => {}
        }
    }
    for sh in &doc.sheets {
        if let Some(c) = sh.doc.as_deref() {
            collect_power(c, out, diags);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the builder state and the top-level deck

/// One sheet placement: the definition it expands to and where it sits in the tree (the tie rule walks up it).
struct Placement {
    /// index into [`Builder::defs`]
    def: usize,
    /// the definition that holds this placement, `None` for a placement at the top level
    parent: Option<usize>,
    /// the sheet's index in its parent document (`Builder::raw` for a top-level placement, else that definition's
    /// `child`)
    sheet: usize,
}

struct Builder {
    raw: BscFile,
    flat: Circuit,
    flat_names: Vec<String>,
    temp: Option<f64>,
    defs: Vec<Defn>,
    by_content: HashMap<String, usize>,
    used_def_names: HashSet<String>,
    /// (root sheet index, definition index) in file order
    root_places: Vec<(usize, usize)>,
    /// every sheet placement by instance path (`S1`, `S1/S2`), for the open-input tie level
    placements: HashMap<String, Placement>,
    /// per definition: body net nodes whose tie is written inside the body
    body_ties: Vec<Vec<String>>,
    /// the top-level tie lines, verbatim from the flat deck
    root_ties: Vec<String>,
    /// flat label join key (`P|<path>:<pin>`, `G|<name>`) -> flat net id
    key_net: HashMap<String, usize>,
    power: Vec<(String, f64)>,
    root_count: usize,
    real_count: usize,
}

impl Builder {
    fn new(raw: BscFile, flat: Circuit) -> Builder {
        Builder {
            temp: crate::temperature::circuit_temp(&raw),
            raw,
            flat,
            flat_names: Vec::new(),
            defs: Vec::new(),
            by_content: HashMap::new(),
            used_def_names: HashSet::new(),
            root_places: Vec::new(),
            placements: HashMap::new(),
            body_ties: Vec::new(),
            root_ties: Vec::new(),
            key_net: HashMap::new(),
            power: Vec::new(),
            root_count: 0,
            real_count: 0,
        }
    }

    fn build(&mut self, diags: &mut Vec<Diag>) -> Result<(), Vec<Diag>> {
        self.flat_names = export::spice_net_names(&self.flat);
        // join keys of the flat labels -> flat net id: every sheet pin keeps a `P|<path>:<pin>` label and every
        // global a `G|<name>` label, so the top level can name the X line nodes with the flat deck's names
        for l in &self.flat.file.labels {
            if hier::is_bus_name(&l.name) {
                continue;
            }
            let Some(&n) = self.flat.net_of_point.get(&circuit::point_key(l.at)) else { continue };
            for k in hier::label_keys(l) {
                self.key_net.entry(k).or_insert(n);
            }
        }
        // power flags with a voltage, in flatten order: their PWR_<net> sources are the flat tail of parts
        let mut power: Vec<(String, [i32; 2], f64)> = Vec::new();
        collect_power(&self.raw, &mut power, diags);
        if crate::diag::has_errors(diags) {
            return Err(std::mem::take(diags));
        }
        self.power = power.iter().map(|(n, _, v)| (n.clone(), *v)).collect();
        self.real_count = self.flat.parts.len().saturating_sub(self.power.len());
        let root_ids: Vec<&str> = self.raw.parts.iter().filter(|p| p.bypass_raw().is_none()).map(|p| p.id.as_str()).collect();
        self.root_count = root_ids.len();
        for (i, id) in root_ids.iter().enumerate() {
            if self.flat.parts.get(i).map(|p| p.id.as_str()) != Some(*id) {
                return Err(vec![Diag::error(
                    codes::E_MODEL,
                    format!("The flat netlist does not line up with the hierarchy (part {id} at position {i})."),
                    "Report this circuit and export the flat netlist for it.".to_string(),
                )]);
            }
        }
        // the definitions: depth-first, file order; a content seen again reuses its definition
        let raw = self.raw.clone();
        let mut d: Vec<Diag> = Vec::new();
        self.discover(&raw, "", &mut d);
        if crate::diag::has_errors(&d) {
            return Err(d);
        }
        // each definition's body netlist, then the bodies that refer to the nested definitions' interfaces
        let mut plans: Vec<Plan> = Vec::new();
        for def in &self.defs {
            plans.push(plan_def(def, self.temp));
        }
        // every placement path, so a tied net can be placed at the level where it is complete
        let raw = self.raw.clone();
        self.record_placements(&raw, None, "");
        let (root_ties, body_ties) = self.open_input_ties(&plans)?;
        let mut bodies: Vec<String> = Vec::new();
        for (i, def) in self.defs.iter().enumerate() {
            bodies.push(write_body(def, &plans[i], &plans, &self.by_content, &self.defs, &body_ties[i])?);
        }
        for (i, def) in self.defs.iter_mut().enumerate() {
            def.formals = plans[i].slots.iter().filter(|s| !s.ground).map(|s| s.node.clone()).collect();
            def.slots = plans[i].slots.clone();
            def.body = std::mem::take(&mut bodies[i]);
        }
        self.root_ties = root_ties;
        self.body_ties = body_ties;
        Ok(())
    }

    /// Register the definition of every sheet placement, depth-first. New content creates a definition and walks
    /// its own sheets; content already seen only checks that the placement's pin set fits the interface.
    fn discover(&mut self, doc: &BscFile, prefix: &str, diags: &mut Vec<Diag>) {
        for (si, sh) in doc.sheets.iter().enumerate() {
            let Some(child) = sh.doc.as_deref() else { continue };
            let path = format!("{prefix}{}", sh.id.trim());
            let here = sheet_label(&path, &sh.name);
            let key = canonical_content(child);
            let idx = match self.by_content.get(&key).copied() {
                Some(i) => {
                    let faces = faces_of(sh, child, &here, diags);
                    let have: BTreeSet<&str> = faces.iter().map(|f| f.name.as_str()).collect();
                    let want: BTreeSet<&str> = self.defs[i].faces.iter().map(|f| f.name.as_str()).collect();
                    if have != want {
                        let want_list: Vec<&str> = want.into_iter().collect();
                        let have_list: Vec<&str> = have.into_iter().collect();
                        diags.push(Diag::error(
                            codes::E_MODEL,
                            format!(
                                "Sheet {here} has the pins [{}], but the first placement of the same sheet content has [{}].",
                                have_list.join(", "),
                                want_list.join(", ")
                            ),
                            "Give every placement of one sheet the same pins, or give the sheet its own content.".to_string(),
                        ));
                    }
                    i
                }
                None => {
                    let faces = faces_of(sh, child, &here, diags);
                    let name = self.new_def_name(sh);
                    let extras = subtree_globals(child);
                    let i = self.defs.len();
                    self.defs.push(Defn { name, child: child.clone(), faces, extras, formals: Vec::new(), slots: Vec::new(), body: String::new() });
                    self.by_content.insert(key, i);
                    self.discover(child, &format!("{path}/"), diags);
                    i
                }
            };
            if prefix.is_empty() {
                self.root_places.push((si, idx));
            }
        }
    }

    fn new_def_name(&mut self, sh: &SheetDef) -> String {
        let base = if sh.name.trim().is_empty() { format!("Sheet_{}", sanitize(&sh.id)) } else { sanitize(&sh.name) };
        unique_name(&mut self.used_def_names, &base)
    }

    /// Record every sheet placement by instance path: root and nested, and also the placements inside a content
    /// used more than once (the definitions are shared, but every path is a different instance of the tree, and a
    /// tied net's complete level is looked up by that path).
    fn record_placements(&mut self, doc: &BscFile, parent: Option<usize>, prefix: &str) {
        for (si, sh) in doc.sheets.iter().enumerate() {
            let Some(child) = sh.doc.as_deref() else { continue };
            let path = format!("{prefix}{}", sh.id.trim());
            let Some(&def) = self.by_content.get(&canonical_content(child)) else { continue };
            self.placements.insert(path.clone(), Placement { def, parent, sheet: si });
            self.record_placements(child, Some(def), &format!("{path}/"));
        }
    }

    /// The flat deck's open-input ties, each written where its net is complete (module docs). Returns the
    /// top-level lines (the flat deck's own, verbatim) and, per definition, the body net nodes to tie inside its
    /// `.subckt`; a tied net that cannot be mapped to one such level is refused with a `Diag` naming the sheet.
    fn open_input_ties(&self, plans: &[Plan]) -> Result<(Vec<String>, Vec<Vec<String>>), Vec<Diag>> {
        let flat_deck = export::to_spice(&self.flat);
        let mut net_of_name: HashMap<&str, usize> = HashMap::new();
        for (n, name) in self.flat_names.iter().enumerate() {
            net_of_name.entry(name.as_str()).or_insert(n);
        }
        // every label of the flat file with the net it lands on: its `P|` / `G|` keys say how far the net reaches
        let mut labels_of: HashMap<usize, Vec<&LabelDef>> = HashMap::new();
        for l in &self.flat.file.labels {
            if let Some(&n) = self.flat.net_of_point.get(&circuit::point_key(l.at)) {
                labels_of.entry(n).or_default().push(l);
            }
        }
        let no_labels: Vec<&LabelDef> = Vec::new();
        let mut root: Vec<String> = Vec::new();
        let mut body: Vec<Vec<String>> = vec![Vec::new(); self.defs.len()];
        let mut seen: Vec<HashSet<usize>> = vec![HashSet::new(); self.defs.len()];
        for line in flat_deck.lines() {
            let Some(rest) = line.strip_prefix("R_LOGIC_OPEN_") else { continue };
            let Some(name) = rest.split_whitespace().next() else { continue };
            let Some(&n) = net_of_name.get(name) else { continue };
            if n == 0 {
                continue;
            }
            // the levels the net has a node at: the instance path of every pin on it, the parent of every sheet
            // port it crosses (`P|`), and the top level for a global label or power flag (`G|`)
            let mut levels: HashSet<String> = HashSet::new();
            for r in &self.flat.nets[n].pins {
                levels.insert(instance_path(&self.flat.parts[r.part].id).to_string());
            }
            for l in labels_of.get(&n).unwrap_or(&no_labels) {
                for key in hier::label_keys(l) {
                    if key.starts_with("G|") {
                        levels.insert(String::new());
                    } else if let Some(rest) = key.strip_prefix("P|") {
                        if let Some((inst, _)) = rest.split_once(':') {
                            levels.insert(parent_path(inst));
                        }
                    }
                }
            }
            // the shallowest level is where the net is complete: the top, or one definition's body
            let shallowest = levels.into_iter().min_by_key(|p| path_depth(p)).unwrap_or_default();
            if shallowest.is_empty() {
                root.push(line.to_string());
                continue;
            }
            let Some(place) = self.placements.get(&shallowest) else {
                return Err(vec![self.tie_refusal(&shallowest, name, "its complete level is not a sheet placement")]);
            };
            let def = place.def;
            let plan = &plans[def];
            let Some(net) = self.body_net_of(n, &shallowest, &self.defs[def], plan) else {
                return Err(vec![self.tie_refusal(&shallowest, name, "the sheet body holds no node for it")]);
            };
            if net == 0 || plan.slots.iter().any(|s| !s.ground && s.net == net) {
                return Err(vec![self.tie_refusal(&shallowest, name, "its node there is a port of the sheet")]);
            }
            let node = plan.names[net].clone();
            if seen[def].insert(net) {
                body[def].push(node);
            }
        }
        Ok((root, body))
    }

    /// The body net of `plan` that the flat net `n` is part of at placement `path`: from a pin of the
    /// definition's own body, else from a sheet pin inside it (its `P|<path>/<sheet>:<pin>` join key). `None`
    /// when the tree gives the net no single node there.
    fn body_net_of(&self, n: usize, path: &str, def: &Defn, plan: &Plan) -> Option<usize> {
        for r in &self.flat.nets[n].pins {
            let id = &self.flat.parts[r.part].id;
            if instance_path(id) != path {
                continue;
            }
            let local = &id[path.len() + 1..];
            if let Some(i) = plan.bc.parts.iter().position(|p| p.id == local) {
                if let Some(&net) = plan.bc.parts[i].nets.get(r.pin) {
                    return Some(net);
                }
            }
        }
        for l in &self.flat.file.labels {
            if self.flat.net_of_point.get(&circuit::point_key(l.at)) != Some(&n) {
                continue;
            }
            for key in hier::label_keys(l) {
                let Some(rest) = key.strip_prefix("P|") else { continue };
                let Some((inst, pin)) = rest.split_once(':') else { continue };
                if parent_path(inst) != path {
                    continue;
                }
                let child_id = inst.rsplit('/').next().unwrap_or(inst);
                let Some(sh) = def.child.sheets.iter().find(|s| s.id.trim() == child_id) else { continue };
                let Some(sp) = sh.pins.iter().find(|p| p.name.trim() == pin) else { continue };
                if let Some(net) = plan.bc.net_at(sh.pin_at(sp)) {
                    return Some(net);
                }
            }
        }
        None
    }

    /// The refusal for a tied net whose complete level cannot be determined: it names the sheet (the placement's
    /// label) and the net (the flat deck's name for it), as the module docs promise.
    fn tie_refusal(&self, path: &str, net: &str, why: &str) -> Diag {
        let title = match self.placements.get(path) {
            Some(p) => {
                let parent = match p.parent {
                    Some(d) => &self.defs[d].child,
                    None => &self.raw,
                };
                parent.sheets.get(p.sheet).map_or_else(|| path.to_string(), |sh| sheet_label(path, &sh.name))
            }
            None => path.to_string(),
        };
        Diag::error(
            codes::E_MODEL,
            format!("Sheet {title} has an open-input tie on the net {net} that has no single level in the hierarchy ({why})."),
            "Export without --hier. The flat deck writes that tie.".to_string(),
        )
    }

    fn render(&self) -> Result<String, Vec<Diag>> {
        let mut out = String::new();
        let title = if self.raw.name.is_empty() { "BetterSPICE export".to_string() } else { export::comment_text(&self.raw.name) };
        out.push_str(&format!("* {title}\n* exported by bs-engine for ngspice\n"));
        // the flat deck's own order: bypass notes, .temp, then the cards
        out.push_str(export::loss_note(&self.flat.parts));
        for p in &self.raw.parts {
            let Some(v) = p.bypass_raw() else { continue };
            let how = if v.as_str() == Some(circuit::BYPASS_SHORT) { "short: its pins are joined, no element" } else { "open: left out" };
            out.push_str(&format!("* {} bypassed ({how})\n", export::comment_text(&p.id)));
        }
        if let Some(t) = self.temp {
            out.push_str(&format!(".temp {}\n", export::num(t)));
        }
        let mut models = String::new();
        let ids = export::spice_ids(&self.flat);
        // the root cards: the flat deck's cards and node names
        for i in 0..self.root_count.min(self.flat.parts.len()) {
            let mut q = self.flat.parts[i].clone();
            q.id = ids[i].clone();
            export::part_lines(&self.flat_names, &q, &mut out, &mut models, false);
        }
        // isolated-ground barriers of sheet domains: once, at the top (D6)
        for i in self.root_count..self.real_count {
            let p = &self.flat.parts[i];
            if p.kind != "gnd" || !p.has("_iso") {
                continue;
            }
            let mut q = p.clone();
            q.id = ids[i].clone();
            export::part_lines(&self.flat_names, &q, &mut out, &mut models, false);
        }
        // power-flag sources of every sheet: the flat PWR_<net> cards at the top (D6)
        for k in 0..self.power.len() {
            let i = self.real_count + k;
            let mut q = self.flat.parts[i].clone();
            q.id = ids[i].clone();
            export::part_lines(&self.flat_names, &q, &mut out, &mut models, false);
        }
        // one X line per placement, its nodes named with the flat deck's names
        let mut used: HashSet<String> = export::card_names(&out).into_iter().collect();
        for (si, j) in &self.root_places {
            let sh = &self.raw.sheets[*si];
            let def = &self.defs[*j];
            let mut nodes: Vec<String> = Vec::new();
            for slot in &def.slots {
                if slot.ground {
                    nodes.push("0".to_string());
                    continue;
                }
                let key = if slot.extra { format!("G|{}", slot.raw) } else { format!("P|{}:{}", sh.id.trim(), slot.raw) };
                let Some(&n) = self.key_net.get(&key) else {
                    return Err(vec![Diag::error(
                        codes::E_MODEL,
                        format!("Sheet {} pin {} has no net in the flat netlist.", sh.id.trim(), slot.raw),
                        "Report this circuit and export the flat netlist for it.".to_string(),
                    )]);
                };
                nodes.push(self.flat_names[n].clone());
            }
            let mut id = export::elem(sh.id.trim(), 'X');
            let base = id.clone();
            let mut k = 2;
            while used.contains(&id.to_ascii_lowercase()) {
                id = format!("{base}_{k}");
                k += 1;
            }
            used.insert(id.to_ascii_lowercase());
            if nodes.is_empty() {
                out.push_str(&format!("{id} {}\n", def.name));
            } else {
                out.push_str(&format!("{id} {} {}\n", nodes.join(" "), def.name));
            }
        }
        // the open-input ties of nets that are complete at the top: the flat deck's own lines, same node names
        for line in &self.root_ties {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&models);
        // the definitions: SPICE does not nest .subckt blocks, so they stand side by side at the end
        for d in &self.defs {
            if d.formals.is_empty() {
                out.push_str(&format!(".subckt {}\n", d.name));
            } else {
                out.push_str(&format!(".subckt {} {}\n", d.name, d.formals.join(" ")));
            }
            out.push_str(&d.body);
            out.push_str(".ends\n");
        }
        if self.temp.is_some() {
            out = export::noise_gens_at_27(&out);
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// unit tests

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(src: &str) -> String {
        to_spice_hier(src, Path::new(".")).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    /// The text of one `.subckt` definition: its head line and body, without the closing `.ends`.
    fn subckt<'a>(deck: &'a str, head: &str) -> &'a str {
        let start = deck.find(head).unwrap_or_else(|| panic!("no `{head}`:\n{deck}"));
        let end = deck[start..].find("\n.ends").unwrap_or_else(|| panic!("`{head}` is not closed:\n{deck}"));
        &deck[start..start + end]
    }

    #[test]
    fn a_sheet_placed_twice_gives_one_subckt_and_two_x_lines() {
        let src = r#"{"bsc":1,"name":"twice",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"RL","type":"res","pins":[[60,0],[60,4]],"p":{"r":2000}},
                   {"id":"G","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[60,4]]}],
          "labels":[{"name":"IN","at":[0,0]},{"name":"IN","at":[20,2]},{"name":"IN","at":[40,2]},
                    {"name":"OUT","at":[26,2]},{"name":"OUT","at":[46,2]},{"name":"OUT","at":[60,0]}],
          "sheets":[
            {"id":"S1","name":"Stage","at":[20,0],"size":[6,4],
             "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
             "doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}}],
                    "ports":[{"name":"IN","at":[0,2]},{"name":"OUT","at":[6,2]}]}},
            {"id":"S2","name":"Stage","at":[40,0],"size":[6,4],
             "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
             "doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}}],
                    "ports":[{"name":"IN","at":[0,2]},{"name":"OUT","at":[6,2]}]}}
          ]}"#;
        let s = deck(src);
        assert_eq!(s.matches(".subckt ").count(), 1, "{s}");
        assert_eq!(s.matches(".ends").count(), 1, "{s}");
        let x: Vec<&str> = s.lines().filter(|l| l.starts_with("XS")).collect();
        assert_eq!(x.len(), 2, "{s}");
        for line in &x {
            assert!(line.ends_with(" Stage"), "{line}");
            assert_eq!(line.split_whitespace().count(), 4, "{line}");
        }
        assert_eq!(s.matches("R1 IN OUT 1e3").count(), 1, "{s}");
        assert!(s.contains(".subckt Stage IN OUT"), "{s}");
    }

    #[test]
    fn two_same_name_different_content_sheets_get_two_definitions() {
        let mk = |r: i32, id: &str, at: i32| {
            r#"{"id":"__ID__","name":"Stage","at":[__AT__,0],"size":[6,4],
                "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
                "doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":__R__}}],
                       "ports":[{"name":"IN","at":[0,2]},{"name":"OUT","at":[6,2]}]}}"#
                .replace("__ID__", id)
                .replace("__AT__", &at.to_string())
                .replace("__R__", &r.to_string())
        };
        let src = format!(
            r#"{{"bsc":1,"name":"twice",
              "parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},
                       {{"id":"RL","type":"res","pins":[[60,0],[60,4]],"p":{{"r":2000}}}},
                       {{"id":"G","type":"gnd","pins":[[0,4]]}},{{"id":"G2","type":"gnd","pins":[[60,4]]}}],
              "labels":[{{"name":"IN","at":[0,0]}},{{"name":"IN","at":[20,2]}},{{"name":"IN","at":[40,2]}},
                        {{"name":"OUT","at":[26,2]}},{{"name":"OUT","at":[46,2]}},{{"name":"OUT","at":[60,0]}}],
              "sheets":[{},{}]}}"#,
            mk(1000, "S1", 20),
            mk(2000, "S2", 40)
        );
        let s = deck(&src);
        assert_eq!(s.matches(".subckt ").count(), 2, "{s}");
        assert!(s.contains(".subckt Stage IN OUT"), "{s}");
        assert!(s.contains(".subckt Stage_2 IN OUT"), "{s}");
        assert!(s.contains("R1 IN OUT 1e3"), "{s}");
        assert!(s.contains("R1 IN OUT 2e3"), "{s}");
        let x: Vec<&str> = s.lines().filter(|l| l.starts_with("XS")).collect();
        assert_eq!(x.len(), 2, "{s}");
        assert_ne!(x[0].split_whitespace().last(), x[1].split_whitespace().last(), "{s}");
    }

    #[test]
    fn a_nested_sheet_becomes_a_nested_definition() {
        let inner = r#"{"bsc":1,"parts":[{"id":"R2","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}}],
                       "ports":[{"name":"IN","at":[0,2]},{"name":"OUT","at":[6,2]}]}"#;
        let outer = r#"{"bsc":1,"parts":[],"wires":[[0,2,20,2],[6,2,26,2]],
               "ports":[{"name":"IN","at":[0,2]},{"name":"OUT","at":[6,2]}],
               "sheets":[{"id":"S9","name":"Inner","at":[20,0],"size":[6,4],
                 "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
                 "doc":__INNER__}]}"#
            .replace("__INNER__", inner);
        let src = r#"{"bsc":1,"name":"nested",
              "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                       {"id":"RL","type":"res","pins":[[40,0],[40,4]],"p":{"r":2000}},
                       {"id":"G","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[40,4]]}],
              "labels":[{"name":"IN","at":[0,0]},{"name":"IN","at":[20,2]},
                        {"name":"OUT","at":[26,2]},{"name":"OUT","at":[40,0]}],
              "sheets":[{"id":"S1","name":"Outer","at":[20,0],"size":[6,4],
                 "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
                 "doc":__OUTER__}]}"#
            .replace("__OUTER__", &outer);
        let s = deck(&src);
        assert_eq!(s.matches(".subckt ").count(), 2, "{s}");
        assert!(s.contains(".subckt Inner IN OUT"), "{s}");
        assert!(s.contains(".subckt Outer IN OUT"), "{s}");
        assert!(s.contains("R2 IN OUT 1e3"), "{s}");
        assert!(s.contains("XS9 IN OUT Inner"), "{s}");
        let x1: Vec<&str> = s.lines().filter(|l| l.starts_with("XS1 ")).collect();
        assert_eq!(x1.len(), 1, "{s}");
        assert!(x1[0].ends_with(" Outer"), "{s}");
        // SPICE does not nest definitions: every .subckt is at depth 0 and every .ends closes one
        let mut depth = 0i32;
        for l in s.lines() {
            let t = l.trim_start();
            if t.starts_with(".subckt ") {
                assert_eq!(depth, 0, "a .subckt inside a .subckt: {s}");
                depth += 1;
            } else if t.starts_with(".ends") {
                depth -= 1;
            }
        }
        assert_eq!(depth, 0, "{s}");
    }

    #[test]
    fn a_plain_circuit_exports_the_flat_deck() {
        let src = r#"{"bsc":1,"name":"plain",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
                   {"id":"G","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[10,0]]}],
          "wires":[],"labels":[]}"#;
        let hier = deck(src);
        let flat = export::to_spice(&crate::parse(src).unwrap());
        assert_eq!(hier, flat);
        assert!(!hier.contains(".subckt"));
        // one sheet is one .subckt: the hierarchical form of a plain circuit
        let one = src.replace(
            r#""wires":[],"labels":[]"#,
            r#""wires":[],"labels":[{"name":"T","at":[10,0]}],"sheets":[{"id":"S1","name":"One","at":[20,0],"size":[6,4],"pins":[],"doc":{"bsc":1,"parts":[],"labels":[]}}]"#,
        );
        let s = deck(&one);
        assert_eq!(s.matches(".subckt ").count(), 1, "{s}");
    }

    #[test]
    fn globals_inside_a_sheet_become_extra_ports() {
        let src = r#"{"bsc":1,"name":"globals",
          "parts":[{"id":"V1","type":"vdc","pins":[[10,0],[10,4]],"p":{"v":5}},
                   {"id":"G","type":"gnd","pins":[[10,4]]}],
          "labels":[{"name":"VCC","at":[10,0]}],
          "power":[{"net":"VCC","at":[10,0]}],
          "wires":[[10,0,20,2]],
          "sheets":[{"id":"S1","name":"Load","at":[20,0],"size":[6,4],
            "pins":[{"name":"IN","side":"l","offset":2}],
            "doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}}],
                   "ports":[{"name":"IN","at":[0,2]}],
                   "globals":[{"name":"VCC","at":[6,2]}]}}]}"#;
        let s = deck(src);
        assert!(s.contains(".subckt Load IN G_VCC"), "{s}");
        assert!(s.contains("R1 IN G_VCC 1e3"), "{s}");
        let x: Vec<&str> = s.lines().filter(|l| l.starts_with("XS1 ")).collect();
        assert_eq!(x.len(), 1, "{s}");
        assert_eq!(x[0].split_whitespace().count(), 4, "{s}");
        assert!(!s.contains(".global"), "{s}");
        assert!(!s.contains(".subckt Load IN VCC"), "{s}");
    }

    #[test]
    fn an_isolated_ground_barrier_is_written_once_at_the_top_level() {
        let cell = r#"{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}},
                        {"id":"G1","type":"gnd","pins":[[6,2]],"p":{"net":"ISO1"}}],
                       "ports":[{"name":"A","at":[0,2]}]}"#;
        let src = r#"{"bsc":1,"name":"iso",
              "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                       {"id":"G","type":"gnd","pins":[[0,4]]}],
              "labels":[{"name":"A","at":[0,0]},{"name":"A","at":[20,2]},{"name":"A","at":[40,2]}],
              "sheets":[
                {"id":"S1","name":"Cell","at":[20,0],"size":[6,4],
                  "pins":[{"name":"A","side":"l","offset":2}],"doc":__CELL__},
                {"id":"S2","name":"Cell","at":[40,0],"size":[6,4],
                  "pins":[{"name":"A","side":"l","offset":2}],"doc":__CELL__}]}"#
            .replace("__CELL__", cell);
        let s = deck(&src);
        assert_eq!(s.matches(".subckt ").count(), 1, "{s}");
        assert_eq!(s.lines().filter(|l| l.starts_with("XS")).count(), 2, "{s}");
        // the 1 GOhm / 10 pF barrier: one R and one C line, at the top level only
        assert_eq!(s.matches("_ISO ").count(), 2, "{s}");
        assert!(s.contains("RS1_G1_ISO ISO1 0 1e9"), "{s}");
        let first_subckt = s.find(".subckt ").unwrap();
        for l in s.lines().filter(|l| l.contains("_ISO ")) {
            assert!(s.find(l).unwrap() < first_subckt, "barrier inside a definition: {l}\n{s}");
        }
        assert!(s.contains("R1 A G_ISO1 1e3"), "{s}");
    }

    #[test]
    fn refuses_a_vendor_part_in_a_sheet() {
        let src = r#"{"bsc":1,"name":"vendor",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"G","type":"gnd","pins":[[0,4]]}],
          "labels":[{"name":"IN","at":[0,0]}],
          "sheets":[{"id":"S1","name":"Amp","at":[20,0],"size":[6,4],
            "pins":[{"name":"IN","side":"l","offset":2}],
            "doc":{"bsc":1,"parts":[{"id":"U1","type":"subckt","pins":[[0,2],[6,2]],
                    "p":{"model":"LM358","modelId":"lm358"}}],
                   "ports":[{"name":"IN","at":[0,2]}]}}]}"#;
        let err = to_spice_hier(src, Path::new(".")).unwrap_err();
        let d = err.iter().find(|d| d.parts.iter().any(|p| p == "U1")).unwrap_or_else(|| panic!("{err:#?}"));
        assert!(d.message.contains("U1"), "{d}");
        assert!(d.message.contains("Amp"), "{d}");
        assert!(d.message.contains("LM358"), "{d}");
        assert_eq!(d.code, codes::E_MODEL);
    }

    #[test]
    fn refuses_a_pin_that_shadows_a_global() {
        let src = r#"{"bsc":1,"name":"shadow",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"G","type":"gnd","pins":[[0,4]]}],
          "sheets":[{"id":"S1","name":"Stage","at":[20,0],"size":[6,4],
            "pins":[{"name":"VCC","side":"l","offset":2}],
            "doc":{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}}],
                   "ports":[{"name":"VCC","at":[0,2]}],
                   "globals":[{"name":"VCC","at":[6,2]}]}}]}"#;
        let err = to_spice_hier(src, Path::new(".")).unwrap_err();
        let d = err.iter().find(|d| d.message.contains("VCC")).unwrap_or_else(|| panic!("{err:#?}"));
        assert!(d.message.contains("Stage"), "{d}");
        assert!(d.message.contains('S'), "{d}");
        assert_eq!(d.code, codes::E_MODEL);
    }

    /// A global declared only two levels down must come up through the middle definition, which uses it nowhere.
    #[test]
    fn a_global_of_a_nested_sheet_is_passed_through_the_middle_definition() {
        let inner = r#"{"bsc":1,
            "parts":[{"id":"R1","type":"res","pins":[[0,2],[6,2]],"p":{"r":1000}},
                     {"id":"G1","type":"gnd","pins":[[6,2]]}],
            "globals":[{"name":"VCC","at":[0,2]}]}"#;
        let outer = r#"{"bsc":1,
            "sheets":[{"id":"S9","name":"Inner","at":[0,0],"size":[6,4],"pins":[],"doc":__INNER__}]}"#
            .replace("__INNER__", inner);
        let src = r#"{"bsc":1,"name":"through",
            "parts":[{"id":"V1","type":"vdc","pins":[[10,0],[10,4]],"p":{"v":5}},
                     {"id":"G","type":"gnd","pins":[[10,4]]}],
            "labels":[{"name":"VCC","at":[10,0]}],
            "power":[{"net":"VCC","at":[10,0]}],
            "sheets":[{"id":"S1","name":"Outer","at":[20,0],"size":[6,4],"pins":[],"doc":__OUTER__}]}"#
            .replace("__OUTER__", &outer);
        let s = deck(&src);
        assert!(s.contains(".subckt Outer G_VCC"), "{s}");
        assert!(s.contains(".subckt Inner G_VCC"), "{s}");
        assert!(s.contains("XS9 G_VCC Inner"), "{s}");
        assert!(s.contains("XS1 VCC Outer"), "{s}");
        assert!(s.contains("R1 G_VCC 0 1e3"), "{s}");
    }

    /// Two pins that are one net inside the sheet cannot be one formal: both are declared. The body keeps the net
    /// on the first pin's node and the X lines join the terminals; no element is added (a 0 V source between two
    /// terminals that are the same expanded node is a shorted source ngspice refuses, tested on ngspice-47).
    #[test]
    fn two_pins_of_one_net_are_both_declared_and_joined_by_the_x_lines() {
        let inner = r#"{"bsc":1,"wires":[[0,2,6,2]],
            "parts":[{"id":"R9","type":"res","pins":[[0,2],[0,4]],"p":{"r":1000}},
                     {"id":"G9","type":"gnd","pins":[[0,4]]}],
            "ports":[{"name":"A","at":[0,2]},{"name":"B","at":[6,2]}]}"#;
        let outer = r#"{"bsc":1,"wires":[[0,2,20,2],[6,2,26,2]],
            "ports":[{"name":"A","at":[0,2]},{"name":"B","at":[6,2]}],
            "sheets":[{"id":"S9","name":"Inner","at":[20,0],"size":[6,4],
              "pins":[{"name":"A","side":"l","offset":2},{"name":"B","side":"r","offset":2}],
              "doc":__INNER__}]}"#
            .replace("__INNER__", inner);
        let src = r#"{"bsc":1,"name":"tied",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"RL","type":"res","pins":[[40,0],[40,4]],"p":{"r":1000}},
                   {"id":"G","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[40,4]]}],
          "labels":[{"name":"A","at":[0,0]},{"name":"A","at":[20,2]},
                    {"name":"B","at":[26,2]},{"name":"B","at":[40,0]}],
          "sheets":[{"id":"S1","name":"Outer","at":[20,0],"size":[6,4],
            "pins":[{"name":"A","side":"l","offset":2},{"name":"B","side":"r","offset":2}],
            "doc":__OUTER__}]}"#
            .replace("__OUTER__", &outer);
        let s = deck(&src);
        assert!(s.contains(".subckt Inner A B"), "{s}");
        assert!(s.contains(".subckt Outer A B"), "{s}");
        assert!(s.contains("XS9 A B Inner"), "{s}");
        assert!(!s.contains("VHIER"), "no element is added for a tied pin:\n{s}");
        assert!(s.contains("R9 A 0 1e3"), "{s}");
    }

    /// A dangling logic input whose net reaches the port of an **inner** sheet (a nested definition) is local to
    /// the enclosing definition's body, so its tie goes there - on the node the inner `X` line passes - not in the
    /// inner definition (one per placement) and not at the top (the net never reaches it).
    #[test]
    fn a_dangling_input_that_reaches_an_inner_port_is_tied_in_the_enclosing_body() {
        let inner = r#"{"bsc":1,
            "parts":[{"id":"U1","type":"not","pins":[[0,2],[12,2]]}],
            "ports":[{"name":"FLOAT","at":[0,2]},{"name":"OUT","at":[12,2]}]}"#;
        let outer = r#"{"bsc":1,
            "ports":[{"name":"OUT","at":[6,2]}],
            "sheets":[{"id":"S2","name":"Inner","at":[0,0],"size":[6,4],
              "pins":[{"name":"FLOAT","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],
              "doc":__INNER__}]}"#
            .replace("__INNER__", inner);
        let src = r#"{"bsc":1,"name":"nested-tie",
          "parts":[{"id":"RL","type":"res","pins":[[60,2],[60,6]],"p":{"r":1000}},
                   {"id":"G","type":"gnd","pins":[[60,6]]}],
          "labels":[{"name":"OUT","at":[26,2]},{"name":"OUT","at":[60,2]}],
          "sheets":[{"id":"S1","name":"Outer","at":[20,0],"size":[6,4],
            "pins":[{"name":"OUT","side":"r","offset":2}],
            "doc":__OUTER__}]}"#
            .replace("__OUTER__", &outer);
        let s = deck(&src);
        assert_eq!(s.matches(".subckt ").count(), 2, "{s}");
        assert_eq!(s.matches("R_LOGIC_OPEN_").count(), 1, "one tie for the one flat net:\n{s}");
        let outer_body = subckt(&s, ".subckt Outer OUT");
        assert!(outer_body.contains("R_LOGIC_OPEN_"), "the enclosing body ties it:\n{s}");
        let inner_body = subckt(&s, ".subckt Inner FLOAT OUT");
        assert!(!inner_body.contains("R_LOGIC_OPEN_"), "not the inner definition:\n{s}");
        assert!(!s[..s.find(".subckt ").unwrap()].contains("R_LOGIC_OPEN_"), "not the top level:\n{s}");
        // the node the tie uses is the one the inner X line passes for FLOAT
        let x = s.lines().find(|l| l.starts_with("XS2 ")).unwrap_or_else(|| panic!("no XS2:\n{s}"));
        let tie = s.lines().find(|l| l.starts_with("R_LOGIC_OPEN_")).unwrap_or_else(|| panic!("no tie:\n{s}"));
        let node = tie.split_whitespace().nth(1).unwrap();
        assert!(x.split_whitespace().any(|w| w == node), "the tie is on the X line node {node}: `{x}`\n{s}");
    }

    /// The repository fixture: two placements of one definition (one embedded, one from `stage.bsc`), globals and
    /// power flags inside the sheet, and a probe/bus/document set whose only effect may be the deck's comments.
    #[test]
    fn the_hier_flags_fixture_is_one_definition_with_globals_as_extra_ports() {
        let src = include_str!("../tests/circuits/hier/hier_flags.bsc");
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/circuits/hier");
        let s = to_spice_hier(src, &base).unwrap_or_else(|d| panic!("{d:#?}"));
        assert_eq!(s.matches(".subckt ").count(), 1, "{s}");
        assert_eq!(s.matches(".ends").count(), 1, "{s}");
        assert_eq!(s.lines().filter(|l| l.starts_with("XS")).count(), 2, "{s}");
        for g in ["G_SDA", "G_VCC", "G_VSS"] {
            assert!(s.contains(g), "missing {g}:\n{s}");
        }
        assert!(!s.contains("G_GND"), "GND is ground, not an extra port:\n{s}");
        assert!(s.contains("R3 VIN VOUT 2e3"), "{s}");
        assert!(s.contains("R4 G_VCC 0 3e3"), "{s}");
        assert!(s.contains("R5 G_SDA 0 4e3"), "{s}");
    }
}
