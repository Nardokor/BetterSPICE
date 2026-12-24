//! Multi-pin subcircuits that are a network of the live engine's own primitives (`bspice models equiv --family multi`): dual
//! diodes (BAT54C / BAT54S / BAT54A ...), bridge rectifiers, ESD / TVS steering arrays, diode arrays, zener pairs, with their
//! series resistors, capacitors, inductors and polynomial controlled sources. Their live equivalent is not a fit but the
//! vendor's own network, element for element:
//!
//! * the `.subckt` text is flattened (nested `X` instances expanded, `.param` / subcircuit parameters evaluated, 0 V sources
//!   and 0 Ohm resistors joined as shorts);
//! * each `D` becomes an engine `diode` with its vendor `.model` card mapped by [`crate::map::map_model`] (the mapping the
//!   two-pin `.model D` parts use: ngspice's parameters under their ngspice names, so the live diode runs ngspice's
//!   equations), the instance's area, perimeter, multiplier and temperature passed on;
//! * `R`, `C`, `L` become `res`, `cap`, `ind`; a DC `V` source a `vdc`; a linear `E` / `G`, `POLY(1)` or a `value=`
//!   expression that is a polynomial of one control voltage `v(a,b)`, a `vcvs` / `vccs` with `poly`;
//! * every element is a unit of a `multi` equivalent on the box's pins, and the network's internal nodes are the record's
//!   `nodes` (a unit pin `n + k` is internal node k of an `n`-pin box, `devices/subckt.rs`).
//!
//! Anything else (behavioural `B` sources, tables, current-controlled sources, switches, transistors, the circuit ground
//! inside the model) leaves the part to the other families, with the reason in the record.
//!
//! The translated network is then checked in ngspice against the vendor model it came from ([`check`]): the DC I-V of every
//! pin pair (all other pins open) and the small-signal admittance at zero bias, from 1 kHz to 100 MHz. A record is kept
//! only when it agrees within [`MAX_DC_ERR`] / [`MAX_AC_ERR`]; its `err` and `max` are the worst DC and AC deviations.

use super::*;
use super::supply::{self, Need, Rails};
use super::drive;
use crate::parse::{parse_model_card, parse_subckt_header, Param};
use std::collections::HashMap;

mod held;
mod supplied;
pub use supplied::{has_supplies, HUNG_MODE, SUPPLIED_MODE};
mod islands;

/// Worst relative DC current deviation of the network from the vendor model (floor 1 nA + 1e-6 of the sweep's largest
/// current) for the record to be kept. The two run the same equations in ngspice: this only catches a wrong translation.
pub const MAX_DC_ERR: f64 = 0.01;
/// Worst relative deviation of the small-signal current (zero bias, 1 kHz to 100 MHz), floor 1e-3 of the largest.
pub const MAX_AC_ERR: f64 = 0.02;
/// Bias beside a corner at 0 V where the two copies' slopes are compared (V).
const CORNER_V: f64 = 0.05;
/// Most pin pairs swept in the check.
const MAX_PAIRS: usize = 60;
/// Series resistance of the check bench (ohms), so a forward-biased path does not take the source to infinite current.
/// This is the diode bench: its parts are driven into breakdown through 10 ohm, and it stays exactly as it was.
const BENCH_R: f64 = 10.0;
/// Series resistance of the check bench for an active network (an IC: op-amp, regulator, reference, ...): 1 kOhm, the
/// same as the live engine's smoke bench. A stiff 10 Ohm source holds the pins at the source voltage and hides a wrong
/// pin current (one regulator model passes through 10 Ohm and is off by 1000x in its AC pin current through 1 kOhm); a
/// part that misses its limit through this bench is over the limit, not retried at another resistance.
const ACTIVE_R: f64 = 1000.0;
/// Sweep ceiling for an active network. An IC's internal diodes are clamps, so the sum of their breakdown voltages is
/// not the part's range (one op-amp model sums to 170 V and cannot be solved there); the bench sweeps to the smallest
/// clamp breakdown the model declares (1.2 x BV + 3), at most this, and to +-5 V for a model that declares no clamp
/// diode. The rule depends on the model only, never on the result.
const MAX_IC_V: f64 = 30.0;
/// Limit of the powered comparison: every pin voltage, the supply current and the AC point are each within 2 % of the
/// vendor model (the same limit as the pair sweep's AC deviation). The record's `limit` is 1.0 on the normalised bench.
const MAX_POWERED_ERR: f64 = 0.02;
/// Input source resistance on the powered bench (ohms): the same 1 kOhm as the active-network pair bench.
const POWERED_SRC_R: f64 = 1000.0;
/// Load on an output pin of the powered bench (ohms, to ground).
const POWERED_LOAD_R: f64 = 10e3;
/// Mid-supply bias resistance on an unclassified pin of the powered bench (ohms, to mid-supply).
const POWERED_BIAS_R: f64 = 10e3;
/// Live-engine budget in ms per transient step: a network above it is returned as over its limit with the reason
/// "too slow live". One 60 fps frame is 16.7 ms, so a step that costs more cannot animate. The release engine is judged;
/// a debug build reports its timing in `how` without judging it (the debug engine is several times slower). 0 = report
/// only.
pub const MAX_LIVE_MS: f64 = 16.7;

/// A network the diode bench fits: diodes with passives and controlled sources only (no transistor, behavioural or
/// time-varying part). Its diodes are the part, so the sweep range comes from their breakdown voltages.
fn diode_bench(net: &Network) -> bool {
    net.units.iter().any(|u| u.ty == "diode" || u.ty == "led") && !net.units.iter().any(|u| matches!(u.ty, "npn" | "pnp" | "njf" | "pjf" | "vswitch" | "tline" | "vpulse" | "vsin" | "vpwl" | "bsrc"))
}

/// One engine part of the network: `pins` index the box's pins (`< n`) or its internal nodes (`n + k`).
#[derive(Clone, Debug, PartialEq)]
pub struct NetUnit {
    pub ty: &'static str,
    /// engine variant when the part has one (`4pin` / `dep` for NMOS/PMOS, `vdmos` for a VDMOS card)
    pub variant: Option<String>,
    pub p: Map<String, Value>,
    pub pins: Vec<usize>,
}

/// The vendor network in engine parts.
#[derive(Clone, Debug, Default)]
pub struct Network {
    pub units: Vec<NetUnit>,
    /// internal nodes (unit pins `n ..= n + nodes - 1`)
    pub nodes: usize,
    /// box pins
    pub npins: usize,
    /// what the live diodes leave out (from the `.model` mapping: M clamped, LEVEL 3 geometry ...), one entry per card
    pub notes: Vec<String>,
    /// `.model` names of the diodes, in unit order (None for other units)
    pub dmodel: Vec<Option<String>>,
    /// case and ambient pins of an electro-thermal model ([`heat_pins`]): every bench holds them at 25 degrees
    pub heat: Vec<usize>,
    /// the reference pin of the held bench ([`held`]), when the pair sweep has no operating point
    pub held: Option<usize>,
}

/// The case and ambient pins of an electro-thermal model (volts = degrees C): Infineon's `Tcase`, `TREF`, `Tamb`. The vendor
/// says they go to a temperature or a heatsink, never open: on 1 GOhm one watt is a billion degrees, and ngspice then ran out
/// of time or left the range of a power law (IDH10S60C_L3, AIMBG75R016M1H_L3). Simulate and the validation benches hold them at
/// 25 degrees too. A short name (`TC`, `TA`, `TH`, `TEMP`) is one only beside a junction or case pin: alone it can be a threshold or an output.
pub fn heat_pins(names: &[String]) -> Vec<usize> {
    let plain = |n: &str| n.trim().to_ascii_lowercase().replace(['_', '-'], "");
    let clear = |n: &str| ["tcase", "tamb", "tsink", "theat", "tref"].iter().any(|k| plain(n).starts_with(k));
    let junction = |n: &str| crate::validate::is_thermal_junction_pin(n) || matches!(plain(n).as_str(), "tj1" | "tj2" | "tjh" | "tjl");
    let model = names.iter().any(|n| junction(n)) || names.iter().filter(|n| clear(n)).count() > 0;
    (0..names.len()).filter(|&k| model && !junction(&names[k]) && (clear(&names[k]) || crate::validate::is_thermal_boundary_pin(&names[k]))).collect()
}

impl Network {
    pub fn diodes(&self) -> usize {
        self.units.iter().filter(|u| u.ty == "diode").count()
    }
}

// ------------------------------------------------------------------------------------------------------ deck reading

#[derive(Clone, Debug, Default)]
struct Sub {
    pins: Vec<String>,
    params: Vec<Param>,
    body: Vec<String>,
    models: HashMap<String, String>,
    subs: Vec<String>,
}

/// Logical lines of the deck (`+` continuations joined, comments dropped).
fn logical(deck: &Deck) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in &deck.lines {
        for l in raw.lines() {
            let s = l.trim();
            if s.is_empty() || s.starts_with('*') {
                continue;
            }
            // inline comments: `;` (PSpice) and ` $ ` (ngspice)
            let s = match s.find(';') {
                Some(i) => s[..i].trim_end(),
                None => s,
            };
            let s = match s.find(" $ ") {
                Some(i) => s[..i].trim_end(),
                None => s,
            };
            if let Some(rest) = s.strip_prefix('+') {
                if let Some(last) = out.last_mut() {
                    last.push(' ');
                    last.push_str(rest.trim());
                }
                continue;
            }
            if !s.is_empty() {
                out.push(s.to_string());
            }
        }
    }
    out
}

struct Lib {
    subs: HashMap<String, Sub>,
    models: HashMap<String, String>,
    globals: Vec<String>,
}

fn read_deck(deck: &Deck) -> Lib {
    let mut lib = Lib { subs: HashMap::new(), models: HashMap::new(), globals: vec![] };
    let mut stack: Vec<String> = vec![];
    for l in super::netprep::apply(logical(deck)) {
        let low = l.to_ascii_lowercase();
        if low.starts_with(".subckt") {
            if let Some((name, pins, _opt, params)) = parse_subckt_header(&l) {
                let name = name.to_ascii_lowercase();
                if let Some(parent) = stack.last() {
                    if let Some(s) = lib.subs.get_mut(parent) {
                        s.subs.push(name.clone());
                    }
                }
                lib.subs.entry(name.clone()).or_insert(Sub { pins, params, ..Default::default() });
                stack.push(name);
            }
            continue;
        }
        if low.starts_with(".ends") {
            stack.pop();
            continue;
        }
        if low.starts_with(".model") {
            if let Some(name) = l.split_whitespace().nth(1) {
                let name = name.to_ascii_lowercase();
                match stack.last() {
                    Some(s) => {
                        lib.subs.get_mut(s).map(|s| s.models.insert(name, l.clone()));
                    }
                    None => {
                        lib.models.entry(name).or_insert(l.clone());
                    }
                }
            }
            continue;
        }
        match stack.last() {
            Some(s) => lib.subs.get_mut(s).map(|s| s.body.push(l.clone())).unwrap_or(()),
            None => {
                if low.starts_with(".param") || low.starts_with(".global") || low.starts_with(".func") {
                    lib.globals.push(l.clone());
                }
            }
        }
    }
    lib
}

/// The `name=value` pairs of a `.param` card, and PSpice's `.param NAME value` without `=`
/// (`.param a=1 b={a*2}`, `.param N2K {N2*k}`, `.PARAM pWidthP 1.8277818`).
fn param_pairs(l: &str) -> Vec<(String, String)> {
    let toks = crate::parse::split_tokens(l);
    let mut out = Vec::new();
    let mut it = toks.iter().skip(1);
    while let Some(t) = it.next() {
        if let Some((k, v)) = t.split_once('=') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        } else if let Some(v) = it.next() {
            out.push((t.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// A `{k=v ...}` instance parameter group of an X card (PSpice / SIMetrix); `None` when the token is not one, so it
/// stays a node or the subcircuit name.
fn x_param_group(t: &str) -> Option<Vec<(String, String)>> {
    let inner = t.strip_prefix('{')?.strip_suffix('}')?;
    let mut out = Vec::new();
    for x in crate::parse::split_tokens(inner) {
        let (k, v) = x.split_once('=')?;
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() || k.contains(['{', '(', ' ']) {
            return None;
        }
        out.push((k.to_ascii_lowercase(), v.to_string()));
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// [`eval`] with the `.func`s in scope written out first: a `.param` may call a user function
/// (`h1a={min(xp(-Vth),h1)}` with `.func xp(Uds) {k1*SQRT(max(U0-Uds,0))}`).
fn eval_f(v: &str, env: &HashMap<String, f64>, funcs: &HashMap<String, Func>) -> Result<f64, String> {
    if funcs.is_empty() {
        return eval(v, env);
    }
    eval(&inline_funcs(v, funcs, 0)?, env)
}

/// `.param` cards of `lines` into `env`, in passes until nothing more evaluates: ngspice's numparam resolves a
/// parameter defined after its use in another parameter (TLC555: `CGSON = {CN*0.6*XJN*COX}` before `COX`), and a
/// forward reference must not leave the name unknown to the elements that read it. A parameter may call a `.func`
/// of the same subcircuit, whose body reads other parameters (OptiMOS `h1a={min(xp(-Vth),h1)}`).
fn param_lines<'a>(lines: impl IntoIterator<Item = &'a String>, env: &mut HashMap<String, f64>, funcs: &HashMap<String, Func>) {
    let cards: Vec<&String> = lines.into_iter().collect();
    for _ in 0..8 {
        let mut changed = false;
        for l in &cards {
            for (k, v) in param_pairs(l) {
                if let Ok(x) = eval_f(&v, env, funcs) {
                    let prev = env.insert(k.to_ascii_lowercase(), x);
                    if prev != Some(x) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// A number or a constant expression, with nested `{...}` groups (numparam) written out first. An expression the
/// arithmetic evaluator cannot read (PSpice's `IF(TDEL>1e-15 & ROUT<1, 1, ROUT)` in a `.param`) is evaluated with the
/// engine's expression grammar (`bsrc`), the parameters substituted as numbers and SPICE scale letters written out.
fn eval(v: &str, env: &HashMap<String, f64>) -> Result<f64, String> {
    if let Some(x) = crate::text::spice_num(v) {
        return Ok(x);
    }
    let t = if v.contains('{') { braces(v, env)? } else { v.to_string() };
    if let Ok(x) = crate::expr::eval_const(&t, env) {
        return Ok(x);
    }
    let mut rules = vec![];
    let mut bad = vec![];
    let e = crate::expr::fix_booleans(&t, &mut rules);
    let e = crate::expr::rewrite_functions(&e, &mut rules, &mut bad);
    if !bad.is_empty() {
        return Err(format!("not a constant (`{}`)", shorten(&t)));
    }
    let e = map_idents(&e, &|id| env.get(id).filter(|x| x.is_finite()).map(|x| spnum(*x)));
    let e = spice_numbers(&e);
    let prog = bs_engine::devices::bsrc::Prog::compile(&e, 0, 0).map_err(|_| format!("not a constant (`{}`)", shorten(&t)))?;
    if prog.uses_time || !prog.pins.is_empty() || prog.senses > 0 {
        return Err(format!("not a constant (`{}`)", shorten(&t)));
    }
    let (mut grad, mut stack, mut gs) = (vec![], vec![], vec![]);
    let x = bs_engine::devices::bsrc::eval(&prog, &[], 0.0, &mut grad, &mut stack, &mut gs);
    if x.is_finite() {
        Ok(x)
    } else {
        Err(format!("not a constant (`{}`)", shorten(&t)))
    }
}

/// SPICE numbers in an expression written out with their scale letters folded (`1F` -> `1e-15`, `200n` -> `2e-7`), so the
/// engine's expression parser (which takes plain numbers) reads a vendor `.param` text.
fn spice_numbers(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        let prev_ok = i == 0 || !(c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '_' || c[i - 1] == '.');
        if (ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit()))) && prev_ok {
            let st = i;
            let mut j = i;
            while j < c.len() {
                let x = c[j];
                let exp_sign = (x == '+' || x == '-') && matches!(c[j - 1], 'e' | 'E') && c[st..j - 1].iter().all(|y| y.is_ascii_digit() || *y == '.');
                if x.is_ascii_alphanumeric() || x == '.' || exp_sign {
                    j += 1;
                } else {
                    break;
                }
            }
            let tok: String = c[st..j].iter().collect();
            match expr_number(&tok) {
                Some(x) if x.is_finite() => out.push_str(&spnum(x)),
                _ => out.push_str(&tok),
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

// ------------------------------------------------------------------------------------------------------ flattening

/// One flattened element before node numbering.
#[derive(Clone, Debug)]
enum El {
    /// `env`: the parameters where the diode sits (its `.model` may use the subcircuit's parameters)
    D { a: String, k: String, model: String, inst: Vec<(String, f64)>, scope: Vec<String>, env: HashMap<String, f64> },
    R { a: String, b: String, r: f64 },
    /// `ic`: the initial voltage a - b (`IC=`, or the subcircuit's `.ic v(node)`), used by a start from rest
    C { a: String, b: String, c: f64, ic: Option<f64> },
    /// `name`: its full name (a K card refers to it); `ic`: the initial current from a to b
    L { name: String, a: String, b: String, l: f64, ic: Option<f64> },
    /// a K card: the full names of its inductors and their coupling
    K { of: Vec<String>, k: f64 },
    /// `name`: the source's full name (a current-controlled source refers to it)
    V { name: String, a: String, b: String, v: f64 },
    /// DC current source: `i` from a through the source to b (SPICE `I a b i`)
    I { a: String, b: String, i: f64 },
    /// controlled source: `vcvs` / `vccs` with the polynomial coefficients of v(c, d)
    Ctl { ty: &'static str, a: String, b: String, c: String, d: String, poly: Vec<f64> },
    /// current-controlled source: `cccs` / `ccvs`, the polynomial of the current through the source `vname`
    Cc { ty: &'static str, a: String, b: String, vname: String, poly: Vec<f64> },
    /// behavioural source (bs-engine `bsrc`): `out` "i" / "v", the expression in the engine's grammar, where `v(k)` is
    /// control node `ctl[k - 2]` and `i(s)` the current through the V source `senses[s]`
    B { out: &'static str, a: String, b: String, expr: String, ctl: Vec<String>, senses: Vec<String> },
    /// time-varying V source (`vsin`, `vpulse`, `vpwl`): the engine part and its parameters (`dc`: the DC value ngspice's
    /// .op / .dc take, when the card gives one)
    Wave { name: String, a: String, b: String, ty: &'static str, p: Map<String, Value> },
    /// transistor (`npn`, `pnp`, `njf`, `pjf`) on its `.model` card
    Semi { nodes: Vec<String>, model: String, inst: Vec<(String, f64)>, scope: Vec<String>, env: HashMap<String, f64> },
    /// MOSFET on its `.model` card (`NMOS` / `PMOS` levels 1-3 or `VDMOS`): mapped through `map_model` in `translate_in`
    Mos { nodes: Vec<String>, model: String, inst: Vec<(String, f64)>, scope: Vec<String>, env: HashMap<String, f64> },
    /// an engine part as it is (a transmission line, a switch, a MOSFET): `variant` selects the engine variant when the
    /// part has one (the mapped MOSFET: `4pin` / `dep` / `vdmos`)
    Unit { ty: &'static str, variant: Option<String>, p: Map<String, Value>, nodes: Vec<String> },
    /// a digital cell or bridge: all of them together become one `dnet` part
    A(digital_net::Card),
}

impl El {
    /// The nodes the element's terminals and senses use.
    fn nodes(&self) -> Vec<&String> {
        match self {
            El::D { a, k, .. } => vec![a, k],
            El::R { a, b, .. } | El::C { a, b, .. } | El::L { a, b, .. } | El::V { a, b, .. } | El::I { a, b, .. } | El::Cc { a, b, .. } | El::Wave { a, b, .. } => vec![a, b],
            El::Ctl { a, b, c, d, .. } => vec![a, b, c, d],
            El::B { a, b, ctl, .. } => [a, b].into_iter().chain(ctl).collect(),
            El::Semi { nodes, .. } | El::Mos { nodes, .. } | El::Unit { nodes, .. } => nodes.iter().collect(),
            El::A(_) | El::K { .. } => vec![],
        }
    }
}

/// A `.func name(args) {body}` of the deck or a subcircuit.
#[derive(Clone, Debug)]
struct Func {
    args: Vec<String>,
    body: String,
}

/// `.func name(a, b) {body}` / `= {body}` / `body`.
fn parse_func(l: &str) -> Option<(String, Func)> {
    let rest = l.trim().get(5..)?.trim();
    let open = rest.find('(')?;
    let name = rest[..open].trim().to_ascii_lowercase();
    let close = open + rest[open..].find(')')?;
    let args: Vec<String> = rest[open + 1..close].split(',').map(|a| a.trim().to_ascii_lowercase()).filter(|a| !a.is_empty()).collect();
    let mut body = rest[close + 1..].trim();
    body = body.strip_prefix('=').unwrap_or(body).trim();
    let body = strip_outer(body, '{', '}');
    let body = strip_outer(body.trim(), '\'', '\'');
    if name.is_empty() || body.trim().is_empty() {
        return None;
    }
    Some((name, Func { args, body: body.trim().to_string() }))
}

/// `s` without one pair of `open` .. `close` around all of it.
fn strip_outer(s: &str, open: char, close: char) -> &str {
    let t = s.trim();
    if t.starts_with(open) && t.ends_with(close) && t.len() >= 2 {
        let inner = &t[open.len_utf8()..t.len() - close.len_utf8()];
        if open == close {
            return if inner.contains(open) { t } else { inner };
        }
        // the pair must enclose everything (`{a}*{b}` is two groups)
        let mut d = 0i32;
        for c in inner.chars() {
            if c == open {
                d += 1;
            } else if c == close {
                d -= 1;
                if d < 0 {
                    return t;
                }
            }
        }
        if d == 0 {
            return inner;
        }
    }
    t
}

/// The arguments of the call whose `(` is at byte `open` of `s`: (args, index of the closing `)`).
fn call_args(s: &str, open: usize) -> Option<(Vec<String>, usize)> {
    let b = s.as_bytes();
    let mut d = 0i32;
    let mut args = vec![];
    let mut st = open + 1;
    for (k, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' => d += 1,
            b')' => {
                d -= 1;
                if d == 0 {
                    args.push(s[st..k].trim().to_string());
                    return Some((args, k));
                }
            }
            b',' if d == 1 => {
                args.push(s[st..k].trim().to_string());
                st = k + 1;
            }
            _ => {}
        }
    }
    None
}

/// Identifiers of an expression replaced by `f(name)` (None keeps the name); `v(...)` / `i(...)` references and numbers
/// with their scale letters are copied as they are.
fn map_idents(s: &str, f: &dyn Fn(&str) -> Option<String>) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        let prev_ok = i == 0 || !(c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '_' || c[i - 1] == '.');
        if (ch.is_ascii_alphabetic() || ch == '_') && prev_ok {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            let id: String = c[st..i].iter().collect();
            let low = id.to_ascii_lowercase();
            let mut j = i;
            while j < c.len() && c[j] == ' ' {
                j += 1;
            }
            if (low == "v" || low == "i") && j < c.len() && c[j] == '(' {
                let close = c[j..].iter().position(|&x| x == ')').map(|k| j + k).unwrap_or(c.len() - 1);
                out.extend(&c[st..=close]);
                i = close + 1;
                continue;
            }
            match f(&low) {
                Some(r) => out.push_str(&r),
                None => out.push_str(&id),
            }
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() {
                let x = c[i];
                let exp_sign = (x == '+' || x == '-') && matches!(c[i - 1], 'e' | 'E') && c[st..i - 1].iter().all(|y| y.is_ascii_digit() || *y == '.');
                if x.is_ascii_alphanumeric() || x == '.' || exp_sign {
                    i += 1;
                } else {
                    break;
                }
            }
            out.extend(&c[st..i]);
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// The `.func` calls of `s` written out (their bodies with the arguments in place), nested calls too.
fn inline_funcs(s: &str, funcs: &HashMap<String, Func>, depth: usize) -> Result<String, String> {
    if funcs.is_empty() {
        return Ok(s.to_string());
    }
    if depth > 12 {
        return Err(".func calls nested more than 12 deep".into());
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut changed = false;
    while i < b.len() {
        let ch = b[i] as char;
        let prev_ok = i == 0 || !((b[i - 1] as char).is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.');
        if (ch.is_ascii_alphabetic() || ch == '_') && prev_ok {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let name = s[st..i].to_ascii_lowercase();
            let mut j = i;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if let (Some(f), true) = (funcs.get(&name), j < b.len() && b[j] == b'(') {
                let (args, close) = call_args(s, j).ok_or_else(|| format!("an unclosed call of .func {name}"))?;
                let args: Vec<String> = if args.len() == 1 && args[0].is_empty() { vec![] } else { args };
                if args.len() != f.args.len() {
                    return Err(format!(".func {name} called with {} arguments for its {}", args.len(), f.args.len()));
                }
                let body = map_idents(&f.body, &|id| f.args.iter().position(|a| a == id).map(|k| format!("({})", args[k])));
                out.push('(');
                out.push_str(&body);
                out.push(')');
                i = close + 1;
                changed = true;
                continue;
            }
            out.push_str(&s[st..i]);
            continue;
        }
        out.push(ch);
        i += 1;
    }
    if changed {
        inline_funcs(&out, funcs, depth + 1)
    } else {
        Ok(out)
    }
}

/// Does the expression read the circuit (a voltage, a current or the time)?
fn reads_circuit(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let b = low.as_bytes();
    let word_at = |k: usize| k == 0 || !((b[k - 1] as char).is_ascii_alphanumeric() || b[k - 1] == b'_' || b[k - 1] == b'.');
    (0..b.len()).any(|k| (b[k] == b'v' || b[k] == b'i') && word_at(k) && low[k + 1..].trim_start().starts_with('('))
        || low.match_indices("time").any(|(k, _)| word_at(k) && !b.get(k + 4).is_some_and(|c| (*c as char).is_ascii_alphanumeric() || *c == b'_'))
}

/// `{...}` groups: a constant one becomes its number (numparam), one that reads the circuit its parenthesised text.
fn braces(s: &str, env: &HashMap<String, f64>) -> Result<String, String> {
    let Some(open) = s.find('{') else { return Ok(s.to_string()) };
    let mut d = 0i32;
    let mut close = None;
    for (k, c) in s[open..].char_indices() {
        match c {
            '{' => d += 1,
            '}' => {
                d -= 1;
                if d == 0 {
                    close = Some(open + k);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close.ok_or("an unclosed {")?;
    let inner = braces(&s[open + 1..close], env)?;
    let rep = if reads_circuit(&inner) {
        format!("({inner})")
    } else {
        match eval(&inner, env) {
            Ok(x) if x.is_finite() => format!("({})", spnum(x)),
            _ => format!("({inner})"),
        }
    };
    braces(&format!("{}{rep}{}", &s[..open], &s[close + 1..]), env)
}

/// A number token of a B-source expression with its scale letters (ngspice INPevaluate: T G MEG K MIL M U N P F A, the
/// letters after the scale ignored; an `x` after a number is ignored too, as ngspice does in every mode).
fn expr_number(t: &str) -> Option<f64> {
    let low = t.to_ascii_lowercase();
    // the mantissa and its exponent
    let b = low.as_bytes();
    let mut k = 0;
    while k < b.len() && (b[k].is_ascii_digit() || b[k] == b'.') {
        k += 1;
    }
    if k < b.len() && b[k] == b'e' {
        let mut j = k + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            k = j;
        }
    }
    let x: f64 = low[..k].parse().ok()?;
    let r = &low[k..];
    if r.is_empty() {
        return Some(x);
    }
    if r.starts_with('x') {
        return Some(x);
    }
    if let Some(v) = crate::text::spice_num(&low) {
        return Some(v);
    }
    // letters spice_num does not take (`0.4V`, `5.6Vdc`): the scale, then anything
    let m = if r.starts_with("meg") {
        1e6
    } else if r.starts_with("mil") {
        25.4e-6
    } else {
        match r.chars().next() {
            Some('t') => 1e12,
            Some('g') => 1e9,
            Some('k') => 1e3,
            Some('m') => 1e-3,
            Some('u') => 1e-6,
            Some('n') => 1e-9,
            Some('p') => 1e-12,
            Some('f') => 1e-15,
            Some('a') => 1e-18,
            _ => 1.0,
        }
    };
    Some(x * m)
}

/// XSPICE's `zener` code model as a diode and a resistor. Measured on ngspice 47 for four cards from -7 to +1 V:
/// i = v 1e-6 / v_breakdown + i_sat (exp(v / (n_forward 0.026)) - 1) - i_breakdown exp(-(v + v_breakdown) / i_breakdown).
/// The breakdown really is steeper for a smaller i_breakdown: its slope is 1 / i_breakdown per volt.
fn zener_parts(params: &[Param], env: &HashMap<String, f64>) -> Result<(Map<String, Value>, Map<String, Value>), String> {
    let (flags, plain): (Vec<Param>, Vec<Param>) = params.iter().cloned().partition(|p| p.key == "limit_switch");
    if flags.iter().any(|p| !matches!(p.value.as_deref().unwrap_or("").trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase().as_str(), "" | "false" | "f" | "0" | "no")) {
        return Err("a zener with its current limit on".into());
    }
    let m = crate::map::numeric(&plain, env).map_err(|k| format!("{k} is not a constant"))?;
    let g = |k: &str, d: f64| m.get(k).copied().unwrap_or(d);
    let (vb, ib, is, nf) = (m.get("v_breakdown").copied().ok_or("a zener without v_breakdown")?, g("i_breakdown", 2e-2), g("i_sat", 1e-12), g("n_forward", 1.0));
    if !(vb > 0.0 && ib > 0.0 && is > 0.0 && nf > 0.0) {
        return Err("a zener with a value of zero or less".into());
    }
    // the thermal voltage at 27 C, which the code model rounds to 26 mV
    let vt = 8.617333262e-5 * 300.15;
    let d = [("is", is), ("n", nf * 0.026 / vt), ("bv", vb), ("ibv", ib), ("nbv", ib / vt), ("rs", 0.0), ("cjo", 0.0)];
    Ok((d.iter().map(|(k, v)| (k.to_string(), json!(*v))).collect(), Map::from_iter([("r".to_string(), json!(vb * 1e6))])))
}

/// The circuit ground inside a model (node `0`, or `gnd` when no pin is called that).
pub(super) const GND_NODE: &str = "<gnd>";

struct Flat<'a> {
    lib: &'a Lib,
    els: Vec<El>,
    globals: Vec<String>,
    /// the expressions of the scope's current sources (`G` VALUE, `B ... I=`), by full name: PSpice's `I(G1)` in another
    /// expression is G1's current, which is its value
    gexpr: HashMap<String, String>,
    /// the `.ic v(node)` values of every subcircuit instance, by the node's name in the flat network
    ics: Vec<(String, f64)>,
    /// the deck runs in ngspice's LTspice / PSpice compatibility (`ngbehavior=ltpsa`, Simulate's mode): its B sources take
    /// exp() above 14 as exp(14) (1 + x - 14) (measured on the dll), which the live part runs as `expl`
    lt: bool,
}

/// Instance tokens after the nodes: (value tokens, key=value pairs).
fn split_inst(toks: &[String]) -> (Vec<String>, Vec<(String, String)>) {
    let mut vals = vec![];
    let mut kv = vec![];
    for t in toks {
        match t.split_once('=') {
            Some((k, v)) if !k.is_empty() && !t.starts_with('{') => kv.push((k.trim().to_ascii_lowercase(), v.trim().to_string())),
            _ => vals.push(t.clone()),
        }
    }
    (vals, kv)
}

impl Flat<'_> {
    fn node(&self, n: &str, map: &HashMap<String, String>, prefix: &str) -> Result<String, String> {
        let n = n.to_ascii_lowercase();
        if let Some(m) = map.get(&n) {
            return Ok(m.clone());
        }
        if n == "0" || n == "gnd" {
            return Ok(GND_NODE.to_string());
        }
        // a `.global` node of the deck (the digital supply `$G_DPWR` the converter writes with its 5 V source), and
        // `dlr_g_`, the converter's name of `$G_`
        if self.globals.contains(&n) || n.starts_with("$g_") || n.starts_with("dlr_g_") {
            // PSpice's global node inside the vendor model ($G_INTGND, $G_INTVCC): the whole model is flattened into one
            // box, so it is one shared internal node of the network (ngspice reads it as a deck global; the bench holds
            // this one model)
            return Ok(n);
        }
        Ok(format!("{prefix}{n}"))
    }

    /// Value of an R / C / L: the first plain token, or `r=` / `c=` / `l=` / `value=`; with `m=` it is divided
    /// (R, L) or multiplied (C).
    fn rcl(&self, letter: char, rest: &[String], env: &HashMap<String, f64>, scope: &[String]) -> Result<f64, String> {
        let (mut vals, kv) = split_inst(rest);
        // `tc=1.018e-3,1.08e-5` comes apart at the comma: the number after tc= is its second coefficient
        if vals.len() == 2 && kv.iter().any(|(k, _)| k == "tc") && crate::text::spice_num(&vals[1]).is_some() {
            vals.pop();
        }
        let key = match letter {
            'r' => "r",
            'c' => "c",
            _ => "l",
        };
        // a resistor / capacitor model name beside the value (`R1 1 4 {RES/2} RBAS`, PSpice's `.MODEL RBAS R(TC1=..)`): only
        // temperature coefficients, which do nothing at the 27 C both run at when the model's TNOM is 27 (or absent)
        let mut scale = 1.0;
        let with_model = vals.len() == 2;
        if with_model {
            let k = vals.iter().position(|v| eval(v, env).is_err()).ok_or_else(|| format!("{} `{}` carries two values", letter.to_ascii_uppercase(), rest.join(" ")))?;
            let mname = vals.remove(k).to_ascii_lowercase();
            let (mtype, params) = self.model_params(&mname, scope, 0)?;
            if !matches!((letter, mtype.as_str()), ('r', "R" | "RES") | ('c', "C" | "CAP") | ('l', "L" | "IND")) {
                return Err(format!("{} model {mname} of type {mtype}", letter.to_ascii_uppercase()));
            }
            let nums = crate::map::numeric(&params, env).map_err(|k| format!("{} model {mname}: {k} is not a constant", letter.to_ascii_uppercase()))?;
            // the card's own temperature: T_ABS overrides the instance temperature (PSpice / LTspice), T_MEASURED is the
            // temperature the values were measured at (its TNOM)
            let (dt, _) = crate::convert::card_temperature_offset(|k| nums.get(k).copied());
            for (k, v) in &nums {
                match k.as_str() {
                    "tc1" | "tc2" | "tce" | "tnom" | "t_measured" | "t_abs" | "t_rel_global" | "kf" | "af" | "noisy" => {}
                    "vc1" | "vc2" | "il1" | "il2" if *v == 0.0 => {}
                    "r" | "c" | "l" => scale = *v,
                    _ => return Err(format!("{} model {mname} parameter {k}", letter.to_ascii_uppercase())),
                }
            }
            if dt != 0.0 {
                scale *= match nums.get("tce") {
                    // R * 1.01^(TCE (T - TNOM)); TI's R_NOISELESS has TCE = 0
                    Some(e) => 1.01f64.powf(e * dt),
                    None => 1.0 + nums.get("tc1").copied().unwrap_or(0.0) * dt + nums.get("tc2").copied().unwrap_or(0.0) * dt * dt,
                };
            }
        }
        let txt = kv.iter().find(|(k, _)| k == key || k == "value").map(|(_, v)| v.clone()).or_else(|| vals.first().cloned()).ok_or_else(|| format!("a {} without a value", letter.to_ascii_uppercase()))?;
        if vals.len() > 1 {
            return Err(format!("{} `{}` carries a model or extra values", letter.to_ascii_uppercase(), rest.join(" ")));
        }
        let mut x = eval(&txt, env).map_err(|_| format!("the {} value `{txt}` is not a constant", letter.to_ascii_uppercase()))? * scale;
        for (k, v) in &kv {
            match k.as_str() {
                "m" => {
                    let m = eval(v, env).map_err(|_| format!("m={v} is not a constant"))?;
                    if m <= 0.0 {
                        return Err(format!("m={v}"));
                    }
                    x = if letter == 'c' { x * m } else { x / m };
                }
                // ic is read by the caller; temperature coefficients do nothing at the 27 C both run at
                "ic" | "tc" | "tc1" | "tc2" | "tce" | "tnom" => {}
                // a resistor at a temperature of its own (Analog Devices writes TEMP=-273.15 for no noise) keeps its value without a coefficient
                "temp" | "dtemp" if letter == 'r' && !with_model && !kv.iter().any(|(k, _)| matches!(k.as_str(), "tc" | "tc1" | "tc2" | "tce")) => {}
                k if k == key || k == "value" => {}
                // LTspice's Rser / Rpar / Cpar on L and C, noise flags, temperatures: not translated
                _ => return Err(format!("{} parameter `{k}`", letter.to_ascii_uppercase())),
            }
        }
        if !x.is_finite() {
            return Err(format!("{} = {x}", letter.to_ascii_uppercase()));
        }
        Ok(x)
    }

    /// A `value=` expression (or `{...}`) that is a polynomial of one difference voltage: (c, d, coefficients).
    fn poly_expr(&self, expr: &str, env: &HashMap<String, f64>, map: &HashMap<String, String>, prefix: &str) -> Result<(String, String, Vec<f64>), String> {
        let low = expr.to_ascii_lowercase();
        let e = low.trim().trim_matches(|c| c == '{' || c == '}' || c == '\'' || c == '"');
        let mut ctl: Option<(String, String)> = None;
        let mut out = String::new();
        let mut rest = e;
        while let Some(i) = rest.find("v(") {
            // `v(` must start a token (not `dev(`)
            let prev = rest[..i].chars().last();
            if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push_str(&rest[..i + 2]);
                rest = &rest[i + 2..];
                continue;
            }
            out.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            let j = after.find(')').ok_or("an unclosed v(")?;
            let inner: Vec<String> = after[..j].split(',').map(|s| s.trim().to_string()).collect();
            if inner.len() > 2 || inner[0].is_empty() {
                return Err(format!("v({}) does not read", &after[..j]));
            }
            let pair = (self.node(&inner[0], map, prefix)?, if inner.len() == 2 { self.node(&inner[1], map, prefix)? } else { GND_NODE.to_string() });
            match &ctl {
                None => ctl = Some(pair),
                Some(c) if *c == pair => {}
                Some(c) if c.0 == pair.1 && c.1 == pair.0 => {
                    out.push_str("(-s)");
                    rest = &after[j + 1..];
                    continue;
                }
                Some(_) => return Err("an expression of more than one control voltage".into()),
            }
            out.push('s');
            rest = &after[j + 1..];
        }
        out.push_str(rest);
        if out.contains("i(") || out.contains("time") {
            return Err(format!("the expression `{}` uses a current or the time", shorten(e)));
        }
        let (c, d) = ctl.ok_or("an expression of no control voltage")?;
        let mut env = env.clone();
        env.entry("temp".into()).or_insert(27.0);
        let r = crate::expr::eval_rational(&out, &env, true).map_err(|m| format!("the expression `{}` is not a polynomial of v({c},{d}) ({m})", shorten(e)))?;
        if !r.den.is_const() || r.den.0[0] == 0.0 {
            return Err(format!("the expression `{}` is not a polynomial", shorten(e)));
        }
        let k = r.den.0[0];
        let poly: Vec<f64> = r.num.0.iter().map(|x| x / k).collect();
        if poly.iter().any(|x| !x.is_finite()) {
            return Err("a polynomial coefficient is not finite".into());
        }
        Ok((c, d, poly))
    }


    /// `i(G1)` of a current source of the scope written as G1's own expression in parentheses (nested ones too).
    fn current_refs(&self, s: &str, prefix: &str, depth: usize) -> Result<String, String> {
        if depth > 8 {
            return Err("currents of current sources nested more than 8 deep".into());
        }
        let low = s.to_ascii_lowercase();
        let b = low.as_bytes();
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        let mut changed = false;
        while i < b.len() {
            let word = i == 0 || !((b[i - 1] as char).is_ascii_alphanumeric() || b[i - 1] == b'_');
            if word && b[i] == b'i' && low[i + 1..].trim_start().starts_with('(') {
                let open = i + 1 + (low[i + 1..].len() - low[i + 1..].trim_start().len());
                if let Some(close) = low[open..].find(')').map(|k| open + k) {
                    let name = low[open + 1..close].trim();
                    if let Some(e) = self.gexpr.get(&format!("{prefix}{name}")) {
                        out.push('(');
                        out.push_str(e);
                        out.push(')');
                        i = close + 1;
                        changed = true;
                        continue;
                    }
                }
            }
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        if changed {
            self.current_refs(&out, prefix, depth + 1)
        } else {
            Ok(out)
        }
    }

    /// A behavioural source element (bs-engine `bsrc`) of the expression `raw` between `a` and `b`.
    #[allow(clippy::too_many_arguments)]
    fn b_el(&self, out: &'static str, a: String, b: String, raw: &str, env: &HashMap<String, f64>, map: &HashMap<String, String>, prefix: &str, funcs: &HashMap<String, Func>) -> Result<El, String> {
        let mut ctl = vec![];
        let mut senses = vec![];
        let expr = self.bexpr(raw, env, map, prefix, funcs, &mut ctl, &mut senses)?;
        Ok(El::B { out, a, b, expr, ctl, senses })
    }

    /// A vendor expression in the grammar of bs-engine's `bsrc` (devices/bsrc.rs): `.func` calls written out, constant
    /// `{}` groups evaluated (numparam), the dialect's functions mapped as the converter maps them for ngspice
    /// (expr::rewrite_functions: IF, LIMIT, PWR, PWRS, TABLE, URAMP, STP, ...; PSpice `&` `|` `~` as `&&` `||` `!`),
    /// parameters and `temp` as numbers, `v(node[, node])` on the control nodes `ctl` (pin k + 2 of the part), `i(Vname)`
    /// on the V sources `senses`.
    #[allow(clippy::too_many_arguments)]
    fn bexpr(&self, raw: &str, env: &HashMap<String, f64>, map: &HashMap<String, String>, prefix: &str, funcs: &HashMap<String, Func>, ctl: &mut Vec<String>, senses: &mut Vec<String>) -> Result<String, String> {
        let t = strip_outer(raw.trim(), '\'', '\'').to_string();
        let t = strip_outer(&t, '"', '"').to_string();
        let t = self.current_refs(&t, prefix, 0)?;
        let t = inline_funcs(&t, funcs, 0)?;
        let t = braces(&t, env)?;
        let mut rules = vec![];
        let mut bad = vec![];
        let t = crate::expr::fix_booleans(&t, &mut rules);
        let t = crate::expr::rewrite_functions(&t, &mut rules, &mut bad);
        if !bad.is_empty() {
            return Err(format!("the expression uses {}", bad.join(", ")));
        }
        let num = |x: f64| -> String {
            if x < 0.0 || (x == 0.0 && x.is_sign_negative()) {
                format!("({})", spnum(x))
            } else {
                spnum(x)
            }
        };
        let c: Vec<char> = t.chars().collect();
        let mut out = String::with_capacity(t.len() + 16);
        let mut i = 0;
        while i < c.len() {
            let ch = c[i];
            if ch.is_whitespace() {
                i += 1;
                continue;
            }
            if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
                let st = i;
                while i < c.len() {
                    let x = c[i];
                    let exp_sign = (x == '+' || x == '-') && matches!(c[i - 1], 'e' | 'E') && c[st..i - 1].iter().all(|y| y.is_ascii_digit() || *y == '.');
                    if x.is_ascii_alphanumeric() || x == '.' || exp_sign {
                        i += 1;
                    } else {
                        break;
                    }
                }
                let tok: String = c[st..i].iter().collect();
                let x = expr_number(&tok).ok_or_else(|| format!("the number `{tok}`"))?;
                out.push_str(&num(x));
                continue;
            }
            if ch.is_ascii_alphabetic() || ch == '_' {
                let st = i;
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_' || c[i] == '$') {
                    i += 1;
                }
                let low: String = c[st..i].iter().collect::<String>().to_ascii_lowercase();
                let mut j = i;
                while j < c.len() && c[j].is_whitespace() {
                    j += 1;
                }
                if j < c.len() && c[j] == '(' {
                    match low.as_str() {
                        "v" | "i" => {
                            let close = c[j..].iter().position(|&x| x == ')').map(|k| j + k).ok_or("an unclosed v( or i(")?;
                            let inner: String = c[j + 1..close].iter().collect();
                            let names: Vec<String> = inner.split(',').map(|s| s.trim().to_string()).collect();
                            if low == "v" {
                                if names.is_empty() || names.len() > 2 || names[0].is_empty() {
                                    return Err(format!("v({inner}) does not read"));
                                }
                                let mut ks = vec![];
                                for n in &names {
                                    let node = self.node(n, map, prefix)?;
                                    let k = match ctl.iter().position(|x| *x == node) {
                                        Some(k) => k,
                                        None => {
                                            ctl.push(node);
                                            ctl.len() - 1
                                        }
                                    };
                                    ks.push((k + 2).to_string());
                                }
                                out.push_str(&format!("v({})", ks.join(",")));
                            } else {
                                if names.len() != 1 || names[0].is_empty() {
                                    return Err(format!("i({inner}) does not read"));
                                }
                                let v = format!("{prefix}{}", names[0].to_ascii_lowercase());
                                if !names[0].to_ascii_lowercase().starts_with(['v', 'b', 'e', 'h', 'l']) {
                                    return Err(format!("the expression reads the current of `{}`, which is not a V source", names[0]));
                                }
                                let s = match senses.iter().position(|x| *x == v) {
                                    Some(s) => s,
                                    None => {
                                        senses.push(v);
                                        senses.len() - 1
                                    }
                                };
                                out.push_str(&format!("i({s})"));
                            }
                            i = close + 1;
                            continue;
                        }
                        "vm" | "vp" | "vr" | "vi" | "vdb" | "im" | "ip" | "ir" | "ii" | "idb" => return Err(format!("the expression uses {low}() (an AC quantity)")),
                        "ddt" | "sdt" | "idt" | "delay" | "absdelay" | "idtmod" | "laplace" | "table_fcn" | "white" | "rand" | "random" | "unif" | "aunif" | "gauss" | "agauss" => return Err(format!("the expression uses {low}()")),
                        "ternary_fcn" => out.push_str("if"),
                        "exp" if self.lt => out.push_str("expl"),
                        "log" => out.push_str("ln"),
                        _ => out.push_str(&low),
                    }
                    continue;
                }
                match low.as_str() {
                    "time" => out.push_str("time"),
                    "temp" | "temper" => out.push_str(&num(env.get("temp").copied().unwrap_or(27.0))),
                    "hertz" => return Err("the expression uses hertz (the AC frequency)".into()),
                    _ => match env.get(&low) {
                        Some(x) if x.is_finite() => out.push_str(&num(*x)),
                        _ if low == "pi" => out.push_str(&spnum(std::f64::consts::PI)),
                        _ => return Err(format!("unknown parameter `{low}`")),
                    },
                }
                continue;
            }
            // PSpice / LTspice `=` as a comparison (`IF(a = b, ...)`)
            if ch == '=' {
                let prev = out.chars().last();
                if c.get(i + 1) == Some(&'=') {
                    out.push_str("==");
                    i += 2;
                } else if matches!(prev, Some('<' | '>' | '!')) {
                    out.push('=');
                    i += 1;
                } else {
                    out.push_str("==");
                    i += 1;
                }
                continue;
            }
            if matches!(ch, '[' | ']' | '{' | '}' | '\'' | '"' | ';' | '@' | '#' | '%' | '~' | '&' | '|' | '$') {
                if (ch == '&' || ch == '|') && c.get(i + 1) == Some(&ch) {
                    out.push(ch);
                    out.push(ch);
                    i += 2;
                    continue;
                }
                return Err(format!("the character `{ch}` in the expression"));
            }
            out.push(ch);
            i += 1;
        }
        bs_engine::devices::bsrc::parse(&out).map_err(|m| format!("the expression `{}` does not read ({m})", shorten(&out)))?;
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(&mut self, name: &str, map: &HashMap<String, String>, env: &HashMap<String, f64>, prefix: &str, scope: &[String], depth: usize, funcs: &HashMap<String, Func>) -> Result<(), String> {
        if depth > 8 {
            return Err("subcircuits nested more than 8 deep".into());
        }
        let sub = self.lib.subs.get(name).ok_or_else(|| format!("no .subckt {name}"))?.clone();
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            eprintln!("walk {name}: body lines={} els so far={}", sub.body.len(), self.els.len());
        }
        let mut env = env.clone();
        let mut scope = scope.to_vec();
        scope.push(name.to_string());
        // the subcircuit's own `.func`s, beside those of the scopes around it; they are read first because a `.param`
        // may call one (`h1a={min(xp(-Vth),h1)}`)
        let mut funcs = funcs.clone();
        for l in sub.body.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
            let (n, f) = parse_func(l).ok_or_else(|| format!("the `.func` card `{}` does not read", shorten(l)))?;
            funcs.insert(n, f);
        }
        let funcs = &funcs;
        param_lines(sub.body.iter().filter(|l| l.to_ascii_lowercase().starts_with(".param")), &mut env, funcs);
        for l in &sub.body {
            let toks = crate::deck::inst_tokens(l);
            let Some(first) = toks.first() else { continue };
            let c0 = first.chars().next().unwrap_or(' ').to_ascii_lowercase();
            if toks.len() < 4 || !(c0 == 'g' || c0 == 'b') {
                continue;
            }
            let rest = toks[3..].join(" ");
            let low = rest.trim().to_ascii_lowercase();
            let e = if c0 == 'b' {
                low.strip_prefix("i=").or_else(|| low.strip_prefix("i =")).map(|e| rest.trim()[rest.trim().len() - e.len()..].to_string())
            } else if low.starts_with("value") || low.starts_with('{') {
                Some(rest.trim().trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim_start_matches('=').trim().to_string())
            } else {
                None
            };
            if let Some(e) = e.filter(|e| !e.is_empty()) {
                self.gexpr.insert(format!("{prefix}{}", first.to_ascii_lowercase()), e);
            }
        }
        let branches = sensed_branches(&sub.body);
        for l in &sub.body {
            let mut toks = crate::deck::inst_tokens(l);
            if toks.first().is_some_and(|t| t.starts_with(['e', 'E', 'g', 'G', 's', 'S', 't', 'T'])) {
                split_node_pairs(&mut toks);
            }
            if toks.len() > 3 && branches.contains(&toks[0].to_ascii_lowercase()) {
                // the current of a B (V=), E, H or L that an expression or an F / H reads is that of a 0 V source in
                // series with it (ngspice 47: the same to the last digit)
                let name = format!("{prefix}{}", toks[0].to_ascii_lowercase());
                let a = self.node(&toks[1], map, prefix)?;
                toks[1] = format!("{}.sense", toks[0]);
                let b = self.node(&toks[1], map, prefix)?;
                self.els.push(El::V { name, a, b, v: 0.0 });
            }
            let Some(first) = toks.first() else { continue };
            // the `)` that closes a .model card, on a line of its own (ngspice reads it as an empty line)
            if first.starts_with(')') {
                continue;
            }
            if first.starts_with('.') {
                let d = first.to_ascii_lowercase();
                if d == ".ic" {
                    for (n, v) in ic_values(l) {
                        let x = eval(&v, &env).map_err(|_| format!("the initial value `{v}` of `{}`", shorten(l)))?;
                        self.ics.push((self.node(&n, map, prefix)?, x));
                    }
                    continue;
                }
                if matches!(d.as_str(), ".param" | ".nodeset" | ".options" | ".option" | ".temp" | ".end" | ".func" | ".title") {
                    continue;
                }
                return Err(format!("the `{d}` card inside the subcircuit"));
            }
            let letter = first.chars().next().unwrap().to_ascii_lowercase();
            let need = |n: usize| -> Result<(), String> { if toks.len() < n { Err(format!("a short card `{l}`")) } else { Ok(()) } };
            match letter {
                'd' => {
                    need(4)?;
                    let (a, k) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let (mut vals, kv) = split_inst(&toks[3..]);
                    // OFF only sets the first guess of the operating point
                    vals.retain(|v| !v.eq_ignore_ascii_case("off"));
                    let model = vals.first().ok_or("a diode without a model")?.to_ascii_lowercase();
                    let mut inst: Vec<(String, f64)> = vec![];
                    if let Some(a) = vals.get(1) {
                        inst.push(("area".into(), eval(a, &env).map_err(|_| format!("diode area `{a}`"))?));
                    }
                    if let Some(v) = vals.get(2) {
                        return Err(format!("diode instance value `{v}`"));
                    }
                    for (key, v) in kv {
                        let x = eval(&v, &env).map_err(|_| format!("diode {key}={v}"))?;
                        match key.as_str() {
                            "area" => inst.push(("area".into(), x)),
                            "pj" | "perim" => inst.push(("pj".into(), x)),
                            "m" => inst.push(("mult".into(), x)),
                            "temp" => inst.push(("temp".into(), x)),
                            "dtemp" => inst.push(("dtemp".into(), x)),
                            "ic" => {}
                            _ => return Err(format!("diode instance parameter `{key}`")),
                        }
                    }
                    self.els.push(El::D { a, k, model, inst, scope: scope.clone(), env: env.clone() });
                }
                'r' | 'c' | 'l' => {
                    need(4)?;
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    // a value written with the subcircuit's `.func`s (`rs 401 403 {rsm()}`)
                    let vals: Result<Vec<String>, String> = toks[3..].iter().map(|t| if t.contains('(') { inline_funcs(t, funcs, 0) } else { Ok(t.clone()) }).collect();
                    let vals = vals?;
                    // a capacitor given by its charge, `C a b Q=law` (EPC's GaN transistors): the law as the voltage on 1 nF, whose
                    // current is the charge's rate of change, sensed and driven through the pins
                    let law = vals.join(" ");
                    if let Some(q) = (letter == 'c').then(|| law.trim_start()).and_then(|l| l.strip_prefix(['q', 'Q'])).and_then(|l| l.trim_start().strip_prefix('=')) {
                        let name = format!("{prefix}{}", toks[0].to_ascii_lowercase());
                        let (x, y, gnd) = (format!("{name}.q"), format!("{name}.i"), GND_NODE.to_string());
                        let q = strip_outer(q.trim(), '{', '}');
                        let el = self.b_el("v", x.clone(), gnd.clone(), &format!("1e9*({q})"), &env, map, prefix, funcs)?;
                        self.els.push(el);
                        self.els.push(El::C { a: x, b: y.clone(), c: 1e-9, ic: None });
                        self.els.push(El::V { name: name.clone(), a: y, b: gnd, v: 0.0 });
                        self.els.push(El::Cc { ty: "cccs", a, b, vname: name, poly: vec![0.0, 1.0] });
                        continue;
                    }
                    let x = match self.rcl(letter, &vals, &env, &scope) {
                        Ok(x) => x,
                        // a resistor whose value reads the circuit (a thermistor on its temperature pin, a supply current):
                        // ngspice's current is v / R(v), the same source here
                        Err(e) => {
                            let law = match &vals[..] {
                                [one] if letter == 'r' && reads_circuit(one) => one.strip_prefix("r=").or_else(|| one.strip_prefix("R=")).unwrap_or(one),
                                _ => return Err(e),
                            };
                            let el = self.b_el("i", a, b, &format!("v({},{})/({})", toks[1], toks[2], law.trim_matches(|c| c == '{' || c == '}')), &env, map, prefix, funcs)?;
                            self.els.push(el);
                            continue;
                        }
                    };
                    let ic = match split_inst(&toks[3..]).1.iter().find(|(k, _)| k == "ic") {
                        Some((_, v)) => Some(eval(v, &env).map_err(|_| format!("the initial value `{v}` of `{}`", shorten(l)))?),
                        None => None,
                    };
                    self.els.push(match letter {
                        'r' => El::R { a, b, r: x },
                        'c' => El::C { a, b, c: x, ic },
                        _ => El::L { name: format!("{prefix}{}", toks[0].to_ascii_lowercase()), a, b, l: x, ic },
                    });
                }
                'i' => {
                    need(4)?;
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let rest: Vec<String> = toks[3..].iter().filter(|t| !t.eq_ignore_ascii_case("dc")).map(|t| t.strip_prefix("dc=").or_else(|| t.strip_prefix("DC=")).unwrap_or(t).to_string()).collect();
                    // `dc 8e-005 ac 0 0` (AD8418): an AC magnitude of 0 adds nothing
                    let rest: Vec<String> = match rest.iter().position(|t| t.eq_ignore_ascii_case("ac")) {
                        Some(k) if k >= 1 && rest.len() <= k + 3 && rest.get(k + 1).and_then(|t| eval(t, &env).ok()) == Some(0.0) => rest[..k].to_vec(),
                        _ => rest,
                    };
                    if rest.len() != 1 {
                        return Err(format!("a current source that is not DC `{}`", shorten(l)));
                    }
                    let i = eval(&rest[0], &env).map_err(|_| format!("current source value `{}`", rest[0]))?;
                    self.els.push(El::I { a, b, i });
                }
                'v' => {
                    need(3)?;
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let rest: Vec<String> = toks[3..].to_vec();
                    let name = format!("{prefix}{}", toks[0].to_ascii_lowercase());
                    let low = rest.join(" ").to_ascii_lowercase();
                    if ["pulse", "sin", "pwl", "exp", "sffm", "am"].iter().any(|k| low.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == *k)) {
                        let (ty, p, _) = wave(&rest, &env).map_err(|m| format!("a time-varying source `{}` ({m})", shorten(l)))?;
                        self.els.push(El::Wave { name, a, b, ty, p });
                        continue;
                    }
                    let mut v = 0.0;
                    let mut k = 0;
                    while k < rest.len() {
                        let t = rest[k].to_ascii_lowercase();
                        if t == "dc" {
                            k += 1;
                            continue;
                        }
                        if t == "ac" {
                            // AC magnitude (and phase) for an AC analysis source: not a bias
                            k += 3;
                            continue;
                        }
                        if t.starts_with("ac=") {
                            // `AC=0` / `AC=1`: an AC analysis source, not a bias
                            k += 1;
                            continue;
                        }
                        // PSpice's `DC(0.18)` (one token) and `DC (0.18)` (two)
                        if t.starts_with("dc(") && t.ends_with(')') {
                            let txt = rest[k][3..rest[k].len() - 1].to_string();
                            v = eval(&txt, &env).map_err(|_| format!("source value `{txt}`"))?;
                            k += 1;
                            continue;
                        }
                        if t == "dc" && rest.get(k + 1).is_some_and(|x| x.starts_with('(') && x.ends_with(')')) {
                            k += 1;
                            let txt = rest[k][1..rest[k].len() - 1].to_string();
                            v = eval(&txt, &env).map_err(|_| format!("source value `{txt}`"))?;
                            k += 1;
                            continue;
                        }
                        if t.contains('(') && !t.starts_with('{') {
                            return Err(format!("a time-varying source `{l}`"));
                        }
                        v = eval(rest[k].trim_start_matches("dc=").trim_start_matches("DC="), &env).map_err(|_| format!("source value `{}`", rest[k]))?;
                        k += 1;
                    }
                    self.els.push(El::V { name, a, b, v });
                }
                'e' | 'g' => {
                    need(4)?;
                    let ty = if letter == 'e' { "vcvs" } else { "vccs" };
                    let out = if letter == 'e' { "v" } else { "i" };
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let rest = &toks[3..];
                    let r0 = rest[0].to_ascii_lowercase();
                    if r0 == "value" || r0.starts_with("value=") || r0.starts_with('{') {
                        let txt = if r0 == "value" { rest.get(1..).map(|x| x.join(" ")).unwrap_or_default() } else { rest.join(" ") };
                        let txt = txt.trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim_start_matches('=').trim().to_string();
                        let txt = if txt.is_empty() { rest.get(1..).map(|x| x.join(" ")).unwrap_or_default().trim_start_matches('=').trim().to_string() } else { txt };
                        match self.poly_expr(&txt, &env, map, prefix) {
                            Ok((c, d, poly)) => self.els.push(El::Ctl { ty, a, b, c, d, poly }),
                            Err(m) => {
                                let el = self.b_el(out, a, b, &txt, &env, map, prefix, funcs).map_err(|m2| format!("{m}; as a behavioural source: {m2}"))?;
                                self.els.push(el);
                            }
                        }
                        continue;
                    }
                    if r0.starts_with("table") {
                        // TABLE {expr} [=] (x1, y1) (x2, y2) ... : PSpice holds the end values (expr::table_expr)
                        let txt = rest.join(" ");
                        let after = txt.trim_start()[5..].trim_start();
                        let (x, pts) = table_parts(after).ok_or_else(|| format!("the TABLE of `{}` does not read", shorten(l)))?;
                        let e = format!("table({x}, {})", pts.join(", "));
                        let el = self.b_el(out, a, b, &e, &env, map, prefix, funcs)?;
                        self.els.push(el);
                        continue;
                    }
                    if ["laplace", "freq", "chebyshev"].iter().any(|k| r0.starts_with(k)) {
                        return Err(format!("the {} source `{}`", r0.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_ascii_uppercase(), shorten(l)));
                    }
                    // Micro-Cap's `E out+ out- (c+,c-) gain`, `POLY(n) (a,b) (c,d) ...` and bare polynomial
                    // `E out+ out- c+ c- c0 c1 ...` (ngspice reads all three): parenthesised groups split into tokens
                    let norm = paren_tokens(rest);
                    let r0 = norm[0].to_ascii_lowercase();
                    let (c, d, poly) = if r0.starts_with("poly") {
                        let n = poly_dim(&norm).ok_or_else(|| format!("the POLY of `{}` does not read", shorten(l)))?;
                        let k0 = if r0.starts_with("poly(") { 1 } else { 2 };
                        if n > 1 {
                            // a polynomial of n control voltages: a behavioural source of the monomials (ngspice's order)
                            let ns = norm.get(k0..k0 + 2 * n).ok_or("POLY without its control nodes")?;
                            let vars: Vec<String> = (0..n).map(|j| format!("v({},{})", ns[2 * j], ns[2 * j + 1])).collect();
                            let co: Result<Vec<f64>, String> = norm[k0 + 2 * n..].iter().map(|t| eval(t, &env).map_err(|_| format!("POLY coefficient `{t}`"))).collect();
                            let e = poly_text_of(&vars, &co?);
                            let el = self.b_el(out, a, b, &e, &env, map, prefix, funcs)?;
                            self.els.push(el);
                            continue;
                        }
                        let nn = norm.get(k0..k0 + 2).ok_or("POLY(1) without control nodes")?;
                        let (c, d) = (self.node(&nn[0], map, prefix)?, self.node(&nn[1], map, prefix)?);
                        let co: Result<Vec<f64>, String> = norm[k0 + 2..].iter().map(|t| eval(t, &env).map_err(|_| format!("POLY coefficient `{t}`"))).collect();
                        (c, d, co?)
                    } else if norm.len() >= 4 {
                        // a polynomial of one control voltage with the POLY keyword left out: c+ c- c0 c1 ...
                        let (c, d) = (self.node(&norm[0], map, prefix)?, self.node(&norm[1], map, prefix)?);
                        let co: Result<Vec<f64>, String> = norm[2..].iter().map(|t| eval(t, &env).map_err(|_| format!("POLY coefficient `{t}`"))).collect();
                        (c, d, co?)
                    } else if norm.len() == 3 {
                        let (c, d) = (self.node(&norm[0], map, prefix)?, self.node(&norm[1], map, prefix)?);
                        let g = eval(&norm[2], &env).map_err(|_| format!("gain `{}`", norm[2]))?;
                        (c, d, vec![0.0, g])
                    } else {
                        return Err(format!("the controlled source `{}`", shorten(l)));
                    };
                    self.els.push(El::Ctl { ty, a, b, c, d, poly });
                }
                'f' | 'h' => {
                    // F / H n+ n- Vname gain, or POLY(n) V1 .. Vn p0 p1 ...
                    split_node_pairs(&mut toks);
                    if toks.len() < 5 {
                        return Err(format!("a short card `{l}`"));
                    }
                    let ty = if letter == 'f' { "cccs" } else { "ccvs" };
                    let out = if letter == 'f' { "i" } else { "v" };
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let rest = &toks[3..];
                    // Micro-Cap writes a POLY's coefficients as one group: `F 4 11 POLY(2) VS1 VS2 (0,6.0756E-5,6.0756E-5)`
                    let norm = paren_tokens(rest);
                    let r0 = norm[0].to_ascii_lowercase();
                    let (vname, poly) = if r0.starts_with("poly") {
                        let n = poly_dim(&norm).ok_or_else(|| format!("the POLY of `{}` does not read", shorten(l)))?;
                        let k0 = if r0.starts_with("poly(") { 1 } else { 2 };
                        if n > 1 {
                            let vs = norm.get(k0..k0 + n).ok_or("POLY without its sources")?;
                            let vars: Vec<String> = vs.iter().map(|v| format!("i({v})")).collect();
                            let co: Result<Vec<f64>, String> = norm[k0 + n..].iter().map(|t| eval(t, &env).map_err(|_| format!("POLY coefficient `{t}`"))).collect();
                            let e = poly_text_of(&vars, &co?);
                            let el = self.b_el(out, a, b, &e, &env, map, prefix, funcs)?;
                            self.els.push(el);
                            continue;
                        }
                        let v = norm.get(k0).ok_or("POLY(1) without its source")?;
                        let co: Result<Vec<f64>, String> = norm[k0 + 1..].iter().map(|t| eval(t, &env).map_err(|_| format!("POLY coefficient `{t}`"))).collect();
                        (v.clone(), co?)
                    } else if norm.len() == 2 {
                        (norm[0].clone(), vec![0.0, eval(&norm[1], &env).map_err(|_| format!("gain `{}`", norm[1]))?])
                    } else {
                        return Err(format!("the controlled source `{}`", shorten(l)));
                    };
                    self.els.push(El::Cc { ty, a, b, vname: format!("{prefix}{}", vname.to_ascii_lowercase()), poly });
                }
                'b' => {
                    // B n+ n- I={expr} or V={expr}: a polynomial of one control voltage is a vccs / vcvs, anything else a bsrc
                    need(4)?;
                    let (a, b) = (self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?);
                    let rest = toks[3..].join(" ");
                    let low = rest.trim().to_ascii_lowercase();
                    let strip = |p: &str| low.strip_prefix(p).map(|e| rest.trim()[rest.trim().len() - e.len()..].to_string());
                    let (ty, out, expr) = if let Some(e) = strip("i=").or_else(|| strip("i =")) {
                        ("vccs", "i", e)
                    } else if let Some(e) = strip("v=").or_else(|| strip("v =")) {
                        ("vcvs", "v", e)
                    } else {
                        return Err(format!("the element `{}` (a B card without I= or V=)", shorten(l)));
                    };
                    // tc1= / tc2= / dtemp= after the expression (LTspice): not translated
                    match self.poly_expr(&expr, &env, map, prefix) {
                        Ok((c, d, poly)) => self.els.push(El::Ctl { ty, a, b, c, d, poly }),
                        Err(m) => {
                            let el = self.b_el(out, a, b, &expr, &env, map, prefix, funcs).map_err(|m2| format!("the element `{}` ({m}; as a behavioural source: {m2})", shorten(l)))?;
                            self.els.push(el);
                        }
                    }
                }
                'q' | 'j' => {
                    // Q c b e [s] model [area], J d g s model [area]
                    let nn = 3;
                    need(nn + 2)?;
                    let mut nodes: Vec<String> = vec![];
                    for t in &toks[1..=nn] {
                        nodes.push(self.node(t, map, prefix)?);
                    }
                    let (mut vals, kv) = split_inst(&toks[nn + 1..]);
                    vals.retain(|v| !v.eq_ignore_ascii_case("off"));
                    let (mut no_r, mut own_sub) = (None, false);
                    // a fourth node (the BJT substrate) when the next token is not a .model of the scope: its junction
                    // becomes a diode of its own when the card gives it a current or a charge
                    if letter == 'q' && vals.len() >= 2 && self.model_card(&vals[0].to_ascii_lowercase(), &scope).is_none() {
                        // (`[s]` in PSpice and LTspice)
                        let sub = self.node(vals.remove(0).trim_matches(['[', ']']), map, prefix)?;
                        let m = vals.first().ok_or("a transistor without a model")?.to_ascii_lowercase();
                        let (mtype, params) = self.model_params(&m, &scope, 0)?;
                        if let Some(p) = params.iter().find(|p| matches!(p.key.as_str(), "isub" | "rsub")) {
                            return Err(format!("`{}` has a substrate node and the model's {} parameter", shorten(l), p.key.to_ascii_uppercase()));
                        }
                        let kv = split_inst(&toks[nn + 1..]).1;
                        let area = match vals.get(1).or_else(|| kv.iter().find(|(k, _)| k == "area").map(|(_, v)| v)) {
                            Some(a) => eval(a, &env).map_err(|_| format!("transistor area `{a}`"))?,
                            None => 1.0,
                        };
                        let mult = kv.iter().find(|(k, _)| k == "m").and_then(|(_, v)| eval(v, &env).ok()).unwrap_or(1.0);
                        if let Some((p, lateral, r)) = substrate(&params, &env, mtype == "NPN", area * mult).map_err(|e| format!("transistor model {m}: {e}"))? {
                            let k = lateral as usize;
                            let mut at = nodes[k].clone();
                            if r > 0.0 && lateral && changes(&params, &env)? {
                                // a base resistance that falls with the current stays in the transistor: the junction, which carries a charge only,
                                // goes on the base behind a resistance of its own (OPA660: 14 GHz with it, 100 MHz is the highest compared)
                                at = format!("{prefix}{}.in", toks[0].to_ascii_lowercase());
                                self.els.push(El::R { a: nodes[k].clone(), b: at.clone(), r });
                            } else if r > 0.0 {
                                let inner = format!("{prefix}{}.in", toks[0].to_ascii_lowercase());
                                self.els.push(El::R { a: nodes[k].clone(), b: inner.clone(), r });
                                at = inner.clone();
                                nodes[k] = inner;
                                no_r = Some(if lateral { "rb" } else { "rc" });
                            }
                            self.els.push(El::Unit { ty: "diode", variant: None, p, nodes: vec![sub, at] });
                            own_sub = true;
                        }
                    }
                    let model = vals.first().ok_or("a transistor without a model")?.to_ascii_lowercase();
                    let mut inst: Vec<(String, f64)> = vec![];
                    if let Some(a) = vals.get(1) {
                        inst.push(("area".into(), eval(a, &env).map_err(|_| format!("transistor area `{a}`"))?));
                    }
                    for (key, v) in kv {
                        let x = eval(&v, &env).map_err(|_| format!("transistor {key}={v}"))?;
                        match key.as_str() {
                            "area" => inst.push(("area".into(), x)),
                            "m" => inst.push(("mult".into(), x)),
                            "temp" => inst.push(("temp".into(), x)),
                            "ic" => {}
                            _ => return Err(format!("transistor instance parameter `{key}`")),
                        }
                    }
                    // the resistance that became a part of its own, before the substrate junction
                    inst.extend(no_r.map(|k| (k.to_string(), 0.0)));
                    // and its substrate junction: left on the card as well, it would run a second time, from the circuit ground
                    if own_sub {
                        inst.extend([("cjs".to_string(), 0.0), ("iss".to_string(), 0.0)]);
                    }
                    // the collector's epitaxial region of a card with RCO, between RC and the inner collector
                    if letter == 'q' {
                        let (mtype, params) = self.model_params(&model, &scope, 0)?;
                        let of = |k: &str| inst.iter().rfind(|(n, _)| n == k).map(|x| x.1);
                        let split = no_r == Some("rc");
                        if let Some(q) = epi_region(&params, &env, mtype == "NPN", of("area").unwrap_or(1.0) * of("mult").unwrap_or(1.0), split) {
                            let name = format!("{prefix}{}", toks[0].to_ascii_lowercase());
                            for (k, r, end) in [(1, q.rb, "bi"), (0, q.rc, "cx")] {
                                if r > 0.0 {
                                    let inner = format!("{name}.{end}");
                                    self.els.push(El::R { a: nodes[k].clone(), b: inner.clone(), r });
                                    nodes[k] = inner;
                                }
                            }
                            let ci = format!("{name}.ci");
                            let p = Map::from_iter([("out".to_string(), json!("i")), ("expr".to_string(), json!(q.expr)), ("ns".to_string(), json!(0))]);
                            self.els.push(El::Unit { ty: "bsrc", variant: None, p, nodes: vec![nodes[0].clone(), ci.clone(), nodes[1].clone()] });
                            nodes[0] = ci;
                            inst.extend(["rb", "rc", "rco"].map(|k| (k.to_string(), 0.0)));
                        }
                    }
                    self.els.push(El::Semi { nodes, model, inst, scope: scope.clone(), env: env.clone() });
                }
                'm' => {
                    // M d g s b model [W= L= AD= AS= PD= PS= NRD= NRS= M= TEMP= DTEMP=]: a MOSFET on its `.model` card,
                    // mapped through map_model when the card maps to a live MOSFET (NMOS/PMOS levels 1-3, VDMOS); a
                    // 3-node card (`M d g s model`) ties the bulk to the source
                    need(5)?;
                    let three = self.model_card(&toks[4].to_ascii_lowercase(), &scope).is_some() && toks.iter().skip(5).all(|t| t.contains('=') || t.eq_ignore_ascii_case("off"));
                    let (node_toks, rest): (Vec<String>, &[String]) = if three {
                        (vec![toks[1].clone(), toks[2].clone(), toks[3].clone(), toks[3].clone()], &toks[4..])
                    } else {
                        need(6)?;
                        (toks[1..=4].to_vec(), &toks[5..])
                    };
                    let nodes: Vec<String> = node_toks.iter().map(|t| self.node(t, map, prefix)).collect::<Result<Vec<_>, _>>()?;
                    let (mut vals, kv) = split_inst(rest);
                    vals.retain(|v| !v.eq_ignore_ascii_case("off"));
                    let model = vals.first().ok_or("a MOSFET without a model")?.to_ascii_lowercase();
                    if vals.len() > 1 {
                        return Err(format!("MOSFET model `{model}` with an extra value `{}`", vals[1]));
                    }
                    let mut inst: Vec<(String, f64)> = vec![];
                    for (key, v) in kv {
                        let x = eval(&v, &env).map_err(|_| format!("MOSFET {key}={v}"))?;
                        match key.as_str() {
                            "w" | "l" | "ad" | "as" | "pd" | "ps" | "nrd" | "nrs" | "temp" | "dtemp" => inst.push((key, x)),
                            "m" | "mult" => inst.push(("mult".into(), x)),
                            "ic" => {}
                            _ => return Err(format!("MOSFET instance parameter `{key}`")),
                        }
                    }
                    self.els.push(El::Mos { nodes, model, inst, scope: scope.clone(), env: env.clone() });
                }
                's' => {
                    // S n+ n- nc+ nc- model: ngspice's SW, without hysteresis (VH = 0) a pure function of v(nc+, nc-)
                    need(6)?;
                    let n: Result<Vec<String>, String> = toks[1..5].iter().map(|t| self.node(t, map, prefix)).collect();
                    let n = n?;
                    let mname = toks[5].to_ascii_lowercase();
                    let (mtype, params) = self.model_params(&mname, &scope, 0)?;
                    if mtype != "SW" && mtype != "VSWITCH" {
                        return Err(format!("switch model {mname} of type {mtype}"));
                    }
                    let nums = crate::map::numeric(&params, &env).map_err(|k| format!("switch model {mname}: {k} is not a constant"))?;
                    if mtype == "VSWITCH" {
                        // PSpice's VSWITCH: R moves from ROFF to RON log-cubically between VOFF and VON, which is
                        // bs-engine's vswitch (passive.rs: log g on a smoothstep); defaults of the PSpice reference
                        let g = |k: &str, d: f64| nums.get(k).copied().unwrap_or(d);
                        let p = Map::from_iter([("ron".to_string(), json!(g("ron", 1.0))), ("roff".to_string(), json!(g("roff", 1e6))), ("von".to_string(), json!(g("von", 1.0))), ("voff".to_string(), json!(g("voff", 0.0)))]);
                        if !(g("ron", 1.0) > 0.0 && g("roff", 1e6) > 0.0) || g("von", 1.0) == g("voff", 0.0) {
                            return Err(format!("switch model {mname}: RON / ROFF / VON = VOFF"));
                        }
                        self.els.push(El::Unit { ty: "vswitch", variant: None, p, nodes: n.clone() });
                        continue;
                    }
                    let (vt, vh) = (nums.get("vt").copied().unwrap_or(0.0), nums.get("vh").copied().unwrap_or(0.0));
                    let (ron, roff) = (nums.get("ron").copied().unwrap_or(1.0), nums.get("roff").copied().unwrap_or(1e12));
                    if !(ron > 0.0 && roff > 0.0) {
                        return Err(format!("switch model {mname}: RON / ROFF"));
                    }
                    if vh < 0.0 {
                        // ngspice turns such a switch on at VT - |VH| and off at VT + |VH| by the direction it moves in
                        return Err(format!("switch model {mname} has a negative hysteresis (VH = {vh})"));
                    }
                    if vh > 0.0 {
                        // on above VT + VH, off below VT - VH, its state kept between them (measured on ngspice 47)
                        let on = toks[6..].iter().any(|t| t.eq_ignore_ascii_case("on"));
                        let p = Map::from_iter([("ron", ron), ("roff", roff), ("von", vt + vh), ("voff", vt - vh), ("hold", 1.0), ("ic", on as u8 as f64)].map(|(k, v)| (k.to_string(), json!(v))));
                        self.els.push(El::Unit { ty: "vswitch", variant: None, p, nodes: n });
                        continue;
                    }
                    let e = format!("v({},{})/((v({},{}) > {}) ? {} : {})", toks[1], toks[2], toks[3], toks[4], spnum(vt), spnum(ron), spnum(roff));
                    let _ = n;
                    let el = self.b_el("i", self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?, &e, &env, map, prefix, funcs)?;
                    self.els.push(el);
                }
                'w' => {
                    // W n+ n- Vname model: the switch on a current; it is the S switch on 1 kOhm times that current (measured on
                    // ngspice 47: on above IT + IH, off below IT - IH)
                    need(5)?;
                    let mname = toks[4].to_ascii_lowercase();
                    let (mtype, params) = self.model_params(&mname, &scope, 0)?;
                    if mtype != "CSW" {
                        return Err(format!("switch model {mname} of type {mtype}"));
                    }
                    let nums = crate::map::numeric(&params, &env).map_err(|k| format!("switch model {mname}: {k} is not a constant"))?;
                    let g = |k: &str, d: f64| nums.get(k).copied().unwrap_or(d);
                    let (it, ih, ron, roff) = (g("it", 0.0), g("ih", 0.0), g("ron", 1.0), g("roff", 1e12));
                    if !(ron > 0.0 && roff > 0.0) || ih < 0.0 {
                        return Err(format!("switch model {mname}: RON / ROFF / IH"));
                    }
                    if ih == 0.0 {
                        let e = format!("v({},{})/((i({}) > {}) ? {} : {})", toks[1], toks[2], toks[3], spnum(it), spnum(ron), spnum(roff));
                        let el = self.b_el("i", self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?, &e, &env, map, prefix, funcs)?;
                        self.els.push(el);
                        continue;
                    }
                    let level = format!("{prefix}{}.current", toks[0].to_ascii_lowercase());
                    let vname = format!("{prefix}{}", toks[3].to_ascii_lowercase());
                    self.els.push(El::Cc { ty: "ccvs", a: level.clone(), b: GND_NODE.to_string(), vname, poly: vec![0.0, 1e3] });
                    let on = toks[5..].iter().any(|t| t.eq_ignore_ascii_case("on"));
                    let p = Map::from_iter([("ron", ron), ("roff", roff), ("von", 1e3 * (it + ih)), ("voff", 1e3 * (it - ih)), ("hold", 1.0), ("ic", on as u8 as f64)].map(|(k, v)| (k.to_string(), json!(v))));
                    let n = vec![self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?, level, GND_NODE.to_string()];
                    self.els.push(El::Unit { ty: "vswitch", variant: None, p, nodes: n });
                }
                'k' => {
                    // K L1 L2 [L3 ...] k: the inductors it names become one ind_matrix part
                    need(4)?;
                    let v = toks.last().map(|t| t.split_once('=').map_or(t.as_str(), |x| x.1)).unwrap_or("");
                    let k = eval(v, &env).map_err(|_| format!("the coupling `{v}` is not a constant"))?;
                    if !(k.abs() <= 1.0) {
                        return Err(format!("a coupling of {k}"));
                    }
                    let of = toks[1..toks.len() - 1].iter().map(|t| format!("{prefix}{}", t.to_ascii_lowercase())).collect();
                    self.els.push(El::K { of, k });
                }
                't' => {
                    // T a+ a- b+ b- Z0= TD=: the lossless line (bs-engine tline, its references not tied: rref 0)
                    need(5)?;
                    let n: Result<Vec<String>, String> = toks[1..5].iter().map(|t| self.node(t, map, prefix)).collect();
                    let (vals, kv) = split_inst(&toks[5..]);
                    if !vals.is_empty() {
                        return Err(format!("the line `{}` carries values without keys", shorten(l)));
                    }
                    let mut z0 = None;
                    let mut td = None;
                    for (k, v) in kv {
                        let x = eval(&v, &env).map_err(|_| format!("line {k}={v}"))?;
                        match k.as_str() {
                            "z0" | "zo" => z0 = Some(x),
                            "td" => td = Some(x),
                            _ => return Err(format!("the line parameter `{k}` (a line given by F / NL)")),
                        }
                    }
                    let (Some(z0), Some(td)) = (z0, td) else { return Err(format!("the line `{}` without Z0 and TD", shorten(l))) };
                    if !(z0 > 0.0 && td > 0.0) {
                        return Err(format!("the line `{}`: Z0 / TD", shorten(l)));
                    }
                    self.els.push(El::Unit { ty: "tline", variant: None, p: Map::from_iter([("z0".to_string(), json!(z0)), ("td".to_string(), json!(td)), ("rref".to_string(), json!(0.0))]), nodes: n? });
                }
                'o' => {
                    // O a+ a- b+ b- model: a line with series resistance (LTRA) as lossless lines with the resistance between them. The
                    // sections are short against the loss: 2 % of it each, where the lumps and the line agree within 1e-4
                    need(6)?;
                    let n: Result<Vec<String>, String> = toks[1..5].iter().map(|t| self.node(t, map, prefix)).collect();
                    let n = n?;
                    let (ty, params) = self.model_params(&toks[5].to_ascii_lowercase(), &scope, 0)?;
                    let p = crate::map::numeric(&params, &env).map_err(|k| format!("line model {}: {k} is not a constant", toks[5]))?;
                    let f = |k: &str| p.get(k).copied().unwrap_or(0.0);
                    let (r, l0, g, c, len) = (f("r"), f("l"), f("g"), f("c"), p.get("len").copied().unwrap_or(1.0));
                    if ty != "LTRA" || g != 0.0 || !(l0 > 0.0 && c > 0.0 && len > 0.0 && r >= 0.0) {
                        return Err(format!("the line `{}` (R {r}, L {l0}, G {g}, C {c})", shorten(l)));
                    }
                    let (z0, td, r) = ((l0 / c).sqrt(), len * (l0 * c).sqrt(), r * len);
                    let k = (r / (2.0 * z0) / 0.02).ceil().clamp(1.0, 64.0) as usize;
                    let at = |i: usize, side: &str| format!("{prefix}{}#{side}{i}", toks[0].to_ascii_lowercase());
                    for i in 0..k {
                        let near = if r == 0.0 { n[0].clone() } else { at(i, "a") };
                        let far = if r == 0.0 { n[2].clone() } else { at(i, "b") };
                        if r > 0.0 {
                            let from = if i == 0 { n[0].clone() } else { at(i - 1, "b") };
                            self.els.push(El::R { a: from, b: near.clone(), r: if i == 0 { r / (2 * k) as f64 } else { r / k as f64 } });
                        }
                        let back = if i + 1 == k { n[3].clone() } else { n[1].clone() };
                        let line = [("z0", z0), ("td", td / k as f64), ("rref", 0.0)].map(|(a, b)| (a.to_string(), json!(b)));
                        self.els.push(El::Unit { ty: "tline", variant: None, p: Map::from_iter(line), nodes: vec![near, n[1].clone(), far.clone(), back] });
                        if r > 0.0 && i + 1 == k {
                            self.els.push(El::R { a: far, b: n[2].clone(), r: r / (2 * k) as f64 });
                        }
                    }
                }
                'x' => {
                    // X name nodes... subname [params: k=v ...]
                    let mut args: Vec<String> = vec![];
                    let mut kv: Vec<(String, String)> = vec![];
                    let mut in_params = false;
                    for t in &toks[1..] {
                        // `PARAMS:sur=7.2` without a space (IPS1011R)
                        let t = match t.get(..7).filter(|p| p.eq_ignore_ascii_case("params:")) {
                            Some(_) => {
                                in_params = true;
                                &t[7..]
                            }
                            None => t.as_str(),
                        };
                        if t.is_empty() {
                            continue;
                        }
                        // a PSpice / SIMetrix instance parameter group `{RES=100}` (it may come before `PARAMS:`): a
                        // group of assignments, not the subcircuit name
                        if let Some(g) = x_param_group(t) {
                            kv.extend(g);
                            continue;
                        }
                        match t.split_once('=') {
                            Some((k, v)) if !t.starts_with('{') => kv.push((k.trim().to_ascii_lowercase(), v.trim().to_string())),
                            _ if !in_params => args.push(t.to_string()),
                            _ => {}
                        }
                    }
                    let subname = args.pop().ok_or("an X card without a subcircuit")?.to_ascii_lowercase();
                    let child = self.lib.subs.get(&subname).ok_or_else(|| format!("no .subckt {subname} for `{}`", shorten(l)))?;
                    if child.pins.len() != args.len() {
                        return Err(format!("`{}` has {} nodes for the {} pins of {subname}", shorten(l), args.len(), child.pins.len()));
                    }
                    let iname = toks[0].to_ascii_lowercase();
                    let mut cmap: HashMap<String, String> = HashMap::new();
                    for (p, n) in child.pins.iter().zip(&args) {
                        cmap.insert(p.to_ascii_lowercase(), self.node(n, map, prefix)?);
                    }
                    // the child's parameters: its defaults, overridden by the instance's. The defaults are evaluated in
                    // the caller's scope as well as the deck's globals: a nested subcircuit's default may name a
                    // `.param` of the subcircuit that instantiates it (COMP_HYS `PARAMS: V_R = {V_RAIL}` with
                    // `.PARAM v_rail=1` in the parent)
                    let mut cenv = self.global_env();
                    cenv.extend(env.iter().map(|(k, v)| (k.clone(), *v)));
                    let mut given: HashSet<String> = HashSet::new();
                    for (k, v) in kv {
                        let x = eval_f(&v, &env, funcs).map_err(|_| format!("instance parameter {k}={v}"))?;
                        given.insert(k.clone());
                        cenv.insert(k, x);
                    }
                    // a default that names another parameter of the header takes that one's value on this instance, in either
                    // order (74LVC1G06 `vcc3={vcc2} vcc2=1`; measured on ngspice 47)
                    for _ in 0..4 {
                        let mut moved = false;
                        for p in child.params.iter().filter(|p| !given.contains(&p.key)) {
                            if let Some(x) = p.value.as_ref().and_then(|v| eval_f(v, &cenv, funcs).ok()) {
                                moved |= cenv.insert(p.key.clone(), x) != Some(x);
                            }
                        }
                        if !moved {
                            break;
                        }
                    }
                    let cp = format!("{prefix}{iname}.");
                    self.walk(&subname, &cmap, &cenv, &cp, &scope, depth + 1, funcs)?;
                }
                // the converter's ideal diode: `A name %gd(a k) model` on an XSPICE sidiode card, the same diode a `D` card
                // with Ron / Vfwd / Vrev gives in the vendor's own text
                'a' if self.sidiode_ports(&toks, &scope).is_some() => {
                    let (a, k, model) = self.sidiode_ports(&toks, &scope).unwrap();
                    let (a, k) = (self.node(&a, map, prefix)?, self.node(&k, map, prefix)?);
                    self.els.push(El::D { a, k, model, inst: vec![], scope: scope.clone(), env: env.clone() });
                }
                // XSPICE's zener (54LS30, 74LS09): a junction, its breakdown and a leak, each a part of its own
                'a' if self.zener(&toks, &scope).is_some() => {
                    let params = self.zener(&toks, &scope).unwrap();
                    let (diode, leak) = zener_parts(&params, &env).map_err(|e| format!("the element `{}`: {e}", shorten(l)))?;
                    let n = vec![self.node(&toks[1], map, prefix)?, self.node(&toks[2], map, prefix)?];
                    self.els.push(El::Unit { ty: "diode", variant: None, p: diode, nodes: n.clone() });
                    self.els.push(El::Unit { ty: "res", variant: None, p: leak, nodes: n });
                }
                'a' if self.digital_model(l, &scope).is_some() => {
                    let (ty, params) = self.digital_model(l, &scope).unwrap();
                    let nums = crate::map::numeric(&params, &env).map_err(|k| format!("the digital element `{}`: {k} is not a constant", shorten(l)))?;
                    let card = digital_net::Card::read(l, &ty, nums.into_iter().collect(), |n| self.node(n, map, prefix)).map_err(|e| format!("the digital element `{}`: {e}", shorten(l)))?;
                    self.els.push(El::A(card));
                }
                _ => return Err(format!("the element `{}` ({} cards have no live part here)", shorten(l), letter.to_ascii_uppercase())),
            }
        }
        Ok(())
    }

    /// The parameters of the `.model .. zener` card of an `A` card with two plain nodes.
    fn zener(&self, toks: &[String], scope: &[String]) -> Option<Vec<Param>> {
        let [_, _, _, model] = toks else { return None };
        let (ty, params) = self.model_params(&model.to_ascii_lowercase(), scope, 0).ok()?;
        ty.eq_ignore_ascii_case("zener").then_some(params)
    }

    /// (type in lower case, parameters) of the model of a digital `A` card.
    fn digital_model(&self, card: &str, scope: &[String]) -> Option<(String, Vec<Param>)> {
        let (ty, params) = self.model_params(&digital_net::model_of(card)?, scope, 0).ok()?;
        let ty = ty.to_ascii_lowercase();
        digital_net::known(&ty).then_some((ty, params))
    }

    /// (anode, cathode, model) of an `A` card with one `%gd(a k)` port on a `.model .. sidiode` card.
    fn sidiode_ports(&self, toks: &[String], scope: &[String]) -> Option<(String, String, String)> {
        let model = toks.last()?.to_ascii_lowercase();
        if self.model_params(&model, scope, 0).ok()?.0 != "SIDIODE" {
            return None;
        }
        let port = toks.get(1..toks.len() - 1)?.join(" ");
        let inner = port.trim().to_ascii_lowercase();
        let inner = inner.strip_prefix("%gd")?.trim().strip_prefix('(')?.strip_suffix(')')?.to_string();
        let n: Vec<&str> = inner.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).collect();
        match n[..] {
            [a, k] => Some((a.to_string(), k.to_string(), model)),
            _ => None,
        }
    }

    fn global_env(&self) -> HashMap<String, f64> {
        let mut env = HashMap::new();
        // PSpice's TEMP and ngspice's `temper`, which the converter writes for it
        env.extend(["temp", "temper"].map(|k| (k.to_string(), 27.0)));
        let mut funcs: HashMap<String, Func> = HashMap::new();
        for l in self.lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
            if let Some((n, f)) = parse_func(l) {
                funcs.insert(n, f);
            }
        }
        param_lines(self.lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".param")), &mut env, &funcs);
        env
    }

    /// The `.model` card of a diode: the innermost subcircuit that defines it, else the deck's.
    fn model_card(&self, name: &str, scope: &[String]) -> Option<&String> {
        for s in scope.iter().rev() {
            if let Some(m) = self.lib.subs.get(s).and_then(|s| s.models.get(name)) {
                return Some(m);
            }
        }
        self.lib.models.get(name)
    }

    /// The `.model` parameters with an `AKO:` base folded in (base first, the card's own after).
    fn model_params(&self, name: &str, scope: &[String], depth: usize) -> Result<(String, Vec<Param>), String> {
        let card = self.model_card(name, scope).ok_or_else(|| format!("no .model {name}"))?;
        let (_, mtype, ako, params) = parse_model_card(card).ok_or_else(|| format!("the .model card of {name} does not read"))?;
        let Some(base) = ako else { return Ok((mtype.to_ascii_uppercase(), params)) };
        if depth > 4 {
            return Err(format!("AKO chain of {name} too deep"));
        }
        let (bt, mut bp) = self.model_params(&base.to_ascii_lowercase(), scope, depth + 1)?;
        bp.extend(params);
        Ok((if mtype.is_empty() { bt } else { mtype.to_ascii_uppercase() }, bp))
    }
}

fn shorten(s: &str) -> String {
    crate::parse::shorten(s, 70)
}

/// The `v(node)` = value pairs of an `.ic` card (`.ic v(a)=1 v(b)={x}`, PSpice's `.IC V(QINT) {VSS}`), lower case.
fn ic_values(l: &str) -> Vec<(String, String)> {
    let low = l.to_ascii_lowercase();
    let mut out = vec![];
    for (k, _) in low.match_indices("v(") {
        let Some(e) = low[k..].find(')').map(|e| k + e) else { continue };
        let rest = low[e + 1..].trim_start_matches([' ', '=', '\t']);
        let v = if rest.starts_with('{') { rest.find('}').map(|q| &rest[..=q]) } else { rest.split_whitespace().next() };
        if let Some(v) = v {
            out.push((low[k + 2..e].trim().to_string(), v.to_string()));
        }
    }
    out
}

/// LTspice's ideal diode (`Ron` / `Roff` / `Vfwd` / `Vrev` ...) as an expression of `v(2,3)`, None for a junction diode
/// card. ngspice runs it as the XSPICE sidiode (the converter adds Roff = 1e12 = 1 / gmin when the card leaves it out),
/// and this is that part's curve, measured in ngspice: below Vfwd the off line v / Roff; over Epsilon the quadratic
/// (v - Vfwd)^2 (1/Ron - 1/Roff) / (2 Epsilon) on top of it; then the on line through Ron from the off current at Vfwd,
/// or with ILIMIT y0 + (ILIMIT - y0) tanh((v - x0) / (Ron ILIMIT)) from the end (x0, y0) of the corner. The reverse side
/// is the same with Vrev, Rrev, RevEpsilon, RevIlimit. Without corners and limits: forward from v >= Vfwd, as its AC
/// slope at a zero bias with Vfwd = 0 shows. Err for a corner without its current limit: there sidiode's current jumps
/// at the end of the corner, which the converter avoids (`ltspice_ilimit_diode`).
pub(crate) fn ideal_diode(params: &[Param], env: &HashMap<String, f64>) -> Option<Result<String, String>> {
    let keys = ["ron", "roff", "vfwd", "vrev", "rrev", "epsilon", "revepsilon", "ilimit", "revilimit"];
    if !params.iter().any(|p| keys.contains(&p.key.as_str())) {
        return None;
    }
    let nums = match crate::map::numeric(params, env) {
        Ok(n) => n,
        Err(k) => return Some(Err(format!("{k} is not a constant"))),
    };
    let g = |k: &str| nums.get(k).copied();
    let ron = g("ron").unwrap_or(1.0);
    let roff = g("roff").unwrap_or(1e12);
    let vf = g("vfwd").unwrap_or(0.0);
    let rrev = g("rrev").unwrap_or(ron);
    if !(ron > 0.0 && roff > 0.0 && rrev > 0.0) {
        return Some(Err("an ideal diode with Ron / Roff / Rrev of 0".into()));
    }
    let width = |k: &str| g(k).filter(|x| *x > 0.0);
    let limit = |k: &str| g(k).filter(|x| x.is_finite() && *x > 0.0 && *x < 1e29);
    let (eps, reps, il, ril) = (width("epsilon"), width("revepsilon"), limit("ilimit"), limit("revilimit"));
    for (e, l, name) in [(eps, il, "EPSILON"), (reps, ril, "REVEPSILON")] {
        if e.is_some() && l.is_none() {
            return Some(Err(format!("an ideal diode with {name} and no current limit")));
        }
    }
    for (l, i0, name) in [(il, vf / roff, "ILIMIT"), (ril, g("vrev").filter(|x| x.is_finite()).unwrap_or(0.0) / roff, "REVILIMIT")] {
        if l.is_some_and(|x| x <= i0.max(0.0)) {
            return Some(Err(format!("an ideal diode whose {name} is below its off current")));
        }
    }
    let n = |x: f64| if x < 0.0 { format!("({})", spnum(x)) } else { spnum(x) };
    let v = "v(2,3)";
    let off = format!("{v}/{}", n(roff));
    // one conducting side: `u` is the voltage in its direction, `x` its threshold
    let side = |u: &str, x: f64, r: f64, eps: Option<f64>, lim: Option<f64>| -> String {
        let x0 = x + eps.unwrap_or(0.0);
        let k = eps.map_or(0.0, |e| (1.0 / r - 1.0 / roff) / (2.0 * e));
        let y0 = x0 / roff + k * (x0 - x) * (x0 - x);
        let on = match lim {
            Some(l) => format!("{}+{}*tanh(({u}-{})/{})", n(y0), n(l - y0), n(x0), n(r * l)),
            None => format!("({u}-{})/{}+{}/{}", n(x), n(r), n(x), n(roff)),
        };
        match eps {
            Some(_) => format!("({u}<{})?({u}/{}+{}*({u}-{})*({u}-{})):({on})", n(x0), n(roff), n(k), n(x), n(x)),
            None => on,
        }
    };
    let fwd = side(v, vf, ron, eps, il);
    let e = match g("vrev").filter(|x| x.is_finite()) {
        Some(vr) if reps.is_none() && ril.is_none() => format!("({v}>={})?({fwd}):(({v}<{})?(({v}+{})/{}-{}/{}):({off}))", n(vf), n(-vr), n(vr), n(rrev), n(vr), n(roff)),
        Some(vr) => format!("({v}>={})?({fwd}):(({v}<{})?(-({})):({off}))", n(vf), n(-vr), side("(-v(2,3))", vr, rrev, reps, ril)),
        None => format!("({v}>={})?({fwd}):({off})", n(vf)),
    };
    Some(bs_engine::devices::bsrc::parse(&e).map(|_| e).map_err(|m| format!("the ideal diode's expression does not read ({m})")))
}

/// Tokens with parenthesised groups split into their parts: Micro-Cap writes a control node pair as `(a,b)` and a
/// polynomial's coefficients as `(c0,c1,...)`. ngspice reads both forms (measured: `E o 0 (in,0) 1`, `F o 0 POLY(2) V1 V2
/// (0,1e-3,1e-3)` and `G o 0 POLY(2) (a,0) (b,0) 0 1e-3 1e-3` give the same results as their plain forms).
fn paren_tokens(toks: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(toks.len());
    for t in toks {
        let s = t.trim();
        match s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            Some(inner) if !inner.contains('(') && !inner.contains(')') && inner.contains(|c: char| c == ',' || c.is_whitespace()) => {
                for p in inner.split(|c: char| c == ',' || c.is_whitespace()) {
                    if !p.is_empty() {
                        out.push(p.to_string());
                    }
                }
            }
            _ => out.push(t.clone()),
        }
    }
    out
}

/// Every set of inductors that K cards join becomes one `ind_matrix` part (L_ij = k sqrt(L_i L_j)); the others stay.
fn couple(els: &mut Vec<El>) -> Result<(), String> {
    let mut sets: Vec<Vec<String>> = vec![];
    let mut ks: HashMap<(String, String), f64> = HashMap::new();
    for e in els.iter() {
        let El::K { of, k } = e else { continue };
        for (i, a) in of.iter().enumerate() {
            for b in &of[i + 1..] {
                ks.insert((a.clone(), b.clone()), *k);
                ks.insert((b.clone(), a.clone()), *k);
            }
        }
        let (hit, mut rest): (Vec<_>, Vec<_>) = sets.into_iter().partition(|s| s.iter().any(|n| of.contains(n)));
        let mut one: Vec<String> = hit.into_iter().flatten().collect();
        for n in of {
            if !one.contains(n) {
                one.push(n.clone());
            }
        }
        rest.push(one);
        sets = rest;
    }
    for set in sets {
        let mut w = vec![];
        for n in &set {
            let e = els.iter().find_map(|e| if let El::L { name, a, b, l, .. } = e { (name == n).then(|| (a.clone(), b.clone(), *l)) } else { None });
            w.push(e.ok_or_else(|| format!("a K card names `{n}`, which is not an inductor of the model"))?);
        }
        if let Some(x) = w.iter().find(|x| !(x.2 > 0.0)) {
            return Err(format!("a coupled inductance of {} H", x.2));
        }
        // the engine's coupled inductors start at rest
        if els.iter().any(|e| matches!(e, El::L { name, ic: Some(x), .. } if set.contains(name) && *x != 0.0)) {
            return Err("an initial current in a coupled inductor".into());
        }
        let l: Vec<Vec<f64>> = (0..set.len())
            .map(|i| (0..set.len()).map(|j| if i == j { w[i].2 } else { ks.get(&(set[i].clone(), set[j].clone())).copied().unwrap_or(0.0) * (w[i].2 * w[j].2).sqrt() }).collect())
            .collect();
        els.retain(|e| !matches!(e, El::L { name, .. } if set.contains(name)));
        let nodes = w.into_iter().flat_map(|x| [x.0, x.1]).collect();
        els.push(El::Unit { ty: "ind_matrix", variant: None, p: Map::from_iter([("l".to_string(), json!(l))]), nodes });
    }
    Ok(())
}

/// The substrate junction of a transistor card with a fourth node, as ngspice 47 runs it (measured): a junction diode
/// (IS = ISS, N = NS, CJO = CJS, VJ = VJS, M = MJS, FC = 0) with its anode on the substrate and its cathode on the inner
/// collector of a vertical transistor (the default of an NPN) or the inner base of a lateral one (the default of a PNP).
/// None: the card gives the substrate no current and no charge. Else the diode's parameters, true for lateral, and the
/// series resistance (RC or RB) that comes before the cathode.
#[allow(clippy::type_complexity)]
fn substrate(params: &[Param], env: &HashMap<String, f64>, npn: bool, area: f64) -> Result<Option<(Map<String, Value>, bool, f64)>, String> {
    let get = |names: &[&str], d: f64| -> Result<f64, String> {
        let own: Vec<Param> = params.iter().filter(|p| names.contains(&p.key.as_str())).cloned().collect();
        let n = crate::map::numeric(&own, env).map_err(|k| format!("{k} is not a constant"))?;
        Ok(names.iter().find_map(|k| n.get(*k).copied()).unwrap_or(d))
    };
    let (cjs, iss) = (get(&["cjs", "csub", "ccs"], 0.0)?, get(&["iss"], 0.0)?);
    if cjs <= 0.0 && iss <= 0.0 {
        return Ok(None);
    }
    let lateral = get(&["subs"], if npn { 1.0 } else { -1.0 })? < 0.0;
    let r = if lateral { get(&["rb"], 0.0)? } else { get(&["rc"], 0.0)? };
    if lateral && r > 0.0 && iss > 0.0 && changes(params, env)? {
        return Err("a lateral substrate junction with a current behind a base resistance that changes".into());
    }
    let p = [
        // no ISS: a charge and no current. 1e-30 A at N = 1 is 2 mA at 2 V forward (a substrate on the emitter, the collector below it)
        ("is", if iss > 0.0 { iss * area } else { 1e-30 }),
        ("n", if iss > 0.0 { get(&["ns"], 1.0)? } else { 100.0 }),
        ("cjo", cjs * area),
        ("vj", get(&["vjs", "ps"], 0.75)?),
        ("m", get(&["mjs", "ms"], 0.0)?),
        ("fc", 0.0),
    ];
    Ok(Some((p.map(|(k, v)| (k.to_string(), json!(v))).into_iter().collect(), lateral, r / area)))
}

/// The keys of a transistor's quasi-saturation on its card.
const EPI_KEYS: [&str; 5] = ["rco", "vo", "gamma", "qco", "quasimod"];

/// A transistor card's epitaxial collector region as parts of the network: the base and collector resistances that come
/// before it and the law of its current.
struct Epi {
    rb: f64,
    rc: f64,
    expr: String,
}

/// The epitaxial region (RCO, VO, GAMMA: Kull's quasi-saturation, as PSpice and ngspice have it) between the collector
/// resistance and the inner collector: `I = VO (Vt (K(ci) - K(cx) - ln((1 + K(ci)) / (1 + K(cx)))) + V(cx,ci)) / (RCO (VO +
/// |V(cx,ci)|))`, `K(n) = sqrt(1 + GAMMA exp(V(b,n) / Vt))`, and plain RCO for a current the other way (measured on ngspice 47). The source's pins are cx, ci and the inner base. None: the card has no
/// such region, or one with a charge (QCO), or the inner base cannot be a node (RB follows the current, XCJC splits CJC over
/// it). `split`: RC is already a part of its own.
fn epi_region(params: &[Param], env: &HashMap<String, f64>, npn: bool, area: f64, split: bool) -> Option<Epi> {
    let get = |k: &str, d: f64| -> Option<f64> {
        let own: Vec<Param> = params.iter().filter(|p| p.key == k).cloned().collect();
        crate::map::numeric(&own, env).ok().map(|m| m.get(k).copied().unwrap_or(d))
    };
    let (rco, vo, gamma, rb, rc) = (get("rco", 0.0)?, get("vo", 10.0)?, get("gamma", 1e-11)?, get("rb", 0.0)?, get("rc", 0.0)?);
    if !(rco > 0.0 && vo > 0.0 && gamma >= 0.0) || get("qco", 0.0)? != 0.0 {
        return None;
    }
    // PSpice divides RCO by the area, ngspice 47 does not (measured): no reference to compare with
    if area != 1.0 {
        return None;
    }
    if rb > 0.0 && (get("irb", 0.0)? != 0.0 || get("rbm", rb)? != rb || get("xcjc", 1.0)? != 1.0) {
        return None;
    }
    let vt = bs_engine::num::VT;
    let v = |a: u8, b: u8| if npn { format!("v({a},{b})") } else { format!("v({b},{a})") };
    // exp(x) as the cube of exp(x/3): ngspice's PSpice mode straightens exp() above 14
    let k = |n: u8| format!("sqrt(1+{}*pow(exp({}/{}),3))", spnum(gamma), v(2, n), spnum(3.0 * vt));
    let (ki, kx, d) = (k(1), k(0), v(0, 1));
    let sign = if npn { "" } else { "-" };
    let expr = format!("{sign}if({d}>0,{}*({}*({ki}-{kx}-ln((1+{ki})/(1+{kx})))+{d})/({}+abs({d})),{d}/{})", spnum(vo / rco), spnum(vt), spnum(vo), spnum(rco));
    Some(Epi { rb, rc: if split { 0.0 } else { rc }, expr })
}

/// PSpice's temperatures on a device card, as ngspice reads them in its PSpice mode (measured on D, NPN, NMOS and NJF
/// cards): T_ABS (deg C) is the temperature the device runs at, T_MEASURED the one its values were taken at (TNOM).
fn card_temperature(params: &[Param], env: &HashMap<String, f64>, p: &mut Map<String, Value>) {
    for (key, to) in [("t_abs", "temp"), ("t_measured", "tnom")] {
        let own: Vec<Param> = params.iter().filter(|q| q.key == key).cloned().collect();
        if let Some(t) = crate::map::numeric(&own, env).ok().and_then(|m| m.get(key).copied()) {
            p.insert(to.into(), json!(t));
        }
    }
}

/// The base resistance of a transistor card changes with its current: IRB, or an RBM of its own.
fn changes(params: &[Param], env: &HashMap<String, f64>) -> Result<bool, String> {
    let own: Vec<Param> = params.iter().filter(|p| matches!(p.key.as_str(), "irb" | "rbm" | "rb")).cloned().collect();
    let n = crate::map::numeric(&own, env).map_err(|k| format!("{k} is not a constant"))?;
    Ok(n.get("irb").is_some_and(|x| *x > 0.0) || n.get("rbm").is_some_and(|x| Some(x) != n.get("rb")))
}

/// Node pairs written `(a,b)` right after the element's name, joined or not (`Sbg (100,101),(Ground,Input) Sbg1`,
/// `Ebg (102,0),(Input,Ground) 1`), as plain node tokens.
fn split_node_pairs(toks: &mut Vec<String>) {
    let n = toks.iter().skip(1).take_while(|t| t.starts_with('(') && t.ends_with(')')).count();
    if n == 0 {
        return;
    }
    let nodes: Vec<String> = toks[1..=n].iter().flat_map(|t| t.split(|c: char| matches!(c, '(' | ')' | ',') || c.is_whitespace())).filter(|t| !t.is_empty()).map(String::from).collect();
    toks.splice(1..=n, nodes);
}

/// The B (V=), E, H and L cards of a body whose branch current another card reads: `i(name)` in an expression, or the
/// sensed name of an F / H.
fn sensed_branches(body: &[String]) -> HashSet<String> {
    let mut read = HashSet::new();
    for l in body {
        let low = l.to_ascii_lowercase();
        for (k, _) in low.match_indices("i(") {
            if !low[..k].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                read.extend(low[k + 2..].split(')').next().map(|n| n.trim().to_string()));
            }
        }
        if low.starts_with(['f', 'h']) {
            read.extend(low.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',')).skip(3).filter(|t| t.starts_with(['b', 'e', 'h', 'l'])).map(String::from));
        }
    }
    body.iter()
        .map(|l| l.to_ascii_lowercase())
        .filter(|l| {
            l.starts_with(['e', 'h', 'l']) || {
                let mut t = l.split_whitespace().skip(3);
                l.starts_with('b') && t.next().is_some_and(|x| x.starts_with('v'))
            }
        })
        .filter_map(|l| l.split_whitespace().next().map(String::from))
        .filter(|n| read.contains(n))
        .collect()
}

/// The number of controls of a `POLY(n)` (also `POLY (n)`), None when it does not read.
fn poly_dim(rest: &[String]) -> Option<usize> {
    let r0 = rest.first()?.to_ascii_lowercase();
    let t = if r0 == "poly" { rest.get(1)?.to_ascii_lowercase() } else { r0.strip_prefix("poly")?.to_string() };
    let n: usize = t.trim().trim_start_matches('(').trim_end_matches(')').trim().parse().ok()?;
    (1..=8).contains(&n).then_some(n)
}

/// A POLY(n) as an expression of its controls `vars` (ngspice's order of the monomials, crate bs-engine poly.rs).
fn poly_text_of(vars: &[String], coef: &[f64]) -> String {
    let terms = bs_engine::devices::poly::terms(vars.len(), coef.len());
    let mut parts = vec![];
    for (c, e) in coef.iter().zip(&terms) {
        if *c == 0.0 {
            continue;
        }
        let mut t = format!("({})", spnum(*c));
        for (k, &ek) in e.iter().enumerate() {
            for _ in 0..ek {
                t.push_str(&format!("*{}", vars[k]));
            }
        }
        parts.push(t);
    }
    if parts.is_empty() {
        "0".into()
    } else {
        parts.join("+")
    }
}

/// A PSpice / LTspice `TABLE {expr} [=] (x1, y1) (x2, y2) ...` after the keyword: the input expression and the points
/// (x1, y1, x2, y2, ... as text).
fn table_parts(s: &str) -> Option<(String, Vec<String>)> {
    let s = s.trim();
    let (x, rest) = if s.starts_with('{') {
        let mut d = 0i32;
        let mut end = None;
        for (k, c) in s.char_indices() {
            match c {
                '{' => d += 1,
                '}' => {
                    d -= 1;
                    if d == 0 {
                        end = Some(k);
                        break;
                    }
                }
                _ => {}
            }
        }
        let e = end?;
        (s[..=e].to_string(), &s[e + 1..])
    } else {
        // an expression up to the first point `(`
        let k = s.find('(')?;
        (s[..k].to_string(), &s[k..])
    };
    let rest = rest.trim().trim_start_matches('=');
    let pts: Vec<String> = rest.split(|c: char| c == '(' || c == ')' || c == ',' || c.is_whitespace()).map(|t| t.trim()).filter(|t| !t.is_empty()).map(|t| t.to_string()).collect();
    if pts.len() < 2 || pts.len() % 2 != 0 {
        return None;
    }
    Some((x, pts))
}

/// The arguments of a time function: split on spaces, commas and parentheses, but a `{...}` group stays one token
/// (`PULSE 0 1 {1u*SLOWMODE + 1p} 10n 10n ...` has an expression with spaces, not three arguments).
fn wave_args(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '{' => {
                depth += 1;
                cur.push(c);
            }
            '}' => {
                depth -= 1;
                cur.push(c);
            }
            '(' | ')' | ',' if depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c if depth <= 0 && c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Rise and fall time of a PULSE whose card gives none (s): 1 ns, and no card's own 1 ns, which [`spice_subckt`] tells apart by it.
const PULSE_EDGE: f64 = 1.000_001e-9;

/// A time-varying V source after its nodes (`DC 0 PULSE(-0.68 0.02 51n ...)`, `SIN(0 1 1k)`, `PWL(0 0 1u 5)`): the engine
/// part (`vpulse`, `vsin`, `vpwl`) with its parameters, and the text for ngspice.
fn wave(rest: &[String], env: &HashMap<String, f64>) -> Result<(&'static str, Map<String, Value>, String), String> {
    let text = rest.join(" ");
    let low = text.to_ascii_lowercase();
    let kw = ["pulse", "sin", "pwl", "exp"].into_iter().find(|k| low.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == *k)).ok_or("a SFFM or AM source")?;
    let at = low.match_indices(kw).find(|(k, _)| *k == 0 || !low.as_bytes()[k - 1].is_ascii_alphanumeric()).map(|(k, _)| k).ok_or("no time function")?;
    let args = wave_args(&text[at + kw.len()..]);
    // keyword options after the values (PWL r= / td=)
    let mut nums: Vec<f64> = vec![];
    let mut opts: Vec<(String, f64)> = vec![];
    for a in &args {
        match a.split_once('=') {
            Some((k, v)) => opts.push((k.to_ascii_lowercase(), eval(v, env).map_err(|_| format!("`{a}`"))?)),
            None => nums.push(eval(a, env).map_err(|_| format!("the value `{a}`"))?),
        }
    }
    let n = |x: f64| json!(x);
    let mut p = Map::new();
    // the DC value ngspice's .op and .dc take (`DC 0 PULSE ...`); the transient starts from the time function
    let pre: Vec<&str> = text[..at].split(|c: char| c.is_whitespace() || c == '=').filter(|t| !t.is_empty()).collect();
    if let Some(k) = pre.iter().position(|t| t.eq_ignore_ascii_case("dc")) {
        if let Some(v) = pre.get(k + 1) {
            p.insert("dc".into(), n(eval(v, env).map_err(|_| format!("the DC value `{v}`"))?));
        }
    }
    let ty = match kw {
        "pulse" => {
            // PULSE(v1 v2 td tr tf pw per): ngspice takes the analysis step for a missing or zero edge, so its length is
            // the run's choice, not the model's; the live part takes PULSE_EDGE
            if nums.len() < 2 {
                return Err("a PULSE without its two values".into());
            }
            for (k, key) in ["v1", "v2", "delay"].iter().enumerate() {
                p.insert(key.to_string(), n(nums.get(k).copied().unwrap_or(0.0)));
            }
            for (k, key) in [(3, "rise"), (4, "fall")] {
                p.insert(key.to_string(), n(nums.get(k).copied().filter(|x| *x > 0.0).unwrap_or(PULSE_EDGE)));
            }
            p.insert("width".into(), n(nums.get(5).copied().unwrap_or(1e30)));
            p.insert("period".into(), n(nums.get(6).copied().unwrap_or(1e30)));
            "vpulse"
        }
        "sin" => {
            // SIN(vo va freq td theta phase)
            if nums.len() < 3 || nums[2] <= 0.0 {
                return Err("a SIN without its frequency (ngspice takes 1 / the analysis stop time)".into());
            }
            p.insert("offset".into(), n(nums[0]));
            p.insert("amp".into(), n(nums[1]));
            p.insert("freq".into(), n(nums[2]));
            p.insert("delay".into(), n(nums.get(3).copied().unwrap_or(0.0)));
            p.insert("theta".into(), n(nums.get(4).copied().unwrap_or(0.0)));
            p.insert("phase".into(), n(nums.get(5).copied().unwrap_or(0.0)));
            "vsin"
        }
        "exp" => {
            if nums.len() < 6 {
                return Err("an EXP without all six values (ngspice takes the analysis step for the missing ones)".into());
            }
            p.insert("wave".into(), json!("exp"));
            for (k, key) in ["v1", "v2", "td1", "tau1", "td2", "tau2"].iter().enumerate() {
                p.insert(key.to_string(), n(nums[k]));
            }
            "vsin"
        }
        _ => {
            if nums.len() < 2 || nums.len() % 2 != 0 {
                return Err("a PWL of an odd number of values".into());
            }
            let pts: Vec<Value> = nums.chunks(2).map(|c| json!([c[0], c[1]])).collect();
            if nums.chunks(2).collect::<Vec<_>>().windows(2).any(|w| w[1][0] < w[0][0]) {
                return Err("a PWL whose times go back".into());
            }
            p.insert("points".into(), Value::Array(pts));
            for (k, v) in opts {
                match k.as_str() {
                    "r" => {
                        p.insert("r".into(), n(v));
                    }
                    "td" => {
                        p.insert("td".into(), n(v));
                    }
                    _ => return Err(format!("the PWL option {k}=")),
                }
            }
            "vpwl"
        }
    };
    Ok((ty, p, text))
}

/// Union-find over node names.
struct Uf(HashMap<String, String>);
impl Uf {
    fn find(&mut self, a: &str) -> String {
        let mut x = a.to_string();
        let mut path = vec![];
        while let Some(p) = self.0.get(&x) {
            if *p == x {
                break;
            }
            path.push(x.clone());
            x = p.clone();
        }
        for n in path {
            self.0.insert(n, x.clone());
        }
        x
    }
    fn join(&mut self, a: &str, b: &str) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0.insert(rb, ra);
        }
    }
}

/// Translate the subcircuit `model` of `deck` (pins `pins`) into engine parts. Err names the first element that has no
/// live part (or why the subcircuit is not a network of them).
pub fn translate(deck: &Deck, model: &str, kind: &str) -> Result<Network, String> {
    translate_in(deck, model, kind, true)
}

/// [`translate`] for a deck ngspice runs with (`lt`) or without its LTspice / PSpice compatibility (Mode::Ltpsa / Native):
/// the B-source exp() of the two differ above 14.
pub fn translate_in(deck: &Deck, model: &str, kind: &str, lt: bool) -> Result<Network, String> {
    let lib = read_deck(deck);
    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
        let l = logical(deck);
        let heads: Vec<String> = l.iter().filter(|x| { let w = x.to_ascii_lowercase(); w.starts_with(".subckt") || w.starts_with(".ends") }).map(|x| shorten(x)).collect();
        let mut info: Vec<String> = lib.subs.iter().map(|(k, s)| format!("{k}:{}", s.body.len())).collect();
        info.sort();
        eprintln!("translate {model}: deck {} lines, cards {:?}; subs {:?}", l.len(), heads, info);
    }
    let name = model.to_ascii_lowercase();
    let sub = lib.subs.get(&name).ok_or_else(|| format!("no .subckt {model} in the deck"))?;
    let pins: Vec<String> = sub.pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let globals: Vec<String> = lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".global")).flat_map(|l| l.split_whitespace().skip(1).map(|s| s.to_ascii_lowercase()).collect::<Vec<_>>()).collect();
    let mut f = Flat { lib: &lib, els: vec![], globals, gexpr: HashMap::new(), ics: vec![], lt };
    let mut funcs: HashMap<String, Func> = HashMap::new();
    for l in lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
        if let Some((n, fu)) = parse_func(l) {
            funcs.insert(n, fu);
        }
    }
    for l in sub.body.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
        if let Some((n, fu)) = parse_func(l) {
            funcs.insert(n, fu);
        }
    }
    let mut env = f.global_env();
    for _ in 0..2 {
        for p in &sub.params {
            if let Some(v) = &p.value {
                if let Ok(x) = eval_f(v, &env, &funcs) {
                    env.insert(p.key.clone(), x);
                }
            }
        }
    }
    let map: HashMap<String, String> = pins.iter().map(|p| (p.clone(), format!("pin:{p}"))).collect();
    f.walk(&name, &map, &env, "", &[], 0, &funcs)?;
    if f.els.is_empty() {
        return Err("the subcircuit has no element".into());
    }
    // `.ic v(node)`: the capacitors from that node to the circuit ground start at it
    for (n, v) in std::mem::take(&mut f.ics) {
        for e in f.els.iter_mut() {
            if let El::C { a, b, ic: ic @ None, .. } = e {
                if *a == n && b == GND_NODE {
                    *ic = Some(v);
                } else if *b == n && a == GND_NODE {
                    *ic = Some(-v);
                }
            }
        }
    }
    // the digital cells: one `dnet` part on the nodes they share with the analog elements and the box pins
    let cards: Vec<digital_net::Card> = f.els.iter().filter_map(|e| if let El::A(c) = e { Some(c.clone()) } else { None }).collect();
    if !cards.is_empty() {
        f.els.retain(|e| !matches!(e, El::A(_)));
        let mut analog: HashSet<String> = f.els.iter().flat_map(|e| e.nodes().into_iter().cloned()).collect();
        analog.extend(pins.iter().map(|p| format!("pin:{p}")));
        let b = digital_net::build(&cards, &analog).map_err(|e| format!("the digital elements: {e}"))?;
        f.els.push(El::Unit { ty: "dnet", variant: None, p: Map::from_iter([("net".to_string(), json!(b.net))]), nodes: b.pins });
        for (pin, level) in b.both {
            let p = Map::from_iter([("expr".to_string(), json!(digital_net::BIDI_I)), ("ns".to_string(), json!(0)), ("out".to_string(), json!("i"))]);
            f.els.push(El::Unit { ty: "bsrc", variant: None, p, nodes: vec![pin.clone(), GND_NODE.to_string(), pin, level] });
        }
    }
    couple(&mut f.els)?;
    // an inductor of 0 H is a short for ngspice too (BSO150N03)
    for e in &mut f.els {
        if let El::L { name, a, b, l, .. } = e {
            if *l == 0.0 {
                *e = El::V { name: std::mem::take(name), a: std::mem::take(a), b: std::mem::take(b), v: 0.0 };
            }
        }
    }
    // the sources a current-controlled source senses: each becomes the sense branch (0 V) of its F / H, with the source's
    // own voltage after it on a node of its own
    let mut sensed: HashSet<String> = f.els.iter().filter_map(|e| if let El::Cc { vname, .. } = e { Some(vname.clone()) } else { None }).collect();
    for e in &f.els {
        if let El::B { senses, .. } = e {
            sensed.extend(senses.iter().cloned());
        }
    }
    // each sensed source: its nodes and what it is (a DC value, or a time function: the engine part and its parameters)
    let mut vsrc: HashMap<String, (String, String, &'static str, Map<String, Value>)> = HashMap::new();
    for e in &f.els {
        match e {
            El::V { name, a, b, v } if sensed.contains(name) => {
                vsrc.insert(name.clone(), (a.clone(), b.clone(), "vdc", Map::from_iter([("v".to_string(), json!(v))])));
            }
            El::Wave { name, a, b, ty, p, .. } if sensed.contains(name) => {
                vsrc.insert(name.clone(), (a.clone(), b.clone(), ty, p.clone()));
            }
            _ => {}
        }
    }
    if let Some(v) = sensed.iter().find(|v| !vsrc.contains_key(*v)) {
        return Err(format!("a current-controlled source senses `{v}`, which is not a V source of the model"));
    }
    // shorts: 0 V sources and 0 Ohm resistors join their nodes; one between two fixed nodes (box pins, the ground) stays
    // a 0 V source
    let mut uf = Uf(HashMap::new());
    let fixed = |n: &str| n.starts_with("pin:") || n == GND_NODE;
    let mut keep: Vec<El> = vec![];
    for e in f.els.drain(..) {
        let short = match &e {
            El::V { name, a, b, v } if *v == 0.0 && !sensed.contains(name) => Some((a.clone(), b.clone())),
            El::R { a, b, r } if *r == 0.0 => Some((a.clone(), b.clone())),
            El::V { name, .. } if sensed.contains(name) => continue,
            El::Wave { name, .. } if sensed.contains(name) => continue,
            _ => None,
        };
        match short {
            Some((a, b)) => {
                let (ra, rb) = (uf.find(&a), uf.find(&b));
                if fixed(&ra) && fixed(&rb) && ra != rb {
                    keep.push(El::V { name: String::new(), a, b, v: 0.0 });
                } else if fixed(&rb) {
                    uf.join(&rb, &ra);
                } else {
                    uf.join(&ra, &rb);
                }
            }
            None => keep.push(e),
        }
    }
    // node numbers: box pins first, then internal nodes in order of appearance, the circuit ground last (index n + nodes)
    const GND_IDX: usize = usize::MAX;
    let mut internal: Vec<String> = vec![];
    let mut idx = |uf: &mut Uf, n: &str| -> usize {
        let r = uf.find(n);
        if let Some(p) = r.strip_prefix("pin:") {
            return pins.iter().position(|x| x == p).unwrap();
        }
        if r == GND_NODE {
            return GND_IDX;
        }
        match internal.iter().position(|x| *x == r) {
            Some(k) => pins.len() + k,
            None => {
                internal.push(r);
                pins.len() + internal.len() - 1
            }
        }
    };
    let mut net = Network { npins: pins.len(), ..Default::default() };
    let mut cards: Vec<(String, String)> = vec![];
    // each sensed source: where the chain of its sense branches (one per F / H) ends so far, and its - node and voltage
    let mut chain: HashMap<String, String> = HashMap::new();
    let mut tails: Vec<(String, String, String, &'static str, Map<String, Value>)> = vec![];
    let mut count: HashMap<String, usize> = HashMap::new();
    for e in keep {
        let num = |x: f64| json!(x);
        let mut e_variant: Option<String> = None;
        let (ty, p, nodes, dm): (&'static str, Map<String, Value>, Vec<usize>, Option<String>) = match e {
            El::D { a, k, model, inst, scope, env } => {
                let (mtype, params) = f.model_params(&model, &scope, 0)?;
                if mtype != "D" && mtype != "SIDIODE" {
                    return Err(format!("diode {model} has a .model of type {mtype}"));
                }
                // the corners of an ideal diode run through the converter's sidiode card only: ngspice draws another curve
                // from the LTspice card (`convert.rs`, ltspice_ilimit_diode)
                if mtype == "D" {
                    if let Some(p) = params.iter().find(|p| matches!(p.key.as_str(), "epsilon" | "revepsilon")) {
                        return Err(format!("diode model {model}: an ideal diode with {}", p.key.to_ascii_uppercase()));
                    }
                }
                // LTspice's ideal diode (Ron / Vfwd / Vrev ...; XSPICE sidiode in ngspice): its three straight sections as
                // a behavioural source
                let ideal = ideal_diode(&params, &env);
                if ideal.is_none() && mtype == "SIDIODE" {
                    return Err(format!("ideal diode {model} without Ron / Roff / Vfwd"));
                }
                if let Some(e) = ideal {
                    let e = e.map_err(|m| format!("diode model {model}: {m}"))?;
                    let (ia, ik) = (idx(&mut uf, &a), idx(&mut uf, &k));
                    let p = Map::from_iter([("out".to_string(), json!("i")), ("expr".to_string(), json!(e)), ("ns".to_string(), json!(0))]);
                    if ia != ik {
                        net.units.push(NetUnit { ty: "bsrc", variant: None, p, pins: vec![ia, ik, ia, ik] });
                        net.dmodel.push(Some(model));
                    }
                    continue;
                }
                // FC >= 1 (BAS40-07, BAS40-07V, PSSI3120): ngspice-47 keeps it and its depletion capacitance is infinite from
                // V = VJ on (AC response 0 there, the transient stops "timestep too small" when the junction reaches VJ);
                // PSpice 23.1 gave no listing for the AC run within 45 s. The live diode takes Berkeley SPICE 3f5's limit,
                // FC = 0.95 ("coefficient Fc too large, limited to .95"): ngspice's own numbers below 0.95 VJ, finite above
                let fc_big = crate::map::numeric(&params, &env).ok().and_then(|m| m.get("fc").copied()).filter(|fc| *fc >= 1.0);
                let m = crate::map::map_model("D", if kind == "led" { "led" } else { "diode" }, &params, &env);
                if m.class == "accurate-only" || m.ty.is_empty() {
                    return Err(format!("diode model {model}: {}", m.note));
                }
                if !m.note.is_empty() && m.class != "exact" && !cards.iter().any(|(n, _)| *n == model) {
                    net.notes.push(format!("{model}: {}", m.note.trim_end_matches('.')));
                }
                cards.push((model.clone(), m.note.clone()));
                let mut p: Map<String, Value> = m.params.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
                if let Some(fc) = fc_big {
                    p.insert("fc".into(), num(0.95));
                    if !net.notes.iter().any(|n| n.starts_with(&format!("{model}: FC"))) {
                        net.notes.push(format!("{model}: FC = {fc} runs as 0.95, Berkeley SPICE's limit (ngspice's junction capacitance is infinite from VJ on)"));
                    }
                }
                // IS = 0 (Vishay's capacitance-only diodes `IS=0 BV=1T`): ngspice and the live diode take EPSMIN (1e-28 A) for
                // it; the engine part's range wants it above 0, so it is written so
                if p.get("is").and_then(|v| v.as_f64()) == Some(0.0) {
                    p.insert("is".into(), num(1e-28));
                }
                card_temperature(&params, &env, &mut p);
                for (k, v) in inst {
                    p.insert(k, num(v));
                }
                (if m.ty == "led" { "led" } else { "diode" }, p, vec![idx(&mut uf, &a), idx(&mut uf, &k)], Some(model))
            }
            El::R { a, b, r } if r < 0.0 => {
                let p = Map::from_iter([("out".to_string(), json!("i")), ("expr".to_string(), json!(format!("v(2,3)/({})", spnum(r)))), ("ns".to_string(), json!(0))]);
                let (ia, ib) = (idx(&mut uf, &a), idx(&mut uf, &b));
                ("bsrc", p, vec![ia, ib, ia, ib], None)
            }
            El::R { a, b, r } => {
                (("res"), Map::from_iter([("r".to_string(), num(r))]), vec![idx(&mut uf, &a), idx(&mut uf, &b)], None)
            }
            El::C { a, b, c, ic } => {
                if c == 0.0 {
                    continue;
                }
                if c < 0.0 {
                    // Analog Devices' right-half-plane zero (`RNZ1 19 20 1` beside `CNZ 19 20 -53nF`). Into each node flows the
                    // current of the positive capacitor from a source at 2 v(node) - v(other): C d(node - other)
                    let (ia, ib) = (idx(&mut uf, &a), idx(&mut uf, &b));
                    let g = idx(&mut uf, GND_NODE);
                    for (n, other) in [(ia, ib), (ib, ia)] {
                        if n == g {
                            continue;
                        }
                        let m = idx(&mut uf, &format!("mirror:{}", net.units.len()));
                        let e = Map::from_iter([("out".to_string(), json!("v")), ("expr".to_string(), json!("2*v(2)-v(3)")), ("ns".to_string(), json!(0))]);
                        net.units.push(NetUnit { ty: "bsrc", variant: None, p: e, pins: vec![m, g, n, other] });
                        net.units.push(NetUnit { ty: "cap", variant: None, p: Map::from_iter([("c".to_string(), num(-c))]), pins: vec![m, n] });
                        net.dmodel.extend([None, None]);
                    }
                    continue;
                }
                ("cap", Map::from_iter([("c".to_string(), num(c))].into_iter().chain(ic.map(|x| ("ic".to_string(), num(x))))), vec![idx(&mut uf, &a), idx(&mut uf, &b)], None)
            }
            El::K { .. } => continue,
            El::L { a, b, l, ic, .. } => {
                if l <= 0.0 {
                    return Err(format!("an inductance of {l} H"));
                }
                ("ind", Map::from_iter([("l".to_string(), num(l))].into_iter().chain(ic.map(|x| ("ic".to_string(), num(x))))), vec![idx(&mut uf, &a), idx(&mut uf, &b)], None)
            }
            El::V { a, b, v, .. } => ("vdc", Map::from_iter([("v".to_string(), num(v))]), vec![idx(&mut uf, &a), idx(&mut uf, &b)], None),
            // the engine's idc drives its current out of its + pin: + is SPICE's n-
            El::I { a, b, i } => ("idc", Map::from_iter([("i".to_string(), num(i))]), vec![idx(&mut uf, &b), idx(&mut uf, &a)], None),
            El::Ctl { ty, a, b, c, d, mut poly } => {
                while poly.len() > 1 && *poly.last().unwrap() == 0.0 {
                    poly.pop();
                }
                let nodes = vec![idx(&mut uf, &a), idx(&mut uf, &b), idx(&mut uf, &c), idx(&mut uf, &d)];
                let mut p = Map::new();
                if poly.len() == 2 && poly[0] == 0.0 {
                    p.insert(if ty == "vcvs" { "gain" } else { "gm" }.into(), num(poly[1]));
                } else {
                    p.insert("poly".into(), json!(poly));
                }
                (ty, p, nodes, None)
            }
            El::B { out, a, b, expr, ctl, senses } => {
                let mut nodes = vec![idx(&mut uf, &a), idx(&mut uf, &b)];
                for n in &ctl {
                    nodes.push(idx(&mut uf, n));
                }
                for vname in &senses {
                    let (va, vb, vty, vp) = vsrc[vname].clone();
                    let n = {
                        let c = count.entry(vname.clone()).or_insert(0usize);
                        *c += 1;
                        *c
                    };
                    let from = chain.get(vname).cloned().unwrap_or(va);
                    let to = format!("sense:{vname}:{n}");
                    chain.insert(vname.clone(), to.clone());
                    tails.retain(|t| t.0 != *vname);
                    tails.push((vname.clone(), to.clone(), vb, vty, vp));
                    nodes.push(idx(&mut uf, &from));
                    nodes.push(idx(&mut uf, &to));
                }
                let p = Map::from_iter([("out".to_string(), json!(out)), ("expr".to_string(), json!(expr)), ("ns".to_string(), json!(senses.len()))]);
                ("bsrc", p, nodes, None)
            }
            El::Wave { a, b, ty, p, .. } => (ty, p, vec![idx(&mut uf, &a), idx(&mut uf, &b)], None),
            // joined into one `dnet` above
            El::A(c) => return Err(format!("a {} element outside the digital network", c.ty)),
            El::Unit { ty, variant, p, nodes } => {
                e_variant = variant;
                let n: Vec<usize> = nodes.iter().map(|x| idx(&mut uf, x)).collect();
                (ty, p, n, None)
            }
            El::Semi { nodes, model, inst, scope, env } => {
                let (mtype, mut params) = f.model_params(&model, &scope, 0)?;
                // the epitaxial region runs as a source of its own
                if inst.iter().any(|(k, _)| k == "rco") {
                    params.retain(|p| !EPI_KEYS.contains(&p.key.as_str()));
                }
                if !matches!(mtype.as_str(), "NPN" | "PNP" | "LPNP" | "NJF" | "PJF") {
                    return Err(format!("transistor {model} has a .model of type {mtype}"));
                }
                let kind = mtype.to_ascii_lowercase();
                let m = crate::map::map_model(&mtype, &kind, &params, &env);
                if m.class == "accurate-only" || m.ty.is_empty() || m.variant.is_some() {
                    return Err(format!("transistor model {model}: {}", if m.note.is_empty() { "no live part" } else { &m.note }));
                }
                if !m.note.is_empty() && m.class != "exact" && !cards.iter().any(|(n, _)| *n == model) {
                    net.notes.push(format!("{model}: {}", m.note.trim_end_matches('.')));
                }
                cards.push((model.clone(), m.note.clone()));
                let mut p: Map<String, Value> = m.params.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
                card_temperature(&params, &env, &mut p);
                for (k, v) in inst {
                    p.insert(k, num(v));
                }
                // (0 is the default)
                for k in ["cjs", "iss", "rco"] {
                    if p.get(k).and_then(|v| v.as_f64()) == Some(0.0) {
                        p.remove(k);
                    }
                }
                let ty: &'static str = match m.ty.as_str() {
                    "npn" => "npn",
                    "pnp" => "pnp",
                    "njf" => "njf",
                    _ => "pjf",
                };
                let n: Vec<usize> = nodes.iter().map(|x| idx(&mut uf, x)).collect();
                (ty, p, n, Some(model))
            }
            El::Mos { nodes, model, inst, scope, env } => {
                let (mtype, params) = f.model_params(&model, &scope, 0)?;
                if !matches!(mtype.as_str(), "NMOS" | "PMOS" | "VDMOS") {
                    return Err(format!("MOSFET {model} has a .model of type {mtype}"));
                }
                // "M when its card maps through map_model": a card whose parameters do not map to a live MOSFET stays
                // out, with map_model's reason
                let m = crate::map::map_model(&mtype, &mtype.to_ascii_lowercase(), &params, &env);
                if m.class == "accurate-only" || m.ty.is_empty() {
                    return Err(format!("MOSFET model {model}: {}", if m.note.is_empty() { "no live part" } else { &m.note }));
                }
                if !m.note.is_empty() && m.class != "exact" && !cards.iter().any(|(n, _)| *n == model) {
                    net.notes.push(format!("{model}: {}", m.note.trim_end_matches('.')));
                }
                cards.push((model.clone(), m.note.clone()));
                let mut p: Map<String, Value> = m.params.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
                card_temperature(&params, &env, &mut p);
                for (k, v) in inst {
                    p.insert(k, num(v));
                }
                let ty: &'static str = if m.ty == "pmos" { "pmos" } else { "nmos" };
                let n: Vec<usize> = nodes.iter().map(|x| idx(&mut uf, x)).collect();
                e_variant = m.variant.clone();
                (ty, p, n, Some(model))
            }
            El::Cc { ty, a, b, vname, mut poly } => {
                while poly.len() > 1 && *poly.last().unwrap() == 0.0 {
                    poly.pop();
                }
                let (va, vb, vty, vp) = vsrc[&vname].clone();
                // the sense branch from where this source's chain ends so far to a node of its own
                let n = {
                    let c = count.entry(vname.clone()).or_insert(0usize);
                    *c += 1;
                    *c
                };
                let from = chain.get(&vname).cloned().unwrap_or(va);
                let to = format!("sense:{vname}:{n}");
                chain.insert(vname.clone(), to.clone());
                tails.retain(|t| t.0 != vname);
                tails.push((vname.clone(), to.clone(), vb, vty, vp));
                let nodes = vec![idx(&mut uf, &a), idx(&mut uf, &b), idx(&mut uf, &from), idx(&mut uf, &to)];
                let mut p = Map::new();
                if poly.len() == 2 && poly[0] == 0.0 {
                    p.insert(if ty == "cccs" { "gain" } else { "rt" }.into(), num(poly[1]));
                } else {
                    p.insert("poly".into(), json!(poly));
                }
                (ty, p, nodes, None)
            }
        };
        // a two-pin element with both ends on one node does nothing
        if nodes.len() == 2 && nodes[0] == nodes[1] {
            continue;
        }
        net.units.push(NetUnit { ty, variant: e_variant, p, pins: nodes });
        net.dmodel.push(dm);
    }
    // the end of each sense chain to the source's - node, with the source's own voltage
    for (_, from, to, ty, p) in tails {
        let (a, b) = (idx(&mut uf, &from), idx(&mut uf, &to));
        net.units.push(NetUnit { ty, variant: None, p, pins: vec![a, b] });
        net.dmodel.push(None);
    }
    // the circuit ground is index n + nodes
    let g = pins.len() + internal.len();
    for u in net.units.iter_mut() {
        for k in u.pins.iter_mut() {
            if *k == GND_IDX {
                *k = g;
            }
        }
    }
    net.nodes = internal.len();
    islands::drop_islands(&mut net);
    if net.units.is_empty() {
        return Err("the subcircuit has no live element".into());
    }
    Ok(net)
}

// ------------------------------------------------------------------------------------------------------ structure

/// Plain-words structure of the network: how its diodes sit between the pins ("2 diodes, common cathode", "bridge
/// rectifier", "ESD steering array, 4 lines") and its extras.
pub fn structure(net: &Network, names: &[String]) -> String {
    let n = net.npins;
    // the pin each diode end reaches through series resistors / inductors on otherwise unshared internal nodes
    let deg = |node: usize| net.units.iter().filter(|u| u.pins.contains(&node)).count();
    let reach = |start: usize, from_unit: usize| -> Option<usize> {
        let (mut node, mut came) = (start, from_unit);
        for _ in 0..8 {
            if node < n {
                return Some(node);
            }
            if deg(node) != 2 {
                return None;
            }
            let (k, u) = net.units.iter().enumerate().find(|(k, u)| *k != came && u.pins.contains(&node))?;
            if !matches!(u.ty, "res" | "ind" | "vdc") || u.pins.len() != 2 {
                return None;
            }
            node = if u.pins[0] == node { u.pins[1] } else { u.pins[0] };
            came = k;
        }
        None
    };
    let mut paths: Vec<(Option<usize>, Option<usize>, bool)> = vec![];
    let mut zener = 0;
    for (k, u) in net.units.iter().enumerate().filter(|(_, u)| u.ty == "diode" || u.ty == "led") {
        let (a, c) = (reach(u.pins[0], k), reach(u.pins[1], k));
        let bv = u.p.get("bv").and_then(|v| v.as_f64()).unwrap_or(f64::INFINITY);
        let z = bv < 200.0;
        zener += z as usize;
        if !paths.iter().any(|p| p.0 == a && p.1 == c) {
            paths.push((a, c, z));
        }
    }
    let nd = net.units.iter().filter(|u| u.ty == "diode" || u.ty == "led").count();
    let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let both: Vec<(usize, usize)> = paths.iter().filter_map(|p| Some((p.0?, p.1?))).collect();
    let all_pins = both.len() == paths.len();
    let mut s = if nd == 0 {
        // a network without diodes: say whether it is only passives or carries sources / controlled sources / transistors
        if net.units.iter().any(|u| !matches!(u.ty, "res" | "cap" | "ind" | "ind_matrix")) {
            "an active network".to_string()
        } else {
            "a passive network".to_string()
        }
    } else if nd == 1 {
        "1 diode".to_string()
    } else if !all_pins {
        // diodes meeting at an internal node: back-to-back pairs (zener / TVS) or a network
        let internal_pairs = net.units.iter().filter(|u| u.ty == "diode").filter(|u| u.pins.iter().any(|&p| p >= n)).count();
        if internal_pairs >= 2 && net.units.iter().filter(|u| u.ty == "diode").all(|u| {
            let (a, c) = (u.pins[0], u.pins[1]);
            a >= n && c < n || c >= n && a < n
        }) {
            format!("{nd} diodes, back-to-back through an internal node{}", if zener >= 2 { " (zener / TVS pairs)" } else { "" })
        } else {
            format!("{nd} diodes in a network with internal nodes")
        }
    } else if both.len() == 1 {
        format!("{nd} diodes in parallel ({} to {})", pin(both[0].0), pin(both[0].1))
    } else if both.len() == 2 {
        let ((a1, k1), (a2, k2)) = (both[0], both[1]);
        // two paths of several diodes each (a pair of parallel dies per path): said once
        let d = if nd == 2 { "2 diodes".to_string() } else { format!("{nd} diodes in 2 paths") };
        if k1 == k2 {
            format!("{d}, common cathode ({} and {} to {})", pin(a1), pin(a2), pin(k1))
        } else if a1 == a2 {
            format!("{d}, common anode ({} to {} and {})", pin(a1), pin(k1), pin(k2))
        } else if k1 == a2 || k2 == a1 {
            let (x, m, y) = if k1 == a2 { (a1, k1, k2) } else { (a2, k2, k1) };
            format!("{d} in series ({} to {} to {})", pin(x), pin(m), pin(y))
        } else if a1 == k2 && k1 == a2 {
            format!("{d}, antiparallel ({} and {})", pin(a1), pin(k1))
        } else {
            format!("{d}, independent ({} to {}, {} to {})", pin(a1), pin(k1), pin(a2), pin(k2))
        }
    } else {
        let cath: HashSet<usize> = both.iter().map(|p| p.1).collect();
        let anod: HashSet<usize> = both.iter().map(|p| p.0).collect();
        let pos: Vec<usize> = cath.iter().copied().filter(|c| !anod.contains(c)).collect();
        let neg: Vec<usize> = anod.iter().copied().filter(|a| !cath.contains(a)).collect();
        let mids: Vec<usize> = cath.intersection(&anod).copied().collect();
        if both.len() == 4 && pos.len() == 1 && neg.len() == 1 && mids.len() == 2 && mids.iter().all(|m| both.contains(&(*m, pos[0])) && both.contains(&(neg[0], *m))) {
            format!("bridge rectifier (AC {} and {}, + {}, - {})", pin(mids[0].min(mids[1])), pin(mids[0].max(mids[1])), pin(pos[0]), pin(neg[0]))
        } else if pos.len() == 1 && neg.len() == 1 && !mids.is_empty() && mids.iter().all(|m| both.contains(&(*m, pos[0])) && both.contains(&(neg[0], *m))) {
            format!("steering array, {} lines between rails {} and {}", mids.len(), pin(pos[0]), pin(neg[0]))
        } else if cath.len() == 1 {
            format!("{} diodes, common cathode ({})", both.len(), pin(*cath.iter().next().unwrap()))
        } else if anod.len() == 1 {
            format!("{} diodes, common anode ({})", both.len(), pin(*anod.iter().next().unwrap()))
        } else {
            format!("{nd} diodes between {} pins", cath.union(&anod).count())
        }
    };
    let count = |t: &str| net.units.iter().filter(|u| u.ty == t).count();
    let mut extra = vec![];
    for (t, w) in [("res", "R"), ("cap", "C"), ("ind", "L"), ("vdc", "V"), ("idc", "I"), ("vccs", "G"), ("vcvs", "E"), ("cccs", "F"), ("ccvs", "H"), ("bsrc", "B"), ("vpulse", "pulse V"), ("vsin", "sine V"), ("vpwl", "PWL V"), ("vswitch", "switch"), ("led", "LED"), ("npn", "NPN"), ("pnp", "PNP"), ("nmos", "NMOS"), ("pmos", "PMOS"), ("njf", "JFET"), ("pjf", "JFET"), ("tline", "T"), ("dnet", "digital network")] {
        let c = count(t);
        if c > 0 {
            extra.push(format!("{c} {w}"));
        }
    }
    if !extra.is_empty() {
        s += &format!(", with {}", extra.join(", "));
    }
    s
}

use std::collections::HashSet;

/// The record of a network: `{type: "multi", p: {}, nodes, units: [{type, variant?, p, pins}]}`.
pub fn equiv_value(net: &Network) -> Value {
    let units: Vec<Value> = net
        .units
        .iter()
        .map(|u| {
            let mut v = json!({ "type": u.ty, "p": u.p, "pins": u.pins });
            if let Some(var) = &u.variant {
                v["variant"] = json!(var);
            }
            v
        })
        .collect();
    let mut e = json!({ "type": "multi", "p": {}, "units": units });
    if net.nodes > 0 {
        e["nodes"] = json!(net.nodes);
    }
    e
}

// ------------------------------------------------------------------------------------------------------ ngspice check

pub(super) fn spnum(x: f64) -> String {
    format!("{x:e}")
}

/// The network as an ngspice subcircuit (`.subckt <name> p0 .. pn-1`), the units on their pins and internal nodes; diode
/// parameters under the ngspice names the live diode reads.
pub fn spice_subckt(net: &Network, name: &str) -> Vec<String> {
    let node = |k: usize| if k < net.npins { format!("p{k}") } else if k < net.npins + net.nodes { format!("i{}", k - net.npins) } else { "0".to_string() };
    let mut out = vec![format!(".subckt {name} {}", (0..net.npins).map(|k| format!("p{k}")).collect::<Vec<_>>().join(" "))];
    for (j, u) in net.units.iter().enumerate() {
        let n: Vec<String> = u.pins.iter().map(|&k| node(k)).collect();
        let f = |k: &str| u.p.get(k).and_then(|v| v.as_f64());
        match u.ty {
            "diode" | "led" => {
                let inst = ["area", "pj", "mult", "temp", "dtemp"];
                let mp: Vec<String> = u.p.iter().filter(|(k, _)| !inst.contains(&k.as_str())).filter_map(|(k, v)| v.as_f64().map(|x| format!("{k}={}", spnum(x)))).collect();
                out.push(format!(".model md{j} d({})", mp.join(" ")));
                let ip: Vec<String> = inst.iter().filter_map(|k| f(k).map(|x| format!("{}={}", if *k == "mult" { "m" } else { k }, spnum(x)))).collect();
                out.push(format!("d{j} {} {} md{j} {}", n[0], n[1], ip.join(" ")));
            }
            "res" => out.push(format!("r{j} {} {} {}", n[0], n[1], spnum(f("r").unwrap_or(1.0)))),
            "cap" | "ind" => {
                let k = &u.ty[..1];
                let k = if k == "i" { "l" } else { k };
                let ic = f("ic").map(|x| format!(" ic={}", spnum(x))).unwrap_or_default();
                out.push(format!("{k}{j} {} {} {}{ic}", n[0], n[1], spnum(f(k).unwrap_or(0.0))));
            }
            "ind_matrix" => {
                let l: Vec<Vec<f64>> = serde_json::from_value(u.p["l"].clone()).unwrap_or_default();
                for (a, row) in l.iter().enumerate() {
                    out.push(format!("l{j}_{a} {} {} {}", n[2 * a], n[2 * a + 1], spnum(row[a])));
                    for (b, m) in row.iter().enumerate().skip(a + 1).filter(|x| *x.1 != 0.0) {
                        out.push(format!("k{j}_{a}_{b} l{j}_{a} l{j}_{b} {}", spnum(m / (row[a] * l[b][b]).sqrt())));
                    }
                }
            }
            "vdc" => out.push(format!("v{j} {} {} dc {}", n[0], n[1], spnum(f("v").unwrap_or(0.0)))),
            "idc" => out.push(format!("i{j} {} {} dc {}", n[1], n[0], spnum(f("i").unwrap_or(0.0)))),
            "vcvs" | "vccs" => {
                let l = if u.ty == "vcvs" { 'e' } else { 'g' };
                match u.p.get("poly").and_then(|v| v.as_array()) {
                    Some(c) => out.push(format!("{l}{j} {} {} poly(1) {} {} {}", n[0], n[1], n[2], n[3], poly_text(c))),
                    None => out.push(format!("{l}{j} {} {} {} {} {}", n[0], n[1], n[2], n[3], spnum(f(if l == 'e' { "gain" } else { "gm" }).unwrap_or(0.0)))),
                }
            }
            "bsrc" => {
                let ns = f("ns").unwrap_or(0.0) as usize;
                let base = n.len() - 2 * ns;
                for k in 0..ns {
                    out.push(format!("vs{j}_{k} {} {} dc 0", n[base + 2 * k], n[base + 2 * k + 1]));
                }
                let e = u.p.get("expr").and_then(|v| v.as_str()).unwrap_or("0");
                let e = expr_nodes(e, &n, j).replace("expl(", "exp(");
                let o = if u.p.get("out").and_then(|v| v.as_str()) == Some("v") { "v" } else { "i" };
                out.push(format!("b{j} {} {} {o}={e}", n[0], n[1]));
            }
            "vpulse" | "vsin" | "vpwl" => {
                // an edge the card leaves out takes the step of the run, as it does in the vendor model beside it (NCS2200)
                let edge = |k: &str| spnum(f(k).filter(|x| *x != PULSE_EDGE).unwrap_or(0.0));
                let g = |k: &str, d: f64| f(k).unwrap_or(d);
                let (fun, t0) = match u.ty {
                    "vpulse" => (format!("pulse({} {} {} {} {} {} {})", spnum(g("v1", 0.0)), spnum(g("v2", 0.0)), spnum(g("delay", 0.0)), edge("rise"), edge("fall"), spnum(g("width", 1e30)), spnum(g("period", 1e30))), g("v1", 0.0)),
                    "vsin" if u.p.get("wave").and_then(|v| v.as_str()) == Some("exp") => {
                        (format!("exp({} {} {} {} {} {})", spnum(g("v1", 0.0)), spnum(g("v2", 0.0)), spnum(g("td1", 0.0)), spnum(g("tau1", 0.0)), spnum(g("td2", 0.0)), spnum(g("tau2", 0.0))), g("v1", 0.0))
                    }
                    "vsin" => (format!("sin({} {} {} {} {} {})", spnum(g("offset", 0.0)), spnum(g("amp", 0.0)), spnum(g("freq", 0.0)), spnum(g("delay", 0.0)), spnum(g("theta", 0.0)), spnum(g("phase", 0.0))), g("offset", 0.0)),
                    _ => {
                        let pts: Vec<String> = u.p.get("points").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|q| q.as_array()).flat_map(|q| q.iter().filter_map(|x| x.as_f64()).map(spnum).collect::<Vec<_>>()).collect()).unwrap_or_default();
                        let mut t = format!("pwl({})", pts.join(" "));
                        if let Some(r) = f("r") {
                            t += &format!(" r={}", spnum(r));
                        }
                        if let Some(d) = f("td") {
                            t += &format!(" td={}", spnum(d));
                        }
                        (t, 0.0)
                    }
                };
                out.push(format!("v{j} {} {} dc {} {fun}", n[0], n[1], spnum(f("dc").unwrap_or(t0))));
            }
            "vswitch" if f("hold") == Some(1.0) => {
                let (on, off) = (f("von").unwrap_or(1.0), f("voff").unwrap_or(0.0));
                out.push(format!(".model sw{j} sw(vt={} vh={} ron={} roff={})", spnum(0.5 * (on + off)), spnum(0.5 * (on - off)), spnum(f("ron").unwrap_or(1.0)), spnum(f("roff").unwrap_or(1e12))));
                out.push(format!("s{j} {} {} {} {} sw{j} {}", n[0], n[1], n[2], n[3], if f("ic") == Some(1.0) { "on" } else { "off" }));
            }
            "vswitch" => {
                out.push(format!(".model sw{j} vswitch(ron={} roff={} von={} voff={})", spnum(f("ron").unwrap_or(1.0)), spnum(f("roff").unwrap_or(1e6)), spnum(f("von").unwrap_or(1.0)), spnum(f("voff").unwrap_or(0.0))));
                out.push(format!("s{j} {} {} {} {} sw{j}", n[0], n[1], n[2], n[3]));
            }
            "dnet" => out.extend(digital_net::to_spice(u.p.get("net").and_then(|v| v.as_str()).unwrap_or(""), &n, j)),
            "tline" => out.push(format!("t{j} {} {} {} {} z0={} td={}", n[0], n[1], n[2], n[3], spnum(f("z0").unwrap_or(50.0)), spnum(f("td").unwrap_or(1e-9)))),
            "npn" | "pnp" | "njf" | "pjf" => {
                let inst = ["area", "mult", "temp"];
                // the engine's pjf holds VTO as the p-channel value, SPICE's card has it negated (map.rs map_jfet)
                let sign = |k: &str, x: f64| if u.ty == "pjf" && k == "vto" { -x } else { x };
                let mp: Vec<String> = u.p.iter().filter(|(k, _)| !inst.contains(&k.as_str())).filter_map(|(k, v)| v.as_f64().map(|x| format!("{k}={}", spnum(sign(k, x))))).collect();
                out.push(format!(".model mq{j} {}({})", u.ty, mp.join(" ")));
                let ip: Vec<String> = inst.iter().filter_map(|k| f(k).map(|x| format!("{}={}", if *k == "mult" { "m" } else { k }, spnum(x)))).collect();
                let l = if u.ty.ends_with("jf") { 'j' } else { 'q' };
                out.push(format!("{l}{j} {} {} {} mq{j} {}", n[0], n[1], n[2], ip.join(" ")));
            }
            "nmos" | "pmos" => {
                // the mapped MOSFET as ngspice reads it: its `.model` card (a VDMOS card keeps its type) and the instance
                // geometry / multiplier / temperature on the M line
                let mtype = if u.variant.as_deref() == Some("vdmos") { "vdmos" } else { u.ty };
                let inst = ["l", "w", "ad", "as", "pd", "ps", "nrd", "nrs", "mult", "temp", "dtemp"];
                let mp: Vec<String> = u.p.iter().filter(|(k, _)| !inst.contains(&k.as_str())).filter_map(|(k, v)| v.as_f64().map(|x| format!("{k}={}", spnum(x)))).collect();
                // a VDMOS card is n-channel unless it says otherwise (LTC6605: both outputs latched at the positive supply)
                let channel = if mtype == "vdmos" && u.ty == "pmos" { "pchan " } else { "" };
                out.push(format!(".model mq{j} {mtype}({channel}{})", mp.join(" ")));
                let ip: Vec<String> = inst.iter().filter_map(|k| f(k).map(|x| format!("{}={}", if *k == "mult" { "m" } else { k }, spnum(x)))).collect();
                out.push(format!("m{j} {} {} {} {} mq{j} {}", n[0], n[1], n[2], n[3], ip.join(" ")));
            }
            "cccs" | "ccvs" => {
                // the sense branch s+ -> s- is a 0 V source of its own
                let l = if u.ty == "cccs" { 'f' } else { 'h' };
                out.push(format!("vs{j} {} {} dc 0", n[2], n[3]));
                match u.p.get("poly").and_then(|v| v.as_array()) {
                    Some(c) => out.push(format!("{l}{j} {} {} poly(1) vs{j} {}", n[0], n[1], poly_text(c))),
                    None => out.push(format!("{l}{j} {} {} vs{j} {}", n[0], n[1], spnum(f(if l == 'f' { "gain" } else { "rt" }).unwrap_or(0.0)))),
                }
            }
            _ => {}
        }
    }
    out.push(".ends".into());
    out
}

/// A `bsrc` expression for ngspice: `v(k)` on the node of the unit's pin k, `i(s)` on its sense source `vs<j>_<s>`.
fn expr_nodes(e: &str, n: &[String], j: usize) -> String {
    let c: Vec<char> = e.chars().collect();
    let mut out = String::with_capacity(e.len() + 16);
    let mut i = 0;
    while i < c.len() {
        let is_ref = (c[i] == 'v' || c[i] == 'i') && c.get(i + 1) == Some(&'(') && (i == 0 || !(c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '_'));
        if is_ref {
            if let Some(close) = c[i..].iter().position(|&x| x == ')').map(|k| i + k) {
                let inner: String = c[i + 2..close].iter().collect();
                let ks: Vec<usize> = inner.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                if c[i] == 'v' {
                    let names: Vec<String> = ks.iter().map(|&k| n.get(k).cloned().unwrap_or_else(|| "0".into())).collect();
                    out.push_str(&format!("v({})", names.join(",")));
                } else {
                    out.push_str(&format!("i(vs{j}_{})", ks.first().copied().unwrap_or(0)));
                }
                i = close + 1;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// POLY coefficients for ngspice, at least two (a constant alone is `c 0`).
fn poly_text(c: &[Value]) -> String {
    let mut v: Vec<String> = c.iter().filter_map(|x| x.as_f64()).map(spnum).collect();
    while v.len() < 2 {
        v.push("0".into());
    }
    v.join(" ")
}

/// Pin pairs (a < b) the check sweeps: pins joined through the network (any element), at most `cap`. The full bench takes
/// the first [`MAX_PAIRS`] pairs; a reduced bench (a large network) takes `cap` pairs spread evenly over all of them.
fn pairs(net: &Network, cap: usize) -> (Vec<(usize, usize)>, usize) {
    let total = net.npins + net.nodes + 1;
    let mut comp: Vec<usize> = (0..total).collect();
    fn root(c: &mut Vec<usize>, x: usize) -> usize {
        let mut r = x;
        while c[r] != r {
            r = c[r];
        }
        c[x] = r;
        r
    }
    for u in &net.units {
        for w in u.pins.windows(2) {
            let (a, b) = (root(&mut comp, w[0]), root(&mut comp, w[1]));
            comp[a] = b;
        }
    }
    let mut out = vec![];
    for a in 0..net.npins {
        for b in a + 1..net.npins {
            if root(&mut comp, a) == root(&mut comp, b) {
                out.push((a, b));
            }
        }
    }
    // a one-pin part has no pin pair: its pin against the circuit ground (the second index is past the pins, so the bench
    // ties nothing)
    if net.npins == 1 && root(&mut comp, 0) == root(&mut comp, net.nodes + 1) {
        out.push((0, 1));
    }
    let all = out.len();
    if all > cap {
        if cap == MAX_PAIRS {
            out.truncate(cap);
        } else {
            out = (0..cap).map(|i| out[(i * all) / cap]).collect();
        }
    }
    (out, all)
}

/// The pins that ideal voltage outputs hold against the circuit ground, through one source or a chain of them (`B1 pw n`, `H n 0`).
fn driven_pins(net: &Network) -> HashSet<usize> {
    let mut on: HashSet<usize> = HashSet::from([net.npins + net.nodes]);
    // a digital output bridge drives its pin against the circuit ground
    for u in net.units.iter().filter(|u| u.ty == "dnet") {
        if let Some(n) = u.p.get("net").and_then(|v| v.as_str()).and_then(|s| bs_engine::devices::dnet::Net::parse(s, u.pins.len()).ok()) {
            on.extend(n.dac.iter().map(|d| u.pins[d.pin]));
        }
    }
    loop {
        let n = on.len();
        for u in &net.units {
            let v_out = matches!(u.ty, "vcvs" | "ccvs" | "vdc" | "vpulse" | "vsin" | "vpwl") || (u.ty == "bsrc" && u.p.get("out").and_then(|v| v.as_str()) == Some("v"));
            if v_out && (on.contains(&u.pins[0]) || on.contains(&u.pins[1])) {
                on.extend([u.pins[0], u.pins[1]]);
            }
            // a current is read across 0 V, so a pin behind it is held too (LMZ31710: a pin, two sensed currents and a 0.5 V source)
            let sensed = match u.ty {
                "bsrc" => 2 * u.p.get("ns").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                "ccvs" | "cccs" if u.pins.len() == 4 => 2,
                _ => 0,
            };
            for s in u.pins[u.pins.len() - sensed.min(u.pins.len())..].chunks_exact(2) {
                if on.contains(&s[0]) || on.contains(&s[1]) {
                    on.extend([s[0], s[1]]);
                }
            }
        }
        if on.len() == n {
            on.retain(|&k| k < net.npins);
            return on;
        }
    }
}

/// The pairs a bench can drive: a pin an ideal voltage output holds against the circuit ground (a B / E source
/// `V(PF) = ...`, a laser's light output) cannot be the grounded pin of a pair (the bench would short the source, in the
/// vendor model as well): the pair is driven from that pin instead, or left out when both are held.
fn bench_pairs(net: &Network, prs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let driven = driven_pins(net);
    let held = |k: usize| driven.contains(&k);
    // a temperature is swept against a grounded electrical pin, never the other way round
    let heat = |k: usize| net.heat.contains(&k);
    prs.into_iter().map(|(a, b)| if (held(b) && !held(a)) || (heat(b) && !heat(a) && !held(a)) { (b, a) } else { (a, b) }).filter(|&(_, b)| !held(b)).collect()
}

/// Result of [`check`]: worst DC and AC deviations and how much was compared.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    pub dc: f64,
    pub ac: f64,
    pub pairs: usize,
    pub all_pairs: usize,
    pub vmax: f64,
    /// the pair and polarity of the worst DC point
    pub worst: String,
    /// the open pins' resistance to ground in the bench (0 = 1 GOhm)
    pub shunt: f64,
    /// the source resistance the sweep ran through (ohms)
    pub bench_r: f64,
    /// pin pairs whose slope was compared 50 mV on both sides of a corner at 0 V
    pub corners: usize,
    /// pin pairs swept from rest at 0 V outwards, because the vendor model alone has two states ([`two_states`])
    pub from_rest: usize,
    /// pin pairs of a network with a digital pin that is driven and read, compared on a slow ramp ([`bidi_pins`])
    pub ramps: usize,
}

/// The box pins that are a digital output and a digital input at once. ngspice's bridge there drives nothing in a DC analysis, only
/// in a transient: a latch output swept in DC carries no current in the vendor model, whatever its state.
fn bidi_pins(net: &Network) -> Vec<usize> {
    net.units.iter().filter(|u| u.p.get("expr").and_then(|v| v.as_str()) == Some(digital_net::BIDI_I)).filter_map(|u| u.pins.first().copied()).filter(|&k| k < net.npins).collect()
}

/// Run the vendor model and the network side by side in ngspice: for each pin pair a DC sweep of +-`vmax` through the
/// bench resistance (plus a fine one over +-3 V) and a zero-bias AC sweep 1 kHz to 100 MHz, all other pins open (1 GOhm).
/// A diode part (or a network of diodes, passives and controlled sources) is swept through [`BENCH_R`] to +-`vmax` from
/// the sum of its breakdown voltages; an active network through [`ACTIVE_R`] to the smallest clamp breakdown its model
/// declares (at most `vmax_cap`). `bench_r` overrides the resistance for a convergence retry (None = the family's).
pub fn check(rig: &mut PinRig, net: &Network, shunt: f64, diode_like: bool, vmax_cap: f64, bench_r: Option<f64>) -> Result<Checked, NgFail> {
    check_from(rig, net, shunt, diode_like, vmax_cap, bench_r, None)
}

/// The job mode that compares every pin against the ground pin only, after a bench with that pin open never finished.
pub const GROUND_MODE: &str = "network-ground";

/// The pin pair whose DC sweep the vendor model alone does not solve in ngspice, its ground pin `g` open. The bench of
/// [`check`] has no reference there, whatever the network does.
fn vendor_unsolved(rig: &mut PinRig, net: &Network, g: usize, vmax: f64, r: f64) -> Result<Option<(usize, usize)>, NgFail> {
    let mut found = None;
    for (a, b) in bench_pairs(net, pairs(net, MAX_PAIRS).0).into_iter().filter(|&(a, b)| a != g && b != g) {
        rig.nodes = (0..net.npins).map(|k| if k == b { "0".to_string() } else { format!("p{k}") }).collect();
        let mut src: Vec<String> = (0..net.npins).filter(|&k| k != b).map(|k| format!("rlp{k} p{k} 0 1e9")).collect();
        src.extend(net.heat.iter().filter(|&&k| k != a && k != b).map(|k| format!("vhp{k} p{k} 0 25")));
        src.extend(["v1 s 0 dc 0".to_string(), "vmp s sp 0".into(), format!("rbp sp p{a} {r}")]);
        match rig.run("vendor dc", &src, &format!(".dc v1 {} {} {}", spnum(-vmax), spnum(vmax), spnum(vmax / 200.0))) {
            Ok(_) => {}
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {
                found = Some((a, b));
                break;
            }
        }
    }
    rig.nodes = vec!["0".into(); net.npins];
    Ok(found)
}

/// The end of the pair sweep (V).
fn sweep_end(net: &Network, diode_like: bool, vmax_cap: f64) -> f64 {
    let bvs: Vec<f64> = net.units.iter().filter(|u| u.ty == "diode" || u.ty == "led").filter_map(|u| u.p.get("bv").and_then(|v| v.as_f64())).filter(|x| x.is_finite() && *x > 0.0).collect();
    // diode parts: the series breakdown voltages; active parts: the smallest clamp (or none: 0 -> +-5 V)
    let bv = if diode_like { bvs.iter().sum::<f64>() } else { bvs.iter().copied().fold(f64::INFINITY, f64::min) };
    let bv = if bv.is_finite() { bv } else { 0.0 };
    (1.2 * bv + 3.0).clamp(5.0, vmax_cap)
}

/// [`check`], or with `ground` every other pin against that one pin only.
fn check_from(rig: &mut PinRig, net: &Network, shunt: f64, diode_like: bool, vmax_cap: f64, bench_r: Option<f64>, ground: Option<usize>) -> Result<Checked, NgFail> {
    let vmax = sweep_end(net, diode_like, vmax_cap);
    let bench_r = bench_r.unwrap_or(if diode_like { BENCH_R } else { ACTIVE_R });
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    // a large network is checked on fewer pin pairs and a shorter sweep so each ngspice run stays inside the per-run
    // timeout; the record says how many pairs were checked
    let n_units = net.units.len();
    // a large network is slow in ngspice (a 150-element behavioural model takes about 0.1 s for one DC point): it is
    // checked on fewer pin pairs (spread evenly over all of them) and one 101-point sweep instead of the wide + fine pair,
    // so each run stays inside the per-run timeout; the record says how many pairs were checked
    let pair_cap = if n_units > 200 { 6 } else if n_units > 100 { 8 } else { MAX_PAIRS };
    let (mut prs, all) = pairs(net, pair_cap);
    if let Some(g) = ground {
        prs = (0..net.npins).filter(|&k| k != g).map(|k| (k, g)).take(pair_cap).collect();
    }
    let mut sweeps: Vec<(f64, f64, f64)> = if n_units > 100 {
        vec![(-vmax, vmax, vmax / 50.0)]
    } else {
        vec![(-vmax, vmax, vmax / 200.0), (-3.0, 3.0, 0.01)]
    };
    // a digital input switches at 1.65 V: a point on that voltage itself reads 0 in one copy and 1 in the other by the last digit
    // of the sum, so the points of a digital network lie beside it
    if net.units.iter().any(|u| u.ty == "dnet") {
        for s in &mut sweeps {
            s.0 += 0.3 * s.2;
        }
    }
    let static_net = !net.units.iter().any(|u| matches!(u.ty, "cap" | "ind"));
    let sub = spice_subckt(net, "md1_equiv_net");
    let mut out = Checked { pairs: prs.len(), all_pairs: all, vmax, bench_r, ..Default::default() };
    let prs = bench_pairs(net, prs);
    out.pairs = prs.len();
    for (a, b) in prs {
        if dbg {
            eprintln!("check pair {}-{} vmax={} r={}", a + 1, b + 1, vmax, bench_r);
        }
        let mut src = sub.clone();
        let q: Vec<String> = (0..net.npins).map(|k| if k == b { "0".to_string() } else { format!("q{k}") }).collect();
        rig.nodes = (0..net.npins).map(|k| if k == b { "0".to_string() } else { format!("p{k}") }).collect();
        for &k in net.heat.iter().filter(|&&k| k != a && k != b) {
            src.push(format!("vhp{k} p{k} 0 25"));
            src.push(format!("vhq{k} q{k} 0 25"));
        }
        for k in (0..net.npins).filter(|&k| k != b) {
            // 1 GOhm (the live engine's open pin): 1 TOhm left a node held only by junctions of IS 1e-20 A singular
            src.push(format!("rlp{k} p{k} 0 {}", spnum(shunt)));
            src.push(format!("rlq{k} q{k} 0 {}", spnum(shunt)));
        }
        src.push(format!("xeq {} md1_equiv_net", q.join(" ")));
        let ac_src = |ac: bool| -> Vec<String> {
            let mut s = src.clone();
            s.push(format!("v1 s 0 dc 0{}", if ac { " ac 1" } else { "" }));
            s.push("vmp s sp 0".into());
            s.push(format!("rbp sp p{a} {bench_r}"));
            s.push("e1 t 0 s 0 1".into());
            s.push("vmq t tq 0".into());
            s.push(format!("rbq tq q{a} {bench_r}"));
            s
        };
        // the worst deviation over the sweeps, and where it is
        let dc_over = |rig: &mut PinRig, sweeps: &[(f64, f64, f64)]| -> Result<(f64, String), NgFail> {
            let (mut dc, mut worst) = (0.0_f64, String::new());
            for &(lo, hi, step) in sweeps {
                let p = rig.run("network dc", &ac_src(false), &format!(".dc v1 {} {} {}", spnum(lo), spnum(hi), spnum(step)))?;
                let (Some(ip), Some(iq)) = (p.get("i(vmp)"), p.get("i(vmq)")) else { return Err(nofail("no i(vmp) / i(vmq) in the network DC sweep")) };
                let imax = ip.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                for (k, (x, y)) in ip.iter().zip(iq).enumerate() {
                    let e = (y - x).abs() / (x.abs() + 1e-9 + 1e-6 * imax);
                    if e > dc {
                        dc = e;
                        worst = format!("pins {}-{} at {:.3} V", a + 1, b + 1, p.x.get(k).copied().unwrap_or(0.0));
                        if dbg {
                            eprintln!("  dc worst {e:.4} pins {}-{} at {:.3} V: vendor={x:.6e} network={y:.6e} imax={imax:.3e}", a + 1, b + 1, p.x.get(k).copied().unwrap_or(0.0));
                        }
                    }
                }
            }
            Ok((dc, worst))
        };
        let (mut dc, mut worst) = dc_over(rig, &sweeps)?;
        if dc > MAX_DC_ERR && two_states(rig, net, a, b, vmax, bench_r, shunt)? {
            // a triac or a latch has two currents at one voltage, and each copy may start the sweep in another state. From rest
            // at 0 V both start in the same one, and up to the ends they must agree
            let rest = [(0.0, vmax, vmax / 200.0), (0.0, -vmax, -vmax / 200.0)];
            match dc_over(rig, &rest) {
                Ok((d, w)) if d <= MAX_DC_ERR => {
                    (dc, worst) = (d, w);
                    out.from_rest += 1;
                }
                Err(e) if e.fatal || rig.dead => return Err(e),
                _ => {}
            }
        }
        // a network with a digital pin that is driven and read (its state sets the other outputs, 5446A): up and down on a slow ramp, where ngspice's bridge drives
        let ramp = dc > MAX_DC_ERR && static_net && !bidi_pins(net).is_empty();
        if ramp {
            let mut s = ac_src(false);
            let k = s.len() - 6;
            let v = |x: f64| spnum(x * vmax);
            s[k] = format!("v1 s 0 pwl(0 {} 2u {} 202u {} 402u {})", v(-1.0), v(-1.0), v(1.0), v(-1.0));
            let p = rig.run("network ramp", &s, ".tran 0.5u 402u 2u")?;
            let (Some(ip), Some(iq)) = (p.get("i(vmp)"), p.get("i(vmq)")) else { return Err(nofail("no i(vmp) / i(vmq) on the network ramp")) };
            let imax = ip.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            (dc, worst) = (0.0, String::new());
            for (k, (x, y)) in ip.iter().zip(iq).enumerate() {
                let e = (y - x).abs() / (x.abs() + 1e-9 + 1e-6 * imax);
                if e > dc {
                    dc = e;
                    worst = format!("pins {}-{} at {:.3e} s of a slow ramp", a + 1, b + 1, p.x.get(k).copied().unwrap_or(0.0));
                    if dbg {
                        eprintln!("  ramp worst {e:.4} {worst}: vendor={x:.6e} network={y:.6e} imax={imax:.3e}");
                    }
                }
            }
            out.ramps += 1;
        }
        if dc > out.dc {
            (out.dc, out.worst) = (dc, worst);
        }
        // `open`: the open pins' 1 GOhm goes to the same bias, not to ground
        let ac_at = |rig: &mut PinRig, bias: f64, open: bool| -> Result<f64, NgFail> {
            let mut s = ac_src(true);
            let k = s.len() - 6;
            s[k] = format!("v1 s 0 dc {} ac 1", spnum(bias));
            if open {
                for l in s.iter_mut().filter(|l| l.starts_with("rlp") || l.starts_with("rlq")) {
                    *l = l.replacen(" 0 ", " vopen ", 1);
                }
                s.insert(0, format!("vopen vopen 0 {}", spnum(bias)));
            }
            let p = rig.run("network ac", &s, ".ac dec 2 1k 100meg")?;
            let (Some(ip), Some(iq)) = (p.cget("i(vmp)"), p.cget("i(vmq)")) else { return Err(nofail("no i(vmp) / i(vmq) in the network AC sweep")) };
            let mag = |c: &(f64, f64)| (c.0 * c.0 + c.1 * c.1).sqrt();
            let imax = ip.iter().map(mag).fold(0.0_f64, f64::max);
            let mut worst = 0.0;
            for (k, (x, y)) in ip.iter().zip(iq).enumerate() {
                let d = mag(&(y.0 - x.0, y.1 - x.1));
                let e = d / (mag(x) + 1e-3 * imax + 1e-15);
                if e > worst {
                    worst = e;
                    if dbg {
                        eprintln!("  ac worst {e:.4} pins {}-{} at {bias} V f={:.3e}: vendor={:.6e} network={:.6e} imax={imax:.3e}", a + 1, b + 1, p.x.get(k).copied().unwrap_or(0.0), mag(x), mag(y));
                    }
                }
            }
            Ok(worst)
        };
        // the ramp has the slope of a pair without a capacitance at every voltage; ngspice's AC analysis starts from the DC point
        let mut ac = if ramp { 0.0 } else { ac_at(rig, 0.0, false)? };
        if ac > MAX_AC_ERR {
            // a law with a corner at 0 V (`if(v>0, ..)`, `max(v, 0)`) has two slopes there and no right one: the two copies
            // may take one each. On both sides of the corner there is one slope, and there they must agree
            let mut sides = ac_at(rig, CORNER_V, false)?.max(ac_at(rig, -CORNER_V, false)?);
            if sides > MAX_AC_ERR && net.npins > 2 {
                // an open pin stays at 0 V, on a corner of its own (the plate of X12AX7A while its grid is driven)
                sides = ac_at(rig, CORNER_V, true)?.max(ac_at(rig, -CORNER_V, true)?);
            }
            if sides <= MAX_AC_ERR {
                ac = sides;
                out.corners += 1;
            }
        }
        out.ac = out.ac.max(ac);
        // a network with a time function (a ripple source, a B source of `time`): the transient too, 5 V on the pair
        if let Some(stop) = time_span(net) {
            let mut s = ac_src(false);
            let k = s.len() - 6;
            s[k] = "v1 s 0 dc 5".into();
            // a large network gets fewer transient points (both copies on the same grid; the timing is the step)
            let steps = if net.units.len() > 100 { 400.0 } else { 2000.0 };
            let p = rig.run("network tran", &s, &format!(".tran {} {}", spnum(stop / steps), spnum(stop)))?;
            let mut names = vec![("i(vmp)".to_string(), "i(vmq)".to_string())];
            names.extend((0..net.npins).filter(|&k| k != b).map(|k| (format!("v(p{k})"), format!("v(q{k})"))));
            for (np, nq) in names {
                let (Some(xp), Some(xq)) = (p.get(&np), p.get(&nq)) else { return Err(nofail("no pin vectors in the network transient")) };
                let m = xp.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                for (k, (x, y)) in xp.iter().zip(xq).enumerate() {
                    let e = (y - x).abs() / (x.abs() + 1e-9 + 1e-3 * m);
                    if e > out.dc {
                        out.dc = e;
                        out.worst = format!("pins {}-{}, {np} at {:.3e} s of a 5 V transient", a + 1, b + 1, p.x.get(k).copied().unwrap_or(0.0));
                    }
                }
            }
        }
    }
    rig.nodes = vec!["0".into(); net.npins];
    Ok(out)
}

/// The vendor model alone, swept up and then down over the pair: true when the two currents differ by more than the limit, so the model has two
/// states at one voltage.
fn two_states(rig: &mut PinRig, net: &Network, a: usize, b: usize, vmax: f64, r: f64, shunt: f64) -> Result<bool, NgFail> {
    let nodes = rig.nodes.clone();
    rig.nodes = (0..net.npins).map(|k| if k == b { "0".to_string() } else { format!("p{k}") }).collect();
    let mut src: Vec<String> = net.heat.iter().filter(|&&k| k != a && k != b).map(|k| format!("vhp{k} p{k} 0 25")).collect();
    src.extend((0..net.npins).filter(|&k| k != b).map(|k| format!("rlp{k} p{k} 0 {}", spnum(shunt))));
    src.extend(["v1 s 0 dc 0".to_string(), "vmp s sp 0".into(), format!("rbp sp p{a} {r}")]);
    let mut runs = vec![];
    for (lo, hi) in [(-vmax, vmax), (vmax, -vmax)] {
        match rig.run("vendor dc", &src, &format!(".dc v1 {} {} {}", spnum(lo), spnum(hi), spnum((hi - lo) / 400.0))) {
            Ok(p) => runs.push(p.get("i(vmp)").map(|i| i.to_vec()).unwrap_or_default()),
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => break,
        }
    }
    rig.nodes = nodes;
    let [up, down] = &runs[..] else { return Ok(false) };
    let m = up.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    Ok(up.len() == down.len() && up.iter().zip(down.iter().rev()).any(|(x, y)| (y - x).abs() / (x.abs() + 1e-9 + 1e-6 * m) > MAX_DC_ERR))
}

/// The transient span of a network with a time function: five periods of its slowest source (a PWL: its last point and as
/// long again), 20 us for a B source of `time`; None for a network without one.
fn time_span(net: &Network) -> Option<f64> {
    let mut span: Option<f64> = None;
    for u in &net.units {
        let f = |k: &str| u.p.get(k).and_then(|v| v.as_f64());
        let t = match u.ty {
            "vpulse" => f("period").filter(|p| *p < 1e20).map(|p| 5.0 * p + f("delay").unwrap_or(0.0)).or_else(|| Some(2.0 * (f("delay").unwrap_or(0.0) + f("rise").unwrap_or(0.0) + f("fall").unwrap_or(0.0) + f("width").filter(|w| *w < 1e20).unwrap_or(0.0)))),
            "vsin" if u.p.get("wave").and_then(|v| v.as_str()) == Some("exp") => Some(2.0 * (f("td2").unwrap_or(0.0) + 3.0 * f("tau2").unwrap_or(0.0))),
            "vsin" => f("freq").map(|fr| 5.0 / fr + f("delay").unwrap_or(0.0)),
            "vpwl" => u.p.get("points").and_then(|v| v.as_array()).and_then(|a| a.last()).and_then(|q| q.get(0)).and_then(|t| t.as_f64()).map(|t| 2.0 * t + f("td").unwrap_or(0.0)),
            "bsrc" if u.p.get("expr").and_then(|v| v.as_str()).is_some_and(|e| e.contains("time")) => Some(20e-6),
            _ => None,
        };
        if let Some(t) = t.filter(|t| t.is_finite() && *t > 0.0) {
            span = Some(span.map_or(t, |s: f64| s.max(t)));
        }
    }
    span.map(|s| s.clamp(1e-6, 10e-3))
}

// ------------------------------------------------------------------------------------------------------ powered bench

/// What a named pin is on the powered bench.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinRole {
    /// An input: +1 non-inverting / first, -1 inverting / second, 0 unsigned (the bench alternates it).
    Input(i8),
    /// An output: 10 kOhm to ground.
    Output,
    /// Any other pin: mid-supply through 10 kOhm.
    Bias,
}

/// The input sign a pin name gives: Some(+1) non-inverting / first, Some(-1) inverting / second, Some(0) an unsigned
/// input, None when the name is not an input. A differential pair is named IN+ / IN- (INP / INN, IP / IM, VIP / VIM,
/// VINP / VINN ...); unsigned inputs (A, B, EN, FB, TRIG ...) are inputs too and alternate on the bench so the AC point
/// set excites them differentially.
fn input_sign(name: &str) -> Option<i8> {
    let u: String = name.trim().to_ascii_uppercase().chars().filter(|c| !c.is_whitespace()).collect();
    let u = u.as_str();
    let inv = ["IN-", "INN", "-IN", "INV", "IM", "VIM", "VIN-", "VINN", "-VIN", "INVERTING", "INA-", "INB-", "IN-1", "IN-2"];
    if inv.contains(&u) || u.ends_with("-IN") || u.ends_with("IN-") || (u.starts_with('-') && u.ends_with("IN")) {
        return Some(-1);
    }
    let non = ["IN+", "INP", "+IN", "IP", "VIP", "VIN+", "VINP", "+VIN", "NONINV", "NONINVERTING", "INA+", "INB+", "IN+1", "IN+2"];
    if non.contains(&u) || u.ends_with("+IN") || u.ends_with("IN+") || (u.starts_with('+') && u.ends_with("IN")) {
        return Some(1);
    }
    const INPUTS: &[&str] = &[
        "IN", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "S", "T", "R", "INA", "INB", "INC", "IND", "IN1", "IN2", "IN3", "IN4", "IN5", "IN6", "IN7", "IN8", "I1", "I2", "I3", "I4", "I5", "I6", "I7", "I8",
        "1A", "1B", "1C", "2A", "2B", "2C", "3A", "3B", "3C", "4A", "4B", "4C", "A1", "B1", "C1", "D1", "A2", "B2", "C2", "D2", "EN", "ENABLE", "EN_UVLO", "SHDN", "STBY", "CLK", "CLKIN", "OE", "OEB", "OEZ", "OEN", "MODE", "FB", "ADJ",
        "VCM", "VEN", "BIAS", "TRIG", "THRES", "RESET", "RST", "CONT", "RT", "CT", "SS", "SS/TRK", "RON", "RON_SD", "SYNC", "PS_SYNC", "HIN", "LIN", "INH", "INL", "PWM", "PWMH", "PWML", "TRIGGER", "THRESHOLD", "ON/BYP", "ON", "START", "STOP",
    ];
    INPUTS.contains(&u).then_some(0)
}

/// True when a pin name is a signal output (10 kOhm to ground on the powered bench).
fn is_output(name: &str) -> bool {
    let u: String = name.trim().to_ascii_uppercase().chars().filter(|c| !c.is_whitespace()).collect();
    let u = u.as_str();
    if ["OUT", "OUTPUT", "VOUT", "VO", "VOP", "VOM", "OUTP", "OUTN", "OUTA", "OUTB", "Y", "Q", "QB", "QN", "Z", "O", "DO", "DISCH", "PG", "PGOOD", "PGD", "STAT", "FAULT", "FLT", "ALERT", "RDY", "READY", "DONE", "VOS", "L1", "L2"]
        .contains(&u)
    {
        return true;
    }
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (u.starts_with("OUT") && digits(&u[3..])) || (u.starts_with("VOUT") && digits(&u[4..])) || (u.starts_with('Y') && digits(&u[1..])) || (u.starts_with('Q') && digits(&u[1..]))
}

/// The pin role on the powered bench, from its name.
fn pin_role(name: &str) -> PinRole {
    if let Some(sign) = input_sign(name) {
        PinRole::Input(sign)
    } else if is_output(name) {
        PinRole::Output
    } else {
        PinRole::Bias
    }
}

/// The single supply and single ground pin of a part whose pin names say so: one positive rail name and one ground /
/// negative rail name (the same rule as the other families' `supply_pins`). None when the names do not say, or say
/// several of either.
fn power_pins(names: &[String]) -> Option<(usize, usize)> {
    let mut sup: Vec<usize> = vec![];
    let mut gnd: Vec<usize> = vec![];
    for (k, n) in names.iter().enumerate() {
        match role(n) {
            Role::Supply => sup.push(k),
            Role::Ground => gnd.push(k),
            _ => {}
        }
    }
    if sup.len() == 1 && gnd.len() == 1 {
        Some((sup[0], gnd[0]))
    } else {
        None
    }
}

/// The family's normal supply voltage: the logic family's supply for a logic part (5 V, 3.3 V for the LV / LVC /
/// ALVC / LCX names, 1.8 V for AUC), 5 V for every other kind.
fn supply_voltage(mpn: &str) -> f64 {
    super::logic_family(mpn).1
}

/// The supplies of a part: its row in the supply table, else its pin names ([`power_pins`]).
fn rails(id: &str, mpn: &str, names: &[String]) -> Option<Rails> {
    match supply::need(id) {
        Some(Need::Supply(r)) => Some(r.clone()),
        Some(Need::None | Need::Unknown) => None,
        None => power_pins(names).map(|(s, g)| Rails::plain(s, g, supply_voltage(mpn))),
    }
}

/// The powered benches of an op-amp or comparator without a row in the supply table: its supplies, and its two inputs
/// driven. The pin order is the one the header or the pin names state, else the likely ones, in turn. Each order runs on the
/// supplies the op-amp family tries first.
fn amplifier_rails(job: &EquivJob, names: &[String]) -> Vec<Rails> {
    let (orders, supplies) = amplifier_orders(job, names);
    orders.iter().flat_map(|o| supplies.iter().take(2).filter_map(|v| rails_of_roles(o, *v, false))).collect()
}

/// [`amplifier_rails`], then the benches after them: a shut-down pin at the negative supply (MAX9918: `SHDN` stops the part when
/// high), and the class's other supplies (MCP6N11 is a 5 V part).
fn more_amplifier_rails(job: &EquivJob, names: &[String]) -> Vec<Rails> {
    let (mut orders, supplies) = amplifier_orders(job, names);
    let mut out = amplifier_rails(job, names);
    // the core roles of named pins leave a shut-down pin out
    for o in &mut orders {
        for (r, name) in o.iter_mut().zip(names) {
            if *r == "x" && crate::ic::name_role(name, crate::bench::Class::Opamp) == Some("en") {
                *r = "en";
            }
        }
    }
    for v in &supplies {
        for o in &orders {
            for r in [rails_of_roles(o, *v, false), rails_of_roles(o, *v, true)].into_iter().flatten() {
                if !out.contains(&r) {
                    out.push(r);
                }
            }
        }
    }
    // the part in its application first
    let links = crate::ic::application_links(&crate::ic::pin_labels(&crate::ic::header_comments_at(&job.path, job.line), names));
    if !links.is_empty() {
        out = out.iter().map(|r| Rails { links: links.clone(), ..r.clone() }).chain(out.iter().cloned()).collect();
    }
    out
}

/// The pin orders and the supplies of an amplifier's powered benches, the likeliest first.
#[allow(clippy::type_complexity)]
fn amplifier_orders(job: &EquivJob, names: &[String]) -> (Vec<Vec<&'static str>>, Vec<(f64, f64)>) {
    let class = match job.kind.as_str() {
        "opamp" => crate::bench::Class::Opamp,
        "comparator" => crate::bench::Class::Comparator,
        _ => return Default::default(),
    };
    if supply::need(&job.id).is_some() {
        return Default::default();
    }
    let header = crate::ic::header_comments_at(&job.path, job.line);
    let body = crate::ic::body_comments_at(&job.path, job.line);
    let named = || crate::ic::named_core_roles(names, class).map(|r| r.into_iter().map(|x| x.unwrap_or("x")).collect::<Vec<_>>());
    let orders = match crate::ic::stated_pin_roles(&header, names, class).or_else(named) {
        Some(r) => vec![r],
        None => crate::ic::role_candidates_from_text(&job.mpn, class, names, &header, &body).into_iter().take(3).collect(),
    };
    (orders, crate::ic::opamp_supply_order(&job.mpn, &header))
}

/// The powered bench of a pin order (`inp`, `inn`, `vp`, `vn`, `gnd`, `en`), the `en` pins at the positive supply or, with `low`, at the
/// negative one. None without both inputs and both supplies.
fn rails_of_roles(roles: &[&str], (vp, vn): (f64, f64), low: bool) -> Option<Rails> {
    let at = |r: &str| roles.iter().enumerate().filter(|(_, x)| **x == r).map(|(k, _)| k).collect::<Vec<usize>>();
    let (inp, inn, pos, neg) = (at("inp"), at("inn"), at("vp"), at("vn"));
    if inp.is_empty() || inn.is_empty() || pos.is_empty() || neg.is_empty() {
        return None;
    }
    let held = at("en").iter().map(|k| (*k, if low { vn } else { vp })).collect();
    let mut r = Rails { rails: pos.iter().map(|k| (*k, vp)).collect(), grounds: at("gnd"), driven: vec![inp[0], inn[0]], held, output: at("out").first().copied(), links: vec![], tight: false };
    if vn == 0.0 {
        r.grounds.extend(neg);
    } else {
        r.rails.extend(neg.iter().map(|k| (*k, vn)));
    }
    Some(r)
}

/// What the powered comparison measured: the supply voltage and the worst relative deviations on the powered bench,
/// each against the 2 % limit of [`MAX_POWERED_ERR`].
#[derive(Clone, Debug, Default)]
pub struct Powered {
    pub vs: f64,
    pub supply: String,
    pub ground: String,
    pub pins: usize,
    /// worst pin-voltage deviation (fraction; 2 % limit)
    pub v: f64,
    /// worst supply-current deviation (fraction; 2 % limit)
    pub i: f64,
    /// worst AC-point deviation (fraction; 2 % limit)
    pub ac: f64,
    /// the worst of the three, in words
    pub worst: String,
    /// inputs driven low and high: 0 when the bench holds them at mid-supply
    pub driven: usize,
    /// the supply voltages, in the order of the supply names
    pub volts: String,
    /// what moved in the vendor model between the runs of driven inputs
    pub moved: Option<String>,
    /// an amplifier's output moved with them
    pub answers: bool,
}

impl Powered {
    /// Worst raw deviation (fraction; [`MAX_POWERED_ERR`] applies).
    pub fn worst_raw(&self) -> f64 {
        self.v.max(self.i).max(self.ac)
    }

    /// The inputs were driven and nothing answered: the part was off, so the comparison proves nothing.
    pub fn idle(&self) -> bool {
        self.driven > 0 && self.moved.is_none()
    }
}

/// One powered comparison of the vendor model and the network: the supply pins at their voltages, the ground pins at
/// 0 V, every input at mid-supply (+10 mV on a non-inverting / first input, -10 mV on an inverting / second one,
/// alternating on unsigned inputs) through 1 kOhm, every output on 10 kOhm to ground, every other pin at mid-supply
/// through 10 kOhm. One operating point compares every pin voltage and the supply currents; one AC point (1 kHz, the
/// inputs excited) compares them too. Rails with driven inputs run the comparison with those inputs all low, all high and
/// alternating both ways; when nothing answers, again with the other pins apart from mid-supply, so that an analog switch or
/// a multiplexer has a voltage to switch. Err when ngspice produced no result.
pub fn powered_check(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails) -> Result<Powered, NgFail> {
    if rails.driven.is_empty() {
        return powered_state(rig, net, names, rails, &[], None).map(|r| r.0);
    }
    let mut out = powered_driven(rig, net, names, rails, None)?;
    // any two of 32 pins are at different voltages in one of these rounds; every round counts, the worst is the result
    for bit in 0..5 {
        if !out.idle() {
            break;
        }
        let q = powered_driven(rig, net, names, rails, Some(bit))?;
        let (moved, answers) = (q.moved.clone(), q.answers);
        let worse = if q.worst_raw() > out.worst_raw() { q } else { out };
        out = Powered { moved, answers, ..worse };
    }
    Ok(out)
}

/// [`powered_check`], and once more with narrow tolerances ([`supply::TIGHT`]) when it is over its limit: AD8040's clamps of 1 mohm carry
/// amperes that ngspice's own tolerances leave open.
fn powered_twice(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails) -> Result<Powered, NgFail> {
    let p = powered_check(rig, net, names, rails)?;
    if p.worst_raw() <= MAX_POWERED_ERR || rails.tight {
        return Ok(p);
    }
    match powered_check(rig, net, names, &Rails { tight: true, ..rails.clone() }) {
        Err(e) if e.fatal || rig.dead => Err(e),
        r => Ok(r.unwrap_or(p)),
    }
}

/// [`powered_check`] of an amplifier on the first of `benches` where the vendor model answers. None when it answers on none
/// of them: its pins are not known then. Err when no bench ran.
fn amplifier_check(rig: &mut PinRig, net: &Network, names: &[String], benches: &[Rails]) -> Result<Option<Powered>, NgFail> {
    let mut failed = None;
    let mut ran = false;
    for r in benches {
        match powered_twice(rig, net, names, r) {
            Ok(p) if !p.idle() => return Ok(Some(p)),
            Ok(_) => ran = true,
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if !ran => Err(e),
        _ => Ok(None),
    }
}

/// The runs of [`powered_check`] with driven inputs. `apart`: the other pins sit a quarter of the supply above or below
/// mid-supply, by this bit of their number.
fn powered_driven(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails, apart: Option<usize>) -> Result<Powered, NgFail> {
    let (lo, hi) = rails.levels();
    let mut runs: Vec<(Powered, Vec<f64>, Vec<f64>)> = vec![];
    for state in 0..if rails.driven.len() > 1 { 4 } else { 2 } {
        let level = |n: usize| if [false, true, n % 2 == 0, n % 2 == 1][state] { hi } else { lo };
        let at: Vec<(usize, f64)> = rails.driven.iter().enumerate().map(|(n, k)| (*k, level(n))).collect();
        runs.push(powered_state(rig, net, names, rails, &at, apart)?);
    }
    let most = |f: fn(&Powered) -> f64| runs.iter().map(|r| f(&r.0)).fold(0.0, f64::max);
    let worst = runs.iter().map(|r| &r.0).max_by(|a, b| a.worst_raw().total_cmp(&b.worst_raw())).unwrap();
    let mut out = Powered { v: most(|p| p.v), i: most(|p| p.i), ac: most(|p| p.ac), driven: rails.driven.len(), ..worst.clone() };
    // the vendor model must answer: a free pin moves by 10 % of the supply, or a supply current by 10 %
    let span = |v: Vec<f64>| (v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let wide = |x: &(f64, f64)| x.1 - x.0;
    let free = (0..net.npins).filter(|k| !rails.takes(*k) && !net.heat.contains(k)).map(|k| (k, span(runs.iter().map(|r| r.1[k]).collect())));
    let free: Vec<(usize, (f64, f64))> = free.collect();
    out.answers = free.iter().any(|x| Some(x.0) == rails.output && wide(&x.1) > 0.1 * rails.span());
    let pin = free.into_iter().max_by(|x, y| wide(&x.1).total_cmp(&wide(&y.1))).filter(|x| wide(&x.1) > 0.1 * rails.span());
    let currents = (0..rails.rails.len()).map(|n| span(runs.iter().map(|r| r.2[n]).collect()));
    let current = currents.filter(|x| wide(x) > (0.1 * x.0.abs().max(x.1.abs())).max(1e-6)).max_by(|x, y| wide(x).total_cmp(&wide(y)));
    out.moved = match (pin, current) {
        (Some((k, (a, b))), _) => Some(format!("{} moves between {a:.3} V and {b:.3} V", names.get(k).cloned().unwrap_or_else(|| format!("pin {}", k + 1)))),
        (None, Some((a, b))) => Some(format!("a supply current moves between {a:.4e} A and {b:.4e} A")),
        _ => None,
    };
    Ok(out)
}

/// One run of [`powered_check`] with the driven inputs at `levels`. Also gives the vendor model's pin voltages (0 for a
/// ground pin) and supply currents.
fn powered_state(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails, levels: &[(usize, f64)], apart: Option<usize>) -> Result<(Powered, Vec<f64>, Vec<f64>), NgFail> {
    let sub = spice_subckt(net, "md1_equiv_net");
    let vs = rails.span();
    let mid = rails.mid();
    let ground = |k: usize| rails.grounds.contains(&k);
    // each line with the copy it belongs to, for [`PinRig::run_pair`]
    let mut src: Vec<(char, String)> = vec![(' ', format!("vmid m 0 DC {}", spnum(mid)))];
    let off = if apart.is_some() { 0.25 * vs } else { 0.0 };
    src.push((' ', format!("vhi hi m DC {}", spnum(off))));
    src.push((' ', format!("vlo lo m DC {}", spnum(-off))));
    let mut n_bias = 0usize;
    for (k, v) in &rails.rails {
        src.push(('p', format!("vsp{k} p{k} 0 DC {}", spnum(*v))));
        src.push(('q', format!("vsq{k} q{k} 0 DC {}", spnum(*v))));
    }
    for k in &net.heat {
        src.push(('p', format!("vhp{k} p{k} 0 DC 25")));
        src.push(('q', format!("vhq{k} q{k} 0 DC 25")));
    }
    // a source through 1 kOhm on the pin of both parts
    let through = |src: &mut Vec<(char, String)>, k: usize, v: f64, ac: &str| {
        for (side, name) in [('p', "i"), ('q', "j")] {
            src.push((side, format!("v{name}{k} x{name}{k} 0 DC {}{ac}", spnum(v))));
            src.push((side, format!("r{name}{k} x{name}{k} {side}{k} {}", spnum(POWERED_SRC_R))));
        }
    };
    let mut n_in = 0usize;
    for k in 0..net.npins {
        if ground(k) || net.heat.contains(&k) || rails.rails.iter().any(|r| r.0 == k) {
            continue;
        }
        if let Some((n, l)) = levels.iter().enumerate().find(|(_, l)| l.0 == k) {
            through(&mut src, k, l.1, if n % 2 == 0 { " AC 1" } else { " AC 1 180" });
            continue;
        }
        if let Some(h) = rails.held.iter().find(|h| h.0 == k) {
            through(&mut src, k, h.1, "");
            continue;
        }
        match pin_role(names.get(k).map(|x| x.as_str()).unwrap_or("")) {
            PinRole::Input(sign) => {
                // an unsigned input alternates its sign, so a pair of them is excited differentially
                let sign = if sign == 0 { if n_in % 2 == 0 { 1 } else { -1 } } else { sign };
                n_in += 1;
                through(&mut src, k, mid + 0.01 * sign as f64, if sign < 0 { " AC 1 180" } else { " AC 1" });
            }
            PinRole::Output => {
                src.push(('p', format!("rlo{k} p{k} 0 {}", spnum(POWERED_LOAD_R))));
                src.push(('q', format!("rlq{k} q{k} 0 {}", spnum(POWERED_LOAD_R))));
            }
            PinRole::Bias => {
                let m = if (n_bias >> apart.unwrap_or(0)) % 2 == 0 { "hi" } else { "lo" };
                n_bias += 1;
                src.push(('p', format!("rbo{k} p{k} {m} {}", spnum(POWERED_BIAS_R))));
                src.push(('q', format!("rbq{k} q{k} {m} {}", spnum(POWERED_BIAS_R))));
            }
        }
    }
    if rails.tight {
        src.push((' ', supply::TIGHT.into()));
    }
    for (n, (a, b, r)) in rails.links.iter().enumerate() {
        for side in ['p', 'q'] {
            let node = |k: usize| if ground(k) { "0".to_string() } else { format!("{side}{k}") };
            src.push((side, format!("rln{side}{n} {} {} {}", node(*a), node(*b), spnum(*r))));
        }
    }
    src.extend(sub.into_iter().map(|l| ('q', l)));
    let nodes = |side: &str| -> Vec<String> { (0..net.npins).map(|k| if ground(k) { "0".to_string() } else { format!("{side}{k}") }).collect() };
    src.push(('q', format!("xeq {} md1_equiv_net", nodes("q").join(" "))));
    rig.nodes = nodes("p");
    let pname = |k: usize| names.get(k).cloned().unwrap_or_else(|| format!("pin {}", k + 1));
    let list = |v: Vec<String>| v.join(", ");
    let mut out = Powered {
        vs,
        volts: list(rails.rails.iter().map(|r| fmt_v(r.1)).collect()),
        supply: list(rails.rails.iter().map(|r| pname(r.0)).collect()),
        ground: if rails.grounds.is_empty() { "node 0".into() } else { list(rails.grounds.iter().map(|k| pname(*k)).collect()) },
        pins: net.npins,
        ..Default::default()
    };
    let miss = |n: &str, what: &str| nofail(&format!("no {n} in the powered {what}"));
    // operating point: every pin voltage and the supply currents
    let p = rig.run_pair("network powered", &src, ".op")?;
    let first = |n: String| p.get(&n).and_then(|v| v.first().copied());
    let mut seen = vec![0.0; net.npins];
    let mut wv = String::new();
    for k in (0..net.npins).filter(|k| !ground(*k)) {
        let (Some(x), Some(y)) = (first(format!("v(p{k})")), first(format!("v(q{k})"))) else {
            return Err(miss("a pin voltage", "operating point"));
        };
        seen[k] = x;
        let e = (y - x).abs() / (x.abs() + 0.01 * vs + 1e-6);
        if e > out.v {
            out.v = e;
            wv = format!("pin {} at {:.3} V vendor / {:.3} V network", pname(k), x, y);
        }
    }
    let mut currents = vec![];
    let mut wi = String::new();
    for (k, _) in &rails.rails {
        let (Some(iv), Some(iq)) = (first(format!("i(vsp{k})")), first(format!("i(vsq{k})"))) else {
            return Err(miss("the supply current", "operating point"));
        };
        currents.push(iv);
        let e = (iq - iv).abs() / (iv.abs() + 1e-6 + 1e-4 * iv.abs().max(iq.abs()));
        if e > out.i || wi.is_empty() {
            out.i = e;
            wi = format!("supply current {:.6e} A vendor / {:.6e} A network", iv, iq);
        }
    }
    // one AC point: every pin voltage and the supply currents at 1 kHz
    let q = rig.run_pair("network powered ac", &src, ".ac lin 1 1k 1k")?;
    let first = |n: String| q.cget(&n).and_then(|v| v.first().copied());
    let mut pairs: Vec<(usize, (f64, f64), (f64, f64))> = vec![];
    for k in (0..net.npins).filter(|k| !ground(*k)) {
        let (Some(x), Some(y)) = (first(format!("v(p{k})")), first(format!("v(q{k})"))) else {
            return Err(miss("a pin AC voltage", "AC point"));
        };
        pairs.push((k, x, y));
    }
    let mag = |c: &(f64, f64)| (c.0 * c.0 + c.1 * c.1).sqrt();
    let vmax = pairs.iter().map(|(_, x, _)| mag(x)).fold(1e-12_f64, f64::max);
    let mut wa = String::new();
    for (k, x, y) in &pairs {
        let d = mag(&(y.0 - x.0, y.1 - x.1));
        let e = d / (mag(x) + 1e-3 * vmax + 1e-9);
        if e > out.ac {
            out.ac = e;
            wa = format!("pin {} {:.4e} V vendor / {:.4e} V network (AC, 1 kHz)", pname(*k), mag(x), mag(y));
        }
    }
    for (k, _) in &rails.rails {
        let (Some(iv), Some(iq)) = (first(format!("i(vsp{k})")), first(format!("i(vsq{k})"))) else {
            return Err(miss("the supply AC current", "AC point"));
        };
        let d = mag(&(iq.0 - iv.0, iq.1 - iv.1));
        let e = d / (mag(&iv) + 1e-3 * mag(&iv).max(mag(&iq)) + 1e-12);
        if e > out.ac {
            out.ac = e;
            wa = format!("supply current {:.4e} A vendor / {:.4e} A network (AC, 1 kHz)", mag(&iv), mag(&iq));
        }
    }
    out.worst = if out.v >= out.i && out.v >= out.ac {
        format!("pin voltage ({wv})")
    } else if out.i >= out.ac {
        format!("supply current ({wi})")
    } else {
        format!("AC point ({wa})")
    };
    Ok((out, seen, currents))
}

/// The normalised bench verdict of a translated network: `err` is the worst ratio of a bench figure to its limit (pair
/// sweep DC 1 %; pair sweep AC, powered pin voltages, supply current and AC point 2 %), `max` the worst raw figure of
/// the 2 % checks, and the flag true when the live budget (ms per transient step) is exceeded. The record's `limit` is
/// 1.0, so a network is within its limit when `err <= 1.0` and it is not over the live budget.
fn bench_verdict(c: &Checked, powered: Option<&Powered>, control: Option<&drive::Driven>, live: &LiveCost) -> (f64, f64, bool) {
    let p_raw = powered.map_or(0.0, |p| p.worst_raw()).max(control.map_or(0.0, |d| d.worst_raw()));
    let max = c.ac.max(p_raw);
    let err = (c.dc / MAX_DC_ERR).max(max / MAX_AC_ERR);
    (err, max, live_over_budget(live))
}

/// The reason sentence(s) a network is over its limit, empty when it is within: the bench figures that missed their
/// limit and the live budget ("too slow live"). The sentence stays in the record's `how`, so an over-limit network is
/// kept and flagged, never silently accepted.
fn over_reason(c: &Checked, powered: Option<&Powered>, control: Option<&drive::Driven>, live: &LiveCost, over_slow: bool) -> String {
    let mut parts: Vec<String> = vec![];
    if c.dc > MAX_DC_ERR {
        parts.push(format!("pair sweep DC deviation {:.2} % (1 % limit, worst {})", c.dc * 100.0, c.worst));
    }
    if c.ac > MAX_AC_ERR {
        parts.push(format!("pair sweep AC deviation {:.2} % (2 % limit)", c.ac * 100.0));
    }
    if let Some(p) = powered {
        if p.worst_raw() > MAX_POWERED_ERR {
            parts.push(format!("powered check deviation {:.2} % (2 % limit): {}", p.worst_raw() * 100.0, p.worst));
        }
    }
    if let Some(d) = control.filter(|d| d.worst_raw() > MAX_POWERED_ERR) {
        parts.push(format!("driven check deviation {:.2} % (2 % limit): {}", d.worst_raw() * 100.0, d.worst));
    }
    if over_slow {
        parts.push(format!("too slow live: {:.3} ms per transient step against the {} ms live budget", live.ms_per_step(), fmt_ms(MAX_LIVE_MS)));
    }
    parts.join("; ")
}

/// Test hook: a mutation of the translated network before it is checked, so the planted wrong networks run through the
/// whole family path (translation, bench, live cost, record) with the vendor model unchanged.
#[cfg(test)]
thread_local! {
    static MUTATE: std::cell::RefCell<Option<fn(&mut Network)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn mutate_translated(net: &mut Network) {
    MUTATE.with(|m| {
        if let Some(f) = *m.borrow() {
            f(net);
        }
    });
}

/// A bench copy of a deck whose E / G `TABLE` cards are B sources with the same points: a PSpice TABLE joins its points
/// with straight lines, and ngspice runs the card through its pwl code model, which rounds every corner (measured on
/// ngspice 47, points (0,0) (1,2) (2,2): 1.95 at x = 1, not 2). None when no card changes. A card another card names (an
/// F, an `I(E1)`) stays as it is. A `.model` card with T_MEASURED beside T_ABS gets it as TNOM: ngspice 47 drops
/// T_MEASURED when T_ABS is there too (measured: IS 1e-4 A, both 60 C: 157 uA, not 16 uA).
fn true_bench_deck(deck: &Deck) -> Option<Deck> {
    let mut lines = logical(deck);
    let words = |l: &str| -> Vec<String> { l.to_ascii_lowercase().split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(String::from).collect() };
    let mut count: HashMap<String, usize> = HashMap::new();
    for l in &lines {
        for w in words(l).into_iter().collect::<HashSet<_>>() {
            *count.entry(w).or_insert(0) += 1;
        }
    }
    // the same card name in two subcircuits is no reference to it
    let mut heads: HashMap<String, usize> = HashMap::new();
    for l in &lines {
        *heads.entry(l.split_whitespace().next().unwrap_or("").to_ascii_lowercase()).or_insert(0) += 1;
    }
    let mut changed = false;
    for l in lines.iter_mut() {
        let low = l.to_ascii_lowercase();
        if low.starts_with(".model") && low.contains("t_abs") && !low.contains("tnom") {
            if let Some(k) = low.find("t_measured") {
                l.replace_range(k..k + "t_measured".len(), "tnom");
                changed = true;
            }
            continue;
        }
        if !l.starts_with(['e', 'E', 'g', 'G']) {
            continue;
        }
        let mut toks = crate::deck::inst_tokens(l);
        split_node_pairs(&mut toks);
        if toks.len() < 4 || !toks[3].to_ascii_lowercase().starts_with("table") {
            continue;
        }
        let name = toks[0].to_ascii_lowercase();
        let own: String = words(&name).into_iter().next().unwrap_or_default();
        if own != name || count.get(&own) != heads.get(&name) {
            continue;
        }
        let txt = toks[3..].join(" ");
        let Some((x, pts)) = table_parts(txt[5..].trim_start()) else { continue };
        let x = x.trim();
        let x = x.strip_prefix('{').and_then(|t| t.strip_suffix('}')).unwrap_or(x);
        let pts: Vec<String> = pts
            .iter()
            .map(|p| {
                let (neg, t) = p.strip_prefix('-').map_or((1.0, p.trim_start_matches('+')), |t| (-1.0, t));
                expr_number(t).map_or(p.clone(), |v| spnum(neg * v))
            })
            .collect();
        *l = format!("btab_{} {} {} {}={}", toks[0], toks[1], toks[2], if name.starts_with('e') { "v" } else { "i" }, crate::expr::table_expr(x, &pts));
        changed = true;
    }
    changed.then(|| Deck { origin: vec![None; lines.len()], lines, ..deck.clone() })
}

/// The network family: translate, check against the vendor model, and the record. Ok(None) with `why` when the subcircuit
/// is not a network of live primitives or the check does not agree.
pub fn try_network(job: &EquivJob, rig: &mut PinRig, names: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    if job.mode != "nport" {
        if let Some(deck) = true_bench_deck(rig.deck) {
            let mut own = PinRig { deck: &deck, mode: rig.mode, model: rig.model.clone(), nodes: rig.nodes.clone(), timeout: rig.timeout, dead: rig.dead, params: rig.params.clone(), gentle: false };
            let r = try_network_on(job, &mut own, names, why);
            rig.dead = own.dead;
            // the exact corners may not converge where the rounded ones do: then the deck as ngspice reads it is the reference
            let ran = !matches!(&r, Ok(None) if why.as_deref().is_some_and(|w| w.starts_with("network-run"))) && !matches!(&r, Err(e) if !e.fatal);
            if ran || rig.dead {
                return r;
            }
        }
    }
    try_network_on(job, rig, names, why)
}

fn try_network_on(job: &EquivJob, rig: &mut PinRig, names: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    // the retry of a job whose ngspice died or hung (equiv.rs retry_as_nport) goes straight to the N-port
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    if dbg {
        eprintln!("network[{}]: enter mode={} kind={} pins={}", job.id, job.mode, job.kind, names.len());
    }
    if job.mode == "nport" {
        return Ok(None);
    }
    #[allow(unused_mut)]
    let mut net = match translate_in(rig.deck, &rig.model, &job.kind, rig.mode == crate::ng::Mode::Ltpsa) {
        Ok(n) => n,
        Err(m) => {
            // every kind: the N-port sentence keeps the element or reason that stopped the network
            if dbg {
                eprintln!("network[{}]: translate error: {m}", job.id);
            }
            *why = Some(format!("network: {m}"));
            return Ok(None);
        }
    };
    net.heat = heat_pins(names);
    #[cfg(test)]
    mutate_translated(&mut net);
    if dbg {
        eprintln!("network[{}]: translated {} units, {} nodes", job.id, net.units.len(), net.nodes);
    }
    if net.npins != names.len() {
        *why = Some(format!("network: {} pins in the deck, {} in the catalog", net.npins, names.len()));
        return Ok(None);
    }
    // a network whose pins are not joined to one another has nothing to compare (and would pass a check that sweeps none)
    if pairs(&net, MAX_PAIRS).1 == 0 {
        *why = Some("network: no two pins are joined by the network".into());
        return Ok(None);
    }
    // the bench: a diode part (or a network of diodes, passives and controlled sources) keeps the diode bench (10 Ohm,
    // sweep to the sum of its breakdown voltages); an active network (an IC) runs through 1 kOhm to the smallest clamp
    // breakdown its model declares (at most MAX_IC_V, and +-5 V when the model declares none)
    let diode_kind = matches!(job.kind.as_str(), "diode" | "schottky" | "zener" | "led" | "tvs");
    // (a part compared from its ground pin is an IC, also when its network holds only MOSFETs and diodes)
    // (nor is one of MOSFETs and diodes with a supply pin: it gets the powered check)
    let rails = rails(&job.id, &job.mpn, names);
    let mosfets = net.units.iter().any(|u| matches!(u.ty, "nmos" | "pmos"));
    let powered_ic = rails.is_some() && (mosfets || matches!(supply::need(&job.id), Some(Need::Supply(_))));
    let diode_like = !powered_ic && !supplied::is_mode(&job.mode) && (diode_kind || (job.mode != GROUND_MODE && diode_bench(&net)));
    let ground_pin = rails.as_ref().and_then(|r| r.grounds.first().copied());
    let vmax_cap = if diode_like { 1500.0 } else { MAX_IC_V };
    let r_first = if diode_like { BENCH_R } else { ACTIVE_R };
    // convergence only: when the bench does not converge at the family's resistance, the same check runs once through
    // the other resistance (a lower one holds the pins stiffer, a higher one draws less current). A part that ran and
    // missed its limit is never retried at another resistance: the check stays as it is and the part is over the limit.
    let mut convergence_r = false;
    let mut held_bench: Option<held::Held> = None;
    // (the pair without a solution of the vendor model alone, the ground pin) when the pins were swept against ground only
    let mut grounded: Option<(Option<(usize, usize)>, usize)> = None;
    // the retry after a bench with the ground pin open that ngspice never finished
    if job.mode == GROUND_MODE {
        grounded = ground_pin.filter(|_| !diode_like).map(|g| (None, g));
        if grounded.is_none() {
            *why = Some("network-run: the bench did not finish in ngspice, and the part has no ground pin to compare from".into());
            return Ok(None);
        }
    }
    // the bench of an amplifier whose pair sweep, with its supplies open, did not pass
    let mut on_supplies: Option<supplied::Supplied> = None;
    let first = if supplied::is_mode(&job.mode) {
        match supplied::bench(job, rig, &net, names)? {
            Ok((c, s)) => {
                on_supplies = Some(s);
                Ok(c)
            }
            Err(m) => {
                *why = Some(format!("network-supplied: {m}"));
                return Ok(None);
            }
        }
    } else {
        check_from(rig, &net, 1e9, diode_like, vmax_cap, None, grounded.map(|g| g.1))
    };
    let mut c = match first {
        Ok(c) => c,
        Err(e) => {
            if dbg {
                eprintln!("network[{}]: check error fatal={} dead={}: {}", job.id, e.fatal, rig.dead, e.message.chars().take(120).collect::<String>());
            }
            if e.fatal || rig.dead {
                return Err(e);
            }
            let other = if (r_first - BENCH_R).abs() < 1e-9 { ACTIVE_R } else { BENCH_R };
            match check_from(rig, &net, 1e9, diode_like, vmax_cap, Some(other), grounded.map(|g| g.1)) {
                Ok(c2) => {
                    convergence_r = true;
                    c2
                }
                Err(e2) => {
                    if e2.fatal || rig.dead {
                        return Err(e2);
                    }
                    // an IC with its ground pin open (BU42xx detectors: gains of 1e4 referred to a floating pin) may have no
                    // operating point in ngspice at all. When the vendor model alone has none, the bench has no reference:
                    // the pins are then compared against the ground pin, and the powered check below must agree too
                    let mut from_ground = None;
                    if let (Some(g), false, None) = (ground_pin, diode_like, grounded) {
                        if let Some(p) = vendor_unsolved(rig, &net, g, 5.0, r_first)? {
                            match check_from(rig, &net, 1e9, diode_like, vmax_cap, None, Some(g)) {
                                Ok(c3) => {
                                    grounded = Some((Some(p), g));
                                    from_ground = Some(c3);
                                }
                                Err(e3) if e3.fatal || rig.dead => return Err(e3),
                                Err(e3) => {
                                    if dbg {
                                        eprintln!("network[{}]: check against ground: {}", job.id, e3.message.chars().take(120).collect::<String>());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(c3) = from_ground {
                        c3
                    } else {
                        let (msg, msg2) = (e.message.chars().take(110).collect::<String>(), e2.message.chars().take(110).collect::<String>());
                        match if diode_bench(&net) || grounded.is_some() { Ok(None) } else { held::check(rig, &net, names, 5.0, r_first) } {
                            Ok(Some((c3, h))) => {
                                net.held = Some(h.ground);
                                held_bench = Some(h);
                                c3
                            }
                            Err(e3) if e3.fatal || rig.dead => return Err(e3),
                            _ => {
                                *why = Some(format!("network-run: {msg} (and through {} Ohm: {msg2})", spnum(other)));
                                return Ok(None);
                            }
                        }
                    }
                }
            }
        }
    };
    // a node held only by junctions of tiny IS (Wurth's RGB LEDs, IS 1e-20 A) and 1 GOhm is all but floating: ngspice's
    // two copies then stop at points that differ by 1e-7 A. The same comparison with the open pins on 1 MOhm says whether
    // the networks differ
    if held_bench.is_none() && on_supplies.is_none() && (c.dc > MAX_DC_ERR || c.ac > MAX_AC_ERR) {
        let r_used = Some(c.bench_r);
        if let Ok(c2) = check(rig, &net, 1e6, diode_like, vmax_cap, r_used) {
            if c2.dc <= MAX_DC_ERR && c2.ac <= MAX_AC_ERR {
                c = Checked { shunt: 1e6, ..c2 };
            }
        } else if rig.dead {
            return Err(nofail("ngspice died in the network check"));
        }
    }
    if dbg {
        eprintln!("network[{}]: check dc={:.5} ac={:.5} pairs={}/{} vmax={} worst={}", job.id, c.dc, c.ac, c.pairs, c.all_pairs, c.vmax, c.worst);
    }
    if c.pairs == 0 {
        *why = Some("network: no pin pair could be driven on the bench".into());
        return Ok(None);
    }
    // a digital network: the sweeps above compare two ngspice decks at rest; this one runs the live engine itself on
    // input pulses against the vendor model
    let driven = if net.units.iter().any(|u| u.ty == "dnet") {
        let d = match digital_net::drive_check(rig, &net, names) {
            Ok(Ok(d)) => d,
            Ok(Err(m)) => {
                *why = Some(format!("network-digital: {m}"));
                return Ok(None);
            }
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("network-digital: the vendor model does not run the input pulses: {}", e.message.chars().take(110).collect::<String>()));
                return Ok(None);
            }
        };
        if dbg {
            eprintln!("network[{}]: driven {d:?}", job.id);
        }
        if d.err > MAX_AC_ERR {
            *why = Some(format!("network-digital: {} differs on input pulses: {}", pct(d.err), d.worst));
            return Ok(None);
        }
        if d.moved == 0 {
            *why = Some(format!("network-digital: no output of the vendor model moved on {} input pulses", d.samples / d.outputs.max(1)));
            return Ok(None);
        }
        Some(d)
    } else {
        None
    };
    // the powered comparison: one operating point and one AC point with the supplies on, the inputs at mid-supply
    // +-10 mV and the outputs on 10 kOhm. An active network whose pin names give one supply and one ground pin is
    // compared powered; a part without recognised supplies is checked unpowered (pair sweep only) and says so in `how`.
    // An op-amp or comparator runs with its inputs driven, on the first bench where the vendor model answers.
    // A part compared on its supplies has the same ones here, with their shut-down level and resistors (INA326).
    let rails = on_supplies.as_ref().map_or(rails, |s| (!s.amplifier).then(|| s.rails.clone()));
    let amplifier = match &on_supplies {
        Some(s) if s.amplifier => vec![s.rails.clone()],
        _ if rails.is_none() => amplifier_rails(job, names),
        _ => vec![],
    };
    let powered = if !amplifier.is_empty() {
        match amplifier_check(rig, &net, names, &amplifier) {
            Ok(p) => p,
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("network-powered: the powered bench did not run: {}", e.message.chars().take(110).collect::<String>()));
                return Ok(None);
            }
        }
    } else if diode_like {
        None
    } else if let Some(r) = &rails {
        match powered_twice(rig, &net, names, r) {
            Ok(p) => Some(p),
            Err(e) => {
                if dbg {
                    eprintln!("network[{}]: powered error fatal={} dead={}: {}", job.id, e.fatal, rig.dead, e.message.chars().take(120).collect::<String>());
                }
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("network-powered: the powered bench did not run: {}", e.message.chars().take(110).collect::<String>()));
                return Ok(None);
            }
        }
    } else {
        None
    };
    // the driven comparison: main pin through its load, control pins from off to on
    let control = drive::rows(&job.id);
    let control = if control.is_empty() {
        None
    } else {
        match drive::check(rig, &net, names, control) {
            Ok(d) => Some(d),
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("network-driven: the driven bench did not run: {}", e.message.chars().take(110).collect::<String>()));
                return Ok(None);
            }
        }
    };
    let live = match if let Some(s) = &on_supplies { supplied::live(&net, s).map_err(String::from) } else { live_cost(&net, names) } {
        Ok(l) => l,
        Err(m) => {
            if dbg {
                eprintln!("network[{}]: engine smoke error: {m}", job.id);
            }
            *why = Some(format!("network-live: {m}"));
            return Ok(None);
        }
    };
    // the normalised bench: pair sweep DC 1 %; pair sweep AC, powered pin voltages, supply current and AC point 2 %.
    // `err` is the worst ratio to its limit (the record's `limit` is 1.0), `max` the worst raw figure of the 2 % checks.
    let (err, max, over_slow) = bench_verdict(&c, powered.as_ref(), control.as_ref(), &live);
    // an IC whose supply pins nobody could establish, or that did not answer under power, is not shown to work
    // (nor a part whose control pins did nothing)
    let unproven = if let Some(i) = control.as_ref().and_then(|d| d.idle.as_deref()) {
        Some(i)
    } else if matches!(supply::need(&job.id), Some(Need::Unknown)) {
        Some("its supply pins are not known, so it was not checked under power")
    } else if powered.as_ref().is_some_and(|p| p.idle()) {
        Some("under power neither an output nor the supply current moved with the inputs")
    } else {
        None
    };
    let over = err > 1.0 || over_slow || unproven.is_some();
    if dbg {
        eprintln!(
            "network[{}]: powered {}err={:.4} max={:.5} live_step={:.4}ms over={}",
            job.id,
            powered.as_ref().map_or(String::new(), |p| format!("vs={} v={:.5} i={:.5} ac={:.5} ", fmt_v(p.vs), p.v, p.i, p.ac)),
            err,
            max,
            live.ms_per_step(),
            over
        );
    }
    let shape = structure(&net, names);
    // what runs on its vendor .model card: diodes, transistors (a network with neither is all engine primitives)
    let nd = net.units.iter().filter(|u| u.ty == "diode" || u.ty == "led").count();
    let nq = net.units.iter().filter(|u| matches!(u.ty, "npn" | "pnp" | "nmos" | "pmos" | "njf" | "pjf")).count();
    let cards = match (nd > 0, nq > 0) {
        (true, true) => ", diodes and transistors on their vendor .model cards",
        (true, false) => ", diodes on their vendor .model cards",
        (false, true) => ", transistors on their vendor .model cards",
        (false, false) => "",
    };
    let tran = time_span(&net).is_some();
    let mut detail = format!(
        "{shape}: the vendor's own network ({} element{}{}){cards}; in ngspice it matches the vendor model within {} DC ({}, +-{} V{}) and {} AC ({}1 kHz to 100 MHz)",
        net.units.len(),
        if net.units.len() == 1 { "" } else { "s" },
        if net.nodes > 0 { format!(", {} internal node{}", net.nodes, if net.nodes == 1 { "" } else { "s" }) } else { String::new() },
        pct(c.dc),
        if on_supplies.is_some() { "every pin but the supplies swept" } else { "every pin pair" },
        fmt_v(c.vmax),
        if tran { ", and a 5 V transient over its time function" } else { "" },
        pct(c.ac),
        if on_supplies.is_some() { "" } else { "zero bias, " }
    );
    if let Some(s) = &on_supplies {
        detail += &format!(" {}", s.text(names));
    }
    if c.pairs < c.all_pairs {
        detail += &format!(" ({} of {} pin pairs checked)", c.pairs, c.all_pairs);
    }
    if let Some((p, g)) = grounded {
        let g = &names[g];
        detail += &match p {
            Some((a, b)) => format!("; every pin against {g} only: with {g} open the vendor model alone has no operating point in ngspice (pins {} and {})", names[a], names[b]),
            None => format!("; every pin against {g} only: with {g} open the vendor model did not finish in ngspice"),
        };
    }
    if c.from_rest > 0 {
        detail += &format!("; {} pin pair{} swept from 0 V outwards: the vendor model alone has two states there", c.from_rest, if c.from_rest == 1 { "" } else { "s" });
    }
    if c.corners > 0 {
        detail += &format!("; {} pin pair{} compared at +-50 mV, beside a corner at 0 V", c.corners, if c.corners == 1 { "" } else { "s" });
    }
    if c.ramps > 0 {
        detail += &format!("; {} pin pair{} on a slow ramp: ngspice drives a digital pin that is output and input only over time", c.ramps, if c.ramps == 1 { "" } else { "s" });
    }
    if let Some(h) = &held_bench {
        detail += &format!("; {}", h.text(names));
    }
    let sized = if on_supplies.is_some() { 0 } else { net.units.len() };
    if sized > 200 {
        detail += "; a large network is checked on 6 pin pairs with one 101-step sweep";
    } else if sized > 100 {
        detail += "; a large network is checked on 8 pin pairs with one 101-step sweep";
    }
    if c.shunt == 1e6 {
        detail += " (compared with the open pins on 1 MOhm: on 1 GOhm a node held only by its junctions floats)";
    }
    if convergence_r {
        detail += &format!("; the {} Ohm bench did not converge, so the same check ran through {} Ohm", spnum(r_first), spnum(c.bench_r));
    }
    // the powered comparison, with its numbers; a part without recognised supplies says "unpowered check"
    match &powered {
        Some(p) => {
            detail += &format!(
                "; powered check at {} V on {} ({}, outputs on 10 kOhm, other pins at mid-supply): worst pin voltage {}, supply current {}, AC point {}",
                p.volts,
                p.supply,
                if p.driven > 0 { format!("{} driven input{} low and high", p.driven, if p.driven == 1 { "" } else { "s" }) } else { "inputs at mid-supply +-10 mV".into() },
                pct(p.v),
                pct(p.i),
                pct(p.ac)
            );
            if let Some(m) = &p.moved {
                detail += &format!("; {m}");
            }
        }
        None if control.is_some() => {}
        None if matches!(supply::need(&job.id), Some(Need::None)) => detail += "; unpowered check (the part needs no supply)",
        None if !amplifier.is_empty() => detail += "; the part did not answer on the powered bench, so its pins are not known: the pair sweep only",
        None if diode_like => detail += "; unpowered check (a diode part or a diode-only network: the pin sweep only)",
        None => detail += "; unpowered check (the pin names give no single supply and ground pin: the pair sweep only)",
    }
    if let Some(d) = &control {
        detail += &drive::sentence(d);
    }
    if let Some(d) = &driven {
        detail += &format!("; the live engine follows the vendor model on random input pulses{} within {} ({} inputs, {} of {} outputs moved, {} samples)", if d.levels.0 < 0.0 { format!(" between {} and {} V", d.levels.0, d.levels.1) } else { String::new() }, pct(d.err), d.inputs, d.moved, d.outputs, d.samples);
    }
    // the live run: counts only. The times are this machine's, a record must be the same on every run; they go to the
    // debug log. A live transient that stops is a note, not a rejection (the operating-point smoke is the live gate)
    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
        eprintln!("network[{}]: live {} ms/op, {} ms/step, {:.2e} s/s simulated", job.id, fmt_ms(live.ms_per_op()), fmt_ms(live.ms_per_step()), live.rate());
    }
    detail += &match live.steps {
        0 => format!("; live engine: {} operating points, no transient ({})", live.ops, live.tran_note.as_deref().unwrap_or("no step ran")),
        n => format!("; live engine: {} operating points, {n} transient steps", live.ops),
    };
    if let Some((found, tried)) = live.open {
        detail += &format!("; with its supplies open the live engine finds {found} of {tried} operating points");
    }
    // the operating point needed the engine's rshunt-like gmin-shunt: say so, so a floating node is never hidden
    if live.shunt {
        detail += "; the live engine needed 1 nS from every node to ground (like ngspice rshunt) for the operating point: a node of the network has no DC path";
    }
    // over its limit (bench or live budget): a real candidate that misses its limit; the reason and the numbers stay in
    // the record so it is never silently accepted as a live equivalent
    let mut why_over = over_reason(&c, powered.as_ref(), control.as_ref(), &live, over_slow);
    if let Some(u) = unproven {
        why_over = if why_over.is_empty() { u.into() } else { format!("{why_over}; {u}") };
    }
    if !why_over.is_empty() {
        detail += &format!("; over the limit: {why_over}");
    }
    if !net.notes.is_empty() {
        detail += &format!(". {}", net.notes.join(". "));
    }
    // the user text: short (HowText: source and key figures, at most HOW_MAX characters); the full bench text is `detail`
    let mut ht = HowText::new("Measured on the vendor model");
    ht.figure(format!("the vendor's own network, {} element{}", net.units.len(), if net.units.len() == 1 { "" } else { "s" }));
    ht.figure(format!("DC {}, AC {}", pct(c.dc), pct(c.ac)));
    match &powered {
        Some(p) => ht.figure(format!("powered check at {} V on {}", p.volts, p.supply)),
        None if control.is_some() => ht.figure("driven check"),
        None => ht.figure("unpowered check"),
    };
    if driven.is_some() {
        ht.figure("input pulse check");
    }
    if over {
        ht.figure("over the limit");
    } else if tran {
        ht.figure("5 V transient check");
    }
    let how = ht.how();
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "network".into(),
        equiv: Some(equiv_value(&net)),
        err: sig(err),
        max: sig(max),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: over,
        how,
        detail,
        ..Default::default()
    }))
}

/// The network family for a two-terminal subcircuit (`bspice models equiv`, the default family): the vendor's own
/// network, checked the same way as a multi-pin one. Called for a two-terminal model the passive / diode fits rejected
/// (`equiv.rs`). `None` with `why` set when the model is not a network of live primitives or misses the limits.
pub fn try_two_terminal(job: &EquivJob, deck: &Deck, mode: crate::ng::Mode, model: &str, timeout: std::time::Duration, dead: &mut bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let lib = read_deck(deck);
    let Some(sub) = lib.subs.get(&model.to_ascii_lowercase()) else { return Ok(None) };
    let pins = sub.pins.clone();
    let mut rig = PinRig { deck, mode, model: model.to_string(), nodes: vec!["0".into(); pins.len()], timeout, dead: *dead, params: vec![], gentle: false };
    let r = try_network(job, &mut rig, &pins, why);
    *dead |= rig.dead;
    match r? {
        Some(o) => match two_pin_record(o, &pins) {
            Some(o) => Ok(Some(o)),
            None => {
                *why = Some("network: a two-terminal part with an N.C. pin the network connects".into());
                Ok(None)
            }
        },
        None => Ok(None),
    }
}

/// A two-terminal network record placed on a two-pin part: when the subcircuit has N.C. pins, the unit pin indices are
/// moved from the subcircuit's pins to the two signal pins (and the ground / internal nodes after them). None when the
/// network connects a pin that is not one of the two signal pins.
fn two_pin_record(mut o: EquivOut, pins: &[String]) -> Option<EquivOut> {
    let sig = crate::equiv::signal_pins(pins);
    if pins.len() == 1 || (pins.len() == 2 && sig == [0, 1]) {
        return Some(o);
    }
    if sig.len() != 2 {
        return None;
    }
    let npins = pins.len();
    let nodes = o.equiv.as_ref()?.get("nodes").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let units = o.equiv.as_mut()?.get_mut("units")?.as_array_mut()?;
    for u in units.iter_mut() {
        let arr = u.get_mut("pins")?.as_array_mut()?;
        for p in arr.iter_mut() {
            let k = p.as_u64()? as usize;
            let nk = if k == sig[0] {
                0
            } else if k == sig[1] {
                1
            } else if k < npins {
                return None;
            } else if k < npins + nodes {
                2 + (k - npins)
            } else if k == npins + nodes {
                2 + nodes
            } else {
                return None;
            };
            *p = json!(nk);
        }
    }
    Some(o)
}

/// What the live engine cost for a network: the operating points of the smoke bench and the transient step cost (both
/// in bs-engine, the code the WASM live view runs), as wall time.
#[derive(Clone, Debug, Default)]
pub struct LiveCost {
    pub ops: usize,
    /// wall time of the operating-point smoke (ms)
    pub ms: f64,
    /// transient steps timed on the live bench (0 = no transient step ran)
    pub steps: usize,
    /// wall time of those steps (ms)
    pub step_ms: f64,
    /// simulated seconds those steps advanced
    pub sim: f64,
    /// why the transient was not timed (None when it ran): a bench that over-drives a part can stop the stepper; the
    /// operating-point smoke is the live gate, so the transient is a measurement, not a rejection
    pub tran_note: Option<String>,
    /// the operating-point smoke needed the engine's gmin-shunt (W_GMIN_SHUNT): a node has no DC path (a floating
    /// internal node of the translated network, or a floating net)
    pub shunt: bool,
    /// for a network compared on its supplies: operating points found and tried with the supplies open
    pub open: Option<(usize, usize)>,
}

impl LiveCost {
    /// Wall time of one engine operating point on the smoke bench (ms).
    pub fn ms_per_op(&self) -> f64 {
        if self.ops > 0 {
            self.ms / self.ops as f64
        } else {
            0.0
        }
    }
    /// Wall time of one live transient step on the smoke bench (ms).
    pub fn ms_per_step(&self) -> f64 {
        if self.steps > 0 {
            self.step_ms / self.steps as f64
        } else {
            0.0
        }
    }
    /// Simulated seconds per wall second of the timed steps (flat-out rate).
    pub fn rate(&self) -> f64 {
        if self.step_ms > 0.0 {
            self.sim / (self.step_ms / 1000.0)
        } else {
            0.0
        }
    }
}

/// True when a transient step time is over the live budget (`limit`, ms per step; 0 = report only).
pub fn over_live_budget(ms_per_step: f64, limit: f64) -> bool {
    limit > 0.0 && ms_per_step.is_finite() && ms_per_step > limit
}

/// True when the live budget ([`MAX_LIVE_MS`], ms per transient step) is exceeded. The release engine is judged; a
/// debug build only reports its timing, because the debug engine is several times slower than the WASM live view. A
/// budget of 0 is report only.
pub fn live_over_budget(live: &LiveCost) -> bool {
    !cfg!(debug_assertions) && live.steps > 0 && over_live_budget(live.ms_per_step(), MAX_LIVE_MS)
}

/// The live smoke circuit: the network `U` with pin `a` driven from `IN` through 1 kOhm and pin `b` on ground, every
/// other pin on 1 MOhm to ground. `sine` drives it with a 1 kHz, 5 V sine (the transient bench, `sim.dt` 1 us and the
/// default 1 ms/s timebase); otherwise with a DC source at `dc` volts (the operating-point smoke).
fn smoke_doc(net: &Network, equiv: &Value, a: usize, b: usize, sine: bool, dc: f64) -> Value {
    let pinout: Vec<String> = (0..net.npins).map(|k| format!("P{k}:l")).collect();
    let mut parts: Vec<Value> = vec![];
    let mut labels: Vec<Value> = vec![];
    let mut x = 0;
    let mut place = |id: &str, ty: &str, nets: Vec<String>, p: Value, parts: &mut Vec<Value>, labels: &mut Vec<Value>| {
        let mut pins = vec![];
        for n in &nets {
            x += 2;
            let pt = json!([x, 0]);
            if n == "0" {
                parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [pt.clone()]}));
            } else {
                labels.push(json!({"name": n, "at": pt.clone()}));
            }
            pins.push(pt);
        }
        parts.push(json!({"id": id, "type": ty, "pins": pins, "p": p}));
    };
    if sine {
        place("V1", "vsin", vec!["IN".into(), "0".into()], json!({"amp": 5.0, "freq": 1000.0, "offset": 0.0}), &mut parts, &mut labels);
    } else {
        place("V1", "vdc", vec!["IN".into(), "0".into()], json!({"v": dc}), &mut parts, &mut labels);
    }
    place("R1", "res", vec!["IN".into(), "PA".into()], json!({"r": 1000.0}), &mut parts, &mut labels);
    let pin_net = |k: usize| if k == a { "PA".to_string() } else if k == b { "0".to_string() } else { format!("Q{k}") };
    place("U", "subckt", (0..net.npins).map(pin_net).collect(), json!({"pinout": pinout.join(" "), "model": "EQUIV", "equiv": equiv.clone()}), &mut parts, &mut labels);
    for &k in net.heat.iter().filter(|&&k| k != a && k != b) {
        place(&format!("VH{k}"), "vdc", vec![format!("Q{k}"), "0".into()], json!({"v": 25.0}), &mut parts, &mut labels);
    }
    for k in (0..net.npins).filter(|&k| k != a && k != b) {
        let (to, r) = if net.held.is_some() { ("HOLD", 1e3) } else { ("0", 1e6) };
        place(&format!("RL{k}"), "res", vec![format!("Q{k}"), to.into()], json!({"r": r}), &mut parts, &mut labels);
    }
    if net.held.is_some() {
        place("VHOLD", "vdc", vec!["HOLD".into(), "0".into()], json!({"v": 5.0}), &mut parts, &mut labels);
    }
    json!({"bsc": 1, "name": "network smoke", "parts": parts, "wires": [], "labels": labels, "sim": {"dt": 1e-6, "speed": 1e-3}})
}

/// The record in the live engine: the operating point of each of up to six connected pin pairs at +-2 V through 1 kOhm,
/// the other pins on 1 MOhm, timed; and the live view's own stepper (`bs_engine::live`) on the first pair with a 1 kHz,
/// 5 V sine through 1 kOhm, timed per accepted transient step. Err names the first that fails.
pub fn live_cost(net: &Network, names: &[String]) -> Result<LiveCost, String> {
    let t0 = std::time::Instant::now();
    let mut ops = 0usize;
    let equiv = equiv_value(net);
    let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let (prs, _) = pairs(net, 6);
    let prs = net.held.map_or_else(|| bench_pairs(net, prs), |g| (0..net.npins).filter(|&k| k != g).map(|k| (k, g)).collect());
    let mut shunt = false;
    for &(a, b) in prs.iter().take(6) {
        for v in [2.0, -2.0] {
            let doc = smoke_doc(net, &equiv, a, b, false, v);
            let c = bs_engine::load(&doc.to_string()).map_err(|d| format!("the live engine refuses the record: {}", d.first().map(|d| d.message.clone()).unwrap_or_default()))?;
            let op = bs_engine::analysis::op(&c).map_err(|d| format!("the live engine finds no operating point with {v} V on pins {}-{}: {}", pin(a), pin(b), d.first().map(|d| d.message.chars().take(120).collect::<String>()).unwrap_or_default()))?;
            ops += 1;
            if op.diags.iter().any(|d| d.code == "W_GMIN_SHUNT") {
                shunt = true;
            }
            if op.node_v.iter().any(|x| !x.is_finite()) {
                return Err(format!("the live engine's operating point with {v} V on pins {}-{} is not finite", pin(a), pin(b)));
            }
        }
    }
    let mut out = LiveCost { ops, ms: t0.elapsed().as_secs_f64() * 1000.0, shunt, ..Default::default() };
    // the transient: the live view's own stepper on the first connected pair, one engine step per budget unit. A
    // transient that does not run is a note in the record, not a rejection: the operating-point smoke above is the live
    // gate, and a model whose live transient stops is still a faithful translation of its vendor model.
    if let Some(&(a, b)) = prs.first() {
        let doc = smoke_doc(net, &equiv, a, b, true, 0.0);
        let c = match bs_engine::load(&doc.to_string()) {
            Ok(c) => c,
            Err(d) => {
                out.tran_note = Some(format!("the live engine refuses the transient circuit: {}", d.first().map(|d| d.message.clone()).unwrap_or_default()));
                return Ok(out);
            }
        };
        live_steps(&c, &format!("on pins {}-{}", pin(a), pin(b)), &mut out);
    }
    Ok(out)
}

/// The live view's own stepper on a circuit, timed into `out`; a circuit that does not run is a note in it. `place` says
/// where it stopped.
fn live_steps(c: &bs_engine::Circuit, place: &str, out: &mut LiveCost) {
    let reason = |d: &Vec<bs_engine::Diag>| d.first().map(|d| d.message.chars().take(120).collect::<String>()).unwrap_or_default();
    let fail = |out: &mut LiveCost, m: String| {
        out.steps = 0;
        out.step_ms = 0.0;
        out.sim = 0.0;
        out.tran_note = Some(m);
    };
    let mut live = match bs_engine::Live::new(c) {
        Ok(l) => l,
        Err(d) => {
            fail(out, format!("the live engine cannot start a transient {place}: {}", reason(&d)));
            return;
        }
    };
    // one step per budget unit: the wall time per accepted step is the live view's own step cost
    live.set_steps_per_ms(1.0);
    // The release engine (the WASM live view's code) warms up before the timed steps: a switching model starts at
    // its initial adaptive step and its step cost and simulated rate settle after some 100 ms of wall time. A debug
    // build of a large network can take seconds per step, so it takes two untimed steps and at most 300 ms of timed
    // steps only (the live budget is judged on the release engine; a debug build only reports its timing).
    let debug = cfg!(debug_assertions);
    let (warm, timed, warm_ms, timed_ms) = if debug { (2usize, 8usize, 0.0f64, 300.0f64) } else { (400usize, 16usize, 100.0f64, 100.0f64) };
    // untimed warm-up steps, at most `warm_ms` of wall time in the release engine
    let tw = std::time::Instant::now();
    let mut warmed = 0usize;
    while warmed < warm {
        let r = live.advance(1e9, 2.0);
        if r.stopped {
            fail(out, format!("the live engine stops in a transient {place}: {}", reason(&r.diags)));
            return;
        }
        if r.steps == 0 {
            break;
        }
        warmed += r.steps as usize;
        if warm_ms > 0.0 && tw.elapsed().as_secs_f64() * 1000.0 > warm_ms {
            break;
        }
    }
    // the timed steps, at most `timed_ms` of wall time
    let t1 = std::time::Instant::now();
    let (mut steps, mut sim) = (0usize, 0.0f64);
    while steps < timed {
        let r = live.advance(1e9, 2.0);
        steps += r.steps as usize;
        sim += r.advanced;
        if r.stopped {
            if steps == 0 {
                fail(out, format!("the live engine stops in a transient {place}: {}", reason(&r.diags)));
                return;
            }
            break;
        }
        if r.steps == 0 || (timed_ms > 0.0 && t1.elapsed().as_secs_f64() * 1000.0 > timed_ms) {
            break;
        }
    }
    out.steps = steps;
    out.step_ms = t1.elapsed().as_secs_f64() * 1000.0;
    out.sim = sim;
    if steps == 0 {
        fail(out, format!("the live engine takes no transient step {place}"));
    }
}

/// The live view's own stepper on a whole circuit, timed. Err when the circuit does not start or stops.
pub fn live_cost_in(doc: &Value) -> Result<LiveCost, String> {
    let c = bs_engine::load(&doc.to_string()).map_err(|d| format!("the live engine refuses the circuit: {}", d.first().map(|d| d.message.clone()).unwrap_or_default()))?;
    let mut out = LiveCost::default();
    live_steps(&c, "in its circuit", &mut out);
    match out.tran_note.take() {
        Some(m) => Err(m),
        None => Ok(out),
    }
}

/// [`live_cost`] without the timing: the smoke test that the live engine runs the record.
pub fn engine_smoke(net: &Network, names: &[String]) -> Result<(), String> {
    live_cost(net, names).map(|_| ())
}

/// [`live_cost`] for a stored network record (`{type: "multi", units: [{type, variant?, p, pins}], nodes?}`): the record
/// is rebuilt as a [`Network`] and the live engine is timed on it (for the sample benches that read catalog records).
pub fn live_cost_record(equiv: &Value, npins: usize) -> Result<LiveCost, String> {
    let mut net = Network { npins, nodes: equiv.get("nodes").and_then(|v| v.as_u64()).unwrap_or(0) as usize, ..Default::default() };
    let units = equiv.get("units").and_then(|v| v.as_array()).ok_or("the record has no units")?;
    for u in units {
        let ty = u.get("type").and_then(|v| v.as_str()).ok_or("a unit without a type")?;
        let ty: &'static str = match ty {
            "diode" => "diode",
            "led" => "led",
            "res" => "res",
            "cap" => "cap",
            "ind" => "ind",
            "ind_matrix" => "ind_matrix",
            "vdc" => "vdc",
            "idc" => "idc",
            "vcvs" => "vcvs",
            "vccs" => "vccs",
            "cccs" => "cccs",
            "ccvs" => "ccvs",
            "bsrc" => "bsrc",
            "dnet" => "dnet",
            "vpulse" => "vpulse",
            "vsin" => "vsin",
            "vpwl" => "vpwl",
            "vswitch" => "vswitch",
            "tline" => "tline",
            "npn" => "npn",
            "pnp" => "pnp",
            "nmos" => "nmos",
            "pmos" => "pmos",
            "njf" => "njf",
            "pjf" => "pjf",
            _ => return Err(format!("the unit type `{ty}` is not a network part")),
        };
        let p: Map<String, Value> = u.get("p").and_then(|v| v.as_object()).cloned().ok_or("a unit without its parameters")?;
        let pins: Vec<usize> = u.get("pins").and_then(|v| v.as_array()).ok_or("a unit without its pins")?.iter().filter_map(|x| x.as_u64().map(|x| x as usize)).collect();
        net.units.push(NetUnit { ty, variant: u.get("variant").and_then(|v| v.as_str()).map(|s| s.to_string()), p, pins });
        net.dmodel.push(None);
    }
    live_cost(&net, &[])
}

pub(super) fn pct(x: f64) -> String {
    if x < 1e-4 {
        "0.01 %".to_string()
    } else {
        format!("{:.2} %", x * 100.0)
    }
}

/// A wall time in ms: three decimals below 1 ms, one above (a debug build of a large network takes seconds).
fn fmt_ms(x: f64) -> String {
    if x.abs() >= 1.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.3}")
    }
}

fn fmt_v(v: f64) -> String {
    if v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn deck(text: &str) -> Deck {
        let mut d = Deck::default();
        for l in text.lines() {
            d.push(l, None);
        }
        d
    }

    const MODEL: &str = ".model DS D(IS=2.5n N=1.06 RS=1.6 BV=30 IBV=10u CJO=10p M=0.33 TT=5n)";

    /// RG-62: short, 0.3 % loss, one section. A line with 40 % loss gets twenty and still agrees within the limits.
    #[test]
    fn a_line_with_loss_becomes_lossless_lines_and_resistors() {
        bs_ngspice::require_ngspice!();
        for (r, units, right) in [("0.6", 3, true), ("75", 43, true), ("75", 43, false)] {
            // the references on ground, as the converter writes it
            let text = |r: &str| format!(".subckt RG A B\nO1 A 0 B 0 ml\n.model ml ltra(r={r} l=113.1n c=13p len=1)\n.ends\n");
            let d = deck(&text(r));
            let n = translate(&deck(&text(if right { r } else { "150" })), "RG", "other").unwrap();
            assert!(!right || n.units.len() == units, "{}", n.units.len());
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "RG".into(), nodes: vec!["0".into(); 2], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
            let c = check(&mut rig, &n, 1e9, false, 30.0, None).unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(c.dc <= MAX_DC_ERR && c.ac <= MAX_AC_ERR, right, "{r}: {c:?}");
        }
    }

    /// A pin behind the current sense of a controlled source and a voltage source to ground: grounding it shorts the source.
    #[test]
    fn a_pin_behind_a_sensed_current_and_a_source_is_no_ground_of_a_pair() {
        let d = deck(".subckt P A B C\nVS A m 0\nV5 m 0 0.5\nB1 B 0 I=2*I(VS)\nR1 B C 1k\nR2 A C 10k\n.ends\n");
        let n = translate(&d, "P", "other").unwrap();
        assert!(n.units.iter().any(|u| u.ty == "bsrc" && u.p["ns"] == json!(1)), "{:?}", n.units);
        assert_eq!(driven_pins(&n), HashSet::from([0]));
        assert!(bench_pairs(&n, vec![(1, 0), (0, 2), (1, 2)]).iter().all(|&(_, b)| b != 0));
    }

    /// `PARAMS:` with its first value glued to it, after a tab, in lower case or at the end of a line: the instance's value, not the default.
    #[test]
    fn an_instance_parameter_glued_to_params_counts() {
        let dir = std::env::temp_dir().join(format!("bs-network-params-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.lib");
        let x = ["X1 A B R1K PARAMS:sur=7.2 k=2", "X2 A B R1K PARAMS: sur=3", "X3 A B R1K\tparams:sur=4", "X4 A B R1K\tPARAMS:\tsur = 5", "X5 A B R1K params:\n+ sur=6", "X6 A B R1K\n+PARAMS:sur=8", "X7 A B R1K sur=9", "X8 A B R1K"];
        std::fs::write(&file, format!(".subckt P A B\n{}\n.ends\n.subckt R1K A B PARAMS:sur=1 k=1\nR1 A B {{1k*k/sur}}\n.ends\n", x.join("\n"))).unwrap();
        let mut lib = crate::parse::Library::default();
        lib.load_file(&file);
        let d = crate::deck::closure_full(&mut lib, crate::parse::DefRef::Subckt(0));
        let n = translate(&d, "P", "other").unwrap();
        let r: Vec<f64> = n.units.iter().map(|u| u.p["r"].as_f64().unwrap()).collect();
        let want = [2000.0 / 7.2, 1000.0 / 3.0, 250.0, 200.0, 1000.0 / 6.0, 125.0, 1000.0 / 9.0, 1000.0];
        assert!(r.len() == want.len() && r.iter().zip(want).all(|(a, b)| (a / b - 1.0).abs() < 1e-9), "{r:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_dual_diode_becomes_two_engine_diodes_on_its_pins() {
        // BAT54C: anodes 1 and 2, common cathode 3
        let d = deck(&format!(".subckt BAT54C 1 2 3\nD1 1 3 DS\nD2 2 3 DS\n{MODEL}\n.ends\n"));
        let n = translate(&d, "BAT54C", "schottky").unwrap();
        assert_eq!(n.units.len(), 2);
        assert_eq!((n.units[0].ty, n.units[0].pins.clone(), n.units[1].pins.clone(), n.nodes), ("diode", vec![0, 2], vec![1, 2], 0));
        assert_eq!(n.units[0].p["is"], json!(2.5e-9));
        assert_eq!(n.units[0].p["bv"], json!(30.0));
        assert_eq!(structure(&n, &["1".into(), "2".into(), "3".into()]), "2 diodes, common cathode (1 and 2 to 3)");
        // and the live engine runs it (an operating point in every pin pair at +-2 V)
        engine_smoke(&n, &["1".into(), "2".into(), "3".into()]).unwrap();
        // FC >= 1 runs as Berkeley's 0.95 (ngspice's capacitance is infinite from VJ on), with a note
        let fc = deck(".subckt F 1 2 3\nD1 1 3 DF\nD2 2 3 DF\n.model DF D(IS=1n CJO=1p VJ=0.1 FC=1)\n.ends\n");
        let nf = translate(&fc, "F", "diode").unwrap();
        assert_eq!(nf.units[0].p["fc"], json!(0.95));
        assert!(nf.notes[0].contains("FC = 1 runs as 0.95"), "{:?}", nf.notes);
        // BAT54S series, BAT54A common anode
        let s = translate(&deck(&format!(".subckt S 1 2 3\nD1 1 3 DS\nD2 3 2 DS\n{MODEL}\n.ends\n")), "S", "diode").unwrap();
        assert_eq!(structure(&s, &["1".into(), "2".into(), "3".into()]), "2 diodes in series (1 to 3 to 2)");
        let a = translate(&deck(&format!(".subckt A 1 2 3\nD1 3 1 DS\nD2 3 2 DS\n{MODEL}\n.ends\n")), "A", "diode").unwrap();
        assert_eq!(structure(&a, &["1".into(), "2".into(), "3".into()]), "2 diodes, common anode (3 to 1 and 2)");
    }

    /// The converter writes an LTspice ideal diode as an XSPICE sidiode `A` card (LR8, MOC3052, LTC6655): it is the diode the
    /// `D` card of the vendor text gives. The current-limit numbers are ngspice's own (dll 47, Ron 1, Roff 1k, Vfwd 1,
    /// Ilimit 2, Vrev 2, Rrev 3, Revilimit 1).
    #[test]
    fn a_converted_ideal_diode_card_runs_as_the_vendors_own_diode_with_its_current_limit() {
        let card = "(ron=1 roff=1k vfwd=1 ilimit=2 vrev=2 rrev=3 revilimit=1)";
        let a = translate(&deck(&format!(".subckt X 1 2\nAD1 %gd(1 2) DI\n.model DI sidiode{card}\n.ends\n")), "X", "diode").unwrap();
        let d = translate(&deck(&format!(".subckt X 1 2\nD1 1 2 DI\n.model DI D{card}\n.ends\n")), "X", "diode").unwrap();
        assert_eq!(a.units, d.units);
        assert_eq!((a.units.len(), a.units[0].ty, a.units[0].pins.clone()), (1, "bsrc", vec![0, 1, 0, 1]));
        let prog = bs_engine::devices::bsrc::Prog::compile(a.units[0].p["expr"].as_str().unwrap(), 4, 0).unwrap();
        assert_eq!(prog.pins, vec![2, 3]);
        let (mut g, mut st, mut gs) = ([0.0; 2], vec![], vec![]);
        for (v, i) in [(5.0, 1.92809), (3.0, 1.52344), (1.5, 0.49061), (1.0, 0.001), (0.0, 0.0), (-1.0, -0.001), (-2.4, -0.13428), (-5.0, -0.76207)] {
            let x = bs_engine::devices::bsrc::eval(&prog, &[v, 0.0], 0.0, &mut g, &mut st, &mut gs);
            assert!((x - i).abs() < 1e-4 * (1.0 + 10.0 * f64::abs(i)), "{v} V: {x} A, ngspice {i} A");
        }
        // ngspice's quadratic corner jumps at Vfwd + Epsilon: still refused, with its name
        let e = translate(&deck(".subckt X 1 2\nAD1 %gd(1 2) DI\n.model DI sidiode(ron=1 roff=1k vfwd=1 epsilon=0.5)\n.ends\n"), "X", "diode").unwrap_err();
        assert!(e.contains("EPSILON"), "{e}");
        // any other XSPICE part keeps its own reason
        let o = translate(&deck(".subckt X 1 2\nA1 1 2 G\n.model G gain(gain=2)\n.ends\n"), "X", "other").unwrap_err();
        assert!(o.contains("A cards have no live part"), "{o}");
    }

    /// Triode decks read the grid and cathode currents of their own B sources (`i(b2)`), and an F may sense an E or an L.
    #[test]
    fn the_current_of_a_behavioural_source_is_read_through_a_series_sense() {
        let d = deck(".subckt S a o\nB2 a2 0 V=0.3*v(a)*v(a)\nR9 a a2 1k\nB3 o 0 V=pwl(1000*i(b2),-1,-1,1,1)\nE1 x 0 a 0 0.5\nR1 a x 1k\nF1 0 y E1 2\nR2 y 0 1k\nR3 y o 1k\n.ends\n");
        let n = translate(&d, "S", "other").unwrap();
        let b = n.units.iter().find(|u| u.ty == "bsrc" && u.p["ns"] == json!(1)).unwrap();
        assert!(b.p["expr"].as_str().unwrap().contains("i(0)"), "{:?}", b.p);
        assert!(n.units.iter().any(|u| u.ty == "cccs"), "{:?}", n.units);
        engine_smoke(&n, &["a".into(), "o".into()]).unwrap();
        // the current of a B source of current is its own law, no sense source
        let e = translate(&deck(".subckt S a o\nB2 a 0 I=0.3*v(a)\nB3 o 0 V=abs(i(b2))\nR1 o 0 1k\n.ends\n"), "S", "other").unwrap();
        assert!(e.units.iter().any(|u| u.p.get("expr").and_then(|v| v.as_str()).is_some_and(|x| x.starts_with("abs(") && !x.contains("i("))), "{:?}", e.units);
    }

    /// Cards that stopped the translation or were read wrong, each with ngspice 47's own reading (single-device runs).
    #[test]
    fn small_card_readings_are_those_of_ngspice() {
        // a header default that names a later parameter: 5 Ohm, not 1 Ohm and not an error
        for head in ["p3={p2} p2=1", "p2=1 p3={p2}"] {
            let n = translate(&deck(&format!(".subckt S a b\nX1 a b IN p2=5\n.ends\n.subckt IN a b params: {head}\nR1 a b {{p3}}\n.ends\n")), "S", "other").unwrap();
            assert_eq!(n.units[0].p["r"].as_f64(), Some(5.0), "{head}");
        }
        // 0 H is a short, and its current can still be read
        let n = translate(&deck(".subckt S a b c\nR1 a m 1k\nL1 m b 0\nR2 b c 1k\n.ends\n"), "S", "other").unwrap();
        assert!(n.units.iter().all(|u| u.ty == "res") && n.units[0].pins == vec![0, 1], "{:?}", n.units.iter().map(|u| (u.ty, u.pins.clone())).collect::<Vec<_>>());
        // the resistance follows a pin
        let n = translate(&deck(".subckt S a b t\nR1 a b {1k*(1+v(t))}\nR2 t 0 1k\n.ends\n"), "S", "other").unwrap();
        let u = n.units.iter().find(|u| u.ty == "bsrc").unwrap();
        assert!(u.p["expr"].as_str().unwrap().contains(")/("), "{}", u.p["expr"]);
        // a node pair on an F card, and the current switch
        let n = translate(&deck(".subckt S a b c d\nF1 (a,b) VS 3e-4\nVS c d 0\nW1 a c VS SM\n.model SM CSW(it=5m ih=1m ron=2 roff=1e6)\n.ends\n"), "S", "other").unwrap();
        assert!(n.units.iter().any(|u| u.ty == "cccs"));
        let w = n.units.iter().find(|u| u.ty == "vswitch").unwrap();
        assert!((w.p["von"].as_f64().unwrap() - 6.0).abs() < 1e-9 && (w.p["voff"].as_f64().unwrap() - 4.0).abs() < 1e-9 && w.p["hold"] == json!(1.0), "{:?}", w.p);
        // numbers and groups of a .model card
        let n = translate(&deck(".subckt S a k g\nD1 a k DM\nM1 a g k k MM L=1u W=10u\n.model DM D(IS=1E-16.65 IKF=1+ EG=1.11)\n.model MM NMOS LEVEL=1 (VTO=0.4       LOT=0.025        DEV=0.002) GAMMA=0.85\n.ends\n"), "S", "other").unwrap();
        let d = n.units.iter().find(|u| u.ty == "diode").unwrap();
        assert_eq!((d.p["is"].as_f64(), d.p["ikf"].as_f64()), (Some(1e-16), Some(1.0)));
        let m = n.units.iter().find(|u| u.ty == "nmos").unwrap();
        assert_eq!((m.p["vto"].as_f64(), m.p["gamma"].as_f64()), (Some(0.4), Some(0.85)));
    }

    /// The cards `netprep.rs` wrote out itself before the translator read them: a current switch, coupled windings, a current source with an AC part.
    #[test]
    fn current_switches_couplings_and_ac_parts_are_read_here() {
        let tr = |b: &str| translate(&deck(b), "S", "other").unwrap();
        let n = tr(".subckt S 1 2 3\nW1 1 2 Vs SSR\nVs 1 3 0\n.model SSR CSW(Ron=18 It=0.5m Ih=0.1m)\n.ends\n");
        let w = n.units.iter().find(|u| u.ty == "vswitch").unwrap();
        let g = |k: &str| w.p[k].as_f64().unwrap();
        // 0.5 mA +- 0.1 mA, read as volts per milliampere
        assert!((g("von") - 0.6).abs() < 1e-12 && (g("voff") - 0.4).abs() < 1e-12 && (g("ron") - 18.0).abs() < 1e-12, "{:?}", w.p);
        assert_eq!(w.p["hold"], json!(1.0));
        let l = |n: &Network| -> Vec<Vec<f64>> {
            assert!(!n.units.iter().any(|u| u.ty == "ind"), "a coupled winding is left on its own");
            serde_json::from_value(n.units.iter().find(|u| u.ty == "ind_matrix").unwrap().p["l"].clone()).unwrap()
        };
        let m = l(&tr(".subckt S 1 2 3 4 params: k=0.9 lp=1m\nL1 1 2 1m\nL2 3 4 {4*lp}\nK1 L1 L2 {k}\n.ends\n"));
        for (i, j, want) in [(0, 0, 1e-3), (1, 1, 4e-3), (0, 1, 1.8e-3), (1, 0, 1.8e-3)] {
            assert!((m[i][j] - want).abs() < 1e-15, "{i} {j}: {m:?}");
        }
        // three windings on one card: every pair
        let m = l(&tr(".subckt S 1 2 3\nL1 1 0 1\nL2 2 0 1\nL3 3 0 1\nK1 L1 L2 L3 0.5\n.ends\n"));
        assert_eq!((0..3).flat_map(|i| (0..3).map(move |j| (i, j))).filter(|&(i, j)| i != j && m[i][j] == 0.5).count(), 6, "{m:?}");
        let n = tr(".subckt S 1 2\nI2 1 2 dc 8e-5 ac 0 0\nR1 1 2 1k\n.ends\n");
        assert_eq!(n.units.iter().find(|u| u.ty == "idc").unwrap().p["i"].as_f64(), Some(8e-5));
    }

    /// A plain inverter, two pins. Its output on node 0 in a bench ended the process at the next load.
    #[test]
    fn worker_runs_a_two_pin_gate_with_its_output_on_ground() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-inv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("i.lib");
        std::fs::write(&file, "* gate\n.subckt INV in out\nainv in out ls_inv\n.model ls_inv d_inverter(rise_delay=12n fall_delay=8n)\n.ends\n").unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let o = w.run(&EquivJob { id: "INV".into(), mpn: "INV".into(), kind: "logic".into(), path: file.clone(), line: 2, native_only: false, mode: String::new() });
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{} {}", o.reason, o.detail);
        assert!(o.how.contains("input pulse check"), "{}", o.how);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The `)` of a .model card on its own line, a global supply node of the deck, and XSPICE's zener (54LS30): all three
    /// stopped the translation.
    #[test]
    fn a_zener_card_a_loose_bracket_and_a_global_node_translate() {
        let zener = |v: f64| v * 1e-6 / 5.6 + 1e-12 * ((v / 0.026).exp() - 1.0) - 0.02 * (-(v + 5.6) / 0.02).exp();
        let d = deck(".global gv\n.subckt S a k\n.model DM D(IS=1n\n)\nDX gv 0 DM\nVG gv 0 5\nA1 a k zz\nR1 a gv 1g\n.model zz zener(v_breakdown=5.6 i_breakdown=2.0e-2 i_sat=1.0e-12 n_forward=1.0 limit_switch=FALSE )\n.ends\n");
        let n = translate(&d, "S", "other").unwrap();
        let d1 = n.units.iter().find(|u| u.p.contains_key("nbv")).unwrap();
        assert_eq!(d1.pins, vec![0, 1]);
        for v in [-5.7, -5.6, -5.3, -2.0, 0.4, 0.6, 0.7] {
            let doc = json!({"bsc": 1, "name": "t", "parts": [
                {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": {"v": v}}, {"id": "G1", "type": "gnd", "pins": [[0, 4]]},
                {"id": "D1", "type": "diode", "pins": [[0, 0], [0, 4]], "p": d1.p}, {"id": "R1", "type": "res", "pins": [[0, 0], [0, 4]], "p": {"r": 5.6e6}}], "wires": [], "labels": []});
            let op = bs_engine::analysis::op(&bs_engine::load(&doc.to_string()).unwrap()).unwrap();
            let i = -op.pin_i[op.part_ids.iter().position(|p| p == "V1").unwrap()][0];
            assert!((i - zener(v)).abs() < 2e-3 * zener(v).abs() + 2e-12, "{v}: {i:e} {:e}", zener(v));
        }
        let e = translate(&deck(".subckt S a k\nA1 a k zz\n.model zz zener(v_breakdown=5.6 limit_switch=TRUE)\n.ends\n"), "S", "other").unwrap_err();
        assert!(e.contains("current limit"), "{e}");
    }

    #[test]
    fn k_cards_become_one_inductance_matrix_and_go_back_as_k_cards() {
        let d = deck(".subckt S a b c\nL1 a 0 1m\nL2 b 0 4m\nL3 c 0 1m\nL4 c a 1u\nK1 L1 L2 0.5\nK2 L2 L3 {q}\n.param q=0.25\n.ends\n");
        let n = translate(&d, "S", "other").unwrap();
        let m = n.units.iter().find(|u| u.ty == "ind_matrix").unwrap();
        let l: Vec<Vec<f64>> = serde_json::from_value(m.p["l"].clone()).unwrap();
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{l:?}");
        close(l[0][0], 1e-3);
        close(l[0][1], 0.5 * 2e-3);
        close(l[1][2], 0.25 * 2e-3);
        close(l[0][2], 0.0);
        assert_eq!(n.units.iter().filter(|u| u.ty == "ind").count(), 1);
        let t = spice_subckt(&n, "x").join("\n");
        assert_eq!((t.matches("\nk").count(), t.matches("\nl").count()), (2, 4), "{t}");
        engine_smoke(&n, &["a".into(), "b".into(), "c".into()]).unwrap();
        assert!(translate(&deck(".subckt S a\nL1 a 0 1m\nK1 L1 L9 0.5\n.ends\n"), "S", "other").unwrap_err().contains("not an inductor"));
    }

    /// ngspice 47 at 1 MHz: 2 pF of CJS on an NPN sits between the substrate and the inner collector (behind RC), on a PNP
    /// between the substrate and the inner base.
    #[test]
    fn a_substrate_junction_is_a_diode_on_the_inner_collector_or_base() {
        let q = |ty: &str| deck(&format!(".subckt S c b e s\nQ1 c b e s QM 2\n.model QM {ty}(IS=1e-16 BF=100 RC=10 CJS=2p VJS=0.6 MJS=0.4)\n.ends\n"));
        let n = translate(&q("NPN"), "S", "other").unwrap();
        let d = n.units.iter().find(|u| u.ty == "diode").unwrap();
        let t = n.units.iter().find(|u| u.ty == "npn").unwrap();
        let r = n.units.iter().find(|u| u.ty == "res").unwrap();
        assert_eq!((d.pins[0], d.pins[1]), (3, t.pins[0]), "anode on the substrate, cathode behind RC");
        assert_eq!((r.pins[0], r.pins[1], r.p["r"].as_f64()), (0, t.pins[0], Some(5.0)));
        assert_eq!((t.p["rc"].as_f64(), d.p["cjo"].as_f64()), (Some(0.0), Some(4e-12)));
        let n = translate(&q("PNP"), "S", "other").unwrap();
        let d = n.units.iter().find(|u| u.ty == "diode").unwrap();
        assert_eq!((d.pins[0], d.pins[1]), (3, 1), "a PNP is lateral: the junction sits on the base");
        bs_ngspice::require_ngspice!();
        // a card without ISS has a charge there and no current, forward too; OPA660's base resistance falls with the current
        for (ty, rb) in [("PNP", "RB=228"), ("NPN", "RB=228"), ("PNP", "RB=228 RBM=60")] {
            let c = against_ngspice(&format!(".subckt X c b e s\nQ1 c b e s QM 3\nR1 c b 100k\nR2 b e 10k\n.model QM {ty}(IS=1.567E-17 BF=110 {rb} RC=48.83 RE=5.065 CJC=0.029p CJE=0.017p TF=29.8p CJS=0.05p VJS=0.596 MJS=0.348)\n.ends\n"), 4);
            assert!(c.dc < 1e-3 && c.ac < 1e-2, "{ty} {rb}: {} {} {}", c.dc, c.ac, c.worst);
        }
    }

    /// TIP142-60C: a Darlington whose two cards run at 60 C (T_ABS). At 27 C its base-collector current is 4.5 times too low.
    #[test]
    fn a_transistor_runs_at_the_temperature_of_its_card() {
        let d = deck(".subckt T c b e\nQ1 c b m QM\nQ2 c m e QM 5.888\nD1 e c DM\nR1 b m 8k\nR2 m e 120\n.model DM D(IS=4.7e-12 T_ABS=60)\n.model QM NPN(IS=8e-14 BF=7827 T_ABS=60)\n.ends\n");
        let n = translate(&d, "T", "npn").unwrap();
        assert!(n.units.iter().filter(|u| u.ty != "res").all(|u| u.p["temp"].as_f64() == Some(60.0)), "{:?}", n.units);
        let d = deck(".subckt T d g s\nM1 d g s s MM\nJ1 d g s JM\n.model MM NMOS(VTO=1 KP=1m T_ABS=100 T_MEASURED=25)\n.model JM NJF(VTO=-2 BETA=1m T_ABS=100)\n.ends\n");
        let n = translate(&d, "T", "nmos").unwrap();
        let m = |ty: &str, k: &str| n.units.iter().find(|u| u.ty == ty).unwrap().p.get(k).and_then(|v| v.as_f64());
        assert_eq!((m("nmos", "temp"), m("nmos", "tnom"), m("njf", "temp")), (Some(100.0), Some(25.0), Some(100.0)));
        bs_ngspice::require_ngspice!();
        let d = deck(".subckt T c b e\nQ1 c b m QM\nQ2 c m e QM 5.888\nR1 b m 8k\nR2 m e 120\n.model QM NPN(IS=8e-14 BF=7827 BR=0.1 T_ABS=60)\n.ends\n");
        let n = translate(&d, "T", "npn").unwrap();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "T".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let r = check(&mut rig, &n, 1e9, false, 12.0, None).unwrap_or_else(|e| panic!("{}", e.message));
        assert!(r.dc < 1e-3 && r.ac < 1e-3, "dc {} ac {} ({})", r.dc, r.ac, r.worst);
    }

    /// Zetex FMMT918 and FZT657: the collector's epitaxial region (RCO, GAMMA) runs as a source of its own.
    #[test]
    fn a_transistor_with_an_epitaxial_region_follows_ngspice() {
        bs_ngspice::require_ngspice!();
        let card = "IS=0.55E-15 BF=215 VAF=90 IKF=20E-3 ISE=2e-15 NE=1.701 BR=3.75 VAR=9.7 NR=.9705 IKR=11e-3 ISC=1E-15 NC=1.112 RB=1.5 RE=2 RC=1 CJE=2.27E-12 TF=5E-11 CJC=1.2E-12 TR=1E-9 VJC=.415 MJC=.145 QUASIMOD=1 RCO=100 GAMMA=4E-9 XTB=1.4";
        for ty in ["NPN", "PNP"] {
            let d = deck(&format!(".subckt T 1 2 3\nQ1 1 2 3 QM\n.model QM {ty}({card})\n.ends\n"));
            let n = translate(&d, "T", "npn").unwrap();
            assert!(n.units.iter().any(|u| u.ty == "bsrc") && n.notes.is_empty(), "{:?}", n.notes);
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "T".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
            let r = check(&mut rig, &n, 1e9, false, 12.0, None).unwrap_or_else(|e| panic!("{}", e.message));
            assert!(r.dc < 2e-3 && r.ac < 5e-3, "{ty}: dc {} ac {} ({})", r.dc, r.ac, r.worst);
            // the output curve at 100 uA of base current, where the region holds the transistor back
            let s = if ty == "NPN" { "" } else { "-" };
            rig.nodes = vec!["pc".into(), "pb".into(), "0".into()];
            let mut src = spice_subckt(&n, "md1_equiv_net");
            src.extend(["xeq qc qb 0 md1_equiv_net".into(), format!("ip 0 pb {s}100u"), format!("iq 0 qb {s}100u"), "vc c 0 0".into(), "vmp c pc 0".into(), "vmq c qc 0".into()]);
            let p = rig.run("output", &src, &format!(".dc vc 0 {s}5 {s}0.1")).unwrap_or_else(|e| panic!("{}", e.message));
            let (ip, iq) = (p.get("i(vmp)").unwrap(), p.get("i(vmq)").unwrap());
            let worst = ip.iter().zip(iq).map(|(x, y)| (y - x).abs() / (x.abs() + 1e-6)).fold(0.0, f64::max);
            assert!(ip.last().unwrap().abs() > 1e-3 && worst < 5e-3, "{ty}: output curve {worst}: {:?} {:?}", ip.last(), iq.last());
            engine_smoke(&n, &["c".into(), "b".into(), "e".into()]).unwrap();
        }
    }

    /// FQPF2N60C: a MOSFET card whose values follow the temperature (`temper` once converted), taken at 27 C.
    #[test]
    fn a_mosfet_card_that_follows_the_temperature_runs_in_the_network() {
        let n = translate(&deck(".subckt F d g s\nM1 1 g s s DMOS L=1u W=1u\nRd d 1 3.6\n.model DMOS NMOS(VTO={4.94*(-0.00068*temper+1.017)} KP={0.97*(-0.00071*temper+1.01775)} THETA=0 VMAX=1e5 LEVEL=3)\n.ends\n"), "F", "nmos").unwrap();
        let v = n.units.iter().find(|u| u.ty == "nmos").unwrap().p["vto"].as_f64().unwrap();
        assert!((v - 4.94 * (1.017 - 0.00068 * 27.0)).abs() < 1e-9, "{v}");
    }

    /// EPC2219: a GaN transistor with resistors that follow the temperature and capacitors given by their charge.
    #[test]
    fn a_capacitor_given_by_its_charge_and_a_resistor_that_follows_the_temperature_run() {
        let d = deck(".subckt G g d s\n.param rp=1.4 tc=-7m qa=1e-9\nRd d d1 {rp*(1-tc*(temper-25))}\nRs s s1 0.2\nRi g s1 1meg\nRl d1 s1 1k\nC1 g s1 Q=(0.5*qa*0.15*log(1+exp((v(g,s1)-1.2)/0.15))+1e-10*v(g,s1))\n.ends\n");
        let n = translate(&d, "G", "nmos").unwrap();
        assert!(n.units.iter().any(|u| u.ty == "res" && (u.p["r"].as_f64().unwrap() - 1.4 * 1.014).abs() < 1e-12), "{:?}", n.units);
        bs_ngspice::require_ngspice!();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "G".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let r = check(&mut rig, &n, 1e9, false, 12.0, None).unwrap_or_else(|e| panic!("{}", e.message));
        assert!(r.dc < 1e-3 && r.ac < 1e-3, "dc {} ac {} ({})", r.dc, r.ac, r.worst);
        engine_smoke(&n, &["g".into(), "d".into(), "s".into()]).unwrap();
    }

    /// An RF transistor in its package (BFP640, BFU610F): the substrate junction of the inner transistor counts once.
    #[test]
    fn a_substrate_junction_counts_once_in_the_bench() {
        bs_ngspice::require_ngspice!();
        for card in ["CJS=0.32p VJS=0.6 MJS=0.29", "CJS=0.32p ISS=1e-15 NS=1.1"] {
            // (no ISS, the collector below the substrate: no current)
            let d = deck(&format!(".subckt T 1 2 3\nQ1 11 22 33 [33] QM\nL1 1 11 0.07n\nL2 2 22 0.3n\nR3 33 3 0.2\n.model QM NPN(IS=9e-18 BF=190 RB=15 RC=5.7 RE=0.3 CJE=61f CJC=15.5f {card})\n.ends\n"));
            let n = translate(&d, "T", "npn").unwrap();
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "T".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
            let r = check(&mut rig, &n, 1e9, false, 12.0, None).unwrap_or_else(|e| panic!("{}", e.message));
            assert!(r.dc < 1e-3 && r.ac < 1e-3, "{card}: dc {} ac {} ({})", r.dc, r.ac, r.worst);
        }
    }

    /// IH5022 (a depletion PJF tied gate to source): the card written back has the vendor's VTO sign, else the network
    /// check compares a conducting vendor transistor with an off one.
    #[test]
    fn a_p_channel_jfet_goes_back_with_the_vendors_threshold_sign() {
        for (ty, v) in [("PJF", -1.7), ("NJF", -1.7), ("PJF", 0.4)] {
            let n = translate(&deck(&format!(".subckt S d s\nJ1 d s s JM\n.model JM {ty}(BETA=3.5m VTO={v} RD=1 RS=1)\n.ends\n")), "S", "other").unwrap();
            let t = spice_subckt(&n, "x").join("\n");
            assert!(t.contains(&format!("vto={}", spnum(v))), "{ty} {v}: {t}");
        }
    }

    #[test]
    fn table_cards_run_with_straight_lines_in_the_bench_copy() {
        let d = deck(".subckt S a b\nGc a b TABLE {V(a,b)}\n+ -5.0v, -1825m\n+ -0.4v, 0m\n+ 0.0v, 0m\nE2 x b TABLE {V(a,b)*{k}} = (0,0) (1,2)\nF2 a b E2 1\nR1 x b 1k\n.param k=2\n.ends\n");
        let x = true_bench_deck(&d).unwrap();
        let g = x.lines.iter().find(|l| l.starts_with("btab_Gc a b i=")).unwrap_or_else(|| panic!("{:?}", x.lines));
        assert!(g.contains("pwl(") && g.contains("-1.825e0") && g.contains("-4e-1"), "{g}");
        assert!(x.lines.iter().any(|l| l.starts_with("E2 ")), "a sensed source stays: {:?}", x.lines);
        assert_eq!(x.origin.len(), x.lines.len());
        assert!(true_bench_deck(&deck(".subckt S a b\nR1 a b 1k\n.ends\n")).is_none());
    }

    #[test]
    fn a_current_source_with_a_zero_ac_part_is_its_dc_value() {
        let n = translate(&deck(".subckt S a b\nI6 a b dc 8e-005 ac 0 0\nR1 a b 1k\n.ends\n"), "S", "other").unwrap();
        assert_eq!(n.units.iter().find(|u| u.ty == "idc").unwrap().p["i"].as_f64(), Some(8e-5));
        assert!(translate(&deck(".subckt S a b\nI6 a b dc 8e-005 ac 1 0\nR1 a b 1k\n.ends\n"), "S", "other").is_err());
    }

    /// Micro-Cap's node pairs in brackets, joined by commas (LM120K regulators).
    #[test]
    fn node_pairs_in_brackets_are_nodes() {
        let mut t: Vec<String> = ["Sbg", "(100,101),(Ground,Input)", "Sbg1"].map(String::from).to_vec();
        split_node_pairs(&mut t);
        assert_eq!(t, ["Sbg", "100", "101", "Ground", "Input", "Sbg1"]);
        let n = translate(&deck(".subckt S i g\nEbg (102,0),(i,g) 0.5\nR1 102 g 1k\n.ends\n"), "S", "other").unwrap();
        assert!(n.units.iter().any(|u| u.ty == "vcvs"), "{:?}", n.units);
    }

    /// SPICE's switch with VH > 0 keeps its state between VT - VH and VT + VH (T1235H triacs, power stages); ngspice's
    /// VH < 0 is another law and stays refused.
    #[test]
    fn a_switch_with_hysteresis_becomes_a_holding_vswitch_and_goes_back_as_sw() {
        let d = deck(".subckt S 1 2 3\nS1 1 2 3 2 SM on\nR1 1 2 1meg\n.model SM SW(VT=2 VH=0.5 RON=1 ROFF=1meg)\n.ends\n");
        let n = translate(&d, "S", "other").unwrap();
        let s = n.units.iter().find(|u| u.ty == "vswitch").unwrap();
        let g = |k: &str| s.p[k].as_f64().unwrap();
        assert_eq!((g("von"), g("voff"), g("ron"), g("roff"), g("hold"), g("ic")), (2.5, 1.5, 1.0, 1e6, 1.0, 1.0));
        let t = spice_subckt(&n, "x").join("\n");
        assert!(t.contains("sw(vt=2e0 vh=5e-1 ron=1e0 roff=1e6)") && t.contains(" on"), "{t}");
        engine_smoke(&n, &["1".into(), "2".into(), "3".into()]).unwrap();
        let e = translate(&deck(".subckt S 1 2 3\nS1 1 2 3 2 SM\n.model SM SW(VT=2 VH=-0.5)\n.ends\n"), "S", "other").unwrap_err();
        assert!(e.contains("negative hysteresis"), "{e}");
    }

    #[test]
    fn series_resistors_internal_nodes_nested_subcircuits_and_parameters_translate() {
        let d = deck(&format!(
            ".param rr=2\n.subckt CELL a k params: rs=1\nR1 a x {{rs*rr}}\nD1 x k DS 2 m=3\nC1 a k 1p\n.ends\n.subckt BR AC1 AC2 P N\nX1 AC1 P CELL rs=0.5\nX2 AC2 P CELL\nX3 N AC1 CELL\nX4 N AC2 CELL\nV9 N N2 0\nL1 N2 N 1n\n{MODEL}\n.ends\n"
        ));
        let n = translate(&d, "BR", "diode").unwrap();
        // 4 cells of R + D + C, the 0 V source joins N2 to N, the inductor on one node drops
        assert_eq!(n.units.len(), 12, "{:?}", n.units);
        assert_eq!(n.nodes, 4);
        let r: Vec<f64> = n.units.iter().filter(|u| u.ty == "res").map(|u| u.p["r"].as_f64().unwrap()).collect();
        assert_eq!(r, vec![1.0, 2.0, 2.0, 2.0]);
        let d0 = n.units.iter().find(|u| u.ty == "diode").unwrap();
        assert_eq!((d0.p["area"].as_f64(), d0.p["mult"].as_f64(), d0.pins[1]), (Some(2.0), Some(3.0), 2));
        assert_eq!(structure(&n, &["AC1".into(), "AC2".into(), "P".into(), "N".into()]), "bridge rectifier (AC AC1 and AC2, + P, - N), with 4 R, 4 C");
    }

    #[test]
    fn vendor_parameter_forms_x_groups_param_name_value_nested_defaults_funcs_and_pulse_groups_translate() {
        // an X instance's `{RES=100}` group is an assignment, not the subcircuit name (MB2053 and other PSpice parts)
        let d = deck(".subckt PB 1 2 3\nR1 1 2 {RES}\nR2 2 3 1k\n.ends\n.subckt TOP 1 2 3\nX1 1 2 3 PB {RES=100}\nR3 3 1 1k\n.ends\n");
        let n = translate(&d, "TOP", "other").unwrap();
        let r: Vec<f64> = n.units.iter().filter(|u| u.ty == "res").map(|u| u.p["r"].as_f64().unwrap()).collect();
        assert_eq!(r, vec![100.0, 1000.0, 1000.0], "{:?}", n.units);
        // `.param NAME value` without `=` (tx_4F1_30: `.param N2K {N2*k}`; csd87352q5d: `.PARAM pWidthP 1.8277818`)
        let d = deck(".subckt P2 1 2 3\n.param N2 4\n.param N2K {N2*3}\n.param pWidthP 1.8277818\nR1 1 2 {N2K}\nR2 2 3 {pWidthP}\n.ends\n");
        let n = translate(&d, "P2", "other").unwrap();
        let r: Vec<f64> = n.units.iter().filter(|u| u.ty == "res").map(|u| u.p["r"].as_f64().unwrap()).collect();
        assert_eq!(r, vec![12.0, 1.8277818], "{:?}", n.units);
        // a nested subcircuit's default may name a `.param` of the subcircuit that instantiates it
        // (TPS62260_TRANS: COMP_HYS `PARAMS: V_R = {V_RAIL}` with `.PARAM v_rail=1` in the parent); an instance value wins
        let d = deck(".subckt CHILD INP INM OUT PARAMS: V_R = {V_RAIL}\nR1 OUT 0 {V_R}\n.ends\n.subckt TOP3 1 2 3\n.param v_rail=2.5\nX1 1 2 3 CHILD\n.ends\n.subckt TOP3b 1 2 3\n.param v_rail=2.5\nX1 1 2 3 CHILD PARAMS: V_R=4\n.ends\n");
        let n = translate(&d, "TOP3", "other").unwrap();
        assert_eq!(n.units[0].p["r"].as_f64(), Some(2.5), "{:?}", n.units);
        let n = translate(&d, "TOP3b", "other").unwrap();
        assert_eq!(n.units[0].p["r"].as_f64(), Some(4.0), "{:?}", n.units);
        // a PULSE argument group with spaces is one argument (TPS62067_TRANS: `PULSE 0 1 {1u*SLOWMODE + 1p} 10n 10n 1000 2000`)
        let d = deck(".subckt W4 1 2 3\n.param SLOWMODE=1\nV1 2 0 PULSE 0 1 {1u*SLOWMODE + 1p} 10n 10n 1000 2000\nR1 1 2 1k\nC1 1 3 1n\n.ends\n");
        let n = translate(&d, "W4", "other").unwrap();
        let w = n.units.iter().find(|u| u.ty == "vpulse").unwrap();
        assert!((w.p["delay"].as_f64().unwrap() - 1.000001e-6).abs() < 1e-15, "{:?}", w.p);
        assert_eq!((w.p["rise"].as_f64(), w.p["fall"].as_f64(), w.p["width"].as_f64(), w.p["period"].as_f64()), (Some(1e-8), Some(1e-8), Some(1000.0), Some(2000.0)));
        // a `.param` may call a `.func` of the same subcircuit whose body reads other parameters
        // (OptiMOS_p: `.PARAM h1a={min(xp(-Vth),h1)}`, `.FUNC xp(Uds) {k1*SQRT(max(U0-Uds,0))}`)
        let d = deck(".subckt D6 1 2 3\n.PARAM k1=2 U0=1 Vth=0.5 h1=3\n.PARAM h1a={min(xp(-Vth),h1)}\n.FUNC xp(Uds) {k1*SQRT(max(U0-Uds,0))}\nR1 1 2 {h1a}\nR2 2 3 1k\n.ends\n");
        let n = translate(&d, "D6", "other").unwrap();
        let r = n.units[0].p["r"].as_f64().unwrap();
        assert!((r - 2.0 * 1.5_f64.sqrt()).abs() < 1e-9, "{r} {:?}", n.units);
    }

    #[test]
    fn a_polynomial_value_source_becomes_a_poly_vccs_and_behavioural_parts_are_refused() {
        // Nexperia BAT54CTB: a leakage G of v(3,1) with a temperature factor (1 at 25 C, a constant at 27 C)
        let d = deck(&format!(
            ".subckt TB 1 2 3\n.param vc0=1.25e-8 vc1=1.829e-9 vc2=4.99e-11 tc1=0.1 tc2=0.04\nd1 1 3 DS\ng1 3 1 value = {{(vc0+vc1*v(3,1)+vc2*v(3,1)*v(3,1))*(1.0+tc1*(temp-25)*exp(tc2*(temp-25)))}}\n{MODEL}\n.ends\n"
        ));
        let n = translate(&d, "TB", "schottky").unwrap();
        let g = n.units.iter().find(|u| u.ty == "vccs").unwrap();
        assert_eq!(g.pins, vec![2, 0, 2, 0]);
        let k = 1.0 + 0.1 * 2.0 * (0.04_f64 * 2.0).exp();
        let c: Vec<f64> = g.p["poly"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        for (a, b) in c.iter().zip([1.25e-8 * k, 1.829e-9 * k, 4.99e-11 * k]) {
            assert!((a / b - 1.0).abs() < 1e-12, "{c:?}");
        }
        // a B source linear in v(1) (against the ground) is a vccs; a tube's 3/2 power law is not a polynomial
        let b = deck(&format!(".subckt B 1 2 3\nD1 1 3 DS\nB1 3 2 I=v(1)*1m\n{MODEL}\n.ends\n"));
        let nb = translate(&b, "B", "diode").unwrap();
        assert_eq!((nb.units[1].ty, nb.units[1].pins.clone(), nb.units[1].p["gm"].as_f64()), ("vccs", vec![2, 1, 0, 3], Some(1e-3)));
        let tube = deck(&format!(".subckt T a k\nD1 a x DS\nB1 x k i = ((uramp(v(x, k)))^1.5)/2133.33\n{MODEL}\n.ends\n"));
        let nt = translate(&tube, "T", "diode").unwrap();
        assert_eq!((nt.units[1].ty, nt.units[1].pins.clone()), ("bsrc", vec![2, 1, 2, 1]));
        assert_eq!(nt.units[1].p["expr"], json!("((max(v(2,3),0e0))^1.5e0)/2.13333e3"));
        engine_smoke(&nt, &["a".into(), "k".into()]).unwrap();
        // the ground inside the model is pin n + nodes; a current-controlled source senses its V source through a sense branch
        let gnd = deck(&format!(".subckt G 1 2 3\nD1 1 0 DS\nD2 2 x DS\nVS x 3 0\nF1 3 1 VS 2\n{MODEL}\n.ends\n"));
        let ng = translate(&gnd, "G", "diode").unwrap();
        let f = ng.units.iter().find(|u| u.ty == "cccs").unwrap();
        assert_eq!((ng.units[0].pins.clone(), f.pins[0], f.pins[1], f.p["gain"].as_f64()), (vec![0, 3 + ng.nodes], 2, 0, Some(2.0)));
        // the sense branch runs from x (the diode's cathode) to a node of its own, and a 0 V source from there to pin 3
        let v = ng.units.iter().find(|u| u.ty == "vdc").unwrap();
        assert_eq!((f.pins[2], f.pins[3], v.pins[0], v.pins[1]), (ng.units[1].pins[1], v.pins[0], f.pins[3], 2));
    }

    /// V4: the behavioural elements MD1 left as N-ports translate to bs-engine parts, each written back for ngspice as the
    /// vendor wrote it (the ngspice check runs the two side by side).
    #[test]
    fn behavioural_sources_funcs_tables_polys_waves_transistors_and_switches_translate() {
        let d = deck(&format!(
            ".func lin(x, k) {{k*x}}\n.subckt Z 1 2 3\n.param g0=2m\n.func sq(a) {{a*a}}\nD1 1 2 DS\n\
             G1 2 3 VALUE={{ {{g0}}*tanh(lin(V(1,2), 3)) + sq(V(3)) }}\n\
             E2 4 0 TABLE {{V(1)}} = (0,0) (1,2) (2,3)\nR4 4 0 1k\n\
             G3 1 3 POLY(2) 1 2 3 0 0 1m 2m 0.5m\n\
             VR 5 3 DC 0 PULSE -0.68 0.02 51NS 0.2US 0.2US 4.6US 5US\nF1 1 2 VR -1.25\nD5 5 2 DS\n\
             Q1 1 2 3 QN 2\nS1 1 3 2 0 SMOD\n\
             .model QN NPN(IS=1e-15 BF=150 VAF=50)\n.model SMOD SW(VT=1 RON=0.01 ROFF=1e6)\n{MODEL}\n.ends\n"
        ));
        let n = translate(&d, "Z", "diode").unwrap();
        let by = |t: &str| n.units.iter().filter(|u| u.ty == t).collect::<Vec<_>>();
        let b = by("bsrc");
        assert_eq!(b.len(), 4, "{:?}", n.units);
        // the .func calls written out and the {g0} group evaluated
        assert_eq!(b[0].p["expr"], json!("((2e-3)*tanh(((3e0)*(v(2,3))))+((v(4))*(v(4))))"));
        assert_eq!(b[0].pins, vec![1, 2, 0, 1, 2]);
        // the TABLE holds its end values (PSpice), the POLY(2) is the monomials in ngspice's order
        assert!(b[1].p["expr"].as_str().unwrap().starts_with("pwl(min(max((v(2)),0e0),2e0),"), "{}", b[1].p["expr"]);
        assert_eq!(b[2].p["expr"], json!("(1e-3)*v(2,3)+(2e-3)*v(4,5)+(5e-4)*v(2,3)*v(2,3)"));
        // the switch without hysteresis
        assert_eq!(b[3].p["expr"], json!("v(2,3)/((v(4,5)>1e0)?1e-2:1e6)"));
        // the sensed ripple source: the F's sense branch, then the pulse on its own node with its DC value
        let w = by("vpulse");
        assert_eq!((w.len(), w[0].p["v1"].as_f64(), w[0].p["dc"].as_f64(), w[0].p["period"].as_f64()), (1, Some(-0.68), Some(0.0), Some(5e-6)));
        let q = by("npn");
        assert_eq!((q.len(), q[0].pins.clone(), q[0].p["bf"].as_f64(), q[0].p["area"].as_f64()), (1, vec![0, 1, 2], Some(150.0), Some(2.0)));
        // the ngspice text of the network carries every element as it reads
        let sub = spice_subckt(&n, "x").join("\n");
        for want in ["pulse(-6.8e-1 2e-2 5.1e-8 2e-7 2e-7 4.6e-6 5e-6)", "npn(", "dc 0e0"] {
            assert!(sub.contains(want), "{want} in\n{sub}");
        }
        // what still has no live part is named
        let lap = deck(&format!(".subckt L 1 2\nD1 1 2 DS\nE1 3 0 LAPLACE {{V(1)}} {{1/(1+s)}}\nR1 3 2 1k\n{MODEL}\n.ends\n"));
        assert!(translate(&lap, "L", "diode").unwrap_err().contains("LAPLACE"));
        let dd = deck(&format!(".subckt L 1 2\nD1 1 2 DS\nB1 1 2 I=ddt(V(1))*1n\n{MODEL}\n.ends\n"));
        assert!(translate(&dd, "L", "diode").unwrap_err().contains("ddt"));
    }

    #[test]
    fn a_network_without_diodes_translates_and_the_live_engine_runs_it() {
        // an op-amp-like macromodel: resistors, a capacitor and a voltage-controlled source, no diode
        let d = deck(".subckt AMP 1 2 3\nR1 1 2 1k\nE1 3 0 1 2 2\nC1 3 0 1n\n.ends\n");
        let n = translate(&d, "AMP", "opamp").unwrap();
        assert_eq!((n.units.len(), n.nodes, n.diodes()), (3, 0, 0));
        assert_eq!(structure(&n, &["1".into(), "2".into(), "3".into()]), "an active network, with 1 R, 1 C, 1 E");
        engine_smoke(&n, &["1".into(), "2".into(), "3".into()]).unwrap();
        // a network of passives only is named as one
        let p = deck(".subckt RC 1 2 3\nR1 1 2 1k\nC1 2 3 1n\n.ends\n");
        let np = translate(&p, "RC", "other").unwrap();
        assert_eq!(structure(&np, &["1".into(), "2".into(), "3".into()]), "a passive network, with 1 R, 1 C");
    }

    #[test]
    fn a_negative_capacitor_gives_the_right_half_plane_zero_it_stands_for() {
        // Analog Devices' zero at -3 MHz (AD706): H = 1 - j f / 3 MHz, 45 degrees behind at 3 MHz where the gain is 3 dB up
        let d = deck(".subckt NZ 1 2 3\nE1 19 3 1 3 1E6\nR1 19 2 1\nC1 19 2 -53.052E-9\nR2 2 3 1E-6\n.ends\n");
        let n = translate(&d, "NZ", "opamp").unwrap();
        let v = |name: &str, p: &str, src| crate::bench::El::V { name: name.into(), p: p.into(), n: "0".into(), src };
        let b = crate::bench::Bench {
            name: "zero".into(),
            els: vec![
                v("VIN", "in", crate::bench::Src::Ac(0.0)),
                crate::bench::El::R { name: "RL".into(), a: "out".into(), b: "0".into(), r: 1e6 },
                crate::bench::El::Dut { nodes: vec!["in".into(), "out".into(), "0".into()] },
            ],
            ana: crate::bench::Ana::Ac { f1: 3e4, f2: 3e6, ppd: 1 },
            reltol: 1e-4,
        };
        let p = crate::ic::engine_record_bench(&b, &equiv_value(&n)).unwrap().expect("a response");
        let h = p.cget("v(out)").unwrap();
        let (a, z) = (h[0], h[h.len() - 1]);
        assert!((a.0 - 1.0).abs() < 1e-3 && a.1.abs() < 0.02, "{a:?}");
        assert!((z.0 - 1.0).abs() < 5e-3 && (z.1 + 1.0).abs() < 5e-3, "{z:?}");
    }

    #[test]
    fn micro_cap_node_pairs_poly_tuples_bare_polynomials_and_dc_sources_translate() {
        // Micro-Cap writes a control node pair as (a,b), a polynomial's coefficients as (c0,c1,...), and leaves the POLY
        // keyword out of E sources; ngspice reads all three (tested against the vendor dll: E o 0 (in,0) 1 = V(in), and
        // E o 0 in 0 -1.8 1 = -1.8 + V(in))
        let d = deck(
            ".subckt MC 1 2 3 4\nE1 5 0 (1,2) 2\nE2 4 0 1 2 -1.8 1\nR1 5 0 1k\nR2 4 0 1k\n\
             G1 3 0 POLY(2) (1,0) (2,0) 0 1m 2m\nF1 3 0 POLY(2) VS1 VS2 (0,6.0756E-5,6.0756E-5)\nVS1 6 0 DC 0\nVS2 7 0 DC 0\nR3 6 0 1k\nR4 7 0 1k\n.ends\n",
        );
        let n = translate(&d, "MC", "opamp").unwrap();
        let vcvs: Vec<_> = n.units.iter().filter(|u| u.ty == "vcvs").collect();
        assert_eq!(vcvs.len(), 2);
        let gain = vcvs.iter().find(|u| u.p.get("gain").is_some()).expect("the (1,2) pair with gain 2");
        assert_eq!((gain.p["gain"].as_f64(), gain.pins.clone()), (Some(2.0), vec![4, n.npins + n.nodes, 0, 1]));
        let poly = vcvs.iter().find(|u| u.p.get("poly").is_some()).expect("the bare polynomial");
        assert_eq!((poly.p["poly"].clone(), poly.pins.clone()), (json!([-1.8, 1.0]), vec![3, n.npins + n.nodes, 0, 1]));
        // POLY(2) of voltages and of sensed currents became behavioural sources of the monomials
        let b: Vec<_> = n.units.iter().filter(|u| u.ty == "bsrc").collect();
        assert_eq!(b.len(), 2, "{:?}", n.units);
        assert_eq!((b[0].p["out"].clone(), b[0].p["ns"].as_f64()), (json!("i"), Some(0.0)));
        // the B unit's pins are out+, out-, then its control nodes: v(2,3) is pins 1 and the model ground, v(4,3) pin 2
        let e0 = b[0].p["expr"].as_str().unwrap();
        assert!(e0.contains("(1e-3)*v(2,3)") && e0.contains("(2e-3)*v(4,3)"), "{e0}");
        assert_eq!((b[1].p["out"].clone(), b[1].p["ns"].as_f64()), (json!("i"), Some(2.0)));
        assert!(b[1].p["expr"].as_str().unwrap().contains("i(0)") && b[1].p["expr"].as_str().unwrap().contains("i(1)"), "{}", b[1].p["expr"]);
        // PSpice `DC(0.18)` and `AC=0` are DC values / AC analysis sources, not time functions or bad values
        let v = deck(".subckt VV 1 2 3\nV1 1 0 DC(0.18)\nV2 2 0 AC=0\nV3 3 0 1.5 AC 1 0\nR1 1 3 1k\nR2 2 3 1k\n.ends\n");
        let nv = translate(&v, "VV", "other").unwrap();
        let vs: Vec<f64> = nv.units.iter().filter(|u| u.ty == "vdc").map(|u| u.p["v"].as_f64().unwrap()).collect();
        assert_eq!(vs, vec![0.18, 0.0, 1.5]);
    }

    #[test]
    fn r_models_with_a_temperature_forward_params_and_if_params_translate() {
        // TI PSpice `R_NOISELESS RES(T_ABS=-273.15)` and LTspice `Res(T_abs=0)`: no TC, so the resistance is unchanged
        let d = deck(".subckt RT 1 2 3\nR1 1 2 R_NOISELESS 1e-3\nR2 2 3 RX1 250K\n.ends\n.model R_NOISELESS RES(T_ABS=-273.15)\n.model RX1 Res(T_abs=0)\n");
        let n = translate(&d, "RT", "opamp").unwrap();
        assert_eq!(n.units.iter().map(|u| u.p["r"].as_f64().unwrap()).collect::<Vec<_>>(), vec![1e-3, 250e3]);
        // INA848: `R_NOISELESS RES (TCE=0 T_ABS=-273.15)`; a coefficient of 1 is 1.01 to the power of the 10 degrees
        let e = deck(".subckt RE 1 2 3\nR1 1 2 R_NOISELESS 1e3\nR2 2 3 RX1 1e3\n.ends\n.model R_NOISELESS RES(TCE=0 T_ABS=-273.15)\n.model RX1 RES(TCE=1 T_ABS=37)\n");
        let r = translate(&e, "RE", "opamp").unwrap().units.iter().map(|u| u.p["r"].as_f64().unwrap()).collect::<Vec<_>>();
        assert!(r[0] == 1e3 && (r[1] / 1104.62 - 1.0).abs() < 1e-5, "{r:?}");
        // ADA4895: the temperature on the resistor itself. With a coefficient the value is not known here
        let own = |c: &str| translate(&deck(&format!(".subckt RT 1 2\nR1 1 2 1Meg Temp=-273.15{c}\n.ends\n")), "RT", "opamp");
        assert_eq!(own("").unwrap().units[0].p["r"].as_f64(), Some(1e6));
        assert!(own(" tc=1e-3").is_err());
        // ngspice's numparam resolves a parameter defined later and IF in a .param (TLC555: CGSON before COX, RDELLH)
        let p = deck(".subckt P 1 2 3\n.param a={b*2}\n.param b=3\n.param c={IF((1>0) & (2<3), 4000, 5000)}\nR1 1 2 {a}\nR2 2 3 {c}\n.ends\n");
        let np = translate(&p, "P", "opamp").unwrap();
        assert_eq!(np.units.iter().map(|u| u.p["r"].as_f64().unwrap()).collect::<Vec<_>>(), vec![6.0, 4000.0]);
    }

    /// Worst DC and AC difference of the translated `X` of a deck from the deck itself in ngspice.
    fn against_ngspice(text: &str, pins: usize) -> Checked {
        let d = deck(text);
        let n = translate(&d, "X", "other").unwrap_or_else(|e| panic!("{text}: {e}"));
        engine_smoke(&n, &[]).unwrap_or_else(|e| panic!("{text}: {e}"));
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "X".into(), nodes: vec!["0".into(); pins], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        check(&mut rig, &n, 1e9, false, 5.0, None).unwrap_or_else(|e| panic!("{text}: {}", e.message))
    }

    #[test]
    fn a_latch_keeps_its_initial_state() {
        // TPS54202's SR latch: two halves of 5 Ohm and 1 nF, one starting at 1 and one at 0. Without the initial values both
        // rose together, met their 0.5 V thresholds at 5 ns * ln 2 = 3.466 ns and the live view stopped there
        let text = ".subckt X S R Q QB\nEQB 10 0 Value ={ IF( V(R) > 0.6, 1,IF (  V(R)< 0.6 & V(Q)>0.5 , 0 , 1)) }\nEQ 20 0 Value ={ IF( V(R) > 0.6, 0, IF ( V(S) < 0.4 & V(QB) > 0.5 , 0 , 1)) }\nRD1 10 QB 5\nCD1 QB 0 1E-9 IC = 1\nRD2 20 Q 5\nCD2 Q 0 1E-9 IC=0\nR1 S 0 1k\nR2 R 0 1k\nC3 K 0 1n\nR3 K 0 1meg\n.IC V(K) {VSS+2}\n.PARAM VSS=1\n.ends\n";
        let n = translate(&deck(text), "X", "other").unwrap();
        let ics: Vec<f64> = n.units.iter().filter(|u| u.ty == "cap").filter_map(|u| u.p.get("ic").and_then(|v| v.as_f64())).collect();
        assert_eq!(ics, vec![1.0, 0.0, 3.0]);
        let doc = json!({"bsc": 1, "name": "t", "wires": [], "labels": [], "probes": [], "sim": {"start": "rest"}, "parts": [
            {"id": "G1", "type": "gnd", "pins": [[0, 0]]},
            {"id": "R1", "type": "res", "pins": [[4, 0], [0, 0]], "p": {"r": 1e6}},
            {"id": "R2", "type": "res", "pins": [[8, 0], [0, 0]], "p": {"r": 1e6}},
            {"id": "U1", "type": "subckt", "pins": [[0, 0], [0, 0], [4, 0], [8, 0]], "p": {"pinout": "S:l R:l Q:r QB:r", "model": "X", "equiv": equiv_value(&n)}}]});
        let c = bs_engine::load(&doc.to_string()).unwrap();
        let mut l = bs_engine::Live::new(&c).unwrap();
        l.set_steps_per_ms(1.0);
        let mut t = 0.0;
        for _ in 0..200 {
            let r = l.advance(1e9, 50.0);
            assert!(!r.stopped && r.steps > 0, "stops at {t:.3e} s: {:?}", r.diags.first().map(|d| d.message.clone()));
            t += r.advanced;
            if t > 100e-9 {
                break;
            }
        }
        assert!(t > 100e-9, "{t}");
    }

    #[test]
    fn source_currents_shared_nodes_constant_values_and_bare_pulses_translate() {
        let cases = [
            // `I(E1)` in an expression: the current through E1 (LM5155 .. LM5158 average models)
            ".subckt X 1 2 3\nE1 4 0 VALUE = {2*V(1,3)}\nR1 4 2 1k\nG1 3 0 VALUE = {I(E1)*(1m+V(1)*1m)*1k}\nR2 1 3 1k\nR3 2 3 1k\n.ends\n",
            // the converter's name of a PSpice global node is one node of the whole model (NCP4303, TPS40190)
            ".global dlr_g_dgnd\n.subckt X 1 2 3\nR1 1 dlr_g_dgnd 1k\nX1 2 3 Y\n.ends\n.subckt Y 1 2\nR1 1 dlr_g_dgnd 2k\nR2 2 dlr_g_dgnd 3k\n.ends\n",
            // a constant expression with parentheses (LM5157, LM5158)
            ".subckt X 1 2 3 PARAMS: SEL=1\nV1 4 3 {(3.7*(1-SEL)+1.8*(SEL))*90m}\nR1 4 1 1k\nR2 1 2 1k\n.ends\n",
            // a pulse between equal values (LM3478, LM3481, LM3488) and a pulse of a current (LM3100)
            ".subckt X 1 2 3\nV1 4 3 PULSE 0 0 0\nR1 4 1 1k\nR2 1 2 1k\nR3 2 3 1k\n.ends\n",
            ".subckt X 1 2 3\nI1 3 1 PULSE 1m 0 1u 1u 1u 5u 10u\nR1 3 1 1k\nR2 1 2 1k\nR3 2 3 1k\n.ends\n",
        ];
        bs_ngspice::require_ngspice!();
        for c in cases {
            let r = against_ngspice(c, 3);
            assert!(r.pairs > 0 && r.dc < 1e-5 && r.ac < 1e-5, "{c}: dc {} ac {} ({})", r.dc, r.ac, r.worst);
        }
    }

    #[test]
    fn an_ideal_diode_with_corners_and_current_limits_follows_ngspices_sidiode() {
        // the converter's form of LTspice's ideal diodes (LT1575, UC3843, LT1086): corners, limits and a breakdown
        let cards = [
            "ron=2 roff=1meg vfwd=0.5",
            "ron=2 roff=1meg vfwd=0.5 ilimit=0.1",
            "ron=2 roff=1meg vfwd=0.5 epsilon=0.4 ilimit=0.1",
            "ron=50k roff=1e12 vfwd=0 epsilon=0.1 ilimit=1u",
            "ron=2 roff=1meg vfwd=0.5 vrev=1 rrev=5 revepsilon=0.3 revilimit=0.05",
            "ron=10 roff=1g vfwd=0.7 epsilon=0.1 ilimit=0.02 vrev=2 rrev=50 revilimit=10m",
        ];
        let text = |c: &str| format!(".subckt SD 1 2 3\nAD1 %gd(1 2) DX\nR1 2 3 10\n.model DX sidiode({c})\n.ends\n");
        for c in cards {
            let n = translate(&deck(&text(c)), "SD", "other").unwrap_or_else(|e| panic!("{c}: {e}"));
            assert_eq!(n.units.iter().map(|u| u.ty).collect::<Vec<_>>(), vec!["bsrc", "res"], "{c}");
            engine_smoke(&n, &[]).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        // a corner without its current limit jumps in ngspice, and LTspice's own card has another corner there
        assert!(translate(&deck(&text("ron=2 epsilon=0.4")), "SD", "other").unwrap_err().contains("EPSILON"));
        assert!(translate(&deck(".subckt SD 1 2 3\nD1 1 2 DX\nR1 2 3 10\n.model DX D(ron=2 epsilon=0.4 ilimit=0.1)\n.ends\n"), "SD", "other").unwrap_err().contains("EPSILON"));
        bs_ngspice::require_ngspice!();
        for c in cards {
            let d = deck(&text(c));
            let n = translate(&d, "SD", "other").unwrap();
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "SD".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
            let r = check(&mut rig, &n, 1e9, false, 5.0, None).unwrap_or_else(|e| panic!("{c}: {}", e.message));
            eprintln!("{c}: dc {:.2e} ac {:.2e}", r.dc, r.ac);
            // ngspice's own current steps by 0.07 % of the limit far inside the limited region (1 uA: 1.0000000 uA at 0.300 V,
            // 1.0006705 uA at 0.325 V); the live part stays on the limit
            let tol = if c.contains("ilimit") { 2e-3 } else { 1e-5 };
            assert!(r.dc < tol && r.ac < 1e-5, "{c}: dc {} ac {} ({})", r.dc, r.ac, r.worst);
        }
    }

    #[test]
    fn xspices_zener_runs_as_the_engines_diode() {
        // MC7905_Sub: the current from 0.7 V forward to 50 mA of breakdown, against ngspice's own code model
        let d = deck(".subckt ZE 1 2 3\na1 1 2 u1\nR1 2 3 100\n.model u1 zener(v_breakdown=5.6 i_breakdown=2.0e-2 i_sat=1.0e-12 n_forward=1.0 limit_switch=FALSE)\n.ends\n");
        let n = translate(&d, "ZE", "other").unwrap();
        assert_eq!(n.units.iter().map(|u| u.ty).collect::<Vec<_>>(), vec!["diode", "res", "res"]);
        bs_ngspice::require_ngspice!();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "ZE".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let r = check(&mut rig, &n, 1e9, false, 12.0, None).unwrap_or_else(|e| panic!("{}", e.message));
        assert!(r.dc < 1e-3, "dc {} ({})", r.dc, r.worst);
    }

    #[test]
    fn a_four_terminal_transistor_keeps_its_substrate_junction_when_the_card_has_one() {
        // LM555: Q1 N5 5 N7 1 NP, substrate on the GND pin, NP has no CJS: dropping the fourth node is exact
        let d = deck(".subckt Q4 1 2 3\nQ1 1 2 3 0 QN\n.model QN NPN(IS=1e-15 BF=100)\n.ends\n");
        let n = translate(&d, "Q4", "timer").unwrap();
        let q = n.units.iter().find(|u| u.ty == "npn").unwrap();
        assert_eq!((q.pins.clone(), q.p["bf"].as_f64()), (vec![0, 1, 2], Some(100.0)));
        // a substrate capacitance makes the fourth node matter: a junction of its own, from the ground to the collector
        let c = deck(".subckt Q4 1 2 3\nQ1 1 2 3 0 QN\n.model QN NPN(IS=1e-15 CJS=1p)\n.ends\n");
        let n = translate(&c, "Q4", "timer").unwrap();
        let j = n.units.iter().find(|u| u.ty == "diode").unwrap();
        assert_eq!((j.pins[1], j.p["cjo"].as_f64()), (0, Some(1e-12)));
        // and only there: the transistor itself keeps neither CJS nor ISS, whatever the card calls them
        for card in ["CJS=1p ISS=1e-15", "CSUB=1p", "CCS=1p"] {
            let c = deck(&format!(".subckt Q4 1 2 3 4\nQ1 1 2 3 4 QN\n.model QN NPN(IS=1e-15 {card})\n.ends\n"));
            let q = translate(&c, "Q4", "npn").unwrap().units.into_iter().find(|u| u.ty == "npn").unwrap();
            assert!(!q.p.contains_key("cjs") && !q.p.contains_key("iss"), "{card}: {:?}", q.p);
        }
        // an LPNP card (LM555's PN model)
        let l = deck(".subckt L 1 2 3\nQ1 1 2 3 0 PN\n.model PN LPNP(BF=25 Cje=.3p Cjc=1.5p Rb=250)\n.ends\n");
        let nl = translate(&l, "L", "timer").unwrap();
        assert_eq!(nl.units[0].ty, "pnp");
    }


    #[test]
    fn a_network_over_200_units_translates_and_is_timed_in_the_live_engine() {
        // 210 resistors in series: more than the old 200-unit cap; `.title` inside the body is skipped
        let mut s = String::from(".subckt BIG 1 2 3\n.title a big network\n");
        let mut node = "1".to_string();
        for k in 0..209 {
            let next = format!("n{k}");
            s.push_str(&format!("R{k} {node} {next} 1\n"));
            node = next;
        }
        s.push_str(&format!("R209 {node} 3 1\nR210 2 0 1k\n.ends\n"));
        let n = translate(&deck(&s), "BIG", "other").unwrap();
        assert_eq!(n.units.len(), 211);
        let names: Vec<String> = ["1", "2", "3"].iter().map(|x| x.to_string()).collect();
        let live = live_cost(&n, &names).unwrap();
        assert_eq!(live.ops, 2);
        assert!(live.ms >= 0.0);
    }

    /// The output stage of the LTspice op-amps: a p-channel VDMOS written back as an n-channel one never matched.
    #[test]
    fn a_p_channel_vdmos_goes_back_as_one() {
        bs_ngspice::require_ngspice!();
        for (card, sign) in [("vto=-300m kp=60m lambda=.1 pchan", 1.0), ("vto=300m kp=60m lambda=.1", -1.0)] {
            let c = against_ngspice(&format!(".subckt X d g s\nM1 d g s s QM temp=27\nV1 s m {}\nR1 m g 10k\nR2 g d 100k\n.model QM VDMOS({card} cgs=0 cgdmax=0 cgdmin=0 cjo=0)\n.ends\n", sign * 0.6), 3);
            assert!(c.dc < 1e-3 && c.ac < 1e-3, "{card}: {} {} {}", c.dc, c.ac, c.worst);
        }
        let n = translate(&deck(".subckt X d g s\nM1 d g s s QM\n.model QM VDMOS(vto=-1 kp=1 pchan)\n.ends\n"), "X", "other").unwrap();
        assert!(spice_subckt(&n, "x").iter().any(|l| l.starts_with(".model") && l.contains("vdmos(pchan ")));
    }

    #[test]
    fn mosfet_cards_map_through_map_model_and_keep_their_geometry() {
        // a level-1 NMOS and a VDMOS card: the model through map_model, the instance geometry / multiplier on the part
        let d = deck(
            ".subckt MOS 1 2 3\nM1 1 2 3 3 NM W=10u L=1u AD=2p AS=3p M=2\nM2 1 2 3 0 VD W=20u L=2u\n\
             .model NM NMOS(LEVEL=1 VTO=1.5 KP=2m LAMBDA=0.01)\n.model VD VDMOS(VTO=2 KP=10 RS=0.1 RD=0.1)\n.ends\n",
        );
        let n = translate(&d, "MOS", "other").unwrap();
        let m: Vec<_> = n.units.iter().filter(|u| u.ty == "nmos").collect();
        assert_eq!(m.len(), 2, "{:?}", n.units);
        assert_eq!(
            (m[0].variant.as_deref(), m[0].p["vto"].as_f64(), m[0].p["w"].as_f64(), m[0].p["l"].as_f64(), m[0].p["ad"].as_f64(), m[0].p["mult"].as_f64()),
            (Some("4pin"), Some(1.5), Some(10e-6), Some(1e-6), Some(2e-12), Some(2.0))
        );
        assert_eq!(m[0].pins, vec![0, 1, 2, 2]);
        assert_eq!((m[1].variant.as_deref(), m[1].p["vto"].as_f64(), m[1].p["w"].as_f64()), (Some("vdmos"), Some(2.0), Some(20e-6)));
        assert_eq!(m[1].pins, vec![0, 1, 2, 3]);
        // the ngspice text of the network: a .model card per MOSFET and the instance geometry on the M line
        let sub = spice_subckt(&n, "x").join("\n");
        for want in [".model mq0 nmos(", ".model mq1 vdmos(", "m0 p0 p1 p2 p2 mq0 l=1e-6 w=1e-5", "m=2"] {
            assert!(sub.contains(want), "{want} in\n{sub}");
        }
        engine_smoke(&n, &["1".into(), "2".into(), "3".into()]).unwrap();
        // a MOSFET model that maps to no live part is refused, with map_model's reason
        let bad = deck(".subckt B 1 2 3\nM1 1 2 3 3 BS W=1u L=1u\n.model BS NMOS(LEVEL=54)\n.ends\n");
        let e = translate(&bad, "B", "other").unwrap_err();
        assert!(e.to_ascii_uppercase().contains("BS") && e.contains("LEVEL=54"), "{e}");
    }

    /// End to end through ngspice: a B-source multiplexer and an E-source amplifier become network records (the tests in
    /// `equiv_multi.rs` / `seq.rs` whose fixtures expected the old fall-through see the mos, logic and sequential families
    /// first now; a part no dedicated family fits goes to the network family).
    #[test]
    fn worker_fits_b_source_parts_and_an_e_source_amplifier_as_networks_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-worker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("n.lib");
        std::fs::write(
            &file,
            "* network worker test models
.SUBCKT MYAMP INP INN OUT VCC GND
Rin INP GND 10Meg
Rin2 INN GND 10Meg
Iq VCC GND 2m
E1 OUT GND VALUE = {1000*(V(INP,GND)-V(INN,GND))}
.ENDS MYAMP
.SUBCKT MYMUX A B S Y
BY Y 0 V = V(S) > 2.5 ? V(B) : V(A)
.ENDS MYMUX
",
        )
        .unwrap();
        let line_of = |name: &str| std::fs::read_to_string(&file).unwrap().lines().position(|l| l.to_ascii_uppercase().starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        for (name, units) in [("MYAMP", 4usize), ("MYMUX", 1)] {
            let o = w.run(&job(name));
            assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{name}: {} {}", o.reason, o.how);
            assert_eq!(o.equiv.as_ref().unwrap()["units"].as_array().map(|u| u.len()), Some(units), "{name}: {:?}", o.equiv);
            // MYAMP names VCC / GND, so it is compared powered; MYMUX (`A B S Y`) has no recognised supplies
            if name == "MYAMP" {
                assert!(o.how.contains("powered check at 5.0 V on VCC"), "{name}: {}", o.how);
                assert!(o.detail.contains("powered check at 5.0 V on VCC"), "{name}: {}", o.detail);
            } else {
                assert!(o.how.contains("unpowered check"), "{name}: {}", o.how);
                assert!(o.detail.contains("unpowered check"), "{name}: {}", o.detail);
            }
            assert!(o.how.chars().count() <= HOW_MAX && !o.how.contains(';'), "{name}: short user text: {}", o.how);
            assert!(!o.detail.is_empty() && o.detail.chars().count() > o.how.chars().count(), "{name}: detail: {}", o.detail);
            // the normalised bench: `err` is a ratio to the limit 1.0, `max` the worst raw 2 % figure
            assert_eq!((o.limit, o.over_limit), (1.0, false), "{name}: limit {} over_limit {} ({})", o.limit, o.over_limit, o.how);
            assert!(o.err <= 1.0 && o.max <= 0.02, "{name}: err {} max {} ({})", o.err, o.max, o.how);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Four translations that were right and were refused by their reference: a depletion P-channel JFET (its VTO sign on
    /// the way back), a TABLE clamp (ngspice rounds the corners of the card), a law with a corner at 0 V (two slopes), and
    /// a card with T_MEASURED beside T_ABS (ngspice drops the first).
    #[test]
    fn worker_keeps_networks_whose_reference_was_wrong() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("r.lib");
        std::fs::write(
            &file,
            "* reference tests
.SUBCKT PJ 1 2 3
R1 3 2 800
J1 1 2 2 PM
.MODEL PM PJF(BETA=3.5m VTO=-1.7 LAMBDA=40m RD=1 RS=1 IS=460f)
.ENDS PJ
.SUBCKT CLAMP 1 2 3
G1 1 3 TABLE {V(1,3)}
+ -5.0v, -1825m
+ -0.8v, -30m
+ -0.4v, 0m
+ 0.0v, 0m
G2 1 2 TABLE {V(2,1)}
+ -5.0v, 1150m
+ -0.8v, 20m
+ -0.4v, 0m
+ 0.0v, 0m
.ENDS CLAMP
.SUBCKT SCHMITT in1 out p v00
E1 e1 v00 in1 v00 1
R1 e1 1 1k
R2 v00 1 2k
R3 1 2 4k
C3 2 v00 1p
R4 2 3 1k
B1 3 v00 V=LIMIT(0, IF( (V(1,v00)>1), (100*(V(1,v00)-1)), 0 ), V(p,v00) )
G2 v00 out 3 v00 -1
RG2 out p 1
.ENDS SCHMITT
.SUBCKT WARM 1 2 3
D1 1 2 DM
R1 2 3 1k
.MODEL DM D(IS=0.0001 N=2 T_MEASURED=60 T_ABS=60)
.ENDS WARM
",
        )
        .unwrap();
        let line_of = |name: &str| std::fs::read_to_string(&file).unwrap().lines().position(|l| l.starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        for name in ["PJ", "CLAMP", "SCHMITT", "WARM"] {
            let o = w.run(&EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() });
            assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{name}: {} {}", o.reason, o.detail);
            assert_eq!(o.detail.contains("beside a corner at 0 V"), name == "SCHMITT", "{name}: {}", o.detail);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// PSpice `U` gates are no elements of the network in the raw text. The converted text spells them as XSPICE gates, and
    /// the network of that text is the part (74AC800, 74F37).
    #[test]
    fn worker_reads_pspice_gates_from_the_converted_text() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-ugate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("u.lib");
        std::fs::write(
            &file,
            "* gate test
.subckt GATES A B C D Y Z
+ optional: DPWR=$G_DPWR DGND=$G_DGND
+ params: MNTYMXDLY=0 IO_LEVEL=0
U1 LOGICEXP(4,2) DPWR DGND A B C D Y Z DLY IO_AC MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
+ LOGIC:
+ Y = {A & B & (C | D)}
+ Z = {~(A ^ D)}
.model DLY ugate (tplhty=6n tphlty=4n)
.model IO_AC uio (drvh=24 drvl=20 inld=4.5p)
.ends GATES
",
        )
        .unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let r = w.run_multi(&EquivJob { id: "GATES".into(), mpn: "GATES".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: "network".into() }, &[]);
        let o = r.chosen.unwrap_or_else(|| panic!("no network: {:?} {:?}", r.why, r.over));
        assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{} {}", o.reason, o.detail);
        assert!(o.how.contains("input pulse check"), "{}", o.how);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An electro-thermal model (Infineon L3: 1 V = 1 degree): on an open case pin its own heat has nowhere to go and the bench
    /// has no operating point. Held at 25 degrees it runs, as in Simulate.
    #[test]
    fn worker_holds_the_case_of_a_thermal_model_at_25_degrees() {
        let n = |v: &str| v.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(heat_pins(&n("ANODE KATODE TCASE TREF")), [2, 3]);
        assert_eq!(heat_pins(&n("drain gate source Tj Tcase")), [4]);
        assert_eq!(heat_pins(&n("D G S Tj Tc")), [4]);
        assert_eq!(heat_pins(&n("D1 G1 S1 TJH TJL TcaseH TcaseL")), [5, 6]);
        assert!(heat_pins(&n("VIN GND TEMP TH OUT")).is_empty(), "a temperature output and a threshold are no case pins");
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-heat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("h.lib");
        std::fs::write(
            &file,
            "* thermal test
.SUBCKT HOT ANODE KATODE Tj Tcase
B1 ANODE m I=1e-3*((V(Tj)+273)/300)^3*(exp(min(V(ANODE,m)*300/(V(Tj)+273)/0.05,60))-1)
R1 m KATODE 0.05
B2 0 Tj I=abs(V(ANODE,KATODE)*V(m,KATODE)/0.05)
R2 Tj Tcase 2
C2 Tj Tcase 1m
.ENDS HOT
",
        )
        .unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let r = w.run_multi(&EquivJob { id: "HOT".into(), mpn: "HOT".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: "network".into() }, &[]);
        let o = r.chosen.unwrap_or_else(|| panic!("no network: {:?} {:?}", r.why, r.over));
        assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{} {}", o.reason, o.detail);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A voltage detector in the shape of ROHM's BU42xx: comparators with a gain of 1e4 and more, all referred to the GND pin.
    /// With that pin open ngspice never ends the DC bench; the retry compares every pin from the GND pin, and they agree.
    #[test]
    fn worker_compares_a_detector_from_its_ground_pin() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-det-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("d.lib");
        std::fs::write(
            &file,
            "* detector test
.subckt DET VOUT VDD GND CT
.subckt CMP p n y s GND
E1 a GND p n 2k
R1 a b 50k
C1 b GND 200p
D1 GND b DC
MP y b s s MPX L=1u W=5m
MN y b GND GND MNX L=1u W=5m
.model MPX PMOS(LEVEL=1 VTO=0)
.model MNX NMOS(LEVEL=1 VTO=0)
.model DC D(IS=1e-10 RS=1m BV=8 IBV=1)
.ends CMP
ES s GND VDD GND 1
VR ref GND 0.6
RA s m 12meg
RB m h 15meg
RH h GND 3meg
MH h y1 GND GND MNH L=1u W=1m
X1 m ref y1 s GND CMP
MP2 q y1 s s MPB L=1u W=8m
MN2 r y1 GND GND MNB L=1u W=8m
RD q r 8meg
RC r CT 2k
RE s w 9meg
RF w GND 9meg
X2 CT w z s GND CMP
MO VOUT z GND GND MNH L=1u W=2m
.model MNH NMOS(LEVEL=1 VTO=0.3)
.model MPB PMOS(LEVEL=1 VTO=0)
.model MNB NMOS(LEVEL=1 VTO=0)
.ends DET
",
        )
        .unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let r = w.run_multi(&EquivJob { id: "DET".into(), mpn: "DET".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: GROUND_MODE.into() }, &[]);
        let o = r.chosen.unwrap_or_else(|| panic!("no network: {:?} {:?}", r.why, r.over));
        assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{} {}", o.reason, o.detail);
        assert!(o.detail.contains("every pin against GND only") && o.detail.contains("powered check at 5.0 V on VDD"), "{}", o.detail);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn worker_checks_a_time_function_on_a_transient_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-tran-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.lib");
        std::fs::write(&file, "* time function test\n.SUBCKT TP 1 2 3\nV1 1 0 PULSE(0 1 1u 1u 1u 5u 10u)\nR1 1 2 1k\nR2 2 3 1k\nC1 2 0 1n\nR3 3 0 10k\n.ENDS TP\n").unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = EquivJob { id: "TP".into(), mpn: "TP".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: "multi".into() };
        let o = w.run(&job);
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{} {}", o.reason, o.how);
        assert!(o.how.contains("5 V transient"), "{}", o.how);
        assert!(o.detail.contains("5 V transient over its time function"), "{}", o.detail);
        // pins `1 2 3`: no supply pins are named, so the record says it was checked unpowered
        assert!(o.how.contains("unpowered check"), "{}", o.how);
        assert!(o.detail.contains("unpowered check"), "{}", o.detail);
        assert_eq!((o.limit, o.over_limit), (1.0, false), "{}", o.how);
        assert!(o.err <= 1.0 && o.max <= 0.02, "err {} max {} ({})", o.err, o.max, o.how);
        // an edge the card leaves out has the same length in both copies (NCS2200: `PULSE 0 2 35u`)
        std::fs::write(&file, "* time function test\n.SUBCKT TP 1 2 3\nV1 4 0 PULSE 0 2 35u\nB1 1 0 V=V(4)>1 ? 1 : 0\nR1 1 2 1k\nR2 2 3 1k\nC1 2 0 1n\nR3 3 0 10k\n.ENDS TP\n").unwrap();
        let o = w.run(&job);
        assert_eq!((o.family.as_str(), o.over_limit), ("network", false), "{} {}", o.how, o.detail);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_amplifier_of_sources_and_resistors_becomes_a_network_record() {
        // the MYAMP fixture of the multi-pin worker test: an E-source amplifier with a current source and two inputs
        let d = deck(".subckt MYAMP INP INN OUT VCC GND\nRin INP GND 10Meg\nRin2 INN GND 10Meg\nIq VCC GND 2m\nE1 OUT GND VALUE = {1000*(V(INP,GND)-V(INN,GND))}\n.ends\n");
        let n = translate(&d, "MYAMP", "other").unwrap();
        let names: Vec<String> = ["INP", "INN", "OUT", "VCC", "GND"].iter().map(|x| x.to_string()).collect();
        assert_eq!(structure(&n, &names), "an active network, with 2 R, 1 I, 1 B");
        assert_eq!(n.units.len(), 4);
        // the differential E source is a behavioural voltage source of the two input voltages
        let b = n.units.iter().find(|u| u.ty == "bsrc").unwrap();
        assert_eq!((b.p["out"].as_str(), b.p["ns"].as_f64()), (Some("v"), Some(0.0)));
        let e = b.p["expr"].as_str().unwrap();
        assert!(e.contains("1e3") && e.contains("v(2,3)") && e.contains("v(4,3)"), "{e}");
        engine_smoke(&n, &names).unwrap();
    }

    #[test]
    fn pspice_global_nodes_inside_a_model_are_shared_internal_nodes() {
        // $G_INTGND / $G_INTVCC (PSpice global nodes of a vendor model) are one node of the flattened network
        let d = deck(".subckt G 1 2 3\nR1 1 $G_MID 1k\nR2 $G_MID 3 1k\nR3 2 0 1k\nE1 $G_MID 0 1 2 2\n.ends\n");
        let n = translate(&d, "G", "opamp").unwrap();
        let r1 = n.units.iter().find(|u| u.p["r"].as_f64() == Some(1000.0)).unwrap();
        let r2 = n.units.iter().filter(|u| u.ty == "res").nth(1).unwrap();
        // R1's second node is the shared node; R2's first node is the same internal node
        assert_eq!(r1.pins[1], r2.pins[0]);
        assert!(r1.pins[1] >= 3, "{:?}", r1.pins);
        engine_smoke(&n, &["1".into(), "2".into(), "3".into()]).unwrap();
    }

    #[test]
    fn a_two_pin_network_with_an_nc_pin_moves_onto_the_two_signal_pins() {
        let d = deck(".subckt D A NC K\nR1 A K 10\nC1 A K 1n\n.ends\n");
        let pins = vec!["A".to_string(), "NC".to_string(), "K".to_string()];
        let n = translate(&d, "D", "other").unwrap();
        assert_eq!((n.npins, n.units.len()), (3, 2));
        assert_eq!(structure(&n, &pins), "a passive network, with 1 R, 1 C");
        let o = EquivOut { equiv: Some(equiv_value(&n)), ..Default::default() };
        let r = two_pin_record(o, &pins).unwrap();
        let units = r.equiv.unwrap()["units"].as_array().unwrap().clone();
        for u in &units {
            assert_eq!(u["pins"].as_array().unwrap().iter().map(|p| p.as_u64().unwrap()).collect::<Vec<_>>(), vec![0, 1]);
        }
        // a network that connects the N.C. pin cannot be placed on a two-pin part
        let d2 = deck(".subckt D A NC K\nR1 A NC 10\nR2 NC K 10\n.ends\n");
        let n2 = translate(&d2, "D", "other").unwrap();
        assert!(two_pin_record(EquivOut { equiv: Some(equiv_value(&n2)), ..Default::default() }, &pins).is_none());
    }

    // --------------------------------------------------------------------------------------- planted wrong networks

    /// The vendor network of the planted tests: an active amplifier with named supply pins, an internal bias reference
    /// (`Vb`, 1 V), a bias-controlled input stage (`B1`), a polynomial output stage (`G2`), a clamp diode on the stage's
    /// output node (`Dclamp`) and an E-source output buffer. The pair sweep drives one pin at a time with every other
    /// pin open, so the five planted errors leave the pair sweep green; the powered comparison sees each of them.
    /// A line beside an E source and a PSpice switch: the magnetics family does not take the E source and asks for the
    /// converted text, but the network family reads the vendor's original text first, where the switch is the engine's
    /// own switch part. The gate driver UCC21521 lost its live network this way.
    #[test]
    fn a_line_beside_other_electronics_keeps_the_original_text() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.lib");
        std::fs::write(
            &file,
            "* a line beside other electronics\n.subckt LSW A B C\nRa A 0 1k\nE1 n1 0 A 0 1\nR1 n1 n2 50\nT1 n2 0 n3 0 Z0=50 TD=1n\nR2 n3 0 50\n\
             S1 n3 B C 0 SWM\nRb B 0 10k\nRc C 0 100k\n.model SWM VSWITCH(RON=10 ROFF=1e6 VON=4 VOFF=1)\n.ends\n",
        )
        .unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = EquivJob { id: "LSW".into(), mpn: "LSW".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: "multi".into() };
        let o = w.run(&job);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{} {}", o.reason, o.how);
        let parts = o.equiv.as_ref().map(|e| e.to_string()).unwrap_or_default();
        assert!(parts.contains("vswitch"), "the switch was read from the converted text: {parts}");
    }

    const PLANTED: &str = ".subckt AMP INP INN OUT VCC GND\n\
Rin1 INP 0 10Meg\nRin2 INN 0 10Meg\n\
Vb nb 0 DC 1.0\nRnb nb 0 10k\n\
B1 0 n1 I = V(nb)*0.05*(V(INP,INN))\nR1 n1 0 2k\n\
G2 0 n2 POLY(1) (n1,0) 0 0.001\nR2 n2 0 2.5k\n\
Dclamp n1 0 DCL\n\
Ebuf n3 0 VALUE = {2.0*V(n2)}\nRout n3 OUT 50\nRload OUT GND 1Meg\n\
Rq VCC 0 10k\nGv VCC 0 POLY(1) (n2,0) 0 0.0001\n\
.model DCL D(IS=1e-15 N=1)\n.ends\n";

    fn planted_names() -> Vec<String> {
        ["INP", "INN", "OUT", "VCC", "GND"].iter().map(|x| x.to_string()).collect()
    }

    /// The planted wrong networks: each is one planted translation error on the same vendor model.
    fn planted_wrong() -> Vec<(&'static str, fn(&mut Network))> {
        vec![
            ("gain x1.2", |n| {
                let e = n.units.iter_mut().find(|u| u.ty == "vcvs").expect("the E buffer");
                scale_gain(e, 1.2);
            }),
            ("missing bias source", |n| {
                let k = n.units.iter().position(|u| u.ty == "vdc" && u.p.get("v").and_then(|v| v.as_f64()) == Some(1.0)).expect("the bias source");
                n.units.remove(k);
            }),
            ("swapped pins", |n| {
                for u in n.units.iter_mut() {
                    for p in u.pins.iter_mut() {
                        *p = match *p {
                            0 => 1,
                            1 => 0,
                            x => x,
                        };
                    }
                }
            }),
            ("wrong POLY coefficient", |n| {
                // the vendor's `G2 0 n2 POLY(1) (n1,0) 0 0.001` is a vccs whose linear POLY coefficient is its gm
                let g = n.units.iter_mut().find(|u| u.ty == "vccs" && u.p.get("gm").and_then(|v| v.as_f64()).is_some_and(|gm| (gm - 0.001).abs() < 1e-12)).expect("the POLY stage");
                let gm = g.p["gm"].as_f64().unwrap();
                g.p.insert("gm".into(), json!(gm * 1.5));
            }),
            ("dropped clamp", |n| {
                let k = n.units.iter().position(|u| u.ty == "diode").expect("the clamp diode");
                n.units.remove(k);
            }),
        ]
    }

    /// Scale the gain of a linear controlled source (`gain`, or the linear term of a one-variable POLY).
    fn scale_gain(u: &mut NetUnit, k: f64) {
        if let Some(g) = u.p.get("gain").and_then(|v| v.as_f64()) {
            u.p.insert("gain".into(), json!(g * k));
        } else if let Some(p) = u.p.get("poly").and_then(|v| v.as_array()) {
            let mut c: Vec<f64> = p.iter().filter_map(|x| x.as_f64()).collect();
            c[1] *= k;
            u.p.insert("poly".into(), json!(c));
        } else {
            panic!("no gain or POLY on {:?}", u);
        }
    }

    fn planted_rig(d: &Deck) -> PinRig<'_> {
        PinRig { deck: d, mode: crate::ng::Mode::Ltpsa, model: "AMP".into(), nodes: vec!["0".into(); 5], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false }
    }

    /// Driven inputs: the amplifier's output must move with them, a part that never answers is idle and proves nothing.
    #[test]
    fn driven_inputs_must_move_something_in_the_vendor_model() {
        bs_ngspice::require_ngspice!();
        let d = deck(PLANTED);
        let base = translate(&d, "AMP", "opamp").unwrap();
        let mut rig = planted_rig(&d);
        let driven = Rails { driven: vec![0, 1], ..Rails::plain(3, 4, 5.0) };
        let p = powered_check(&mut rig, &base, &planted_names(), &driven).unwrap();
        assert!(p.worst_raw() <= MAX_POWERED_ERR && p.driven == 2 && !p.idle(), "{p:?}");
        assert!(p.moved.as_deref().unwrap_or("").starts_with("OUT moves between"), "{p:?}");
        // a planted error stays red with the inputs driven
        let (what, plant) = planted_wrong()[0];
        let mut n = base.clone();
        plant(&mut n);
        assert!(powered_check(&mut rig, &n, &planted_names(), &driven).unwrap().worst_raw() > MAX_POWERED_ERR, "{what}");
        let d = deck(".subckt DEAD A VCC GND\nR1 VCC GND 10k\nR2 A GND 1meg\nD1 GND A DX\n.model DX D(IS=1e-15)\n.ends\n");
        let net = translate(&d, "DEAD", "other").unwrap();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "DEAD".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
        let names: Vec<String> = ["A", "VCC", "GND"].map(String::from).to_vec();
        let p = powered_check(&mut rig, &net, &names, &Rails { driven: vec![0], ..Rails::plain(1, 2, 5.0) }).unwrap();
        assert!(p.worst_raw() <= MAX_POWERED_ERR && p.idle(), "{p:?}");
        // an analog switch between two pins at the same voltage shows nothing: they are taken apart
        let d = deck(".subckt ASW A B IN VCC GND\nR1 VCC GND 10k\nR2 IN GND 1meg\nB1 A B I=V(A,B)*(1e-9+1e-2*V(IN,GND)/5)\n.ends\n");
        let net = translate(&d, "ASW", "other").unwrap();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "ASW".into(), nodes: vec!["0".into(); 5], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
        let names: Vec<String> = ["1", "2", "IN", "VCC", "GND"].map(String::from).to_vec();
        let p = powered_check(&mut rig, &net, &names, &Rails { driven: vec![2], ..Rails::plain(3, 4, 5.0) }).unwrap();
        assert!(p.worst_raw() <= MAX_POWERED_ERR && !p.idle(), "{p:?}");
    }

    /// The five planted wrong networks are red with the powered comparison, and the pair sweep alone misses every one of
    /// them (its DC and AC figures stay within the 1 % / 2 % limits); the correct translation is within both.
    #[test]
    fn planted_wrong_networks_are_red_with_the_powered_check_and_the_pair_sweep_alone_misses_them() {
        bs_ngspice::require_ngspice!();
        let d = deck(PLANTED);
        let names = planted_names();
        let base = translate(&d, "AMP", "opamp").unwrap();
        let mut rig = planted_rig(&d);
        let zero = LiveCost::default();
        // the correct translation: both benches within their limits
        let c0 = check(&mut rig, &base, 1e9, false, MAX_IC_V, None).unwrap();
        let p0 = powered_check(&mut rig, &base, &names, &Rails::plain(3, 4, 5.0)).unwrap();
        let (e0, m0, slow0) = bench_verdict(&c0, Some(&p0), None, &zero);
        eprintln!("correct: pair dc {:.4} % ac {:.4} %; powered vs {:.1} V v {:.3} % i {:.3} % ac {:.3} %; err {e0:.3} max {m0:.5}", c0.dc * 100.0, c0.ac * 100.0, p0.vs, p0.v * 100.0, p0.i * 100.0, p0.ac * 100.0);
        assert!(c0.dc <= MAX_DC_ERR && c0.ac <= MAX_AC_ERR, "the correct network must pass the pair sweep: {c0:?}");
        assert!(p0.worst_raw() <= MAX_POWERED_ERR, "the correct network must pass the powered check: {p0:?}");
        assert!(e0 <= 1.0 && m0 <= MAX_AC_ERR && !slow0, "the correct network must be within its limit: err {e0} max {m0}");
        assert_eq!((p0.supply.as_str(), p0.ground.as_str()), ("VCC", "GND"));
        // the five planted errors: pair sweep alone green, powered comparison red
        for (what, plant) in planted_wrong() {
            let mut n = base.clone();
            plant(&mut n);
            let c = check(&mut rig, &n, 1e9, false, MAX_IC_V, None).unwrap();
            let p = powered_check(&mut rig, &n, &names, &Rails::plain(3, 4, 5.0)).unwrap();
            let (e_pair, _, _) = bench_verdict(&c, None, None, &zero);
            let (e, _, _) = bench_verdict(&c, Some(&p), None, &zero);
            let why = over_reason(&c, Some(&p), None, &zero, false);
            eprintln!(
                "planted {what}: pair dc {:.4} % ac {:.4} % (pair-only err {e_pair:.3}); powered v {:.2} % i {:.2} % ac {:.2} % ({}) -> err {e:.2}; {why}",
                c.dc * 100.0,
                c.ac * 100.0,
                p.v * 100.0,
                p.i * 100.0,
                p.ac * 100.0,
                p.worst
            );
            assert!(c.dc <= MAX_DC_ERR && c.ac <= MAX_AC_ERR, "{what}: the pair sweep alone should miss it, but DC {:.3} % / AC {:.3} %", c.dc * 100.0, c.ac * 100.0);
            assert!(e_pair <= 1.0, "{what}: the pair sweep alone must be within its limit, got err {e_pair}");
            assert!(p.worst_raw() > MAX_POWERED_ERR, "{what}: the powered check must catch it: {p:?}");
            assert!(e > 1.0, "{what}: the normalised bench err must be over its limit 1.0, got {e}");
            assert!(why.contains("powered check deviation") && why.contains("2 % limit"), "{what}: the reason must name the powered check: {why}");
        }
    }

    /// Most vendor op-amps number their pins, so the names show no supply: the header's pin order powers them, with both
    /// inputs driven. The planted errors turn red there. A part of diodes and controlled sources is powered too.
    #[test]
    fn an_amplifier_with_numbered_pins_is_checked_under_power() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-numbered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.lib");
        let body = ["INP", "INN", "OUT", "VCC", "GND"].iter().enumerate().fold(PLANTED.to_string(), |s, (k, n)| {
            s.split_inclusive(|c: char| !c.is_ascii_alphanumeric()).map(|w| if w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric()) == *n { w.replacen(n, &(k + 1).to_string(), 1) } else { w.to_string() }).collect()
        });
        std::fs::write(&file, format!("* CONNECTIONS: NON-INVERTING INPUT\n* | INVERTING INPUT\n* | | OUTPUT\n* | | | POSITIVE POWER SUPPLY\n* | | | | NEGATIVE POWER SUPPLY\n* | | | | |\n{body}")).unwrap();
        let job = EquivJob { id: "AMPN".into(), mpn: "AMP".into(), kind: "opamp".into(), path: file.clone(), line: 7, native_only: false, mode: "multi".into() };
        let names: Vec<String> = (1..=5).map(|k| k.to_string()).collect();
        let r = amplifier_rails(&job, &names);
        assert_eq!((r[0].rails.clone(), r[0].driven.clone()), (vec![(3, 5.0), (4, -5.0)], vec![0, 1]), "{r:?}");
        assert!(amplifier_rails(&EquivJob { kind: "other".into(), ..job.clone() }, &names).is_empty());
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let o = w.run(&job);
        assert_eq!((o.status.as_str(), o.family.as_str(), o.over_limit), ("fit", "network", false), "{} {}", o.reason, o.how);
        assert!(o.detail.contains("powered check at 5.0, -5.0 V on 4, 5 (2 driven inputs"), "{}", o.detail);
        for (what, plant) in planted_wrong() {
            MUTATE.with(|m| *m.borrow_mut() = Some(plant));
            let o = w.run(&job);
            MUTATE.with(|m| *m.borrow_mut() = None);
            assert!(o.over_limit, "{what}: {}", o.detail);
        }
    }

    /// The planted wrong networks through the whole family path: the record is kept (never an N-port placeholder and
    /// never silently accepted), flagged `over_limit` with its `limit` 1.0, the normalised `err` over 1.0 and the reason
    /// and numbers in `how`; the correct network stays within its limit and its `how` carries the powered numbers.
    #[test]
    fn a_planted_wrong_network_keeps_its_record_over_limit_with_the_reason_in_how() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-planted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.lib");
        std::fs::write(&file, format!("* planted wrong networks\n{PLANTED}")).unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = EquivJob { id: "AMP".into(), mpn: "AMP".into(), kind: "opamp".into(), path: file.clone(), line: 2, native_only: false, mode: "multi".into() };
        let run = |w: &mut crate::equiv::EquivWorker, plant: Option<fn(&mut Network)>| {
            MUTATE.with(|m| *m.borrow_mut() = plant);
            let o = w.run(&job);
            MUTATE.with(|m| *m.borrow_mut() = None);
            o
        };
        let o = run(&mut w, None);
        eprintln!("correct record: err {} max {} limit {} over_limit {} how: {}", o.err, o.max, o.limit, o.over_limit, o.how);
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{} {}", o.reason, o.how);
        assert_eq!((o.limit, o.over_limit), (1.0, false), "{}", o.how);
        assert!(o.err <= 1.0, "err {} ({})", o.err, o.how);
        assert!(o.how.contains("powered check at 5.0 V on VCC"), "{}", o.how);
        assert!(o.how.chars().count() <= HOW_MAX && !o.how.contains(';') && !o.how.contains('('), "{}", o.how);
        assert!(o.detail.contains("powered check at 5.0 V on VCC"), "{}", o.detail);
        assert!(o.detail.contains("inputs at mid-supply +-10 mV"), "{}", o.detail);
        assert!(o.detail.contains("; live engine: "), "{}", o.detail);
        // no machine timing in a stored record
        assert!(!o.detail.contains("ms/") && !o.how.contains("ms/"), "{} {}", o.how, o.detail);
        assert!(!o.how.contains("over the limit") && !o.detail.contains("over the limit"), "{}", o.detail);
        for (what, plant) in planted_wrong() {
            let o = run(&mut w, Some(plant));
            eprintln!("planted {what}: err {} max {} limit {} over_limit {} how: {}", o.err, o.max, o.limit, o.over_limit, o.how);
            assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "network"), "{what}: {} {}", o.reason, o.how);
            assert_eq!((o.limit, o.over_limit), (1.0, true), "{what}: limit {} over_limit {} ({})", o.limit, o.over_limit, o.how);
            assert!(o.err > 1.0, "{what}: err {} must be over its limit 1.0 ({})", o.err, o.how);
            assert!(o.how.contains("over the limit"), "{what}: {}", o.how);
            assert!(o.how.chars().count() <= HOW_MAX && !o.how.contains(';'), "{what}: {}", o.how);
            assert!(o.detail.contains("over the limit: powered check deviation"), "{what}: {}", o.detail);
            assert!(o.detail.contains("2 % limit"), "{what}: {}", o.detail);
        }
        // the hook leaves nothing behind: the next part is the correct translation again
        let o = run(&mut w, None);
        assert!(!o.over_limit && o.err <= 1.0, "{}", o.how);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The live budget: "too slow live" is the reason a network over the ms/step budget is flagged over_limit; the
    /// budget is the one constant [`MAX_LIVE_MS`] (0 = report only) and the debug engine is not judged.
    #[test]
    fn the_live_budget_names_too_slow_live_and_the_reasons_cover_each_bench() {
        let live = LiveCost { ops: 4, ms: 40.0, steps: 10, step_ms: 500.0, sim: 1e-5, tran_note: None, shunt: false, open: None };
        assert_eq!((live.ms_per_op(), live.ms_per_step()), (10.0, 50.0));
        assert!((live.rate() - 2e-5).abs() < 1e-12, "rate {}", live.rate());
        assert!(over_live_budget(50.0, 16.7), "50 ms/step is over a 16.7 ms budget");
        assert!(!over_live_budget(1.0, 16.7), "1 ms/step is inside a 16.7 ms budget");
        assert!(!over_live_budget(50.0, 0.0), "a budget of 0 is report only");
        assert!(!over_live_budget(f64::NAN, 16.7) && !over_live_budget(f64::INFINITY, 16.7));
        // the too-slow reason carries the numbers and the words "too slow live"
        let c = Checked::default();
        let why = over_reason(&c, None, None, &live, true);
        assert!(why.starts_with("too slow live: 50.000 ms per transient step"), "{why}");
        assert!(why.contains("16.7 ms live budget"), "{why}");
        // the pair sweep's own reasons
        let c = Checked { dc: 0.05, ac: 0.03, worst: "pins 1-2 at 0.000 V".into(), ..Default::default() };
        let why = over_reason(&c, None, None, &live, false);
        assert!(why.contains("pair sweep DC deviation 5.00 % (1 % limit, worst pins 1-2 at 0.000 V)"), "{why}");
        assert!(why.contains("pair sweep AC deviation 3.00 % (2 % limit)"), "{why}");
        assert!(!why.contains("too slow live") && !why.contains("powered check"), "{why}");
        // a network inside the bench but over the live budget is still over its limit (the debug engine is not judged)
        let c = Checked::default();
        let (e, m, slow) = bench_verdict(&c, None, None, &live);
        assert_eq!((e, m), (0.0, 0.0));
        assert_eq!(slow, !cfg!(debug_assertions), "the live budget is judged in the release engine only");
        // a powered over-limit record: the worst figure and the 2 % limit are in the reason
        let p = Powered { vs: 5.0, supply: "VCC".into(), ground: "GND".into(), pins: 5, v: 0.091, i: 0.01, ac: 0.02, worst: "pin OUT at 3.910 V vendor / 4.280 V network".into(), ..Default::default() };
        let why = over_reason(&c, Some(&p), None, &live, false);
        assert!(why.contains("powered check deviation 9.10 % (2 % limit): pin OUT at 3.910 V vendor / 4.280 V network"), "{why}");
        // the verdict normalises each bench against its own limit: 1 % DC, 2 % everything else
        let c = Checked { dc: 0.008, ac: 0.01, ..Default::default() };
        let (e, m, _) = bench_verdict(&c, Some(&p), None, &LiveCost::default());
        assert!((e - 0.091 / 0.02).abs() < 1e-9 && (m - 0.091).abs() < 1e-9, "err {e} max {m}");
    }

    /// Division by zero in a bsrc: a voltage-driven NTC's `G ... VALUE {V(RP,RN)/V(AOUT)}` (Vishay NTC_BASE, 3 pins)
    /// is a bsrc whose divisor node is held at 0 V until the 1 A current source drives it through the 1 Ohm resistor, so
    /// the first Newton iterate is 0/0. The value stays ngspice's PTdivide and the slopes are bounded (1e9), so the live
    /// engine's operating-point smoke runs every connected pin pair and the transient bench runs; the old 1e32 slope
    /// read as `singular at net ...` on the first pair with both bsrc nodes free.
    #[test]
    fn a_bsrc_division_by_a_carrier_that_starts_at_zero_runs_in_the_live_engine() {
        // the NTC's structure: the temperature carrier `x` is 1 A into 1 Ohm (so 0 V before the first solve, then 1 V),
        // and the conductance between RN and RP is V(RP,RN)/V(x)
        let d = deck(".subckt VTN RN RP Ti\nR1 RN x 1\nI1 RN x 1\nG1 RN RP VALUE = {V(RP,RN)/V(x)}\n.ends\n");
        let n = translate(&d, "VTN", "other").unwrap();
        let b = n.units.iter().find(|u| u.ty == "bsrc").expect("the G VALUE is a bsrc");
        assert_eq!(b.p["expr"], json!("(v(2,3)/v(4))"), "{:?}", b.p);
        let names: Vec<String> = ["RN", "RP", "Ti"].iter().map(|x| x.to_string()).collect();
        let live = live_cost(&n, &names).unwrap();
        assert!(live.ops >= 2, "{live:?}");
        assert!(!live.shunt, "no node of this deck floats: {live:?}");
        engine_smoke(&n, &names).unwrap();
    }

    /// DC reference for a floating node: a translated network node with no DC path (an internal node held only
    /// by a capacitor, NVT4858HK's FALLSTART node) is solved by the engine's rshunt-like gmin-shunt, as a top-level
    /// floating net already was; the live cost records that the shunt was needed. The same deck with the capacitor on
    /// the pins has no floating node and no shunt.
    #[test]
    fn a_floating_internal_node_of_a_translated_network_is_solved_with_the_gmin_shunt() {
        let d = deck(".subckt FL 1 2\nR1 1 2 1k\nC1 x 0 1p\n.ends\n");
        let n = translate(&d, "FL", "other").unwrap();
        assert_eq!(n.nodes, 1, "x is an internal node");
        let names: Vec<String> = ["1", "2"].iter().map(|x| x.to_string()).collect();
        let live = live_cost(&n, &names).unwrap();
        assert!(live.shunt, "the floating internal node needs the gmin-shunt: {live:?}");
        let ok = deck(".subckt OK 1 2\nR1 1 2 1k\nC1 1 0 1p\n.ends\n");
        let no = translate(&ok, "OK", "other").unwrap();
        assert_eq!(no.nodes, 0);
        let nolive = live_cost(&no, &names).unwrap();
        assert!(!nolive.shunt, "no node floats: {nolive:?}");
    }
}
