//! Multisim (NI Circuit Design Suite) `.ms11` .. `.ms14` design files.
//!
//! Container: the ASCII signature `MSMCompressedElectronicsWorkbenchXML` (or `CompressedElectronicsWorkbenchXML`),
//! a little-endian u64 total size, then blocks of { u32 uncompressed size, u32 compressed size, PKWARE DCL implode
//! data } of at most 900,000 uncompressed bytes each ([`crate::dcl`]). The payload is Electronics Workbench XML:
//! elements and attributes only, strings written `&ASC<text>` or `&UNI<text with _uc<n><n x 4 hex> escapes>`.
//!
//! The circuit is read from Multisim's own circuit model (`CiComponent`, `CiPort`, `CiNode`): every component carries
//! the SPICE template Multisim netlists it with (`r%p %t1 %t2 #1`, `q%p %tC %tB %tE %m`), its parameter values and
//! its model text. Templates are expanded exactly as Multisim's netlister does and read by the SPICE reader
//! ([`crate::spice`]), so values, models and node order are Multisim's own. Interactive parts (potentiometers,
//! variable R / C / L, interactive sources, switches, lamps, LEDs), meters and instruments (function generator,
//! oscilloscope) have their own mapping. The drawing keeps Multisim's placement: each part is centred where its
//! symbol was, turned to match the source pins, and wired by [`crate::layout`].
//!
//! Multisim 10 and older (`.ms10`, `.ms9`, `.msm`) keep the circuit in a binary MFC archive instead of the circuit
//! model; they are reported as not read.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Map};

use crate::dcl;
use crate::diag::{codes, Diag};
use crate::layout::{Circuit, Hint, NPart, Probe, Skipped};
use crate::spice;
use crate::Files;

pub const SIG_MS: &[u8] = b"MSMCompressedElectronicsWorkbenchXML";
pub const SIG_EW: &[u8] = b"CompressedElectronicsWorkbenchXML";

/// True when the bytes start with a Multisim container signature.
pub fn is_container(bytes: &[u8]) -> bool {
    bytes.starts_with(SIG_MS) || bytes.starts_with(SIG_EW)
}

/// Largest unpacked design accepted (the header states the size).
const MAX_XML: usize = 256 << 20;

