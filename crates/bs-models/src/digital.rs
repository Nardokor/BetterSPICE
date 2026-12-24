//! Digital and mixed-signal devices -> ngspice-native XSPICE / behavioural equivalents.
//!
//! **PSpice U-devices.** ngspice-47's PSpice mode translates U instances itself, but (measured on the
//! catalog) it only finds timing models defined inside the same subcircuit (most vendor libraries
//! define them after `.ends`), it ignores the IO models and the digital supply (outputs swing
//! 0-3.3 V, inputs switch at 1.65 V whatever the family), and the result only runs with
//! `ngbehavior=ps`. [`lower_udevices`] rewrites every U instance of a deck into XSPICE digital
//! primitives (`d_and`, `d_dff`, `d_jkff`, `d_srlatch`, `d_dlatch`, `d_tristate`, `d_pullup`, ...)
//! that run in native mode:
//!
//! - gates `buf inv and nand or nor xor nxor`, arrays (`anda(n,m)` ...), `ao oa aoi oai`, tristate
//!   gates (`buf3`, `and3(n)`, `buf3a(m)` ...), `dff jkff srff dltch` (n-bit), `pullup pulldn`,
//!   `dlyline`, `logicexp` (boolean expressions with `~ & ^ |`), `pindly` (pin-to-pin delays and
//!   TRISTATE enables; the delay of a CASE is the TRN_LH / TRN_HL branch, else the largest),
//!   `constraint` (timing checks only: dropped);
//! - delays from the timing models (`ugate utgate ueff ugff udly`): typical values, or MN/MX derived
//!   with PSpice's DIGMNTYSCALE 0.4 / DIGTYMXSCALE 1.6; `MNTYMXDLY=1|3` on the instance picks min/max;
//! - the analogue boundary honours the IO model: every node that is a subcircuit pin or touches an
//!   analogue element gets an input stage (adc_bridge on the input normalised to the digital supply,
//!   threshold by family: TTL 1.4 V, CMOS half supply, ECL VCC-1.29 V) or an output stage (a
//!   behavioural current source pulling to the supply through DRVH / DRVL of the `uio` model or the
//!   family default; open-collector `_OC` models only sink; tristate outputs are switched off by
//!   their enable). Outputs follow the supply node (`$G_DPWR`, optional VDD pins), so a 4000-series
//!   part at 10 V swings 10 V.
//! - global digital supplies (`$G_DPWR`, `$G_DGND`, `$G_CD4000_VDD`, ...) become local sources inside
//!   the subcircuit (5 V / 0 V; ECL VEE -5.2 V), as PSpice's default DIGIFPWR does.
//!
//! RAM/ROM, PLDs (`pland` ... with JEDEC files), `adc`/`dac` U-devices and `stim` stay unsupported.

use crate::fit_error::FitError;
use crate::deck::Deck;
use crate::parse::{parse_model_card, parse_subckt_header, split_tokens};
use crate::text::{fmt_num, spice_num};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Result of [`lower_udevices`].
#[derive(Clone, Debug, Default)]
pub struct Lowering {
    pub deck: Deck,
    pub rules: BTreeMap<String, usize>,
    /// (deck line index, message, construct): W_CONVERT notes.
    pub notes: Vec<(usize, String, String)>,
    /// Per subcircuit (lower-case name): its pins, the pins driven by digital outputs in its own body,
    /// and its X instances (child, nodes) -- see [`output_pins`].
    pub driven: HashMap<String, (Vec<String>, BTreeSet<String>, Vec<(String, Vec<String>)>)>,
}

const GATES: &[&str] = &["buf", "inv", "and", "nand", "or", "nor", "xor", "nxor"];

/// Is this card a PSpice digital U-device (and not a SPICE3 URC line `U1 a b c model`)?
pub fn is_udevice(line: &str) -> bool {
    let t = line.trim_start();
    if !t.starts_with(['u', 'U']) {
        return false;
    }
    let Some((prim, _, _)) = primitive(t) else { return false };
    known_primitive(&prim) || unsupported_primitive(&prim)
}

fn known_primitive(p: &str) -> bool {
    let base = p.trim_end_matches('a');
    GATES.contains(&p)
        || GATES.iter().any(|g| p == format!("{g}a"))
        || GATES.iter().any(|g| p == format!("{g}3") || p == format!("{g}3a"))
        || matches!(p, "ao" | "oa" | "aoi" | "oai" | "dff" | "jkff" | "srff" | "dltch" | "pullup" | "pulldn" | "dlyline" | "logicexp" | "pindly" | "constraint" | "wdthck" | "suhdck" | "stim" | "adc" | "dac")
        || base.is_empty()
}

fn unsupported_primitive(p: &str) -> bool {
    p.starts_with("pla") || p.starts_with("pld") || matches!(p, "ram" | "rom" | "fstim" | "inout")
}

/// Why a U-device stays unsupported (message for the converter's E_MODEL).
pub fn unsupported_reason(line: &str) -> String {
    let name = line.split_whitespace().next().unwrap_or("U");
    match primitive(line.trim_start()) {
        Some((p, _, _)) if unsupported_primitive(&p) => format!("PSpice digital U-device `{name}` ({}) has no ngspice equivalent (RAM/ROM and PLDs with a JEDEC fuse file are not converted).", p.to_ascii_uppercase()),
        Some((p, _, _)) => format!("PSpice digital U-device `{name}` ({}) could not be converted (node count does not match the primitive).", p.to_ascii_uppercase()),
        None => format!("PSpice digital U-device `{name}` could not be parsed."),
    }
}

/// `U1 nand(2) ...` -> ("nand", [2], rest after the parenthesis).
fn primitive(t: &str) -> Option<(String, Vec<usize>, String)> {
    let rest = t.trim_start();
    let sp = rest.find(char::is_whitespace)?;
    let after = rest[sp..].trim_start();
    let end = after.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(after.len());
    let prim = after[..end].to_ascii_lowercase();
    if prim.is_empty() || !prim.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let mut tail = after[end..].trim_start();
    let mut args = vec![];
    if let Some(inner) = tail.strip_prefix('(') {
        let close = inner.find(')')?;
        for a in inner[..close].split(',') {
            args.push(a.trim().parse::<usize>().ok()?);
        }
        tail = &inner[close + 1..];
    }
    Some((prim, args, tail.to_string()))
}

// ---------------------------------------------------------------- IO models

#[derive(Clone, Debug)]
struct Io {
    /// Output drive resistances (high, low), ohms.
    rh: f64,
    rl: f64,
    oc: bool,
    th: Threshold,
    /// Output high level below the supply (TTL totem pole ~1.5 V), volts.
    voh_drop: f64,
    /// ECL output levels relative to the positive supply (high, low).
    ecl: Option<(f64, f64)>,
    /// LTspice A-device output: levels and edges (expressions), relative to the common pin.
    lt: Option<LtOut>,
    /// PULLUP (true) / PULLDN (false): a resistive driver
    pull: Option<bool>,
    /// `DRVH` and `DRVL` as the deck's own I/O model gives them: the resistance of a PULLUP and of a PULLDN
    drv: (Option<f64>, Option<f64>),
}

#[derive(Clone, Debug)]
struct LtOut {
    vh: String,
    vl: String,
    rout: String,
    trise: Option<String>,
    tfall: Option<String>,
    cout: Option<String>,
}

#[derive(Clone, Debug)]
enum Threshold {
    /// expression (volts above the common pin; LTspice `Ref`)
    Expr(String),
    /// volts above the digital ground
    Abs(f64),
    /// fraction of the supply
    Rel(f64),
    /// volts relative to the positive supply (ECL)
    FromPwr(f64),
}

fn io_for(name: &str, models: &HashMap<String, (String, HashMap<String, f64>)>) -> Io {
    let n = name.to_ascii_uppercase();
    let oc = n.contains("_OC") || n.ends_with("OC") || n.contains("_OD");
    let cmos = n.contains("4000") || n.contains("HC") || n.contains("AC") || n.contains("CMOS") || n.contains("LV") || n.contains("AHC") || n.contains("VHC") || n.contains("CD4") || n.contains("HEF");
    let ttl_in = n.contains("HCT") || n.contains("ACT") || n.contains("FCT") || n.contains("ABT") || n.contains("BCT") || n.contains("LVT") || n.contains("TTL");
    let ecl = n.contains("10K") || n.contains("100K") || n.contains("ECL");
    let (mut rh, mut rl) = if n.contains("4000UB") {
        (721.0, 721.0)
    } else if n.contains("4000") {
        (1443.0, 1443.0)
    } else if n.contains("HC") {
        (87.0, 87.0)
    } else if n.contains("AC") || n.contains("CMOS") || n.contains("LV") {
        (24.5, 18.7)
    } else if n.contains("ALS") {
        (35.3, 46.9)
    } else if n.contains("AS") {
        (19.9, 19.8)
    } else if n.contains("LS") {
        (108.0, 157.0)
    } else if n.contains("IO_L") {
        (381.0, 169.0)
    } else if n.contains("IO_S") {
        (72.7, 60.6)
    } else if n.contains("IO_H") {
        (45.0, 57.6)
    } else if ecl {
        (6.0, 100.0)
    } else {
        (96.4, 104.0)
    };
    let mut drv = (None, None);
    if let Some((ty, p)) = models.get(&name.to_ascii_lowercase()) {
        if ty == "uio" {
            if let Some(h) = p.get("drvh").copied().filter(|x| *x > 0.0) {
                rh = h;
                drv.0 = Some(h);
            }
            if let Some(l) = p.get("drvl").copied().filter(|x| *x > 0.0) {
                rl = l;
                drv.1 = Some(l);
            }
        }
    }
    let th = if ecl {
        Threshold::FromPwr(-1.29)
    } else if ttl_in {
        Threshold::Abs(1.4)
    } else if cmos {
        Threshold::Rel(0.5)
    } else {
        Threshold::Abs(1.4)
    };
    let voh_drop = if cmos || ecl { 0.0 } else { 1.4 };
    Io { rh: rh.max(1e-3), rl: rl.max(1e-3), oc, th, voh_drop, ecl: if ecl { Some((-0.9, -1.75)) } else { None }, lt: None, pull: None, drv }
}

// ---------------------------------------------------------------- timing

struct Timing<'a> {
    p: Option<&'a HashMap<String, f64>>,
    /// 1 min, 2 typ, 3 max
    sel: u8,
}

impl Timing<'_> {
    fn get(&self, base: &str) -> Option<f64> {
        let p = self.p?;
        let g = |s: &str| p.get(&format!("{base}{s}")).copied().filter(|x| *x >= 0.0);
        let (mn, ty, mx) = (g("mn"), g("ty"), g("mx"));
        let ty2 = ty.or_else(|| match (mn, mx) {
            (Some(a), Some(b)) => Some((a + b) / 2.0),
            (None, Some(b)) => Some(b / 1.6),
            (Some(a), None) => Some(a / 0.4),
            _ => None,
        })?;
        Some(match self.sel {
            1 => mn.unwrap_or(ty2 * 0.4),
            3 => mx.unwrap_or(ty2 * 1.6),
            _ => ty2,
        })
    }
    fn d(&self, base: &str) -> f64 {
        self.get(base).unwrap_or(0.0)
    }
}

fn delay(x: f64) -> String {
    fmt_num(x.max(1e-12))
}

// ---------------------------------------------------------------- cells

#[derive(Clone, Debug)]
enum Port {
    In(String),
    Vec(Vec<String>),
    Out(String),
    Null,
}

#[derive(Clone, Debug)]
struct Cell {
    name: String,
    ports: Vec<Port>,
    model: String,
    mtype: &'static str,
    params: Vec<(String, String)>,
}

/// A U output that drives `target` from the digital net `data` (and an enable net when tristate).
#[derive(Clone, Debug)]
struct Driver {
    target: String,
    data: String,
    enable: Option<String>,
    io: Io,
    /// line index of the U card
    k: usize,
}

#[derive(Default)]
struct Scope {
    cells: Vec<(usize, Cell)>,
    drivers: Vec<Driver>,
    /// nodes read by digital inputs (original names, without `~`)
    readers: BTreeSet<String>,
    /// io model per read node (first reader's)
    reader_io: HashMap<String, Io>,
    counter: usize,
    consts: BTreeSet<&'static str>,
    supplies: BTreeMap<String, f64>,
    /// supply pins (dpwr, dgnd) of the U card being lowered, per card and per read node
    cur: (String, String),
    /// extra lines (stimulus sources)
    extra: Vec<(usize, String)>,
    /// scope number: model names must be unique in the whole deck (the converter keys models by name)
    id: usize,
    card_sup: HashMap<usize, (String, String)>,
    reader_sup: HashMap<String, (String, String)>,
}

