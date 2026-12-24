//! KiCad `.kicad_sch` reader (file versions 20211014 .. KiCad 10): library symbols, placed symbols with
//! rotation / mirror, wires, junctions, local / global / hierarchical labels, power symbols, no-connects and
//! hierarchical sheets (flattened, one sheet instance per use, references per instance path).
//!
//! Geometry conventions (verified against `kicad-cli sch export netlist`): library coordinates are y-up;
//! a pin at library (x, y) on a symbol placed at (X, Y) with rotation r (degrees CCW) and optional mirror
//! lands at `(X, Y) + flipY(mirror(rotate_r(x, y)))`, where mirror `x` negates y and mirror `y` negates x
//! (rotation first, then mirror).

use std::collections::{BTreeMap, HashMap};

use crate::diag::{codes, Diag};
use crate::ir::*;
use crate::sexpr::{self, Sexp};
use crate::Files;

pub const IU_PER_MM: f64 = 10000.0;

/// KiCad escapes some characters in names: `{slash}` -> `/` etc.
pub fn unescape(s: &str) -> String {
    if !s.contains('{') {
        return s.to_string();
    }
    s.replace("{slash}", "/")
        .replace("{backslash}", "\\")
        .replace("{lt}", "<")
        .replace("{gt}", ">")
        .replace("{colon}", ":")
        .replace("{dblquote}", "\"")
        .replace("{quote}", "'")
        .replace("{space}", " ")
        .replace("{tab}", "	")
        .replace("{return}", "
")
        .replace("{brace}", "{")
}

fn iu(mm: f64) -> i64 {
    (mm * IU_PER_MM).round() as i64
}

#[derive(Clone, Debug, Default)]
struct LibPinDef {
    number: String,
    name: String,
    etype: String,
    x: f64,
    y: f64,
    angle: i32,
    hidden: bool,
    unit: i32,
    body: i32,
}

#[derive(Clone, Debug, Default)]
struct LibSym {
    power: Option<PowerKind>,
    pins: Vec<LibPinDef>,
    props: BTreeMap<String, String>,
    unit_count: i32,
    extends: Option<String>,
}

fn parse_lib_symbol(s: &Sexp) -> (String, LibSym) {
    let name = s.arg_text(0).unwrap_or("").to_string();
    let mut ls = LibSym::default();
    if let Some(p) = s.get("power") {
        ls.power = Some(if p.has_atom("local") { PowerKind::Local } else { PowerKind::Global });
    } else if s.has_atom("power") {
        ls.power = Some(PowerKind::Global);
    }
    ls.extends = s.child_text("extends").map(|x| x.to_string());
    for p in s.all("property") {
        if let (Some(k), Some(v)) = (p.arg_text(0), p.arg_text(1)) {
            ls.props.insert(k.to_string(), v.to_string());
        }
    }
    let base = name.rsplit(':').next().unwrap_or(&name).to_string();
    let mut max_unit = 1;
    for sub in s.all("symbol") {
        let sname = sub.arg_text(0).unwrap_or("");
        // "<base>_<unit>_<body>"
        let mut parts = sname.rsplitn(3, '_');
        let body: i32 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(1);
        let unit: i32 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let _ = &base;
        max_unit = max_unit.max(unit);
        for pin in sub.all("pin") {
            let etype = pin.arg_text(0).unwrap_or("passive").to_string();
            let at = pin.get("at");
            let (x, y, a) = match at {
                Some(at) => (at.arg_num(0).unwrap_or(0.0), at.arg_num(1).unwrap_or(0.0), at.arg_num(2).unwrap_or(0.0) as i32),
                None => (0.0, 0.0, 0),
            };
            let hidden = pin.flag("hide");
            ls.pins.push(LibPinDef {
                number: pin.get("number").and_then(|n| n.arg_text(0)).unwrap_or("").to_string(),
                name: unescape(pin.get("name").and_then(|n| n.arg_text(0)).unwrap_or("")),
                etype,
                x,
                y,
                angle: a.rem_euclid(360),
                hidden,
                unit,
                body,
            });
        }
    }
    ls.unit_count = max_unit;
    (name, ls)
}

/// Transform a library point (y-up) into a schematic offset (y-down) for a placed symbol.
pub fn xform(x: f64, y: f64, rot: i32, mx: bool, my: bool) -> (f64, f64) {
    // rotate first (library frame, y-up, CCW), then mirror: `x` flips vertically, `y` flips horizontally
    let (mut rx, mut ry) = match rot.rem_euclid(360) {
        90 => (-y, x),
        180 => (-x, -y),
        270 => (y, -x),
        _ => (x, y),
    };
    if mx {
        ry = -ry;
    }
    if my {
        rx = -rx;
    }
    (rx, -ry)
}

/// Side of the body a pin sits on, from its library angle after the symbol transform.
fn pin_side(angle: i32, rot: i32, mx: bool, my: bool) -> char {
    // direction the pin extends from its connection point toward the body (library y-up)
    let (dx, dy) = match angle {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    };
    let (sx, sy) = xform(dx, dy, rot, mx, my); // screen, y-down
    if sx > 0.5 {
        'l'
    } else if sx < -0.5 {
        'r'
    } else if sy > 0.5 {
        't'
    } else {
        'b'
    }
}

struct FileData {
    root: Sexp,
    version: i64,
    libs: HashMap<String, LibSym>,
    /// KiCad 6 root-level `symbol_instances`: path "/sheet.../symuuid" -> (reference, unit, value, footprint)
    sym_instances: HashMap<String, (String, i32, Option<String>, Option<String>)>,
}

struct Reader<'a> {
    files: &'a dyn Files,
    cache: HashMap<String, std::rc::Rc<FileData>>,
    ir: Ir,
    root_uuid: String,
    v6_instances: HashMap<String, (String, i32, Option<String>, Option<String>)>,
    depth_guard: usize,
    /// Model libraries read for their node names: file as the symbol names it -> `.subckt` name -> nodes, or why not.
    libs: HashMap<String, Result<HashMap<String, Vec<String>>, String>>,
}

