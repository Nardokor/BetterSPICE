#![forbid(unsafe_code)]
//! bs-import: open KiCad and EasyEDA Pro schematics as BetterSPICE `.bsc` circuits.
//!
//! Pipeline: reader (KiCad S-expressions / EasyEDA JSON lines / EasyEDA V3 log) -> neutral [`ir::Ir`]
//! -> geometric netlist ([`netlist`]) -> device matching ([`matcher`]) -> `.bsc` with the source geometry
//! and an import report ([`emit`]). See docs/IMPORT.md.

pub mod altium;
pub mod cfb;
pub mod check;
pub mod dcl;
pub mod multisim;
pub mod diag;
pub mod easyeda;
pub mod easyeda_v3;
pub mod emit;
pub mod report;
pub mod zip;
pub mod ir;
pub mod kicad;
pub mod layout;
pub mod ltspice;
pub mod ltspice_std;
pub mod matcher;
pub mod modelsym;
pub mod netlist;
pub mod pile;
pub mod pinouts;
pub mod oracle;
pub mod sexpr;
pub mod spice;
pub mod sqlite;
pub mod symbols;
pub mod values;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub use diag::Diag;

/// Source of sibling files (sub-sheets) for multi-file projects.
pub trait Files {
    /// Read a file by the name the root schematic uses for it (relative path, forward or back slashes).
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    /// Read a file a design names (a model library), only when it lies in the folder of the import: never through a link, `..`,
    /// another drive or a network path to a place outside it.
    fn read_inside(&self, name: &str) -> Option<Vec<u8>> {
        if escapes_folder(name) { None } else { self.read(name) }
    }
}

/// Files from a directory on disk.
pub struct DirFiles {
    pub root: PathBuf,
}
/// True when a path named inside a design (a netlist's `.include`) points outside the folder of the import: absolute,
/// with a drive, or climbing out with `..`. Netlists never read there (a project's sheets may use `..`, they are the
/// user's own files and are parsed as schematics only).
pub fn escapes_folder(name: &str) -> bool {
    let n = name.replace('\\', "/");
    n.starts_with('/') || n.starts_with('~') || n.as_bytes().get(1) == Some(&b':') || n.split('/').any(|c| c == "..")
}

/// `name` without its `.` and `..` steps, or None when it is absolute, has a drive or a stream, or climbs out of the folder.
fn lexical_inside(name: &str) -> Option<String> {
    let n = name.replace('\\', "/");
    if n.is_empty() || n.starts_with('/') || n.starts_with('~') || n.contains(':') {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    for c in n.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            c => out.push(c),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

impl Files for DirFiles {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let rel = name.replace('\\', "/");
        let p = self.root.join(&rel);
        std::fs::read(p).ok().or_else(|| {
            let base = Path::new(&rel).file_name()?;
            std::fs::read(self.root.join(base)).ok()
        })
    }
    fn read_inside(&self, name: &str) -> Option<Vec<u8>> {
        let rel = lexical_inside(name)?;
        let root = if self.root.as_os_str().is_empty() { Path::new(".") } else { self.root.as_path() }.canonicalize().ok()?;
        // links resolved: what they point to must lie in the folder too
        let p = root.join(rel).canonicalize().ok()?;
        let m = std::fs::metadata(&p).ok()?;
        if !p.starts_with(&root) || !m.is_file() || m.len() > pile::MAX_FILE_BYTES as u64 {
            return None;
        }
        std::fs::read(&p).ok()
    }
}

/// Files held in memory (WASM, zip archives, tests). Lookup by full relative path, then by base name.
#[derive(Default)]
pub struct MemFiles {
    pub files: HashMap<String, Vec<u8>>,
}
impl MemFiles {
    pub fn insert(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.insert(name.replace('\\', "/"), bytes);
    }
}
impl Files for MemFiles {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let n = name.replace('\\', "/");
        if let Some(b) = self.files.get(&n) {
            return Some(b.clone());
        }
        let base = n.rsplit('/').next().unwrap_or(&n).to_ascii_lowercase();
        self.files.iter().find(|(k, _)| k.rsplit('/').next().unwrap_or(k).to_ascii_lowercase() == base).map(|(_, v)| v.clone())
    }
    fn read_inside(&self, name: &str) -> Option<Vec<u8>> {
        let n = lexical_inside(name)?;
        if let Some(b) = self.files.get(&n) {
            return Some(b.clone());
        }
        // an archive or a pick of files: by the name alone, when only one file has it
        let base = n.rsplit('/').next().unwrap_or(&n);
        let mut hits = self.files.iter().filter(|(k, _)| k.rsplit('/').next().unwrap_or(k).eq_ignore_ascii_case(base));
        match (hits.next(), hits.next()) {
            (Some((_, v)), None) => Some(v.clone()),
            _ => None,
        }
    }
}

