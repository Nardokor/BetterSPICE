//! Vendor-model check (ARCHITECTURE.md, "Vendor model" class).
//!
//! Vendor models always run in ngspice, so they match ngspice by construction; what can go wrong is
//! our side of the path: reading the file (encodings, CR line ends, `+` continuations), extracting
//! the named `.model` / `.subckt` with everything it depends on, converting dialect-only constructs,
//! and mapping our device pins (docs/DEVICES.md order) to the model's node order (`.bspart`
//! `model.spice.pins`). Each fixture builds a small circuit, swaps the built-in device for the vendor
//! model through that path (self-contained netlist, model text inlined), and compares it with a
//! direct ngspice run that `.include`s the untouched vendor file with a hand-written instance line.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::compare::{interp, stats, union_grid};
use crate::html::{esc, now_utc, page_head};
use crate::plot::{chart, Axes, Trace};

/// Read a model file: UTF-8, UTF-16 (BOM or NUL-byte ratio) or Latin-1; CR / CRLF line ends.
pub fn read_model_file(p: &Path) -> Result<String, String> {
    let b = std::fs::read(p).map_err(|e| format!("Cannot read {}: {e}.", p.display()))?;
    let nul = b.iter().take(4096).filter(|&&c| c == 0).count();
    let text = if b.starts_with(&[0xFF, 0xFE]) || (nul * 4 > b.len().min(4096) && b.len() > 1 && b[1] == 0) {
        let start = if b.starts_with(&[0xFF, 0xFE]) { 2 } else { 0 };
        let u: Vec<u16> = b[start..].chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
        String::from_utf16_lossy(&u)
    } else if b.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
        String::from_utf16_lossy(&u)
    } else {
        let b = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { &b[3..] } else { &b[..] };
        match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => b.iter().map(|&c| c as char).collect(), // Latin-1
        }
    };
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Logical lines: `+` continuations joined, full-line `*` comments dropped, `;` and `$ ` tail
/// comments removed (with their line number of origin, 1-based).
pub fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = vec![];
    for (i, raw) in text.lines().enumerate() {
        let l = raw.trim_end();
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('*') {
            continue;
        }
        let mut body = t.to_string();
        if let Some(k) = body.find(';') {
            body.truncate(k);
        }
        if let Some(k) = body.find(" $ ") {
            body.truncate(k);
        }
        // `.SUBCKT LM317 1 2 3 **Changes my be required on this line**`: ngspice takes the words of a comment written on a
        // header for nodes. Only a `*` word outside braces and parentheses ends the card (`{2 * 3}` is a product).
        let lb = body.to_ascii_lowercase();
        if lb.starts_with(".subckt") || lb.starts_with(".ends") {
            let b = body.as_bytes();
            let mut depth = 0i32;
            let mut cut = None;
            for j in 0..b.len() {
                match b[j] {
                    b'{' | b'(' => depth += 1,
                    b'}' | b')' => depth -= 1,
                    b'*' if depth <= 0 && j > 0 && (b[j - 1] == b' ' || b[j - 1] == b'\t') => {
                        cut = Some(j);
                        break;
                    }
                    _ => {}
                }
            }
            if let Some(j) = cut {
                body.truncate(j);
            }
        }
        if let Some(rest) = body.strip_prefix('+') {
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(rest.trim());
                continue;
            }
        }
        out.push((i + 1, body.trim().to_string()));
    }
    out
}

fn first_word_lower(l: &str) -> String {
    l.split_whitespace().next().unwrap_or("").to_ascii_lowercase()
}

/// Name of the `.model` (second token) / `.subckt` card.
fn card_name(l: &str) -> String {
    l.split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase()
}

/// The text block that defines `name` (`.model` line, or `.subckt` .. `.ends`) plus every top-level
/// `.model` / `.subckt` it references, recursively. Errors name the file and the missing piece.
pub fn extract(text: &str, name: &str, file: &str) -> Result<Vec<String>, String> {
    let lines = logical_lines(text);
    if text.contains("LTspice Encrypted File") || text.contains("$CDNENCSTART") {
        return Err(format!("{file} is encrypted and cannot be converted. Simulate falls back to the live model."));
    }
    // index top-level definitions
    let mut defs: Vec<(String, Vec<String>)> = vec![];
    // .subckt blocks without a matching .ends (vendor files have them): (name, line); an error only if
    // that block is the one wanted, other definitions after it are still found
    let mut broken: Vec<(String, usize)> = vec![];
    let mut k = 0;
    while k < lines.len() {
        let w = first_word_lower(&lines[k].1);
        if w == ".subckt" {
            let nm = card_name(&lines[k].1);
            let start = k;
            let mut block = vec![lines[k].1.clone()];
            let mut depth = 1;
            k += 1;
            while k < lines.len() && depth > 0 {
                let w2 = first_word_lower(&lines[k].1);
                if w2 == ".subckt" {
                    depth += 1;
                } else if w2 == ".ends" {
                    depth -= 1;
                }
                block.push(lines[k].1.clone());
                k += 1;
            }
            if depth > 0 {
                broken.push((nm, lines[start].0));
                k = start + 1;
                continue;
            }
            defs.push((nm, block));
            continue;
        }
        if w == ".model" {
            defs.push((card_name(&lines[k].1), vec![lines[k].1.clone()]));
        }
        k += 1;
    }
    let lname = name.to_ascii_lowercase();
    let mut want = vec![lname.clone()];
    let mut done: Vec<String> = vec![];
    let mut out: Vec<String> = vec![];
    while let Some(n) = want.pop() {
        if done.contains(&n) {
            continue;
        }
        done.push(n.clone());
        let Some((_, block)) = defs.iter().find(|(d, _)| *d == n) else {
            if let Some((_, line)) = broken.iter().find(|(b, _)| *b == n) {
                return Err(format!("{file}: .subckt {n} (line {line}) has no matching .ends."));
            }
            if n == lname {
                return Err(format!("{file} has no .model or .subckt named {name}."));
            }
            continue; // referenced name not defined at top level: a local model or a built-in
        };
        // AKO: `.model NEW ako: BASE TYPE params` / `ako:BASE`
        if block.len() == 1 {
            let toks: Vec<&str> = block[0].split_whitespace().collect();
            if let Some(pos) = toks.iter().position(|t| t.to_ascii_lowercase().starts_with("ako:")) {
                let base = if toks[pos].len() > 4 { toks[pos][4..].to_string() } else { toks.get(pos + 1).unwrap_or(&"").to_string() };
                want.push(base.to_ascii_lowercase());
            }
        }
        // names referenced from inside a subckt: models of D/Q/M/J and subckts of X lines
        let local: Vec<String> = block.iter().filter(|l| first_word_lower(l) == ".model").map(|l| card_name(l)).collect();
        for l in block.iter().skip(1) {
            let toks: Vec<&str> = l.split_whitespace().collect();
            let Some(first) = toks.first() else { continue };
            let c0 = first.chars().next().unwrap_or(' ').to_ascii_lowercase();
            let model_tok = match c0 {
                'd' => toks.get(3),
                'q' => toks.iter().skip(4).take(2).find(|t| !t.contains('=') && t.parse::<f64>().is_err()),
                'm' | 'j' => toks.iter().skip(4).take(2).find(|t| !t.contains('=') && t.parse::<f64>().is_err()),
                'x' => toks.iter().skip(1).filter(|t| !t.contains('=') && !t.eq_ignore_ascii_case("params:")).last(),
                _ => None,
            };
            if let Some(m) = model_tok {
                let m = m.to_ascii_lowercase();
                if !local.contains(&m) {
                    want.push(m);
                }
            }
        }
        out.extend(block.iter().cloned());
    }
    Ok(out)
}