impl Reader<'_> {
    /// The node names of the subcircuit a symbol uses, as `BS.NodeNames` (or why they are unknown, `BS.NodeNamesWhy`): KiCad's
    /// `Sim.Pins` names the pins of the `.subckt` line. The library is read only from the project's folder, its `.include`s are not.
    fn node_names(&mut self, fields: &mut std::collections::BTreeMap<String, String>) {
        fields.remove("BS.NodeNames");
        fields.remove("BS.NodeNamesWhy");
        let get = |k: &str| fields.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let (Some(_), Some(lib), Some(name)) = (get("Sim.Pins"), get("Sim.Library"), get("Sim.Name")) else { return };
        if get("Sim.Device").is_some_and(|d| d.eq_ignore_ascii_case("IBIS")) {
            // an .ibs file has no .subckt line: KiCad writes one with these two nodes
            fields.insert("BS.NodeNames".into(), "GND IN/OUT".into());
            return;
        }
        let files = self.files;
        let defs = self.libs.entry(lib.clone()).or_insert_with(|| {
            let rel = lib.strip_prefix("${KIPRJMOD}").map(|r| r.trim_start_matches(['/', '\\'])).unwrap_or(&lib);
            // any other ${VARIABLE} is a place outside the project
            let text = Some(rel).filter(|r| !r.contains("${")).and_then(|r| files.read_inside(r)).map(|b| crate::ltspice::decode(&b)).ok_or_else(|| format!("the library '{lib}' was not found in the project folder"))?;
            Ok(crate::matcher::subckt_nodes(&text))
        });
        match defs {
            Ok(d) => match d.get(&name.to_ascii_uppercase()) {
                Some(n) => fields.insert("BS.NodeNames".into(), n.join(" ")),
                None => fields.insert("BS.NodeNamesWhy".into(), format!("the library '{lib}' has no .subckt {name}")),
            },
            Err(why) => fields.insert("BS.NodeNamesWhy".into(), why.clone()),
        };
    }
}