pub use emit::Options;

/// Result of an import: the `.bsc` document, the report (JSON) and all diagnostics.
pub struct ImportResult {
    pub doc: serde_json::Value,
    pub report: serde_json::Value,
    pub diags: Vec<Diag>,
}

fn ext_of(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}
/// An LTspice symbol file: the `.asy` extension, or `Version 4` plus a `SymbolType` line (never a `.asc`, the schematic
/// format, whose text can hold the same words).
fn is_asy(name: &str, bytes: &[u8]) -> bool {
    let ext = ext_of(name);
    if ext == "asy" {
        return true;
    }
    if ext == "asc" {
        return false;
    }
    let head: Vec<u8> = bytes.iter().copied().skip_while(|b| b.is_ascii_whitespace() || [0xEF, 0xBB, 0xBF].contains(b)).take(16).collect();
    if !head.starts_with(b"Version 4") {
        return false;
    }
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]);
    text.lines().any(|l| l.trim_start().to_ascii_lowercase().starts_with("symboltype"))
}

/// A SPICE model file passed to the schematic importer: name the door that reads it (`bspice models import`), one
/// sentence, instead of "not a schematic this importer reads". The pile has already decided the file is a model (by its
/// content, or by its extension for an encrypted file whose text cannot be read), so no card scan is repeated here.
fn model_file_hint(name: &str, bytes: &[u8]) -> Option<Diag> {
    let ext = ext_of(name);
    if !pile::MODEL_EXTS.contains(&ext.as_str()) {
        return None;
    }
    let sorted = pile::sort(vec![(name.to_string(), bytes.to_vec())]);
    sorted.models.first()?;
    Some(Diag::error(
        diag::codes::E_IMPORT_FORMAT,
        format!("{name} is a SPICE model file, not a schematic. Import it with bspice models import <file>."),
        format!("Run `bspice models import {name}` to build the part, or import a schematic with `bspice import`."),
    ))
}

/// Every project root among the KiCad files of an archive, best first: the schematics named like a .kicad_pro (in
/// path order), else the one no other sheet uses (else the first schematic).
fn kicad_roots(files: &MemFiles) -> Vec<String> {
    let schs: Vec<&String> = files.files.keys().filter(|k| k.to_ascii_lowercase().ends_with(".kicad_sch")).collect();
    let mut out: Vec<String> = Vec::new();
    for k in files.files.keys() {
        if k.to_ascii_lowercase().ends_with(".kicad_pro") {
            let stem = &k[..k.len() - ".kicad_pro".len()];
            let want = format!("{stem}.kicad_sch");
            if let Some(s) = schs.iter().find(|s| s.eq_ignore_ascii_case(&want)) {
                out.push((*s).clone());
            }
        }
    }
    out.sort();
    if out.is_empty() {
        out.extend(kicad_root(files));
    }
    out
}

/// Root schematic among several KiCad files: the one named like the .kicad_pro, else the one no other sheet uses.
fn kicad_root(files: &MemFiles) -> Option<String> {
    let schs: Vec<&String> = files.files.keys().filter(|k| k.to_ascii_lowercase().ends_with(".kicad_sch")).collect();
    for k in files.files.keys() {
        if k.to_ascii_lowercase().ends_with(".kicad_pro") {
            let stem = &k[..k.len() - ".kicad_pro".len()];
            let want = format!("{stem}.kicad_sch");
            if let Some(s) = schs.iter().find(|s| s.eq_ignore_ascii_case(&want)) {
                return Some((*s).clone());
            }
        }
    }
    let mut used: HashSet<String> = HashSet::new();
    for s in &schs {
        let t = String::from_utf8_lossy(&files.files[*s]);
        for (i, _) in t.match_indices("\"Sheetfile\"").chain(t.match_indices("\"Sheet file\"")) {
            let rest = &t[i..];
            if let Some(a) = rest.find(" \"") {
                let r2 = &rest[a + 2..];
                if let Some(b) = r2.find('"') {
                    used.insert(r2[..b].rsplit('/').next().unwrap_or("").to_ascii_lowercase());
                }
            }
        }
    }
    schs.iter().find(|s| !used.contains(&s.rsplit('/').next().unwrap_or("").to_ascii_lowercase())).map(|s| (*s).clone()).or_else(|| schs.first().map(|s| (*s).clone()))
}

