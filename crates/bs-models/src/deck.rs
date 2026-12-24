//! Self-contained model decks: the definition of one model or subcircuit plus everything it needs
//! (models and subcircuits it instantiates, AKO bases, the file's global `.param` / `.func` cards),
//! extracted from a [`Library`] so a test bench never loads the rest of a (possibly broken)
//! vendor library. Every emitted line keeps its origin (file, line) for error messages.

use crate::parse::{split_tokens, DefRef, Library};
use std::collections::BTreeSet;

/// Lines of a deck with their origin in the library (None for generated lines).
#[derive(Clone, Debug, Default)]
pub struct Deck {
    pub lines: Vec<String>,
    pub origin: Vec<Option<(usize, usize)>>,
    /// Names referenced but defined nowhere: (name, file index, line).
    pub missing: Vec<(String, usize, usize)>,
    /// The deck contains encrypted content (`(file, line, marker)`).
    pub encrypted: Option<(usize, usize, String)>,
    /// Models taken from LTspice's implicit standard libraries ([`closure_full`]).
    pub implicit: Vec<String>,
    /// For each `missing` entry: (a subcircuit is expected, instance letter of the card that uses it; `a` = AKO base).
    pub missing_kind: Vec<(bool, char)>,
    /// Dependencies supplied by the resolver ([`closure_full`], `crate::resolve`): name, file, how it was found.
    pub resolved: Vec<crate::resolve::Resolved>,
    /// Subcircuits of the closure (library indices).
    pub subckt_defs: Vec<usize>,
    /// ngspice-compatibility fixes applied to the vendor text ([`crate::ngcompat`]): rule id -> count.
    pub compat: std::collections::BTreeMap<String, usize>,
}

impl Deck {
    pub fn push(&mut self, s: impl Into<String>, origin: Option<(usize, usize)>) {
        self.lines.push(s.into());
        self.origin.push(origin);
    }
    pub fn text(&self) -> String {
        let mut s = self.lines.join("\n");
        s.push('\n');
        s
    }
    /// Find the origin of the first deck line that mentions `needle` (case-insensitive).
    pub fn locate(&self, needle: &str) -> Option<(usize, usize, String)> {
        let n = needle.to_ascii_lowercase();
        if n.trim().is_empty() {
            return None;
        }
        for (i, l) in self.lines.iter().enumerate() {
            if l.to_ascii_lowercase().contains(&n) {
                if let Some((f, ln)) = self.origin[i] {
                    return Some((f, ln, l.clone()));
                }
            }
        }
        None
    }
}

/// [`closure`], and when something is missing, again after resolving the dependencies: `.include` cards inside the
/// subcircuit bodies, LTspice's implicit standard libraries ([`Library::load_implicit`]; `implicit` lists the names
/// taken from them), then the resolver's folder / collection / generic search (`crate::resolve`; `resolved` lists
/// what it supplied and from where). Validation, `bspice models check` and Simulate all extract decks this way.
pub fn closure_full(lib: &mut Library, root: DefRef) -> Deck {
    let mut d = closure(lib, root);
    let root_file = match root {
        DefRef::Model(i) => lib.models[i].file,
        DefRef::Subckt(i) => lib.subckts[i].file,
    };
    if d.missing.is_empty() && pdk_params_wanted(lib, &d).is_empty() {
        return d;
    }
    // BSPICE_NO_RESOLVE=1: the closure as before the resolver (implicit LTspice libraries only), for comparisons
    if std::env::var_os("BSPICE_NO_RESOLVE").is_some() {
        if !d.missing.is_empty() && lib.load_implicit() > 0 {
            d = closure(lib, root);
        }
        return d;
    }
    if !d.missing.is_empty() && crate::resolve::load_body_includes(lib, &d.subckt_defs) > 0 {
        d = closure(lib, root);
    }
    if !d.missing.is_empty() && lib.load_implicit() > 0 {
        d = closure(lib, root);
    }
    for _round in 0..8 {
        if d.missing.is_empty() {
            break;
        }
        let before = lib.dep_binds.len();
        let wants: Vec<(crate::resolve::Want, usize)> = d
            .missing
            .iter()
            .zip(d.missing_kind.iter())
            .map(|((n, f, _), (sub, pre))| (crate::resolve::Want { name: n.clone(), subckt: *sub, prefix: *pre }, *f))
            .collect();
        for (w, f) in &wants {
            // relative to the file that uses the name (a dependency's own dependencies sit next to it)
            let from = if lib.dep_files.get(f).map(|h| h == "generic").unwrap_or(false) { root_file } else { *f };
            let p = lib.files[from].path.clone();
            crate::resolve::resolve(lib, &p, w);
        }
        if lib.dep_binds.len() == before {
            break;
        }
        d = closure(lib, root);
    }
    // PDK parameters (`sky130_fd_pr__nfet_01v8__toxe_slope`): global `.param` cards of the PDK's parameter / corner files
    for _round in 0..6 {
        let wants = pdk_params_wanted(lib, &d);
        if wants.is_empty() {
            break;
        }
        let before = lib.dep_binds.len();
        let p = lib.files[root_file].path.clone();
        for n in wants {
            crate::resolve::resolve(lib, &p, &crate::resolve::Want { name: n, subckt: false, prefix: 'p' });
        }
        if lib.dep_binds.len() == before {
            break;
        }
        d = closure(lib, root);
    }
    // HSPICE-encrypted netlists (TI `.inc` logic models: `X9=pu$\/ %FdD\%8` card soup, no marker) only look like
    // instances of undefined subcircuits; name what they are
    if d.encrypted.is_none() {
        let junk = |s: &str| s.chars().any(|c| "$%\\<>[]^`~'\"#".contains(c));
        if let Some((_, f, l)) = d.missing.iter().find(|(n, _, _)| junk(n)) {
            // and the body is card soup (instance names with `$`, `%`, `\`, ...), not one odd parameterised name
            let soup = d.subckt_defs.iter().flat_map(|&i| lib.subckts[i].body.iter()).filter(|c| junk(c.text.split_whitespace().next().unwrap_or(""))).count();
            if soup >= 5 {
                d.encrypted = Some((*f, *l, "scrambled netlist (HSPICE-encrypted body without a marker)".into()));
            }
        }
    }
    let mut names: Vec<String> = d.origin.iter().zip(d.lines.iter()).filter(|(o, _)| o.map(|(f, _)| lib.is_implicit(f)).unwrap_or(false)).filter_map(|(_, l)| l.split_whitespace().nth(1).map(|s| s.to_string())).collect();
    names.dedup();
    d.implicit = names;
    let mut res: Vec<crate::resolve::Resolved> = vec![];
    for (o, l) in d.origin.iter().zip(d.lines.iter()) {
        let Some((f, _)) = o else { continue };
        let Some(how) = lib.dep_files.get(f) else { continue };
        let w = l.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if !matches!(w.as_str(), ".model" | ".subckt" | ".subcircuit") {
            continue;
        }
        if let Some(n) = l.split_whitespace().nth(1) {
            let n = n.split('(').next().unwrap_or(n).to_string();
            if !res.iter().any(|r| r.name.eq_ignore_ascii_case(&n)) {
                res.push(crate::resolve::Resolved { name: n, file: *f, how: how.clone() });
            }
        }
    }
    d.resolved = res;
    d
}