fn load_file(name: &str, text: &str) -> Result<FileData, Diag> {
    let root = sexpr::parse(text).map_err(|e| {
        Diag::error(codes::E_IMPORT_PARSE, format!("{name} line {} column {}: {}.", e.line, e.col, e.message), "Open and re-save the file in KiCad, then import again.")
    })?;
    if root.head() != Some("kicad_sch") {
        return Err(Diag::error(
            codes::E_IMPORT_FORMAT,
            format!("{name} is not a KiCad 6+ schematic (it starts with '{}', expected '(kicad_sch').", root.head().unwrap_or("?")),
            "KiCad 5 .sch files are not supported: open the project in KiCad 6 or newer and save it once.",
        ));
    }
    let mut libs = HashMap::new();
    if let Some(l) = root.get("lib_symbols") {
        for s in l.all("symbol") {
            let (n, ls) = parse_lib_symbol(s);
            libs.insert(n, ls);
        }
    }
    // resolve `extends`
    let keys: Vec<String> = libs.keys().cloned().collect();
    for k in keys {
        let ext = libs.get(&k).and_then(|l| if l.pins.is_empty() { l.extends.clone() } else { None });
        if let Some(parent) = ext {
            let lib_prefix = k.split_once(':').map(|(a, _)| format!("{a}:")).unwrap_or_default();
            let pk = if libs.contains_key(&parent) { parent.clone() } else { format!("{lib_prefix}{parent}") };
            if let Some(p) = libs.get(&pk).cloned() {
                let me = libs.get_mut(&k).unwrap();
                me.pins = p.pins;
                me.unit_count = p.unit_count;
                if me.power.is_none() {
                    me.power = p.power;
                }
                for (a, b) in p.props {
                    me.props.entry(a).or_insert(b);
                }
            }
        }
    }
    let mut sym_instances = HashMap::new();
    if let Some(si) = root.get("symbol_instances") {
        for p in si.all("path") {
            let path = p.arg_text(0).unwrap_or("").to_string();
            let r = p.child_text("reference").unwrap_or("").to_string();
            let u = p.get("unit").and_then(|u| u.arg_num(0)).unwrap_or(1.0) as i32;
            let v = p.child_text("value").map(|s| s.to_string());
            let f = p.child_text("footprint").map(|s| s.to_string());
            sym_instances.insert(path, (r, u, v, f));
        }
    }
    let version = root.get("version").and_then(|v| v.arg_num(0)).unwrap_or(0.0) as i64;
    Ok(FileData { root, version, libs, sym_instances })
}

fn at_of(s: &Sexp) -> (f64, f64, f64) {
    match s.get("at") {
        Some(a) => (a.arg_num(0).unwrap_or(0.0), a.arg_num(1).unwrap_or(0.0), a.arg_num(2).unwrap_or(0.0)),
        None => (0.0, 0.0, 0.0),
    }
}

fn props_of(s: &Sexp) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for p in s.all("property") {
        if let (Some(k), Some(v)) = (p.arg_text(0), p.arg_text(1)) {
            m.insert(k.to_string(), v.to_string());
        }
    }
    m
}

impl<'a> Reader<'a> {
    fn get_file(&mut self, name: &str) -> Result<std::rc::Rc<FileData>, Diag> {
        if let Some(f) = self.cache.get(name) {
            return Ok(f.clone());
        }
        let bytes = self.files.read(name).ok_or_else(|| {
            Diag::error(
                codes::E_IMPORT_MISSING,
                format!("Sub-sheet file {name} (used by {}) was not found next to the root schematic.", self.ir.file),
                "Import the whole project folder or a .zip of it so every .kicad_sch file is available.",
            )
        })?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let fd = std::rc::Rc::new(load_file(name, &text)?);
        self.cache.insert(name.to_string(), fd.clone());
        Ok(fd)
    }

