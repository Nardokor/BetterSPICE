//! Tolerant SPICE library parser.
//!
//! Reads any SPICE-family model file (ngspice, PSpice / TINA / TI, LTspice, HSPICE), whatever the
//! encoding, into logical cards (continuation lines joined, comments removed, original line numbers
//! kept), and indexes every `.model` and `.subckt` with its file and line. `.include` / `.lib file`
//! references are resolved (relative to the including file, then the search directories), HSPICE
//! `.lib name` ... `.endl` sections are recorded, and encrypted content (PSpice `$CDNENCSTART`,
//! LTspice "Encrypted File", HSPICE `.protect`, SIMetrix `?@@--START ENCRYPTION`) is detected and never parsed.
//!
//! Nothing is fatal: every problem becomes a [`Diag`] naming the file, line, construct and model.

use crate::text::{decode, Encoding};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- diagnostics

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// One problem with a model, always with the place and the construct.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Diag {
    pub severity: Severity,
    /// E_MODEL (unsupported / broken construct), E_PARSE (malformed card), E_INCLUDE (missing file),
    /// E_ENCRYPTED, W_CONVERT (a construct was rewritten approximately), ...
    pub code: String,
    /// One direct sentence.
    pub message: String,
    /// File path as given / resolved (forward slashes).
    pub file: String,
    /// 1-based line of the card (first physical line).
    pub line: usize,
    /// The construct, verbatim and shortened (`LAPLACE {V(1)} = {1/(s+1)}`, `A1 ... DFLOP`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub construct: String,
    /// The model or subcircuit it belongs to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

impl Diag {
    pub fn new(severity: Severity, code: &str, message: impl Into<String>, file: &str, line: usize) -> Diag {
        Diag { severity, code: code.into(), message: message.into(), file: file.replace('\\', "/"), line, construct: String::new(), model: String::new() }
    }
    pub fn construct(mut self, c: &str) -> Diag {
        self.construct = shorten(c, 160);
        self
    }
    pub fn model(mut self, m: &str) -> Diag {
        self.model = m.to_string();
        self
    }
    /// `file:line: message (construct)`.
    pub fn text(&self) -> String {
        let mut s = format!("{}:{}: {}", self.file, self.line, self.message);
        if !self.construct.is_empty() && !self.message.contains(&self.construct) {
            s.push_str(&format!(" [{}]", self.construct));
        }
        s
    }
}

pub fn shorten(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n).collect();
        t.push('…');
        t
    }
}

// ---------------------------------------------------------------- cards

/// One logical card: continuation lines joined with a space, comments stripped.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// Index into [`Library::files`].
    pub file: usize,
    /// 1-based line of the first physical line.
    pub line: usize,
    pub text: String,
}

/// Dialect features seen in a file (a file can mix them; TI "PSpice for TI" files are LTspice-safe).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Features {
    pub pspice: u32,
    pub ltspice: u32,
    pub hspice: u32,
}

impl Features {
    /// "pspice" / "ltspice" / "hspice" / "generic": the strongest signal.
    pub fn dialect(&self) -> &'static str {
        let m = self.pspice.max(self.ltspice).max(self.hspice);
        if m == 0 {
            "generic"
        } else if m == self.pspice {
            "pspice"
        } else if m == self.ltspice {
            "ltspice"
        } else {
            "hspice"
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileInfo {
    pub path: PathBuf,
    /// Path for messages (forward slashes).
    pub display: String,
    pub encoding: Encoding,
    /// `(line, marker)` when the whole file is encrypted (LTspice "Encrypted File").
    pub encrypted: Option<(usize, String)>,
    pub features: Features,
    pub cards: usize,
}

/// `key[=value]` of a `.model` or `.subckt` parameter list. Keys are lower case.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub key: String,
    pub value: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ModelDef {
    pub name: String,
    /// Upper case: D, NPN, PNP, NMOS, PMOS, NJF, PJF, VDMOS, SW, CSW, VSWITCH, ISWITCH, R, C, L, ...
    pub mtype: String,
    pub params: Vec<Param>,
    /// PSpice `AKO:<base>`.
    pub ako: Option<String>,
    pub file: usize,
    pub line: usize,
    /// The whole logical card (for emitting).
    pub card: String,
    pub encrypted: bool,
    pub section: Option<String>,
    /// Defined inside this subcircuit (index into [`Library::subckts`]).
    pub parent: Option<usize>,
}

impl ModelDef {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.params.iter().rev().find(|p| p.key == key).and_then(|p| p.value.as_deref())
    }
    pub fn has(&self, key: &str) -> bool {
        self.params.iter().any(|p| p.key == key)
    }
    /// LEVEL as a number (None when absent or not numeric).
    pub fn level(&self) -> Option<f64> {
        self.get("level").and_then(crate::text::spice_num)
    }
}

#[derive(Clone, Debug)]
pub struct SubcktDef {
    pub name: String,
    pub pins: Vec<String>,
    /// PSpice `OPTIONAL:` pins with their default nets.
    pub optional: Vec<(String, String)>,
    pub params: Vec<Param>,
    pub header: String,
    /// Body cards (between `.subckt` and `.ends`, nested definitions included).
    pub body: Vec<Card>,
    pub file: usize,
    pub line: usize,
    pub end_line: usize,
    /// `(line, marker)` of the encrypted block inside, if any.
    pub encrypted: Option<(usize, String)>,
    pub section: Option<String>,
    pub parent: Option<usize>,
}

/// Every definition of a set of files.
#[derive(Default, Debug)]
pub struct Library {
    pub files: Vec<FileInfo>,
    pub models: Vec<ModelDef>,
    pub subckts: Vec<SubcktDef>,
    /// Top-level `.param` / `.func` / `.csparam` cards (subcircuits may use them).
    pub globals: Vec<Card>,
    /// Top-level `.include` / `.lib` references that could not be resolved, and all other problems.
    pub diags: Vec<Diag>,
    /// Extra directories searched for `.include` / `.lib` targets (LTspice `lib/sub`, `lib/cmp`, ...).
    pub search: Vec<PathBuf>,
    model_idx: HashMap<String, Vec<usize>>,
    subckt_idx: HashMap<String, Vec<usize>>,
    loaded: HashMap<PathBuf, usize>,
    /// Files loaded by [`Library::load_implicit`] (LTspice's standard.* libraries).
    implicit: Vec<usize>,
    implicit_tried: bool,
    /// Dependency resolution (`deck::closure_full`): files loaded because a definition used a name its own file and
    /// includes do not define (file -> how it was found), and which file supplies each such name (`m:`/`s:` + lower-case
    /// name -> file). Definitions in these files are only used through `dep_binds`, never by a plain name lookup.
    pub dep_files: HashMap<usize, String>,
    pub dep_binds: HashMap<String, usize>,
    /// Names the resolver already searched for without success (not searched again).
    pub dep_failed: std::collections::HashSet<String>,
    /// `.lib <file> <section>` cards (HP3): (file of the card, the section of that file the card sits in (lower case),
    /// the file it names, the section it selects (lower case)). Only the selected section of a file is read, as in
    /// ngspice and HSPICE, so a name defined in several sections resolves to the selected one ([`Library::find_model_sec`]).
    pub lib_selects: Vec<(usize, Option<String>, usize, String)>,
    /// The section (lower case) of each top-level card written inside a `.lib <name>` ... `.endl` block: (file, line).
    card_sections: HashMap<(usize, usize), String>,
}

/// Split one physical text into logical cards: (line, text). Handles `+` continuation (also after
/// interleaved comment lines), `*` / `;` / `//` / ` $ ` comments, and encrypted blocks (returned as a
/// single `$ENCRYPTED <marker>` card at the start line).
pub fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut in_enc = false;
    let mut in_protect = false;
    // ICAP/Intusoft libraries (KiCad's Digital Logic/*.LIB) continue the `*FAMILY TTLin ...` metadata comment
    // with `+ TTLout ...` lines; those belong to the comment, not to the `.subckt` card above it
    let mut meta_comment = false;
    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let t = raw.trim_start_matches('\u{feff}');
        let trimmed = t.trim();
        let upper = trimmed.to_ascii_uppercase();
        if in_enc {
            if upper.starts_with("$CDNENCFINISH") || upper.starts_with("?@@--END ENCRYPTION") {
                in_enc = false;
            }
            continue;
        }
        if in_protect {
            if upper.starts_with(".UNPROT") {
                in_protect = false;
            }
            continue;
        }
        if upper.starts_with("$CDNENCSTART") {
            in_enc = true;
            out.push((ln, format!("$ENCRYPTED {}", trimmed.split_whitespace().next().unwrap_or("$CDNENCSTART"))));
            continue;
        }
        if upper.starts_with("?@@--START ENCRYPTION") {
            in_enc = true;
            out.push((ln, "$ENCRYPTED SIMetrix".into()));
            continue;
        }
        if upper.starts_with(".PROT") {
            in_protect = true;
            out.push((ln, "$ENCRYPTED .protect".into()));
            continue;
        }
        if trimmed.starts_with('*') {
            meta_comment = upper.starts_with("*FAMILY");
            if let Some(card) = star_define(trimmed) {
                out.push((ln, card));
            }
            continue;
        }
        if meta_comment && trimmed.starts_with('+') {
            continue;
        }
        meta_comment = false;
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let body = strip_inline_comment(trimmed);
        if body.trim().is_empty() {
            continue;
        }
        // `.ENDS.SUBCKT X ...` (two cards glued by a vendor export), `.ENDS*////` (glued comment)
        let lb = body.to_ascii_lowercase();
        if lb.starts_with(".ends") {
            if let Some(p) = lb.find('*') {
                out.push((ln, body[..p].trim().to_string()));
                continue;
            }
        }
        // `.SUBCKT LM317 1 2 3 **Changes may be required on this line**` (a comment written on the header: ngspice takes
        // its words for nodes, and the catalog took them for pins)
        if lb.starts_with(".subckt") {
            if let Some(p) = star_comment_at(&body) {
                out.push((ln, body[..p].trim().to_string()));
                continue;
            }
        }
        if lb.starts_with(".ends") {
            if let Some(p) = lb[5..].find(".subckt") {
                let p = p + 5;
                out.push((ln, body[..p].trim().to_string()));
                out.push((ln, body[p..].trim().to_string()));
                continue;
            }
        }
        if let Some(rest) = body.strip_prefix('+') {
            if let Some(last) = out.last_mut() {
                if !last.1.starts_with("$ENCRYPTED") {
                    last.1.push(' ');
                    last.1.push_str(rest.trim());
                    continue;
                }
            }
            // a stray continuation: keep as its own card
            out.push((ln, rest.trim().to_string()));
            continue;
        }
        out.push((ln, body.trim_end().to_string()));
    }
    out
}