/// Parameters a deck uses but nothing in it defines, restricted to PDK-style names (with `__`: sky130, gf180), which
/// are never simulator functions or local names; the resolver looks for their global `.param` cards.
fn pdk_params_wanted(lib: &Library, d: &Deck) -> Vec<String> {
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut defined: BTreeSet<String> = BTreeSet::new();
    // a PDK deck (sky130): its parameters also come without `__` (`crpf_precision`, `n20zvtvh1defet_js_mult`)
    let pdk = d.origin.iter().flatten().any(|(f, _)| pdk_scale(lib, *f).is_some() || pdk_path(lib, *f));
    for l in &d.lines {
        let t = l.trim_start();
        if t.starts_with('*') {
            continue;
        }
        if !pdk && !l.contains("__") && !l.to_ascii_lowercase().contains("_switch") {
            continue;
        }
        if pdk {
            // names assigned anywhere (`.param`, subcircuit header and instance parameters) are not wanted
            for tok in split_tokens(t) {
                if let Some((k, _)) = tok.split_once('=') {
                    defined.insert(k.trim().to_ascii_lowercase());
                }
            }
        }
        let w = t.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        match w.as_str() {
            ".param" | ".func" => defined.extend(defined_names(t)),
            ".model" | ".subckt" => {
                if let Some(n) = t.split_whitespace().nth(1) {
                    let n = n.split('(').next().unwrap_or(n).to_ascii_lowercase();
                    defined.insert(n.rsplit_once('.').filter(|(_, k)| k.chars().all(|c| c.is_ascii_digit())).map(|(b, _)| b.to_string()).unwrap_or_else(|| n.clone()));
                    defined.insert(n);
                }
            }
            _ => {}
        }
        idents(t, &mut used);
    }
    used.into_iter()
        .filter(|n| (n.contains("__") || (n.starts_with("mc_") && n.ends_with("_switch")) || (pdk && n.len() >= 2 && !EXPR_WORDS.contains(&n.as_str()))) && !defined.contains(n))
        .filter(|n| lib.find_model(n, None).is_none() && lib.find_subckt(n, None).is_none() && !lib.dep_failed.contains(&format!("p:{n}")) && !lib.dep_binds.contains_key(&format!("p:{n}")))
        .collect()
}

/// XSPICE `d_state` tables BetterSPICE ships for libraries that reference a state file without including it (KiCad
/// Digital Logic `74LS92` / `74LS93` / `74LS393` / `74HC393`: count1, count6, count8, count16; generated from the
/// datasheet count sequences in the ngspice d_state format).
const STATE_FILES: &[(&str, &str)] = &[
    ("count1.txt", include_str!("../data/xspice-state/count1.txt")),
    ("count6.txt", include_str!("../data/xspice-state/count6.txt")),
    ("count8.txt", include_str!("../data/xspice-state/count8.txt")),
    ("count16.txt", include_str!("../data/xspice-state/count16.txt")),
];

/// Words ngspice 47 must not find in the quoted path of a model card. In its PSpice / LTspice compatibility modes (the
/// vendor decks run with ngbehavior=ltpsa) it rewrites `temp` and `vt` in model cards into TEMPER expressions, quoted
/// strings included, and a `d_state` card whose state_file path holds one of them as a whole lower-case word crashed
/// ngspice while it loaded the deck (0xC0000005: `D:/BetterSPICE-temp/...`, `.../temp/...`, `a+temp`, `a-vt`, `a-temper`;
/// `a_temp`, `a.temp`, `a-tempo`, `a-Temp` and `a-TEMP` load). The suite's temp folder made every KiCad 74LS393 and
/// 74HC393 crash bspice (and the desktop app, which runs ngspice in its own process).
const NGSPICE_PATH_WORDS: &[&str] = &["temp", "temper", "vt"];

/// The whole words of `path` (runs of ASCII letters, digits and `_`, so a little more than ngspice treats as one) that
/// ngspice would rewrite ([`NGSPICE_PATH_WORDS`], lower case only): (byte start, length).
fn ngspice_path_words(path: &str) -> Vec<(usize, usize)> {
    let b = path.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if !word(b[i]) {
            i += 1;
            continue;
        }
        let s = i;
        while i < b.len() && word(b[i]) {
            i += 1;
        }
        if NGSPICE_PATH_WORDS.contains(&&path[s..i]) {
            out.push((s, i - s));
        }
    }
    out
}