    fn load_sheet(&mut self, file: &str, path: String, uuid_path: String, v6_path: String, parent: Option<usize>, name: String) -> Result<usize, Diag> {
        self.depth_guard += 1;
        if self.depth_guard > 2000 {
            return Err(Diag::error(codes::E_IMPORT_FORMAT, format!("Sheet hierarchy in {} is recursive or deeper than 2000 sheet instances (at {path}).", self.ir.file), "Check the hierarchy for a sheet that includes itself."));
        }
        let fd = self.get_file(file)?;
        let sheet_idx = self.ir.sheets.len();
        page_frame(&mut self.ir, sheet_idx, &fd.root, &name);
        self.ir.sheets.push(SheetInst { path: path.clone(), file: file.to_string(), name: name.clone(), parent, bbox: None });
        let root = &fd.root;
        let mut children: Vec<(String, String, String, String)> = Vec::new(); // (file, name, uuid, box idx)
        for item in root.args() {
            match item.head() {
                Some("symbol") => self.add_symbol(item, &fd, sheet_idx, &uuid_path, &v6_path, file),
                Some("wire") => {
                    if let Some(pts) = item.get("pts") {
                        let xy: Vec<(f64, f64)> = pts.all("xy").map(|p| (p.arg_num(0).unwrap_or(0.0), p.arg_num(1).unwrap_or(0.0))).collect();
                        for w in xy.windows(2) {
                            self.ir.wires.push(Wire { sheet: sheet_idx, a: (iu(w[0].0), iu(w[0].1)), b: (iu(w[1].0), iu(w[1].1)), net: None });
                        }
                    }
                }
                Some("junction") => {
                    let (x, y, _) = at_of(item);
                    self.ir.junctions.push((sheet_idx, (iu(x), iu(y))));
                }
                Some("no_connect") => {
                    let (x, y, _) = at_of(item);
                    self.ir.no_connects.push((sheet_idx, (iu(x), iu(y))));
                }
                Some(h @ ("label" | "global_label" | "hierarchical_label")) => {
                    let (x, y, _) = at_of(item);
                    let kind = match h {
                        "label" => LabelKind::Local,
                        "global_label" => LabelKind::Global,
                        _ => LabelKind::Hier,
                    };
                    let nm = unescape(item.arg_text(0).unwrap_or(""));
                    // a label with no text names nothing (KiCad draws it, its net stays unnamed); kept, it joined every
                    // other empty label and the circuit could not be opened
                    if !clean_name(&nm).is_empty() {
                        self.ir.labels.push(Label { sheet: sheet_idx, name: nm, kind, at: (iu(x), iu(y)) });
                    }
                }
                Some(g @ ("polyline" | "rectangle" | "circle" | "arc" | "text_box" | "bus" | "bus_entry")) => {
                    let xy = |s: &Sexp| -> (f64, f64) { (s.arg_num(0).unwrap_or(0.0) * IU_PER_MM, s.arg_num(1).unwrap_or(0.0) * IU_PER_MM) };
                    let gr = match g {
                        "polyline" | "bus" => {
                            let pts: Vec<(f64, f64)> = item.get("pts").map(|p| p.all("xy").map(xy).collect()).unwrap_or_default();
                            Some(Graphic { kind: "polyline".into(), pts, text: if g == "bus" { "bus".into() } else { String::new() }, size: 0.0 })
                        }
                        "rectangle" | "text_box" => {
                            let (a, b) = if g == "rectangle" {
                                (item.get("start").map(xy).unwrap_or_default(), item.get("end").map(xy).unwrap_or_default())
                            } else {
                                let (x, y, _) = at_of(item);
                                let sz = item.get("size").map(xy).unwrap_or_default();
                                ((x * IU_PER_MM, y * IU_PER_MM), (x * IU_PER_MM + sz.0, y * IU_PER_MM + sz.1))
                            };
                            Some(Graphic { kind: "rect".into(), pts: vec![a, b], text: if g == "text_box" { unescape(item.arg_text(0).unwrap_or("")) } else { String::new() }, size: 0.0 })
                        }
                        "circle" => Some(Graphic { kind: "circle".into(), pts: vec![item.get("center").map(xy).unwrap_or_default()], text: String::new(), size: item.get("radius").and_then(|r| r.arg_num(0)).unwrap_or(0.0) * IU_PER_MM }),
                        "arc" => Some(Graphic { kind: "arc".into(), pts: vec![item.get("start").map(xy).unwrap_or_default(), item.get("mid").map(xy).unwrap_or_default(), item.get("end").map(xy).unwrap_or_default()], text: String::new(), size: 0.0 }),
                        "bus_entry" => {
                            let (x, y, _) = at_of(item);
                            let sz = item.get("size").map(xy).unwrap_or_default();
                            Some(Graphic { kind: "line".into(), pts: vec![(x * IU_PER_MM, y * IU_PER_MM), (x * IU_PER_MM + sz.0, y * IU_PER_MM + sz.1)], text: "bus".into(), size: 0.0 })
                        }
                        _ => None,
                    };
                    if let Some(gr) = gr {
                        self.ir.graphics.push((sheet_idx, gr));
                    }
                    if g == "bus" {
                        // buses also carry connectivity (bus labels, bus sheet pins)
                        if let Some(pts) = item.get("pts") {
                            let xy: Vec<(f64, f64)> = pts.all("xy").map(|p| (p.arg_num(0).unwrap_or(0.0), p.arg_num(1).unwrap_or(0.0))).collect();
                            for w in xy.windows(2) {
                                self.ir.buses.push((sheet_idx, (iu(w[0].0), iu(w[0].1)), (iu(w[1].0), iu(w[1].1))));
                            }
                        }
                    }
                }
                Some("text") => {
                    let t = item.arg_text(0).unwrap_or("");
                    {
                        let (x, y, _) = at_of(item);
                        let h = item.get("effects").and_then(|e| e.get("font")).and_then(|f| f.get("size")).and_then(|s| s.arg_num(0)).unwrap_or(1.27);
                        self.ir.graphics.push((sheet_idx, Graphic { kind: "text".into(), pts: vec![(x * IU_PER_MM, y * IU_PER_MM)], text: unescape(t), size: h * IU_PER_MM }));
                    }
                    // a directive is a card: `+` continuation lines belong to it, and a comment or a blank line between
                    // them does not end it (as the deck reader and the model parser read one)
                    for line in crate::spice::logical_lines(t, "") {
                        if line.text.starts_with('.') {
                            let e = self.ir.meta.entry("spice_directives".into()).or_default();
                            if !e.is_empty() {
                                e.push('\n');
                            }
                            e.push_str(&line.text);
                        }
                    }
                }
                Some("sheet") => {
                    let props = props_of(item);
                    let sname = props.get("Sheetname").or(props.get("Sheet name")).cloned().unwrap_or_else(|| "sheet".into());
                    let sfile = props.get("Sheetfile").or(props.get("Sheet file")).cloned().unwrap_or_default();
                    let suuid = item.child_text("uuid").unwrap_or("").to_string();
                    children.push((sfile, sname, suuid, String::new()));
                    let idx_child_placeholder = children.len() - 1;
                    // sheet pins are attached after the child index is known
                    let (x, y, _) = at_of(item);
                    let size = item.get("size").map(|s| (s.arg_num(0).unwrap_or(0.0), s.arg_num(1).unwrap_or(0.0))).unwrap_or((0.0, 0.0));
                    let pins: Vec<(String, (f64, f64))> = item
                        .all("pin")
                        .map(|p| {
                            let (px, py, _) = at_of(p);
                            (unescape(p.arg_text(0).unwrap_or("")), (px, py))
                        })
                        .collect();
                    children[idx_child_placeholder].3 = serde_json::to_string(&(x, y, size.0, size.1, pins)).unwrap_or_default();
                }
                Some("bus_alias") => {
                    if let Some(nm) = item.arg_text(0) {
                        let ms: Vec<String> = item.get("members").map(|m| m.args().iter().filter_map(|a| a.text().map(unescape)).collect()).unwrap_or_default();
                        self.ir.bus_aliases.insert(nm.to_string(), ms);
                    }
                }
                _ => {}
            }
        }
        for (sfile, sname, suuid, geo) in children {
            let child_path = format!("{path}{}/", sname.trim());
            let child_uuid_path = format!("{uuid_path}/{suuid}");
            let child_v6 = format!("{v6_path}/{suuid}");
            if sfile.is_empty() {
                self.ir.notes.push(Diag::warning(codes::W_NET, format!("Sheet '{sname}' on {path} in {file} has no file name. Skipped."), "Fix the sheet's file field in KiCad."));
                continue;
            }
            let child = match self.load_sheet(&sfile, child_path.clone(), child_uuid_path, child_v6, Some(sheet_idx), sname.clone()) {
                Ok(c) => c,
                Err(d) => {
                    self.ir.notes.push(d);
                    continue;
                }
            };
            type Geo = (f64, f64, f64, f64, Vec<(String, (f64, f64))>);
            if let Ok((x, y, w, h, pins)) = serde_json::from_str::<Geo>(&geo) {
                self.ir.sheet_boxes.push(SheetBox { sheet: sheet_idx, child, at: (iu(x), iu(y)), size: (iu(w), iu(h)), name: sname.clone() });
                for (pn, (px, py)) in pins {
                    self.ir.labels.push(Label { sheet: sheet_idx, name: pn, kind: LabelKind::SheetPin { child }, at: (iu(px), iu(py)) });
                }
            }
        }
        self.depth_guard -= 1;
        Ok(sheet_idx)
    }