/// `*DEFINE {RTF}=33.89473684K` -> `.param RTF=33.89473684K`. The IBIS-to-SPICE translator of the Micro-Cap / Kraus IBIS1
/// libraries (ESC2OW ..., 29 catalog entries) writes a parameter the body uses (`{RTF}`) only in such a comment line;
/// Micro-Cap reads it as a definition. Only the exact form `{name}=value` (one token) is taken.
fn star_define(card: &str) -> Option<String> {
    let rest = card.trim_start_matches('*').trim_start();
    if rest.len() < 7 || !rest.is_char_boundary(6) || !rest[..6].eq_ignore_ascii_case("define") || !rest[6..].starts_with(char::is_whitespace) {
        return None;
    }
    let inner = rest[6..].trim().strip_prefix('{')?;
    let (name, val) = inner.split_once('}')?;
    let val = val.trim_start().strip_prefix('=')?.trim();
    let ok_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (ok_name && !val.is_empty() && !val.contains(char::is_whitespace)).then(|| format!(".param {name}={val}"))
}

/// Byte index of a `*` that starts a word outside braces, parentheses and quotes (a comment written on a `.subckt` card).
fn star_comment_at(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut quote) = (0i32, None::<u8>);
    for i in 0..b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'{' | b'(' => depth += 1,
            b'}' | b')' => depth -= 1,
            b'*' if depth <= 0 && i > 0 && (b[i - 1] == b' ' || b[i - 1] == b'\t') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Remove `;` comments, ` $ ` HSPICE comments and `//` comments outside quotes and braces.
fn strip_inline_comment(s: &str) -> &str {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    for i in 0..b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'"' => quote = Some(c),
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b';' if depth <= 0 => return &s[..i],
            b'$' if depth <= 0 && i > 0 && (b[i - 1] == b' ' || b[i - 1] == b'\t') && (i + 1 == b.len() || b[i + 1] == b' ' || b[i + 1] == b'\t') => return &s[..i],
            b'/' if depth <= 0 && i + 1 < b.len() && b[i + 1] == b'/' && (i == 0 || b[i - 1] == b' ' || b[i - 1] == b'\t') => return &s[..i],
            _ => {}
        }
    }
    s
}

/// Split on whitespace and commas outside `{}`, `()`, `[]` and quotes; `a = b` is joined to `a=b`.
pub fn split_tokens(s: &str) -> Vec<String> {
    // normalise spaces around '=' at depth 0 (and inside parens of a model list)
    let mut norm = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            norm.push(c);
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                norm.push(c);
            }
            '{' | '(' | '[' => {
                depth += 1;
                norm.push(c);
            }
            '}' | ')' | ']' => {
                depth -= 1;
                norm.push(c);
            }
            '=' if depth <= 0 => {
                while norm.ends_with(' ') || norm.ends_with('\t') {
                    norm.pop();
                }
                norm.push('=');
                i += 1;
                while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
                    i += 1;
                }
                continue;
            }
            _ => norm.push(c),
        }
        i += 1;
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in norm.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                cur.push(c);
            }
            '{' | '(' | '[' => {
                depth += 1;
                cur.push(c);
            }
            '}' | ')' | ']' => {
                depth -= 1;
                cur.push(c);
            }
            ' ' | '\t' | ',' if depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Parse a parameter token list (`IS=1e-14 N=1.8 pchan`) into params.