/// Read any supported source into the intermediate schematic.
pub fn read_ir(name: &str, bytes: &[u8], files: &dyn Files) -> Result<ir::Ir, Vec<Diag>> {
    read_ir_with(name, bytes, files, None)
}

/// [`read_ir`] with a schematic choice for EasyEDA projects that hold several (name or uuid).
pub fn read_ir_with(name: &str, bytes: &[u8], files: &dyn Files, schematic: Option<&str>) -> Result<ir::Ir, Vec<Diag>> {
    if let Some(c) = read_circuit(name, bytes, files) {
        let c = c?;
        let (d, mut notes) = layout::draw(&c);
        let mut ir = d.ir;
        ir.notes.append(&mut notes);
        return Ok(ir);
    }
    let pick = |p: &easyeda::Project| -> Result<Option<usize>, Vec<Diag>> {
        let Some(want) = schematic else { return Ok(None) };
        p.schematics.iter().position(|(u, n, _)| u == want || n.eq_ignore_ascii_case(want)).map(Some).ok_or_else(|| {
            vec![Diag::error(diag::codes::E_IMPORT_MISSING, format!("{name}: no schematic named '{want}'. The project has: {}.", p.schematics.iter().map(|x| x.1.clone()).collect::<Vec<_>>().join(", ")), "Pass one of these names with --schematic.")]
        })
    };
    let ext = ext_of(name);
    let head: Vec<u8> = bytes.iter().copied().skip_while(|b| b.is_ascii_whitespace() || *b == 0xEF || *b == 0xBB || *b == 0xBF).take(16).collect();
    if ext == "kicad_sch" || head.starts_with(b"(kicad_sch") {
        let text = String::from_utf8_lossy(bytes).into_owned();
        return kicad::read(name, &text, files);
    }
    if is_asy(name, bytes) {
        return Err(vec![Diag::error(
            diag::codes::E_IMPORT_FORMAT,
            format!("{name} is an LTspice symbol, not a schematic. Import it with its model file: bspice models import <model.lib> <symbol.asy>."),
            "Run `bspice models import <model.lib> <symbol.asy>` to build the part, or import the maker's zip.",
        )]);
    }
    if ext == "asc" || head.starts_with(b"Version 4") || bytes.starts_with(&[0xFF, 0xFE, b'V', 0]) {
        return ltspice::read(name, bytes, files);
    }
    if ext == "schdoc" || ext == "prjpcb" || altium::is_schdoc(bytes) || (ext != "kicad_pro" && altium::is_prjpcb(bytes)) {
        return altium::read(name, bytes, files);
    }
    if ext == "kicad_pro" {
        let sch = name[..name.len() - "kicad_pro".len()].to_string() + "kicad_sch";
        let b = files.read(&sch).ok_or_else(|| vec![Diag::error(diag::codes::E_IMPORT_MISSING, format!("{name}: the schematic {sch} next to the project file was not found."), "Import the .kicad_sch file, or the project folder as a .zip.")])?;
        return kicad::read(&sch, &String::from_utf8_lossy(&b), files);
    }
    if bytes.starts_with(b"PK") {
        let entries = zip::read(bytes).map_err(|e| vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: {e}"), "Re-create the archive (zip, deflate or store) and import again.")])?;
        let mut mem = MemFiles::default();
        for (n, b) in entries {
            mem.insert(&n, b);
        }
        if mem.files.keys().any(|k| k.to_ascii_lowercase().ends_with(".epru")) {
            let entries: Vec<(String, Vec<u8>)> = mem.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let p = easyeda_v3::project_from_zip(&entries).map_err(|e| vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: {e}"), "Export the project again from EasyEDA Pro V3 (.epro2).")])?;
            return easyeda::to_ir(&p, name, "easyeda-v3", pick(&p)?);
        }
        if mem.files.contains_key("project.json") {
            let entries: Vec<(String, Vec<u8>)> = mem.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let p = easyeda::project_from_zip(&entries).map_err(|e| vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: {e}"), "Export the project again from EasyEDA Pro (File > Export > Project .epro).")])?;
            return easyeda::to_ir(&p, name, "easyeda-v2", pick(&p)?);
        }
        // Altium: the project file, else every schematic sheet in the archive
        let mut prj: Vec<&String> = mem.files.keys().filter(|k| k.to_ascii_lowercase().ends_with(".prjpcb")).collect();
        prj.sort();
        if let Some(p) = prj.first() {
            return altium::read(p, &mem.files[*p], &mem);
        }
        let mut sch: Vec<(String, Vec<u8>)> = mem.files.iter().filter(|(k, _)| k.to_ascii_lowercase().ends_with(".schdoc")).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !sch.is_empty() && !mem.files.keys().any(|k| k.to_ascii_lowercase().ends_with(".kicad_sch")) {
            sch.sort_by(|a, b| a.0.cmp(&b.0));
            return altium::read_sheets(name, &sch, &mem);
        }
        // LTspice: the .asc files of the archive; the root is the one no other .asc uses as a block symbol
        if !mem.files.keys().any(|k| k.to_ascii_lowercase().ends_with(".kicad_sch")) {
            let ascs: Vec<String> = mem.files.keys().filter(|k| k.to_ascii_lowercase().ends_with(".asc")).cloned().collect();
            if !ascs.is_empty() {
                return read_ltspice_zip(name, &ascs, &mem, schematic);
            }
        }
        let roots = kicad_roots(&mem);
        if !roots.is_empty() {
            // several projects in one archive: --schematic names one (its file or project name), else the first is taken and the others are listed
            let stem_of = |r: &str| r.rsplit('/').next().unwrap_or(r).trim_end_matches(".kicad_sch").trim_end_matches(".KICAD_SCH").to_string();
            let root = match schematic {
                Some(want) => roots.iter().find(|r| r.eq_ignore_ascii_case(want) || stem_of(r).eq_ignore_ascii_case(want) || stem_of(r).eq_ignore_ascii_case(want.trim_end_matches(".kicad_sch"))).cloned().ok_or_else(|| {
                    vec![Diag::error(diag::codes::E_IMPORT_MISSING, format!("{name}: no project named '{want}'. The archive has: {}.", roots.iter().map(|r| stem_of(r)).collect::<Vec<_>>().join(", ")), "Pass one of these names with --schematic.")]
                })?,
                None => roots[0].clone(),
            };
            let text = String::from_utf8_lossy(&mem.files[&root]).into_owned();
            let mut ir = kicad::read(&root, &text, &mem)?;
            if roots.len() > 1 {
                let others: Vec<String> = roots.iter().filter(|r| **r != root).map(|r| stem_of(r)).collect();
                ir.notes.push(Diag::warning(
                    diag::codes::W_NET,
                    format!("{name}: the archive holds {} projects. Imported '{}'. Others: {}.", roots.len(), stem_of(&root), others.join(", ")),
                    format!("Zip the one you want on its own, or run `bspice import --schematic <name>` to read another: {}.", others.join(", ")),
                ));
            }
            return Ok(ir);
        }
        // a zip of a model and its symbol is not a schematic project: name the door that reads it
        let sorted = pile::sort(mem.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        if sorted.schematic.is_none() && !sorted.models.is_empty() {
            let and_symbol = if sorted.symbols.is_empty() { "a SPICE model" } else { "a SPICE model and its symbol" };
            return Err(vec![Diag::error(
                diag::codes::E_IMPORT_FORMAT,
                format!("{name} holds {and_symbol}, not a schematic. Import it with bspice models import {name}."),
                format!("Run `bspice models import {name}` to build the part, or import a schematic project with `bspice import`."),
            )]);
        }
        return Err(vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: the archive has no .kicad_sch file, no LTspice .asc file and no EasyEDA project.json."), "Zip the KiCad project folder, the LTspice folder, or export the EasyEDA Pro project as .epro.")]);
    }
    if bytes.starts_with(b"SQLite format 3 ") {
        let p = easyeda::project_from_eprj(bytes).map_err(|e| vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: this .eprj could not be read ({e})."), "Close the project in EasyEDA Pro, or export it as .epro, and import again.")])?;
        return easyeda::to_ir(&p, name, "easyeda-eprj", pick(&p)?);
    }
    if let Some(hint) = model_file_hint(name, bytes) {
        return Err(vec![hint]);
    }
    Err(vec![Diag::error(
        diag::codes::E_IMPORT_FORMAT,
        format!("{name} is not a schematic this importer reads."),
        "Export the schematic from KiCad 6+, EasyEDA Pro, LTspice or Multisim and import that file.",
    )])
}

/// The stem of a file name without its extension, lower-case: `dir/Stage.asc` -> `stage`.
fn file_stem_lc(name: &str) -> String {
    let b = name.rsplit('/').next().unwrap_or(name);
    b.rsplit_once('.').map(|x| x.0).unwrap_or(b).to_ascii_lowercase()
}

/// Names of the symbols a schematic places (`SYMBOL name x y ...`), base name without the folder, lower-case.
fn ltspice_placed_symbols(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut t = line.split_whitespace();
        if t.next() != Some("SYMBOL") {
            continue;
        }
        if let Some(n) = t.next() {
            out.push(file_stem_lc(n));
        }
    }
    out
}

/// The root `.asc` files of an LTspice archive, best first: the sheets no other sheet places as a hierarchical block.
/// A placement is a block when the archive's `.asy` of that name is `SymbolType BLOCK`, or when a sheet of that name is
/// in the archive and no `.asy` of that name is (LTspice cannot draw the symbol, and the sheet is still not a top
/// sheet). Best first: a sheet that places a block (a top sheet instantiates sheets), then a sheet without a BLOCK
/// symbol of its own, then the shallowest, then the first by name.
fn ltspice_roots(ascs: &[String], mem: &MemFiles) -> Vec<String> {
    let mut block_syms: HashSet<String> = HashSet::new();
    let mut any_sym: HashSet<String> = HashSet::new();
    for (k, v) in &mem.files {
        if ext_of(k) != "asy" {
            continue;
        }
        let stem = file_stem_lc(k);
        any_sym.insert(stem.clone());
        if ltspice::parse_asy(&ltspice::decode(v)).block {
            block_syms.insert(stem);
        }
    }
    let sheets: HashSet<String> = ascs.iter().map(|a| file_stem_lc(a)).collect();
    let is_block = |n: &str| block_syms.contains(n) || (sheets.contains(n) && !any_sym.contains(n));
    let mut used: HashSet<String> = HashSet::new();
    let mut places_block: HashMap<String, bool> = HashMap::new();
    for a in ascs {
        let own = file_stem_lc(a);
        let mut places = false;
        if let Some(b) = mem.files.get(a) {
            for s in ltspice_placed_symbols(&ltspice::decode(b)) {
                if s != own && is_block(&s) {
                    used.insert(s);
                    places = true;
                }
            }
        }
        places_block.insert(a.clone(), places);
    }
    let mut roots: Vec<String> = ascs.iter().filter(|a| !used.contains(&file_stem_lc(a))).cloned().collect();
    if roots.is_empty() {
        // a cycle: every sheet is placed by another one, so no top sheet exists; the import names the loop
        roots = ascs.to_vec();
    }
    roots.sort_by_cached_key(|a| (!places_block.get(a).copied().unwrap_or(false), block_syms.contains(&file_stem_lc(a)), a.matches('/').count(), a.to_ascii_lowercase()));
    roots
}

/// An archive of an LTspice project: the root schematic is the .asc no other .asc places as a hierarchical block (a
/// symbol whose `.asy` is `SymbolType BLOCK`, or a sheet name with no `.asy`); several roots: the best one is imported
/// and the others are listed in a warning; `schematic` names one (file or stem). The .asy, .lib, .inc and .sub files
/// come from the archive.
fn read_ltspice_zip(name: &str, ascs: &[String], mem: &MemFiles, schematic: Option<&str>) -> Result<ir::Ir, Vec<Diag>> {
    let stem_of = |r: &str| {
        let b = r.rsplit('/').next().unwrap_or(r);
        b.get(..b.len().saturating_sub(4)).unwrap_or(b).to_string()
    };
    let roots = ltspice_roots(ascs, mem);
    let root = match schematic {
        Some(want) => {
            let w = want.trim_end_matches(".asc").trim_end_matches(".ASC");
            roots.iter().chain(ascs.iter()).find(|r| r.eq_ignore_ascii_case(want) || stem_of(r).eq_ignore_ascii_case(w)).cloned().ok_or_else(|| {
                vec![Diag::error(diag::codes::E_IMPORT_MISSING, format!("{name}: no schematic named '{want}'. The archive has: {}.", roots.iter().map(|r| stem_of(r)).collect::<Vec<_>>().join(", ")), "Pass one of these names with --schematic.")]
            })?
        }
        None => roots[0].clone(),
    };
    let mut ir = ltspice::read(&root, &mem.files[&root], mem)?;
    if roots.len() > 1 && schematic.is_none() {
        let others: Vec<String> = roots.iter().filter(|r| **r != root).map(|r| stem_of(r)).collect();
        ir.notes.push(Diag::warning(
            diag::codes::W_NET,
            format!("{name}: the archive holds {} LTspice schematics. Imported '{}'. Others: {}.", roots.len(), stem_of(&root), others.join(", ")),
            format!("Zip the one you want on its own, or run `bspice import --schematic <name>` to read another: {}.", others.join(", ")),
        ));
    }
    Ok(ir)
}

/// Every file extension the importer reads (file dialogs, drop targets, path checks).
pub const IMPORT_EXTS: [&str; 22] = ["kicad_sch", "kicad_pro", "asc", "schdoc", "prjpcb", "zip", "epro", "epro2", "eprj", "eprj2", "ms10", "ms11", "ms12", "ms13", "ms14", "cir", "net", "sp", "spi", "spice", "ckt", "cki"];

/// File extensions read as SPICE netlists.
pub const NETLIST_EXTS: [&str; 7] = ["cir", "net", "sp", "spi", "spice", "ckt", "cki"];

/// SPICE netlists and Multisim designs: no drawing to keep (a netlist) or a drawing our symbols cannot sit on
/// (Multisim), so they are read into a [`layout::Circuit`] and drawn by [`layout`]. `None` for the other formats.
pub fn read_circuit(name: &str, bytes: &[u8], files: &dyn Files) -> Option<Result<layout::Circuit, Vec<Diag>>> {
    // a .zip of a netlist (or a Multisim design) with the model files it includes: the netlist is read from the archive
    if bytes.starts_with(b"PK") {
        let names = zip::names(bytes);
        let lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
        let other = lower.iter().any(|n| [".kicad_sch", ".epru", ".schdoc", ".prjpcb", ".asc", ".eprj"].iter().any(|e| n.ends_with(e)) || n == "project.json");
        let mut cands: Vec<&String> = names.iter().filter(|n| NETLIST_EXTS.contains(&ext_of(n).as_str()) || (ext_of(n).starts_with("ms") && ext_of(n).len() > 2 && ext_of(n)[2..].chars().all(|c| c.is_ascii_digit()))).collect();
        if other || cands.is_empty() {
            return None;
        }
        let entries = match zip::read(bytes) {
            Ok(e) => e,
            Err(e) => return Some(Err(vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name}: {e}"), "Re-create the archive (zip, deflate or store) and import again.")])),
        };
        let mut mem = MemFiles::default();
        for (n, b) in entries {
            mem.insert(&n, b);
        }
        // the netlist no other netlist of the archive includes, shortest path first
        let text_of = |n: &str| String::from_utf8_lossy(mem.files.get(n).map(|v| v.as_slice()).unwrap_or(&[])).to_ascii_lowercase();
        let all: Vec<(String, String)> = cands.iter().map(|n| ((*n).clone(), text_of(n))).collect();
        cands.sort_by_key(|n| {
            let base = n.rsplit('/').next().unwrap_or(n).to_ascii_lowercase();
            let included = all.iter().any(|(o, t)| *o != **n && t.contains(&base));
            (included, n.matches('/').count(), (*n).clone())
        });
        let pick = cands[0].clone();
        let others: Vec<String> = cands.iter().skip(1).map(|n| (*n).clone()).collect();
        let bytes_of = mem.files.get(&pick).cloned().unwrap_or_default();
        let r = read_circuit(&pick, &bytes_of, &mem);
        return r.map(|res| {
            res.map(|mut c| {
                if !others.is_empty() {
                    c.notes.push(Diag::warning(diag::codes::W_NET, format!("{name}: the archive holds {} netlists. Imported '{pick}'. Others: {}.", others.len() + 1, others.join(", ")), "Zip the one you want on its own to import another."));
                }
                c
            })
        });
    }
    let ext = ext_of(name);
    if multisim::is_container(bytes) || ext.starts_with("ms") && ext[2..].chars().all(|c| c.is_ascii_digit()) && ext.len() > 2 || bytes.starts_with(b"<?xml") && bytes.windows(23).take(4000).any(|w| w == b"<MSMElectronicsWorkbench") {
        return Some(multisim::read(name, bytes, files));
    }
    if ext == "msjs" {
        return Some(Err(vec![Diag::error(diag::codes::E_IMPORT_FORMAT, format!("{name} is a Multisim Live design, which is not supported yet. Multisim .ms11 to .ms14 files and SPICE netlists are."), "Export the design as .ms14 or as a SPICE netlist and import that.")]));
    }
    if NETLIST_EXTS.contains(&ext.as_str()) {
        return Some(spice::read(name, bytes, files));
    }
    None
}

/// Draw a netlist circuit and run the shared pipeline: matching, emission, the import check and the report.
pub fn import_circuit(c: &layout::Circuit, opts: &Options) -> ImportResult {
    let (drawn, ldiags) = layout::draw(c);
    let mut ir = drawn.ir;
    ir.notes.extend(c.notes.iter().cloned());
    ir.notes.extend(ldiags);
    for s in &c.skipped {
        ir.notes.push(Diag::warning(diag::codes::W_UNMATCHED, format!("{} ({}) is not imported: {}", s.id, s.symbol, s.reason.trim_end_matches('.').to_string() + "."), "Add the part by hand if the circuit needs it.").part(&s.id));
    }
    // a netlist names what drives every node: no supplies are added for rails named like a voltage
    let o = Options { add_supplies: false, flat: opts.flat, schematic: None };
    let mut r = import_ir(&ir, &o);
    if let Some(sim) = &c.sim {
        r.doc["sim"] = sim.clone();
    }
    // power flags that hang below their pin are drawn upside down
    if !drawn.flags_down.is_empty() {
        if let Some(pw) = r.doc.get_mut("power").and_then(|v| v.as_array_mut()) {
            for f in pw.iter_mut() {
                let at = (f["at"][0].as_i64().unwrap_or(i64::MIN) as i32, f["at"][1].as_i64().unwrap_or(i64::MIN) as i32);
                if drawn.flags_down.contains(&at) {
                    f["rot"] = serde_json::json!(2);
                }
            }
        }
    }
    if !c.readings.is_empty() {
        let names = |k: &str| c.net_names.get(k).cloned().unwrap_or_else(|| k.to_string());
        r.report["sourceReadings"] = serde_json::Value::Array(c.readings.iter().map(|(l, n, t)| serde_json::json!({ "probe": l, "net": names(n), "reading": t })).collect());
    }
    if !c.probes.is_empty() {
        let mut probes: Vec<serde_json::Value> = Vec::new();
        let mut seen = HashSet::new();
        for p in &c.probes {
            if let Some(&(x, y)) = drawn.net_point.get(&p.net) {
                if seen.insert(p.label.clone()) {
                    probes.push(serde_json::json!({ "label": p.label, "kind": "v", "at": [x, y] }));
                }
            }
        }
        if !probes.is_empty() {
            r.doc["probes"] = serde_json::Value::Array(probes);
        }
    }
    r
}

/// Import a schematic: returns the `.bsc` document, the report and diagnostics.
pub fn import(name: &str, bytes: &[u8], files: &dyn Files, opts: &Options) -> Result<ImportResult, Vec<Diag>> {
    if let Some(c) = read_circuit(name, bytes, files) {
        return Ok(import_circuit(&c?, opts));
    }
    let ir = read_ir_with(name, bytes, files, opts.schematic.as_deref())?;
    let mut r = import_ir(&ir, opts);
    // project model files referenced by Sim.Library / Spice_Lib_File: say when one is not there
    let mut seen = HashSet::new();
    let mut missing = Vec::new();
    for m in r.report["matched"].as_array().cloned().unwrap_or_default() {
        if let Some(lib) = m.get("lib").and_then(|l| l.as_str()) {
            let resolved = lib.replace("${KIPRJMOD}/", "").replace("${KIPRJMOD}\\", "");
            // LTspice's own libraries (cmp/standard.dio, sub/LTC.lib) are found in its install or the model library
            let ltspice_lib = ir_format_is_ltspice(&r) && (resolved.starts_with("cmp/") || resolved.starts_with("sub/"));
            if !ltspice_lib && seen.insert(resolved.clone()) && files.read(&resolved).is_none() {
                missing.push((m["ref"].as_str().unwrap_or("").to_string(), lib.to_string()));
            }
        }
    }
    let added = missing.len();
    for (rf, lib) in missing {
        let d = Diag::warning(diag::codes::W_MODEL, format!("{rf}: model library '{lib}' named in the project's simulation fields was not found next to the schematic."), "Put the library file next to the schematic, or import the project folder as a .zip.").part(&rf);
        if let Some(w) = r.report["warnings"].as_array_mut() {
            w.push(serde_json::to_value(&d).unwrap_or_default());
        }
        r.diags.push(d);
    }
    // the summary's counts include the warnings just added
    if added > 0 {
        let (w, e) = (r.report["warnings"].as_array().map_or(0, |a| a.len()), r.report["errors"].as_array().map_or(0, |a| a.len()));
        let s = r.report["summary"].as_str().unwrap_or("").replacen(&report::tally(w - added, e), &report::tally(w, e), 1);
        r.report["summary"] = serde_json::Value::String(s);
    }
    Ok(r)
}

fn ir_format_is_ltspice(r: &ImportResult) -> bool {
    r.doc.get("meta").and_then(|m| m.get("format")).and_then(|f| f.as_str()) == Some("ltspice")
        || r.doc.get("import").and_then(|m| m.get("format")).and_then(|f| f.as_str()) == Some("ltspice")
}

/// Everything after reading: netlist, matching, emission, check, report.
pub fn import_ir(ir: &ir::Ir, opts: &Options) -> ImportResult {
    let nl = netlist::build(ir);
    let ms = matcher::match_all(ir, &nl);
    let mut built = emit::build(ir, &nl, &ms, opts);
    let (chk, cdiags) = check::check_and_repair(&mut built, &nl);
    let mut diags: Vec<Diag> = ir.notes.clone();
    diags.extend(built.diags.clone());
    diags.extend(cdiags);
    for m in &ms {
        let boxes: Vec<&matcher::Dev> = match &m.outcome {
            matcher::Outcome::Unmatched(d, _) => vec![d],
            matcher::Outcome::UnmatchedUnits(d, _) => d.iter().collect(),
            _ => vec![],
        };
        if let matcher::Outcome::Unmatched(_, why) | matcher::Outcome::UnmatchedUnits(_, why) = &m.outcome {
            let n: usize = boxes.iter().map(|d| d.names.len()).sum();
            let mut dg = Diag::warning(diag::codes::W_UNMATCHED, format!("{why}: placed as a box with its {n} pins. Assign a model."), "Double-click the part and assign a model, or pick the matching BetterSPICE part.");
            for d in &boxes {
                dg = dg.part(&d.id);
            }
            diags.push(dg);
        }
        if let matcher::Outcome::Devices(ds) = &m.outcome {
            for d in ds {
                if d.confidence < 0.75 && ir.syms[d.anchor].fields.contains_key("BS.Device") {
                    diags.push(Diag::warning(diag::codes::W_APPROX, format!("{} ({}): {}.", d.id, ir.syms[d.anchor].lib_id, d.rule.trim_end_matches('.')), "Check the part against the source design. The import report says what was approximated.").part(&d.id));
                } else if d.confidence < 0.75 {
                    diags.push(Diag::warning(diag::codes::W_APPROX, format!("{} ({}): matched as {} with low confidence ({:.0} %): {}.", d.id, ir.syms[d.anchor].lib_id, d.ty, d.confidence * 100.0, d.rule), "Check its pins against the datasheet.").part(&d.id));
                }
                for w in &d.warnings {
                    if d.ty == "subckt" {
                        diags.push(Diag::warning(diag::codes::W_PIN, format!("{w}."), "Correct the pin assignment or the library in the source project and import again.").part(&d.id));
                        continue;
                    }
                    diags.push(Diag::warning(diag::codes::W_VALUE, format!("{w}."), "Type the value into the part, or keep the default if the MPN is what you meant.").part(&d.id));
                }
            }
        }
    }
    if let Some(b) = ir.meta.get("has_bus") {
        let _ = b;
    }
    let report = report::build(ir, &ms, &built, &chk, &diags);
    let base = ir.file.rsplit(['/', '\\']).next().unwrap_or(&ir.file);
    let stem = base.rsplit_once('.').map(|x| x.0).unwrap_or(base).to_string();
    let title = if ir.title.is_empty() { stem } else { ir.title.clone() };
    let mut meta = serde_json::Map::new();
    meta.insert("source".into(), serde_json::json!(ir.file));
    meta.insert("format".into(), serde_json::json!(ir.format));
    meta.insert("gridMm".into(), serde_json::json!(built.grid as f64 / ir.iu_per_mm));
    meta.insert("summary".into(), report["summary"].clone());
    let mut doc = if opts.flat { emit::to_json_flat(&built, &title, &meta) } else { emit::to_json(&built, &title, &meta) };
    if let Some(d) = ir.meta.get("spice_directives") {
        if let Some(sim) = sim_from_directives(d) {
            doc["sim"] = sim;
        }
    }
    ImportResult { doc, report, diags }
}

/// ".tran 1u 10m" -> { simulate: { stop, maxStep } }. A directive is a card: its `+` continuation lines are joined first.
fn sim_from_directives(d: &str) -> Option<serde_json::Value> {
    for line in spice::logical_lines(d, "") {
        let t: Vec<&str> = line.text.split_whitespace().collect();
        if t.first().map(|x| x.eq_ignore_ascii_case(".tran")).unwrap_or(false) {
            // ".tran Tstep Tstop [Tstart [dTmax]]", or LTspice's ".tran Tstop"; keywords (startup, uic, steady) skipped
            let nums: Vec<f64> = t[1..].iter().filter_map(|x| values::parse(x, values::Kind::Other)).collect();
            match nums.len() {
                0 => {}
                1 => return Some(serde_json::json!({ "simulate": { "stop": nums[0] } })),
                _ => {
                    let max = nums.get(3).copied().filter(|v| *v > 0.0).unwrap_or(nums[0]);
                    return Some(if max > 0.0 { serde_json::json!({ "simulate": { "stop": nums[1], "maxStep": max } }) } else { serde_json::json!({ "simulate": { "stop": nums[1] } }) });
                }
            }
        }
    }
    None
}