    fn add_symbol(&mut self, s: &Sexp, fd: &FileData, sheet: usize, uuid_path: &str, v6_path: &str, file: &str) {
        let lib_id = s.child_text("lib_id").unwrap_or("").to_string();
        let lib_name = s.child_text("lib_name").map(|x| x.to_string());
        let key = lib_name.clone().unwrap_or_else(|| lib_id.clone());
        let (x, y, r) = at_of(s);
        let rot = (r.round() as i32).rem_euclid(360);
        let (mut mx, mut my) = (false, false);
        if let Some(m) = s.get("mirror") {
            for a in m.args() {
                match a.text() {
                    Some("x") => mx = true,
                    Some("y") => my = true,
                    _ => {}
                }
            }
        }
        let mut unit = s.get("unit").and_then(|u| u.arg_num(0)).unwrap_or(1.0) as i32;
        let body = s.get("body_style").or(s.get("convert")).and_then(|u| u.arg_num(0)).unwrap_or(1.0) as i32;
        let mut props = props_of(s);
        let suuid = s.child_text("uuid").unwrap_or("").to_string();
        let mut reference = props.get("Reference").cloned().unwrap_or_default();
        // per-instance reference (KiCad 7+)
        let mut found = false;
        if let Some(inst) = s.get("instances") {
            'outer: for proj in inst.all("project") {
                for p in proj.all("path") {
                    if p.arg_text(0) == Some(uuid_path) {
                        if let Some(r) = p.child_text("reference") {
                            reference = r.to_string();
                        }
                        if let Some(u) = p.get("unit").and_then(|u| u.arg_num(0)) {
                            unit = u as i32;
                        }
                        found = true;
                        break 'outer;
                    }
                }
            }
        }
        if !found {
            // KiCad 6: symbol_instances in the root file, path without the root uuid
            let k = format!("{v6_path}/{suuid}");
            if let Some((r, u, v, f)) = self.v6_instances.get(&k).cloned() {
                reference = r;
                unit = u;
                if let Some(v) = v {
                    props.insert("Value".into(), v);
                }
                if let Some(f) = f {
                    props.insert("Footprint".into(), f);
                }
            }
        }
        let lib = fd.libs.get(&key).or_else(|| fd.libs.get(&lib_id));
        let Some(lib) = lib else {
            self.ir.notes.push(Diag::warning(
                codes::E_IMPORT_MISSING,
                format!("{reference} ({lib_id}) on sheet {} of {file}: its library symbol is not embedded, so its pins are unknown. Skipped.", self.ir.sheets[sheet].path),
                "Open the schematic in KiCad and save it, then import again.",
            ));
            return;
        };
        let mut fields = lib.props.clone();
        for (k, v) in &props {
            fields.insert(k.clone(), v.clone());
        }
        self.node_names(&mut fields);
        // KiCad before 8 (file version < 20231120) names power nets after the hidden pin; 8+ after the value
        if lib.power.is_some() && fd.version < 20231120 {
            if let Some(p) = lib.pins.iter().find(|p| p.etype == "power_in") {
                if !p.name.is_empty() {
                    fields.insert("BS.PowerNet".into(), p.name.clone());
                }
            }
        }
        let description = fields.get("Description").or(fields.get("ki_description")).cloned().unwrap_or_default();
        let keywords = fields.get("ki_keywords").cloned().unwrap_or_default();
        let in_sim = !s.flag("exclude_from_sim")
            && !matches!(fields.get("Sim.Enable").map(|x| x.as_str()), Some("0") | Some("false"))
            && !matches!(fields.get("Spice_Netlist_Enabled").map(|x| x.to_ascii_uppercase()), Some(ref v) if v == "N");
        let dnp = s.flag("dnp");
        let mut pins = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for p in &lib.pins {
            if (p.unit == 0 || p.unit == unit) && (p.body == 0 || p.body == body) {
                // multiple pins with the same number stacked at one point are one connection
                let (ox, oy) = xform(p.x, p.y, rot, mx, my);
                let at = (iu(x + ox), iu(y + oy));
                if !seen.insert((p.number.clone(), at)) {
                    continue;
                }
                pins.push(SymPin { number: p.number.clone(), name: p.name.clone(), etype: p.etype.clone(), at, hidden: p.hidden, side: pin_side(p.angle, rot, mx, my) });
            }
        }
        let mut lib_pins: Vec<LibPin> = Vec::new();
        let mut seen2 = std::collections::HashSet::new();
        for p in &lib.pins {
            if (p.body == 0 || p.body == body) && seen2.insert((p.number.clone(), p.unit)) {
                lib_pins.push(LibPin { number: p.number.clone(), name: p.name.clone(), unit: p.unit, etype: p.etype.clone() });
            }
        }
        self.ir.syms.push(Sym {
            sheet,
            reference,
            unit,
            unit_count: lib.unit_count.max(1),
            lib_id,
            value: fields.get("Value").cloned().unwrap_or_default(),
            footprint: fields.get("Footprint").cloned().unwrap_or_default(),
            description,
            keywords,
            fields,
            at: (iu(x), iu(y)),
            rot,
            mirror_x: mx,
            mirror_y: my,
            pins,
            lib_pins,
            power: lib.power.clone(),
            in_sim,
            dnp,
            src_id: suuid,
        });
    }
}