/// True when ngspice can take `path` in a quoted model parameter ([`NGSPICE_PATH_WORDS`]).
pub fn ngspice_safe_path(path: &str) -> bool {
    ngspice_path_words(path).is_empty()
}

/// Put a d_state table in BetterSPICE's own state folder, the only place ngspice may read one from
/// (`bs_ngspice::deck_allow::own_state_file`), as `name`, and give its path (with `/`) in a form ngspice can read
/// ([`NGSPICE_PATH_WORDS`]): on Windows (paths without case) the words are written in capitals
/// (`D:/BetterSPICE-TEMP/...` names the same file); elsewhere the first folder of
/// `bs_ngspice::deck_allow::state_file_dirs` whose path is safe is used. None when there is none: the caller keeps the
/// card as the library gives it, which the deck filter leaves out.
fn place_state_table(name: &str, text: &[u8]) -> Option<String> {
    bs_ngspice::deck_allow::state_file_dirs().into_iter().find_map(|d| {
        let p = d.join(name);
        let mut s = p.to_string_lossy().replace('\\', "/");
        if !ngspice_safe_path(&s) {
            if !cfg!(windows) {
                return None;
            }
            let abs = s.clone();
            for (k, n) in ngspice_path_words(&abs) {
                s.replace_range(k..k + n, &abs[k..k + n].to_ascii_uppercase());
            }
        }
        std::fs::create_dir_all(&d).ok()?;
        write_shared(&p, text).then_some(s)
    })
}

/// Make `p` hold `text`, for a file other bspice processes may be reading at the same moment (the temp folder's state
/// tables: the smoke and validation runs start many at once): written beside it and renamed over it, so a reader never
/// sees it cut short. True when `p` holds `text` afterwards.
fn write_shared(p: &std::path::Path, text: &[u8]) -> bool {
    if std::fs::read(p).ok().as_deref() == Some(text) {
        return true;
    }
    // a fresh staging file per write: several threads write here, and the file is renamed over `p` whole
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
    let ok = tempfile::Builder::new().prefix(".state-").suffix(".part").tempfile_in(dir).is_ok_and(|mut tmp| {
        std::io::Write::write_all(tmp.as_file_mut(), text).is_ok() && tmp.persist(p).is_ok()
    });
    // another process may have put the same text there first (Windows does not rename over a file a reader has open)
    ok || std::fs::read(p).ok().as_deref() == Some(text)
}

/// A `d_state` model card whose `state_file=` is a plain file name: ngspice reads it relative to its working folder,
/// never the vendor file's, so the table next to the vendor library (or BetterSPICE's own, [`STATE_FILES`]) is copied
/// into BetterSPICE's own state folder ([`place_state_table`]; a vendor table under a name with its content's hash, so
/// two libraries' tables of one name never meet) and the card gets that path. A name with a folder in it, `..`, or an
/// absolute path is a path the model text chooses: the card is left as it is, and the deck filter leaves it out
/// (item 2.10). None when nothing changes.
fn state_file_fixed(lib: &Library, file: usize, card: &str) -> Option<String> {
    let low = card.to_ascii_lowercase();
    if !low.contains("d_state") {
        return None;
    }
    let k = low.find("state_file")?;
    let rest = &card[k..];
    let eq = rest.find('=')?;
    let after = rest[eq + 1..].trim_start();
    let val: String = after.chars().take_while(|c| !c.is_whitespace() && *c != ')').collect();
    let name = val.trim_matches('"');
    let mut parts = std::path::Path::new(name).components();
    if !matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None)) || name.contains(['/', '\\', ':']) {
        return None;
    }
    let next_to = lib.files[file].path.parent().and_then(|d| crate::local::resolve(d, name)).filter(|p| p.is_file());
    let abs = match next_to {
        Some(p) => {
            let text = std::fs::read(p).ok()?;
            let h = text.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
            place_state_table(&format!("{h:016x}-{}", name.to_ascii_lowercase()), &text)?
        }
        None => {
            let (_, text) = STATE_FILES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
            place_state_table(&name.to_ascii_lowercase(), text.as_bytes())?
        }
    };
    let start = k + eq + 1 + (rest[eq + 1..].len() - after.len());
    Some(format!("{}\"{}\"{}", &card[..start], abs, &card[start + val.len()..]))
}

/// Functions, keywords and device / analysis words of SPICE cards and expressions (never PDK parameters).
const EXPR_WORDS: &[&str] = &[
    "abs", "sqrt", "exp", "log", "ln", "log10", "pow", "pwr", "min", "max", "sin", "cos", "tan", "atan", "asin", "acos", "sinh", "cosh", "tanh", "if", "temper", "temp", "time", "pi",
    "agauss", "gauss", "aunif", "unif", "limit", "sgn", "sign", "floor", "ceil", "int", "nint", "ternary_fcn", "params", "param", "model", "subckt", "ends", "nmos", "pmos", "npn", "pnp",
    "level", "version", "tc1", "tc2", "dc", "ac", "tran", "off", "ic", "vt", "hertz", "true", "false", "def", "u", "m", "n", "p", "f", "k", "g", "meg", "mil",
];

/// Files of a process design kit (GlobalFoundries gf180mcu, IHP SG13G2): their device cards use global `.param`s of a
/// design / corner file next to them (`fnoicor`, `sw_stat_global`, `nfet_03v3_tox` in `design.ngspice`).
fn pdk_path(lib: &Library, file: usize) -> bool {
    let p = lib.files[file].path.to_string_lossy().to_ascii_lowercase();
    (p.contains("gf180") || p.contains("sg13g2") || p.contains("sg13_")) && !lib.dep_files.get(&file).map(|h| h == "generic").unwrap_or(false)
}