pub fn parse_params(tokens: &[String]) -> Vec<Param> {
    let mut v = Vec::new();
    // a group inside the card, `LEVEL=1 (VTO=0.4 LOT=0.025 DEV=0.002) GAMMA=0.85` (IPS1011): its parameters are the card's
    let group = |t: &String| t.starts_with('(') && t.ends_with(')') && t.matches('=').count() > 1 && t.contains(char::is_whitespace);
    let tokens: Vec<String> = tokens.iter().flat_map(|t| if group(t) { split_tokens(&t[1..t.len() - 1]) } else { vec![t.clone()] }).collect();
    for t in &tokens {
        // the parentheses of a `.model NAME TYPE(...)` group, not those of an expression value
        // (`cap=eps*S/(Xo+(d/epsR))` lost its closing pair)
        // a stray `=` before a name (`+ =rs=0.03513`, General Semiconductor rectifiers)
        let t = if t.starts_with('=') && t[1..].contains('=') { &t[1..] } else { t.as_str() };
        let mut t = t.trim_start_matches('(');
        while t.ends_with(')') && t.matches(')').count() > t.matches('(').count() {
            t = &t[..t.len() - 1];
        }
        if t.is_empty() {
            continue;
        }
        match t.split_once('=') {
            Some((k, val)) => v.push(Param { key: k.trim().to_ascii_lowercase(), value: Some(val.trim().to_string()) }),
            None => {
                // PSpice tolerances (DEV=5% / LOT/GAUSS) after a value: attach as a flag
                v.push(Param { key: t.to_ascii_lowercase(), value: None })
            }
        }
    }
    v
}

/// The parameter text of a `.model` card after the type: strips one level of outer parentheses.
fn model_param_text(rest: &str) -> String {
    let r = rest.trim();
    if let Some(inner) = r.strip_prefix('(') {
        // find the matching close paren; anything after it is kept (rare vendor junk)
        let mut depth = 1i32;
        for (i, c) in inner.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let after = inner[i + 1..].trim();
                        return if after.is_empty() { inner[..i].to_string() } else { format!("{} {}", &inner[..i], after) };
                    }
                }
                _ => {}
            }
        }
        return inner.trim_end_matches(')').to_string();
    }
    loose_groups(r)
}