/// Paper outline, the usual 10 mm border and the title block of a sheet.
fn page_frame(ir: &mut Ir, sheet: usize, root: &Sexp, sheet_name: &str) {
    let paper = root.get("paper");
    let kind = paper.and_then(|p| p.arg_text(0)).unwrap_or("A4");
    let (mut w, mut h) = match kind {
        "A5" => (210.0, 148.0),
        "A4" => (297.0, 210.0),
        "A3" => (420.0, 297.0),
        "A2" => (594.0, 420.0),
        "A1" => (841.0, 594.0),
        "A0" => (1189.0, 841.0),
        "A" | "USLetter" => (279.4, 215.9),
        "B" => (431.8, 279.4),
        "C" => (558.8, 431.8),
        "D" => (863.6, 558.8),
        "E" => (1117.6, 863.6),
        "USLegal" => (355.6, 215.9),
        "USLedger" => (431.8, 279.4),
        "User" => (paper.and_then(|p| p.arg_num(1)).unwrap_or(297.0), paper.and_then(|p| p.arg_num(2)).unwrap_or(210.0)),
        _ => (297.0, 210.0),
    };
    if paper.map(|p| p.has_atom("portrait")).unwrap_or(false) {
        std::mem::swap(&mut w, &mut h);
    }
    let m = IU_PER_MM;
    let g = |kind: &str, pts: Vec<(f64, f64)>, text: &str, size: f64| Graphic { kind: kind.into(), pts, text: text.into(), size };
    ir.graphics.push((sheet, g("rect", vec![(10.0 * m, 10.0 * m), ((w - 10.0) * m, (h - 10.0) * m)], "frame", 0.0)));
    let (bx, by) = (w - 10.0 - 110.0, h - 10.0 - 32.0);
    ir.graphics.push((sheet, g("rect", vec![(bx * m, by * m), ((w - 10.0) * m, (h - 10.0) * m)], "title block", 0.0)));
    let tb = root.get("title_block");
    let field = |k: &str| tb.and_then(|t| t.child_text(k)).unwrap_or("").to_string();
    let title = field("title");
    let lines = [
        format!("Sheet: {sheet_name}"),
        if title.is_empty() { String::new() } else { format!("Title: {title}") },
        [field("date"), field("rev")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join("  Rev "),
        field("company"),
    ];
    let mut y = by + 7.0;
    for l in lines.iter().filter(|l| !l.is_empty()) {
        ir.graphics.push((sheet, g("text", vec![((bx + 2.0) * m, y * m)], l, 2.0 * m)));
        y += 6.0;
    }
}

/// Read a KiCad schematic hierarchy starting at `root_name`.
pub fn read(root_name: &str, root_text: &str, files: &dyn Files) -> Result<Ir, Vec<Diag>> {
    let fd = load_file(root_name, root_text).map_err(|d| vec![d])?;
    let root_uuid = fd.root.child_text("uuid").unwrap_or("").to_string();
    let v6 = fd.sym_instances.clone();
    let mut r = Reader {
        files,
        cache: HashMap::new(),
        ir: Ir { format: "kicad".into(), file: root_name.to_string(), iu_per_mm: IU_PER_MM, iu_per_grid: 12700, ..Default::default() },
        root_uuid: root_uuid.clone(),
        v6_instances: v6,
        depth_guard: 0,
        libs: HashMap::new(),
    };
    // project-level bus aliases live in the .kicad_pro ("schematic": { "bus_aliases": { name: [members] } })
    let pro = root_name.trim_end_matches(".kicad_sch").to_string() + ".kicad_pro";
    if let Some(b) = files.read(&pro) {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
            if let Some(m) = v.pointer("/schematic/bus_aliases").and_then(|x| x.as_object()) {
                for (k, vs) in m {
                    let ms: Vec<String> = vs.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
                    r.ir.bus_aliases.insert(k.clone(), ms);
                }
            }
        }
    }
    r.ir.title = fd.root.get("title_block").and_then(|t| t.child_text("title")).unwrap_or("").to_string();
    let base = root_name.rsplit(['/', '\\']).next().unwrap_or(root_name).to_string();
    r.cache.insert(root_name.to_string(), std::rc::Rc::new(fd));
    if base != root_name {
        let f = r.cache.get(root_name).cloned().unwrap();
        r.cache.insert(base.clone(), f);
    }
    let up = format!("/{}", r.root_uuid);
    let stem = base.trim_end_matches(".kicad_sch").to_string();
    r.load_sheet(root_name, "/".into(), up, String::new(), None, stem).map_err(|d| vec![d])?;
    Ok(r.ir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transform_matches_kicad() {
        // pin above the origin (library y-up) lands above on screen (y smaller)
        assert_eq!(xform(0.0, 3.81, 0, false, false), (0.0, -3.81));
        // rotate 90 CCW: above -> left
        let (x, y) = xform(0.0, 3.81, 90, false, false);
        assert!((x + 3.81).abs() < 1e-9 && y.abs() < 1e-9);
        // mirror x flips vertically
        assert_eq!(xform(0.0, 3.81, 0, true, false), (0.0, 3.81));
        assert_eq!(pin_side(0, 0, false, false), 'l');
        assert_eq!(pin_side(180, 0, false, false), 'r');
        assert_eq!(pin_side(270, 0, false, false), 't');
        assert_eq!(pin_side(90, 0, false, false), 'b');
    }
}