/// Geometry scale of a PDK whose netlists give L / W in microns and rely on the PDK's global `.option scale=1.0u`
/// (SkyWater SKY130: `libs.tech/ngspice/all.spice`). A global option would also rescale every other device of a
/// user's circuit, so the PDK's own leaf devices are pre-scaled instead.
fn pdk_scale(lib: &Library, file: usize) -> Option<f64> {
    let p = lib.files[file].path.to_string_lossy().to_ascii_lowercase();
    (p.contains("sky130") && !lib.dep_files.get(&file).map(|h| h == "generic").unwrap_or(false)).then_some(1e-6)
}

/// A PDK leaf-device card with its geometry pre-scaled (`l={l}` -> `l={(l)*1e-06}`): MOSFET L, W, PD, PS (scale) and
/// AD, AS (scale²); diode AREA (scale²) and PJ (scale); semiconductor R / C L, W (scale). None when nothing changes.
fn pdk_scaled(lib: &Library, file: usize, card: &str) -> Option<String> {
    let s = pdk_scale(lib, file)?;
    let t = card.trim_start();
    let p0 = t.chars().next()?.to_ascii_lowercase();
    let keys: &[(&str, i32)] = match p0 {
        'm' => &[("l", 1), ("w", 1), ("pd", 1), ("ps", 1), ("ad", 2), ("as", 2)],
        'd' => &[("area", 2), ("pj", 1)],
        'r' | 'c' => &[("l", 1), ("w", 1)],
        _ => return None,
    };
    let toks = split_tokens(t);
    let mut changed = false;
    let out: Vec<String> = toks
        .into_iter()
        .map(|tok| {
            if let Some((k, v)) = tok.split_once('=') {
                if let Some((_, e)) = keys.iter().find(|(kk, _)| k.eq_ignore_ascii_case(kk)) {
                    let inner = v.trim().trim_start_matches(['{', '\'']).trim_end_matches(['}', '\'']);
                    if !inner.is_empty() {
                        changed = true;
                        // (value-aware: the RF cells (`sky130_fd_pr__rf_nfet_01v8_bM02W3p00L0p15`) pass SI values
                        // (`l = 0.15u`, `ad = 0.421p`); a micron number is above 1e-3 (a length) or 1e-6 (an area), an
                        // SI one never)
                        let limit = crate::text::fmt_num(1e-3f64.powi(*e));
                        return format!("{k}={{(({inner})>{limit})?(({inner})*{}):({inner})}}", crate::text::fmt_num(s.powi(*e)));
                    }
                }
            }
            tok
        })
        .collect();
    changed.then(|| out.join(" "))
}