/// A group of assignments further along the card (`LEVEL=1 (VTO=0.4 LOT=0.025 DEV=0.002) GAMMA=0.85`, the IPS10xx and
/// VIPower models) without its brackets: PSpice reads the assignments, and as one token the group became the value of
/// the first of them.
fn loose_groups(r: &str) -> String {
    let c: Vec<char> = r.chars().collect();
    let mut out = String::with_capacity(r.len());
    let mut i = 0;
    while i < c.len() {
        // a bracket after a blank, not after `=` or an operator (`VTO = (1+2)`)
        let opens = c[i] == '(' && i > 0 && c[i - 1].is_whitespace() && !out.trim_end().ends_with(['=', '+', '-', '*', '/', ',', '(']);
        if opens {
            let mut depth = 0;
            let close = (i..c.len()).find(|&j| {
                depth += (c[j] == '(') as i32 - (c[j] == ')') as i32;
                depth == 0
            });
            if let Some(j) = close {
                let inner: String = c[i + 1..j].iter().collect();
                let key: String = inner.trim_start().chars().take_while(|x| x.is_ascii_alphanumeric() || *x == '_').collect();
                if !key.is_empty() && inner.trim_start()[key.len()..].trim_start().starts_with('=') {
                    out.push_str(&loose_groups(&inner));
                    out.push(' ');
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Parse `.model NAME [AKO:base] TYPE(params)` (the card text). Returns (name, type, ako, params).
pub fn parse_model_card(card: &str) -> Option<(String, String, Option<String>, Vec<Param>)> {
    let t = card.trim();
    let kw_end = t.find(char::is_whitespace)?;
    if !t[..kw_end].eq_ignore_ascii_case(".model") {
        return None;
    }
    let after = t[kw_end..].trim_start();
    let name_end = after.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(after.len());
    let name = after[..name_end].to_string();
    if name.is_empty() {
        return None;
    }
    let mut rest = after[name_end..].trim().to_string();
    // a card written `.model NAME (TYPE params)` (KiCad 7400.LIB and other vendor libraries): the model type is inside
    // the parentheses; read it, and drop the closing parenthesis with the parameter text
    let mut paren = rest.starts_with('(');
    if paren {
        rest = rest[1..].trim_start().to_string();
    }
    let mut ako = None;
    // `get`: byte 4 may fall inside a multi-byte character (Latin-1 / UTF-8 vendor files)
    if rest.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("ako:")) {
        let r = rest[4..].trim_start();
        let end = r.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(r.len());
        ako = Some(r[..end].to_string());
        rest = r[end..].trim_start().to_string();
        if rest.starts_with('(') {
            paren = true;
            rest = rest[1..].trim_start().to_string();
        }
    }
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
    let mtype = rest[..end].to_ascii_uppercase();
    if mtype.is_empty() && ako.is_none() {
        return None;
    }
    let mut ptext = model_param_text(&rest[end..]);
    if paren {
        ptext = ptext.trim_end().strip_suffix(')').unwrap_or(&ptext).trim_end().to_string();
    }
    // a stray `=` before a name (`n=1.713 =rs=0.03513`, General Semiconductor rectifiers) would glue the two parameters
    let ptext = {
        let c: Vec<char> = ptext.chars().collect();
        let mut out = String::with_capacity(ptext.len());
        for i in 0..c.len() {
            let stray = c[i] == '='
                && i > 0
                && c[i - 1].is_whitespace()
                && c.get(i + 1).map(|n| n.is_ascii_alphabetic() || *n == '_').unwrap_or(false)
                && c[i + 1..].iter().take_while(|x| !x.is_whitespace()).any(|x| *x == '=');
            if !stray {
                out.push(c[i]);
            }
        }
        out
    };
    let mut params = parse_params(&split_tokens(&ptext));
    // SPICE2 `BF 20 VA 50` (no `=`): ngspice pairs a bare name with the number after it
    let mut i = 0;
    while i + 1 < params.len() {
        let pair = params[i].value.is_none()
            && params[i].key.starts_with(|c: char| c.is_ascii_alphabetic())
            && params[i + 1].value.is_none()
            && crate::text::spice_num(&params[i + 1].key).is_some();
        if pair {
            let v = params.remove(i + 1).key;
            params[i].value = Some(v);
        }
        i += 1;
    }
    Some((name, mtype, ako, params))
}

/// Parse a `.subckt` header: (name, pins, optional pins, params).
pub fn parse_subckt_header(card: &str) -> Option<(String, Vec<String>, Vec<(String, String)>, Vec<Param>)> {
    let toks = split_tokens(card);
    if toks.len() < 2 {
        return None;
    }
    // a SIMetrix / Micro-Cap group of several parameters `{EO=??? EP=??? T=???}` is one token for split_tokens
    let toks: Vec<String> = toks
        .into_iter()
        .enumerate()
        .flat_map(|(i, t)| {
            let inner = t.strip_prefix('{').and_then(|x| x.strip_suffix('}'));
            match inner {
                Some(inner) if i >= 2 && inner.contains(' ') && inner.contains('=') && !inner.contains(['{', '(']) => split_tokens(inner).into_iter().map(|x| format!("{{{x}}}")).collect::<Vec<_>>(),
                _ => vec![t],
            }
        })
        .collect();
    let name = toks[1].clone();
    let mut pins = Vec::new();
    let mut optional = Vec::new();
    let mut params = Vec::new();
    let mut mode = 0; // 0 pins, 1 optional, 2 params
    for t in &toks[2..] {
        // SIMetrix / Micro-Cap `{RES=1K}` parameter groups
        let unbr;
        let t = if t.starts_with('{') && t.ends_with('}') && t.contains('=') && t[1..t.len() - 1].split_once('=').map(|(k, _)| !k.contains(['{', '('])).unwrap_or(false) {
            unbr = t[1..t.len() - 1].to_string();
            &unbr
        } else {
            t
        };
        let lower = t.to_ascii_lowercase();
        if lower == "params:" || lower == "param:" {
            mode = 2;
            continue;
        }
        if lower == "optional:" {
            mode = 1;
            continue;
        }
        if lower == "text:" {
            mode = 2;
            continue;
        }
        if let Some(rest) = lower.strip_prefix("params:") {
            mode = 2;
            if rest.is_empty() {
                continue;
            }
            params.extend(parse_params(&[t[7..].to_string()]));
            continue;
        }
        match mode {
            0 if !t.contains('=') => pins.push(t.clone()),
            1 if t.contains('=') => {
                let (a, b) = t.split_once('=').unwrap();
                optional.push((a.to_string(), b.to_string()));
            }
            _ => {
                mode = 2;
                params.extend(parse_params(&[t.clone()]));
            }
        }
    }
    // SIMetrix `params: N 10 Ae 31e-6`: a name followed by its value, without `=`
    let mut i = 0;
    while i + 1 < params.len() {
        let pair = params[i].value.is_none()
            && params[i].key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && params[i + 1].value.is_none()
            && crate::text::spice_num(&params[i + 1].key).is_some();
        if pair {
            let v = params.remove(i + 1).key;
            params[i].value = Some(v);
        }
        i += 1;
    }
    Some((name, pins, optional, params))
}

fn first_word_lower(s: &str) -> String {
    let w = s.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if w.starts_with('.') {
        // `.ENDS*////` (comment glued to the keyword)
        let end = w[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(|p| p + 1).unwrap_or(w.len());
        return w[..end].to_string();
    }
    w
}

/// Feature signals of one card (for the dialect vote).
fn vote(text: &str, f: &mut Features) {
    let l = text.to_ascii_lowercase();
    if l.contains("params:") || l.contains(" value=") || l.contains(" value {") || l.contains(" table ") || l.contains("vswitch") || l.contains("ako:") || l.contains("t_abs") || l.contains("laplace") {
        f.pspice += 1;
    }
    if l.contains("rser=") || l.contains("cpar=") || l.contains("rpar=") || l.contains("vdmos") || l.contains("uplim(") || l.contains("dnlim(") || (l.starts_with('a') && (l.contains(" dflop") || l.contains(" and ") || l.contains(" schmitt"))) {
        f.ltspice += 1;
    }
    if l.contains('\'') && l.contains('=') && !l.starts_with(".model") || l.starts_with(".endl") || l.starts_with(".protect") {
        f.hspice += 1;
    }
}

impl Library {
    pub fn new() -> Library {
        Library::default()
    }

    /// Library with the given include search directories.
    pub fn with_search(dirs: Vec<PathBuf>) -> Library {
        Library { search: dirs, ..Library::default() }
    }

    /// Read and parse a file (and everything it includes). Returns the file index, or None when it
    /// cannot be read (an E_FILE diag is recorded).
    pub fn load_file(&mut self, path: &Path) -> Option<usize> {
        self.load_file_depth(path, 0)
    }

    fn load_file_depth(&mut self, path: &Path, depth: usize) -> Option<usize> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(&i) = self.loaded.get(&key) {
            return Some(i);
        }
        let display = path.to_string_lossy().replace('\\', "/");
        let raw = match std::fs::read(path) {
            Ok(r) => r,
            Err(e) => {
                self.diags.push(Diag::new(Severity::Error, "E_FILE", format!("Cannot read {display}: {e}."), &display, 0));
                return None;
            }
        };
        let (text, enc) = decode(&raw);
        let idx = self.add_text(path.to_path_buf(), &text, enc);
        self.loaded.insert(key, idx);
        if depth < 8 {
            self.resolve_includes(idx, depth);
        }
        Some(idx)
    }

    /// Parse text that did not come from disk (tests, pasted models). `path` is used for messages and
    /// for resolving relative includes.
    pub fn load_text(&mut self, path: &Path, text: &str) -> usize {
        let idx = self.add_text(path.to_path_buf(), text, Encoding::Utf8);
        self.resolve_includes(idx, 0);
        idx
    }

    fn add_text(&mut self, path: PathBuf, text: &str, enc: Encoding) -> usize {
        let fid = self.files.len();
        let display = path.to_string_lossy().replace('\\', "/");
        let head: String = text.chars().take(4000).collect::<String>().to_ascii_lowercase();
        let file_enc = if head.contains("ltspice encrypted file") {
            let line = text.lines().position(|l| l.to_ascii_lowercase().contains("ltspice encrypted file")).unwrap_or(0) + 1;
            Some((line, "LTspice Encrypted File".to_string()))
        } else {
            None
        };
        self.files.push(FileInfo { path, display: display.clone(), encoding: enc, encrypted: file_enc.clone(), features: Features::default(), cards: 0 });
        if let Some((line, m)) = &file_enc {
            self.diags.push(
                Diag::new(Severity::Info, "E_ENCRYPTED", format!("{display} is an LTspice encrypted file. Its models cannot be read or converted."), &display, *line)
                    .construct(m),
            );
            // Encrypted LTspice files carry only hex: nothing to index. The catalog still lists the
            // names it found in clear text (rare); they are reported encrypted by the harness.
            return fid;
        }
        let cards = logical_lines(text);
        self.files[fid].cards = cards.len();
        let mut feats = Features::default();
        // stack of open subckts (indices into self.subckts)
        let mut stack: Vec<usize> = Vec::new();
        // Files with fewer .ends than .subckt (vendor exports that drop .ends): a new .subckt
        // closes the open one instead of nesting inside it.
        let n_sub = cards.iter().filter(|(_, t)| matches!(first_word_lower(t).as_str(), ".subckt" | ".subcircuit")).count();
        let n_end = cards.iter().filter(|(_, t)| matches!(first_word_lower(t).as_str(), ".ends" | ".endsubckt" | ".eom")).count();
        let implicit_ends = n_end < n_sub;
        let mut section: Option<String> = None;
        for (line, t) in cards {
            vote(&t, &mut feats);
            let w = first_word_lower(&t);
            if t.starts_with("$ENCRYPTED") {
                let marker = t.get("$ENCRYPTED ".len()..).unwrap_or("").to_string();
                if let Some(&s) = stack.last() {
                    if self.subckts[s].encrypted.is_none() {
                        self.subckts[s].encrypted = Some((line, marker.clone()));
                    }
                    for &a in &stack {
                        self.subckts[a].body.push(Card { file: fid, line, text: t.clone() });
                    }
                } else {
                    self.diags.push(
                        Diag::new(Severity::Info, "E_ENCRYPTED", format!("Encrypted block ({marker}) outside any .subckt in {display}."), &display, line).construct(&marker),
                    );
                }
                continue;
            }
            let c0 = t.chars().next().unwrap_or(' ');
            if !(c0.is_ascii_alphabetic() || c0 == '.' || c0 == '_') {
                self.diags.push(Diag::new(Severity::Warning, "E_PARSE", format!("Line is not a SPICE card (starts with `{c0}`). Ignored."), &display, line).construct(&t));
                continue;
            }
            match w.as_str() {
                ".subckt" | ".subcircuit" => {
                    if implicit_ends {
                        if let Some(open) = stack.pop() {
                            let sd = &mut self.subckts[open];
                            sd.end_line = line;
                            let msg = format!(".subckt {} has no .ends before the next .subckt at line {line} ({} has {n_sub} .subckt and {n_end} .ends). Closed there.", sd.name, display);
                            self.diags.push(Diag::new(Severity::Warning, "E_PARSE", msg, &display, sd.line).construct(&sd.header).model(&sd.name));
                            stack.clear();
                        }
                    }
                    let parent = stack.last().copied();
                    // every enclosing body holds a nested definition whole: deck::closure emits a nested
                    // subcircuit inside its parent's body, and with only the header and `.ends` there the nested
                    // subcircuits came out empty (Micro-Cap Rohm BD47xx `comp1` / `comp2`, ...)
                    for &a in &stack {
                        self.subckts[a].body.push(Card { file: fid, line, text: t.clone() });
                    }
                    match parse_subckt_header(&t) {
                        Some((name, pins, optional, params)) => {
                            let i = self.subckts.len();
                            self.subckts.push(SubcktDef {
                                name: name.clone(),
                                pins,
                                optional,
                                params,
                                header: t.clone(),
                                body: vec![],
                                file: fid,
                                line,
                                end_line: 0,
                                encrypted: None,
                                section: section.clone(),
                                parent,
                            });
                            self.subckt_idx.entry(name.to_ascii_lowercase()).or_default().push(i);
                            stack.push(i);
                        }
                        None => self.diags.push(Diag::new(Severity::Error, "E_PARSE", format!(".subckt card without a name in {display}."), &display, line).construct(&t)),
                    }
                }
                ".ends" | ".endsubckt" | ".eom" => match stack.pop() {
                    Some(s) => {
                        self.subckts[s].end_line = line;
                        for &a in &stack {
                            self.subckts[a].body.push(Card { file: fid, line, text: t.clone() });
                        }
                    }
                    None => self.diags.push(Diag::new(Severity::Warning, "E_PARSE", format!(".ends without an open .subckt in {display}. Ignored."), &display, line).construct(&t)),
                },
                ".model" => {
                    let parent = stack.last().copied();
                    for &a in &stack {
                        self.subckts[a].body.push(Card { file: fid, line, text: t.clone() });
                    }
                    match parse_model_card(&t) {
                        Some((name, mtype, ako, params)) => {
                            let i = self.models.len();
                            let enc = parent.map(|p| self.subckts[p].encrypted.is_some()).unwrap_or(false);
                            self.models.push(ModelDef { name: name.clone(), mtype, params, ako, file: fid, line, card: t.clone(), encrypted: enc, section: section.clone(), parent });
                            self.model_idx.entry(name.to_ascii_lowercase()).or_default().push(i);
                        }
                        None => self.diags.push(
                            Diag::new(Severity::Error, "E_PARSE", format!(".model card in {display} has no name or type."), &display, line).construct(&t),
                        ),
                    }
                }
                ".lib" if stack.is_empty() => {
                    let toks = split_tokens(&t);
                    if toks.len() == 2 && !looks_like_file(&toks[1]) {
                        section = Some(toks[1].clone());
                    } else {
                        if let Some(sec) = &section {
                            self.card_sections.insert((fid, line), sec.to_ascii_lowercase());
                        }
                        self.globals.push(Card { file: fid, line, text: t.clone() });
                    }
                }
                ".endl" if stack.is_empty() => section = None,
                ".param" | ".func" | ".csparam" | ".include" | ".inc" | ".lib" | ".options" | ".option" | ".global" if stack.is_empty() => {
                    if let Some(sec) = &section {
                        self.card_sections.insert((fid, line), sec.to_ascii_lowercase());
                    }
                    self.globals.push(Card { file: fid, line, text: t.clone() })
                }
                _ => {
                    for &a in &stack {
                        self.subckts[a].body.push(Card { file: fid, line, text: t.clone() });
                    }
                }
            }
        }
        for s in stack {
            let sd = &mut self.subckts[s];
            sd.end_line = usize::MAX;
            let msg = format!(".subckt {} in {} has no matching .ends (file ends inside it).", sd.name, display);
            self.diags.push(Diag::new(Severity::Warning, "E_PARSE", msg, &display, sd.line).construct(&sd.header).model(&sd.name));
        }
        self.files[fid].features = feats;
        fid
    }

    fn resolve_includes(&mut self, fid: usize, depth: usize) {
        let incs: Vec<Card> = self
            .globals
            .iter()
            .filter(|c| c.file == fid)
            .filter(|c| matches!(first_word_lower(&c.text).as_str(), ".include" | ".inc" | ".lib"))
            .cloned()
            .collect();
        for c in incs {
            let toks = split_tokens(&c.text);
            let Some(target) = toks.get(1) else { continue };
            let target = target.trim_matches(|ch| ch == '"' || ch == '\'');
            match self.find_include(fid, target) {
                Some(p) => {
                    let t = self.load_file_depth(&p, depth + 1);
                    // `.lib <file> <section>`: which section of the file this card reads (HP3)
                    if let (Some(t), Some(sec)) = (t, lib_section(&c.text)) {
                        let within = self.card_sections.get(&(c.file, c.line)).cloned();
                        self.select_section(c.file, within, t, &sec);
                    }
                }
                None => {
                    let disp = self.files[fid].display.clone();
                    let d = if self.names_here(fid, target) {
                        Diag::new(Severity::Warning, "E_INCLUDE", format!("Included file `{target}` was not found next to {disp} or in the search directories."), &disp, c.line)
                    } else {
                        Diag::new(Severity::Warning, "E_INCLUDE", format!("Included file `{target}` is not on this computer. It is not read."), &disp, c.line)
                    };
                    self.diags.push(d.construct(&c.text));
                }
            }
        }
    }

    /// The folders an include of the file `fid` is looked for in: its own, then the search directories.
    fn include_dirs(&self, fid: usize) -> Vec<PathBuf> {
        self.files[fid].path.parent().map(Path::to_path_buf).into_iter().chain(self.search.iter().cloned()).collect()
    }

    /// Whether an include target of the file `fid` can be a file of this computer or of its folders' (`local.rs`).
    pub(crate) fn names_here(&self, fid: usize, target: &str) -> bool {
        let dirs = self.include_dirs(fid);
        crate::local::named_here(&dirs.iter().map(PathBuf::as_path).collect::<Vec<_>>(), target)
    }

    /// Resolve an include target relative to the including file, then the search directories
    /// (case-insensitive file name match as a last resort).
    pub fn find_include(&self, fid: usize, target: &str) -> Option<PathBuf> {
        let t = target.replace('\\', "/");
        let p = Path::new(&t);
        let dirs = self.include_dirs(fid);
        // a name that leads to another computer is not looked up: only a file of that name in these folders is
        let here = self.names_here(fid, target);
        if here && p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
        for d in dirs.iter().filter(|d| crate::local::resolve(d, &t).is_some()) {
            let c = d.join(&t);
            if c.is_file() {
                return Some(c);
            }
        }
        // a deck written on Windows names its files in any case (`.INC BODY.INC` for body.inc): on a case-sensitive file
        // system every part of the path is matched without case (D58), then the bare file name in each folder
        for d in dirs.iter().filter(|d| crate::local::resolve(d, &t).is_some()) {
            if let Some(c) = join_any_case(d, &t) {
                return Some(c);
            }
        }
        let fname = p.file_name()?.to_string_lossy().to_ascii_lowercase();
        for d in &dirs {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().to_ascii_lowercase() == fname && e.path().is_file() {
                        return Some(e.path());
                    }
                }
            }
        }
        None
    }

    /// Definitions of a model name (any file), preferring `file`. Files loaded by the dependency resolver
    /// ([`Library::dep_files`]) are only used when preferred, or through the name's binding in [`Library::dep_binds`].
    pub fn find_model(&self, name: &str, prefer_file: Option<usize>) -> Option<usize> {
        self.find_model_sec(name, prefer_file, None)
    }

    /// [`Library::find_model`] for a name used in `prefer_file` by a definition in its section `section` (None at top
    /// level). A definition in a section that the using file's `.lib <file> <section>` cards select (or in the user's
    /// own section) wins, and one in another section of a selected file is never used: ngspice and HSPICE read only the
    /// selected section of the file (HP3). A name used where no section is selected resolves as before.
    pub fn find_model_sec(&self, name: &str, prefer_file: Option<usize>, section: Option<&str>) -> Option<usize> {
        let v = self.model_idx.get(&name.to_ascii_lowercase())?;
        let meta: Vec<Cand> = v
            .iter()
            .map(|&i| {
                let m = &self.models[i];
                (i, m.file, m.section.as_deref(), m.parent.is_none())
            })
            .collect();
        self.pick_def(&meta, &format!("m:{}", name.to_ascii_lowercase()), prefer_file, section)
    }

    pub fn find_subckt(&self, name: &str, prefer_file: Option<usize>) -> Option<usize> {
        self.find_subckt_sec(name, prefer_file, None)
    }

    /// [`Library::find_subckt`] with the `.lib` section rule of [`Library::find_model_sec`].
    pub fn find_subckt_sec(&self, name: &str, prefer_file: Option<usize>, section: Option<&str>) -> Option<usize> {
        let v = self.subckt_idx.get(&name.to_ascii_lowercase())?;
        let meta: Vec<Cand> = v
            .iter()
            .map(|&i| {
                let s = &self.subckts[i];
                (i, s.file, s.section.as_deref(), s.parent.is_none())
            })
            .collect();
        self.pick_def(&meta, &format!("s:{}", name.to_ascii_lowercase()), prefer_file, section)
    }

    /// The definition to use among `cands`, in definition order: a selected section's, then (as before the section
    /// rule) the preferred file's, the first plain file's, the resolver's binding, any.
    fn pick_def(&self, cands: &[Cand], bind: &str, prefer_file: Option<usize>, section: Option<&str>) -> Option<usize> {
        let sel = prefer_file.map(|f| self.selected_sections(f, section)).unwrap_or_default();
        let selected = |file: usize, sec: Option<&str>| sec.map(|s| sel.iter().any(|(t, x)| *t == file && x.eq_ignore_ascii_case(s))).unwrap_or(false);
        // a definition in a section of a file of which another section is selected is not read at all
        let live: Vec<&Cand> = cands.iter().filter(|&&(_, file, sec, _)| sec.is_none() || selected(file, sec) || !sel.iter().any(|(t, _)| *t == file)).collect();
        if let Some(&&(i, ..)) = live.iter().find(|&&&(_, file, sec, top)| top && selected(file, sec)) {
            return Some(i);
        }
        if let Some(f) = prefer_file {
            if let Some(&&(i, ..)) = live.iter().find(|&&&(_, file, _, top)| file == f && top) {
                return Some(i);
            }
        }
        let plain = |file: usize| !self.dep_files.contains_key(&file);
        if let Some(&&(i, ..)) = live.iter().find(|&&&(_, file, _, top)| plain(file) && top) {
            return Some(i);
        }
        if let Some(&bf) = self.dep_binds.get(bind) {
            if let Some(&&(i, ..)) = live.iter().find(|&&&(_, file, _, top)| file == bf && top) {
                return Some(i);
            }
        }
        live.iter().find(|&&&(_, file, _, _)| plain(file)).map(|&&(i, ..)| i)
    }

    /// Record a `.lib <target> <section>` card of file `from` (inside its section `within`, None at top level).
    pub fn select_section(&mut self, from: usize, within: Option<String>, target: usize, section: &str) {
        let e = (from, within.map(|w| w.to_ascii_lowercase()), target, section.to_ascii_lowercase());
        if !self.lib_selects.contains(&e) {
            self.lib_selects.push(e);
        }
    }

    /// The (file, section) pairs read for a definition in file `file`, section `section` (None at top level): its own
    /// section, the sections its file's `.lib` cards select from there, and the ones those sections select in turn.
    pub fn selected_sections(&self, file: usize, section: Option<&str>) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        if self.lib_selects.is_empty() && section.is_none() {
            return out;
        }
        let own = section.map(|s| s.to_ascii_lowercase());
        if let Some(s) = &own {
            out.push((file, s.clone()));
        }
        for (f, w, t, s) in &self.lib_selects {
            if *f == file && (w.is_none() || *w == own) && !out.contains(&(*t, s.clone())) {
                out.push((*t, s.clone()));
            }
        }
        let mut k = 0;
        while k < out.len() {
            let (tf, ts) = out[k].clone();
            for (f, w, t, s) in &self.lib_selects {
                if *f == tf && w.as_deref() == Some(ts.as_str()) && !out.contains(&(*t, s.clone())) {
                    out.push((*t, s.clone()));
                }
            }
            k += 1;
        }
        out
    }

    /// The section (lower case) a top-level card of file `file` at `line` sits in, if any.
    pub fn card_section(&self, file: usize, line: usize) -> Option<&str> {
        self.card_sections.get(&(file, line)).map(|s| s.as_str())
    }

    /// The model or subcircuit defined at `file:line` (catalog entries carry the line).
    pub fn at_line(&self, fid: usize, line: usize) -> Option<DefRef> {
        if let Some(i) = self.subckts.iter().position(|s| s.file == fid && s.line == line) {
            return Some(DefRef::Subckt(i));
        }
        self.models.iter().position(|m| m.file == fid && m.line == line).map(DefRef::Model)
    }

    /// Find a definition by name: subcircuit first, then model.
    pub fn find(&self, name: &str) -> Option<DefRef> {
        self.find_subckt(name, None).map(DefRef::Subckt).or_else(|| self.find_model(name, None).map(DefRef::Model))
    }

    pub fn display(&self, fid: usize) -> &str {
        &self.files[fid].display
    }

    /// LTspice reads `lib/cmp/standard.bjt`, `.dio`, `.mos` and `.jft` without an `.include`, so LTspice
    /// subcircuits use Q2N2222, 1N4148, ... without defining them (543 catalog entries used Q2N2222 alone). Loads
    /// those files from the search directories once; returns how many were loaded. Definitions found later in them
    /// are reported by [`Library::is_implicit`].
    pub fn load_implicit(&mut self) -> usize {
        if self.implicit_tried {
            return 0;
        }
        self.implicit_tried = true;
        let dirs: Vec<PathBuf> = self.search.iter().filter(|d| d.file_name().map(|n| n.eq_ignore_ascii_case("cmp")).unwrap_or(false)).cloned().collect();
        for d in dirs {
            for ext in ["bjt", "dio", "mos", "jft"] {
                let p = d.join(format!("standard.{ext}"));
                if p.is_file() {
                    if let Some(f) = self.load_file(&p) {
                        self.implicit.push(f);
                    }
                }
            }
        }
        self.implicit.len()
    }

    /// Was file `fid` loaded implicitly (LTspice standard library)?
    pub fn is_implicit(&self, fid: usize) -> bool {
        self.implicit.contains(&fid)
    }

    /// Index of a file already loaded.
    pub fn file_index(&self, path: &Path) -> Option<usize> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.loaded.get(&key).copied()
    }
}