/// LTspice-only informational model parameters that ngspice does not know.
const LT_INFO: &[&str] = &["mfg", "type", "iave", "vpk", "vceo", "icrating", "vds", "ron", "qg", "ipk", "vbr", "pwr"];

/// Dialect conversion of extracted lines (the subset this check needs): drop LTspice informational
/// parameters, expand `ako:` into the base model's parameters.
pub fn convert(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut aux = 0;
    for l in lines {
        // LTspice instance parasitics on C / L: `C1 a b 1n Rser=5k Rpar=1e6 Cpar=..` -> explicit parts
        let c0 = l.chars().next().unwrap_or(' ').to_ascii_lowercase();
        if (c0 == 'c' || c0 == 'l') && l.to_ascii_lowercase().contains("rser=") || (c0 == 'c' || c0 == 'l') && l.to_ascii_lowercase().contains("rpar=") || (c0 == 'c' || c0 == 'l') && l.to_ascii_lowercase().contains("cpar=") {
            let toks: Vec<&str> = l.split_whitespace().collect();
            if toks.len() >= 4 {
                let (name, a, b, val) = (toks[0], toks[1], toks[2], toks[3]);
                let get = |k: &str| toks.iter().find_map(|t| t.split_once('=').filter(|(kk, _)| kk.eq_ignore_ascii_case(k)).map(|(_, v)| v.to_string()));
                let rest: Vec<&str> = toks[4..].iter().filter(|t| !["rser", "rpar", "cpar"].iter().any(|k| t.to_ascii_lowercase().starts_with(&format!("{k}=")))).copied().collect();
                aux += 1;
                let mid = match get("rser") {
                    Some(rs) => {
                        let m = format!("{name}_rser{aux}");
                        out.push(format!("R{name}_SER {a} {m} {rs}"));
                        m
                    }
                    None => a.to_string(),
                };
                out.push(format!("{name} {mid} {b} {val} {}", rest.join(" ")).trim_end().to_string());
                if let Some(rp) = get("rpar") {
                    out.push(format!("R{name}_PAR {a} {b} {rp}"));
                }
                if let Some(cp) = get("cpar") {
                    out.push(format!("C{name}_PAR {a} {b} {cp}"));
                }
                continue;
            }
        }
        if first_word_lower(l) != ".model" {
            out.push(l.clone());
            continue;
        }
        // split "name=value" tokens even inside parentheses
        let mut s = l.replace('(', " ( ").replace(')', " ) ");
        // tokens like "Is = 2" -> "Is=2"
        while s.contains(" =") || s.contains("= ") {
            s = s.replace(" =", "=").replace("= ", "=");
        }
        let toks: Vec<String> = s
            .split_whitespace()
            .filter(|t| match t.split_once('=') {
                Some((k, _)) => !LT_INFO.contains(&k.to_ascii_lowercase().as_str()),
                None => true,
            })
            .map(|t| t.to_string())
            .collect();
        out.push(toks.join(" ").replace("( ", "(").replace(" )", ")"));
    }
    // RKM numbers inside expressions and parameters (2u6 -> 2.6u, 5k7 -> 5.7k), LTspice `temp` ->
    // ngspice `temper`, and `.param a=f(b) b=..` reordered so names are defined before use
    for l in out.iter_mut() {
        *l = rkm(l);
        if first_word_lower(l) == ".param" {
            let body = l.splitn(2, char::is_whitespace).nth(1).unwrap_or("").to_string();
            let body = replace_word(&body, "temp", "temper");
            let mut asg: Vec<(String, String)> = body.split_whitespace().filter_map(|t| t.split_once('=').map(|(a, b)| (a.to_string(), b.to_string()))).collect();
            let mut ordered: Vec<(String, String)> = vec![];
            for _ in 0..asg.len() + 1 {
                let names: Vec<String> = asg.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
                if let Some(k) = asg.iter().position(|(_, e)| !names.iter().any(|n| contains_word(&e.to_ascii_lowercase(), n))) {
                    ordered.push(asg.remove(k));
                } else {
                    break;
                }
            }
            ordered.extend(asg);
            *l = ordered.iter().map(|(a, b)| format!(".param {a}={b}")).collect::<Vec<_>>().join("\n");
        }
    }
    let out: Vec<String> = out.iter().flat_map(|l| l.split('\n').map(|x| x.to_string()).collect::<Vec<_>>()).collect();
    let mut out = out;
    // AKO expansion
    let snapshot = out.clone();
    for l in out.iter_mut() {
        let toks: Vec<String> = l.split_whitespace().map(|s| s.to_string()).collect();
        if let Some(pos) = toks.iter().position(|t| t.to_ascii_lowercase().starts_with("ako:")) {
            let base = if toks[pos].len() > 4 { toks[pos][4..].to_string() } else { toks.get(pos + 1).cloned().unwrap_or_default() };
            if let Some(b) = snapshot.iter().find(|x| first_word_lower(x) == ".model" && card_name(x) == base.to_ascii_lowercase()) {
                let btoks: Vec<&str> = b.split_whitespace().collect();
                let extra: Vec<String> = toks.iter().skip(pos + 1).filter(|t| t.contains('=')).cloned().collect();
                let body = btoks[2..].join(" ");
                let body = body.trim_end_matches(')').to_string();
                *l = format!(".model {} {} {}{}", toks[1], body, extra.join(" "), if b.contains('(') { ")" } else { "" });
            }
        }
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn contains_word(hay: &str, w: &str) -> bool {
    let mut start = 0;
    while let Some(k) = hay[start..].find(w) {
        let a = start + k;
        let b = a + w.len();
        let before = hay[..a].chars().last().map(is_ident).unwrap_or(false);
        let after = hay[b..].chars().next().map(is_ident).unwrap_or(false);
        if !before && !after {
            return true;
        }
        start = b;
    }
    false
}

fn replace_word(hay: &str, w: &str, by: &str) -> String {
    let mut out = String::new();
    let mut rest = hay;
    while let Some(k) = rest.to_ascii_lowercase().find(w) {
        let before = rest[..k].chars().last().map(is_ident).unwrap_or(false) || (k == 0 && out.chars().last().map(is_ident).unwrap_or(false));
        let after = rest[k + w.len()..].chars().next().map(is_ident).unwrap_or(false);
        out.push_str(&rest[..k]);
        out.push_str(if before || after { &rest[k..k + w.len()] } else { by });
        rest = &rest[k + w.len()..];
    }
    out.push_str(rest);
    out
}

/// RKM notation inside numbers: digits, a scale letter, digits (`2u6`, `4k7`, `0p3`) -> `2.6u`.
fn rkm(l: &str) -> String {
    let c: Vec<char> = l.chars().collect();
    let mut out = String::with_capacity(l.len());
    let mut i = 0;
    while i < c.len() {
        let start_ok = i == 0 || !is_ident(c[i - 1]) || c[i - 1] == '=';
        if start_ok && c[i].is_ascii_digit() {
            let mut j = i;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1;
            }
            if j + 1 < c.len() && "fpnumkKgGtTrR".contains(c[j]) && c[j + 1].is_ascii_digit() {
                let mut k = j + 1;
                while k < c.len() && c[k].is_ascii_digit() {
                    k += 1;
                }
                if k >= c.len() || !is_ident(c[k]) {
                    let int: String = c[i..j].iter().collect();
                    let frac: String = c[j + 1..k].iter().collect();
                    let scale = match c[j] {
                        'r' | 'R' => String::new(),
                        s => s.to_string(),
                    };
                    out.push_str(&format!("{int}.{frac}{scale}"));
                    i = k;
                    continue;
                }
            }
            out.extend(&c[i..j]);
            i = j;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Constructs our converter cannot map to ngspice yet; Err names the line and construct.
/// (ngspice silently ignores unknown model parameters, which would give a wrong model, not an error.)
pub fn check_supported(lines: &[String], file: &str) -> Result<(), String> {
    const IDEAL_D: &[&str] = &["ron", "roff", "vfwd", "vrev", "ilimit", "revilimit", "epsilon", "revepsilon"];
    for l in lines {
        let low = l.to_ascii_lowercase();
        let first = first_word_lower(l);
        if first == ".model" {
            let kind = low.split_whitespace().nth(2).unwrap_or("").to_string();
            if kind == "d" || kind.starts_with("d(") {
                if let Some(p) = IDEAL_D.iter().find(|p| low.contains(&format!("{p}="))) {
                    return Err(format!("{file}: `{}` is an LTspice ideal-diode model ({p}=...), which ngspice does not implement.", l.trim()));
                }
            }
        } else if first.starts_with('a') && ["schmitt", "srflop", "dflop", "and", "or", "xor", "buf", "inv"].iter().any(|k| low.split_whitespace().any(|t| t == *k)) {
            return Err(format!("{file}: `{}` is an LTspice A-device (digital), which needs an XSPICE mapping.", l.trim()));
        }
    }
    Ok(())
}

/// Find a `subckt` part's model file: as given (absolute), relative to the circuit's folder, or inside
/// the KiCad-Spice-Library `Models` tree (by relative path, then by file name).
pub fn find_model_file(lib: &str, base: Option<&Path>, library: Option<&Path>) -> Option<PathBuf> {
    find_model_file_for(lib, "", base, library)
}

/// Like `find_model_file`; when the library holds several files of that name, the first one that
/// defines `model` wins.
pub fn find_model_file_for(lib: &str, model: &str, base: Option<&Path>, library: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(lib);
    // a name that leads to another computer is not looked up
    let here = |d: &Path| bs_models::local::resolve(d, lib).is_some();
    if p.is_absolute() && here(base.unwrap_or(Path::new("."))) && p.is_file() {
        return Some(p.to_path_buf());
    }
    if let Some(b) = base.filter(|b| here(b)) {
        let c = b.join(lib);
        if c.is_file() {
            return Some(c);
        }
    }
    if let Some(l) = library {
        let models = l.join("Models");
        let c = models.join(lib);
        if here(&models) && c.is_file() {
            return Some(c);
        }
        let want = p.file_name()?.to_string_lossy().to_ascii_lowercase();
        fn walk(d: &Path, want: &str, depth: usize, out: &mut Vec<PathBuf>) {
            if depth > 6 {
                return;
            }
            let Ok(rd) = std::fs::read_dir(d) else { return };
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            for e in &v {
                if e.is_file() && e.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase() == want).unwrap_or(false) {
                    out.push(e.clone());
                }
            }
            for e in &v {
                if e.is_dir() {
                    walk(e, want, depth + 1, out);
                }
            }
        }
        let mut found = vec![];
        walk(&models, &want, 0, &mut found);
        if !model.is_empty() {
            let m = model.to_ascii_lowercase();
            if let Some(f) = found.iter().find(|f| read_model_file(f).map(|t| logical_lines(&t).iter().any(|(_, l)| matches!(first_word_lower(l).as_str(), ".subckt" | ".model") && card_name(l) == m)).unwrap_or(false)) {
                return Some(f.clone());
            }
        }
        return found.into_iter().next();
    }
    None
}

/// ngspice netlist of a circuit whose `subckt` parts carry vendor models (docs/DEVICES.md `subckt`:
/// `model`, `lib`, `pinmap` = our pin index for each subckt node in order). Everything else is
/// `bs_engine::export::to_spice`; each vendor part becomes `X<id> <nets in pinmap order> <model>` and
/// the extracted, converted model text is inlined once per model. Errors name the part, file and
/// construct.
pub fn export_with_vendor(c: &bs_engine::Circuit, base: Option<&Path>, library: Option<&Path>, ac_source: Option<&str>) -> Result<String, String> {
    let base_net = bs_engine::export::to_spice_ac(c, ac_source);
    let mut inst = vec![];
    let mut models: Vec<(String, String)> = vec![];
    let mut replaced: Vec<String> = vec![];
    for p in c.parts.iter().filter(|p| p.kind == "subckt") {
        let Some(model) = p.str("model").filter(|m| !m.is_empty()) else { continue };
        let lib = p.str("lib").unwrap_or("");
        let file = find_model_file_for(lib, model, base, library).ok_or_else(|| format!("{}: model file `{lib}` for {model} not found (looked next to the circuit and in KiCad-Spice-Library).", p.id))?;
        let fname = file.to_string_lossy().replace('\\', "/");
        if !models.iter().any(|(m, _)| m.eq_ignore_ascii_case(model)) {
            let text = read_model_file(&file)?;
            let lines = extract(&text, model, &fname)?;
            check_supported(&lines, &fname)?;
            models.push((model.to_string(), convert(&lines).join("\n")));
        }
        let n = p.nets.len();
        let order: Vec<usize> = match p.p.get("pinmap").and_then(|v| v.as_array()) {
            Some(a) => a.iter().map(|v| v.as_u64().map(|x| x as usize).filter(|&x| x < n).ok_or_else(|| format!("{}: pinmap entry {v} is not a pin index 0..{}", p.id, n - 1))).collect::<Result<_, _>>()?,
            None => (0..n).collect(),
        };
        let nets: Vec<String> = order.iter().map(|&k| bs_engine::export::spice_net_name(c, p.nets[k])).collect();
        let id: String = p.id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect();
        inst.push(format!("X{id} {} {model}", nets.join(" ")));
        replaced.push(p.id.clone());
    }
    let mut out = String::new();
    for l in base_net.lines() {
        let t = l.trim_start();
        if replaced.iter().any(|id| t.starts_with(&format!("* {id} "))) {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    for i in &inst {
        out.push_str(i);
        out.push('\n');
    }
    for (m, text) in &models {
        out.push_str(&format!("* vendor model {m} (extracted and converted by BetterSPICE)\n{text}\n"));
    }
    Ok(out)
}

/// The ngspice netlist `bspice verify` runs for a circuit with vendor parts: the deck Simulate runs
/// (`bs_models::accurate::prepare_accurate_ac`), so each `p.lib` / `modelId` is found exactly as the app and
/// `bspice tran` find it (the catalog's source roots under `BSPICE_MODELS`, the installed Model library, the
/// circuit's folder, the LTspice library) and the model goes through the same converter. Only a model that lookup
/// does not know falls back to [`export_with_vendor`] (the KiCad-Spice-Library of the vendor fixtures). When neither
/// finds the file, the error names it and every place both lookups tried.
pub fn simulate_deck(c: &bs_engine::Circuit, base: Option<&Path>, library: Option<&Path>, ac_source: Option<&str>) -> Result<String, String> {
    let dir = base.filter(|b| !b.as_os_str().is_empty()).map(|b| b.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    match bs_models::accurate::prepare_accurate_ac(c, &dir, ac_source) {
        Ok((deck, _)) => Ok(deck),
        Err(sim) => export_with_vendor(c, base, library, ac_source).map_err(|kicad| {
            let found: Vec<String> = sim.iter().map(|d| d.message.trim_end_matches('.').to_string()).collect();
            let models = std::env::var_os("BSPICE_MODELS").map(|m| m.to_string_lossy().to_string()).filter(|m| !m.trim().is_empty());
            let where_lib = match models {
                Some(m) => format!("BSPICE_MODELS is {m}"),
                None => "BSPICE_MODELS is not set, so the Model library was looked for only next to bspice and in the app data folder".to_string(),
            };
            format!("{}. {where_lib}. The verification library lookup did not find it either: {}.", found.join(". "), kicad.trim_end_matches('.'))
        }),
    }
}

/// One vendor-model fixture.
pub struct Fixture {
    pub name: &'static str,
    /// Path inside KiCad-Spice-Library/Models.
    pub file: &'static str,
    pub model: &'static str,
    /// "model" (D / Q / M element) or "subckt".
    pub kind: &'static str,
    /// SPICE letter of the instance for `.model` kinds.
    pub letter: char,
    /// Device pin names of our part in the model's node order (`.bspart` model.spice.pins mapped
    /// through live.pins); for `.model` kinds the SPICE element order.
    pub node_order: &'static [&'static str],
    /// Our part type and its pins in DEVICES.md order (pin names).
    pub device: &'static str,
    pub device_pins: &'static [&'static str],
    /// Test circuit: (id, type, nets in DEVICES.md order, params JSON); one part is `vendor_part`.
    pub parts: &'static [(&'static str, &'static str, &'static [&'static str], &'static str)],
    pub vendor_part: &'static str,
    /// Hand-written native instance line for the direct run (net names as in `parts`).
    pub direct_line: &'static str,
    pub analysis: &'static str,
    pub signals: &'static [&'static str],
}

pub fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            name: "1N4148 rectifier",
            file: "Diode/DIODE2.lib",
            model: "1N4148",
            kind: "model",
            letter: 'D',
            node_order: &["anode", "cathode"],
            device: "diode",
            device_pins: &["anode", "cathode"],
            parts: &[("V1", "vsin", &["IN", "0"], r#"{"amp":5,"freq":100000}"#), ("D1", "diode", &["IN", "OUT"], "{}"), ("R1", "res", &["OUT", "0"], r#"{"r":1000}"#), ("C1", "cap", &["OUT", "0"], r#"{"c":1e-9}"#)],
            vendor_part: "D1",
            direct_line: "D1 IN OUT 1N4148",
            analysis: ".tran 10n 30u",
            signals: &["V(OUT)", "I(V1)"],
        },
        Fixture {
            name: "1N4007 forward/reverse sweep",
            file: "Diode/DIODE2.lib",
            model: "1N4007",
            kind: "model",
            letter: 'D',
            node_order: &["anode", "cathode"],
            device: "diode",
            device_pins: &["anode", "cathode"],
            parts: &[("V1", "vdc", &["IN", "0"], r#"{"v":1}"#), ("R1", "res", &["IN", "A"], r#"{"r":10}"#), ("D1", "diode", &["A", "0"], "{}")],
            vendor_part: "D1",
            direct_line: "D1 A 0 1N4007",
            analysis: ".dc V1 -5 2 0.01",
            signals: &["V(A)", "I(V1)"],
        },
        Fixture {
            name: "1N5819 Schottky",
            file: "Diode/DIODE2.lib",
            model: "1N5819",
            kind: "model",
            letter: 'D',
            node_order: &["anode", "cathode"],
            device: "diode",
            device_pins: &["anode", "cathode"],
            parts: &[("V1", "vdc", &["IN", "0"], r#"{"v":1}"#), ("R1", "res", &["IN", "A"], r#"{"r":1}"#), ("D1", "diode", &["A", "0"], "{}")],
            vendor_part: "D1",
            direct_line: "D1 A 0 1N5819",
            analysis: ".dc V1 -10 1.5 0.01",
            signals: &["V(A)", "I(V1)"],
        },
        Fixture {
            name: "1N4733A zener (subckt)",
            file: "Diode/zener.lib",
            model: "DI_1N4733A",
            kind: "subckt",
            letter: 'X',
            node_order: &["anode", "cathode"],
            device: "diode",
            device_pins: &["anode", "cathode"],
            parts: &[("V1", "vdc", &["IN", "0"], r#"{"v":10}"#), ("R1", "res", &["IN", "K"], r#"{"r":100}"#), ("D1", "diode", &["0", "K"], "{}")],
            vendor_part: "D1",
            direct_line: "XD1 0 K DI_1N4733A",
            analysis: ".dc V1 -2 12 0.02",
            signals: &["V(K)", "I(V1)"],
        },
        Fixture {
            name: "2N2222 common emitter",
            file: "Transistor/BJT/BJT.lib",
            model: "2N2222",
            kind: "model",
            letter: 'Q',
            node_order: &["c", "b", "e"],
            device: "npn",
            device_pins: &["c", "b", "e"],
            parts: &[
                ("VCC", "vdc", &["VCC", "0"], r#"{"v":12}"#),
                ("V1", "vsin", &["IN", "0"], r#"{"amp":0.5,"freq":10000,"offset":1.2}"#),
                ("RB", "res", &["IN", "B"], r#"{"r":4700}"#),
                ("RC", "res", &["VCC", "C"], r#"{"r":1000}"#),
                ("Q1", "npn", &["C", "B", "0"], "{}"),
            ],
            vendor_part: "Q1",
            direct_line: "Q1 C B 0 2N2222",
            analysis: ".tran 0.1u 300u",
            signals: &["V(C)", "V(B)", "I(VCC)"],
        },
        Fixture {
            name: "2N3906 PNP switch",
            file: "Transistor/BJT/BJT.lib",
            model: "2N3906",
            kind: "model",
            letter: 'Q',
            node_order: &["c", "b", "e"],
            device: "pnp",
            device_pins: &["c", "b", "e"],
            parts: &[
                ("VCC", "vdc", &["VCC", "0"], r#"{"v":5}"#),
                ("V1", "vpulse", &["DRV", "0"], r#"{"v1":5,"v2":0,"delay":1e-6,"rise":1e-8,"fall":1e-8,"width":4e-6,"period":1e-5}"#),
                ("RB", "res", &["DRV", "B"], r#"{"r":4700}"#),
                ("Q1", "pnp", &["OUT", "B", "VCC"], "{}"),
                ("RL", "res", &["OUT", "0"], r#"{"r":1000}"#),
            ],
            vendor_part: "Q1",
            direct_line: "Q1 OUT B VCC 2N3906",
            analysis: ".tran 5n 20u",
            signals: &["V(OUT)", "V(B)", "I(VCC)"],
        },
        Fixture {
            name: "BC547B output curves",
            file: "Transistor/BJT/BJT.lib",
            model: "BC547B",
            kind: "model",
            letter: 'Q',
            node_order: &["c", "b", "e"],
            device: "npn",
            device_pins: &["c", "b", "e"],
            parts: &[("VC", "vdc", &["C", "0"], r#"{"v":5}"#), ("IB", "idc", &["B", "0"], r#"{"i":2e-5}"#), ("Q1", "npn", &["C", "B", "0"], "{}")],
            vendor_part: "Q1",
            direct_line: "Q1 C B 0 BC547B",
            analysis: ".dc VC 0 10 0.02",
            signals: &["V(B)", "I(VC)"],
        },
        Fixture {
            name: "2N7002 VDMOS load switch",
            file: "Transistor/FET/MOS.lib",
            model: "2N7002",
            kind: "model",
            letter: 'M',
            node_order: &["d", "g", "s"],
            device: "nmos",
            device_pins: &["d", "g", "s"],
            parts: &[
                ("VDD", "vdc", &["VDD", "0"], r#"{"v":10}"#),
                ("V1", "vpulse", &["G0", "0"], r#"{"v1":0,"v2":5,"delay":1e-6,"rise":2e-8,"fall":2e-8,"width":4e-6,"period":1e-5}"#),
                ("RG", "res", &["G0", "G"], r#"{"r":100}"#),
                ("RD", "res", &["VDD", "D"], r#"{"r":100}"#),
                ("M1", "nmos", &["D", "G", "0"], "{}"),
            ],
            vendor_part: "M1",
            direct_line: "M1 D G 0 2N7002",
            analysis: ".tran 5n 20u",
            signals: &["V(D)", "V(G)", "I(VDD)"],
        },
        Fixture {
            name: "BSS84 P-channel VDMOS",
            file: "Transistor/FET/MOS.lib",
            model: "BSS84",
            kind: "model",
            letter: 'M',
            node_order: &["d", "g", "s"],
            device: "pmos",
            device_pins: &["d", "g", "s"],
            parts: &[("VDD", "vdc", &["VDD", "0"], r#"{"v":10}"#), ("VG", "vdc", &["G", "0"], r#"{"v":10}"#), ("M1", "pmos", &["D", "G", "VDD"], "{}"), ("RD", "res", &["D", "0"], r#"{"r":1000}"#)],
            vendor_part: "M1",
            direct_line: "M1 D G VDD BSS84",
            analysis: ".dc VG 0 10 0.02",
            signals: &["V(D)", "I(VDD)"],
        },
        Fixture {
            name: "AO3400 subckt MOSFET (pins d g s = 4 1 2)",
            file: "Transistor/FET/AO3400.lib",
            model: "AO3400",
            kind: "subckt",
            letter: 'X',
            // .SUBCKT AO3400 4 1 2: node 4 = drain, 1 = gate, 2 = source
            node_order: &["d", "g", "s"],
            device: "nmos",
            device_pins: &["d", "g", "s"],
            parts: &[("VDD", "vdc", &["VDD", "0"], r#"{"v":5}"#), ("VG", "vdc", &["G", "0"], r#"{"v":0}"#), ("RD", "res", &["VDD", "D"], r#"{"r":10}"#), ("M1", "nmos", &["D", "G", "0"], "{}")],
            vendor_part: "M1",
            direct_line: "XM1 D G 0 AO3400",
            analysis: ".dc VG 0 4 0.01",
            signals: &["V(D)", "I(VDD)"],
        },
        Fixture {
            name: "LM358 inverting amplifier (subckt pins 1 2 99 50 28)",
            file: "Operational Amplifier/Lm358.mod",
            model: "LM358/NS",
            kind: "subckt",
            letter: 'X',
            // .SUBCKT LM358/NS 1 2 99 50 28: in+ in- v+ v- out
            node_order: &["in+", "in-", "v+", "v-", "out"],
            device: "opamp",
            device_pins: &["in+", "in-", "out", "v+", "v-"],
            parts: &[
                ("VCC", "vdc", &["VCC", "0"], r#"{"v":15}"#),
                ("VEE", "vdc", &["0", "VEE"], r#"{"v":15}"#),
                ("V1", "vsin", &["IN", "0"], r#"{"amp":0.5,"freq":1000}"#),
                ("R1", "res", &["IN", "INN"], r#"{"r":10000}"#),
                ("R2", "res", &["INN", "OUT"], r#"{"r":100000}"#),
                ("U1", "opamp", &["0", "INN", "OUT", "VCC", "VEE"], "{}"),
                ("RL", "res", &["OUT", "0"], r#"{"r":10000}"#),
            ],
            vendor_part: "U1",
            direct_line: "XU1 0 INN VCC VEE OUT LM358/NS",
            analysis: ".tran 1u 3m",
            signals: &["V(OUT)", "V(INN)", "I(VCC)"],
        },
        Fixture {
            name: "TL072 follower (subckt pins 1 2 3 4 5)",
            file: "Operational Amplifier/Tl072.mod",
            model: "TL072",
            kind: "subckt",
            letter: 'X',
            node_order: &["in+", "in-", "v+", "v-", "out"],
            device: "opamp",
            device_pins: &["in+", "in-", "out", "v+", "v-"],
            parts: &[
                ("VCC", "vdc", &["VCC", "0"], r#"{"v":15}"#),
                ("VEE", "vdc", &["0", "VEE"], r#"{"v":15}"#),
                ("V1", "vpulse", &["IN", "0"], r#"{"v1":-5,"v2":5,"delay":1e-6,"rise":1e-8,"fall":1e-8,"width":1e-5,"period":2e-5}"#),
                ("U1", "opamp", &["IN", "OUT", "OUT", "VCC", "VEE"], "{}"),
                ("RL", "res", &["OUT", "0"], r#"{"r":2000}"#),
            ],
            vendor_part: "U1",
            direct_line: "XU1 IN OUT VCC VEE OUT TL072",
            analysis: ".tran 10n 40u",
            signals: &["V(OUT)", "I(VCC)"],
        },
    ]
}

/// Build a `.bsc` JSON from a compact part list (pins via net labels, "0" = ground).
fn bsc(parts: &[(&str, &str, &[&str], &str)]) -> String {
    let mut ps = vec![];
    let mut labels = vec![];
    let mut x = 0;
    let mut g = 0;
    for (id, ty, nets, p) in parts {
        let mut pins = vec![];
        for n in nets.iter() {
            x += 2;
            pins.push(format!("[{x},0]"));
            if *n == "0" {
                g += 1;
                ps.push(format!(r#"{{"id":"GND{g}","type":"gnd","pins":[[{x},0]]}}"#));
            } else {
                labels.push(format!(r#"{{"name":"{n}","at":[{x},0]}}"#));
            }
        }
        ps.push(format!(r#"{{"id":"{id}","type":"{ty}","pins":[{}],"p":{p}}}"#, pins.join(",")));
    }
    format!(r#"{{"bsc":1,"name":"vendor check","parts":[{}],"wires":[],"labels":[{}]}}"#, ps.join(","), labels.join(","))
}

/// Remove the built-in export of `id` (its element line, its `.model` card, and helper elements
/// such as body diodes) from an exported netlist.
fn strip_part(net: &str, id: &str) -> String {
    let up = id.to_ascii_uppercase();
    net.lines()
        .filter(|l| {
            let t = l.trim_start();
            let first = t.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
            // the element itself, or helpers the exporter adds (DM1_BODY, CM1_GS, RC1_ESR)
            let elem = first == up || first.starts_with(&format!("{up}_")) || (first.len() > 1 && first[1..].starts_with(&format!("{up}_")));
            let model = t.to_ascii_lowercase().starts_with(".model") && t.split_whitespace().nth(1).map(|n| n.to_ascii_uppercase().ends_with(&format!("_{up}"))).unwrap_or(false);
            let comment = t.starts_with(&format!("* {id} "));
            !(elem || model || comment)
        })
        .map(|l| format!("{l}\n"))
        .collect()
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct VendorSignal {
    pub name: String,
    pub max_abs: f64,
    pub range: f64,
    pub pass: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct VendorResult {
    pub name: String,
    pub file: String,
    pub model: String,
    pub analysis: String,
    /// Instance line our path produced and the direct one.
    pub ours_line: String,
    pub direct_line: String,
    /// Extracted + converted model text (what our path inlines).
    pub model_text: String,
    pub signals: Vec<VendorSignal>,
    #[serde(skip)]
    pub plot: Option<(Vec<f64>, Vec<f64>, Vec<f64>, String)>,
    pub error: Option<String>,
    pub pass: bool,
}

/// Tolerance: same simulator on the same equations, so differences are numerical noise only.
pub const VENDOR_REL: f64 = 1e-6;

/// Default library location: sources/models/KiCad-Spice-Library in this or a parent / sibling
/// repository checkout.
pub fn default_library() -> Option<PathBuf> {
    let mut roots = vec![];
    // the installed Model library (BSPICE_MODELS: the folder with catalog/, library/ and sources/ in it) holds a copy too:
    // verify-approx skipped 7 of its 42 fixtures with "KiCad-Spice-Library not found" on a PC that has it there (T1)
    if let Some(m) = std::env::var_os("BSPICE_MODELS").filter(|m| !m.is_empty()) {
        roots.push(PathBuf::from(m));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.extend(cwd.ancestors().map(|p| p.to_path_buf()));
    }
    if let Ok(exe) = std::env::current_exe() {
        roots.extend(exe.ancestors().map(|p| p.to_path_buf()));
    }
    library_in(roots)
}

/// The first `<root>/sources/models/KiCad-Spice-Library` (or `<root>/BetterSPICE/...`) that has a Models folder.
fn library_in(roots: Vec<PathBuf>) -> Option<PathBuf> {
    for r in roots {
        for cand in [r.join("sources/models/KiCad-Spice-Library"), r.join("BetterSPICE/sources/models/KiCad-Spice-Library")] {
            if cand.join("Models").is_dir() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn run_fixture(lib: &Path, f: &Fixture) -> VendorResult {
    let mut r = VendorResult { name: f.name.into(), file: f.file.into(), model: f.model.into(), analysis: f.analysis.into(), direct_line: f.direct_line.into(), ..Default::default() };
    let path = lib.join("Models").join(f.file);
    let fail = |mut r: VendorResult, m: String| {
        r.error = Some(m);
        r
    };
    let text = match read_model_file(&path) {
        Ok(t) => t,
        Err(e) => return fail(r, e),
    };
    let lines = match extract(&text, f.model, f.file) {
        Ok(l) => l,
        Err(e) => return fail(r, e),
    };
    if let Err(e) = check_supported(&lines, f.file) {
        return fail(r, e);
    }
    let conv = convert(&lines);
    r.model_text = conv.join("\n");
    // subckt models go through the documented `.bsc` form: a `subckt` part with model / lib / pinmap
    let mut doc: serde_json::Value = match serde_json::from_str(&bsc(f.parts)) {
        Ok(v) => v,
        Err(e) => return fail(r, format!("fixture {}: {e}", f.name)),
    };
    if f.kind == "subckt" {
        let mut pinmap = vec![];
        for want in f.node_order {
            match f.device_pins.iter().position(|d| d == want) {
                Some(k) => pinmap.push(k),
                None => return fail(r, format!("{}: model node function {want} is not a pin of {} ({:?})", f.name, f.device, f.device_pins)),
            }
        }
        if let Some(parts) = doc.get_mut("parts").and_then(|v| v.as_array_mut()) {
            for part in parts.iter_mut() {
                if part.get("id").and_then(|v| v.as_str()) == Some(f.vendor_part) {
                    part["type"] = serde_json::json!("subckt");
                    part["p"] = serde_json::json!({
                        "model": f.model,
                        "lib": f.file,
                        "pinout": f.device_pins.iter().map(|n| format!("{n}:l")).collect::<Vec<_>>().join(" "),
                        "pinmap": pinmap,
                    });
                }
            }
        }
    }
    let c = match bs_engine::load(&doc.to_string()) {
        Ok(c) => c,
        Err(d) => return fail(r, format!("fixture {} does not load: {}", f.name, d.iter().map(|x| x.message.clone()).collect::<Vec<_>>().join(" | "))),
    };
    let Some(p) = c.part(f.vendor_part) else { return fail(r, format!("fixture {} has no part {}", f.name, f.vendor_part)) };
    // pin mapping: model node k <- our pin named node_order[k]
    let mut nodes = vec![];
    for want in f.node_order {
        let Some(k) = f.device_pins.iter().position(|d| d == want) else {
            return fail(r, format!("{}: model node function {want} is not a pin of {} ({:?})", f.name, f.device, f.device_pins));
        };
        nodes.push(bs_engine::export::spice_net_name(&c, p.nets[k]));
    }
    let inst = format!("{}{}", f.letter, f.vendor_part.to_ascii_uppercase());
    r.ours_line = format!("{inst} {} {}", nodes.join(" "), f.model);
    let base = strip_part(&bs_engine::export::to_spice(&c), f.vendor_part);
    // vendor models run with ngspice's default tolerances, as Simulate runs them (some macromodels,
    // e.g. LM358/NS, stop with "timestep too small" at reltol 1e-6 in a direct run as well)
    let opts = "* default ngspice options";
    let ours_deck = if f.kind == "subckt" {
        match export_with_vendor(&c, None, Some(lib), None) {
            Ok(net) => {
                r.ours_line = net.lines().find(|l| l.starts_with('X')).unwrap_or("").to_string();
                format!("{net}{opts}\n{}\n.end\n", f.analysis)
            }
            Err(e) => return fail(r, format!("our vendor export failed: {e}")),
        }
    } else {
        format!("{base}{}\n* vendor model {} from {} (extracted, converted)\n{}\n{opts}\n{}\n.end\n", r.ours_line, f.model, f.file, r.model_text, f.analysis)
    };
    let direct_deck = format!("{base}{}\n.include \"{}\"\n{opts}\n{}\n.end\n", f.direct_line, path.to_string_lossy().replace('\\', "/"), f.analysis);
    if let Ok(dir) = std::env::var("BSPICE_VENDOR_DUMP") {
        let stem: String = f.model.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let _ = std::fs::write(Path::new(&dir).join(format!("{stem}.ours.cir")), &ours_deck);
        let _ = std::fs::write(Path::new(&dir).join(format!("{stem}.direct.cir")), &direct_deck);
    }
    let ours = match bs_ngspice::run_ngspice(&ours_deck, None) {
        Ok(w) => w,
        Err(e) => return fail(r, format!("ngspice rejects our converted netlist for {}: {} ({})", f.model, e.message, e.log.join(" | "))),
    };
    let direct = match bs_ngspice::run_ngspice(&direct_deck, None) {
        Ok(w) => w,
        Err(e) => return fail(r, format!("ngspice rejects the direct run of {} ({}): {} ({})", f.model, f.file, e.message, e.log.join(" | "))),
    };
    if !f.analysis.starts_with(".op") && (ours.x.len() < 2 || direct.x.len() < 2) {
        return fail(r, format!("{}: the analysis `{}` produced {} / {} points (ours / direct); nothing to compare.", f.name, f.analysis, ours.x.len(), direct.x.len()));
    }
    let mut all = true;
    for s in f.signals {
        let (Some(a), Some(b)) = (ours.get(s), direct.get(s)) else {
            all = false;
            r.signals.push(VendorSignal { name: s.to_string(), max_abs: f64::NAN, ..Default::default() });
            continue;
        };
        // dc sweeps may run downward: sort both on x
        let sorted = |x: &[f64], y: &[f64]| -> (Vec<f64>, Vec<f64>) {
            let mut idx: Vec<usize> = (0..x.len()).collect();
            idx.sort_by(|&i, &j| x[i].partial_cmp(&x[j]).unwrap_or(std::cmp::Ordering::Equal));
            (idx.iter().map(|&i| x[i]).collect(), idx.iter().map(|&i| y[i]).collect())
        };
        let (oxs, oys) = sorted(&ours.x, &a.values);
        let (dxs, dys) = sorted(&direct.x, &b.values);
        let g = union_grid(&oxs, &dxs);
        let (ya, yb): (Vec<f64>, Vec<f64>) = if ours.x.is_empty() {
            (a.values.clone(), b.values.clone())
        } else {
            (g.iter().map(|&x| interp(&oxs, &oys, x)).collect(), g.iter().map(|&x| interp(&dxs, &dys, x)).collect())
        };
        let st = stats(if g.is_empty() { &[0.0] } else { &g }, &ya, &yb);
        let floor: f64 = if s.starts_with("I(") { 1e-12 } else { 1e-9 };
        let pass = st.max_abs <= floor.max(VENDOR_REL * st.range.max(st.max_ref));
        all &= pass;
        if r.plot.is_none() && !g.is_empty() {
            r.plot = Some((g.clone(), ya.clone(), yb.clone(), s.to_string()));
        }
        r.signals.push(VendorSignal { name: s.to_string(), max_abs: st.max_abs, range: st.range, pass });
    }
    r.pass = all && !r.signals.is_empty();
    r
}

pub fn run_all(lib: &Path) -> Vec<VendorResult> {
    fixtures().iter().map(|f| run_fixture(lib, f)).collect()
}

pub fn text_table(rs: &[VendorResult]) -> String {
    let mut s = String::from("model                                               signal      max |ours - direct|   range         result\n");
    for r in rs {
        if let Some(e) = &r.error {
            s.push_str(&format!("{:<52}{:<12}{}  FAIL\n", r.name, "-", e));
            continue;
        }
        for v in &r.signals {
            s.push_str(&format!("{:<52}{:<12}{:<22}{:<14}{}\n", r.name, v.name, format!("{:.3e}", v.max_abs), format!("{:.3e}", v.range), if v.pass { "PASS" } else { "FAIL" }));
        }
    }
    s
}

pub fn html(rs: &[VendorResult]) -> String {
    let mut h = page_head("BetterSPICE vendor-model check");
    let (_, nv) = crate::versions();
    let pass = rs.iter().filter(|r| r.pass).count();
    h.push_str("<main><h1>Vendor-model check</h1>");
    h.push_str(&format!(
        "<div class=\"sub\">Generated {} · {} · models from KiCad-Spice-Library · {} / {} pass</div>",
        now_utc(),
        esc(&nv),
        pass,
        rs.len()
    ));
    h.push_str("<p>Each model is used in a small circuit through our vendor path (file read with encoding detection, the named <code>.model</code> / <code>.subckt</code> extracted with its dependencies, LTspice-only parameters removed, <code>ako:</code> expanded, our DEVICES.md pins mapped to the model's node order) and compared with a direct ngspice run that <code>.include</code>s the untouched vendor file with a hand-written instance line. Both run in ngspice, so they must agree to numerical noise: tolerance 1e-6 of the signal range.</p>");
    h.push_str("<table><tr><th>fixture</th><th>file</th><th>analysis</th><th>signals</th><th>worst |ours − direct|</th><th>result</th></tr>");
    for r in rs {
        let worst = r.signals.iter().map(|s| s.max_abs).fold(0.0f64, f64::max);
        h.push_str(&format!(
            "<tr><td>{}</td><td class=\"sub\">{}</td><td>{}</td><td>{}</td><td class=\"n\">{}</td><td>{}</td></tr>",
            esc(&r.name),
            esc(&r.file),
            esc(&r.analysis),
            esc(&r.signals.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", ")),
            match &r.error {
                Some(e) => esc(e),
                None => format!("{worst:.3e}"),
            },
            if r.pass { "<span class=\"pass\">PASS</span>" } else { "<span class=\"fail\">FAIL</span>" }
        ));
    }
    h.push_str("</table>");
    for r in rs {
        h.push_str(&format!("<h2>{}</h2><div class=\"kv\"><div>our instance</div><div><code>{}</code></div><div>direct instance</div><div><code>{}</code></div></div>", esc(&r.name), esc(&r.ours_line), esc(&r.direct_line)));
        if let Some((x, a, b, s)) = &r.plot {
            let (dx, dy) = crate::compare::decimate(x, &[a, b], 300);
            let logx = false;
            h.push_str(&format!(
                "<div class=\"plot\">{}</div>",
                chart(
                    &[
                        Trace { x: &dx, y: &dy[0], color: "var(--tr1)", dashed: false, width: 2.0, label: "our vendor path" },
                        Trace { x: &dx, y: &dy[1], color: "var(--ng)", dashed: true, width: 1.2, label: "direct ngspice" },
                    ],
                    &Axes { log_x: logx, x_unit: if r.analysis.starts_with(".tran") { "s" } else { "V" }, y_unit: if s.starts_with("I(") { "A" } else { "V" }, title: s, ..Axes::default() }
                )
            ));
        }
        h.push_str(&format!("<details><summary>Extracted and converted model text</summary><pre>{}</pre></details>", esc(&r.model_text)));
    }
    h.push_str("</main></body></html>\n");
    h
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_kicad_library_of_the_installed_model_library_is_found() {
        let d = std::env::temp_dir().join(format!("bs-kicadlib-{}", std::process::id()));
        let lib = d.join("sources").join("models").join("KiCad-Spice-Library");
        std::fs::create_dir_all(lib.join("Models")).unwrap();
        // default_library() puts BSPICE_MODELS first among these roots (no env change here: tests run in parallel)
        let found = super::library_in(vec![std::env::temp_dir().join("bs-no-such-root"), d.clone()]);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(found.as_deref(), Some(lib.as_path()));
    }
    use super::*;

    #[test]
    fn a_comment_written_on_the_subckt_line_is_dropped() {
        let text = ".SUBCKT LM317 1 2 3 **Changes my be required on this line**\nR1 1 2 1k\n.ENDS LM317 **changes may be required on this line**\n.subckt AMP in out PARAMS: g={2 * 3}\n.ends\n";
        let l = logical_lines(text);
        assert_eq!(l[0].1, ".SUBCKT LM317 1 2 3");
        assert_eq!(l[2].1, ".ENDS LM317");
        assert_eq!(l[3].1, ".subckt AMP in out PARAMS: g={2 * 3}");
        let blocks = extract(text, "LM317", "lm317.sub").unwrap();
        assert!(blocks.concat().contains(".SUBCKT LM317 1 2 3") && !blocks.concat().contains("Changes"));
    }

    #[test]
    fn extract_with_dependencies_and_conversion() {
        let lib = "* test\r\n.model DX D(IS=1e-14)\r\n.SUBCKT FOO 1 2\r\nD1 1 2 DX\r\nX1 1 2 BAR\r\n.ENDS\r\n.subckt BAR a b\r\nR1 a b 1k\r\n.ends BAR\r\n.model Q1 NPN(IS=1e-14 BF=100\r\n+ mfg=Acme Vceo=40)\r\n.model Q2 ako: Q1 NPN Vceo=30\r\n";
        let text = lib.replace("\r\n", "\n");
        let l = extract(&text, "foo", "t.lib").unwrap();
        let joined = l.join("\n").to_ascii_lowercase();
        assert!(joined.contains(".model dx") && joined.contains(".subckt bar") && joined.contains(".subckt foo"), "{joined}");
        let q = convert(&extract(&text, "Q2", "t.lib").unwrap());
        let qj = q.join("\n");
        assert!(!qj.to_ascii_lowercase().contains("mfg") && !qj.to_ascii_lowercase().contains("vceo"), "{qj}");
        assert!(qj.contains(".model Q2 NPN"), "{qj}");
        assert!(extract(&text, "nothere", "t.lib").unwrap_err().contains("no .model or .subckt named nothere"));
        assert_eq!(rkm(".model Dk d Ron=5k7 Vfwd=0.8"), ".model Dk d Ron=5.7k Vfwd=0.8");
        assert_eq!(rkm("Vr=2.5+dt*(95u-dt*2u6)"), "Vr=2.5+dt*(95u-dt*2.6u)");
        assert_eq!(rkm("R1 a b 4R7"), "R1 a b 4.7");
        let p = convert(&[".param Vr=2.5+dt*(95u-dt*2u6) dt=temp-10".to_string()]);
        assert_eq!(p, vec![".param dt=temper-10".to_string(), ".param Vr=2.5+dt*(95u-dt*2.6u)".to_string()]);
    }
}