impl Scope {
    fn net(&mut self, hint: &str) -> String {
        self.counter += 1;
        format!("bsd{}_{}", self.counter, sanitize(hint))
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// Node of a U card as used in the lowered deck: `$G_...` globals become `bs_g_...`, `$D_HI` / `$D_LO`
/// constants, `$D_NC` no connection.
fn node_name(n: &str) -> String {
    let l = n.to_ascii_lowercase();
    if let Some(r) = l.strip_prefix("$g_") {
        return format!("bs_g_{}", sanitize(r));
    }
    if l.starts_with('$') {
        return format!("bs_{}", sanitize(&l[1..]));
    }
    // the generic `$` node-name rule of convert.rs has already renamed the constants (`$D_HI` -> `dlr_d_hi`) in some decks
    if matches!(l.as_str(), "dlr_d_hi" | "dlr_d_lo" | "dlr_d_nc") {
        return format!("bs_{}", &l[4..]);
    }
    n.to_string()
}

fn supply_default(node: &str) -> Option<f64> {
    let l = node.to_ascii_lowercase();
    match l.as_str() {
        "bs_d_hi" => return Some(5.0),
        "bs_d_lo" => return Some(0.0),
        _ => {}
    }
    let r = l.strip_prefix("bs_g_")?;
    Some(if r.contains("vee") {
        -5.2
    } else if r.contains("gnd") || r.contains("vss") || (r.contains("ecl") && r.contains("vcc")) {
        0.0
    } else {
        rail_voltage(r).unwrap_or(5.0)
    })
}

/// The voltage a global supply rail's name gives (`$G_DPWR_3V` is the 3.3 V logic supply of the PSpice libraries,
/// `$G_VDD_1_8V` 1.8 V, `$G_DPWR_5V` 5 V). None for a plain name such as `$G_DPWR` (the library's default, 5 V).
fn rail_voltage(rail: &str) -> Option<f64> {
    let body = rail.strip_suffix('v')?;
    let mut parts: Vec<&str> =
        body.rsplit('_').take_while(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).collect();
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    parts.reverse();
    let v: f64 = if parts.len() == 2 {
        format!("{}.{}", parts[0], parts[1]).parse().ok()?
    } else {
        format!("{}.0", parts[0]).parse().ok()?
    };
    if !(1.0..=100.0).contains(&v) {
        return None;
    }
    // a bare `3V` rail is the 3.3 V logic supply (`DPWR_3V`), not exactly 3.0 V
    Some(if (v - 3.0).abs() < 1e-9 { 3.3 } else { v })
}

/// Lower every PSpice U-device of `src` (see the module docs). None when the deck has none.
pub fn lower_udevices(src: &Deck) -> Option<Lowering> {
    if !src.lines.iter().any(|l| is_udevice(l) || lt_adevice_type(l).is_some()) {
        return None;
    }
    // timing and IO models of the deck
    let mut models: HashMap<String, (String, HashMap<String, f64>)> = HashMap::new();
    for l in &src.lines {
        if !l.trim_start().to_ascii_lowercase().starts_with(".model") {
            continue;
        }
        if let Some((name, mtype, _, params)) = parse_model_card(l) {
            let t = mtype.to_ascii_lowercase();
            if matches!(t.as_str(), "ugate" | "utgate" | "ueff" | "ugff" | "udly" | "uio" | "dig") {
                let mut m = HashMap::new();
                for p in params {
                    if let Some(v) = p.value.as_deref().and_then(|v| spice_num(v.trim_matches('"'))) {
                        m.insert(p.key.to_ascii_lowercase(), v);
                    }
                }
                models.insert(name.to_ascii_lowercase(), (t, m));
            }
        }
    }
    let mut out = Lowering::default();
    // subcircuits with PSpice OPTIONAL: pins: (regular pins, optional pins)
    let mut optional_of: HashMap<String, (usize, usize)> = HashMap::new();
    for l in &src.lines {
        if l.trim_start().to_ascii_lowercase().starts_with(".subckt") {
            if let Some((name, pins, opt, _)) = parse_subckt_header(l) {
                if !opt.is_empty() {
                    optional_of.insert(name.to_ascii_lowercase(), (pins.len(), opt.len()));
                }
            }
        }
    }
    // scopes: stack of (start line, pins, optional substitutions, scope)
    struct Frame {
        name: String,
        xs: Vec<(String, Vec<String>)>,
        pins: Vec<String>,
        subst: Vec<(String, String)>,
        analog: BTreeSet<String>,
        scope: Scope,
        first_u: Option<usize>,
        body: Vec<usize>,
    }
    let mut nscope = 0usize;
    let mut stack: Vec<Frame> = vec![Frame { name: String::new(), xs: vec![], pins: vec![], subst: vec![], analog: BTreeSet::new(), scope: Scope::default(), first_u: None, body: vec![] }];
    // first pass per scope is needed (analogue nodes are known only at .ends): buffer the lines of the
    // current scope and flush at `.ends`
    let mut pending: Vec<Vec<(String, Option<(usize, usize)>, usize)>> = vec![vec![]];
    let n = src.lines.len();
    for k in 0..n {
        let line = &src.lines[k];
        let w = line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        let origin = src.origin.get(k).copied().flatten();
        if w == ".subckt" {
            let (sname, pins, optional) = match parse_subckt_header(line) {
                Some((n, p, o, _)) => (n.to_ascii_lowercase(), p, o),
                None => (String::new(), vec![], vec![]),
            };
            let analog: BTreeSet<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
            nscope += 1;
            stack.push(Frame { name: sname, xs: vec![], pins, subst: optional, analog, scope: Scope { id: nscope, ..Default::default() }, first_u: None, body: vec![] });
            pending.push(vec![(line.clone(), origin, k)]);
            continue;
        }
        if w == ".ends" && stack.len() > 1 {
            let f = stack.pop().unwrap();
            let mut lines = pending.pop().unwrap();
            let pl: Vec<String> = f.pins.iter().map(|p| p.to_ascii_lowercase()).collect();
            let driven: BTreeSet<String> = f.scope.drivers.iter().map(|d| d.target.clone()).filter(|t| pl.contains(t)).collect();
            out.driven.insert(f.name.clone(), (pl, driven, f.xs.clone()));
            let gen = finish_scope(f.scope, &f.analog, f.first_u, &mut out);
            for (s, kk) in gen {
                lines.push((s, src.origin.get(kk).copied().flatten(), kk));
            }
            let _ = (&f.pins, &f.body);
            lines.push((line.clone(), origin, k));
            pending.last_mut().unwrap().extend(lines);
            continue;
        }
        let f = stack.last_mut().unwrap();
        if is_udevice(line) || lt_adevice_type(line).is_some() {
            // `U1 AND(2)DPWR DGND ...`: the node glued to the primitive must be a token of its own
            let spaced = if is_udevice(line) { line.replacen(')', ") ", 1) } else { line.clone() };
            let l2 = apply_subst(&f.subst, &spaced);
            let r = if is_udevice(line) { lower_one(&l2, k, &models, &mut f.scope) } else { lower_lta(&l2, k, &mut f.scope) };
            match r {
                Ok(rule) => {
                    *out.rules.entry(rule).or_insert(0) += 1;
                    if f.first_u.is_none() {
                        f.first_u = Some(k);
                    }
                    pending.last_mut().unwrap().push((format!("* {} {} -> XSPICE (crate::digital)", line.split_whitespace().next().unwrap_or(""), line.split_whitespace().nth(1).unwrap_or("").split('(').next().unwrap_or("")), origin, k));
                }
                Err(_) => pending.last_mut().unwrap().push((line.clone(), origin, k)),
            }
            continue;
        }
        let mut text = line.clone();
        if w.starts_with('x') {
            // an X card may connect the callee's OPTIONAL: pins explicitly; the converted header has
            // only the regular pins, so the extra nodes (the parent's DPWR / DGND) are dropped
            if let Some(sub) = crate::deck::x_subckt_name(line) {
                if let Some((np, no)) = optional_of.get(&sub.to_ascii_lowercase()) {
                    let toks = split_tokens(line);
                    if let Some(pos) = toks.iter().position(|t| t.eq_ignore_ascii_case(&sub)) {
                        let nn = pos.saturating_sub(1);
                        if nn > *np && nn <= np + no {
                            let mut v: Vec<String> = toks[..1 + np].to_vec();
                            v.extend(toks[pos..].iter().cloned());
                            text = v.join(" ");
                            *out.rules.entry("OPTIONAL: pins passed explicitly->dropped".into()).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        let line = &text.clone();
        if w.starts_with('x') {
            if let Some(sub) = crate::deck::x_subckt_name(line) {
                let toks = split_tokens(&apply_subst(&f.subst, line));
                if let Some(pos) = toks.iter().position(|t| t.eq_ignore_ascii_case(&sub)) {
                    f.xs.push((sub.to_ascii_lowercase(), toks[1..pos].iter().map(|t| node_name(t).to_ascii_lowercase()).collect()));
                }
            }
        }
        if !w.starts_with('.') && !w.starts_with('*') && !w.is_empty() {
            // analogue element: every token after the name may be a node; `$G_` globals and `$D_`
            // constants are renamed (`$` starts a comment in ngspice's native mode)
            let l2 = apply_subst(&f.subst, line);
            if l2.contains('$') {
                let toks: Vec<String> = l2
                    .split_whitespace()
                    .map(|t| {
                        if t.starts_with('$') && t[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                            let n = node_name(t);
                            if let Some(v) = supply_default(&n) {
                                f.scope.supplies.insert(n.clone(), v);
                                f.first_u.get_or_insert(k);
                            }
                            n
                        } else {
                            t.to_string()
                        }
                    })
                    .collect();
                text = toks.join(" ");
            }
            for t in split_tokens(&text).iter().skip(1) {
                if !t.contains('=') {
                    f.analog.insert(node_name(t).to_ascii_lowercase());
                }
            }
            // nodes inside behavioural expressions: V(a), V(a,b)
            for n in expr_nodes(&text) {
                f.analog.insert(node_name(&n).to_ascii_lowercase());
            }
        }
        f.body.push(k);
        pending.last_mut().unwrap().push((text, origin, k));
    }
    // unbalanced decks: close what is open
    while stack.len() > 1 {
        let f = stack.pop().unwrap();
        let mut lines = pending.pop().unwrap();
        for (s, kk) in finish_scope(f.scope, &f.analog, f.first_u, &mut out) {
            lines.push((s, src.origin.get(kk).copied().flatten(), kk));
        }
        pending.last_mut().unwrap().extend(lines);
    }
    let f = stack.pop().unwrap();
    let mut lines = pending.pop().unwrap();
    for (s, kk) in finish_scope(f.scope, &f.analog, f.first_u, &mut out) {
        lines.push((s, src.origin.get(kk).copied().flatten(), kk));
    }
    for (s, o, _) in lines {
        out.deck.push(s, o);
    }
    out.deck.missing = src.missing.clone();
    out.deck.encrypted = src.encrypted.clone();
    out.deck.implicit = src.implicit.clone();
    Some(out)
}

fn apply_subst(subst: &[(String, String)], line: &str) -> String {
    if subst.is_empty() {
        return line.to_string();
    }
    line.split_whitespace().map(|t| subst.iter().find(|(a, _)| a.eq_ignore_ascii_case(t)).map(|(_, b)| b.clone()).unwrap_or_else(|| t.to_string())).collect::<Vec<_>>().join(" ")
}

/// Split the node / model / parameter part of a U card (after the primitive).
fn u_tokens(tail: &str) -> (Vec<String>, Vec<(String, String)>) {
    let mut toks = vec![];
    let mut params = vec![];
    for t in split_tokens(tail) {
        match t.split_once('=') {
            Some((a, b)) => params.push((a.to_ascii_lowercase(), b.to_string())),
            None => toks.push(t),
        }
    }
    (toks, params)
}

fn sel_of(params: &[(String, String)]) -> u8 {
    params.iter().find(|(k, _)| k == "mntymxdly").and_then(|(_, v)| v.trim().parse::<u8>().ok()).filter(|x| (1..=3).contains(x)).unwrap_or(2)
}

/// Lower one U card into cells and drivers of `sc`. Returns the rule id.
fn lower_one(line: &str, k: usize, models: &HashMap<String, (String, HashMap<String, f64>)>, sc: &mut Scope) -> Result<String, FitError> {
    match lower_one_x(line, k, models, sc, false) {
        // Xyce U devices name one DIG model; its .model may live in another file
        Err(e) if e == "nodes".into() => lower_one_x(line, k, models, sc, true),
        r => r,
    }
}

fn lower_one_x(line: &str, k: usize, models: &HashMap<String, (String, HashMap<String, f64>)>, sc: &mut Scope, single_model: bool) -> Result<String, FitError> {
    let name = line.split_whitespace().next().unwrap_or("U").to_string();
    let (prim, args, tail) = primitive(line.trim_start()).ok_or("parse")?;
    if unsupported_primitive(&prim) {
        return Err("unsupported".into());
    }
    match prim.as_str() {
        "logicexp" => return lower_logicexp(&name, &args, &tail, k, models, sc),
        "pindly" => return lower_pindly(&name, &args, &tail, k, models, sc),
        "constraint" | "wdthck" | "suhdck" => return Ok("PSpice CONSTRAINT/WDTHCK/SUHDCK->dropped (timing checks only)".into()),
        "stim" => return lower_stim(&name, &args, &tail, k, models, sc),
        _ => {}
    }
    let (toks, params) = u_tokens(&tail);
    let sel = sel_of(&params);
    // power pins first, then nodes, then the timing model and the IO model
    // Xyce U devices name one DIG model (no timing / IO pair)
    let xyce = toks.last().and_then(|t| models.get(&t.to_ascii_lowercase())).map(|(t, _)| t == "dig").unwrap_or(false) || single_model;
    let nio = if matches!(prim.as_str(), "pullup" | "pulldn") || xyce { 1 } else { 2 };
    if toks.len() < 2 + nio {
        return Err("nodes".into());
    }
    let dpwr = node_name(&toks[0]);
    let dgnd = node_name(&toks[1]);
    let iom = toks[toks.len() - 1].clone();
    let tm = if nio == 2 { Some(toks[toks.len() - 2].clone()) } else { None };
    let nodes: Vec<String> = toks[2..toks.len() - nio].iter().map(|t| node_name(t)).collect();
    let io = io_for(&iom, models);
    for s in [&dpwr, &dgnd] {
        if let Some(v) = supply_default(s) {
            sc.supplies.insert(s.clone(), v);
        }
    }
    sc.cur = (dpwr.clone(), dgnd.clone());
    sc.card_sup.insert(k, sc.cur.clone());
    let tmp = tm.as_ref().and_then(|t| models.get(&t.to_ascii_lowercase())).map(|(_, p)| p);
    let tim = Timing { p: tmp, sel };
    let a = |i: usize| args.get(i).copied();
    let ctx = Ctx { k, dpwr: dpwr.clone(), dgnd: dgnd.clone(), io: io.clone() };
    let base = prim.trim_end_matches('a');
    // gates
    let gate_of = |g: &str| -> Option<(&'static str, bool)> {
        Some(match g {
            "buf" => ("d_buffer", false),
            "inv" => ("d_inverter", false),
            "and" => ("d_and", true),
            "nand" => ("d_nand", true),
            "or" => ("d_or", true),
            "nor" => ("d_nor", true),
            "xor" => ("d_xor", false),
            "nxor" => ("d_xnor", false),
            _ => return None,
        })
    };
    let rd = tim.d("tplh");
    let fd = tim.d("tphl");
    if let Some((mt, multi)) = gate_of(&prim) {
        // single gate: buf/inv 1 input, others n inputs
        let ni = if multi { a(0).unwrap_or(2) } else { fixed_n(&prim) };
        if nodes.len() != ni + 1 {
            return Err("nodes".into());
        }
        add_gate(sc, &ctx, &name, mt, &nodes[..ni], &nodes[ni], rd, fd, None);
        return Ok(format!("U {}->{mt}", prim.to_ascii_uppercase()));
    }
    if prim.ends_with('a') && !prim.ends_with("3a") {
        if let Some((mt, multi)) = gate_of(base) {
            let (ni, m) = if multi { (a(0).unwrap_or(2), a(1).unwrap_or(1)) } else { (fixed_n(base), a(0).unwrap_or(1)) };
            if nodes.len() != ni * m + m {
                return Err("nodes".into());
            }
            for g in 0..m {
                add_gate(sc, &ctx, &format!("{name}_{g}"), mt, &nodes[g * ni..(g + 1) * ni], &nodes[ni * m + g], rd, fd, None);
            }
            return Ok(format!("U {}->{mt}", prim.to_ascii_uppercase()));
        }
    }
    // tristate gates: buf3 in en out | and3(n) in.. en out | buf3a(m) | and3a(n,m)
    if let Some(g) = prim.strip_suffix("3a").or(prim.strip_suffix('3')) {
        if let Some((mt, multi)) = gate_of(g) {
            let arr = prim.ends_with("3a");
            let (ni, m) = match (multi, arr) {
                (false, false) => (fixed_n(g), 1),
                (true, false) => (a(0).unwrap_or(2), 1),
                (false, true) => (fixed_n(g), a(0).unwrap_or(1)),
                (true, true) => (a(0).unwrap_or(2), a(1).unwrap_or(1)),
            };
            if nodes.len() != ni * m + 1 + m {
                return Err("nodes".into());
            }
            let en = nodes[ni * m].clone();
            let (ze, ez) = ((tim.d("tpzh") + tim.d("tpzl")) / 2.0, (tim.d("tphz") + tim.d("tplz")) / 2.0);
            for g2 in 0..m {
                add_gate(sc, &ctx, &format!("{name}_{g2}"), mt, &nodes[g2 * ni..(g2 + 1) * ni], &nodes[ni * m + 1 + g2], rd, fd, Some((en.clone(), ze, ez)));
            }
            return Ok(format!("U {}->{mt}+tristate", prim.to_ascii_uppercase()));
        }
    }
    match prim.as_str() {
        "ao" | "oa" | "aoi" | "oai" => {
            let (ni, m) = (a(0).unwrap_or(2), a(1).unwrap_or(2));
            if nodes.len() != ni * m + 1 {
                return Err("nodes".into());
            }
            let (first, second) = match prim.as_str() {
                "ao" => ("d_and", "d_or"),
                "aoi" => ("d_and", "d_nor"),
                "oa" => ("d_or", "d_and"),
                _ => ("d_or", "d_nand"),
            };
            let mut mids = vec![];
            for g in 0..m {
                let mid = sc.net(&format!("{name}_{g}"));
                let ins: Vec<Port> = nodes[g * ni..(g + 1) * ni].iter().map(|x| reader(sc, x, &io)).collect();
                let port = if ins.len() == 1 { ins.into_iter().next().unwrap() } else { Port::Vec(ins.into_iter().map(port_text).collect()) };
                sc.cells.push((k, Cell { name: format!("{name}_{g}"), ports: vec![port, Port::Out(mid.clone())], model: format!("{name}_m1"), mtype: if ni == 1 { "d_buffer" } else { first }, params: vec![("rise_delay".into(), delay(0.0)), ("fall_delay".into(), delay(0.0))] }));
                mids.push(mid);
            }
            let data = sc.net(&nodes[ni * m]);
            sc.cells.push((k, Cell { name: format!("{name}_o"), ports: vec![Port::Vec(mids), Port::Out(data.clone())], model: format!("{name}_m2"), mtype: second, params: vec![("rise_delay".into(), delay(rd)), ("fall_delay".into(), delay(fd))] }));
            sc.drivers.push(Driver { target: nodes[ni * m].to_ascii_lowercase(), data, enable: None, io, k });
            Ok(format!("U {}->d_and/d_or", prim.to_ascii_uppercase()))
        }
        "dff" | "jkff" | "srff" | "dltch" => {
            let m = a(0).unwrap_or(1);
            let per = match prim.as_str() {
                "jkff" | "srff" => 4,
                _ => 3,
            };
            if nodes.len() != 3 + per * m {
                return Err("nodes".into());
            }
            let (preb, clrb, clk) = (nodes[0].clone(), nodes[1].clone(), nodes[2].clone());
            let set = active_low(sc, &preb, &io);
            let reset = active_low(sc, &clrb, &io);
            let col = |c: usize, i: usize| nodes[3 + c * m + i].clone();
            let (mtype, rule) = match prim.as_str() {
                "dff" => ("d_dff", "U DFF->d_dff"),
                "jkff" => ("d_jkff", "U JKFF->d_jkff (negative edge)"),
                "srff" => ("d_srlatch", "U SRFF->d_srlatch"),
                _ => ("d_dlatch", "U DLTCH->d_dlatch"),
            };
            let params: Vec<(String, String)> = match prim.as_str() {
                "dff" | "jkff" => {
                    // XSPICE adds rise_delay / fall_delay to clk_delay, set_delay and reset_delay
                    let (lh, hl) = (tim.d("tpclkqlh"), tim.d("tpclkqhl"));
                    let base = lh.min(hl);
                    let (rise, fall) = (lh - base, hl - base);
                    vec![
                        ("clk_delay".into(), delay(base)),
                        ("set_delay".into(), delay(tim.d("tppcqlh") - rise)),
                        ("reset_delay".into(), delay(tim.d("tppcqhl") - fall)),
                        ("rise_delay".into(), delay(rise)),
                        ("fall_delay".into(), delay(fall)),
                    ]
                }
                "srff" => vec![
                    ("sr_delay".into(), delay((tim.d("tpsrqlh") + tim.d("tpsrqhl")) / 2.0)),
                    ("enable_delay".into(), delay((tim.d("tpgqlh") + tim.d("tpgqhl")) / 2.0)),
                    ("set_delay".into(), delay((tim.d("tppcqlh") + tim.d("tppcqhl")) / 2.0)),
                    ("reset_delay".into(), delay((tim.d("tppcqlh") + tim.d("tppcqhl")) / 2.0)),
                    ("rise_delay".into(), delay(0.0)),
                    ("fall_delay".into(), delay(0.0)),
                ],
                _ => vec![
                    ("data_delay".into(), delay((tim.d("tpdqlh") + tim.d("tpdqhl")) / 2.0)),
                    ("enable_delay".into(), delay((tim.d("tpgqlh") + tim.d("tpgqhl")) / 2.0)),
                    ("set_delay".into(), delay((tim.d("tppcqlh") + tim.d("tppcqhl")) / 2.0)),
                    ("reset_delay".into(), delay((tim.d("tppcqlh") + tim.d("tppcqhl")) / 2.0)),
                    ("rise_delay".into(), delay(0.0)),
                    ("fall_delay".into(), delay(0.0)),
                ],
            };
            for i in 0..m {
                let (q, qb) = match prim.as_str() {
                    "jkff" | "srff" => (col(2, i), col(3, i)),
                    _ => (col(1, i), col(2, i)),
                };
                let qn = out_net(sc, &q, &io, k);
                let qbn = out_net(sc, &qb, &io, k);
                let clkp = match prim.as_str() {
                    "jkff" => invert(reader(sc, &clk, &io)),
                    _ => reader(sc, &clk, &io),
                };
                let mut ports = match prim.as_str() {
                    "jkff" | "srff" => vec![reader(sc, &col(0, i), &io), reader(sc, &col(1, i), &io)],
                    _ => vec![reader(sc, &col(0, i), &io)],
                };
                ports.push(clkp);
                ports.push(set.clone());
                ports.push(reset.clone());
                ports.push(qn);
                ports.push(qbn);
                sc.cells.push((k, Cell { name: format!("{name}_{i}"), ports, model: format!("{name}_m"), mtype, params: params.clone() }));
            }
            Ok(rule.into())
        }
        "pullup" | "pulldn" => {
            let m = a(0).unwrap_or(1).max(1);
            if nodes.len() != m {
                return Err("nodes".into());
            }
            let mut io = io.clone();
            io.pull = Some(prim == "pullup");
            for (i, nd) in nodes.iter().enumerate() {
                let data = sc.net(nd);
                sc.cells.push((k, Cell { name: format!("{name}_{i}"), ports: vec![Port::Out(data.clone())], model: format!("{name}_m"), mtype: if prim == "pullup" { "d_pullup" } else { "d_pulldown" }, params: vec![] }));
                sc.drivers.push(Driver { target: nd.to_ascii_lowercase(), data, enable: None, io: io.clone(), k });
            }
            Ok(format!("U {}->d_{}", prim.to_ascii_uppercase(), if prim == "pullup" { "pullup" } else { "pulldown" }))
        }
        "adc" | "dac" => {
            // ADC(n): in ref gnd cnvrt stat ovr db(n-1)..db0; DAC(n): out ref gnd db(n-1)..db0
            let n = a(0).unwrap_or(8).clamp(1, 32);
            let full = (1u64 << n) as f64;
            let id = sanitize(&name);
            if prim == "dac" {
                if nodes.len() != 3 + n {
                    return Err("nodes".into());
                }
                let (out, rf, gn) = (nodes[0].clone(), nodes[1].clone(), nodes[2].clone());
                let mut terms = vec![];
                for (j, b) in nodes[3..].iter().enumerate() {
                    let w = (1u64 << (n - 1 - j)) as f64;
                    let an = format!("bsdac_{id}_{j}");
                    let r = reader(sc, b, &io);
                    sc.cells.push((k, Cell { name: format!("{name}_b{j}"), ports: vec![Port::Vec(vec![port_text(r)]), Port::Vec(vec![an.clone()])], model: format!("{name}_mb"), mtype: "dac_bridge", params: vec![("out_low".into(), "0".into()), ("out_high".into(), "1".into()), ("out_undef".into(), "0".into())] }));
                    terms.push(format!("{}*v({an})", fmt_num(w)));
                }
                sc.extra.push((k, format!("b{id}_out {out} {gn} V=v({rf},{gn})*({})/{}", terms.join("+"), fmt_num(full))));
                return Ok("U DAC->dac_bridges + B-source (V(REF)*code/2^n)".into());
            }
            if nodes.len() != 6 + n {
                return Err("nodes".into());
            }
            let (inp, rf, gn) = (nodes[0].clone(), nodes[1].clone(), nodes[2].clone());
            let (stat, ovr) = (nodes[4].clone(), nodes[5].clone());
            let code = format!("min(max(floor(v({inp},{gn})/max(v({rf},{gn}),1e-9)*{f}),0),{m})", f = fmt_num(full), m = fmt_num(full - 1.0));
            for (j, b) in nodes[6..].iter().enumerate() {
                let w = (1u64 << (n - 1 - j)) as f64;
                let an = format!("bsadc_{id}_{j}");
                sc.extra.push((k, format!("b{id}_{j} {an} 0 V=floor({code}/{w})-2*floor({code}/{w2})", w = fmt_num(w), w2 = fmt_num(2.0 * w))));
                if b.eq_ignore_ascii_case("bs_d_nc") {
                    continue;
                }
                let data = sc.net(b);
                sc.cells.push((k, Cell { name: format!("{name}_b{j}"), ports: vec![Port::Vec(vec![an]), Port::Vec(vec![data.clone()])], model: format!("{name}_ma"), mtype: "adc_bridge", params: vec![("in_low".into(), "0.5".into()), ("in_high".into(), "0.5".into()), ("rise_delay".into(), "1e-12".into()), ("fall_delay".into(), "1e-12".into())] }));
                sc.drivers.push(Driver { target: b.to_ascii_lowercase(), data, enable: None, io: io.clone(), k });
            }
            // over-range flag; STAT (conversion in progress) stays low: the conversion is continuous
            let an = format!("bsadc_{id}_ovr");
            sc.extra.push((k, format!("b{id}_ovr {an} 0 V=v({inp},{gn})>=v({rf},{gn})?1:0")));
            for (t, src) in [(ovr, Some(an)), (stat, None)] {
                if t.eq_ignore_ascii_case("bs_d_nc") {
                    continue;
                }
                let data = sc.net(&t);
                match src {
                    Some(an) => sc.cells.push((k, Cell { name: format!("{name}_ovr"), ports: vec![Port::Vec(vec![an]), Port::Vec(vec![data.clone()])], model: format!("{name}_ma"), mtype: "adc_bridge", params: vec![("in_low".into(), "0.5".into()), ("in_high".into(), "0.5".into()), ("rise_delay".into(), "1e-12".into()), ("fall_delay".into(), "1e-12".into())] })),
                    None => sc.cells.push((k, Cell { name: format!("{name}_stat"), ports: vec![Port::Out(data.clone())], model: format!("{name}_ms"), mtype: "d_pulldown", params: vec![] })),
                }
                sc.drivers.push(Driver { target: t.to_ascii_lowercase(), data, enable: None, io: io.clone(), k });
            }
            Ok("U ADC->B-source quantiser + adc_bridges (continuous conversion; approximate)".into())
        }
        "dlyline" => {
            if nodes.len() != 2 {
                return Err("nodes".into());
            }
            let d = tim.d("dly");
            add_gate(sc, &ctx, &name, "d_buffer", &nodes[..1], &nodes[1], d, d, None);
            Ok("U DLYLINE->d_buffer".into())
        }
        _ => Err("unsupported".into()),
    }
}

/// Inputs of the gates without an input count: buf / inv 1, xor / nxor 2.
fn fixed_n(g: &str) -> usize {
    if g.starts_with("xor") || g.starts_with("nxor") {
        2
    } else {
        1
    }
}

struct Ctx {
    k: usize,
    #[allow(dead_code)]
    dpwr: String,
    #[allow(dead_code)]
    dgnd: String,
    io: Io,
}

fn port_text(p: Port) -> String {
    match p {
        Port::In(s) | Port::Out(s) => s,
        Port::Vec(v) => format!("[{}]", v.join(" ")),
        Port::Null => "NULL".into(),
    }
}

fn invert(p: Port) -> Port {
    match p {
        Port::In(s) => Port::In(if let Some(r) = s.strip_prefix('~') { r.to_string() } else { format!("~{s}") }),
        x => x,
    }
}

/// Input port reading the original node `n` (resolved to a digital net in [`finish_scope`]).
fn reader(sc: &mut Scope, n: &str, io: &Io) -> Port {
    let l = n.to_ascii_lowercase();
    match l.as_str() {
        "bs_d_hi" => {
            sc.consts.insert("hi");
            return Port::In("bsd_hi".into());
        }
        "bs_d_lo" | "bs_d_x" | "bs_d_nc" => {
            sc.consts.insert("lo");
            return Port::In("bsd_lo".into());
        }
        _ => {}
    }
    sc.readers.insert(l.clone());
    sc.reader_io.entry(l.clone()).or_insert_with(|| io.clone());
    let cur = sc.cur.clone();
    sc.reader_sup.entry(l.clone()).or_insert(cur);
    Port::In(format!("@{l}"))
}

/// Active-low preset / clear pin -> XSPICE active-high set / reset port.
fn active_low(sc: &mut Scope, n: &str, io: &Io) -> Port {
    match n.to_ascii_lowercase().as_str() {
        "bs_d_hi" | "bs_d_nc" => Port::Null,
        _ => invert(reader(sc, n, io)),
    }
}

/// Output port driving the original node `n`.
fn out_net(sc: &mut Scope, n: &str, io: &Io, k: usize) -> Port {
    if n.eq_ignore_ascii_case("bs_d_nc") {
        return Port::Null;
    }
    let data = sc.net(n);
    sc.drivers.push(Driver { target: n.to_ascii_lowercase(), data: data.clone(), enable: None, io: io.clone(), k });
    Port::Out(data)
}

#[allow(clippy::too_many_arguments)]
fn add_gate(sc: &mut Scope, cx: &Ctx, name: &str, mtype: &'static str, ins: &[String], out: &str, rd: f64, fd: f64, tri: Option<(String, f64, f64)>) {
    let ports_in: Vec<Port> = ins.iter().map(|x| reader(sc, x, &cx.io)).collect();
    let inport = if matches!(mtype, "d_buffer" | "d_inverter") || ports_in.len() == 1 {
        ports_in.into_iter().next().unwrap_or(Port::Null)
    } else {
        Port::Vec(ports_in.into_iter().map(port_text).collect())
    };
    let mtype = if !matches!(mtype, "d_buffer" | "d_inverter") && matches!(inport, Port::In(_)) {
        // one-input and/or/... gate
        match mtype {
            "d_nand" | "d_nor" | "d_xnor" => "d_inverter",
            _ => "d_buffer",
        }
    } else {
        mtype
    };
    if out.eq_ignore_ascii_case("bs_d_nc") {
        return;
    }
    let data = sc.net(out);
    sc.cells.push((cx.k, Cell { name: name.to_string(), ports: vec![inport, Port::Out(data.clone())], model: format!("{name}_m"), mtype, params: vec![("rise_delay".into(), delay(rd)), ("fall_delay".into(), delay(fd))] }));
    let enable = tri.map(|(en, ze, ez)| {
        let e = sc.net(&format!("{out}_en"));
        let r = reader(sc, &en, &cx.io);
        sc.cells.push((cx.k, Cell { name: format!("{name}_en"), ports: vec![r, Port::Out(e.clone())], model: format!("{name}_men"), mtype: "d_buffer", params: vec![("rise_delay".into(), delay(ze)), ("fall_delay".into(), delay(ez))] }));
        e
    });
    sc.drivers.push(Driver { target: out.to_ascii_lowercase(), data, enable, io: cx.io.clone(), k: cx.k });
}

/// `STIM(1,n) dpwr dgnd node io  t0 v0  t1 v1 ...` (one-bit stimulus, e.g. a power-on clear) ->
/// a PWL source and an adc_bridge. Labels, REPEAT and multi-bit values stay unsupported.
fn lower_stim(name: &str, args: &[usize], tail: &str, k: usize, models: &HashMap<String, (String, HashMap<String, f64>)>, sc: &mut Scope) -> Result<String, FitError> {
    if args.first().copied().unwrap_or(1) != 1 {
        return Err("multi-bit stim".into());
    }
    let toks: Vec<String> = tail.split_whitespace().filter(|t| !t.contains('=')).map(|s| s.to_string()).collect();
    if toks.len() < 4 {
        return Err("nodes".into());
    }
    let node = node_name(&toks[2]);
    let io = io_for(&toks[3], models);
    let mut t_abs = 0.0;
    let mut pwl: Vec<(f64, f64)> = vec![];
    // expand REPEAT FOREVER / REPEAT n TIMES ... ENDREPEAT (FOREVER: up to 2000 transitions)
    let mut flat: Vec<String> = vec![];
    let mut i = 0;
    let rest0 = &toks[4..];
    while i < rest0.len() {
        if rest0[i].eq_ignore_ascii_case("repeat") {
            let (count, skip) = match rest0.get(i + 1).map(|s| s.to_ascii_lowercase()) {
                Some(f) if f == "forever" => (usize::MAX, 2),
                Some(n) => (n.parse::<usize>().map_err(|_| "stim repeat")?, 3),
                None => return Err("stim repeat".into()),
            };
            let end = rest0[i..].iter().position(|t| t.eq_ignore_ascii_case("endrepeat")).ok_or("stim repeat")? + i;
            let body: Vec<String> = rest0[i + skip..end].to_vec();
            if body.is_empty() || body.iter().any(|t| !t.starts_with('+')  && t.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) && body.iter().position(|x| x == t).map(|p| p % 2 == 0).unwrap_or(false)) {
                return Err("stim repeat with absolute times".into());
            }
            let mut n = 0;
            while n < count && flat.len() < 4000 {
                flat.extend(body.iter().cloned());
                n += 1;
            }
            i = end + 1;
            continue;
        }
        flat.push(rest0[i].clone());
        i += 1;
    }
    let rest = &flat[..];
    if rest.len() % 2 != 0 {
        return Err("stim format".into());
    }
    for pair in rest.chunks(2) {
        let ts = pair[0].to_ascii_lowercase();
        let rel = ts.starts_with('+');
        let t = spice_num(ts.trim_start_matches('+')).ok_or("stim time")?;
        t_abs = if rel { t_abs + t } else { t };
        let v = match pair[1].to_ascii_uppercase().as_str() {
            "0" | "X" => 0.0,
            // Z releases the node (power-on clear pulses end with Z): read as inactive high
            "1" | "Z" => 1.0,
            _ => return Err("stim value".into()),
        };
        match pwl.last().copied() {
            // same time again (`0 0 +0us 1`): the later value wins
            Some((pt, _)) if t_abs <= pt => {
                let n = pwl.len();
                pwl[n - 1].1 = v;
            }
            Some((pt, pv)) => {
                let eps = 1e-12_f64.min((t_abs - pt) / 2.0);
                if pv != v {
                    pwl.push((t_abs - eps, pv));
                    pwl.push((t_abs, v));
                }
            }
            None => pwl.push((t_abs, v)),
        }
    }
    if pwl.is_empty() {
        return Err("stim empty".into());
    }
    sc.counter += 1;
    let a = format!("bsstim{}_{}", sc.counter, sanitize(name));
    let pts: Vec<String> = pwl.iter().map(|(t, v)| format!("{} {}", fmt_num(*t), fmt_num(*v))).collect();
    let data = sc.net(&node);
    sc.extra.push((k, format!("v{a} {a} 0 PWL({})", pts.join(" "))));
    sc.extra.push((k, format!("a{a} [{a}] [{data}] bs_stim_adc")));
    sc.extra.push((k, ".model bs_stim_adc adc_bridge(in_low=0.5 in_high=0.5 rise_delay=1e-12 fall_delay=1e-12)".into()));
    sc.drivers.push(Driver { target: node.to_ascii_lowercase(), data, enable: None, io, k });
    Ok("U STIM->PWL source + adc_bridge".into())
}

// ---------------------------------------------------------------- LOGICEXP / PINDLY

#[derive(Debug, Clone)]
enum Ex {
    Var(String),
    Const(bool),
    Not(Box<Ex>),
    Op(char, Vec<Ex>),
}

fn lex(s: &str) -> Vec<String> {
    let mut v = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        if matches!(c, '~' | '&' | '|' | '^' | '(' | ')') || c.is_whitespace() {
            if !cur.is_empty() {
                v.push(std::mem::take(&mut cur));
            }
            if !c.is_whitespace() {
                v.push(c.to_string());
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

/// Precedence: ~ > & > ^ > |.
fn parse_ex(t: &[String], i: &mut usize, lvl: u8) -> Option<Ex> {
    if lvl == 3 {
        let tok = t.get(*i)?.clone();
        *i += 1;
        return match tok.as_str() {
            "~" => Some(Ex::Not(Box::new(parse_ex(t, i, 3)?))),
            "(" => {
                let e = parse_ex(t, i, 0)?;
                if t.get(*i).map(|s| s == ")").unwrap_or(false) {
                    *i += 1;
                }
                Some(e)
            }
            "'1" | "1" => Some(Ex::Const(true)),
            "'0" | "0" => Some(Ex::Const(false)),
            ")" | "&" | "|" | "^" => None,
            _ => Some(Ex::Var(tok)),
        };
    }
    let op = match lvl {
        0 => "|",
        1 => "^",
        _ => "&",
    };
    let mut items = vec![parse_ex(t, i, lvl + 1)?];
    while t.get(*i).map(|s| s == op).unwrap_or(false) {
        *i += 1;
        items.push(parse_ex(t, i, lvl + 1)?);
    }
    Some(if items.len() == 1 { items.pop().unwrap() } else { Ex::Op(op.chars().next().unwrap(), items) })
}

/// `name = { expr }` assignments of a section body.
fn assignments(body: &str) -> Vec<(Vec<String>, String)> {
    let mut v = vec![];
    let mut rest = body;
    while let Some(eq) = rest.find('=') {
        let lhs: Vec<String> = rest[..eq].split_whitespace().map(|s| s.to_string()).collect();
        let after = rest[eq + 1..].trim_start();
        if let Some(inner) = after.strip_prefix('{') {
            let mut depth = 1;
            let mut end = inner.len();
            for (j, c) in inner.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            v.push((lhs, inner[..end].to_string()));
            rest = if end < inner.len() { &inner[end + 1..] } else { "" };
        } else {
            // `NODE = CLK` style (FREQ / WIDTH sections): value is one token
            let tok_end = after.find(char::is_whitespace).unwrap_or(after.len());
            v.push((lhs, after[..tok_end].to_string()));
            rest = &after[tok_end..];
        }
    }
    v
}

/// Split `text` at the PSpice section keywords (`LOGIC:`, `PINDLY:` ...): (keyword upper, body).
fn sections(text: &str) -> (String, Vec<(String, String)>) {
    const KW: &[&str] = &["LOGIC:", "BOOLEAN:", "PINDLY:", "TRISTATE:", "SETUP_HOLD:", "WIDTH:", "FREQ:", "GENERAL:"];
    let up = text.to_ascii_uppercase();
    let mut cuts: Vec<(usize, &str)> = vec![];
    for kw in KW {
        let mut from = 0;
        while let Some(p) = up[from..].find(kw) {
            let at = from + p;
            let ok_before = at == 0 || !up.as_bytes()[at - 1].is_ascii_alphanumeric() && up.as_bytes()[at - 1] != b'_';
            if ok_before {
                cuts.push((at, kw));
            }
            from = at + kw.len();
        }
    }
    cuts.sort();
    let head = text[..cuts.first().map(|c| c.0).unwrap_or(text.len())].to_string();
    let mut secs = vec![];
    for (j, (at, kw)) in cuts.iter().enumerate() {
        let end = cuts.get(j + 1).map(|c| c.0).unwrap_or(text.len());
        secs.push((kw.trim_end_matches(':').to_string(), text[at + kw.len()..end].to_string()));
    }
    (head, secs)
}

fn lower_logicexp(name: &str, args: &[usize], tail: &str, k: usize, models: &HashMap<String, (String, HashMap<String, f64>)>, sc: &mut Scope) -> Result<String, FitError> {
    let (head, secs) = sections(tail);
    let (toks, params) = u_tokens(&head);
    let (ni, no) = (*args.first().ok_or("args")?, *args.get(1).ok_or("args")?);
    if toks.len() != 2 + ni + no + 2 {
        return Err("nodes".into());
    }
    let _ = params;
    let iom = toks[toks.len() - 1].clone();
    let io = io_for(&iom, models);
    for s in [&toks[0], &toks[1]] {
        let s = node_name(s);
        if let Some(v) = supply_default(&s) {
            sc.supplies.insert(s, v);
        }
    }
    sc.cur = (node_name(&toks[0]), node_name(&toks[1]));
    sc.card_sup.insert(k, sc.cur.clone());
    let tmp = models.get(&toks[toks.len() - 2].to_ascii_lowercase()).map(|(_, p)| p);
    let tim = Timing { p: tmp, sel: 2 };
    let (rd, fd) = (tim.d("tplh"), tim.d("tphl"));
    let inputs: Vec<String> = toks[2..2 + ni].iter().map(|t| node_name(t)).collect();
    let outputs: Vec<String> = toks[2 + ni..2 + ni + no].iter().map(|t| node_name(t).to_ascii_lowercase()).collect();
    let body = secs.iter().find(|(kw, _)| kw == "LOGIC").map(|(_, b)| b.clone()).ok_or("logic")?;
    // local names: assignment targets that are not outputs live in this device only
    let assigns = assignments(&body);
    let mut local: HashMap<String, String> = HashMap::new();
    for (lhs, _) in &assigns {
        for l in lhs {
            let ll = l.to_ascii_lowercase();
            if !outputs.contains(&ll) && !local.contains_key(&ll) {
                let net = sc.net(&format!("{name}_{ll}"));
                local.insert(ll, net);
            }
        }
    }
    let input_set: BTreeSet<String> = inputs.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut gk = 0usize;
    for (lhs, rhs) in assigns {
        let toks = lex(&rhs);
        let mut i = 0;
        let ex = parse_ex(&toks, &mut i, 0).ok_or_else(|| format!("expression `{rhs}`"))?;
        for l in lhs {
            let ll = l.to_ascii_lowercase();
            let is_out = outputs.contains(&ll);
            let target_net = if is_out { sc.net(&ll) } else { local[&ll].clone() };
            let src = build_ex(sc, &ex, name, &mut gk, &local, &input_set, &io, k);
            let (mt, inp) = match src {
                Port::In(s) if s.starts_with('~') => ("d_inverter", Port::In(s[1..].to_string())),
                p => ("d_buffer", p),
            };
            let (r, f) = if is_out { (rd, fd) } else { (0.0, 0.0) };
            gk += 1;
            sc.cells.push((k, Cell { name: format!("{name}_x{gk}"), ports: vec![inp, Port::Out(target_net.clone())], model: format!("{name}_mx{gk}"), mtype: mt, params: vec![("rise_delay".into(), delay(r)), ("fall_delay".into(), delay(f))] }));
            if is_out {
                sc.drivers.push(Driver { target: ll, data: target_net, enable: None, io: io.clone(), k });
            }
        }
    }
    Ok("U LOGICEXP->d_and/d_or/d_xor/d_inverter".into())
}

#[allow(clippy::too_many_arguments)]
fn build_ex(sc: &mut Scope, e: &Ex, name: &str, gk: &mut usize, local: &HashMap<String, String>, inputs: &BTreeSet<String>, io: &Io, k: usize) -> Port {
    match e {
        Ex::Const(b) => {
            sc.consts.insert(if *b { "hi" } else { "lo" });
            Port::In(if *b { "bsd_hi".into() } else { "bsd_lo".into() })
        }
        Ex::Var(v) => {
            let l = node_name(v).to_ascii_lowercase();
            if let Some(n) = local.get(&l) {
                return Port::In(n.clone());
            }
            let _ = inputs;
            reader(sc, &l, io)
        }
        Ex::Not(x) => invert(build_ex(sc, x, name, gk, local, inputs, io, k)),
        Ex::Op(op, items) => {
            let ins: Vec<String> = items.iter().map(|x| port_text(build_ex(sc, x, name, gk, local, inputs, io, k))).collect();
            *gk += 1;
            let net = sc.net(&format!("{name}_g{gk}"));
            let mt = match op {
                '&' => "d_and",
                '|' => "d_or",
                _ => "d_xor",
            };
            sc.cells.push((k, Cell { name: format!("{name}_g{gk}"), ports: vec![Port::Vec(ins), Port::Out(net.clone())], model: format!("{name}_mg{gk}"), mtype: mt, params: vec![("rise_delay".into(), delay(0.0)), ("fall_delay".into(), delay(0.0))] }));
            Port::In(net)
        }
    }
}

/// DELAY(mn,ty,mx) values of a PINDLY expression with the CASE condition before each: (cond, typ).
fn delays_of(expr: &str, sel: u8) -> Vec<(String, f64)> {
    let up = expr.to_ascii_uppercase();
    let mut v = vec![];
    let mut from = 0;
    let mut last_end = 0;
    while let Some(p) = up[from..].find("DELAY(") {
        let at = from + p;
        let inner_start = at + 6;
        let Some(close) = up[inner_start..].find(')') else { break };
        let parts: Vec<f64> = up[inner_start..inner_start + close].split(',').map(|s| spice_num(s.trim()).unwrap_or(-1.0)).collect();
        let cond = up[last_end..at].to_string();
        if parts.len() == 3 {
            let (mn, ty, mx) = (parts[0], parts[1], parts[2]);
            let ty2 = if ty >= 0.0 {
                ty
            } else if mn >= 0.0 && mx >= 0.0 {
                (mn + mx) / 2.0
            } else if mx >= 0.0 {
                mx / 1.6
            } else if mn >= 0.0 {
                mn / 0.4
            } else {
                -1.0
            };
            let x = match sel {
                1 if mn >= 0.0 => mn,
                3 if mx >= 0.0 => mx,
                _ => ty2,
            };
            v.push((cond, x));
        }
        last_end = inner_start + close + 1;
        from = last_end;
    }
    v
}

fn rise_fall(ds: &[(String, f64)]) -> (f64, f64, f64, f64) {
    let pick = |pat: &[&str]| ds.iter().filter(|(c, x)| *x >= 0.0 && pat.iter().any(|p| c.contains(p))).map(|(_, x)| *x).fold(f64::NAN, f64::max);
    let any = ds.iter().filter(|(_, x)| *x >= 0.0).map(|(_, x)| *x).fold(0.0, f64::max);
    let or = |x: f64| if x.is_finite() { x } else { any };
    let r = or(pick(&["TRN_LH"]));
    let f = or(pick(&["TRN_HL"]));
    let ze = or(pick(&["TRN_Z"]));
    let ez = or(pick(&["Z,", "TRN_HZ", "TRN_LZ", "TRN_$Z"]));
    (r, f, ze, ez)
}

fn lower_pindly(name: &str, args: &[usize], tail: &str, k: usize, models: &HashMap<String, (String, HashMap<String, f64>)>, sc: &mut Scope) -> Result<String, FitError> {
    let (head, secs) = sections(tail);
    let (toks, params) = u_tokens(&head);
    let np = *args.first().ok_or("args")?;
    let ne = args.get(1).copied().unwrap_or(0);
    let nr = args.get(2).copied().unwrap_or(0);
    if toks.len() != 2 + np + ne + nr + np + 1 {
        return Err("nodes".into());
    }
    let sel = sel_of(&params);
    let io = io_for(&toks[toks.len() - 1], models);
    for s in [&toks[0], &toks[1]] {
        let s = node_name(s);
        if let Some(v) = supply_default(&s) {
            sc.supplies.insert(s, v);
        }
    }
    sc.cur = (node_name(&toks[0]), node_name(&toks[1]));
    sc.card_sup.insert(k, sc.cur.clone());
    let ins: Vec<String> = toks[2..2 + np].iter().map(|t| node_name(t)).collect();
    let outs: Vec<String> = toks[2 + np + ne + nr..2 + np + ne + nr + np].iter().map(|t| node_name(t).to_ascii_lowercase()).collect();
    // per output: (rise, fall, enable (node, active high), ze, ez)
    let mut per: HashMap<String, (f64, f64, Option<(String, bool)>, f64, f64)> = HashMap::new();
    for (kw, body) in &secs {
        match kw.as_str() {
            "PINDLY" => {
                for (lhs, rhs) in assignments(body) {
                    let (r, f, _, _) = rise_fall(&delays_of(&rhs, sel));
                    for l in lhs {
                        per.insert(node_name(&l).to_ascii_lowercase(), (r, f, None, 0.0, 0.0));
                    }
                }
            }
            "TRISTATE" => {
                // ENABLE HI|LO [=] node, then assignments
                let up = body.to_ascii_uppercase();
                let mut en: Option<(String, bool)> = None;
                let mut rest = body.as_str();
                if let Some(p) = up.find("ENABLE") {
                    let after = body[p + 6..].trim_start();
                    let (hi, after) = if after.to_ascii_uppercase().starts_with("HI") {
                        (true, &after[2..])
                    } else if after.to_ascii_uppercase().starts_with("LO") {
                        (false, &after[2..])
                    } else {
                        (true, after)
                    };
                    let after = after.trim_start().trim_start_matches('=').trim_start();
                    let (node, rem) = if let Some(inner) = after.strip_prefix('{') {
                        let close = inner.find('}').unwrap_or(inner.len());
                        (inner[..close].trim().to_string(), &inner[(close + 1).min(inner.len())..])
                    } else {
                        let e = after.find(char::is_whitespace).unwrap_or(after.len());
                        (after[..e].to_string(), &after[e..])
                    };
                    en = Some((node, hi));
                    rest = rem;
                }
                for (lhs, rhs) in assignments(rest) {
                    let (r, f, ze, ez) = rise_fall(&delays_of(&rhs, sel));
                    for l in lhs {
                        per.insert(node_name(&l).to_ascii_lowercase(), (r, f, en.clone(), ze, ez));
                    }
                }
            }
            _ => {}
        }
    }
    for (i, o) in outs.iter().enumerate() {
        let (r, f, en, ze, ez) = per.get(o).cloned().unwrap_or((0.0, 0.0, None, 0.0, 0.0));
        let data = sc.net(o);
        let inp = reader(sc, &ins[i], &io);
        sc.cells.push((k, Cell { name: format!("{name}_{i}"), ports: vec![inp, Port::Out(data.clone())], model: format!("{name}_m{i}"), mtype: "d_buffer", params: vec![("rise_delay".into(), delay(r)), ("fall_delay".into(), delay(f))] }));
        let enable = en.map(|(node, hi)| {
            let (node, hi) = match node.trim().strip_prefix('~') {
                Some(r) => (r.trim().to_string(), !hi),
                None => (node.trim().to_string(), hi),
            };
            let e = sc.net(&format!("{o}_en"));
            let r = reader(sc, &node_name(&node), &io);
            sc.cells.push((k, Cell { name: format!("{name}_e{i}"), ports: vec![r, Port::Out(e.clone())], model: format!("{name}_me{i}"), mtype: if hi { "d_buffer" } else { "d_inverter" }, params: vec![("rise_delay".into(), delay(ze)), ("fall_delay".into(), delay(ez))] }));
            e
        });
        sc.drivers.push(Driver { target: o.to_ascii_lowercase(), data, enable, io: io.clone(), k });
    }
    Ok("U PINDLY->d_buffer (delays)".into())
}

// ---------------------------------------------------------------- analogue boundary

/// Emit the cells of a scope with resolved nets, plus bridges, output stages, constants and supplies.
/// Returns (line, deck index for the origin).
fn finish_scope(sc: Scope, analog: &BTreeSet<String>, first_u: Option<usize>, out: &mut Lowering) -> Vec<(String, usize)> {
    let Some(k0) = first_u else { return vec![] };
    let mut lines: Vec<(String, usize)> = vec![];
    let mut sc = sc;
    // drivers per target
    let mut by_target: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, d) in sc.drivers.iter().enumerate() {
        by_target.entry(d.target.clone()).or_default().push(i);
    }
    // resolution of a read node -> digital net
    let mut resolve: HashMap<String, String> = HashMap::new();
    let mut stage = 0usize;
    let mut models_needed: BTreeSet<&'static str> = BTreeSet::new();
    let supply_of = |n: &str| -> String { n.to_string() };
    for (target, ds_all) in &by_target {
        // a driven node no digital input reads must be used by something analogue
        let is_analog = analog.contains(target) || supply_default(target).is_some() || !sc.readers.contains(target);
        // pull-ups / pull-downs are resistive: overridden by any other driver; on an analogue node the resistance of
        // their I/O model (IO_PULLUP_330: DRVH=330), 10 kΩ when the deck has no such model
        let strong: Vec<usize> = ds_all.iter().copied().filter(|&i| sc.drivers[i].io.pull.is_none()).collect();
        let weak: Vec<usize> = ds_all.iter().copied().filter(|&i| sc.drivers[i].io.pull.is_some()).collect();
        if is_analog {
            for &i in &weak {
                let d = &sc.drivers[i];
                let (pw, gn) = sc.card_sup.get(&d.k).cloned().unwrap_or_else(|| ("bs_g_dpwr".into(), "bs_g_dgnd".into()));
                stage += 1;
                let up = d.io.pull == Some(true);
                let r = if up { d.io.drv.0 } else { d.io.drv.1 };
                lines.push((format!("rbsp{stage} {} {} {}", d.target, if up { pw } else { gn }, r.map_or("10k".into(), crate::text::fmt_num)), d.k));
            }
            if strong.is_empty() {
                continue;
            }
        }
        let ds = if strong.is_empty() { &weak } else { &strong };
        let single_pp = ds.len() == 1 && sc.drivers[ds[0]].enable.is_none() && !sc.drivers[ds[0]].io.oc;
        if !is_analog {
            if single_pp {
                resolve.insert(target.clone(), sc.drivers[ds[0]].data.clone());
            } else {
                // several / tristate drivers on a digital node: d_tristate per driver onto one net
                let net = format!("bsd_{}", sanitize(target));
                for &i in ds {
                    let d = sc.drivers[i].clone();
                    let en = d.enable.clone().unwrap_or_else(|| {
                        sc.consts.insert("hi");
                        "bsd_hi".into()
                    });
                    stage += 1;
                    lines.push((format!("abst{stage} {} {} {net} bs_dtri", d.data, en), d.k));
                    models_needed.insert("tri");
                }
                resolve.insert(target.clone(), net);
            }
            continue;
        }
        // analogue node: an output stage per driver
        for &i in ds {
            let d = sc.drivers[i].clone();
            stage += 1;
            let n01 = format!("bsa{stage}_d");
            lines.push((format!("abso{stage} [{}] [{n01}] bs_dac01", d.data), d.k));
            models_needed.insert("dac");
            let en = match &d.enable {
                Some(e) => {
                    let e01 = format!("bsa{stage}_e");
                    lines.push((format!("abse{stage} [{e}] [{e01}] bs_dac01", ), d.k));
                    format!("v({e01})*")
                }
                None => String::new(),
            };
            let (pw, gn) = sc.card_sup.get(&d.k).cloned().unwrap_or_else(|| ("bs_g_dpwr".into(), "bs_g_dgnd".into()));
            let pw = supply_of(&pw);
            let gn = supply_of(&gn);
            for s in [&pw, &gn] {
                if let Some(v) = supply_default(s) {
                    sc.supplies.insert(s.clone(), v);
                }
            }
            let (vh, vl) = match d.io.ecl {
                Some((h, l)) => (format!("(v({pw})+({}))", fmt_num(h)), format!("(v({pw})+({}))", fmt_num(l))),
                None => (if d.io.voh_drop > 0.0 { format!("max(v({pw})-{},v({gn}))", fmt_num(d.io.voh_drop)) } else { format!("v({pw})") }, format!("v({gn})")),
            };
            let tn = d.target.clone();
            if let Some(lt) = &d.io.lt {
                // LTspice A-device output: Vlow..Vhigh above the common pin through Rout, edges from
                // Trise / Tfall (dac_bridge), Cout / Tau
                if lt.trise.is_some() || lt.tfall.is_some() {
                    let m = format!("bs{}_dac{stage}", sc.id);
                    let tr = lt.trise.clone().or(lt.tfall.clone()).unwrap();
                    let tf = lt.tfall.clone().or(lt.trise.clone()).unwrap();
                    let pos = lines.iter().rposition(|(l, _)| l.starts_with(&format!("abso{stage} "))).unwrap();
                    lines[pos].0 = format!("abso{stage} [{}] [{n01}] {m}", d.data);
                    lines.push((format!(".model {m} dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise={tr} t_fall={tf})"), d.k));
                }
                lines.push((format!("bbso{stage} 0 {tn} I={en}(v({gn})+{}+v({n01})*({}-{})-v({tn}))/{}", lt.vl, lt.vh, lt.vl, lt.rout), d.k));
                if let Some(c) = &lt.cout {
                    // ngspice's .op of a circuit with XSPICE devices ends after a ~10 us settling step, in which a pole slower than that is
                    // still charging (LTC2066 BUF Rout=10Meg Cout=20p: the output read 0.049 V instead of 1 V, the supply switch stayed
                    // off). The output pole is kept to R*C <= 0.5 us; LTspice's .op is a true DC solution
                    let c = match (spice_num(c), spice_num(&lt.rout)) {
                        (Some(cv), Some(rv)) if rv > 0.0 && rv * cv > 5e-7 => fmt_num(5e-7 / rv),
                        _ => c.clone(),
                    };
                    lines.push((format!("cbso{stage} {tn} {gn} {c}"), d.k));
                }
                if d.enable.is_some() {
                    lines.push((format!("rbso{stage} {tn} {gn} 1e9"), d.k));
                }
                continue;
            }
            let expr = if d.io.oc {
                format!("{en}(1-v({n01}))*({vl}-v({tn}))/{}", fmt_num(d.io.rl))
            } else {
                format!("{en}(v({n01})*({vh}-v({tn}))/{}+(1-v({n01}))*({vl}-v({tn}))/{})", fmt_num(d.io.rh), fmt_num(d.io.rl))
            };
            lines.push((format!("bbso{stage} 0 {tn} I={{{expr}}}"), d.k));
            if d.enable.is_some() || d.io.oc {
                lines.push((format!("rbso{stage} {tn} {gn} 1e9"), d.k));
            }
        }
        if single_pp {
            resolve.insert(target.clone(), sc.drivers[ds[0]].data.clone());
        }
    }
    // readers without a digital source: input stage from the analogue node
    let readers: Vec<String> = sc.readers.iter().cloned().collect();
    for r in readers {
        if resolve.contains_key(&r) {
            continue;
        }
        let io = sc.reader_io.get(&r).cloned().unwrap_or_else(|| io_for("IO_STD", &HashMap::new()));
        let (pw, gn) = sc.reader_sup.get(&r).cloned().unwrap_or_else(|| ("bs_g_dpwr".into(), "bs_g_dgnd".into()));
        for s in [&pw, &gn] {
            if let Some(v) = supply_default(s) {
                sc.supplies.insert(s.clone(), v);
            }
        }
        stage += 1;
        let nrm = format!("bsa{stage}_n");
        let net = format!("bsd_in{stage}_{}", sanitize(&r));
        let (expr, th) = match &io.th {
            Threshold::Abs(v) => (format!("v({r})-v({gn})"), fmt_num(*v)),
            Threshold::Rel(f) => (format!("(v({r})-v({gn}))/max(v({pw})-v({gn}),1e-3)"), fmt_num(*f)),
            Threshold::FromPwr(v) => (format!("v({r})-v({pw})"), fmt_num(*v)),
            Threshold::Expr(e) => (format!("v({r})-v({gn})"), e.clone()),
        };
        lines.push((format!("bbsi{stage} {nrm} 0 V={{{expr}}}"), k0));
        let m = format!("bs{}_adc{stage}", sc.id);
        lines.push((format!("absi{stage} [{nrm}] [{net}] {m}"), k0));
        lines.push((format!(".model {m} adc_bridge(in_low={th} in_high={th} rise_delay=1e-12 fall_delay=1e-12)"), k0));
        if !analog.contains(&r) && supply_default(&r).is_none() {
            // read but driven by nothing: PSpice treats it as X; hold it low
            lines.push((format!("rbsi{stage} {r} 0 1e6"), k0));
            out.notes.push((k0, format!("Digital node `{r}` is read but driven by nothing. Held low."), r.clone()));
        }
        resolve.insert(r.clone(), net);
    }
    // cells
    let mut emitted: BTreeSet<String> = BTreeSet::new();
    for (k, c) in &sc.cells {
        let ports: Vec<String> = c
            .ports
            .iter()
            .map(|p| {
                let map = |s: &str| -> String {
                    let (inv, body) = match s.strip_prefix('~') {
                        Some(b) => ("~", b),
                        None => ("", s),
                    };
                    match body.strip_prefix('@') {
                        Some(n) => format!("{inv}{}", resolve.get(n).cloned().unwrap_or_else(|| n.to_string())),
                        None => s.to_string(),
                    }
                };
                match p {
                    Port::In(s) => map(s),
                    Port::Out(s) => s.clone(),
                    Port::Vec(v) => format!("[{}]", v.iter().map(|s| map(s)).collect::<Vec<_>>().join(" ")),
                    Port::Null => "NULL".into(),
                }
            })
            .collect();
        let mname = format!("bs{}_{}", sc.id, sanitize(&c.model));
        lines.push((format!("a{} {} {mname}", sanitize(&c.name), ports.join(" ")), *k));
        let ps: Vec<String> = c.params.iter().map(|(a, b)| format!("{a}={b}")).collect();
        if emitted.insert(mname.clone()) {
            lines.push((format!(".model {mname} {}({})", c.mtype, ps.join(" ")), *k));
        }
    }
    let mut seen_extra: BTreeSet<String> = BTreeSet::new();
    for (k, l) in &sc.extra {
        if seen_extra.insert(l.clone()) {
            lines.push((l.clone(), *k));
        }
    }
    if sc.consts.contains("hi") {
        lines.push(("absd_hi bsd_hi bs_dhi".into(), k0));
        lines.push((".model bs_dhi d_pullup".into(), k0));
    }
    if sc.consts.contains("lo") {
        lines.push(("absd_lo bsd_lo bs_dlo".into(), k0));
        lines.push((".model bs_dlo d_pulldown".into(), k0));
    }
    if models_needed.contains("dac") {
        lines.push((".model bs_dac01 dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise=1e-10 t_fall=1e-10)".into(), k0));
    }
    if models_needed.contains("tri") {
        lines.push((".model bs_dtri d_tristate(delay=1e-12)".into(), k0));
    }
    // supply nodes of U cards that are neither pins nor used by anything analogue (a local `DPWR` the
    // library never connects): PSpice's digital default, 5 V / 0 V
    let used_sup: BTreeSet<(String, String)> = sc.card_sup.values().cloned().collect();
    for (pw, gn) in used_sup {
        // LTspice A-devices carry (com, com): only the ground side
        let pairs = if pw == gn { vec![(gn, 0.0)] } else { vec![(pw, 5.0), (gn, 0.0)] };
        for (n, v) in pairs {
            let l = n.to_ascii_lowercase();
            if l != "0" && !analog.contains(&l) && supply_default(&l).is_none() && !sc.supplies.contains_key(&n) && !sc.drivers.iter().any(|d| d.target == l) {
                sc.supplies.insert(n, v);
            }
        }
    }
    for (s, v) in &sc.supplies {
        if *v != 0.0 || !s.contains("gnd") {
            lines.push((format!("vbs_{} {s} 0 DC {}", sanitize(s), fmt_num(*v)), k0));
        } else {
            lines.push((format!("vbs_{} {s} 0 DC 0", sanitize(s)), k0));
        }
    }
    *out.rules.entry("U-device IO model->bridges + output stages".into()).or_insert(0) += 1;
    lines
}


// ---------------------------------------------------------------- LTspice A-devices

/// The LTspice digital A-device type of a card (`A1 n1 .. n8 DFLOP ...`): DFLOP, SRFLOP, COUNTER,
/// AND, OR, XOR, BUF, INV. SCHMITT, OTA and the analogue A-devices are converted elsewhere.
pub fn lt_adevice_type(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if !t.starts_with(['a', 'A']) || t.contains('[') || t.contains('%') {
        return None;
    }
    let toks = split_tokens(t);
    let ty = toks.get(9)?.to_ascii_lowercase();
    // A combinational gate with no Td / Tau delay is converted as analog B-sources (convert_ltgate): ngspice's XSPICE bridges
    // add a ~10 us settling step to the .op and chatter between the analog and the event solution when the gate sits in a regulator's
    // enable / UVLO path (LTC3025: "Too many analog/event-driven solution alternations", no operating point)
    let delayed = toks[10..].iter().any(|x| {
        let k = x.split('=').next().unwrap_or("").to_ascii_lowercase();
        k == "td" || k == "tau"
    });
    Some(match ty.as_str() {
        "dflop" => "DFLOP",
        "srflop" => "SRFLOP",
        "counter" => "COUNTER",
        "and" if delayed => "AND",
        "or" if delayed => "OR",
        "xor" if delayed => "XOR",
        "buf" if delayed => "BUF",
        "inv" if delayed => "INV",
        _ => return None,
    })
}

/// A parameter value as an expression usable in models / B-sources: numbers normalised (`5V` -> 5),
/// `{expr}` kept, anything else braced.
fn lt_val(v: &str) -> String {
    let v = v.trim();
    if let Some(x) = spice_num(v) {
        return fmt_num(x);
    }
    if v.starts_with('{') && v.ends_with('}') {
        return v.to_string();
    }
    format!("{{{v}}}")
}

fn lower_lta(line: &str, k: usize, sc: &mut Scope) -> Result<String, FitError> {
    let ty = lt_adevice_type(line).ok_or("type")?;
    let toks = split_tokens(line);
    let name = toks[0].clone();
    let pins: Vec<String> = toks[1..9].iter().map(|t| node_name(t)).collect();
    let mut params: HashMap<String, String> = HashMap::new();
    for t in &toks[10..] {
        if let Some((a, b)) = t.split_once('=') {
            params.insert(a.to_ascii_lowercase(), b.to_string());
        }
    }
    let p = |key: &str| params.get(key).map(|v| lt_val(v));
    let com = pins[7].clone();
    let vh = p("vhigh").unwrap_or_else(|| "1".into());
    let vl = p("vlow").unwrap_or_else(|| "0".into());
    // LTspice's logic threshold `Ref` defaults to 0.5 V whatever Vhigh is
    let refv = p("ref").unwrap_or_else(|| "0.5".into());
    let td = p("td").unwrap_or_else(|| "0".into());
    let rout = p("rout").unwrap_or_else(|| "1".into());
    let cout = p("cout").or_else(|| match (p("tau"), spice_num(&rout)) {
        (Some(t), Some(r)) => spice_num(&t).map(|t| fmt_num(t / r.max(1e-3))),
        _ => None,
    });
    let lt = LtOut { vh, vl, rout, trise: p("trise"), tfall: p("tfall"), cout };
    let mut io = io_for("IO_STD", &HashMap::new());
    io.th = Threshold::Expr(refv);
    io.lt = Some(lt);
    sc.cur = (com.clone(), com.clone());
    sc.card_sup.insert(k, sc.cur.clone());
    let unused = |n: &str| n.eq_ignore_ascii_case(&com) || n == "0";
    let dly = |x: &str| if spice_num(x).map(|v| v <= 0.0).unwrap_or(false) { "1e-12".to_string() } else { x.to_string() };
    let (qn, q) = (pins[5].clone(), pins[6].clone());
    let mname = format!("{}_m", sanitize(&name));
    match ty {
        "DFLOP" | "SRFLOP" => {
            let lo = |sc: &mut Scope, n: &str| -> Port {
                if unused(n) {
                    sc.consts.insert("lo");
                    Port::In("bsd_lo".into())
                } else {
                    reader(sc, n, &io)
                }
            };
            let opt = |sc: &mut Scope, n: &str| -> Port { if unused(n) { Port::Null } else { reader(sc, n, &io) } };
            // Reset takes precedence over set (LTwiki, "Undocumented LTspice": SRflop "The R (reset) input takes precedence
            // over the S (set) input", Dflop "CLR takes precedence over PRE"), and Q-bar is always the inverse of Q. XSPICE's
            // d_srlatch / d_dff give an UNKNOWN output while both are high (the dac_bridge then drives out_undef, half way),
            // so the set the latch sees is `set AND NOT reset`, and the reset goes through a buffer of the same 1 ps so that the
            // two change together.
            let gate = |sc: &mut Scope, s: Port, r: Port| -> (Port, Port) {
                let (Port::In(sn), Port::In(rn)) = (&s, &r) else { return (s, r) };
                if sn == "bsd_lo" || rn == "bsd_lo" {
                    return (s, r);
                }
                let (gs, gr) = (sc.net(&format!("{name}_set")), sc.net(&format!("{name}_rst")));
                let base = sanitize(&name);
                sc.cells.push((k, Cell { name: format!("{name}_sg"), ports: vec![Port::Vec(vec![sn.clone(), format!("~{rn}")]), Port::Out(gs.clone())], model: format!("{base}_msg"), mtype: "d_and", params: vec![("rise_delay".into(), delay(0.0)), ("fall_delay".into(), delay(0.0))] }));
                sc.cells.push((k, Cell { name: format!("{name}_rg"), ports: vec![Port::In(rn.clone()), Port::Out(gr.clone())], model: format!("{base}_mrg"), mtype: "d_buffer", params: vec![("rise_delay".into(), delay(0.0)), ("fall_delay".into(), delay(0.0))] }));
                (Port::In(gs), Port::In(gr))
            };
            let mut ports = if ty == "DFLOP" {
                let d = lo(sc, &pins[0]);
                let clk = lo(sc, &pins[2]);
                let set = opt(sc, &pins[3]);
                let rst = opt(sc, &pins[4]);
                let (set, rst) = gate(sc, set, rst);
                vec![d, clk, set, rst]
            } else {
                let s_ = lo(sc, &pins[0]);
                let r_ = lo(sc, &pins[1]);
                let (s_, r_) = gate(sc, s_, r_);
                sc.consts.insert("hi");
                vec![s_, r_, Port::In("bsd_hi".into()), Port::Null, Port::Null]
            };
            let qp = if unused(&q) { Port::Out(sc.net("q_nc")) } else { out_net(sc, &q, &io, k) };
            let qnp = if unused(&qn) { Port::Null } else { out_net(sc, &qn, &io, k) };
            ports.push(qp);
            ports.push(qnp);
            let t = dly(&td);
            let (mtype, mut params) = if ty == "DFLOP" {
                ("d_dff", vec![("clk_delay".to_string(), t.clone()), ("set_delay".into(), t.clone()), ("reset_delay".into(), t), ("rise_delay".into(), "1e-12".into()), ("fall_delay".into(), "1e-12".into())])
            } else {
                ("d_srlatch", vec![("sr_delay".to_string(), t.clone()), ("enable_delay".into(), t.clone()), ("set_delay".into(), t.clone()), ("reset_delay".into(), t), ("rise_delay".into(), "1e-12".into()), ("fall_delay".into(), "1e-12".into())])
            };
            // the start-up state: LTwiki, "An ic value > Ref interprets to a high" (Ref 0.5 V unless given)
            let refn = p("ref").and_then(|v| spice_num(&v)).unwrap_or(0.5);
            if let Some(ic) = p("ic").and_then(|v| spice_num(&v)) {
                params.push(("ic".into(), if ic > refn { "1".into() } else { "0".into() }));
            }
            sc.cells.push((k, Cell { name: name.clone(), ports, model: mname, mtype, params }));
            Ok(format!("LTspice {ty}->{mtype}"))
        }
        "COUNTER" => {
            let clk = if unused(&pins[0]) {
                sc.consts.insert("lo");
                Port::In("bsd_lo".into())
            } else {
                reader(sc, &pins[0], &io)
            };
            let cycles = params.get("cycles").and_then(|v| spice_num(v)).unwrap_or(2.0).round().max(1.0);
            let duty = params.get("duty").and_then(|v| spice_num(v)).unwrap_or(0.5);
            let high = (duty * cycles).round().clamp(1.0, cycles.max(1.0));
            let data = sc.net(&format!("{name}_div"));
            sc.cells.push((k, Cell { name: name.clone(), ports: vec![clk, Port::Out(data.clone())], model: mname.clone(), mtype: "d_fdiv", params: vec![("div_factor".into(), fmt_num(cycles)), ("high_cycles".into(), fmt_num(high))] }));
            for (o, inv) in [(&q, false), (&qn, true)] {
                if unused(o) {
                    continue;
                }
                let n = sc.net(o);
                let suffix = if inv { "n" } else { "p" };
                sc.cells.push((k, Cell { name: format!("{name}_{suffix}"), ports: vec![Port::In(data.clone()), Port::Out(n.clone())], model: format!("{mname}{suffix}"), mtype: if inv { "d_inverter" } else { "d_buffer" }, params: vec![("rise_delay".into(), dly(&td)), ("fall_delay".into(), dly(&td))] }));
                sc.drivers.push(Driver { target: o.to_ascii_lowercase(), data: n, enable: None, io: io.clone(), k });
            }
            Ok("LTspice COUNTER->d_fdiv".into())
        }
        _ => {
            // gates: inputs tied to the common pin are ignored
            let used: Vec<String> = pins[..5].iter().filter(|n| !unused(n)).cloned().collect();
            if used.is_empty() {
                return Ok("LTspice gate without inputs->dropped".into());
            }
            let ins: Vec<Port> = used.iter().map(|n| reader(sc, n, &io)).collect();
            let (mt, mtn) = match ty {
                "AND" => ("d_and", "d_nand"),
                "OR" => ("d_or", "d_nor"),
                "XOR" => ("d_xor", "d_xnor"),
                "INV" => ("d_inverter", "d_buffer"),
                _ => ("d_buffer", "d_inverter"),
            };
            let single = ins.len() == 1;
            let t = dly(&td);
            for (o, inv) in [(&q, false), (&qn, true)] {
                if unused(o) {
                    continue;
                }
                let mut mtype = if inv { mtn } else { mt };
                if single && !matches!(mtype, "d_buffer" | "d_inverter") {
                    mtype = if matches!(mtype, "d_nand" | "d_nor" | "d_xnor") { "d_inverter" } else { "d_buffer" };
                }
                let port = if single { ins[0].clone() } else { Port::Vec(ins.iter().cloned().map(port_text).collect()) };
                let n = sc.net(o);
                let suffix = if inv { "n" } else { "p" };
                sc.cells.push((k, Cell { name: format!("{name}_{suffix}"), ports: vec![port, Port::Out(n.clone())], model: format!("{mname}{suffix}"), mtype, params: vec![("rise_delay".into(), t.clone()), ("fall_delay".into(), t.clone())] }));
                sc.drivers.push(Driver { target: o.to_ascii_lowercase(), data: n, enable: None, io: io.clone(), k });
            }
            Ok(format!("LTspice {ty}->{mt} (Td as delay)"))
        }
    }
}

/// XSPICE digital primitives and bridges (their parameters must pass the converter untouched).
pub fn is_xspice_digital_model(mtype: &str) -> bool {
    let t = mtype.to_ascii_lowercase();
    t.starts_with("d_") || matches!(t.as_str(), "adc_bridge" | "dac_bridge")
}

// ---------------------------------------------------------------- LTspice digital library parameters

/// A `.param name value` card without `=`, as LTspice and TI's PSpice models write it.
pub const PARAM_VALUE_RULE: &str = "LTspice .param name value->name={value}";

/// Rule text of the symbol-parameter defaults in [`fix_digital_params`].
pub const SYMBOL_DEFAULT_RULE: &str = "LTspice symbol parameter default (vcc/vdd=5, speed=1, tripdt=1n)";

/// Default of an LTspice digital-library symbol parameter (the symbols' SpiceLine: `vcc=5 speed=1.0
/// tripdt=1e-9`, CD4000: `vdd=5`), by name. None for anything else.
fn symbol_default(name: &str) -> Option<f64> {
    let l = name.to_ascii_lowercase();
    if l.starts_with("vcc") || l.starts_with("vdd") {
        Some(5.0)
    } else if l.starts_with("speed") {
        Some(1.0)
    } else if l.starts_with("tripdt") {
        Some(1e-9)
    } else {
        None
    }
}

fn ident_of(v: &str) -> Option<String> {
    let t = v.trim().trim_start_matches('{').trim_end_matches('}').trim();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && t.starts_with(|c: char| c.is_ascii_alphabetic()) {
        Some(t.to_ascii_lowercase())
    } else {
        None
    }
}

/// `6e-9*4.0/({vcc3}-0.5)*{speed3}` (braces inside an unbraced expression, LTspice accepts them) ->
/// `{6e-9*4.0/(vcc3-0.5)*speed3}`; the vendor typo `(vdd1}*{speed1}` gets its parenthesis closed.
fn fix_inner_braces(v: &str) -> Option<String> {
    let t = v.trim();
    if !t.contains('{') && !t.contains('}') {
        return None;
    }
    if t.starts_with('{') && t.ends_with('}') {
        let inner = &t[1..t.len() - 1];
        if !inner.contains('{') && !inner.contains('}') {
            return None;
        }
    }
    let mut e: String = t.chars().filter(|c| *c != '{' && *c != '}').collect();
    let mut depth = 0i32;
    let mut out = String::new();
    for c in e.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    continue;
                }
                depth -= 1;
            }
            _ => {}
        }
        out.push(c);
    }
    for _ in 0..depth {
        out.push(')');
    }
    e = out;
    Some(format!("{{{e}}}"))
}

/// LTspice digital libraries (74HC_v, CD4000_v, Bordodynov's collections): subcircuit header defaults
/// that name a symbol parameter the library never defines (`vcc1={vcc}`, `vcc3={vcc2}`) get the
/// symbol's default; braces inside unbraced expressions are normalised; `boltz` / `echarge` in
/// `.param` cards become numbers. Returns None when nothing changed.
pub fn fix_digital_params(src: &Deck) -> Option<(Deck, BTreeMap<String, usize>)> {
    let mut globals: BTreeSet<String> = BTreeSet::new();
    for l in &src.lines {
        if l.trim_start().to_ascii_lowercase().starts_with(".param") {
            for t in split_tokens(l).iter().skip(1) {
                if let Some((a, _)) = t.split_once('=') {
                    globals.insert(a.trim().to_ascii_lowercase());
                }
            }
        }
    }
    // every name a deck defines (global / local .param, subcircuit header parameters)
    let mut defined = globals.clone();
    for l in &src.lines {
        let t = l.trim_start().to_ascii_lowercase();
        if t.starts_with(".subckt") || t.starts_with(".param") {
            for tok in split_tokens(&t).iter().skip(1) {
                if let Some((a, _)) = tok.split_once('=') {
                    defined.insert(a.trim().trim_start_matches('{').to_string());
                }
            }
            let ws: Vec<&str> = t.split_whitespace().collect();
            if ws.len() == 3 && ws[0] == ".param" && !t.contains('=') {
                defined.insert(ws[1].to_string());
            }
        }
    }
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Deck { missing: src.missing.clone(), encrypted: src.encrypted.clone(), implicit: src.implicit.clone(), ..Default::default() };
    let mut changed = false;
    // `.param` names with a real value anywhere in the deck (not `x = x`), and the header parameters of the enclosing
    // subcircuits at each line
    let mut other_params: BTreeSet<String> = BTreeSet::new();
    for l in &src.lines {
        if l.trim_start().to_ascii_lowercase().starts_with(".param") {
            for t in split_tokens(l).iter().skip(1) {
                if let Some((a, v)) = t.split_once('=') {
                    let a = a.trim().to_ascii_lowercase();
                    if ident_of(v).map(|id| id != a).unwrap_or(true) {
                        other_params.insert(a);
                    }
                }
            }
        }
    }
    let mut scope: Vec<BTreeSet<String>> = vec![];
    for (k, l00) in src.lines.iter().enumerate() {
        match l00.split_whitespace().next().unwrap_or("").to_ascii_lowercase().as_str() {
            ".subckt" => scope.push(split_tokens(l00).iter().skip(2).filter_map(|t| t.split_once('=').map(|(a, _)| a.trim().to_ascii_lowercase())).collect()),
            ".ends" => {
                scope.pop();
            }
            _ => {}
        }
        // LTspice `tbl()` is `table()` (which the converter turns into pwl)
        let tbl_fixed = replace_tbl(l00);
        if tbl_fixed.is_some() {
            changed = true;
            *rules.entry("LTspice tbl()->table()".into()).or_insert(0) += 1;
        }
        let l0 = tbl_fixed.as_ref().unwrap_or(l00);
        let w = l0.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        // LTspice `.param name value` (no `=`)
        let fixed;
        let l = {
            let ws: Vec<&str> = l0.split_whitespace().collect();
            if w == ".param" && ws.len() == 3 && !l0.contains('=') {
                // a plain number needs no braces (the converter writes `.param name=value` the same way)
                let v = ws[2].trim_matches(['{', '}']);
                fixed = if crate::text::spice_num(v).is_some() { format!(".param {}={}", ws[1], v) } else { format!(".param {}={{{}}}", ws[1], v) };
                *rules.entry(PARAM_VALUE_RULE.into()).or_insert(0) += 1;
                &fixed
            } else {
                l0
            }
        };
        if !std::ptr::eq(l, l0) {
            changed = true;
        }
        let is_hdr = w == ".subckt";
        let is_param = w == ".param";
        let is_x = w.starts_with('x');
        if !(is_hdr || is_param || is_x) || !l.contains('=') {
            out.push(l.clone(), src.origin[k]);
            continue;
        }
        let toks = split_tokens(l);
        let mut new_toks: Vec<String> = vec![];
        let mut any = false;
        for t in &toks {
            // `PSW2{RON=1e-5 ...}`: a SIMetrix group glued to the subcircuit name is the converter's (convert_x)
            let Some((a, v)) = t.split_once('=').filter(|(a, _)| !t.starts_with('{') && !a.contains('{')) else {
                new_toks.push(t.clone());
                continue;
            };
            // `.PARAM MAXICC = maxICC` inside a subcircuit (TI): the subcircuit parameter of the same
            // name already holds the value; ngspice would recurse
            if is_param && ident_of(v).map(|id| id == a.trim().to_ascii_lowercase()).unwrap_or(false) {
                any = true;
                let name = a.trim().to_ascii_lowercase();
                if scope.iter().any(|s| s.contains(&name)) || other_params.contains(&name) {
                    *rules.entry(".param x = x (self-reference) dropped".into()).or_insert(0) += 1;
                } else {
                    // TI's logic models (SN74AHC04, SN74HCS125, ...) carry the unfilled template placeholder
                    // `.PARAM MAXICC = maxICC` and nothing defines it: 0 leaves out the supply-current term of the
                    // model (`2*MAXICC*(...)^2`) and keeps the logic function
                    *rules.entry(".param x = x (self-reference, defined nowhere)->0".into()).or_insert(0) += 1;
                    new_toks.push(format!("{}=0", a.trim()));
                }
                continue;
            }
            let mut v2 = v.to_string();
            if is_hdr {
                if let Some(id) = ident_of(v) {
                    // a default naming a parameter of the same header (`vcc3={vcc2}`, with `vcc2=` passed by the parent) tracks it
                    let sibling = scope.last().map_or(false, |s| s.contains(&id));
                    if !globals.contains(&id) && !sibling {
                        // internal blocks pass their delays down (`td1b={td1a}`): a header default the
                        // parent always overrides, 1 ns when the block runs on its own
                        if let Some(d) = symbol_default(&id).or_else(|| id.starts_with("td").then_some(1e-9)) {
                            v2 = fmt_num(d);
                            *rules.entry(SYMBOL_DEFAULT_RULE.into()).or_insert(0) += 1;
                        }
                    }
                }
            }
            if let Some(f) = fix_inner_braces(&v2) {
                v2 = f;
                *rules.entry("{x} inside an expression->{expr}".into()).or_insert(0) += 1;
            }
            if is_param {
                // symbol parameters the library never defines (`.param Ron 7.5*(5/VCC)**0.5`)
                let mut e = String::new();
                let mut cur = String::new();
                let mut hit = false;
                for c in v2.chars().chain(std::iter::once(' ')) {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        cur.push(c);
                        continue;
                    }
                    if !cur.is_empty() {
                        let lc = cur.to_ascii_lowercase();
                        match symbol_default(&lc) {
                            Some(d) if !defined.contains(&lc) && !cur.starts_with(|ch: char| ch.is_ascii_digit()) => {
                                e.push_str(&fmt_num(d));
                                hit = true;
                            }
                            _ => e.push_str(&cur),
                        }
                        cur.clear();
                    }
                    e.push(c);
                }
                if hit {
                    v2 = e.trim_end().to_string();
                    *rules.entry(SYMBOL_DEFAULT_RULE.into()).or_insert(0) += 1;
                }
            }
            let lv = v2.to_ascii_lowercase();
            if is_param && (lv.contains("boltz") || lv.contains("echarge")) {
                let e = lv.replace("boltz", "1.380649e-23").replace("echarge", "1.602176634e-19");
                v2 = if e.starts_with('{') { e } else { format!("{{{e}}}") };
                *rules.entry("boltz/echarge->numbers".into()).or_insert(0) += 1;
            }
            if v2 != v {
                any = true;
            }
            new_toks.push(format!("{a}={v2}"));
        }
        if any {
            changed = true;
            let text = new_toks.join(" ");
            if is_param && text.split_whitespace().count() < 2 {
                out.push(format!("* {l}"), src.origin[k]);
            } else {
                out.push(text, src.origin[k]);
            }
        } else {
            out.push(l.clone(), src.origin[k]);
        }
    }
    if changed {
        Some((out, rules))
    } else {
        None
    }
}

// ---------------------------------------------------------------- supply pin of the LTspice digital libraries

/// Rule text of [`tie_supply_pins`].
pub const SUPPLY_PIN_RULE: &str = "LTspice digital library: output swing and input scaling follow the VCC/VDD pin (the vcc/vdd parameter keeps scaling the delays)";

fn is_supply_pin(p: &str) -> bool {
    matches!(p.to_ascii_lowercase().as_str(), "vcc" | "vdd")
}

fn is_ground_pin(p: &str) -> bool {
    matches!(p.to_ascii_lowercase().as_str(), "vgnd" | "gnd" | "vss")
}

/// `vcc3`, `vdd1`, ... : a supply parameter of the library's symbols.
fn is_supply_param(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    (l.starts_with("vcc") || l.starts_with("vdd")) && l[3..].chars().all(|c| c.is_ascii_digit())
}

fn strip_wrap(v: &str) -> String {
    v.chars().filter(|c| !matches!(c, '{' | '}' | '(' | ')' | ' ')).collect::<String>().to_ascii_lowercase()
}

fn first_word_is(l: &str, w: &str) -> bool {
    l.split_whitespace().next().map_or(false, |x| x.eq_ignore_ascii_case(w))
}

/// Bordodynov's 74HC / 74HCT / CD4000 libraries (74hc.lib, 74HC_v, 74Hc_Don, 74hct, CD4000_v, CD4000_Don, ...) take the
/// supply from a header parameter (`vcc1={vcc}`, default 5): the output stage is `E out VGND ctl 0 {vcc3}` and the input
/// stage divides by it (`gain=1/{vcc3}`), while the `VCC` pin is wired through every cell and used by nothing. A gate on a
/// 3.3 V rail therefore swung 5 V. The author left the pin form in the files as comments (`B1 out20 VGND V=V(out10)*V(VCC,VGND)`,
/// `V(out10,VGND)/max(V(VCC,VGND),1)`). Subcircuits that have a VCC / VDD pin get that form; the parameters stay for
/// the delays, rise times and output resistance (numbers fixed when the netlist is read). Subcircuits without a
/// supply pin keep their parameter.
pub fn tie_supply_pins(src: &Deck) -> Option<(Deck, BTreeMap<String, usize>)> {
    let n = src.lines.len();
    let mut out = Deck { missing: src.missing.clone(), encrypted: src.encrypted.clone(), implicit: src.implicit.clone(), ..Default::default() };
    let mut count = 0usize;
    let mut k = 0;
    while k < n {
        let l = &src.lines[k];
        if !first_word_is(l, ".subckt") {
            out.push(l.clone(), src.origin[k]);
            k += 1;
            continue;
        }
        let toks = split_tokens(l);
        let pins: Vec<&String> = toks.iter().skip(2).take_while(|t| !t.contains('=') && !t.eq_ignore_ascii_case("params:")).collect();
        let sup = pins.iter().find(|p| is_supply_pin(p)).map(|p| p.to_string());
        let gnd = pins.iter().find(|p| is_ground_pin(p)).map(|p| p.to_string()).unwrap_or_else(|| "0".into());
        let hdr_params: BTreeSet<String> =
            toks.iter().skip(2).filter_map(|t| t.split_once('=').map(|(a, _)| a.trim().to_ascii_lowercase())).filter(|a| is_supply_param(a)).collect();
        let mut end = k + 1;
        while end < n && !first_word_is(&src.lines[end], ".ends") && !first_word_is(&src.lines[end], ".subckt") {
            end += 1;
        }
        out.push(l.clone(), src.origin[k]);
        let Some(sup) = sup.filter(|_| !hdr_params.is_empty()) else {
            for j in k + 1..end {
                out.push(src.lines[j].clone(), src.origin[j]);
            }
            k = end;
            continue;
        };
        // `.param gain=(1/{vcc3})`: parameters that are 1 / supply
        let mut inv: BTreeSet<String> = BTreeSet::new();
        for j in k + 1..end {
            if first_word_is(&src.lines[j], ".param") {
                for tk in split_tokens(&src.lines[j]).iter().skip(1) {
                    if let Some((a, v)) = tk.split_once('=') {
                        let v = strip_wrap(v);
                        if let Some(id) = v.strip_prefix("1/") {
                            if hdr_params.contains(id) {
                                inv.insert(a.trim().to_ascii_lowercase());
                            }
                        }
                    }
                }
            }
        }
        let vsup = format!("V({sup},{gnd})");
        for j in k + 1..end {
            let line = &src.lines[j];
            let t = split_tokens(line);
            let first = t.first().map(|x| x.to_ascii_lowercase()).unwrap_or_default();
            // E out+ out- ctl+ ctl- {vcc3}  ->  B: out = ctl * V(VCC,VGND)
            if first.starts_with('e') && t.len() == 6 {
                let g = strip_wrap(&t[5]);
                if hdr_params.contains(&g) {
                    out.push(format!("Bpin_{} {} {} V=V({},{})*{}", t[0], t[1], t[2], t[3], t[4], vsup), src.origin[j]);
                    count += 1;
                    continue;
                } else if inv.contains(&g) {
                    out.push(format!("Bpin_{} {} {} V=V({},{})/max({},1)", t[0], t[1], t[2], t[3], t[4], vsup), src.origin[j]);
                    count += 1;
                    continue;
                }
            }
            // B ... V=LIMIT(0,V(a,b)*{gain},1)
            if first.starts_with('b') {
                let mut s = line.clone();
                let mut hit = false;
                for g in &inv {
                    for pat in [format!("*{{{g}}}"), format!("*{g}")] {
                        let low = s.to_ascii_lowercase();
                        if let Some(pos) = low.find(&pat) {
                            let after = low[pos + pat.len()..].chars().next();
                            if after.map_or(true, |c| !(c.is_ascii_alphanumeric() || c == '_')) {
                                s.replace_range(pos..pos + pat.len(), &format!("/max({vsup},1)"));
                                hit = true;
                                break;
                            }
                        }
                    }
                }
                if hit {
                    count += 1;
                    out.push(s, src.origin[j]);
                    continue;
                }
            }
            out.push(line.clone(), src.origin[j]);
        }
        k = end;
    }
    if count == 0 {
        return None;
    }
    Some((out, BTreeMap::from([(SUPPLY_PIN_RULE.to_string(), count)])))
}

/// Node names inside `V(a)` / `V(a,b)` of a behavioural expression.
fn expr_nodes(line: &str) -> Vec<String> {
    let low = line.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'v' && b[i + 1] == b'(' && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            if let Some(close) = low[i + 2..].find(')') {
                for n in low[i + 2..i + 2 + close].split(',') {
                    let n = n.trim();
                    if !n.is_empty() {
                        out.push(line[i + 2..i + 2 + close].split(',').find(|x| x.trim().eq_ignore_ascii_case(n)).unwrap_or(n).trim().to_string());
                    }
                }
                i += 2 + close;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Pins of subcircuit `sub` driven by digital outputs (PSpice U-devices / LTspice digital A-devices),
/// directly or through child subcircuits. None when the deck has no digital devices or no such
/// subcircuit.
pub fn output_pins(src: &Deck, sub: &str) -> Option<BTreeSet<String>> {
    let l = lower_udevices(src)?;
    let mut driven: HashMap<String, BTreeSet<String>> = l.driven.iter().map(|(k, v)| (k.clone(), v.1.clone())).collect();
    // fixpoint: a parent node on a child's driven pin is driven
    for _ in 0..20 {
        let mut changed = false;
        for (name, (pins, _, xs)) in &l.driven {
            for (child, nodes) in xs {
                let Some((cpins, _, _)) = l.driven.get(child) else { continue };
                let cd = driven.get(child).cloned().unwrap_or_default();
                for (k, cp) in cpins.iter().enumerate() {
                    if cd.contains(cp) {
                        if let Some(n) = nodes.get(k) {
                            if pins.contains(n) && driven.entry(name.clone()).or_default().insert(n.clone()) {
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    l.driven.get(&sub.to_ascii_lowercase())?;
    driven.remove(&sub.to_ascii_lowercase())
}

fn replace_tbl(l: &str) -> Option<String> {
    let low = l.to_ascii_lowercase();
    if l.trim_start().starts_with('*') || !low.contains("tbl(") {
        return None;
    }
    let b = low.as_bytes();
    let mut out = String::new();
    let mut last = 0;
    let mut any = false;
    let mut i = 0;
    while let Some(p) = low[i..].find("tbl(") {
        let at = i + p;
        if at == 0 || !(b[at - 1].is_ascii_alphanumeric() || b[at - 1] == b'_') {
            out.push_str(&l[last..at]);
            out.push_str("table(");
            last = at + 4;
            any = true;
        }
        i = at + 4;
    }
    out.push_str(&l[last..]);
    any.then_some(out)
}
// ---------------------------------------------------------------- LTspice analogue special-function A-devices

/// LTspice MODULATOR, SAMPLEHOLD and VARISTOR A-devices (pins from LTspice's own symbols:
/// MODULATOR FM(1) AM(2) COS(6) SIN/Q(7) com(8); SAMPLEHOLD in+(1) in-(2) CLK(3) S/H(4) out(7) com(8);
/// VARISTOR invin(1) noninvin(2) out(7) com(8)) -> behavioural ngspice elements. Returns the lines
/// and the rule, None for other cards.
///
/// - MODULATOR: f = space + V(FM,com)·(mark - space), phase integrated on a 1 F capacitor,
///   SIN = V(AM,com)·sin(φ), COS = V(AM,com)·cos(φ).
/// - SAMPLEHOLD: V(in+,in-) on a 10 pF hold capacitor through a switch: closed while S/H is above
///   Ref (track) or, when CLK is used, for 5 ns after each rising CLK edge (sample); out buffered.
/// - VARISTOR: between out and com, clamps at the breakdown voltage V(noninvin,invin) through
///   rclamp (default 1 Ω).
///
/// LTspice documents the pins and parameters, not the equations: these conversions are approximate.
pub fn lt_special_adevice(line: &str) -> Option<(Vec<String>, String)> {
    let t = line.trim_start();
    if !t.starts_with(['a', 'A']) || t.contains('[') {
        return None;
    }
    let toks = split_tokens(t);
    let ty = toks.get(9)?.to_ascii_lowercase();
    if !matches!(ty.as_str(), "modulator" | "modulate" | "samplehold" | "varistor") {
        return None;
    }
    let name = sanitize(&toks[0]);
    let p: Vec<String> = toks[1..9].iter().map(|s| node_name(s)).collect();
    let mut params: HashMap<String, String> = HashMap::new();
    for t in &toks[10..] {
        if let Some((a, b)) = t.split_once('=') {
            params.insert(a.to_ascii_lowercase(), lt_val(b));
        }
    }
    let g = |k: &str, d: &str| params.get(k).cloned().unwrap_or_else(|| d.to_string());
    let com = p[7].clone();
    let x = format!("{name}_bs");
    let mut out = vec![];
    match ty.as_str() {
        "modulator" | "modulate" => {
            let (mark, space) = (g("mark", "1"), g("space", "0"));
            // no phase current in the operating point (time = 0): the phase starts at 0
            out.push(format!("B{x}ph 0 {x}ph I=(time>0?1:0)*2*pi*(({space})+V({},{com})*(({mark})-({space})))", p[0]));
            out.push(format!("C{x}ph {x}ph 0 1"));
            out.push(format!("R{x}ph {x}ph 0 1e15"));
            let amp = format!("V({},{com})", p[1]);
            if p[6] != com && p[6] != "0" {
                out.push(format!("B{x}s {} {com} V={amp}*sin(V({x}ph))", p[6]));
            }
            if p[5] != com && p[5] != "0" {
                out.push(format!("B{x}c {} {com} V={amp}*cos(V({x}ph))", p[5]));
            }
            Some((out, "LTspice MODULATOR->B-sources + phase integrator (approximate)".into()))
        }
        "samplehold" => {
            let refv = g("ref", "0.5");
            let vin = format!("V({},{})", p[0], p[1]);
            out.push(format!("B{x}in {x}in {com} V={vin}"));
            let use_clk = p[2] != com && p[2] != "0";
            if use_clk {
                // 5 ns pulse after each rising CLK edge
                out.push(format!("B{x}cn {x}cn 0 V=V({},{com})", p[2]));
                out.push(format!("A{x}ca [{x}cn] [{x}cd] {x}adc"));
                out.push(format!(".model {x}adc adc_bridge(in_low={refv} in_high={refv} rise_delay=1e-12 fall_delay=1e-12)"));
                out.push(format!("A{x}dl {x}cd {x}cdl {x}dly"));
                out.push(format!(".model {x}dly d_inverter(rise_delay=5e-9 fall_delay=5e-9)"));
                out.push(format!("A{x}pu [{x}cd {x}cdl] {x}pls {x}and"));
                out.push(format!(".model {x}and d_and(rise_delay=1e-12 fall_delay=1e-12)"));
                out.push(format!("A{x}da [{x}pls] [{x}ctl] {x}dac"));
                out.push(format!(".model {x}dac dac_bridge(out_low=0 out_high=1 out_undef=0 t_rise=1e-10 t_fall=1e-10)"));
                out.push(format!("S{x} {x}in {x}h {x}ctl 0 {x}sw"));
                out.push(format!(".model {x}sw SW(Vt=0.5 Vh=0 Ron=1 Roff=1e12)"));
            } else {
                out.push(format!("S{x} {x}in {x}h {} {com} {x}sw", p[3]));
                out.push(format!(".model {x}sw SW(Vt={refv} Vh=0 Ron=1 Roff=1e12)"));
            }
            out.push(format!("C{x}h {x}h {com} 10p"));
            out.push(format!("E{x}o {} {com} {x}h {com} 1", p[6]));
            Some((out, "LTspice SAMPLEHOLD->switch + hold capacitor (approximate)".into()))
        }
        _ => {
            let rc = g("rclamp", "1");
            let vb = format!("abs(V({},{}))", p[1], p[0]);
            out.push(format!("B{x} {} {com} I=(V({o},{com})>{vb})?(V({o},{com})-{vb})/({rc}):((V({o},{com})<-{vb})?(V({o},{com})+{vb})/({rc}):0)", p[6], o = p[6]));
            Some((out, "LTspice VARISTOR->B-source clamp (approximate)".into()))
        }
    }
}

#[cfg(test)]
mod v_tests {
    use super::*;

    #[test]
    fn digital_constants_keep_their_meaning_after_the_generic_dollar_rename() {
        // `$D_HI` / `$D_LO` / `$D_NC` arrive as `dlr_d_hi` ... in decks where convert.rs renamed `$` nodes first: still constants
        assert_eq!(node_name("$D_HI"), "bs_d_hi");
        assert_eq!(node_name("dlr_d_hi"), "bs_d_hi");
        assert_eq!(node_name("dlr_d_nc"), "bs_d_nc");
        assert_eq!(node_name("DLR_D_LO"), "bs_d_lo");
        assert_eq!(node_name("dlr_d_other"), "dlr_d_other");
        assert_eq!(supply_default(&node_name("dlr_d_hi")), Some(5.0));
    }

    #[test]
    fn a_header_default_naming_a_sibling_parameter_keeps_tracking_it() {
        // Bordodynov 74HC_OUT_1X: the parent passes `vcc2=`; `vcc3={vcc2}` set the output swing. Replacing it by 5 made
        // `vcc1=3.3` on a 74HC00 swing 5 V
        let lines = [
            ".subckt 74HC_OUT_1X in out VCC VGND vcc3={vcc2} speed3=1 vcc2=1",
            "E1 out20 VGND out10 0 {vcc3}",
            ".ends",
            ".subckt G A Y VCC VGND vcc1={vcc} ",
            ".ends",
        ];
        let d = Deck { lines: lines.iter().map(|s| s.to_string()).collect(), origin: vec![None; lines.len()], ..Default::default() };
        let (out, _) = fix_digital_params(&d).expect("the second header changes");
        assert!(out.lines[0].contains("vcc3={vcc2}"), "{}", out.lines[0]);
        assert!(out.lines[3].contains("vcc1=5"), "{}", out.lines[3]);
    }

    #[test]
    fn supply_pin_replaces_the_supply_parameter_in_the_cells() {
        let lines = [
            ".subckt 74HC_OUT_1X in out VCC VGND vcc3=5 speed3=1",
            "E1 out20 VGND out10 0 {vcc3}",
            ".ends",
            ".subckt 74HC_IN_1 in out VCC VGND vcc3=5",
            ".param gain={(1/vcc3)}",
            "B1 out20 0 V=LIMIT(0,V(out10,VGND)*{gain},1)",
            "E2 out30 0 in VGND {gain}",
            ".ends",
            ".subckt NOPIN in out vcc3=5",
            "E1 out20 0 out10 0 {vcc3}",
            ".ends",
        ];
        let d = Deck { lines: lines.iter().map(|s| s.to_string()).collect(), origin: vec![None; lines.len()], ..Default::default() };
        let (o, r) = tie_supply_pins(&d).expect("changes");
        assert_eq!(o.lines[1], "Bpin_E1 out20 VGND V=V(out10,0)*V(VCC,VGND)");
        assert_eq!(o.lines[5], "B1 out20 0 V=LIMIT(0,V(out10,VGND)/max(V(VCC,VGND),1),1)");
        assert_eq!(o.lines[6], "Bpin_E2 out30 0 V=V(in,VGND)/max(V(VCC,VGND),1)");
        assert_eq!(o.lines[9], "E1 out20 0 out10 0 {vcc3}", "no supply pin: stays parameter-driven");
        assert_eq!(r.values().sum::<usize>(), 3);
    }
}