/// Unpack the container into the XML text bytes.
pub fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let sig = if bytes.starts_with(SIG_MS) {
        SIG_MS.len()
    } else if bytes.starts_with(SIG_EW) {
        SIG_EW.len()
    } else {
        return Err("not a Multisim file (no Electronics Workbench signature)".into());
    };
    let u32_at = |i: usize| -> Result<usize, String> {
        bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| "the file ends inside a block header".to_string())
    };
    let total = u32_at(sig)?;
    // real designs are a few MB; a larger stated size is refused before anything is reserved
    if total > MAX_XML {
        return Err(format!("stated size {total} bytes is not plausible"));
    }
    let mut out = Vec::with_capacity(total.min(8 << 20));
    let mut i = sig + 8;
    while i < bytes.len() && out.len() < total {
        let (un, comp) = (u32_at(i)?, u32_at(i + 4)?);
        i += 8;
        if un > total - out.len() {
            return Err("a block is larger than the file says it holds".into());
        }
        let end = i.checked_add(comp).filter(|e| *e <= bytes.len()).ok_or("a block runs past the end of the file")?;
        let block = dcl::explode(&bytes[i..end], un)?;
        if block.len() != un {
            return Err(format!("a block gave {} bytes, its header says {un}", block.len()));
        }
        out.extend_from_slice(&block);
        i = end;
    }
    if out.len() != total {
        return Err(format!("the file gave {} bytes, its header says {total}", out.len()));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ XML

/// One element: tag, attributes (decoded), children.
#[derive(Debug, Default)]
pub struct El {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<usize>,
}

/// Electronics Workbench XML: elements and attributes only (text and comments are skipped).
pub struct Xml {
    pub els: Vec<El>,
}

impl Xml {
    pub fn parse(b: &[u8]) -> Result<Xml, String> {
        let s = String::from_utf8_lossy(b);
        let c = s.as_bytes();
        let mut els: Vec<El> = vec![El { tag: "#root".into(), ..Default::default() }];
        let mut stack: Vec<usize> = vec![0];
        let mut i = 0;
        while i < c.len() {
            if c[i] != b'<' {
                i += 1;
                continue;
            }
            if c[i..].starts_with(b"<?") {
                i = find(c, i, b"?>").ok_or("unterminated <?")? + 2;
                continue;
            }
            if c[i..].starts_with(b"<!--") {
                i = find(c, i, b"-->").ok_or("unterminated comment")? + 3;
                continue;
            }
            if c[i..].starts_with(b"<!") {
                i = find(c, i, b">").ok_or("unterminated <!")? + 1;
                continue;
            }
            if c[i..].starts_with(b"</") {
                let e = find(c, i, b">").ok_or("unterminated end tag")?;
                if stack.len() > 1 {
                    stack.pop();
                }
                i = e + 1;
                continue;
            }
            // start tag
            let mut j = i + 1;
            while j < c.len() && !c[j].is_ascii_whitespace() && c[j] != b'>' && c[j] != b'/' {
                j += 1;
            }
            let tag = s[i + 1..j].to_string();
            let mut attrs = Vec::new();
            loop {
                while j < c.len() && c[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= c.len() {
                    return Err("the file ends inside a tag".into());
                }
                if c[j] == b'>' || c[j] == b'/' {
                    break;
                }
                let k0 = j;
                while j < c.len() && c[j] != b'=' && !c[j].is_ascii_whitespace() && c[j] != b'>' {
                    j += 1;
                }
                let key = s[k0..j].to_string();
                while j < c.len() && c[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < c.len() && c[j] == b'=' {
                    j += 1;
                    while j < c.len() && c[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let q = *c.get(j).ok_or("the file ends inside an attribute")?;
                    if q != b'"' && q != b'\'' {
                        return Err(format!("attribute {key} without quotes"));
                    }
                    let v0 = j + 1;
                    let v1 = c[v0..].iter().position(|&x| x == q).map(|p| v0 + p).ok_or("unterminated attribute value")?;
                    attrs.push((key, entities(&s[v0..v1])));
                    j = v1 + 1;
                } else {
                    attrs.push((key, String::new()));
                }
            }
            let self_close = c[j] == b'/';
            let e = find(c, j, b">").ok_or("unterminated tag")?;
            let id = els.len();
            els.push(El { tag, attrs, kids: vec![] });
            let parent = *stack.last().unwrap();
            els[parent].kids.push(id);
            if !self_close {
                stack.push(id);
            }
            i = e + 1;
        }
        Ok(Xml { els })
    }
    pub fn attr(&self, e: usize, k: &str) -> Option<&str> {
        self.els[e].attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn kids(&self, e: usize) -> &[usize] {
        &self.els[e].kids
    }
    pub fn child(&self, e: usize, tag: &str) -> Option<usize> {
        self.els[e].kids.iter().copied().find(|&k| self.els[k].tag == tag)
    }
    /// All descendants with this tag (pre-order).
    pub fn find_all(&self, e: usize, tag: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut st: Vec<usize> = self.els[e].kids.iter().rev().copied().collect();
        while let Some(x) = st.pop() {
            if self.els[x].tag == tag {
                out.push(x);
            }
            st.extend(self.els[x].kids.iter().rev().copied());
        }
        out
    }
}

fn find(c: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    c[from..].windows(pat.len()).position(|w| w == pat).map(|p| from + p)
}

fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let Some(e) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..e];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if name.starts_with("#x") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// An Electronics Workbench string: `&ASC5V` -> `5V`, `&UNI1k_uc103a9` -> `1kΩ`.
pub fn ew(s: &str) -> String {
    if let Some(r) = s.strip_prefix("&ASC") {
        return r.to_string();
    }
    if let Some(r) = s.strip_prefix("&UNI") {
        let mut out = String::new();
        let mut rest = r;
        while let Some(p) = rest.find("_uc") {
            out.push_str(&rest[..p]);
            let t = &rest[p + 3..];
            let n = t.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
            // the hex run is ASCII: a byte index inside a multi-byte character is not an escape
            let hex = t.get(1..1 + 4 * n).unwrap_or("");
            if n == 0 || hex.len() != 4 * n || !hex.is_ascii() {
                out.push_str("_uc");
                rest = t;
                continue;
            }
            for k in 0..n {
                if let Some(ch) = u32::from_str_radix(&hex[4 * k..4 * k + 4], 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            rest = &t[1 + 4 * n..];
        }
        out.push_str(rest);
        return out;
    }
    s.to_string()
}

// ------------------------------------------------------------------------------------------------ the circuit model

/// A 2-D affine transform as Multisim writes it (row vector: x' = x M00 + y M10 + M20).
#[derive(Clone, Copy, Debug)]
struct Tf([f64; 6]);

impl Tf {
    fn of(x: &Xml, e: usize) -> Tf {
        let g = |k: &str, d: f64| x.attr(e, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
        Tf([g("Transformer-M00", 1.0), g("Transformer-M01", 0.0), g("Transformer-M10", 0.0), g("Transformer-M11", 1.0), g("Transformer-M20", 0.0), g("Transformer-M21", 0.0)])
    }
    /// self then other
    fn then(self, o: Tf) -> Tf {
        let (a, b) = (self.0, o.0);
        Tf([a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]])
    }
    fn ap(self, x: f64, y: f64) -> (f64, f64) {
        let m = self.0;
        (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
    }
}

#[derive(Debug, Default, Clone)]
struct Comp {
    refdes: String,
    template: String,
    params: Vec<String>,
    strings: Vec<String>,
    /// CiaCollString lists in order (the first holds group, family, ..., model text)
    colls: Vec<Vec<String>>,
    /// (port name, node name or "" when open)
    ports: Vec<(String, String)>,
    /// port name -> absolute connection point of the symbol pin
    pin_at: HashMap<String, (f64, f64)>,
    center: Option<(f64, f64)>,
}

impl Comp {
    fn c0(&self, k: usize) -> &str {
        self.colls.first().and_then(|c| c.get(k)).map(|s| s.as_str()).unwrap_or("")
    }
    fn group(&self) -> &str {
        self.c0(0)
    }
    fn family(&self) -> &str {
        self.c0(1)
    }
    fn model_text(&self) -> &str {
        self.c0(5)
    }
    fn node(&self, port: &str) -> Option<&str> {
        self.ports.iter().find(|(p, _)| p.eq_ignore_ascii_case(port)).map(|(_, n)| n.as_str())
    }
    /// The values an interactive part stored when it was saved (`225.000000;45.000000;`), None when it stored nothing.
    fn stored(&self) -> Option<Vec<f64>> {
        for c in self.colls.iter().skip(1) {
            for s in c {
                let t = s.trim();
                if t.contains(';') && t.split(';').filter(|x| !x.is_empty()).all(|x| x.trim().parse::<f64>().is_ok()) {
                    let v: Vec<f64> = t.split(';').filter(|x| !x.is_empty()).filter_map(|x| x.trim().parse().ok()).collect();
                    if v.iter().any(|x| *x != 0.0) {
                        return Some(v);
                    }
                    return None;
                }
            }
        }
        None
    }
    fn param(&self, k: usize) -> Option<f64> {
        self.params.get(k).and_then(|v| spice::num(v))
    }
}

/// Read a Multisim design into a circuit.
pub fn read(name: &str, bytes: &[u8], files: &dyn Files) -> Result<Circuit, Vec<Diag>> {
    let _ = files;
    let fail = |m: String, fix: &str| vec![Diag::error(codes::E_IMPORT_FORMAT, m, fix)];
    let xml_bytes = if is_container(bytes) { unpack(bytes).map_err(|e| fail(format!("{name}: this Multisim file could not be unpacked ({e})."), "Save it again in Multisim and import the new file."))? } else { bytes.to_vec() };
    let x = Xml::parse(&xml_bytes).map_err(|e| fail(format!("{name}: the Multisim XML could not be read ({e})."), "Save it again in Multisim and import the new file."))?;
    let root = x.find_all(0, "MSMElectronicsWorkbench").first().copied().or_else(|| x.find_all(0, "ElectronicsWorkbench").first().copied()).ok_or_else(|| fail(format!("{name} is not a Multisim design (no MSMElectronicsWorkbench element)."), "Pick a Multisim .ms11 to .ms14 file."))?;
    let schema: i32 = x.attr(root, "Schema").and_then(|s| s.parse().ok()).unwrap_or(0);
    let version = x.find_all(root, "creator").first().and_then(|&c| x.attr(c, "versionMajor").map(|s| s.to_string())).unwrap_or_default();
    // the circuit model: Item CiID -> element
    let mut by_ci: HashMap<String, usize> = HashMap::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (i, e) in x.els.iter().enumerate() {
        if e.tag != "Item" {
            continue;
        }
        let Some(&k) = e.kids.first() else { continue };
        if let Some(ci) = x.attr(i, "CiID") {
            if x.attr(i, "Class").is_some() {
                by_ci.insert(ci.to_string(), k);
            }
        } else if let Some(id) = x.attr(i, "ID") {
            if x.attr(i, "Class").is_some() {
                by_id.insert(id.to_string(), k);
            }
        }
    }
    let comps_el: Vec<usize> = by_ci.values().copied().filter(|&e| x.els[e].tag == "CiComponent").collect();
    if comps_el.is_empty() {
        let old = schema > 0 && schema < 60 || x.find_all(root, "Document").is_empty() && x.els.iter().any(|e| e.attrs.iter().any(|(k, _)| k == "Document"));
        return Err(fail(
            if old || schema > 0 && schema < 60 { format!("{name} is a Multisim 10 or older design (schema {schema}): it keeps the circuit in a binary archive this importer does not read.") } else { format!("{name} has no circuit in it (no Multisim components found).") },
            "Open it in Multisim 11 or newer and save it (or export a SPICE netlist with Transfer > Export netlist), then import that file.",
        ));
    }
    // symbol geometry: absolute pin points per port id, and the symbol centre
    let mut port_pt: HashMap<String, (f64, f64)> = HashMap::new();
    let mut sym_center: HashMap<String, (f64, f64)> = HashMap::new();
    for (&ref id, &e) in &by_id {
        if x.els[e].tag != "CIITSymbolComp" {
            continue;
        }
        let t = Tf::of(&x, e);
        for r in x.find_all(e, "CIITSymbolBorderRect") {
            let g = |k: &str| x.attr(r, k).and_then(|v| v.parse::<f64>().ok());
            if let (Some(a), Some(b), Some(c), Some(d)) = (g("pt0X"), g("pt0Y"), g("pt1X"), g("pt1Y")) {
                let rt = Tf::of(&x, r).then(t);
                let (p, q) = (rt.ap(a, b), rt.ap(c, d));
                sym_center.insert(id.clone(), ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0));
            }
            break;
        }
        for pin in x.find_all(e, "CIITPinSymbolComp") {
            let Some(port) = x.attr(pin, "PortID") else { continue };
            let pt = Tf::of(&x, pin).then(t);
            if let Some(&cn) = x.find_all(pin, "CIITPinConnectorComp").first() {
                let g = |k: &str| x.attr(cn, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
                let ct = Tf::of(&x, cn).then(pt);
                port_pt.insert(port.to_string(), ct.ap(g("ptCenterX"), g("ptCenterY")));
            }
        }
    }
    // components
    let mut comps: Vec<Comp> = Vec::new();
    let mut open_k = 0;
    for &e in &comps_el {
        let mut c = Comp { refdes: ew(x.attr(e, "LocalName").unwrap_or("")), ..Default::default() };
        if let Some(&a) = x.find_all(e, "CiaSpiceTmpltExprt").first() {
            c.template = ew(x.attr(a, "String").unwrap_or(""));
        }
        let attrs = x.child(e, "Attributes");
        if let Some(pl) = attrs.and_then(|a| x.kids(a).iter().find_map(|&it| x.child(it, "CiaParamList"))) {
            let list = |tag: &str| -> Vec<String> { x.child(pl, tag).map(|l| x.kids(l).iter().map(|&i| ew(x.attr(i, "Value").unwrap_or(""))).collect()).unwrap_or_default() };
            c.params = list("parameters");
            c.strings = list("strings");
        }
        if let Some(a) = attrs {
            for &it in x.kids(a) {
                if let Some(cs) = x.child(it, "CiaCollString") {
                    let v = x.child(cs, "strings").map(|l| x.kids(l).iter().map(|&i| ew(x.attr(i, "Value").unwrap_or(""))).collect()).unwrap_or_default();
                    c.colls.push(v);
                }
            }
        }
        if let Some(ps) = x.child(e, "Ports") {
            for &it in x.kids(ps) {
                let Some(pe) = x.attr(it, "CiID").and_then(|ci| by_ci.get(ci)).copied() else { continue };
                let pname = ew(x.attr(pe, "LocalName").unwrap_or(""));
                let node = x.child(pe, "Nodes").and_then(|ns| x.kids(ns).iter().find_map(|&n| x.attr(n, "CiID").and_then(|ci| by_ci.get(ci)).map(|&ne| ew(x.attr(ne, "LocalName").unwrap_or(""))))).unwrap_or_default();
                let node = if node.is_empty() {
                    open_k += 1;
                    format!("nc{open_k}")
                } else {
                    node
                };
                if let Some(pt) = x.attr(it, "CiID").and_then(|ci| port_pt.get(ci)) {
                    c.pin_at.insert(pname.clone(), *pt);
                }
                c.ports.push((pname, node));
            }
        }
        if let Some(sid) = x.attr(e, "SymCompID") {
            c.center = sym_center.get(sid).copied();
        }
        comps.push(c);
    }
    comps.sort_by(|a, b| natural(&a.refdes).cmp(&natural(&b.refdes)));
    // instruments' settings
    let mut inst: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    for n in x.find_all(root, "CSourceSymbolCollectNode") {
        let long = ew(x.attr(n, "CompLongName").unwrap_or(""));
        let r = long.split('#').next().unwrap_or("").to_string();
        let mut m = BTreeMap::new();
        for el in x.find_all(n, "Element") {
            let k = ew(x.attr(el, "Key").unwrap_or(""));
            if let Some(d) = x.child(el, "CDataElement") {
                m.insert(k, ew(x.attr(d, "Data").unwrap_or("")));
            }
        }
        inst.insert(r, m);
    }
    // Multisim's measurement probes: a BetterSPICE probe on the same net, and the reading Multisim saved with the file
    let mut readings: Vec<(String, String, String)> = Vec::new();
    for (_, &e) in &by_id {
        if x.els[e].tag != "CIITProbeComponent" {
            continue;
        }
        let Some(net) = x.attr(e, "NetName").map(ew).filter(|n| !n.is_empty()) else { continue };
        let label = format!("PR{}", x.attr(e, "UniqueID").unwrap_or("?"));
        let text = ew(x.attr(e, "InfoBoxText").unwrap_or("")).replace(char::from(13), "");
        readings.push((label, net, text));
    }
    readings.sort_by(|a, b| natural(&a.0).cmp(&natural(&b.0)));
    let title = x.find_all(root, "Project").first().and_then(|&p| x.attr(p, "Name")).map(ew).filter(|s| !s.is_empty()).unwrap_or_default();
    let mut c = convert(name, &comps, &inst);
    for (label, net, text) in readings {
        let k = key(&net);
        if k != "0" {
            c.probes.push(Probe { net: k.clone(), label: label.clone() });
        }
        c.readings.push((label, k, text.trim().to_string()));
    }
    if !title.is_empty() {
        c.title = title;
    }
    let _ = version;
    Ok(c)
}

/// Sort key that puts R2 before R10.
fn natural(s: &str) -> (String, u64, String) {
    let p: String = s.chars().take_while(|c| !c.is_ascii_digit()).collect();
    let rest = &s[p.len()..];
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    (p.to_ascii_uppercase(), n.parse().unwrap_or(0), rest[n.len()..].to_string())
}

// ------------------------------------------------------------------------------------------------ templates

/// Expand a Multisim SPICE template: `%p` reference, `%t<port>` node, `#k` parameter k, `<expr>` evaluated,
/// `%v<k>?A%v:B%v;` A when parameter k is non-zero else B, `%S<k>` string k, `%m` model name.
fn expand(c: &Comp, model_name: &str) -> String {
    let t = c.template.as_str();
    let mut out = String::new();
    let ch: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < ch.len() {
        let x = ch[i];
        if x == '%' && i + 1 < ch.len() {
            let n = ch[i + 1];
            match n {
                'p' => {
                    out.push_str(&c.refdes);
                    i += 2;
                    continue;
                }
                't' => {
                    let mut j = i + 2;
                    while j < ch.len() && !ch[j].is_whitespace() && !"(){},?[]".contains(ch[j]) {
                        j += 1;
                    }
                    let port: String = ch[i + 2..j].iter().collect();
                    // `%tA?%t:d%t;A`: Multisim's digital pin form; the node stands for it
                    if j < ch.len() && ch[j] == '?' {
                        if let Some(e) = ch[j..].iter().position(|&c| c == ';') {
                            j += e + 1;
                            while j < ch.len() && !ch[j].is_whitespace() && !"(){},[]".contains(ch[j]) {
                                j += 1;
                            }
                        }
                    }
                    let node = c.node(&port).map(|s| s.to_string()).unwrap_or_else(|| format!("nc_{}_{}", c.refdes, port));
                    out.push_str(&spice_node(&node));
                    i = j;
                    continue;
                }
                'm' => {
                    out.push_str(model_name);
                    i += 2;
                    continue;
                }
                'S' => {
                    let mut j = i + 2;
                    while j < ch.len() && ch[j].is_ascii_digit() {
                        j += 1;
                    }
                    let k: usize = ch[i + 2..j].iter().collect::<String>().parse().unwrap_or(0);
                    out.push_str(c.strings.get(k).map(|s| s.as_str()).unwrap_or(""));
                    i = j;
                    continue;
                }
                'v' => {
                    // %v<k>?A%v:B%v;
                    let mut j = i + 2;
                    while j < ch.len() && ch[j].is_ascii_digit() {
                        j += 1;
                    }
                    let k: usize = ch[i + 2..j].iter().collect::<String>().parse().unwrap_or(0);
                    if j < ch.len() && ch[j] == '?' {
                        let rest: String = ch[j + 1..].iter().collect();
                        if let Some(a_end) = rest.find("%v:") {
                            let after = &rest[a_end + 3..];
                            if let Some(b_end) = after.find("%v;") {
                                let on = c.param(k).is_some_and(|v| v != 0.0);
                                let pick = if on { &rest[..a_end] } else { &after[..b_end] };
                                let sub = Comp { template: pick.to_string(), ..c.clone() };
                                out.push_str(&expand(&sub, model_name));
                                i = j + 1 + rest[..a_end].chars().count() + 3 + after[..b_end].chars().count() + 3;
                                continue;
                            }
                        }
                    }
                    out.push('%');
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        if x == '#' && i + 1 < ch.len() && ch[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < ch.len() && ch[j].is_ascii_digit() {
                j += 1;
            }
            let k: usize = ch[i + 1..j].iter().collect::<String>().parse().unwrap_or(0);
            out.push_str(c.params.get(k).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("0"));
            i = j;
            continue;
        }
        if x == '<' {
            if let Some(e) = ch[i + 1..].iter().position(|&c| c == '>') {
                let inner: String = ch[i + 1..i + 1 + e].iter().collect();
                let sub = Comp { template: inner, ..c.clone() };
                let s = expand(&sub, model_name);
                match spice::eval(&s, &BTreeMap::new()) {
                    Some(v) => out.push_str(&format!("{v}")),
                    None => out.push_str(&s),
                }
                i += e + 2;
                continue;
            }
        }
        out.push(x);
        i += 1;
    }
    out
}

/// A node name as a SPICE token (Multisim allows spaces and punctuation in net names).
fn spice_node(n: &str) -> String {
    let t = n.trim();
    if t.is_empty() {
        return "nc".into();
    }
    t.chars().map(|c| if c.is_whitespace() || "(),={}'\";".contains(c) { '_' } else { c }).collect()
}

/// The model name a model text defines (`.MODEL 2N3904 NPN(...)`, `.SUBCKT 741 1 2 3 4 5`).
fn model_name_of(text: &str) -> Option<String> {
    for l in text.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        if t.len() >= 2 && (t[0].eq_ignore_ascii_case(".model") || t[0].eq_ignore_ascii_case(".subckt")) {
            return Some(t[1].to_string());
        }
    }
    None
}

/// The netlist part of an interactive template (after `!!!END-INTERACT`); comment lines dropped.
fn netlist_of(t: &str) -> String {
    let t = t.rsplit("!!!END-INTERACT").next().unwrap_or(t);
    t.lines().filter(|l| !l.trim_start().starts_with('*')).collect::<Vec<_>>().join("\n")
}

// ------------------------------------------------------------------------------------------------ conversion

fn port_list(c: &Comp, names: &[&[&str]]) -> Option<Vec<String>> {
    names.iter().map(|alts| alts.iter().find_map(|a| c.node(a)).map(|n| key(n))).collect()
}

/// Net key of a Multisim node (SPICE rules: case-insensitive, `0` is ground).
fn key(n: &str) -> String {
    let s = spice_node(n).to_ascii_lowercase();
    if spice::is_ground_name(&s) {
        "0".into()
    } else {
        s
    }
}

fn hint_of(c: &Comp, ports: &[&[&str]]) -> Option<Hint> {
    let pins: Vec<Option<(f64, f64)>> = ports.iter().map(|alts| alts.iter().find_map(|a| c.pin_at.iter().find(|(k, _)| k.eq_ignore_ascii_case(a)).map(|(_, v)| *v))).collect();
    let known: Vec<(f64, f64)> = pins.iter().flatten().copied().collect();
    let at = c.center.or_else(|| (!known.is_empty()).then(|| (known.iter().map(|p| p.0).sum::<f64>() / known.len() as f64, known.iter().map(|p| p.1).sum::<f64>() / known.len() as f64)))?;
    // two-pin parts: the middle of the pins is the centre our symbol needs
    let at = if ports.len() == 2 && known.len() == 2 { ((known[0].0 + known[1].0) / 2.0, (known[0].1 + known[1].1) / 2.0) } else { at };
    Some(Hint { at, pins })
}

fn mk(c: &Comp, ty: &str, pins: &[&str], nets: Vec<String>, rule: impl Into<String>) -> NPart {
    NPart {
        id: c.refdes.clone(),
        ty: ty.into(),
        variant: None,
        pins: pins.iter().map(|s| s.to_string()).collect(),
        nets,
        p: Map::new(),
        confidence: 1.0,
        rule: rule.into(),
        symbol: format!("Multisim {}", if c.family().is_empty() { c.group() } else { c.family() }),
        value: String::new(),
        ..Default::default()
    }
}

const INSTRUMENT_PREFIXES: [(&str, &str); 22] = [
    ("XFG", "function generator"),
    ("XSC", "oscilloscope"),
    ("XMM", "multimeter"),
    ("XBP", "Bode plotter"),
    ("XWM", "wattmeter"),
    ("XLA", "logic analyzer"),
    ("XLC", "logic converter"),
    ("XWG", "word generator"),
    ("XFC", "frequency counter"),
    ("XDA", "distortion analyzer"),
    ("XSA", "spectrum analyzer"),
    ("XNA", "network analyzer"),
    ("XIV", "IV analyzer"),
    ("XCP", "current probe"),
    ("XLV", "LabVIEW instrument"),
    ("XAFG", "Agilent function generator"),
    ("XAMM", "Agilent multimeter"),
    ("XAOS", "Agilent oscilloscope"),
    ("XTDS", "Tektronix oscilloscope"),
    ("XSCOPE", "oscilloscope"),
    ("XLAB", "lab instrument"),
    ("XNI", "NI instrument"),
];

fn instrument_kind(refdes: &str) -> Option<&'static str> {
    let up = refdes.to_ascii_uppercase();
    let p: String = up.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    INSTRUMENT_PREFIXES.iter().find(|(k, _)| p == *k).map(|x| x.1)
}

fn convert(file: &str, comps: &[Comp], inst: &HashMap<String, BTreeMap<String, String>>) -> Circuit {
    let mut c = Circuit { file: file.to_string(), format: "multisim".into(), ..Default::default() };
    // net names as Multisim shows them (case kept)
    for k in comps {
        for (_, n) in &k.ports {
            c.net_names.entry(key(n)).or_insert_with(|| spice_node(n));
        }
    }
    // generic components: their expanded templates form one deck (shared models written once)
    let mut deck_text = String::new();
    let mut models_added: BTreeSet<String> = BTreeSet::new();
    let mut generic: Vec<&Comp> = Vec::new();
    let mut supplies: BTreeSet<String> = BTreeSet::new();
    for k in comps {
        let group = k.group().to_ascii_uppercase();
        let fam = k.family().to_ascii_uppercase();
        let two = |a: &[&str], b: &[&str]| port_list(k, &[a, b]);
        // ground and other net-only symbols
        if fam == "GROUND" || fam == "DGND" || group == "POWER_SOURCES" && k.template.trim().is_empty() {
            continue;
        }
        if let Some(kind) = instrument_kind(&k.refdes) {
            instrument(&mut c, k, kind, inst.get(&k.refdes));
            continue;
        }
        if group == "NI_ELVIS" || fam.starts_with("ELVIS") || fam.starts_with("NI_MYDAQ") || k.template.trim().is_empty() {
            if !k.ports.is_empty() || !k.refdes.is_empty() {
                c.skipped.push(Skipped { id: if k.refdes.is_empty() { fam.clone() } else { k.refdes.clone() }, symbol: format!("Multisim {}", if fam.is_empty() { "symbol" } else { &fam }), reason: if group == "NI_ELVIS" || fam.contains("ELVIS") || fam.contains("MYDAQ") { "an NI ELVIS / myDAQ hardware panel, with no circuit model".into() } else { "it has no SPICE model in the file".into() } });
            }
            continue;
        }
        // supply symbols (VCC, VDD, VEE ...): one source per supply net; more symbols of it are the same supply
        let t0 = k.template.trim_start().to_ascii_uppercase();
        if group == "POWER_SOURCES" && k.ports.len() == 1 && t0.contains(" 0 DC ") {
            let net = key(&k.ports[0].1);
            c.flag_nets.insert(net.clone());
            if !supplies.insert(net.clone()) {
                c.skipped.push(Skipped { id: k.refdes.clone(), symbol: format!("Multisim {}", k.family()), reason: format!("another symbol of the supply on net {}: one source drives it", spice_node(&k.ports[0].1)) });
                continue;
            }
        }
        let interactive = k.template.contains("!!!BEGIN-INTERACT") || k.template.contains("!!!END-INTERACT");
        let stored = k.stored();
        let mut part: Option<NPart> = None;
        match group.as_str() {
            "POTENTIOMETER" if k.ports.len() == 3 => {
                if let Some(n) = port_list(k, &[&["1"], &["3"], &["2"]]) {
                    let r = k.param(5).unwrap_or(1e3);
                    let pos = stored.as_ref().and_then(|v| v.get(1)).map(|s| s / 100.0).unwrap_or(0.5);
                    let mut p = mk(k, "pot", &["a", "b", "wiper"], n, format!("Multisim potentiometer {} at {:.0} % (pins 1 and 3 the ends, 2 the wiper)", fmt(r), pos * 100.0));
                    p.p.insert("r".into(), json!(r));
                    p.p.insert("pos".into(), json!(pos));
                    p.p.insert("r_end".into(), json!(0.0));
                    p.value = format!("{} {:.0}%", fmt(r), pos * 100.0);
                    p.hint = hint_of(k, &[&["1"], &["3"], &["2"]]);
                    part = Some(p);
                }
            }
            "VARIABLE_RESISTOR" | "VARIABLE_CAPACITOR" | "VARIABLE_INDUCTOR" => {
                if let Some(n) = two(&["1"], &["2"]) {
                    let (ty, key_, what) = match group.as_str() {
                        "VARIABLE_RESISTOR" => ("res", "r", "resistor"),
                        "VARIABLE_CAPACITOR" => ("cap", "c", "capacitor"),
                        _ => ("ind", "l", "inductor"),
                    };
                    let max = k.param(5).unwrap_or(1.0);
                    let (v, pct) = match &stored {
                        Some(s) if s.len() >= 2 => (s[0], s[1]),
                        _ => (max * 0.5, 50.0),
                    };
                    let mut p = mk(k, ty, &["a", "b"], n, format!("Multisim variable {what} at its saved setting {pct:.0} % of {}", fmt(max)));
                    p.p.insert(key_.into(), json!(v));
                    p.value = fmt(v);
                    p.hint = hint_of(k, &[&["1"], &["2"]]);
                    part = Some(p);
                }
            }
            _ => {}
        }
        if part.is_none() {
            match fam.as_str() {
                "DC_INTERACTIVE_VOLTAGE" | "DC_INTERACTIVE_CURRENT" => {
                    if let Some(n) = two(&["1"], &["2"]) {
                        let cur = fam.contains("CURRENT");
                        let (tmax, tmin) = (k.param(3).unwrap_or(10.0), k.param(5).unwrap_or(0.0));
                        let v = stored.as_ref().and_then(|s| s.first().copied()).unwrap_or(tmin + 0.5 * (tmax - tmin));
                        let mut p = mk(k, if cur { "idc" } else { "vdc" }, &["+", "−"], n, format!("Multisim interactive DC {} source at its saved value", if cur { "current" } else { "voltage" }));
                        p.p.insert(if cur { "i" } else { "v" }.into(), json!(v));
                        p.value = fmt(v);
                        p.hint = hint_of(k, &[&["1"], &["2"]]);
                        part = Some(p);
                    }
                }
                "CURRENT_CONTROLLED_CURRENT_SOURCE" | "CURRENT_CONTROLLED_VOLTAGE_SOURCE" => {
                    // IC_I_Source: v1 2 1 dc 0 (sense, + at port 2), f1 4 3 v1 #1 (output + at port 4)
                    if let Some(n) = port_list(k, &[&["4"], &["3"], &["2"], &["1"]]) {
                        let f = fam.ends_with("CURRENT_SOURCE");
                        let g = k.param(1).unwrap_or(1.0);
                        let mut p = mk(k, if f { "cccs" } else { "ccvs" }, &["+", "−", "s+", "s−"], n, format!("Multisim {} (sense port between pins 2 and 1)", if f { "CCCS" } else { "CCVS" }));
                        p.p.insert(if f { "gain" } else { "rt" }.into(), json!(g));
                        p.value = fmt(g);
                        p.hint = hint_of(k, &[&["4"], &["3"], &["2"], &["1"]]);
                        part = Some(p);
                    }
                }
                _ => {}
            }
        }
        if part.is_none() {
            match group.as_str() {
                "SWITCH" | "SUPPLEMENTARY_SWITCHES" if interactive => part = switch(k),
                "LAMP" | "LAMPS" => {
                    if let Some(n) = two(&["1"], &["2"]) {
                        let (v, w) = lamp_rating(k.family());
                        let mut p = mk(k, "lamp", &["a", "b"], n, format!("approximated: Multisim lamp {} as a lamp rated {v} V {w} W (BetterSPICE's filament warms up, Multisim's lamp is a fixed resistance)", k.family()));
                        p.p.insert("v_rated".into(), json!(v));
                        p.p.insert("p_rated".into(), json!(w));
                        p.confidence = 0.7;
                        p.value = format!("{v}V {w}W");
                        p.hint = hint_of(k, &[&["1"], &["2"]]);
                        part = Some(p);
                    }
                }
                "LED" if k.ports.len() == 2 => {
                    if let Some(n) = two(&["A"], &["K"]) {
                        let color = led_color(k.family());
                        let mut p = mk(k, "led", &["anode", "cathode"], n, format!("Multisim {} with its diode model", k.family()));
                        if let Some(cl) = color {
                            p.p.insert("color".into(), json!(cl));
                        }
                        let body = netlist_of(&k.template);
                        if let Some(m) = body.find(".MODEL").or_else(|| body.find(".model")).map(|i| &body[i..]) {
                            let card = m.lines().take_while(|l| !l.trim_start().to_ascii_lowercase().starts_with(".ends")).collect::<Vec<_>>().join("\n");
                            let flat = spice::logical_lines(&card, "led").into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
                            if let Some(mc) = spice::parse_model(&flat) {
                                let d = spice::Deck::default();
                                for (kk, vv) in &mc.params {
                                    if let Some(v) = d.value(vv) {
                                        p.p.insert(kk.clone(), json!(v));
                                    }
                                }
                                p.p.insert("model".into(), json!(mc.name));
                            }
                        }
                        p.value = k.family().to_string();
                        p.hint = hint_of(k, &[&["A"], &["K"]]);
                        part = Some(p);
                    }
                }
                "VOLTMETER" => {
                    if let Some(n) = two(&["1"], &["2"]) {
                        let r = 10e6;
                        let mut p = mk(k, "res", &["a", "b"], n.clone(), "approximated: Multisim voltmeter as its 10 MΩ input resistance, read by a voltage probe");
                        p.p.insert("r".into(), json!(r));
                        p.confidence = 0.7;
                        p.value = "10MΩ".into();
                        p.hint = hint_of(k, &[&["1"], &["2"]]);
                        c.probes.push(Probe { net: if n[0] == "0" { n[1].clone() } else { n[0].clone() }, label: k.refdes.clone() });
                        part = Some(p);
                    }
                }
                "AMMETER" => {
                    if let Some(n) = two(&["1"], &["2"]) {
                        let mut p = mk(k, "vdc", &["+", "−"], n, "Multisim ammeter as an ideal ammeter (a 0 V source), whose current is the source's current");
                        p.p.insert("v".into(), json!(0.0));
                        p.value = "0V (ammeter)".into();
                        p.hint = hint_of(k, &[&["1"], &["2"]]);
                        part = Some(p);
                    }
                }
                "RATED_VIRTUAL" if matches!(fam.as_str(), "RESISTOR_RATED" | "CAPACITOR_RATED" | "INDUCTOR_RATED") => {
                    if let (Some(n), Some(v)) = (two(&["1"], &["2"]), k.param(3)) {
                        let (ty, key_) = match fam.as_str() {
                            "RESISTOR_RATED" => ("res", "r"),
                            "CAPACITOR_RATED" => ("cap", "c"),
                            _ => ("ind", "l"),
                        };
                        let mut p = mk(k, ty, &["a", "b"], n, format!("Multisim rated {} {} (its power rating, which Multisim uses to show it burning, is not carried)", ty, fmt(v)));
                        p.p.insert(key_.into(), json!(v));
                        p.value = fmt(v);
                        p.hint = hint_of(k, &[&["1"], &["2"]]);
                        part = Some(p);
                    }
                }
                _ if digital_gate(&fam).is_some() && k.template.trim_start().to_ascii_lowercase().starts_with("a%p") => {
                    let (ty, ins) = digital_gate(&fam).unwrap();
                    let ports: Vec<&[&str]> = if ins == 1 { vec![&["A"], &["Y"]] } else { vec![&["A"], &["B"], &["Y"]] };
                    let names: &[&str] = if ins == 1 { &["in", "out"] } else { &["in1", "in2", "out"] };
                    if let Some(n) = port_list(k, &ports) {
                        let mut p = mk(k, ty, names, n, format!("approximated: Multisim's ideal {} gate as a BetterSPICE {ty} gate (5 V logic, 10 ns delay, 50 Ω output). Multisim's digital simulation is not the same", k.family()));
                        p.confidence = 0.7;
                        p.p.insert("vdd".into(), json!(5.0));
                        p.value = k.family().to_string();
                        p.hint = hint_of(k, &ports);
                        part = Some(p);
                    }
                }
                "MANUFACTURER_RESISTOR" => {
                    if let (Some(n), Some(r)) = (port_list(k, &[&["P1", "1"], &["P2", "2"]]), template_param(&k.template, "RES")) {
                        let mut p = mk(k, "res", &["a", "b"], n, format!("Multisim resistor {} ({})", fmt(r), k.family().trim()));
                        p.p.insert("r".into(), json!(r));
                        p.value = fmt(r);
                        p.hint = hint_of(k, &[&["P1", "1"], &["P2", "2"]]);
                        part = Some(p);
                    }
                }
                _ => {}
            }
        }
        match part {
            Some(p) => c.parts.push(p),
            None => {
                if interactive {
                    c.notes.push(Diag::warning(codes::W_APPROX, format!("{} ({}) is an interactive Multisim part with no mapping. Its knob or key setting is not carried over.", k.refdes, k.family()), "Check its value in the Inspector.").part(&k.refdes));
                }
                generic.push(k);
            }
        }
    }
    // generic components through the SPICE reader
    let mut owner: HashMap<String, usize> = HashMap::new();
    for (gi, k) in generic.iter().enumerate() {
        let mt = k.model_text().trim();
        let mname = model_name_of(mt).unwrap_or_default();
        let body = netlist_of(&expand(k, &mname));
        for l in spice::logical_lines(&body, "t") {
            let first = l.text.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
            if !first.starts_with('.') && !first.is_empty() {
                owner.insert(first, gi);
            }
        }
        deck_text.push_str(&body);
        deck_text.push('\n');
        if !mt.is_empty() && !mname.is_empty() && models_added.insert(mname.to_ascii_uppercase()) {
            deck_text.push_str(mt);
            deck_text.push('\n');
        }
    }
    // subcircuit bodies are not top-level elements: only the instance lines own parts
    let deck = spice::parse(file, &deck_text, &crate::MemFiles::default(), false);
    let mut sc = spice::to_circuit(&deck, file, "multisim");
    for n in sc.notes.drain(..) {
        c.notes.push(n);
    }
    let mut taken: BTreeSet<String> = c.parts.iter().map(|p| p.id.to_ascii_uppercase()).collect();
    for mut p in sc.parts.drain(..) {
        // the element name back to the Multisim component
        let el = deck.elems.iter().find(|e| spice::part_id(&e.name).eq_ignore_ascii_case(&p.id) || e.name.eq_ignore_ascii_case(&p.id)).map(|e| e.name.to_ascii_uppercase());
        let gi = el.as_ref().and_then(|n| owner.get(n)).copied();
        if let Some(gi) = gi {
            let k = generic[gi];
            if el.as_deref().is_some_and(|n| n.starts_with('A')) && p.ty == "subckt" {
                p.unmatched = Some(format!("Multisim digital part {} (an XSPICE model that relies on Multisim's own analog-digital bridges): placed as a box, not simulated", k.family()));
                p.p.remove("model");
                p.p.remove("modelText");
                p.confidence = 0.0;
            }
            if taken.insert(k.refdes.to_ascii_uppercase()) {
                p.id = k.refdes.clone();
            }
            p.symbol = format!("Multisim {}", if k.family().is_empty() { k.group() } else { k.family() });
            p.value = if k.c0(3).is_empty() { p.value.clone() } else { k.c0(3).to_string() };
            typed_from_template(k, &mut p, file);
            p.hint = hint_from_part(k, &p);
            if !p.rule.contains("Multisim") {
                p.rule = format!("{}, from the Multisim template", p.rule);
            }
        }
        c.parts.push(p);
    }
    for s in sc.skipped.drain(..) {
        c.skipped.push(s);
    }
    // the Bode plotter's input: the source on that net drives the AC analysis
    if let Some(ac) = c.sim.as_mut().and_then(|s| s.get_mut("ac")) {
        if let Some(n) = ac.get("_inNet").and_then(|v| v.as_str()).map(|s| s.to_string()) {
            if let Some(src) = c.parts.iter().find(|p| matches!(p.ty.as_str(), "vsin" | "vdc" | "vpulse" | "vsquare" | "vfunc" | "isin" | "idc") && p.nets.first() == Some(&n)) {
                ac["source"] = json!(src.id);
            }
        }
        if let Some(n) = ac.get("_outNet").and_then(|v| v.as_str()).map(|s| s.to_string()) {
            // only a named net has a label to plot by name (numbered nets are drawn unnamed; the probe shows it)
            let name = c.net_names.get(&n).cloned().unwrap_or(n);
            if !name.chars().all(|ch| ch.is_ascii_digit()) {
                ac["out"] = json!(name);
            }
        }
        if let Some(o) = ac.as_object_mut() {
            o.remove("_inNet");
            o.remove("_outNet");
        }
    }
    c
}

/// Multisim's ideal logic gates (group TIL) that BetterSPICE has: type and input count.
fn digital_gate(fam: &str) -> Option<(&'static str, usize)> {
    Some(match fam {
        "AND2" => ("and", 2),
        "OR2" => ("or", 2),
        "NAND2" => ("nand", 2),
        "NOR2" => ("nor", 2),
        "XOR2" => ("xor", 2),
        "NOT" => ("not", 1),
        _ => return None,
    })
}

fn template_param(t: &str, k: &str) -> Option<f64> {
    let up = t.to_ascii_uppercase();
    let i = up.find(&format!("{k} ="))?.checked_add(k.len() + 2).or_else(|| up.find(&format!("{k}=")).map(|i| i + k.len() + 1))?;
    spice::num(t[i..].split_whitespace().next()?)
}

/// Hint for a part made by the SPICE reader: its pins are our pins; match them to the template's ports in order.
fn hint_from_part(k: &Comp, p: &NPart) -> Option<Hint> {
    // the template's %t order gives the SPICE node order; our pins follow that order for primitives
    let order = template_ports(&k.template);
    let names: Vec<Vec<&str>> = if p.pins.len() == order.len() {
        order.iter().map(|s| vec![s.as_str()]).collect()
    } else {
        // net match: our pin k sits where the port on the same net is
        p.nets.iter().map(|n| k.ports.iter().filter(|(_, pn)| key(pn) == *n).map(|(pp, _)| pp.as_str()).collect()).collect()
    };
    let refs: Vec<&[&str]> = names.iter().map(|v| v.as_slice()).collect();
    let mut h = hint_of(k, &refs)?;
    // ports used twice (both ends on one net) are ambiguous: drop them
    if p.nets.iter().collect::<BTreeSet<_>>().len() != p.nets.len() {
        for (i, n) in p.nets.iter().enumerate() {
            if p.nets.iter().filter(|m| *m == n).count() > 1 && p.pins.len() != order.len() {
                h.pins[i] = None;
            }
        }
    }
    Some(h)
}

/// Port names in the order the template writes them (`%t1 %t2`, `%tC %tB %tE`).
fn template_ports(t: &str) -> Vec<String> {
    let first: String = netlist_of(t).lines().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('.')).unwrap_or("").to_string();
    let mut out = Vec::new();
    let mut rest = first.as_str();
    while let Some(p) = rest.find("%t") {
        let r = &rest[p + 2..];
        let end = r.find(|c: char| c.is_whitespace() || "(){},?[]".contains(c)).unwrap_or(r.len());
        out.push(r[..end].to_string());
        rest = &r[end..];
        if rest.starts_with('?') {
            rest = rest.find(';').map(|e| &rest[e + 1..]).unwrap_or("");
            let e2 = rest.find(|c: char| c.is_whitespace() || "(){},[]".contains(c)).unwrap_or(rest.len());
            rest = &rest[e2..];
        }
    }
    out
}

/// Parts Multisim models with a subcircuit (op-amps, some FETs, BJTs and diodes) keep our own symbol: the part is
/// typed (opamp, njf, nmos ...) and carries the subcircuit (`p.model`, `p.modelText`, `p.lib`, `p.pinmap`), so
/// Simulate runs Multisim's model and the live view the generic part.
fn typed_from_template(k: &Comp, p: &mut NPart, file: &str) {
    if p.ty != "subckt" {
        return;
    }
    let ports = template_ports(&k.template);
    let up: Vec<String> = ports.iter().map(|s| s.to_ascii_uppercase().replace(['_', ' '], "")).collect();
    let group = k.group().to_ascii_uppercase();
    let fam = k.family().to_ascii_uppercase();
    let find = |alts: &[&str]| -> Option<usize> { up.iter().position(|u| alts.contains(&u.as_str())) };
    let (ty, variant, roles): (&str, Option<&str>, Vec<(&str, Option<usize>)>) = if group.contains("OPAMP") || fam.contains("OPAMP") {
        let five = find(&["VS+", "V+", "VCC", "VPOS"]).is_some() && find(&["VS-", "V-", "VEE", "VNEG"]).is_some();
        let mut r = vec![("in+", find(&["IN+", "INP", "+"])), ("in−", find(&["IN-", "INN", "-"])), ("out", find(&["OUT", "OUTPUT"]))];
        if five {
            r.push(("v+", find(&["VS+", "V+", "VCC", "VPOS"])));
            r.push(("v−", find(&["VS-", "V-", "VEE", "VNEG"])));
        }
        ("opamp", Some(if five { "5pin" } else { "3pin" }), r)
    } else if group.starts_with("BJT_NPN") || group.starts_with("BJT_PNP") {
        (if group.starts_with("BJT_PNP") { "pnp" } else { "npn" }, None, vec![("c", find(&["C"])), ("b", find(&["B"])), ("e", find(&["E"]))])
    } else if group.starts_with("JFET_N") || group.starts_with("JFET_P") {
        (if group.starts_with("JFET_P") { "pjf" } else { "njf" }, None, vec![("d", find(&["D"])), ("g", find(&["G"])), ("s", find(&["S"]))])
    } else if group.starts_with("MOS_") && ports.len() == 3 {
        (if group.contains("_P") { "pmos" } else { "nmos" }, Some(if group.contains("POWER") { "power" } else { "enh" }), vec![("d", find(&["D"])), ("g", find(&["G"])), ("s", find(&["S"]))])
    } else if ports.len() == 2 && up.contains(&"A".to_string()) && up.contains(&"K".to_string()) && (fam.contains("LED") || group.contains("LED")) {
        ("led", None, vec![("anode", find(&["A"])), ("cathode", find(&["K"]))])
    } else if (group.starts_with("DIODE") || group == "ZENER" || group == "SCHOTTKY_DIODE" || fam.contains("DIODE")) && ports.len() == 2 {
        ("diode", if group == "ZENER" { Some("zener") } else if group.contains("SCHOTTKY") { Some("schottky") } else { None }, vec![("anode", find(&["A"])), ("cathode", find(&["K"]))])
    } else {
        return;
    };
    if roles.iter().any(|r| r.1.is_none()) || roles.len() != ports.len() {
        return;
    }
    let idx: Vec<usize> = roles.iter().map(|r| r.1.unwrap()).collect();
    let nets: Vec<String> = idx.iter().map(|&i| p.nets.get(i).cloned().unwrap_or_default()).collect();
    p.ty = ty.into();
    p.variant = variant.map(|s| s.to_string());
    p.pins = roles.iter().map(|r| r.0.to_string()).collect();
    p.nets = nets;
    p.p.remove("pinout");
    p.p.remove("title");
    // our pin k -> subcircuit pin idx[k]
    p.p.insert("pinmap".into(), json!(idx));
    // the model text travels in the part; `lib` names where it came from
    p.p.insert("lib".into(), json!(file.rsplit(['/', '\\']).next().unwrap_or(file)));
    if ty == "opamp" {
        // the live view: gain, unity-gain bandwidth, slew rate and output resistance from the EWB model's comments
        let mt = p.p.get("modelText").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let get = |k: &str| -> Option<f64> {
            let up = mt.to_ascii_uppercase();
            let i = up.find(&format!(" {k}="))? + k.len() + 2;
            spice::num(mt[i..].split_whitespace().next()?)
        };
        if let Some(a) = get("A") {
            p.p.insert("gain".into(), json!(a));
        }
        if let Some(f) = get("FU") {
            p.p.insert("gbw".into(), json!(f));
        }
        if let Some(sr) = get("SR") {
            p.p.insert("slew".into(), json!(sr * 1e6));
        }
        if let Some(r) = get("RO") {
            p.p.insert("rout".into(), json!(r));
        }
        if let Some(v) = get("VOS") {
            p.p.insert("vos".into(), json!(v));
        }
    }
    if ty == "led" {
        if let Some(cl) = led_color(k.family()) {
            p.p.insert("color".into(), json!(cl));
        }
    }
    p.confidence = p.confidence.max(0.9);
    p.rule = format!("Multisim {} with its subcircuit model (Simulate runs it, the live view runs the generic {ty})", k.family());
}

fn switch(k: &Comp) -> Option<NPart> {
    let body = netlist_of(&k.template);
    let low = body.to_ascii_lowercase();
    // contacts: W<k> <a> <b> V1 <model>, closed in the saved (default, key up) state when the model's off resistance
    // is the small one
    let ron = template_named(&k.template, "Ron").or(k.param(3)).unwrap_or(1e-8);
    let roff = template_named(&k.template, "Roff").or(k.param(5)).unwrap_or(1e30);
    let mut contacts: Vec<(String, String, bool)> = Vec::new();
    for l in body.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        if t.len() >= 5 && t[0].to_ascii_uppercase().starts_with('W') {
            let model = t[4].to_ascii_lowercase();
            // the model card: off-state resistance
            let card = low.lines().find(|x| x.trim_start().starts_with(".model") && x.contains(&model)).unwrap_or("");
            let roff_expr = card.split(|c: char| c.is_whitespace() || c == '(' || c == ')').find_map(|w| w.strip_prefix("roff=")).unwrap_or("1e30");
            let off_r = match roff_expr {
                "{ron}" => ron,
                "{roff}" => roff,
                v => spice::num(v).unwrap_or(1e30),
            };
            contacts.push((t[1].to_string(), t[2].to_string(), off_r < 1.0));
        }
    }
    let node = |s: &str| k.node(s).map(key);
    match contacts.len() {
        1 => {
            let (a, b, closed) = contacts[0].clone();
            let n = vec![node(&a)?, node(&b)?];
            let mut p = mk(k, "sw", &["com", "a"], n, format!("Multisim switch {} in its saved position ({}), key {}", k.family(), if closed { "closed" } else { "open" }, k.colls.get(2).and_then(|c| c.first()).cloned().unwrap_or_default()));
            p.variant = Some("spst".into());
            p.p.insert("state".into(), json!(if closed { 1 } else { 0 }));
            p.p.insert("ron".into(), json!(ron.max(1e-6)));
            p.p.insert("roff".into(), json!(roff.min(1e12)));
            p.value = if closed { "closed".into() } else { "open".into() };
            p.hint = hint_of(k, &[&[a.as_str()], &[b.as_str()]]);
            p.warnings.push("Multisim does not save a switch's key position: it is imported in its default position".into());
            Some(p)
        }
        2 => {
            // SPDT: common is the node both contacts share
            let (a1, b1, c1) = contacts[0].clone();
            let (a2, b2, _) = contacts[1].clone();
            let common = if a1 == a2 || a1 == b2 { a1.clone() } else { b1.clone() };
            let other1 = if a1 == common { b1.clone() } else { a1.clone() };
            let other2 = if a2 == common { b2.clone() } else { a2.clone() };
            // contact 1 closed in the saved state -> position a
            let (pa, pb) = if c1 { (other1, other2) } else { (other2, other1) };
            let n = vec![node(&common)?, node(&pa)?, node(&pb)?];
            let mut p = mk(k, "sw", &["com", "a", "b"], n, format!("Multisim switch {} in its saved position (common to pin {pa})", k.family()));
            p.variant = Some("spdt".into());
            p.p.insert("state".into(), json!(0));
            p.p.insert("ron".into(), json!(ron.max(1e-6)));
            p.p.insert("roff".into(), json!(roff.min(1e12)));
            p.value = "SPDT".into();
            p.hint = hint_of(k, &[&[common.as_str()], &[pa.as_str()], &[pb.as_str()]]);
            p.warnings.push("Multisim does not save a switch's key position: it is imported in its default position".into());
            Some(p)
        }
        _ => None,
    }
}

/// `Params: Ron=#3` style value in an expanded or raw template (raw: the parameter index).
fn template_named(t: &str, k: &str) -> Option<f64> {
    let low = t.to_ascii_lowercase();
    let key = format!("{}=", k.to_ascii_lowercase());
    let i = low.find(&key)? + key.len();
    let v = t[i..].split_whitespace().next()?;
    if v.starts_with('#') {
        return None;
    }
    spice::num(v)
}

fn lamp_rating(fam: &str) -> (f64, f64) {
    // "12V_10W", "120V_100W"
    let up = fam.to_ascii_uppercase();
    let v = up.split('V').next().and_then(|s| s.rsplit(|c: char| !(c.is_ascii_digit() || c == '.')).next()).and_then(|s| s.parse().ok()).unwrap_or(12.0);
    let w = up.split('_').find(|s| s.ends_with('W')).and_then(|s| s.trim_end_matches('W').parse().ok()).unwrap_or(5.0);
    (v, w)
}

fn led_color(fam: &str) -> Option<&'static str> {
    let l = fam.to_ascii_lowercase();
    ["red", "orange", "yellow", "green", "blue", "white", "uv", "ir"].iter().find(|c| l.contains(*c)).copied()
}

fn fmt(v: f64) -> String {
    let a = v.abs();
    let (d, s) = if a >= 1e6 {
        (1e6, "M")
    } else if a >= 1e3 {
        (1e3, "k")
    } else if a >= 1.0 || a == 0.0 {
        (1.0, "")
    } else if a >= 1e-3 {
        (1e-3, "m")
    } else if a >= 1e-6 {
        (1e-6, "u")
    } else if a >= 1e-9 {
        (1e-9, "n")
    } else {
        (1e-12, "p")
    };
    let x = v / d;
    let t = format!("{x:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{t}{s}")
}

/// Instruments: the function generator becomes a source; oscilloscope channels become probes; the rest is listed.
fn instrument(c: &mut Circuit, k: &Comp, kind: &str, data: Option<&BTreeMap<String, String>>) {
    let get = |key: &str| data.and_then(|d| d.get(key)).and_then(|v| v.trim().parse::<f64>().ok());
    let connected: Vec<(String, String)> = k.ports.iter().filter(|(_, n)| !n.starts_with("nc")).map(|(p, n)| (p.clone(), key(n))).collect();
    match kind {
        "function generator" => {
            let (plus, com, minus) = (k.node("1").map(key), k.node("2").map(key), k.node("3").map(key));
            let open = |n: &Option<String>| n.as_ref().is_none_or(|s| s.starts_with("nc"));
            let (out, inverted) = if !open(&plus) { (plus.clone(), false) } else { (minus.clone(), true) };
            let (Some(out), Some(com)) = (out, com) else {
                c.skipped.push(Skipped { id: k.refdes.clone(), symbol: "Multisim function generator".into(), reason: "its output is not connected".into() });
                return;
            };
            // an open common terminal: Multisim references the outputs to ground
            let com_open = com.starts_with("nc");
            let com = if com_open { "0".to_string() } else { com };
            if out == com {
                c.skipped.push(Skipped { id: k.refdes.clone(), symbol: "Multisim function generator".into(), reason: "its output and common terminal are on one net".into() });
                return;
            }
            let mode = get("NI_EWB_WAVE_MODE").unwrap_or(0.0) as i32;
            let f = get("NI_EWB_FREQUENCY_VALUE").unwrap_or(1e3);
            let amp = get("NI_EWB_AMPLITUDE_VALUE").unwrap_or(10.0);
            let off = get("NI_EWB_OFFSET_VALUE").unwrap_or(0.0);
            let duty = get("NI_EWB_DEPUTY_CYCLE_VALUE").unwrap_or(50.0) / 100.0;
            let rise = get("NI_EWB_RISETIMESETTING").unwrap_or(1e-8);
            let sign = if inverted { -1.0 } else { 1.0 };
            let mut p = mk(k, "vsin", &["+", "−"], vec![out, com], "");
            p.symbol = "Multisim function generator".into();
            match mode {
                2 => {
                    p.ty = "vsquare".into();
                    let (lo, hi) = (sign * off - amp, sign * off + amp);
                    p.p.insert("vlo".into(), json!(if inverted { -hi } else { lo }));
                    p.p.insert("vhi".into(), json!(if inverted { -lo } else { hi }));
                    p.p.insert("freq".into(), json!(f));
                    p.p.insert("duty".into(), json!(if inverted { 1.0 - duty } else { duty }));
                    p.p.insert("rise".into(), json!(rise));
                    p.p.insert("fall".into(), json!(rise));
                    p.rule = format!("Multisim function generator, square wave {} Hz, ±{amp} V around {off} V, duty {:.0} %", f, duty * 100.0);
                    p.value = format!("square {}Hz {}Vp", fmt(f), fmt(amp));
                }
                1 => {
                    p.ty = "vfunc".into();
                    p.variant = Some("triangle".into());
                    p.p.insert("wave".into(), json!("triangle"));
                    p.p.insert("freq".into(), json!(f));
                    p.p.insert("vpp".into(), json!(2.0 * amp));
                    p.p.insert("levels".into(), json!("custom"));
                    p.p.insert("offset".into(), json!(sign * off));
                    p.p.insert("duty".into(), json!(duty));
                    if inverted {
                        p.p.insert("phase".into(), json!(180.0));
                    }
                    p.rule = format!("Multisim function generator, triangle wave {f} Hz, ±{amp} V around {off} V");
                    p.value = format!("triangle {}Hz {}Vp", fmt(f), fmt(amp));
                }
                _ => {
                    p.p.insert("amp".into(), json!(amp));
                    p.p.insert("freq".into(), json!(f));
                    p.p.insert("offset".into(), json!(sign * off));
                    if inverted {
                        p.p.insert("phase".into(), json!(180.0));
                    }
                    p.rule = format!("Multisim function generator, sine {f} Hz, {amp} V peak{}", if off != 0.0 { format!(", offset {off} V") } else { String::new() });
                    p.value = format!("sine {}Hz {}Vp", fmt(f), fmt(amp));
                }
            }
            if com_open {
                p.warnings.push("its common terminal was open: the output is referenced to ground, as Multisim does".into());
            }
            if !open(&plus) && !open(&minus) {
                p.warnings.push("both outputs (+ and −) are connected: only the + output is imported".into());
                p.confidence = 0.7;
                p.rule = format!("approximated: {}", p.rule);
            }
            p.hint = hint_of(k, &[&[if inverted { "3" } else { "1" }], &["2"]]);
            c.parts.push(p);
        }
        "oscilloscope" | "Agilent oscilloscope" | "Tektronix oscilloscope" => {
            let mut chans = 0;
            for (port, n) in &connected {
                if n != "0" {
                    chans += 1;
                    c.probes.push(Probe { net: n.clone(), label: format!("{} {}", k.refdes, port) });
                }
            }
            if let Some(s) = get("NI_EWB_TIMEBASE_SCALE_VALUE").filter(|s| *s > 0.0) {
                let sim = c.sim.get_or_insert_with(|| json!({}));
                if sim.get("simulate").is_none() {
                    sim["simulate"] = json!({ "stop": 10.0 * s });
                    sim["analysis"] = json!("tran");
                }
            }
            c.skipped.push(Skipped { id: k.refdes.clone(), symbol: format!("Multisim {kind}"), reason: format!("an instrument (no part): its {chans} input net(s) got voltage probes{}", if get("NI_EWB_TIMEBASE_SCALE_VALUE").is_some() { " and its time base set the transient stop time (10 divisions)" } else { "" }) });
        }
        "Bode plotter" => {
            let (inp, out) = (k.node("1").map(key).filter(|n| !n.starts_with("nc")), k.node("3").map(key).filter(|n| !n.starts_with("nc")));
            if let Some(o) = &out {
                c.probes.push(Probe { net: o.clone(), label: format!("{} out", k.refdes) });
            }
            let (f1, f2) = (get("NI_EWB_HORZ_INITIAL_VALUE").unwrap_or(1.0), get("NI_EWB_HORZ_FINAL_VALUE").unwrap_or(1e6));
            let sim = c.sim.get_or_insert_with(|| json!({}));
            let mut ac = json!({ "fStart": f1.max(1e-3), "fStop": f2.max(f1 * 10.0), "ppd": 50 });
            if let Some(i) = &inp {
                // the source on the input net, resolved once every part is known
                ac["_inNet"] = json!(i);
            }
            if let Some(o) = &out {
                ac["_outNet"] = json!(o);
            }
            sim["ac"] = ac;
            if sim.get("analysis").is_none() {
                sim["analysis"] = json!("ac");
            }
            c.skipped.push(Skipped { id: k.refdes.clone(), symbol: "Multisim Bode plotter".into(), reason: format!("an instrument (no part): its sweep ({} Hz to {} Hz) became the AC analysis setup and its output got a voltage probe", fmt(f1), fmt(f2)) });
        }
        "multimeter" | "Agilent multimeter" if get("NI_EWB_MEASUREMENT_MODE").is_some() => {
            let (plus, minus) = (k.node("1").map(key), k.node("2").map(key));
            let open = |n: &Option<String>| n.as_ref().is_none_or(|s| s.starts_with("nc"));
            match get("NI_EWB_MEASUREMENT_MODE").unwrap_or(1.0) as i32 {
                // A: in series, an ideal ammeter
                0 if !open(&plus) && !open(&minus) => {
                    let mut p = mk(k, "vdc", &["+", "−"], vec![plus.unwrap(), minus.unwrap()], "Multisim multimeter on amps: an ideal ammeter (a 0 V source) in its place, whose current is the source's current");
                    p.symbol = "Multisim multimeter".into();
                    p.p.insert("v".into(), json!(0.0));
                    p.value = "0V (ammeter)".into();
                    p.hint = hint_of(k, &[&["1"], &["2"]]);
                    c.parts.push(p);
                }
                // V (and dB): a voltage probe on the + terminal
                m => {
                    if let Some(n) = plus.filter(|n| !n.starts_with("nc") && n != "0") {
                        c.probes.push(Probe { net: n, label: k.refdes.clone() });
                    }
                    c.skipped.push(Skipped { id: k.refdes.clone(), symbol: "Multisim multimeter".into(), reason: match m {
                        1 | 3 => "an instrument (no part): set to volts, its + terminal got a voltage probe".into(),
                        2 => "an instrument (no part): set to ohms, it measured a resistance, which needs no part here".into(),
                        _ => "an instrument (no part)".into(),
                    } });
                }
            }
        }
        _ => {
            // instruments with current inputs (multimeter on amps, wattmeter) are in series: the circuit is open there
            let nets: BTreeSet<&String> = connected.iter().map(|(_, n)| n).filter(|n| *n != "0").collect();
            let series = matches!(kind, "multimeter" | "wattmeter") && nets.len() >= 2;
            c.skipped.push(Skipped {
                id: k.refdes.clone(),
                symbol: format!("Multisim {kind}"),
                reason: if connected.is_empty() { "an instrument with nothing connected (no part)".into() } else if series { format!("an instrument (no part). If it measured current in series, the circuit is open there: join its terminals ({}) with a wire", connected.iter().map(|(p, n)| format!("{p}: {n}")).collect::<Vec<_>>().join(", ")) } else { "an instrument (no part). Add a probe where it measured".into() },
            });
            if series {
                c.notes.push(Diag::warning(codes::W_NET, format!("{} ({kind}) may have measured current in series: without it, its nets are not joined.", k.refdes), "Wire its terminals together, or put an ammeter (a 0 V source) there.").part(&k.refdes));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ew_strings() {
        assert_eq!(ew("&ASC5V"), "5V");
        assert_eq!(ew("&UNI1k_uc103a9"), "1kΩ");
        assert_eq!(ew("&UNI_uc100b110V"), "±10V");
        assert_eq!(ew("&UNI_uc281ea5b9a"), "自定");
        assert_eq!(ew("plain"), "plain");
    }

    #[test]
    fn xml_keeps_raw_newlines_and_entities() {
        let x = Xml::parse(b"<?xml version=\"1.0\"?><A k=\"a\nb &amp; c\"><B/><C x='1'></C></A>").unwrap();
        let a = x.find_all(0, "A")[0];
        assert_eq!(x.attr(a, "k"), Some("a\nb & c"));
        assert_eq!(x.kids(a).len(), 2);
        assert_eq!(x.attr(x.find_all(0, "C")[0], "x"), Some("1"));
    }

    fn comp(t: &str, params: &[&str], ports: &[(&str, &str)]) -> Comp {
        Comp { refdes: "V1".into(), template: t.into(), params: params.iter().map(|s| s.to_string()).collect(), ports: ports.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), ..Default::default() }
    }

    #[test]
    fn templates_expand_like_multisim() {
        let c = comp("v%p %t1 %t2 dc #3 ac #13 #15\n+ sin(#3 <#1*1.414213562> #5 #7 #9 #11)\n", &["0", "10", "0", "0", "0", "60"], &[("1", "2"), ("2", "0")]);
        let e = expand(&c, "");
        assert!(e.starts_with("vV1 2 0 dc 0 ac 0 0"), "{e}");
        assert!(e.contains("sin(0 14.1421356") && e.contains(" 60 0 0 0)"), "{e}");
        let r = comp("r%p %t1 %t2 #1 vres%p %v4?TEMP=#5%v:%v; ", &["0", "1k", "0", "0", "0", "27"], &[("1", "a"), ("2", "b")]);
        assert_eq!(expand(&r, "").trim(), "rV1 a b 1k vresV1");
        let r2 = comp("r%p %t1 %t2 #1 %v4?TEMP=#5%v:%v;", &["0", "1k", "0", "0", "1", "50"], &[("1", "a"), ("2", "b")]);
        assert_eq!(expand(&r2, "").trim(), "rV1 a b 1k TEMP=50");
        let q = comp("q%p %tC %tB %tE %m ", &[], &[("E", "e"), ("C", "c"), ("B", "b")]);
        assert_eq!(expand(&q, "2N3904").trim(), "qV1 c b e 2N3904");
    }
}