/// A definition candidate of a name lookup: (index, file, section, defined at top level).
type Cand<'a> = (usize, usize, Option<&'a str>, bool);

/// The section a `.lib <file> <section>` card selects (None for `.lib <file>`, `.include` and a section start).
pub fn lib_section(card: &str) -> Option<String> {
    let toks = split_tokens(card);
    if !toks.first().map(|w| w.eq_ignore_ascii_case(".lib")).unwrap_or(false) || toks.len() < 3 {
        return None;
    }
    let s = toks[2].trim_matches(|ch| ch == '"' || ch == '\'');
    (!s.is_empty()).then(|| s.to_string())
}

fn looks_like_file(s: &str) -> bool {
    s.contains('.') || s.contains('/') || s.contains('\\') || s.starts_with('"') || s.starts_with('\'')
}

/// A model or subcircuit of a [`Library`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DefRef {
    Model(usize),
    Subckt(usize),
}


/// `dir` joined with the relative path `rel` (`/`-separated), each part matched without regard to case when the exact
/// name is not there: the include lookup of a deck written on Windows, on Linux and macOS (D58). `None` when no file.
pub(crate) fn join_any_case(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut cur = dir.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if part == ".." {
            cur.push("..");
            continue;
        }
        let exact = cur.join(part);
        if exact.exists() {
            cur = exact;
            continue;
        }
        let low = part.to_ascii_lowercase();
        let hit = std::fs::read_dir(&cur).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == low)?;
        cur = hit.path();
    }
    cur.is_file().then_some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D58: an include written in another case than the file on disk is found on a case-sensitive file system too.
    /// Infineon's CoolSiC G2 library for SIMetrix: a readable header around an encrypted body.
    #[test]
    fn a_simetrix_encrypted_body_is_skipped_unread() {
        let t = ".SUBCKT ENC d g s PARAMS: dvth={0}\n*\n?@@--START ENCRYPTION: \"SMX_AES \"\n?@@AAAA?##\n.model NOTREAD D\n?@@--END ENCRYPTION: \"SMX_AES \", 2 lines, chksum 1\n.ENDS\n.SUBCKT OPEN a b\nR1 a b 1k\n.ENDS\n";
        let mut lib = Library::default();
        lib.load_text(Path::new("e.lib"), t);
        let s = |n: &str| lib.subckts[lib.find_subckt(n, None).unwrap()].clone();
        assert_eq!(s("ENC").encrypted.map(|e| (e.0, e.1)), Some((3, "SIMetrix".to_string())));
        assert!(s("ENC").body.iter().all(|l| !format!("{l:?}").contains("AAAA")));
        assert!(lib.find_model("NOTREAD", None).is_none());
        assert_eq!((s("OPEN").encrypted, s("OPEN").body.len()), (None, 1));
    }

    #[test]
    fn includes_are_found_in_any_case() {
        let d = std::env::temp_dir().join(format!("bs-anycase-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Sub")).unwrap();
        std::fs::write(d.join("Sub").join("Body.inc"), "R1 a b 1\n").unwrap();
        let hit = join_any_case(&d, "SUB/BODY.INC").expect("found without case");
        assert_eq!(std::fs::read_to_string(hit).unwrap(), "R1 a b 1\n");
        assert!(join_any_case(&d, "sub/other.inc").is_none());
        assert!(join_any_case(&d, "sub").is_none(), "a folder is not a file");
        let _ = std::fs::remove_dir_all(&d);
    }

    const LIB: &str = "* test library
