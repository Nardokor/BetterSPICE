//! Altium Designer schematic reader (`.SchDoc`, and `.PrjPcb` projects with several sheets).
//!
//! Records: see [`records`]. Geometry and semantics: see [`read`].

use std::collections::BTreeMap;

use crate::cfb::Cfb;

/// One record of a schematic stream: `RECORD`, the properties (upper-case keys), its index in the sequence.
#[derive(Clone, Debug, Default)]
pub struct Rec {
    pub kind: i64,
    pub props: BTreeMap<String, String>,
}

impl Rec {
    pub fn s(&self, k: &str) -> &str {
        self.props.get(k).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn i(&self, k: &str) -> i64 {
        self.props.get(k).and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as i64).unwrap_or(0)
    }
    pub fn opt_i(&self, k: &str) -> Option<i64> {
        self.props.get(k).and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as i64)
    }
    pub fn b(&self, k: &str) -> bool {
        matches!(self.s(k), "T" | "t" | "TRUE" | "True" | "1")
    }
}

/// Windows-1252 bytes to text (the 0x80..0x9F block mapped like Windows does).
pub fn cp1252(b: &[u8]) -> String {
    const HI: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}', '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{9D}', '\u{017E}', '\u{0178}',
    ];
    b.iter().map(|&c| if (0x80..0xA0).contains(&c) { HI[(c - 0x80) as usize] } else { c as char }).collect()
}

/// Split `|KEY=VALUE|KEY=VALUE` into a map. Keys are upper-cased; a `%UTF8%KEY` twin replaces the plain value.
pub fn parse_props(b: &[u8]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut utf8: Vec<(String, String)> = Vec::new();
    for field in b.split(|&c| c == b'|') {
        if field.is_empty() {
            continue;
        }
        let Some(eq) = field.iter().position(|&c| c == b'=') else { continue };
        let key = cp1252(&field[..eq]).trim().to_ascii_uppercase();
        let vb = &field[eq + 1..];
        if let Some(k) = key.strip_prefix("%UTF8%") {
            utf8.push((k.to_string(), String::from_utf8_lossy(vb).into_owned()));
        } else if !key.is_empty() {
            m.entry(key).or_insert_with(|| cp1252(vb));
        }
    }
    for (k, v) in utf8 {
        m.insert(k, v);
    }
    m
}

/// The records of a schematic stream (`FileHeader`, `Additional`): each is a 4-byte little-endian header (low 24 bits
/// the length, high byte the type: 0 text properties, 1 binary) and its payload. The first record is the header
/// (`HEADER=`, no `RECORD`); it is returned too, with `kind` -1. Binary records are returned with `kind` -2 and no
/// properties, so indexes stay aligned with Altium's `OWNERINDEX` numbering.
pub fn records(stream: &[u8]) -> Result<Vec<Rec>, String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= stream.len() {
        let h = u32::from_le_bytes([stream[i], stream[i + 1], stream[i + 2], stream[i + 3]]);
        let len = (h & 0x00FF_FFFF) as usize;
        let ty = (h >> 24) as u8;
        i += 4;
        let Some(data) = stream.get(i..i + len) else {
            return Err(format!("a record at byte {} runs past the end of the stream ({len} bytes announced, {} left)", i - 4, stream.len() - i));
        };
        i += len;
        if ty == 0 {
            let data = data.strip_suffix(&[0]).unwrap_or(data);
            let props = parse_props(data);
            let kind = match props.get("RECORD") {
                Some(r) => r.trim().parse().unwrap_or(-3),
                None => -1,
            };
            out.push(Rec { kind, props });
        } else {
            out.push(Rec { kind: -2, props: BTreeMap::new() });
        }
    }
    Ok(out)
}

/// The records of a `.SchDoc` without the header: the `FileHeader` stream (index = Altium's `OWNERINDEX` numbering),
/// and the `Additional` stream's records (harnesses, newer text frames), numbered on their own.
/// Also reads the ASCII variant (a plain text file of `|RECORD=...` lines).
pub fn schdoc_streams(bytes: &[u8]) -> Result<(Vec<Rec>, Vec<Rec>), String> {
    if crate::cfb::is_cfb(bytes) {
        let c = Cfb::open(bytes)?;
        let fh = c.read("FileHeader").ok_or("the compound document has no FileHeader stream (it is not a schematic document)")??;
        let mut recs = records(&fh)?;
        if recs.first().map(|r| r.kind == -1).unwrap_or(false) {
            recs.remove(0);
        }
        let mut add = Vec::new();
        if let Some(Ok(a)) = c.read("Additional") {
            if let Ok(more) = records(&a) {
                add = more.into_iter().filter(|r| r.kind != -1).collect();
            }
        }
        return Ok((recs, add));
    }
    // ASCII schematic: one record per line, the first is the header
    let mut out = Vec::new();
    for line in bytes.split(|&c| c == 10) {
        let line = line.strip_suffix(&[13u8]).unwrap_or(line);
        let t = line.iter().position(|&c| c != b' ' && c != 9 && c != 0).map(|k| &line[k..]).unwrap_or(&[]);
        if t.is_empty() {
            continue;
        }
        let props = parse_props(t);
        if props.is_empty() {
            continue;
        }
        let kind = match props.get("RECORD") {
            Some(r) => r.trim().parse().unwrap_or(-3),
            None => -1,
        };
        if kind == -1 && out.is_empty() {
            continue;
        }
        out.push(Rec { kind, props });
    }
    if out.is_empty() {
        return Err("no schematic records found".into());
    }
    Ok((out, Vec::new()))
}

/// Every record (header first) in one list, for dumps: the header has `kind` -1.
pub fn schdoc_records(bytes: &[u8]) -> Result<Vec<Rec>, String> {
    let (mut m, a) = schdoc_streams(bytes)?;
    m.insert(0, Rec { kind: -1, props: BTreeMap::new() });
    m.extend(a);
    Ok(m)
}

// ------------------------------------------------------------------------------------------- PCB reference nets

/// `[u32 length][|KEY=VALUE...]` records of a PcbDoc property stream (Nets6/Data, Components6/Data).
fn pcb_text_records(b: &[u8]) -> Vec<BTreeMap<String, String>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= b.len() {
        let len = u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        i += 4;
        let Some(d) = b.get(i..i + len) else { break };
        i += len;
        let d = d.strip_suffix(&[0]).unwrap_or(d);
        out.push(parse_props(d));
    }
    out
}

/// Pad nets of an Altium `.PcbDoc`: (component designator, pad name, net name) for every pad that belongs to a
/// component and a net. An independent reference for the schematic import (the board's netlist).
pub fn pcbdoc_pad_nets(bytes: &[u8]) -> Result<Vec<(String, String, String)>, String> {
    let c = Cfb::open(bytes)?;
    let nets: Vec<String> = pcb_text_records(&c.read("Nets6/Data").ok_or("no Nets6/Data")??).into_iter().map(|m| m.get("NAME").cloned().unwrap_or_default()).collect();
    let comps: Vec<String> = pcb_text_records(&c.read("Components6/Data").ok_or("no Components6/Data")??).into_iter().map(|m| m.get("SOURCEDESIGNATOR").cloned().unwrap_or_default()).collect();
    let b = c.read("Pads6/Data").ok_or("no Pads6/Data")??;
    let mut out = Vec::new();
    let mut i = 0usize;
    let u32at = |i: usize| -> Option<usize> { b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize) };
    let u16at = |i: usize| -> Option<usize> { b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize) };
    while i < b.len() {
        if b[i] != 2 {
            return Err(format!("pad record type {} at byte {i}", b[i]));
        }
        i += 1;
        // sub-record 1: the pad name (u8 length + text)
        let l1 = u32at(i).ok_or("short pad record")?;
        let name_len = *b.get(i + 4).ok_or("short pad record")? as usize;
        let name = cp1252(b.get(i + 5..i + 5 + name_len).ok_or("short pad name")?);
        i += 4 + l1;
        // sub-records 2..4: skipped
        for _ in 0..3 {
            let l = u32at(i).ok_or("short pad record")?;
            i += 4 + l;
        }
        // sub-record 5: layer u8, flags u8 u8, net u16, 2 bytes, component u16
        let l5 = u32at(i).ok_or("short pad record")?;
        let net = u16at(i + 4 + 3).ok_or("short pad record")?;
        let comp = u16at(i + 4 + 7).ok_or("short pad record")?;
        i += 4 + l5;
        // sub-record 6: size and shape (may be empty)
        let l6 = u32at(i).ok_or("short pad record")?;
        i += 4 + l6;
        if net == 0xFFFF || comp == 0xFFFF {
            continue;
        }
        if let (Some(n), Some(d)) = (nets.get(net), comps.get(comp)) {
            out.push((d.clone(), name, n.clone()));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------- schematic reader

use std::collections::{HashMap, HashSet};

use crate::diag::{codes, Diag};
use crate::ir::*;
use crate::Files;

/// IR integer units per Altium unit (an Altium unit is 10 mil; coordinates carry a `_FRAC` part in 1/100000).
pub const SCALE: f64 = 100.0;
/// Altium unit = 10 mil = 0.254 mm.
pub const IU_PER_MM: f64 = SCALE / 0.254;
/// Our grid (50 mil) is 5 Altium units.
pub const IU_PER_GRID: i64 = 500;

impl Rec {
    /// A coordinate with its fractional part (`KEY` + `KEY_FRAC`, the latter in 1/100000 units).
    fn c(&self, k: &str) -> f64 {
        let whole = self.props.get(k).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        let frac = self.props.get(&format!("{k}_FRAC")).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        whole + frac / 100000.0
    }
    fn owner(&self) -> Option<usize> {
        self.props.get("OWNERINDEX").and_then(|v| v.trim().parse::<i64>().ok()).filter(|&v| v >= 0).map(|v| v as usize)
    }
    /// Vertices of a wire or polyline record: its `LOCATIONCOUNT` (at most `max`), cut where the record stops giving
    /// coordinates. A vertex with none is at (0, 0), since a zero may be left out, and two neighbours are never both
    /// there. So two in a row without coordinates end the list: a damaged record that states 100000 points and gives
    /// none must not make the reader invent them, and memory and time stay in proportion to the file.
    fn vertex_count(&self, max: i64) -> usize {
        let stated = self.i("LOCATIONCOUNT").clamp(0, max) as usize;
        let mut n = 0;
        while n < stated && (self.has_vertex(n + 1) || n + 1 == stated || self.has_vertex(n + 2)) {
            n += 1;
        }
        n
    }
    /// True when the record carries any part of vertex `k`'s coordinates (`Xk`, `Yk`, or a `_FRAC` part).
    fn has_vertex(&self, k: usize) -> bool {
        ["X", "Y"].iter().any(|axis| {
            let key = format!("{axis}{k}");
            self.props.contains_key(&key) || self.props.contains_key(&format!("{key}_FRAC"))
        })
    }
}

/// Net identifier scope of the project (Project Options > Options).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Net labels local to their sheet, ports global, sheet entries unused.
    Flat,
    /// Ports join the matching sheet entry on the parent; net labels local; power ports global.
    Hierarchical,
    /// As hierarchical, and power ports local to their sheet.
    Strict,
    /// Net labels and ports global.
    Global,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Flat => "flat (ports global, net labels per sheet)",
            Scope::Hierarchical => "hierarchical (ports join sheet entries, power ports global)",
            Scope::Strict => "strict hierarchical (ports join sheet entries, power ports per sheet)",
            Scope::Global => "global (net labels and ports global)",
        }
    }
}