/// Collect the transitive closure of `root` in dependency order and emit it.
pub fn closure(lib: &Library, root: DefRef) -> Deck {
    let mut models: BTreeSet<usize> = BTreeSet::new();
    let mut subckts: Vec<usize> = Vec::new();
    let mut deck = Deck::default();
    let root_file = match root {
        DefRef::Model(i) => lib.models[i].file,
        DefRef::Subckt(i) => lib.subckts[i].file,
    };
    let mut files: BTreeSet<usize> = BTreeSet::new();
    files.insert(root_file);
    let mut work: Vec<DefRef> = vec![root];
    let mut seen_sub: BTreeSet<usize> = BTreeSet::new();
    while let Some(d) = work.pop() {
        match d {
            DefRef::Model(i) => {
                if !models.insert(i) {
                    continue;
                }
                let m = &lib.models[i];
                files.insert(m.file);
                if let Some(base) = &m.ako {
                    match lib.find_model_sec(base, Some(m.file), m.section.as_deref()) {
                        Some(b) => work.push(DefRef::Model(b)),
                        None => {
                            deck.missing.push((base.clone(), m.file, m.line));
                            deck.missing_kind.push((false, 'a'));
                        }
                    }
                }
            }
            DefRef::Subckt(i) => {
                if !seen_sub.insert(i) {
                    continue;
                }
                let s = &lib.subckts[i];
                files.insert(s.file);
                if let Some((ln, mk)) = &s.encrypted {
                    if deck.encrypted.is_none() {
                        deck.encrypted = Some((s.file, *ln, mk.clone()));
                    }
                }
                subckts.push(i);
                // the `.lib` section the subcircuit is written in: its names resolve in the sections read from there (HP3)
                let sec = s.section.as_deref();
                // names defined locally in this body (nested .model / .subckt)
                let mut local: BTreeSet<String> = BTreeSet::new();
                for c in &s.body {
                    let w = c.text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                    if w == ".model" || w == ".subckt" {
                        if let Some(n) = c.text.split_whitespace().nth(1) {
                            let n = n.split('(').next().unwrap_or(n).to_ascii_lowercase();
                            // local binned models (`x__model.0`, `x__model.1`: sky130) answer to their base name
                            if let Some((b, k)) = n.rsplit_once('.') {
                                if !b.is_empty() && !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) {
                                    local.insert(b.to_string());
                                }
                            }
                            local.insert(n);
                        }
                    }
                }
                // (a model defined inside another subcircuit of the same file is never borrowed: Diodes Inc zener
                // files define a different `DR` inside every part)
                for c in &s.body {
                    let refs = references(&c.text);
                    // D/Q/M/J/Z cards must name a model: report the expected token when none resolves
                    let p0 = c.text.trim_start().chars().next().unwrap_or(' ').to_ascii_lowercase();
                    if matches!(p0, 'd' | 'q' | 'm' | 'j' | 'z') {
                        let toks = inst_tokens(&c.text);
                        let any = refs.iter().any(|n| {
                            local.contains(&n.to_ascii_lowercase())
                                || lib.find_model_sec(n, Some(s.file), sec).map(|j| lib.models[j].parent.is_none()).unwrap_or(false)
                                || lib.find_subckt_sec(n, Some(s.file), sec).is_some()
                                || !binned(lib, n, s.file).is_empty()
                        });
                        if !any {
                            // name the model token: the last word before the `k=v` parameters that is not a number
                            // (area) or OFF; a fixed position named the bulk node of 4-terminal MOSFETs
                            // (`net-_m1-pad3_` in the eSim libraries) instead of the missing model
                            let head: Vec<&String> = toks.iter().skip(1).take_while(|t| !t.contains('=')).collect();
                            let model = head.iter().rev().find(|t| crate::text::spice_num(t).is_none() && !t.eq_ignore_ascii_case("off")).or(head.last());
                            if let Some(t) = model {
                                deck.missing.push(((*t).clone(), c.file, c.line));
                                deck.missing_kind.push((false, p0));
                            }
                        }
                    }
                    for name in refs {
                        let ln = name.to_ascii_lowercase();
                        if local.contains(&ln) {
                            continue;
                        }
                        let is_x = c.text.trim_start().starts_with(['x', 'X']);
                        if is_x {
                            if let Some(j) = lib.find_subckt_sec(&name, Some(s.file), sec) {
                                if lib.subckts[j].parent.is_none() || lib.subckts[j].parent == Some(i) {
                                    work.push(DefRef::Subckt(j));
                                }
                                continue;
                            }
                        }
                        if let Some(j) = lib.find_model_sec(&name, Some(s.file), sec) {
                            if lib.models[j].parent.is_none() {
                                work.push(DefRef::Model(j));
                            }
                        } else if !is_x && matches!(p0, 'd' | 'q' | 'm' | 'j' | 'z') && !binned(lib, &name, s.file).is_empty() {
                            // binned models (`name.0`, `name.1`, ...: ngspice picks the bin by L / W)
                            for j in binned(lib, &name, s.file) {
                                work.push(DefRef::Model(j));
                            }
                        } else if is_x && is_last_ref(&c.text, &name) {
                            deck.missing.push((name.clone(), c.file, c.line));
                            deck.missing_kind.push((true, 'x'));
                        }
                    }
                }
            }
        }
    }
    // globals of the files involved that the extracted cards use (fixpoint over .param right sides)
    let mut used: BTreeSet<String> = BTreeSet::new();
    for &i in &models {
        idents(&lib.models[i].card, &mut used);
    }
    for &i in &subckts {
        idents(&lib.subckts[i].header, &mut used);
        for c in &lib.subckts[i].body {
            idents(&c.text, &mut used);
        }
    }
    // and the parameter files the resolver bound PDK parameters to
    let param_files: BTreeSet<usize> = lib.dep_binds.iter().filter(|(k, _)| k.starts_with("p:")).map(|(_, f)| *f).collect();
    // a `.param` written in a `.lib` section is read only when that section is (HP3): the sections the closure's
    // definitions read; a file none of them selects a section of keeps every card, as before
    let mut sel: BTreeSet<(usize, String)> = BTreeSet::new();
    for &i in &models {
        sel.extend(lib.selected_sections(lib.models[i].file, lib.models[i].section.as_deref()));
    }
    for &i in &subckts {
        sel.extend(lib.selected_sections(lib.subckts[i].file, lib.subckts[i].section.as_deref()));
    }
    let read = |g: &crate::parse::Card| match lib.card_section(g.file, g.line) {
        Some(x) => sel.contains(&(g.file, x.to_string())) || !sel.iter().any(|(f, _)| *f == g.file),
        None => true,
    };
    let cands: Vec<&crate::parse::Card> = lib
        .globals
        .iter()
        .filter(|g| (files.contains(&g.file) || param_files.contains(&g.file)) && matches!(g.text.split_whitespace().next().unwrap_or("").to_ascii_lowercase().as_str(), ".param" | ".func" | ".csparam") && read(g))
        .collect();
    let mut take = vec![false; cands.len()];
    loop {
        let mut changed = false;
        for (k, g) in cands.iter().enumerate() {
            if take[k] {
                continue;
            }
            let defs = defined_names(&g.text);
            if defs.iter().any(|d| used.contains(d)) {
                take[k] = true;
                changed = true;
                idents(&g.text, &mut used);
            }
        }
        if !changed {
            break;
        }
    }
    for (k, g) in cands.iter().enumerate() {
        if take[k] {
            deck.push(g.text.clone(), Some((g.file, g.line)));
        }
    }
    for &i in &models {
        let m = &lib.models[i];
        // a model defined inside a subcircuit is emitted at top level when it is the root itself
        if m.parent.is_none() || root == DefRef::Model(i) {
            deck.push(state_file_fixed(lib, m.file, &m.card).unwrap_or_else(|| m.card.clone()), Some((m.file, m.line)));
        }
    }
    // dependencies first (reverse discovery order)
    for &i in subckts.iter().rev() {
        let s = &lib.subckts[i];
        if s.parent.is_some() && seen_sub.contains(&s.parent.unwrap()) {
            continue; // emitted inside its parent body
        }
        deck.push(s.header.clone(), Some((s.file, s.line)));
        // nested `.subckt` cards are already part of every enclosing body (parser), so no recursion here
        for c in &s.body {
            // `.include` inside a body (eSim): the closure inlines what it defines, and the relative path would not
            // resolve from the bench deck's folder anyway
            let w = c.text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
            if matches!(w.as_str(), ".include" | ".inc") || (w == ".lib" && c.text.split_whitespace().count() >= 2) {
                // an include of plain element lines (ETech 78xx.sub: `.INC 78XX.INC` holds the regulator's body, with the
                // parameters set above it): the lines are the model, copy them in
                if matches!(w.as_str(), ".include" | ".inc") {
                    if let Some(lines) = body_include_lines(lib, c.file, &c.text) {
                        deck.push(format!("* {} (copied in by bspice)", c.text), Some((c.file, c.line)));
                        for l in lines {
                            deck.push(l, Some((c.file, c.line)));
                        }
                        continue;
                    }
                }
                deck.push(format!("* {} (inlined by bspice)", c.text), Some((c.file, c.line)));
                continue;
            }
            if let Some(t) = state_file_fixed(lib, c.file, &c.text) {
                deck.push(t, Some((c.file, c.line)));
                continue;
            }
            match pdk_scaled(lib, c.file, &c.text) {
                Some(t) => deck.push(t, Some((c.file, c.line))),
                None => deck.push(c.text.clone(), Some((c.file, c.line))),
            }
        }
        deck.push(".ends", Some((s.file, if s.end_line == usize::MAX { s.line } else { s.end_line })));
    }
    deck.subckt_defs = subckts;
    // vendor text ngspice runs but reads differently (ideal-diode Roff, `(area)`, `IS=..A`, Diotec Vz offset)
    crate::ngcompat::apply(&mut deck, lib.files[root_file].features.dialect());
    crate::ngmath::apply(&mut deck);
    crate::pinzero::apply(&mut deck);
    crate::moslevel::apply(&mut deck, lib, root_file);
    deck
}