.param GAIN=2
.MODEL D1N4148 D (IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n ; inline comment
* a comment between continuation lines
+ BV=100 IBV=100u)
.model QX NPN(IS=1e-14 BF=200) $ hspice comment
.model QY ako:QX NPN(BF=300)
.SUBCKT OPA1 1 2 3 4 5 PARAMS: G=1
E1 5 0 VALUE={V(1,2)*G*GAIN}
.model DLOCAL D(IS=1e-15)
D1 5 4 DLOCAL
.ENDS OPA1
.subckt LT1 a b vdd=5 rr=1k
R1 a b {rr}
.ends
.subckt ENC 1 2
$CDNENCSTART_ADV2
0123456789abcdef
$CDNENCFINISH_ADV2
.ends
.subckt OPEN 1 2
R1 1 2 1k
";

    /// A SIMetrix block is encrypted content and the part after it is read as usual.
    #[test]
    fn a_simetrix_block_is_encrypted() {
        let mut lib = Library::new();
        let text = ".SUBCKT SMX d g s\n?@@--START ENCRYPTION: \"SMX_AES \"\n?@@QUJD?##\n?@@--END ENCRYPTION: \"SMX_AES \", 1 lines, chksum 0\n.ENDS\n.subckt PLAIN a b\nR1 a b 1k\n.ends\n";
        lib.load_text(Path::new("mem/smx.lib"), text);
        let s = &lib.subckts[lib.find_subckt("SMX", None).unwrap()];
        assert_eq!(s.encrypted.as_ref().map(|e| (e.0, e.1.as_str())), Some((2, "SIMetrix")));
        assert!(!format!("{:?}", s.body).contains("QUJD"), "no encrypted byte is a card");
        let p = &lib.subckts[lib.find_subckt("PLAIN", None).unwrap()];
        assert!(p.encrypted.is_none());
        assert_eq!(p.body.len(), 1);
    }

    #[test]
    fn parses_cards_models_subckts() {
        let mut lib = Library::new();
        let f = lib.load_text(Path::new("mem/test.lib"), LIB);
        assert_eq!(f, 0);
        let d = &lib.models[lib.find_model("d1n4148", None).unwrap()];
        assert_eq!(d.mtype, "D");
        assert_eq!(d.get("is"), Some("2.52n"));
        assert_eq!(d.get("bv"), Some("100"));
        assert_eq!(d.get("ibv"), Some("100u"));
        assert_eq!(d.line, 3);
        let q = &lib.models[lib.find_model("QY", None).unwrap()];
        assert_eq!(q.ako.as_deref(), Some("QX"));
        assert_eq!(q.mtype, "NPN");
        let qx = &lib.models[lib.find_model("QX", None).unwrap()];
        assert_eq!(qx.get("bf"), Some("200"));
        let s = &lib.subckts[lib.find_subckt("opa1", None).unwrap()];
        assert_eq!(s.pins, vec!["1", "2", "3", "4", "5"]);
        assert_eq!(s.params, vec![Param { key: "g".into(), value: Some("1".into()) }]);
        assert_eq!(s.body.len(), 3);
        assert_eq!(s.end_line, 12);
        let local = &lib.models[lib.find_model("DLOCAL", None).unwrap()];
        assert_eq!(local.parent, lib.find_subckt("opa1", None));
        let lt = &lib.subckts[lib.find_subckt("LT1", None).unwrap()];
        assert_eq!(lt.pins, vec!["a", "b"]);
        assert_eq!(lt.params.len(), 2);
        let enc = &lib.subckts[lib.find_subckt("ENC", None).unwrap()];
        assert_eq!(enc.encrypted.as_ref().map(|e| e.0), Some(17));
        assert!(lib.diags.iter().any(|d| d.model == "OPEN" && d.line == 21), "{:?}", lib.diags);
        assert_eq!(lib.globals.len(), 1);
        assert_eq!(lib.at_line(0, 8), Some(DefRef::Subckt(0)));
        assert!(lib.files[0].features.pspice > 0);
    }

    #[test]
    fn tokens() {
        assert_eq!(split_tokens("a = 1, b={x + 1} c=(1 2)"), vec!["a=1", "b={x + 1}", "c=(1 2)"]);
        let (n, t, _, p) = parse_model_card(".model M1 VDMOS(pchan Rg=3 Vto = -2.5 mfg=Vishay)").unwrap();
        assert_eq!((n.as_str(), t.as_str()), ("M1", "VDMOS"));
        assert_eq!(p[0], Param { key: "pchan".into(), value: None });
        assert_eq!(p[2].value.as_deref(), Some("-2.5"));
        let (n, t, _, p) = parse_model_card(".MODEL  PMBFJ110   NJF VTO = -2.7 BETA = 1m").unwrap();
        assert_eq!((n.as_str(), t.as_str(), p.len()), ("PMBFJ110", "NJF", 2));
        let (_, t, _, p) = parse_model_card(".model Z D IS=1n N=2").unwrap();
        assert_eq!(t, "D");
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn family_comment_continuation_is_not_pins() {
        // KiCad Digital Logic/5400.LIB (ICAP): `+` after `*FAMILY` continues the comment
        let mut lib = Library::new();
        let src = ".subckt 54100 c d1 q1\n*FAMILY TTLin TTLin\n+ TTLout TTLout\nR1 c q1 1k\n.ends\n.model Q1 NPN(IS=1e-14\n* comment between continuation lines\n+ BF=200)\n";
        lib.load_text(Path::new("mem/5400.lib"), src);
        assert_eq!(lib.subckts[0].pins, vec!["c", "d1", "q1"]);
        assert_eq!(lib.models[0].get("bf"), Some("200"));
    }

    #[test]
    fn star_define_comment_is_a_param() {
        assert_eq!(star_define("*DEFINE {RTF}=33.89473684K").as_deref(), Some(".param RTF=33.89473684K"));
        assert_eq!(star_define("* define {rtr}=30.5K").as_deref(), Some(".param rtr=30.5K"));
        assert_eq!(star_define("*DEFINE {BAD}=1 2"), None);
        assert_eq!(star_define("*DEFINE nothing"), None);
        assert_eq!(star_define("* a comment"), None);
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/e.lib"), ".subckt ESC2OW 100 4\n*DEFINE {RTF}=33.89K\nR1 100 4 {RTF}\n.ends\n\n");
        let s = &lib.subckts[0];
        assert!(s.body.iter().any(|c| c.text.to_ascii_lowercase().starts_with(".param rtf=33.89k")), "{:?}", s.body);
    }

    #[test]
    fn missing_include_is_reported_with_line() {
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/x.lib"), "* x\n.include nosuchfile.lib\n");
        let d = lib.diags.iter().find(|d| d.code == "E_INCLUDE").unwrap();
        assert_eq!(d.line, 2);
        assert!(d.message.contains("nosuchfile.lib"));
    }

    #[test]
    fn a_comment_written_on_the_subckt_line_is_not_a_pin_list() {
        let lines = logical_lines(".SUBCKT LM317 1 2 3 **Changes my be required on this line**\nR1 1 2 1k\n.ENDS LM317 **changes may be required on this line**\n");
        assert_eq!(lines[0].1, ".SUBCKT LM317 1 2 3");
        assert_eq!(lines[2].1, ".ENDS LM317");
        let (name, pins, _, _) = parse_subckt_header(&lines[0].1).unwrap();
        assert_eq!((name.as_str(), pins.len()), ("LM317", 3));
        // a product inside braces or a parameter list is not a comment
        let l = logical_lines(".subckt AMP in out PARAMS: g={2 * 3} f=1k\n");
        assert_eq!(l[0].1, ".subckt AMP in out PARAMS: g={2 * 3} f=1k");
    }
}