/// Page size in Altium units from the sheet record (SHEETSTYLE, or the custom size).
fn sheet_size(s: Option<&Rec>) -> (f64, f64) {
    let Some(s) = s else { return (1150.0, 760.0) };
    if s.b("USECUSTOMSHEET") {
        let (w, h) = (s.c("CUSTOMX"), s.c("CUSTOMY"));
        if w > 0.0 && h > 0.0 {
            return (w, h);
        }
    }
    let (w, h) = match s.i("SHEETSTYLE") {
        1 => (1550.0, 1110.0),
        2 => (2230.0, 1570.0),
        3 => (3150.0, 2230.0),
        4 => (4460.0, 3150.0),
        5 => (950.0, 750.0),
        6 => (1500.0, 950.0),
        7 => (2000.0, 1500.0),
        8 => (3200.0, 2000.0),
        9 => (4200.0, 3200.0),
        10 => (1100.0, 850.0),
        11 => (1400.0, 850.0),
        12 => (1700.0, 1100.0),
        13 => (990.0, 790.0),
        14 => (1540.0, 990.0),
        15 => (2060.0, 1560.0),
        16 => (3260.0, 2060.0),
        17 => (4280.0, 3280.0),
        _ => (1150.0, 760.0),
    };
    if s.i("WORKSPACEORIENTATION") == 1 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Altium writes an overbar as a backslash after each character (`R\S\T\`): the plain name.
fn plain(s: &str) -> String {
    s.replace('\\', "").trim().to_string()
}

/// Model names of Altium's generic simulation primitives: they name no library model.
fn generic_model(m: &str) -> bool {
    matches!(m.to_ascii_uppercase().as_str(), "RESISTOR" | "RES" | "CAP" | "CAPACITOR" | "INDUCTOR" | "IND" | "POT" | "NMOS" | "PMOS" | "NPN" | "PNP" | "DIODE" | "D" | "NJF" | "PJF" | "NJFET" | "PJFET" | "LED" | "ZENER" | "VSRC" | "ISRC" | "SW")
}

struct Doc {
    file: String,
    recs: Vec<Rec>,
    add: Vec<Rec>,
    /// children of each record, by OWNERINDEX
    kids: HashMap<usize, Vec<usize>>,
    w: f64,
    h: f64,
    /// FONTIDn -> size (points)
    fonts: HashMap<i64, f64>,
    /// sheet-level parameters (upper-case name -> text)
    params: HashMap<String, String>,
}

impl Doc {
    fn load(file: &str, bytes: &[u8]) -> Result<Doc, String> {
        let (recs, add) = schdoc_streams(bytes)?;
        let mut kids: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, r) in recs.iter().enumerate() {
            if let Some(o) = r.owner() {
                if o != i {
                    kids.entry(o).or_default().push(i);
                }
            }
        }
        let sheet = recs.iter().find(|r| r.kind == 31);
        let (w, h) = sheet_size(sheet);
        let mut fonts = HashMap::new();
        if let Some(s) = sheet {
            for k in 1..=s.i("FONTIDCOUNT").clamp(0, 1000) {
                fonts.insert(k, s.c(&format!("SIZE{k}")));
            }
        }
        let mut params = HashMap::new();
        for r in recs.iter().filter(|r| r.kind == 41 && r.owner().map(|o| recs.get(o).map(|x| x.kind == 31).unwrap_or(true)).unwrap_or(true)) {
            let t = r.s("TEXT");
            if !t.is_empty() && t != "*" {
                params.insert(r.s("NAME").to_ascii_uppercase(), t.to_string());
            }
        }
        Ok(Doc { file: file.to_string(), recs, add, kids, w, h, fonts, params })
    }
    fn kids_of(&self, i: usize, kind: i64) -> Vec<usize> {
        self.kids.get(&i).map(|v| v.iter().copied().filter(|&k| self.recs[k].kind == kind).collect()).unwrap_or_default()
    }
    /// Sheet symbols: (record index, sheet name, file name).
    fn sheet_symbols(&self) -> Vec<(usize, String, String)> {
        let mut out = Vec::new();
        for (i, _) in self.recs.iter().enumerate().filter(|(_, r)| r.kind == 15) {
            let name = self.kids_of(i, 32).first().map(|&k| self.recs[k].s("TEXT").to_string()).unwrap_or_default();
            let file = self.kids_of(i, 33).first().map(|&k| self.recs[k].s("TEXT").to_string()).unwrap_or_default();
            out.push((i, name, file));
        }
        out
    }
    /// Resolve `=Name` against the sheet parameters (text shown on the page).
    fn text(&self, t: &str) -> Option<String> {
        if let Some(n) = t.strip_prefix('=') {
            return self.params.get(&n.trim().to_ascii_uppercase()).cloned();
        }
        Some(t.to_string())
    }
}

/// Base name of a path, lower case (sheet symbol file names and project document paths use either slash).
fn base_lower(p: &str) -> String {
    p.rsplit(['/', '\\']).next().unwrap_or(p).to_ascii_lowercase()
}

/// `.PrjPcb`: the schematic documents in project order and the net identifier scope (`HierarchyMode`).
pub fn parse_prjpcb(text: &str) -> (Vec<String>, Option<i64>) {
    let mut docs = Vec::new();
    let mut mode = None;
    let mut section = String::new();
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            section = l.trim_matches(['[', ']']).to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        if section.starts_with("document") && k.trim().eq_ignore_ascii_case("DocumentPath") && v.trim().to_ascii_lowercase().ends_with(".schdoc") {
            docs.push(v.trim().to_string());
        }
        if section == "design" && k.trim().eq_ignore_ascii_case("HierarchyMode") {
            mode = v.trim().parse().ok();
        }
    }
    (docs, mode)
}

/// True for the bytes of an Altium schematic (binary or ASCII).
pub fn is_schdoc(bytes: &[u8]) -> bool {
    if crate::cfb::is_cfb(bytes) {
        return Cfb::open(bytes).map(|c| c.entries.iter().any(|e| e.path.eq_ignore_ascii_case("FileHeader"))).unwrap_or(false);
    }
    let head = &bytes[..bytes.len().min(200)];
    head.windows(30).any(|w| w == b"Protel for Windows - Schematic")
}

/// True for the text of an Altium project file.
pub fn is_prjpcb(bytes: &[u8]) -> bool {
    // an INI text file: the first thing in it is a [section] (a zip that stores one is not a project file)
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace() && *b != 0xEF && *b != 0xBB && *b != 0xBF);
    if start.map(|k| bytes[k] != b'[').unwrap_or(true) {
        return false;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]);
    head.contains("[Design]") && head.contains("HierarchyMode") || head.contains("[Document1]") && head.contains("DocumentPath=")
}

struct Reader<'a> {
    files: &'a dyn Files,
    docs: Vec<Doc>,
    by_name: HashMap<String, usize>,
    ir: Ir,
    scope: Scope,
    /// documents on the current instantiation path (a sheet that includes itself)
    stack: Vec<usize>,
    /// sheet instance -> document
    sheet_doc: Vec<Option<usize>>,
    /// sheet instances whose ports name nets on their own (top-level sheets)
    top: HashSet<usize>,
    harness_warned: HashSet<usize>,
    pwr: usize,
}

impl<'a> Reader<'a> {
    fn doc_by_file(&mut self, file: &str, from: &str) -> Option<usize> {
        let k = base_lower(file);
        if let Some(&d) = self.by_name.get(&k) {
            return Some(d);
        }
        let bytes = self.files.read(file).or_else(|| self.files.read(&k))?;
        match Doc::load(file, &bytes) {
            Ok(d) => {
                self.docs.push(d);
                let i = self.docs.len() - 1;
                self.by_name.insert(k, i);
                Some(i)
            }
            Err(e) => {
                self.ir.notes.push(Diag::warning(codes::E_IMPORT_PARSE, format!("{file} (a sheet of {from}) could not be read: {e}."), "Open and save the sheet in Altium Designer, then import again."));
                None
            }
        }
    }

    fn pt(&self, d: usize, x: f64, y: f64) -> Pt {
        let h = self.docs[d].h;
        ((x * SCALE).round() as i64, ((h - y) * SCALE).round() as i64)
    }

    /// Add one sheet instance of document `d` (and its children).
    fn add_sheet(&mut self, d: usize, parent: Option<usize>, path: String, name: String) -> usize {
        let si = self.ir.sheets.len();
        self.ir.sheets.push(SheetInst { path: path.clone(), file: self.docs[d].file.clone(), name: name.clone(), parent, bbox: None });
        self.sheet_doc.push(Some(d));
        self.stack.push(d);
        let doc_file = self.docs[d].file.clone();
        let (w, h) = (self.docs[d].w, self.docs[d].h);
        let g = |kind: &str, pts: Vec<(f64, f64)>, text: &str, size: f64| Graphic { kind: kind.into(), pts, text: text.into(), size };
        // page frame
        self.ir.graphics.push((si, g("rect", vec![(0.0, 0.0), (w * SCALE, h * SCALE)], "frame", 0.0)));
        let n = self.docs[d].recs.len();
        let mut ports: Vec<(String, Pt, Pt)> = Vec::new();
        let mut boxes: Vec<(usize, String, String)> = Vec::new();
        for i in 0..n {
            let r = self.docs[d].recs[i].clone();
            match r.kind {
                1 => self.add_component(d, si, i),
                27 | 26 => {
                    let cnt = r.vertex_count(100_000);
                    let pts: Vec<Pt> = (1..=cnt).map(|k| self.pt(d, r.c(&format!("X{k}")), r.c(&format!("Y{k}")))).collect();
                    for wv in pts.windows(2) {
                        if r.kind == 27 {
                            self.ir.wires.push(Wire { sheet: si, a: wv[0], b: wv[1], net: None });
                        } else {
                            self.ir.buses.push((si, wv[0], wv[1]));
                        }
                    }
                    if r.kind == 26 && pts.len() >= 2 {
                        self.ir.graphics.push((si, g("polyline", pts.iter().map(|p| (p.0 as f64, p.1 as f64)).collect(), "bus", 0.0)));
                    }
                }
                29 => {
                    let p = self.pt(d, r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    self.ir.junctions.push((si, p));
                }
                22 => {
                    let p = self.pt(d, r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    self.ir.no_connects.push((si, p));
                }
                25 => {
                    let nm = plain(r.s("TEXT"));
                    if !nm.is_empty() {
                        let p = self.pt(d, r.c("LOCATION.X"), r.c("LOCATION.Y"));
                        let kind = if self.scope == Scope::Global { LabelKind::Global } else { LabelKind::Local };
                        self.ir.labels.push(Label { sheet: si, name: nm, kind, at: p });
                    }
                }
                17 => {
                    let nm = plain(r.s("TEXT"));
                    if nm.is_empty() {
                        continue;
                    }
                    let p = self.pt(d, r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    self.pwr += 1;
                    let mut fields = BTreeMap::new();
                    fields.insert("BS.PowerNet".to_string(), nm.clone());
                    let style = match r.i("STYLE") {
                        0 => "circle",
                        1 => "arrow",
                        2 => "bar",
                        3 => "wave",
                        4 => "power ground",
                        5 => "signal ground",
                        6 => "earth",
                        _ => "power",
                    };
                    let kind = if self.scope == Scope::Strict { PowerKind::Local } else { PowerKind::Global };
                    self.ir.syms.push(Sym {
                        sheet: si,
                        reference: format!("#PWR{}", self.pwr),
                        unit: 1,
                        unit_count: 1,
                        lib_id: format!("Altium:power port ({style})"),
                        value: nm.clone(),
                        fields,
                        at: p,
                        rot: 90 * r.i("ORIENTATION").rem_euclid(4) as i32,
                        pins: vec![SymPin { number: "1".into(), name: nm.clone(), etype: "power_in".into(), at: p, hidden: false, side: 't' }],
                        lib_pins: vec![LibPin { number: "1".into(), name: nm, unit: 1, etype: "power_in".into() }],
                        power: Some(kind),
                        in_sim: true,
                        src_id: r.s("UNIQUEID").to_string(),
                        ..Default::default()
                    });
                }
                18 => {
                    let nm = plain(r.s("NAME"));
                    if nm.is_empty() {
                        continue;
                    }
                    let (x, y) = (r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    let wd = if r.props.contains_key("WIDTH") { r.c("WIDTH") } else { 50.0 };
                    let a = self.pt(d, x, y);
                    let b = if r.i("STYLE") >= 4 { self.pt(d, x, y + wd) } else { self.pt(d, x + wd, y) };
                    ports.push((nm, a, b));
                }
                15 => {
                    let (nm, file) = self.docs[d].sheet_symbols().into_iter().find(|s| s.0 == i).map(|s| (s.1, s.2)).unwrap_or_default();
                    boxes.push((i, nm, file));
                }
                _ => {}
            }
        }
        // drawing on the page: lines, rectangles, text (not the parts' own graphics)
        self.add_graphics(d, si);
        // harnesses are not followed
        let harness = self.docs[d].recs.iter().chain(self.docs[d].add.iter()).any(|r| (215..=218).contains(&r.kind));
        if harness && self.harness_warned.insert(d) {
            self.ir.notes.push(Diag::warning(codes::W_NET, format!("{doc_file}: signal harnesses are drawn as lines only. The nets they carry between sheets are not joined."), "Join those nets with ports or net labels in the source design, or connect them by hand after import."));
        }
        // ports: the label goes on each end that touches the circuit (Altium connects either end)
        self.place_ports(si, ports);
        // sheet symbols: hierarchy
        let mut used_names: HashSet<String> = HashSet::new();
        for (bi, nm, file) in boxes {
            let r = self.docs[d].recs[bi].clone();
            let (x, y) = (r.c("LOCATION.X"), r.c("LOCATION.Y"));
            let (xs, ys) = (r.c("XSIZE"), r.c("YSIZE"));
            let at = self.pt(d, x, y);
            let size = ((xs * SCALE).round() as i64, (ys * SCALE).round() as i64);
            // the sheet symbol's name; Altium's placeholder "Designator" (never filled in) names nothing: the file does.
            // Names are unique among the sheets of one parent, so every sheet instance has its own path
            let stem = file.rsplit(['/', '\\']).next().unwrap_or(&file).rsplit_once('.').map(|x| x.0.to_string()).unwrap_or_else(|| file.clone());
            let base = if nm.trim().is_empty() || nm.trim().eq_ignore_ascii_case("designator") { stem } else { nm.trim().to_string() };
            let base = if base.is_empty() { "sheet".to_string() } else { base };
            let mut shown = base.clone();
            let mut k = 2;
            while !used_names.insert(shown.to_ascii_lowercase()) {
                shown = format!("{base}_{k}");
                k += 1;
            }
            if nm.to_ascii_lowercase().starts_with("repeat(") {
                self.ir.notes.push(Diag::warning(codes::W_NET, format!("{doc_file}: sheet symbol '{nm}' repeats its sheet (multi-channel). It is imported once."), "Import a design without repeated channels, or flatten them in Altium."));
            }
            let found = if file.is_empty() { None } else { self.doc_by_file(&file, &doc_file) };
            let Some(cd) = found else {
                self.ir.notes.push(Diag::warning(codes::E_IMPORT_MISSING, format!("{doc_file}: sheet symbol '{shown}' opens {} which was not found next to the schematic. The box is kept without its sheet.", if file.is_empty() { "no file".to_string() } else { file.clone() }), "Import the .PrjPcb or a .zip of the project folder so every sheet is available."));
                self.ir.graphics.push((si, g("rect", vec![(at.0 as f64, at.1 as f64), ((at.0 + size.0) as f64, (at.1 + size.1) as f64)], &shown, 0.0)));
                continue;
            };
            if self.stack.contains(&cd) || self.ir.sheets.len() > 2000 {
                self.ir.notes.push(Diag::warning(codes::E_IMPORT_FORMAT, format!("{doc_file}: sheet symbol '{shown}' opens {file}, which is already open above it. Skipped."), "Check the sheet hierarchy in Altium."));
                continue;
            }
            let child = self.add_sheet(cd, Some(si), format!("{path}{}/", shown.trim()), shown.clone());
            self.ir.sheet_boxes.push(SheetBox { sheet: si, child, at, size, name: shown.clone() });
            // sheet entries join the ports of the same name on the child sheet
            if matches!(self.scope, Scope::Hierarchical | Scope::Strict) {
                for k in self.docs[d].kids_of(bi, 16) {
                    let e = self.docs[d].recs[k].clone();
                    let en = plain(e.s("NAME"));
                    if en.is_empty() {
                        continue;
                    }
                    let dist = e.i("DISTANCEFROMTOP") as f64 * 10.0 + e.props.get("DISTANCEFROMTOP_FRAC1").and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0) / 100000.0;
                    let (ex, ey) = match e.i("SIDE") {
                        1 => (x + xs, y - dist),
                        2 => (x + dist, y),
                        3 => (x + dist, y - ys),
                        _ => (x, y - dist),
                    };
                    let p = self.pt(d, ex, ey);
                    self.ir.labels.push(Label { sheet: si, name: en, kind: LabelKind::SheetPin { child }, at: p });
                }
            }
        }
        self.stack.pop();
        si
    }

    fn place_ports(&mut self, si: usize, ports: Vec<(String, Pt, Pt)>) {
        if ports.is_empty() {
            return;
        }
        // points of the circuit on this sheet: wire vertices and segments, pins
        let wires: Vec<(Pt, Pt)> = self.ir.wires.iter().filter(|w| w.sheet == si).map(|w| (w.a, w.b)).collect();
        let mut pts: HashSet<Pt> = HashSet::new();
        for s in self.ir.syms.iter().filter(|s| s.sheet == si) {
            pts.extend(s.pins.iter().map(|p| p.at));
        }
        for (a, b) in &wires {
            pts.insert(*a);
            pts.insert(*b);
        }
        let ends: Vec<Pt> = ports.iter().flat_map(|p| [p.1, p.2]).collect();
        let on_wire = |p: Pt| wires.iter().any(|(a, b)| on_seg(p, *a, *b));
        let touches = |p: Pt, own: usize| pts.contains(&p) || on_wire(p) || ends.iter().enumerate().any(|(k, q)| k / 2 != own && *q == p);
        let kind_here = match self.scope {
            Scope::Flat | Scope::Global => LabelKind::Global,
            Scope::Hierarchical | Scope::Strict => {
                if self.top.contains(&si) {
                    LabelKind::Local
                } else {
                    LabelKind::Hier
                }
            }
        };
        for (k, (nm, a, b)) in ports.into_iter().enumerate() {
            let ta = touches(a, k);
            let tb = a != b && touches(b, k);
            if ta || !tb {
                self.ir.labels.push(Label { sheet: si, name: nm.clone(), kind: kind_here.clone(), at: a });
            }
            if tb {
                self.ir.labels.push(Label { sheet: si, name: nm, kind: kind_here.clone(), at: b });
            }
        }
    }

    fn add_graphics(&mut self, d: usize, si: usize) {
        let doc = &self.docs[d];
        let mut out: Vec<Graphic> = Vec::new();
        let p = |x: f64, y: f64| -> (f64, f64) { (x * SCALE, (doc.h - y) * SCALE) };
        for r in &doc.recs {
            // only the page's own drawing (and the template's): parts, sheet symbols and models draw nothing here
            if let Some(o) = r.owner() {
                match doc.recs.get(o).map(|x| x.kind) {
                    Some(31) | Some(39) | None => {}
                    _ => continue,
                }
            }
            if r.i("OWNERPARTID") > 0 {
                continue;
            }
            let font = doc.fonts.get(&r.i("FONTID").max(1)).copied().unwrap_or(10.0).max(1.0);
            match r.kind {
                13 => out.push(Graphic { kind: "line".into(), pts: vec![p(r.c("LOCATION.X"), r.c("LOCATION.Y")), p(r.c("CORNER.X"), r.c("CORNER.Y"))], ..Default::default() }),
                6 | 7 => {
                    let cnt = r.vertex_count(10_000);
                    let mut pts: Vec<(f64, f64)> = (1..=cnt).map(|k| p(r.c(&format!("X{k}")), r.c(&format!("Y{k}")))).collect();
                    if r.kind == 7 && !pts.is_empty() {
                        pts.push(pts[0]);
                    }
                    if pts.len() >= 2 {
                        out.push(Graphic { kind: "polyline".into(), pts, ..Default::default() });
                    }
                }
                10 | 14 => {
                    let (a, b) = (p(r.c("LOCATION.X"), r.c("LOCATION.Y")), p(r.c("CORNER.X"), r.c("CORNER.Y")));
                    out.push(Graphic { kind: "rect".into(), pts: vec![(a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))], ..Default::default() });
                }
                8 | 11 | 12 => {
                    let (cx, cy) = (r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    let rad = r.c("RADIUS");
                    let (sa, ea) = if r.kind == 8 { (0.0, 360.0) } else { (r.c("STARTANGLE"), if r.props.contains_key("ENDANGLE") { r.c("ENDANGLE") } else { 360.0 }) };
                    let span = (ea - sa).rem_euclid(360.0);
                    if span == 0.0 || (ea - sa).abs() >= 360.0 {
                        out.push(Graphic { kind: "circle".into(), pts: vec![p(cx, cy)], size: rad * SCALE, ..Default::default() });
                    } else {
                        let at = |a: f64| p(cx + rad * a.to_radians().cos(), cy + rad * a.to_radians().sin());
                        out.push(Graphic { kind: "arc".into(), pts: vec![at(sa), at(sa + span / 2.0), at(sa + span)], ..Default::default() });
                    }
                }
                4 => {
                    if let Some(t) = doc.text(r.s("TEXT")) {
                        if !t.trim().is_empty() && t != "*" {
                            out.push(Graphic { kind: "text".into(), pts: vec![p(r.c("LOCATION.X"), r.c("LOCATION.Y"))], text: t, size: font * 0.6 * SCALE });
                        }
                    }
                }
                28 | 209 => {
                    let t = r.s("TEXT").replace("~1", "\n");
                    let (x, y) = (r.c("LOCATION.X").min(r.c("CORNER.X")), r.c("LOCATION.Y").max(r.c("CORNER.Y")));
                    for (k, line) in t.lines().enumerate() {
                        if !line.trim().is_empty() {
                            out.push(Graphic { kind: "text".into(), pts: vec![p(x + 2.0, y - font * (k as f64 + 1.0))], text: line.to_string(), size: font * 0.6 * SCALE });
                        }
                    }
                }
                37 => out.push(Graphic { kind: "line".into(), pts: vec![p(r.c("LOCATION.X"), r.c("LOCATION.Y")), p(r.c("CORNER.X"), r.c("CORNER.Y"))], text: "bus".into(), ..Default::default() }),
                _ => {}
            }
        }
        // signal harnesses (Additional stream): drawn as lines
        for r in doc.add.iter().filter(|r| r.kind == 218) {
            let cnt = r.vertex_count(10_000);
            let pts: Vec<(f64, f64)> = (1..=cnt).map(|k| p(r.c(&format!("X{k}")), r.c(&format!("Y{k}")))).collect();
            if pts.len() >= 2 {
                out.push(Graphic { kind: "polyline".into(), pts, text: "harness".into(), ..Default::default() });
            }
        }
        for gr in out {
            self.ir.graphics.push((si, gr));
        }
    }

    fn add_component(&mut self, d: usize, si: usize, ci: usize) {
        let doc = &self.docs[d];
        let c = &doc.recs[ci];
        let part = c.i("CURRENTPARTID");
        let mode = c.i("DISPLAYMODE");
        let unit_count = (c.i("PARTCOUNT") - 1).max(1) as i32;
        let at = self.pt(d, c.c("LOCATION.X"), c.c("LOCATION.Y"));
        let mut pins = Vec::new();
        let mut lib_pins = Vec::new();
        let mut seen_lib = HashSet::new();
        let mut reference = String::new();
        let mut params: Vec<(String, String)> = Vec::new();
        let mut impls: Vec<usize> = Vec::new();
        for &k in doc.kids.get(&ci).map(|v| v.as_slice()).unwrap_or(&[]) {
            let r = &doc.recs[k];
            match r.kind {
                2 => {
                    if r.i("OWNERPARTDISPLAYMODE") != mode {
                        continue;
                    }
                    let owner_part = r.i("OWNERPARTID");
                    let conglom = r.i("PINCONGLOMERATE");
                    let number = r.s("DESIGNATOR").trim().to_string();
                    let hidden = conglom & 0x04 != 0;
                    let hidden_net = r.s("HIDDENNETNAME").trim().to_string();
                    let name = if hidden && !hidden_net.is_empty() { hidden_net.clone() } else { plain(r.s("NAME")) };
                    let etype = match r.i("ELECTRICAL") {
                        0 => "input",
                        1 => "bidirectional",
                        2 => "output",
                        3 => "open_collector",
                        5 => "tri_state",
                        6 => "open_emitter",
                        7 => "power_in",
                        _ => "passive",
                    };
                    // a hidden pin joins the net it names (Altium: hidden pins are global)
                    let etype = if hidden && !hidden_net.is_empty() {
                        "power_in"
                    } else if hidden {
                        "passive"
                    } else {
                        etype
                    };
                    if seen_lib.insert((number.clone(), owner_part)) {
                        lib_pins.push(LibPin { number: number.clone(), name: name.clone(), unit: owner_part.max(0) as i32, etype: etype.into() });
                    }
                    if owner_part > 0 && owner_part != part {
                        continue;
                    }
                    // a hidden pin without a net name connects nothing
                    if hidden && hidden_net.is_empty() {
                        continue;
                    }
                    let (lx, ly) = (r.c("LOCATION.X"), r.c("LOCATION.Y"));
                    let len = r.c("PINLENGTH");
                    // the pin runs from the body (LOCATION) outward; its free end is the connection point
                    let (dx, dy, side) = match conglom & 3 {
                        0 => (1.0, 0.0, 'r'),
                        1 => (0.0, 1.0, 't'),
                        2 => (-1.0, 0.0, 'l'),
                        _ => (0.0, -1.0, 'b'),
                    };
                    let hot = self.pt(d, lx + dx * len, ly + dy * len);
                    pins.push(SymPin { number, name, etype: etype.into(), at: hot, hidden, side });
                }
                34 => reference = plain(r.s("TEXT")),
                41 => {
                    let n = r.s("NAME").trim().to_string();
                    if !n.is_empty() {
                        params.push((n, r.s("TEXT").to_string()));
                    }
                }
                44 => impls.extend(doc.kids_of(k, 45)),
                _ => {}
            }
        }
        // parameters: `=Name` refers to another parameter of the same part
        let lookup: HashMap<String, String> = params.iter().map(|(k, v)| (k.to_ascii_uppercase(), v.clone())).collect();
        let resolve = |v: &str| -> String {
            let mut v = v.to_string();
            for _ in 0..4 {
                match v.strip_prefix('=') {
                    Some(n) => match lookup.get(&n.trim().to_ascii_uppercase()) {
                        Some(x) => v = x.clone(),
                        None => return String::new(),
                    },
                    None => break,
                }
            }
            if v == "*" {
                String::new()
            } else {
                v
            }
        };
        let mut fields: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in &params {
            let v = resolve(v);
            // a parameter whose text is its own name (`Value` = "Value") is an empty library placeholder
            if !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case(k) {
                fields.insert(k.clone(), v.trim().to_string());
            }
        }
        let libref = c.s("LIBREFERENCE").trim().to_string();
        let desc = c.s("COMPONENTDESCRIPTION").trim().to_string();
        if !desc.is_empty() {
            fields.entry("Description".into()).or_insert(desc.clone());
        }
        fields.insert("Altium.LibReference".into(), libref.clone());
        for (k, key) in [("SOURCELIBRARYNAME", "Altium.Library"), ("DESIGNITEMID", "Altium.DesignItemId")] {
            let v = c.s(k).trim();
            if !v.is_empty() && v != "*" {
                fields.insert(key.into(), v.to_string());
            }
        }
        // models: the current footprint, and a simulation model with its pin map
        let mut footprint = String::new();
        let mut sim: Option<(usize, String)> = None;
        for &m in &impls {
            let r = &doc.recs[m];
            let ty = r.s("MODELTYPE").to_ascii_uppercase();
            let name = r.s("MODELNAME").trim().to_string();
            if ty == "PCBLIB" && (footprint.is_empty() || r.b("ISCURRENT")) {
                footprint = name.clone();
            }
            if ty == "SIM" && (r.b("ISCURRENT") || sim.is_none()) {
                sim = Some((m, name));
            }
        }
        if let Some((m, name)) = sim {
            self.sim_fields(d, m, &name, &mut fields);
        }
        let doc = &self.docs[d];
        let c = &doc.recs[ci];
        if !footprint.is_empty() {
            fields.insert("Footprint".into(), footprint.clone());
        }
        let value = fields.get("Value").cloned().filter(|v| !v.is_empty()).or_else(|| fields.get("Comment").cloned()).unwrap_or_default();
        // a vault part's library reference is a hash: the part number names it better
        let hashy = libref.len() >= 24 && libref.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-');
        let lib_name = if hashy || libref.is_empty() { fields.get("Manufacturer Part Number").or(fields.get("Part Number")).or(fields.get("Comment")).cloned().unwrap_or_else(|| libref.clone()) } else { libref.clone() };
        let kind = c.i("COMPONENTKIND");
        let lib_id = if kind == 3 || kind == 4 { format!("NetTie:{lib_name}") } else { format!("Altium:{lib_name}") };
        if reference.is_empty() || reference.ends_with('?') {
            reference = format!("{}{}", if reference.is_empty() { "U?".to_string() } else { reference }, ci);
        }
        let sym = Sym {
            sheet: si,
            reference,
            unit: part.max(1) as i32,
            unit_count,
            lib_id,
            value,
            footprint,
            description: desc,
            keywords: String::new(),
            fields,
            at,
            rot: 90 * c.i("ORIENTATION").rem_euclid(4) as i32,
            mirror_x: false,
            mirror_y: c.b("ISMIRRORED"),
            pins,
            lib_pins,
            power: None,
            in_sim: kind != 1 && kind != 2,
            dnp: false,
            src_id: c.s("UNIQUEID").to_string(),
        };
        self.ir.syms.push(sym);
    }

    /// The simulation model of a part as the fields the matcher reads: `Spice Prefix`, `Sim.Name` (a named model),
    /// `Sim.Pins` (schematic pin = model pin role, from the model's pin map and its netlist template).
    fn sim_fields(&self, d: usize, m: usize, model: &str, fields: &mut BTreeMap<String, String>) {
        let doc = &self.docs[d];
        fields.insert("Altium.SimModel".into(), model.to_string());
        // model parameters (Spice Prefix, Netlist template, Kind, SubKind, and values)
        let mut mp: BTreeMap<String, String> = BTreeMap::new();
        for k48 in doc.kids_of(m, 48) {
            for k in doc.kids_of(k48, 41) {
                let r = &doc.recs[k];
                let t = r.s("TEXT").trim();
                if !t.is_empty() {
                    mp.insert(r.s("NAME").trim().to_string(), t.to_string());
                }
            }
        }
        // pin map: schematic pin -> model pin number
        let mut map: Vec<(String, String)> = Vec::new();
        for k46 in doc.kids_of(m, 46) {
            for k in doc.kids_of(k46, 47) {
                let r = &doc.recs[k];
                let (a, b) = (r.s("DESINTF").trim(), r.s("DESIMP0").trim());
                if !a.is_empty() && !b.is_empty() && b != "null" {
                    map.push((a.to_string(), b.to_string()));
                }
            }
        }
        for (k, v) in &mp {
            if k.eq_ignore_ascii_case("Netlist") {
                fields.insert("Altium.SimNetlist".into(), v.clone());
            } else if k.eq_ignore_ascii_case("Kind") || k.eq_ignore_ascii_case("SubKind") {
                fields.insert(format!("Altium.Sim{k}"), v.clone());
            } else if !k.eq_ignore_ascii_case("Spice Prefix") {
                fields.entry(format!("Altium.SimParam.{k}")).or_insert(v.clone());
            }
        }
        let prefix = mp.get("Spice Prefix").map(|p| p.trim().to_ascii_uppercase()).unwrap_or_default();
        let tmpl = mp.get("Netlist").cloned().unwrap_or_default();
        // node order of the netlist template: "@DESIGNATOR %1 %2 %3 %3 @MODEL" -> model pins 1 2 3 3
        let one_line = !tmpl.contains("\\n") && !tmpl.contains('\n');
        let nodes: Vec<String> = tmpl.split_whitespace().skip_while(|t| t.starts_with('@')).take_while(|t| t.starts_with('%')).map(|t| t.trim_start_matches('%').to_string()).collect();
        let roles: &[&str] = match prefix.as_str() {
            "R" | "C" | "L" => &["+", "-"],
            "D" => &["A", "K"],
            "Q" => &["C", "B", "E"],
            "M" | "J" => &["D", "G", "S"],
            _ => &[],
        };
        if prefix.is_empty() || !one_line || (!roles.is_empty() && nodes.len() < roles.len()) {
            // a model made of several elements (a potentiometer is two resistors): the part rules decide
            if !prefix.is_empty() {
                fields.insert("Altium.SpicePrefix".into(), prefix);
            }
            return;
        }
        fields.insert("Spice Prefix".into(), prefix.clone());
        if !generic_model(model) && !model.is_empty() && !matches!(prefix.as_str(), "R" | "C" | "L") {
            fields.insert("Sim.Name".into(), model.to_string());
        }
        // schematic pin for model pin k: the map, else the pin with that designator
        let sch_for = |k: &str| -> Option<String> {
            if map.is_empty() {
                return Some(k.to_string());
            }
            map.iter().find(|(_, mp)| mp == k).map(|(s, _)| s.clone())
        };
        let mut pairs: Vec<String> = Vec::new();
        if roles.is_empty() {
            for (pos, k) in nodes.iter().enumerate() {
                if let Some(s) = sch_for(k) {
                    pairs.push(format!("{s}={}", pos + 1));
                }
            }
        } else {
            for (role, k) in roles.iter().zip(nodes.iter()) {
                if let Some(s) = sch_for(k) {
                    pairs.push(format!("{s}={role}"));
                }
            }
        }
        if !pairs.is_empty() && (roles.is_empty() || pairs.len() == roles.len()) {
            fields.insert("Sim.Pins".into(), pairs.join(" "));
        }
        if prefix == "X" {
            fields.insert("Sim.Device".into(), "SUBCKT".into());
        }
    }
}

fn on_seg(p: Pt, a: Pt, b: Pt) -> bool {
    let cross = (b.0 - a.0) as i128 * (p.1 - a.1) as i128 - (b.1 - a.1) as i128 * (p.0 - a.0) as i128;
    cross == 0 && p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
}

/// Read an Altium schematic (`.SchDoc`, binary or ASCII) or project (`.PrjPcb`). Sheets a sheet symbol opens, and
/// the documents a project lists, are read through `files` (same folder). See docs/IMPORT.md for the geometry and
/// the net rules.
pub fn read(name: &str, bytes: &[u8], files: &dyn Files) -> Result<Ir, Vec<Diag>> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
    let stem = base.rsplit_once('.').map(|x| x.0).unwrap_or(&base).to_string();
    let mut r = Reader {
        files,
        docs: Vec::new(),
        by_name: HashMap::new(),
        ir: Ir { format: "altium".into(), file: name.to_string(), iu_per_mm: IU_PER_MM, iu_per_grid: IU_PER_GRID, ..Default::default() },
        scope: Scope::Hierarchical,
        stack: Vec::new(),
        sheet_doc: Vec::new(),
        top: HashSet::new(),
        harness_warned: HashSet::new(),
        pwr: 0,
    };
    let is_project = base.to_ascii_lowercase().ends_with(".prjpcb") || (!is_schdoc(bytes) && is_prjpcb(bytes));
    let mut project_docs: Vec<usize> = Vec::new();
    let mut mode: Option<i64> = None;
    if is_project {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let (paths, m) = parse_prjpcb(&text);
        mode = m;
        if paths.is_empty() {
            return Err(vec![Diag::error(codes::E_IMPORT_FORMAT, format!("{name}: the project lists no schematic documents (.SchDoc)."), "Add the schematic sheets to the project in Altium, or import a .SchDoc directly.")]);
        }
        for p in &paths {
            let k = base_lower(p);
            if r.by_name.contains_key(&k) {
                continue;
            }
            match files.read(p) {
                Some(b) => match Doc::load(p, &b) {
                    Ok(d) => {
                        r.docs.push(d);
                        let i = r.docs.len() - 1;
                        r.by_name.insert(k, i);
                        project_docs.push(i);
                    }
                    Err(e) => r.ir.notes.push(Diag::warning(codes::E_IMPORT_PARSE, format!("{p} (in {base}) could not be read: {e}."), "Open and save the sheet in Altium Designer, then import again.")),
                },
                None => r.ir.notes.push(Diag::warning(codes::E_IMPORT_MISSING, format!("{p}, a sheet of {base}, was not found next to the project file."), "Import the project folder or a .zip of it so every sheet is available.")),
            }
        }
        if project_docs.is_empty() {
            return Err(vec![Diag::error(codes::E_IMPORT_MISSING, format!("{name}: none of its {} schematic sheets was found next to the project file.", paths.len()), "Import the project folder as a .zip, or keep the .SchDoc files next to the .PrjPcb.")]);
        }
    } else {
        let d = Doc::load(name, bytes).map_err(|e| vec![Diag::error(codes::E_IMPORT_FORMAT, format!("{name} could not be read as an Altium schematic: {e}."), "Open the schematic in Altium Designer and save it (binary .SchDoc), then import again.")])?;
        r.docs.push(d);
        r.by_name.insert(base.to_ascii_lowercase(), 0);
        project_docs.push(0);
    }
    read_project(&mut r, &project_docs, mode, is_project, name, &stem)?;
    Ok(r.ir)
}

/// Several schematics without a project file (a .zip of a folder): every sheet, as a project would list them.
pub fn read_sheets(name: &str, sheets: &[(String, Vec<u8>)], files: &dyn Files) -> Result<Ir, Vec<Diag>> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
    let stem = base.rsplit_once('.').map(|x| x.0).unwrap_or(&base).to_string();
    let mut r = Reader {
        files,
        docs: Vec::new(),
        by_name: HashMap::new(),
        ir: Ir { format: "altium".into(), file: name.to_string(), iu_per_mm: IU_PER_MM, iu_per_grid: IU_PER_GRID, ..Default::default() },
        scope: Scope::Hierarchical,
        stack: Vec::new(),
        sheet_doc: Vec::new(),
        top: HashSet::new(),
        harness_warned: HashSet::new(),
        pwr: 0,
    };
    let mut project_docs = Vec::new();
    for (p, b) in sheets {
        match Doc::load(p, b) {
            Ok(d) => {
                r.docs.push(d);
                let i = r.docs.len() - 1;
                r.by_name.insert(base_lower(p), i);
                project_docs.push(i);
            }
            Err(e) => r.ir.notes.push(Diag::warning(codes::E_IMPORT_PARSE, format!("{p} (in {base}) could not be read: {e}."), "Open and save the sheet in Altium Designer, then import again.")),
        }
    }
    if project_docs.is_empty() {
        return Err(vec![Diag::error(codes::E_IMPORT_FORMAT, format!("{name}: no Altium schematic in it could be read."), "Export the schematic again from Altium Designer.")]);
    }
    read_project(&mut r, &project_docs, None, project_docs.len() > 1, name, &stem)?;
    Ok(r.ir)
}

fn read_project(r: &mut Reader, project_docs: &[usize], mode: Option<i64>, is_project: bool, name: &str, stem: &str) -> Result<(), Vec<Diag>> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
    // top sheets: the project's documents no sheet symbol opens
    let mut referenced: HashSet<String> = HashSet::new();
    for &d in project_docs {
        for (_, _, f) in r.docs[d].sheet_symbols() {
            referenced.insert(base_lower(&f));
        }
    }
    let tops: Vec<usize> = project_docs.iter().copied().filter(|&d| !referenced.contains(&base_lower(&r.docs[d].file))).collect();
    let tops = if tops.is_empty() { vec![project_docs[0]] } else { tops };
    // net identifier scope; Automatic: hierarchical with sheet entries on a top sheet, flat with ports, else global
    let has_entries = tops.iter().any(|&d| r.docs[d].recs.iter().any(|x| x.kind == 16));
    let has_ports = r.docs.iter().any(|d| d.recs.iter().any(|x| x.kind == 18));
    let auto = if has_entries {
        Scope::Hierarchical
    } else if has_ports {
        Scope::Flat
    } else {
        Scope::Global
    };
    r.scope = match mode {
        Some(1) => Scope::Flat,
        Some(2) => Scope::Hierarchical,
        Some(3) => Scope::Global,
        Some(4) => Scope::Strict,
        _ => auto,
    };
    r.ir.meta.insert("altium_scope".into(), r.scope.name().into());
    if is_project && project_docs.len() > 1 {
        r.ir.notes.push(Diag::warning(codes::W_NET, format!("{base}: {} sheets, net identifier scope {}.", project_docs.len(), r.scope.name()), "If nets join differently in Altium, check Project Options > Options > Net Identifier Scope."));
    }
    if tops.len() == 1 {
        let d = tops[0];
        let nm = if is_project { stem.to_string() } else { base_lower(&r.docs[d].file).trim_end_matches(".schdoc").to_string() };
        r.top.insert(0);
        r.add_sheet(d, None, "/".into(), nm);
    } else {
        // several top sheets (a flat project): an overview page with one box per sheet
        r.ir.sheets.push(SheetInst { path: "/".into(), file: name.to_string(), name: stem.to_string(), parent: None, bbox: None });
        r.sheet_doc.push(None);
        let mut x = 0i64;
        for &d in &tops {
            let file = r.docs[d].file.clone();
            let fbase = file.rsplit(['/', '\\']).next().unwrap_or(&file).to_string();
            let nm = fbase.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or(fbase.clone());
            let si = r.ir.sheets.len();
            r.top.insert(si);
            let child = r.add_sheet(d, Some(0), format!("/{nm}/"), nm.clone());
            let w = (12 + nm.chars().count() as i64) * IU_PER_GRID;
            r.ir.sheet_boxes.push(SheetBox { sheet: 0, child, at: (x, 0), size: (w, 6 * IU_PER_GRID), name: nm });
            x += w + 4 * IU_PER_GRID;
        }
    }
    // a sheet used more than once: its parts get the instance name, as Altium's channel designators do
    let mut uses: HashMap<usize, usize> = HashMap::new();
    for d in r.sheet_doc.iter().flatten() {
        *uses.entry(*d).or_insert(0) += 1;
    }
    let sheet_doc = r.sheet_doc.clone();
    let names: Vec<String> = r.ir.sheets.iter().map(|s| s.name.clone()).collect();
    for s in r.ir.syms.iter_mut() {
        if let Some(Some(d)) = sheet_doc.get(s.sheet) {
            if uses.get(d).copied().unwrap_or(0) > 1 && s.power.is_none() {
                s.reference = format!("{}_{}", s.reference, names[s.sheet].replace([' ', '/'], "_"));
            }
        }
    }
    r.ir.title = r.docs.get(tops[0]).and_then(|d| d.params.get("TITLE").cloned()).unwrap_or_else(|| stem.to_string());
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::MemFiles;

    /// A binary `.SchDoc` made of the given property records (written by hand, Altium units).
    pub fn schdoc(recs: &[String]) -> Vec<u8> {
        let mut stream = Vec::new();
        let mut put = |t: &str| {
            let mut b = t.as_bytes().to_vec();
            b.push(0);
            stream.extend_from_slice(&(b.len() as u32).to_le_bytes());
            stream.extend_from_slice(&b);
        };
        put("|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|WEIGHT=1");
        for r in recs {
            put(r);
        }
        crate::cfb::tests::build(&[("FileHeader", stream)])
    }

    /// The same records as Altium's ASCII schematic.
    fn ascii(recs: &[String]) -> Vec<u8> {
        let mut s = String::from("|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0|WEIGHT=1\r\n");
        for r in recs {
            s.push_str(r);
            s.push_str("\r\n");
        }
        s.into_bytes()
    }

    pub fn sheet() -> String {
        "|RECORD=31|SHEETSTYLE=0|FONTIDCOUNT=1|SIZE1=10".into()
    }
    pub fn comp(lib: &str, x: i64, y: i64, part: i64, parts: i64) -> String {
        format!("|RECORD=1|LIBREFERENCE={lib}|CURRENTPARTID={part}|PARTCOUNT={}|LOCATION.X={x}|LOCATION.Y={y}|OWNERPARTID=-1", parts + 1)
    }
    /// A pin whose free end (the connection point) is at (hx, hy); `dir` 0 right, 1 up, 2 left, 3 down from the body.
    pub fn pin(owner: usize, part: i64, num: &str, name: &str, hx: i64, hy: i64, dir: i64, extra: &str) -> String {
        let len = 10;
        let (lx, ly) = match dir {
            0 => (hx - len, hy),
            1 => (hx, hy - len),
            2 => (hx + len, hy),
            _ => (hx, hy + len),
        };
        format!("|RECORD=2|OWNERINDEX={owner}|OWNERPARTID={part}|DESIGNATOR={num}|NAME={name}|ELECTRICAL=4|PINCONGLOMERATE={}|PINLENGTH={len}|LOCATION.X={lx}|LOCATION.Y={ly}{extra}", 32 + 24 + dir)
    }
    pub fn desig(owner: usize, t: &str) -> String {
        format!("|RECORD=34|OWNERINDEX={owner}|NAME=Designator|TEXT={t}")
    }
    pub fn param(owner: usize, n: &str, t: &str) -> String {
        format!("|RECORD=41|OWNERINDEX={owner}|NAME={n}|TEXT={t}")
    }
    pub fn wire(pts: &[(i64, i64)]) -> String {
        let mut s = format!("|RECORD=27|LOCATIONCOUNT={}", pts.len());
        for (k, (x, y)) in pts.iter().enumerate() {
            s.push_str(&format!("|X{}={x}|Y{}={y}", k + 1, k + 1));
        }
        s
    }
    pub fn power(t: &str, x: i64, y: i64, style: i64) -> String {
        format!("|RECORD=17|STYLE={style}|TEXT={t}|LOCATION.X={x}|LOCATION.Y={y}")
    }
    pub fn label(t: &str, x: i64, y: i64) -> String {
        format!("|RECORD=25|TEXT={t}|LOCATION.X={x}|LOCATION.Y={y}")
    }
    pub fn port(t: &str, x: i64, y: i64, w: i64, style: i64) -> String {
        format!("|RECORD=18|NAME={t}|LOCATION.X={x}|LOCATION.Y={y}|WIDTH={w}|STYLE={style}|IOTYPE=3")
    }

    /// Divider R1 (+10V to OUT) / R2 (OUT to GND), C1 from OUT to GND joined at a T, a test point on a wire that only
    /// crosses OUT's wire (no junction: not connected), and part 2 of a dual op-amp with hidden supply pins.
    pub fn divider() -> Vec<String> {
        let mut r = vec![sheet()]; // 0
        r.push(power("+10V", 100, 500, 2)); // 1
        r.push(comp("Res2", 100, 470, 1, 1)); // 2
        r.push(pin(2, 1, "1", "1", 100, 500, 1, "")); // 3
        r.push(pin(2, 1, "2", "2", 100, 440, 3, "")); // 4
        r.push(desig(2, "R1")); // 5
        r.push(param(2, "Comment", "10k")); // 6
        r.push(wire(&[(100, 440), (100, 400)])); // 7
        r.push(label("OUT", 100, 420)); // 8: on the wire's interior
        r.push(comp("Res2", 100, 370, 1, 1)); // 9
        r.push(pin(9, 1, "1", "1", 100, 400, 1, "")); // 10
        r.push(pin(9, 1, "2", "2", 100, 340, 3, "")); // 11
        r.push(desig(9, "R2")); // 12
        r.push(param(9, "Value", "10k")); // 13
        r.push(param(9, "Comment", "=Value")); // 14
        r.push(power("GND", 100, 340, 4)); // 15
        r.push(wire(&[(100, 420), (200, 420)])); // 16: ends on the OUT wire's interior (a T)
        r.push(comp("Cap", 200, 390, 1, 1)); // 17
        r.push(pin(17, 1, "1", "1", 200, 420, 1, "")); // 18
        r.push(pin(17, 1, "2", "2", 200, 360, 3, "")); // 19
        r.push(desig(17, "C1")); // 20
        r.push(param(17, "Comment", "100nF")); // 21
        r.push(power("GND", 200, 360, 4)); // 22
        r.push(wire(&[(50, 430), (150, 430)])); // 23: crosses the OUT wire at (100, 430), no junction
        r.push(comp("TestPoint", 50, 430, 1, 1)); // 24
        r.push(pin(24, 1, "1", "TP", 50, 430, 0, "")); // 25
        r.push(desig(24, "TP1")); // 26
        // part B of a dual op-amp: pins 5 6 7 belong to part 2, 1 2 3 to part 1, hidden supply pins to all parts
        r.push(comp("LM358", 400, 400, 2, 2)); // 27
        r.push(pin(27, 1, "3", "+IN", 380, 410, 2, "")); // 28
        r.push(pin(27, 1, "2", "-IN", 380, 390, 2, "")); // 29
        r.push(pin(27, 1, "1", "OUT", 420, 400, 0, "")); // 30
        r.push(pin(27, 2, "5", "+IN", 380, 410, 2, "")); // 31
        r.push(pin(27, 2, "6", "-IN", 380, 390, 2, "")); // 32
        r.push(pin(27, 2, "7", "OUT", 420, 400, 0, "")); // 33
        r.push(format!("{}|HIDDENNETNAME=+10V", pin(27, 0, "8", "V+", 400, 430, 1, "").replace("PINCONGLOMERATE=57", "PINCONGLOMERATE=61"))); // 34
        r.push(format!("{}|HIDDENNETNAME=GND", pin(27, 0, "4", "V-", 400, 370, 3, "").replace("PINCONGLOMERATE=59", "PINCONGLOMERATE=63"))); // 35
        r.push(desig(27, "U1")); // 36
        r
    }

    fn net_of(ir: &Ir, nl: &crate::netlist::Netlist, r: &str, pin: &str) -> usize {
        for (si, s) in ir.syms.iter().enumerate() {
            if s.reference == r {
                if let Some(pi) = s.pins.iter().position(|p| p.number == pin) {
                    return nl.pin_net[si][pi];
                }
            }
        }
        panic!("{r}.{pin} not found in {:?}", ir.syms.iter().map(|s| (s.reference.clone(), s.pins.iter().map(|p| p.number.clone()).collect::<Vec<_>>())).collect::<Vec<_>>());
    }

    #[test]
    fn records_props_and_text() {
        let m = parse_props(b"|RECORD=41|NAME=Comment|TEXT=4\xb5F|%UTF8%TEXT=4\xc2\xb5F|a=b=c");
        assert_eq!(m["RECORD"], "41");
        assert_eq!(m["TEXT"], "4\u{b5}F");
        assert_eq!(m["A"], "b=c");
        assert_eq!(cp1252(b"\x80\x96"), "\u{20ac}\u{2013}");
        assert!(records(&[5, 0, 0, 0, b'|']).is_err());
    }

    #[test]
    fn divider_geometry_and_nets() {
        for bytes in [schdoc(&divider()), ascii(&divider())] {
            let ir = read("divider.SchDoc", &bytes, &MemFiles::default()).unwrap();
            let nl = crate::netlist::build(&ir);
            let n = |r, p| net_of(&ir, &nl, r, p);
            assert_eq!(n("R1", "2"), n("R2", "1"));
            assert_eq!(n("R1", "2"), n("C1", "1"), "the T joins C1");
            assert_eq!(n("R2", "2"), n("C1", "2"), "GND power ports are one net");
            assert_ne!(n("R1", "1"), n("R1", "2"));
            assert_ne!(n("TP1", "1"), n("R1", "2"), "crossing wires without a junction stay apart");
            assert_eq!(nl.nets[n("R1", "2")].name, "OUT");
            // the dual op-amp: part 2 only, plus its hidden supply pins on their nets
            let u1 = ir.syms.iter().find(|s| s.reference == "U1").unwrap();
            assert_eq!(u1.unit, 2);
            assert_eq!(u1.unit_count, 2);
            let mut nums: Vec<&str> = u1.pins.iter().map(|p| p.number.as_str()).collect();
            nums.sort();
            assert_eq!(nums, ["4", "5", "6", "7", "8"]);
            assert_eq!(n("U1", "8"), n("R1", "1"), "hidden pin 8 joins +10V");
            assert_eq!(n("U1", "4"), n("R2", "2"), "hidden pin 4 joins GND");
            // values: Comment, and Comment = "=Value"
            assert_eq!(ir.syms.iter().find(|s| s.reference == "R1").unwrap().value, "10k");
            assert_eq!(ir.syms.iter().find(|s| s.reference == "R2").unwrap().value, "10k");
            // y is flipped against the A4 page (760 units high): R1's top pin at y 500 lands at 260 units down
            let r1 = ir.syms.iter().find(|s| s.reference == "R1").unwrap();
            assert_eq!(r1.pins[0].at, (100 * 100, 260 * 100));
            assert_eq!(r1.pins[0].side, 't');
        }
    }

    #[test]
    fn divider_imports_and_matches_through_the_pipeline() {
        let r = crate::import("divider.SchDoc", &schdoc(&divider()), &MemFiles::default(), &crate::Options::default()).unwrap();
        assert!(r.diags.iter().all(|d| !d.is_error()), "{:?}", r.diags.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
        let m = r.report["matched"].as_array().unwrap();
        let ty = |id: &str| m.iter().find(|x| x["ref"] == id).map(|x| x["type"].as_str().unwrap_or("").to_string()).unwrap_or_default();
        assert_eq!(ty("R1"), "res");
        assert_eq!(ty("C1"), "cap");
        assert_eq!(r.report["nets"]["merged"], 0);
        assert_eq!(r.doc["import"]["format"], "altium");
    }

    /// Top sheet: R1 from +10V to a sheet entry OUT of the sheet symbol "Load"; Load.SchDoc: port OUT (its right end on
    /// a wire) to R2, R2 to GND.
    pub fn hierarchy() -> (Vec<String>, Vec<String>) {
        let mut top = vec![sheet()]; // 0
        top.push("|RECORD=15|LOCATION.X=100|LOCATION.Y=500|XSIZE=100|YSIZE=60".into()); // 1
        top.push("|RECORD=32|OWNERINDEX=1|TEXT=Load".into()); // 2
        top.push("|RECORD=33|OWNERINDEX=1|TEXT=Load.SchDoc".into()); // 3
        top.push("|RECORD=16|OWNERINDEX=1|NAME=OUT|SIDE=0|DISTANCEFROMTOP=2".into()); // 4: at (100, 480)
        top.push(power("+10V", 20, 480, 2)); // 5
        top.push(comp("Res2", 40, 480, 1, 1)); // 6
        top.push(pin(6, 1, "1", "1", 20, 480, 2, "")); // 7
        top.push(pin(6, 1, "2", "2", 60, 480, 0, "")); // 8
        top.push(desig(6, "R1")); // 9
        top.push(param(6, "Comment", "10k")); // 10
        top.push(wire(&[(60, 480), (100, 480)])); // 11
        let mut load = vec![sheet()]; // 0
        load.push(port("OUT", 100, 500, 50, 3)); // 1: ends (100, 500) and (150, 500)
        load.push(wire(&[(150, 500), (200, 500)])); // 2
        load.push(comp("Res2", 200, 470, 1, 1)); // 3
        load.push(pin(3, 1, "1", "1", 200, 500, 1, "")); // 4
        load.push(pin(3, 1, "2", "2", 200, 440, 3, "")); // 5
        load.push(desig(3, "R2")); // 6
        load.push(param(3, "Comment", "10k")); // 7
        load.push(power("GND", 200, 440, 4)); // 8
        load.push(label("OUT", 200, 500)); // 9: a net label of the same name on the port's sheet
        (top, load)
    }

    #[test]
    fn hierarchy_joins_entries_to_ports() {
        let (top, load) = hierarchy();
        let mut files = MemFiles::default();
        files.insert("Load.SchDoc", schdoc(&load));
        let ir = read("Top.SchDoc", &schdoc(&top), &files).unwrap();
        assert_eq!(ir.sheets.len(), 2);
        assert_eq!(ir.sheets[1].parent, Some(0));
        let nl = crate::netlist::build(&ir);
        assert_eq!(net_of(&ir, &nl, "R1", "2"), net_of(&ir, &nl, "R2", "1"));
        assert_ne!(net_of(&ir, &nl, "R1", "1"), net_of(&ir, &nl, "R2", "1"));
        // only the port end that touches the circuit carries the label
        let ports: Vec<&Label> = ir.labels.iter().filter(|l| l.sheet == 1 && l.kind == LabelKind::Hier).collect();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].at, (150 * 100, (760 - 500) * 100));
        // missing child: a warning and the box drawn
        let ir2 = read("Top.SchDoc", &schdoc(&top), &MemFiles::default()).unwrap();
        assert_eq!(ir2.sheets.len(), 1);
        assert!(ir2.notes.iter().any(|d| d.code == codes::E_IMPORT_MISSING));
    }

    #[test]
    fn project_scopes() {
        // two sheets, no sheet symbols: ports join across sheets (flat), net labels stay on their sheet
        let sheet_with = |extra: Vec<String>, tp: &str| -> Vec<u8> {
            let mut r = vec![sheet()];
            r.push(comp("TestPoint", 100, 100, 1, 1)); // 1
            r.push(pin(1, 1, "1", "1", 100, 100, 0, "")); // 2
            r.push(desig(1, &format!("{tp}A"))); // 3
            r.push(comp("TestPoint", 300, 100, 1, 1)); // 4
            r.push(pin(4, 1, "1", "1", 300, 100, 0, "")); // 5
            r.push(desig(4, &format!("{tp}B"))); // 6
            r.extend(extra);
            schdoc(&r)
        };
        let a = sheet_with(vec![port("SIG", 100, 100, 50, 3), label("LOC", 300, 100)], "TP1");
        let b = sheet_with(vec![port("SIG", 100, 100, 50, 3), label("LOC", 300, 100)], "TP2");
        let mut files = MemFiles::default();
        files.insert("A.SchDoc", a);
        files.insert("B.SchDoc", b);
        let prj = |mode: &str| format!("[Design]\r\nHierarchyMode={mode}\r\n\r\n[Document1]\r\nDocumentPath=A.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=sub\\B.SchDoc\r\n");
        for (mode, sig_joined, loc_joined) in [("0", true, false), ("1", true, false), ("3", true, true)] {
            let ir = read("P.PrjPcb", prj(mode).as_bytes(), &files).unwrap();
            assert_eq!(ir.sheets.len(), 3, "an overview page and the two sheets");
            let nl = crate::netlist::build(&ir);
            assert_eq!(net_of(&ir, &nl, "TP1A", "1") == net_of(&ir, &nl, "TP2A", "1"), sig_joined, "mode {mode}");
            assert_eq!(net_of(&ir, &nl, "TP1B", "1") == net_of(&ir, &nl, "TP2B", "1"), loc_joined, "mode {mode}");
        }
        let (docs, mode) = parse_prjpcb(&prj("2"));
        assert_eq!(docs, ["A.SchDoc", "sub\\B.SchDoc"]);
        assert_eq!(mode, Some(2));
    }

    #[test]
    fn simulation_model_fields() {
        // a diode with an Altium SIM model whose pin map swaps the pins: schematic pin 2 is model pin 1 (anode)
        let mut r = vec![sheet()];
        r.push(comp("Diode", 100, 100, 1, 1)); // 1
        r.push(pin(1, 1, "1", "K", 100, 120, 1, "")); // 2
        r.push(pin(1, 1, "2", "A", 100, 80, 3, "")); // 3
        r.push(desig(1, "D1")); // 4
        r.push("|RECORD=44|OWNERINDEX=1".into()); // 5
        r.push("|RECORD=45|OWNERINDEX=5|MODELNAME=1N4148|MODELTYPE=SIM|ISCURRENT=T".into()); // 6
        r.push("|RECORD=46|OWNERINDEX=6".into()); // 7
        r.push("|RECORD=47|OWNERINDEX=7|DESINTF=2|DESIMPCOUNT=1|DESIMP0=1".into()); // 8
        r.push("|RECORD=47|OWNERINDEX=7|DESINTF=1|DESIMPCOUNT=1|DESIMP0=2".into()); // 9
        r.push("|RECORD=48|OWNERINDEX=6".into()); // 10
        r.push(param(10, "Spice Prefix", "D")); // 11
        r.push(param(10, "Netlist", "@DESIGNATOR %1 %2 @MODEL")); // 12
        r.push("|RECORD=45|OWNERINDEX=5|MODELNAME=SOD-123|MODELTYPE=PCBLIB|ISCURRENT=T".into()); // 13
        let ir = read("d.SchDoc", &schdoc(&r), &MemFiles::default()).unwrap();
        let d = &ir.syms[0];
        assert_eq!(d.fields["Spice Prefix"], "D");
        assert_eq!(d.fields["Sim.Name"], "1N4148");
        assert_eq!(d.fields["Sim.Pins"], "2=A 1=K");
        assert_eq!(d.footprint, "SOD-123");
    }

    #[test]
    fn hierarchy_imports_and_solves() {
        // +10V gets a 10 V supply (a rail nothing drives); R1 / R2 across the sheet entry: OUT = 5 V
        let (top, load) = hierarchy();
        let mut files = MemFiles::default();
        files.insert("Load.SchDoc", schdoc(&load));
        for flat in [false, true] {
            let r = crate::import("Top.SchDoc", &schdoc(&top), &files, &crate::Options { flat, ..crate::Options::default() }).unwrap();
            assert!(r.diags.iter().all(|d| !d.is_error()), "{:?}", r.diags.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
            let c = bs_engine::load(&r.doc.to_string()).unwrap_or_else(|d| panic!("{:?}", d.iter().map(|x| x.message.clone()).collect::<Vec<_>>()));
            let op = bs_engine::analysis::op(&c).unwrap_or_else(|d| panic!("{:?}", d.iter().map(|x| x.message.clone()).collect::<Vec<_>>()));
            let r1 = op.net_names.iter().position(|n| n == "+10V" || n.ends_with("/+10V") || n.ends_with(":+10V")).unwrap_or_else(|| panic!("{:?}", op.net_names));
            assert!((op.node_v[r1] - 10.0).abs() < 1e-6);
            // OUT: the net of R2's top pin, whatever the engine calls it
            let mid: Vec<f64> = op.node_v.iter().copied().filter(|v| (v - 5.0).abs() < 1e-3).collect();
            assert!(!mid.is_empty(), "no 5 V node in {:?} = {:?} (flat {flat})", op.net_names, op.node_v);
        }
    }

    #[test]
    fn damaged_files_are_errors_not_panics() {
        let good = schdoc(&divider());
        for cut in [0usize, 100, 600, good.len() / 2, good.len() - 7] {
            let _ = read("x.SchDoc", &good[..cut], &MemFiles::default());
        }
        let mut bad = good.clone();
        for k in (600..bad.len()).step_by(97) {
            bad[k] ^= 0x5A;
        }
        let _ = read("x.SchDoc", &bad, &MemFiles::default());
        assert!(read("x.SchDoc", b"hello", &MemFiles::default()).is_err());
        assert!(read("x.PrjPcb", b"[Design]\nHierarchyMode=0\n", &MemFiles::default()).is_err());
    }
}