/// The element lines of the file a `.include` card inside a subcircuit body names, when that file defines no subcircuit (the
/// closure inlines definitions; a file of plain element and `.model` lines has to be copied in). The path is read relative to
/// the card's own file. Comments, `.end` and blank lines are dropped; continuation lines are joined.
pub fn body_include_lines(lib: &Library, file: usize, card: &str) -> Option<Vec<String>> {
    let arg = card.split_whitespace().nth(1)?.trim_matches('"').trim_matches('\'');
    let base = lib.files.get(file)?.path.parent()?.to_path_buf();
    // relative to the card's file, every part of the path matched without case on a case-sensitive file system: a deck
    // made on Windows writes `.INC BODY.INC` for body.inc (D58, ETech 78xx.sub)
    let rel = arg.replace('\\', "/");
    let absolute = std::path::Path::new(arg).is_absolute();
    if !(if absolute { lib.names_here(file, arg) } else { crate::local::resolve(&base, arg).is_some() }) {
        return None;
    }
    let path = if absolute { std::path::PathBuf::from(arg) } else { crate::parse::join_any_case(&base, &rel).unwrap_or_else(|| base.join(&rel)) };
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 200_000 {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(&path).ok()?).into_owned();
    let mut out: Vec<String> = vec![];
    for raw in text.lines() {
        let l = raw.trim();
        let low = l.to_ascii_lowercase();
        if l.is_empty() || l.starts_with('*') || low.split_whitespace().next() == Some(".end") {
            continue;
        }
        if low.starts_with(".subckt") || low.starts_with(".ends") || low.starts_with(".include") || low.starts_with(".inc ") || low.starts_with(".lib") {
            return None;
        }
        if let Some(rest) = l.strip_prefix('+') {
            match out.last_mut() {
                Some(prev) => {
                    prev.push(' ');
                    prev.push_str(rest.trim());
                }
                None => return None,
            }
        } else {
            out.push(l.to_string());
        }
    }
    // a file of definitions only (`.model` / `.param`) is the closure's business: copying it would define everything twice
    if !out.iter().any(|l| !l.starts_with('.')) {
        None
    } else {
        Some(out)
    }
}

/// Binned model cards of `name` (`name.0`, `name.1`, ...; sky130, BSIM libraries): top-level definitions in `file`, else
/// in any file that is not a resolver dependency, else in the file the name is bound to.
fn binned(lib: &Library, name: &str, file: usize) -> Vec<usize> {
    let n = name.to_ascii_lowercase();
    // cheap test first (hash lookups): bins are numbered from 0 or 1
    if lib.find_model(&format!("{n}.0"), None).is_none() && lib.find_model(&format!("{n}.1"), None).is_none() && !lib.dep_binds.contains_key(&format!("m:{n}")) {
        return vec![];
    }
    let is_bin = |m: &crate::parse::ModelDef| {
        let b = m.name.as_bytes();
        m.parent.is_none() && b.len() > n.len() + 1 && b[..n.len()].eq_ignore_ascii_case(n.as_bytes()) && b[n.len()] == b'.' && b[n.len() + 1..].iter().all(|c| c.is_ascii_digit())
    };
    let pick = |f: &dyn Fn(usize) -> bool| -> Vec<usize> { lib.models.iter().enumerate().filter(|(_, m)| f(m.file) && is_bin(m)).map(|(i, _)| i).collect() };
    let v = pick(&|f| f == file);
    if !v.is_empty() {
        return v;
    }
    let v = pick(&|f| !lib.dep_files.contains_key(&f));
    if !v.is_empty() {
        return v;
    }
    match lib.dep_binds.get(&format!("m:{n}")) {
        Some(&bf) => pick(&|f| f == bf),
        None => vec![],
    }
}

/// Lower-case identifiers of a card.
fn idents(s: &str, out: &mut BTreeSet<String>) {
    let mut cur = String::new();
    for c in s.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_alphanumeric() || c == '_' {
            cur.push(c.to_ascii_lowercase());
        } else if !cur.is_empty() {
            if !cur.chars().next().unwrap().is_ascii_digit() {
                out.insert(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
}

/// Names a `.param a=1 b=2` / `.func f(x) {...}` card defines (lower case).
pub(crate) fn defined_names(card: &str) -> Vec<String> {
    let t = card.trim();
    let w = t.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let rest = t[w.len().min(t.len())..].trim();
    if w == ".func" {
        let end = rest.find(|c: char| c == '(' || c.is_whitespace() || c == '=').unwrap_or(rest.len());
        return vec![rest[..end].to_ascii_lowercase()];
    }
    split_tokens(rest).iter().filter_map(|tok| tok.split_once('=').map(|(a, _)| a.trim().to_ascii_lowercase())).collect()
}

/// Tokens of an element card, with SIMetrix-style glued instance parameters split off: `PSW2{RON=1e-5 ROFF=0.1}`
/// (KiCad spice_complete power MOSFETs) gives `PSW2` and `{RON=1e-5 ROFF=0.1}`, so the subcircuit name is found.
pub fn inst_tokens(card: &str) -> Vec<String> {
    let mut out = vec![];
    for t in split_tokens(card) {
        if let Some(k) = t.find('{') {
            let (a, b) = t.split_at(k);
            if k > 0 && !a.contains('=') && a.chars().all(|c| c.is_ascii_alphanumeric() || "_.-$#!".contains(c)) {
                out.push(a.to_string());
                out.push(b.to_string());
                continue;
            }
        }
        out.push(t);
    }
    out
}

/// Candidate model / subcircuit names on an element card (tokens after the instance name that
/// are not numbers, nodes with `=`, or keywords).
pub fn references(card: &str) -> Vec<String> {
    let t = card.trim();
    let first = t.chars().next().unwrap_or(' ').to_ascii_lowercase();
    if !first.is_ascii_alphabetic() {
        return vec![];
    }
    if matches!(first, 'b' | 'e' | 'g' | 'f' | 'h' | 'r' | 'c' | 'l' | 'v' | 'i' | 'k' | 't') {
        // R/C/L may carry a model name too (rare); E/G/F/H/B are expressions
        if !matches!(first, 'r' | 'c' | 'l') {
            return vec![];
        }
    }
    let toks = inst_tokens(t);
    let mut out = Vec::new();
    for (k, tok) in toks.iter().enumerate().skip(1) {
        let lower = tok.to_ascii_lowercase();
        if lower == "params:" {
            break;
        }
        if tok.contains('=') || tok.starts_with('{') || tok.starts_with('(') || tok.starts_with('%') || tok.starts_with('[') {
            continue;
        }
        if crate::text::spice_num(tok).is_some() && k > 1 {
            // numbers can be names of nodes, never of models we resolve except digit-led models
            // like 1N4148: keep tokens with letters after digits
            if !tok.chars().any(|c| c.is_ascii_alphabetic()) {
                continue;
            }
        }
        out.push(tok.clone());
    }
    out
}

/// Is `name` the subcircuit name of an X card (the last token before params)?
fn is_last_ref(card: &str, name: &str) -> bool {
    let toks = inst_tokens(card);
    let mut last = None;
    for t in toks.iter().skip(1) {
        if t.eq_ignore_ascii_case("params:") || t.contains('=') {
            break;
        }
        last = Some(t);
    }
    last.map(|l| l.eq_ignore_ascii_case(name)).unwrap_or(false)
}

/// The subcircuit name of an `X` card.
pub fn x_subckt_name(card: &str) -> Option<String> {
    let toks = inst_tokens(card);
    let mut last = None;
    for t in toks.iter().skip(1) {
        if t.eq_ignore_ascii_case("params:") || t.contains('=') {
            break;
        }
        last = Some(t.clone());
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// FX4: ngspice 47 crashed loading a d_state card whose state_file path held `temp` or `vt` as a whole lower-case
    /// word (the 0.8.0 suite's temp folder `D:/BetterSPICE-temp/...`: every KiCad 74LS393 crashed bspice).
    #[test]
    fn ngspice_path_words_are_found_as_whole_lower_case_words() {
        for bad in ["D:/BetterSPICE-temp/x/count16.txt", "/home/u/temp/count16.txt", "C:/a+temp/c.txt", "C:/a-vt/c.txt", "C:/a-temper/c.txt", "C:/a temp/c.txt", "C:/a.temp/c.txt", "/temp.x/c"] {
            assert!(!ngspice_safe_path(bad), "{bad}");
        }
        for good in ["C:/Users/u/AppData/Local/Temp/bspice-xspice-state/count16.txt", "C:/a_temp_b/c.txt", "C:/a-tempo/c.txt", "C:/a-TEMP/c.txt", "C:/a-dtemp/c.txt", "C:/a-vt0/c.txt", "C:/a-time/c.txt"] {
            assert!(ngspice_safe_path(good), "{good}");
        }
    }

    #[test]
    fn a_state_file_in_a_temp_named_folder_gets_a_path_ngspice_loads() {
        let dir = std::env::temp_dir().join(format!("bs-deck-state-{}", std::process::id())).join("Suite-temp").join("dig");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.txt"), "0 0s 0 -> 0\n").unwrap();
        std::fs::write(dir.join("l.lib"), ".subckt OWN clk r q\nacount [low] clk r [q] own\n.model own d_state(state_file=mine.txt)\n.ends\n").unwrap();
        let mut lib = Library::new();
        let f = lib.load_file(&dir.join("l.lib")).unwrap();
        let card = &lib.models[lib.find_model("own", Some(f)).unwrap()].card.clone();
        let fixed = state_file_fixed(&lib, f, card).expect("an absolute path");
        let p = fixed.split('"').nth(1).unwrap();
        assert!(ngspice_safe_path(p), "{fixed}");
        assert_eq!(std::fs::read_to_string(p).unwrap(), "0 0s 0 -> 0\n", "{fixed}");
        // the table is a copy in BetterSPICE's own state folder, the only place the deck filter lets ngspice read one from
        assert!(bs_ngspice::deck_allow::own_state_file(p), "{fixed}");
        // an absolute path, a folder or `..` in the vendor text is a path the text chooses: never resolved or copied
        // (item 2.10), the deck filter leaves the card out
        let abs = dir.join("mine.txt").to_string_lossy().replace('\\', "/");
        for name in [format!("\"{abs}\""), "\"C:/Users/u/Temp/x.txt\"".into(), "../dig/mine.txt".into(), "dig/mine.txt".into(), "..\\dig\\mine.txt".into()] {
            assert!(state_file_fixed(&lib, f, &format!(".model own d_state(state_file={name})")).is_none(), "{name}");
        }
        let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn closure_pulls_dependencies_only() {
        let mut lib = Library::new();
        lib.load_text(
            Path::new("mem/c.lib"),
            ".param K=2\n.model DA D(IS=1n)\n.model DB D(IS=2n)\n.model DC ako:DA D(N=2)\n\
             .subckt INNER a b\nD1 a b DC\nR1 a b {K}\n.ends\n.subckt TOP 1 2\nX1 1 2 INNER\nD2 1 2 DA\nX2 1 2 NOWHERE\n.ends\n.subckt OTHER 1\nD1 1 0 DB\n.ends\n",
        );
        let top = lib.find_subckt("TOP", None).unwrap();
        let d = closure(&lib, DefRef::Subckt(top));
        let t = d.text();
        assert!(t.contains(".param K=2"));
        assert!(t.contains(".model DA") && t.contains(".model DC"), "{t}");
        assert!(!t.contains(".model DB"), "{t}");
        assert!(!t.contains("OTHER"), "{t}");
        assert!(t.find(".subckt INNER").unwrap() < t.find(".subckt TOP").unwrap());
        assert_eq!(d.missing.len(), 1);
        assert_eq!(d.missing[0].0, "NOWHERE");
        assert_eq!(d.missing[0].2, 12);
        assert_eq!(d.locate("NOWHERE").map(|x| x.1), Some(12));
    }

    /// HP3: `.lib "file" SECTION` reads only that section (ngspice manual, `.lib`: "the library section ... is
    /// included"; HSPICE the same). The section was recorded and then ignored: the first section's model was taken.
    #[test]
    fn a_lib_card_with_a_section_reads_that_section() {
        let dir = std::env::temp_dir().join(format!("bs-deck-libsec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sec.lib"),
            "* corners\n.lib TYP\n.param KX=1\n.model DS D(IS=1e-14)\n.lib \"sec.lib\" COMMON\n.endl TYP\n\
             .lib FAST\n.param KX=2\n.model DS D(IS=1e-10)\n.lib \"sec.lib\" COMMON\n.endl FAST\n\
             .lib COMMON\n.subckt HLP a b\nR1 a b {KX*1k}\n.ends\n.endl COMMON\n",
        )
        .unwrap();
        for (lib_file, sec, is, kx) in [("a.lib", "TYP", "IS=1e-14", "KX=1"), ("b.lib", "FAST", "IS=1e-10", "KX=2"), ("c.lib", "fast", "IS=1e-10", "KX=2")] {
            std::fs::write(dir.join(lib_file), format!("* {sec}\n.lib \"sec.lib\" {sec}\n.subckt U{sec} out\nI1 0 out 1m\nD1 out 0 DS\nX1 out 0 HLP\n.ends\n")).unwrap();
            let mut lib = Library::new();
            lib.load_file(&dir.join(lib_file));
            let u = lib.find_subckt(&format!("U{sec}"), None).unwrap();
            let t = closure(&lib, DefRef::Subckt(u)).text();
            assert!(t.contains(is) && t.matches(".model DS").count() == 1, "{lib_file}: {t}");
            // the section's own parameter only, and the nested `.lib` of the selected section is read too
            assert!(t.contains(&format!(".param {kx}")) && t.matches(".param KX").count() == 1, "{lib_file}: {t}");
            assert!(t.contains(".subckt HLP"), "{lib_file}: {t}");
        }
        // the root itself in a section: its names resolve in its own section
        let mut lib = Library::new();
        lib.load_file(&dir.join("sec.lib"));
        std::fs::write(dir.join("d.lib"), ".lib FAST\n.subckt UF out\nD1 out 0 DS\n.ends\n.endl\n.lib TYP\n.model DS D(IS=1e-15)\n.endl\n.lib FAST\n.model DS D(IS=1e-11)\n.endl\n").unwrap();
        let mut lib2 = Library::new();
        lib2.load_file(&dir.join("d.lib"));
        let u = lib2.find_subckt("UF", None).unwrap();
        let t = closure(&lib2, DefRef::Subckt(u)).text();
        assert!(t.contains("IS=1e-11") && !t.contains("IS=1e-15"), "{t}");
        // a file without section selections resolves as before (the first definition)
        assert_eq!(lib.models[lib.find_model("DS", None).unwrap()].get("is"), Some("1e-14"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn include_of_element_lines_inside_a_body_is_copied_in() {
        // ETech 78xx.sub: the subcircuit sets parameters and `.INC`s the regulator's body (plain element and .model lines)
        let dir = std::env::temp_dir().join(format!("bs-deck-inc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("body.inc"), "* body
R1 a b {Rv}
.MODEL DX D(IS=1n)
E1 b 0 a 0
+ 2

.END
").unwrap();
        std::fs::write(dir.join("m.lib"), ".subckt T a b
.PARAM Rv=1k
.INC BODY.INC
.ends
").unwrap();
        let mut lib = Library::new();
        lib.load_file(&dir.join("m.lib"));
        let t = lib.find_subckt("T", None).unwrap();
        let d = closure(&lib, DefRef::Subckt(t));
        let text = d.text();
        assert!(text.contains("R1 a b {Rv}") && text.contains(".MODEL DX D(IS=1n)") && text.contains("E1 b 0 a 0 2"), "{text}");
        assert!(!text.contains(".END"), "{text}");
        // a file of definitions is left to the closure
        std::fs::write(dir.join("defs.inc"), ".subckt Z 1 2
R1 1 2 1
.ends
").unwrap();
        assert_eq!(body_include_lines(&lib, 0, ".inc defs.inc"), None);
        std::fs::write(dir.join("models.inc"), ".model Q1 PNP(Is=1e-16)
").unwrap();
        assert_eq!(body_include_lines(&lib, 0, ".inc models.inc"), None);
    }
}
