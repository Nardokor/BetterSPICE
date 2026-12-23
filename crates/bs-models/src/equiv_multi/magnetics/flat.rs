//! Reading a magnetics subcircuit: flatten `X` instances, evaluate `.param` / `.func` and the element values, and
//! return the elements the magnetics family translates.
//!
//! The deck reading, parameter evaluation and element tokenisation follow the network family's translator (the same
//! rules: PSpice / LTspice instance parameters, `.param` forward references, nested `X`, `{...}` groups, SPICE scale
//! letters). The elements are the ones a coupled-inductor / transmission-line model is made of: `R`, `C`, `L` (with
//! LTspice's `Rser` / `Rpar` / `Cpar`), `K` (two or more inductors), `T` (lossless, `Z0` / `TD`), and `O` on an
//! `LTRA` `.model` (`R`, `L`, `C`, `G`, `LEN`). Anything else (diodes, transistors, sources, switches, behavioural
//! sources) is refused, and the caller lets the other families try.

use crate::fit_error::FitError;
use crate::deck::Deck;
use crate::parse::{parse_model_card, parse_subckt_header, Param};
use std::collections::HashMap;

/// A number as SPICE text (a compact `e` form).
fn spnum(x: f64) -> String {
    if x == 0.0 {
        "0".into()
    } else {
        let s = format!("{x:e}");
        s
    }
}

/// One flattened element, its nodes still named (`pin:<name>` for a subcircuit pin, `prefix + name` for an internal
/// node, [`GND_NODE`] for the circuit ground).
#[derive(Clone, Debug)]
pub enum Mel {
    R { a: String, b: String, r: f64 },
    C { a: String, b: String, c: f64, rser: f64, rpar: f64 },
    L { name: String, a: String, b: String, l: f64, rser: f64, rpar: f64, cpar: f64 },
    /// `name` = the full (prefixed) element name; `refs` = the full names of the coupled inductors, in card order
    K { name: String, refs: Vec<String>, k: f64 },
    /// `T a+ a- b+ b- Z0= TD=`: lossless line
    T { a: String, b: String, c: String, d: String, z0: f64, td: f64 },
    /// `O a+ a- b+ b- model` on an `LTRA` `.model`: R, L, C, G per unit length and the line length
    O { a: String, b: String, c: String, d: String, r: f64, l: f64, c_per: f64, g: f64, len: f64 },
}

/// The flattened model: the elements, the subcircuit pins in order, and which element families it uses.
#[derive(Clone, Debug, Default)]
pub struct FlatNet {
    pub elements: Vec<Mel>,
    pub pins: Vec<String>,
    pub has_k: bool,
    pub has_o: bool,
    pub has_t: bool,
    /// node tokens chosen by an LTspice if() / ?: expression: ngspice cannot evaluate a node expression inside
    /// a subcircuit (it makes an unnamed node), so the vendor text cannot be run as written
    pub expr_nodes: usize,
}

/// A translation failure: `magnetic` says whether the model uses a coupled inductor (`K`), a lossy line (`O`) or a
/// transmission line (`T`) at all. A failure on such a model is the magnetics family's to explain; a failure on
/// anything else (a diode network, an op-amp) leaves the reason to the network family.
#[derive(Clone, Debug)]
pub struct FlatErr {
    pub msg: String,
    pub magnetic: bool,
}

impl FlatErr {
    fn new(msg: impl Into<String>, magnetic: bool) -> FlatErr {
        FlatErr { msg: msg.into(), magnetic }
    }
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

#[derive(Clone, Debug, Default)]
struct Sub {
    pins: Vec<String>,
    params: Vec<Param>,
    body: Vec<String>,
    models: HashMap<String, String>,
    subs: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Lib {
    subs: HashMap<String, Sub>,
    models: HashMap<String, String>,
    globals: Vec<String>,
}

fn read_deck(deck: &Deck) -> Lib {
    let mut lib = Lib::default();
    let mut stack: Vec<String> = vec![];
    for l in logical(deck) {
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

/// `.param` cards of `lines` into `env`, in passes until nothing more evaluates (forward references).
fn param_lines<'a>(lines: impl IntoIterator<Item = &'a String>, env: &mut HashMap<String, f64>) {
    let cards: Vec<&String> = lines.into_iter().collect();
    for _ in 0..8 {
        let mut changed = false;
        for l in &cards {
            for (k, v) in crate::convert::param_assignments(l) {
                if let Ok(x) = eval(&v, env) {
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

/// A number or a constant expression, with nested `{...}` groups (numparam) written out first; the same evaluator the
/// network family uses (arithmetic first, then the engine's expression grammar for the rest).
fn eval(v: &str, env: &HashMap<String, f64>) -> Result<f64, FitError> {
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
        return Err(format!("not a constant (`{}`)", shorten(&t)).into());
    }
    let e = map_idents(&e, &|id| env.get(id).filter(|x| x.is_finite()).map(|x| spnum(*x)));
    let e = spice_numbers(&e);
    let prog = bs_engine::devices::bsrc::Prog::compile(&e, 0, 0).map_err(|_| format!("not a constant (`{}`)", shorten(&t)))?;
    if prog.uses_time || !prog.pins.is_empty() || prog.senses > 0 {
        return Err(format!("not a constant (`{}`)", shorten(&t)).into());
    }
    let (mut grad, mut stack, mut gs) = (vec![], vec![], vec![]);
    let x = bs_engine::devices::bsrc::eval(&prog, &[], 0.0, &mut grad, &mut stack, &mut gs);
    if x.is_finite() {
        Ok(x)
    } else {
        Err(format!("not a constant (`{}`)", shorten(&t)).into())
    }
}

/// SPICE numbers in an expression written out with their scale letters folded (`1F` -> `1e-15`, `200n` -> `2e-7`).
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

/// A node token with an LTspice conditional (`{if(DY,-1,22)}` or the converted `{((DY) ? (-1) : (22))}`): the
/// condition is evaluated with the subcircuit's parameters and the chosen branch is the node name.
fn node_expr(t: &str, env: &HashMap<String, f64>) -> String {
    let mut s = t.trim().to_string();
    for _ in 0..8 {
        let outer = s.trim().to_string();
        let inner = if outer.starts_with('{') && outer.ends_with('}') && outer.len() >= 2 { outer[1..outer.len() - 1].trim().to_string() } else { outer.clone() };
        let inner = strip_outer(&inner, '(', ')').trim().to_string();
        if let Some((cond, a, b)) = split_ternary(&inner) {
            let c = eval(&cond, env).unwrap_or(1.0);
            s = if c != 0.0 { a } else { b };
            continue;
        }
        if inner.to_ascii_lowercase().starts_with("if(") {
            if let Some((args, _)) = call_args(&inner, 2) {
                if args.len() >= 3 {
                    let c = eval(&args[0], env).unwrap_or(1.0);
                    s = if c != 0.0 { args[1].clone() } else { args[2].clone() };
                    continue;
                }
            }
        }
        if inner == outer {
            break;
        }
        s = inner;
    }
    s.trim().trim_matches(|c| c == '{' || c == '}').trim().to_string()
}

/// `(cond, then, else)` of a top-level `cond ? then : else`.
fn split_ternary(s: &str) -> Option<(String, String, String)> {
    let b = s.as_bytes();
    let mut d = 0i32;
    let mut q = None;
    for (k, &c) in b.iter().enumerate() {
        match c {
            b'(' | b'{' => d += 1,
            b')' | b'}' => d -= 1,
            b'?' if d == 0 => {
                q = Some(k);
                break;
            }
            _ => {}
        }
    }
    let q = q?;
    let mut d = 0i32;
    for (k, &c) in b.iter().enumerate().skip(q + 1) {
        match c {
            b'(' | b'{' => d += 1,
            b')' | b'}' => d -= 1,
            b':' if d == 0 => {
                let a = strip_outer(&s[q + 1..k], '(', ')').trim().to_string();
                let bb = strip_outer(&s[k + 1..], '(', ')').trim().to_string();
                return Some((s[..q].trim().to_string(), a, bb));
            }
            _ => {}
        }
    }
    None
}

/// Identifiers of an expression replaced by `f(name)` (None keeps the name); `v(...)` / `i(...)` and numbers with
/// their scale letters are copied as they are.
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
fn inline_funcs(s: &str, funcs: &HashMap<String, Func>, depth: usize) -> Result<String, FitError> {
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
                    return Err(format!(".func {name} called with {} arguments for its {}", args.len(), f.args.len()).into());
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
fn braces(s: &str, env: &HashMap<String, f64>) -> Result<String, FitError> {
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

/// A number token of an expression with its scale letters (ngspice INPevaluate: T G MEG K MIL M U N P F A, the letters
/// after the scale ignored; an `x` after a number is ignored too).
fn expr_number(t: &str) -> Option<f64> {
    let low = t.to_ascii_lowercase();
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

/// The circuit ground inside a model (node `0`, or `gnd` when no pin is called that).
pub const GND_NODE: &str = "<gnd>";

/// One R / C / L value with the LTspice instance parameters a coupled inductor model carries.
#[derive(Clone, Copy, Debug, Default)]
struct Rcl {
    val: f64,
    rser: f64,
    rpar: f64,
    cpar: f64,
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

struct Flat<'a> {
    lib: &'a Lib,
    els: Vec<Mel>,
    globals: Vec<String>,
    /// which magnetic element types the model uses (for the failure reason and the family claim)
    has_k: bool,
    has_o: bool,
    has_t: bool,
    expr_nodes: std::cell::Cell<usize>,
}

impl Flat<'_> {
    fn node(&self, n: &str, map: &HashMap<String, String>, prefix: &str, env: &HashMap<String, f64>) -> Result<String, FitError> {
        // a node chosen by an LTspice conditional: {if(DY,-1,22)} in the raw text, {((DY) ? (-1) : (22))} after
        // the converter's if->ternary rule
        let owned;
        let n = if n.starts_with('{') || n.contains('?') || n.to_ascii_lowercase().starts_with("if(") {
            owned = node_expr(n, env);
            if owned != n.trim() {
                self.expr_nodes.set(self.expr_nodes.get() + 1);
            }
            owned.as_str()
        } else {
            n
        };
        let n = n.to_ascii_lowercase();
        if let Some(m) = map.get(&n) {
            return Ok(m.clone());
        }
        if n == "0" || n == "gnd" {
            return Ok(GND_NODE.to_string());
        }
        if self.globals.contains(&n) {
            return Err(format!("it uses the global node `{n}` inside the model").into());
        }
        if n.starts_with("$g_") {
            return Ok(n);
        }
        Ok(format!("{prefix}{n}"))
    }

    /// A parameter value as a number: `spice_num` / expressions, and a trailing `/m` or `/ft` unit (`723NH/m` in an
    /// LTRA `.model` card) ignored.
    fn ev(&self, v: &str, env: &HashMap<String, f64>) -> Result<f64, FitError> {
        match eval(v, env) {
            Ok(x) => Ok(x),
            Err(e) => {
                if let Some((head, _)) = v.split_once('/') {
                    if let Ok(x) = eval(head, env) {
                        return Ok(x);
                    }
                }
                Err(e)
            }
        }
    }

    /// Value of an R / C / L: the first plain token, or `r=` / `c=` / `l=` / `value=`; with `m=` divided (R, L) or
    /// multiplied (C); LTspice `Rser` / `Rpar` / `Cpar` returned beside it.
    fn rcl(&self, letter: char, rest: &[String], env: &HashMap<String, f64>, scope: &[String]) -> Result<Rcl, FitError> {
        let (mut vals, kv) = split_inst(rest);
        if vals.len() == 2 && kv.iter().any(|(k, _)| k == "tc") && crate::text::spice_num(&vals[1]).is_some() {
            vals.pop();
        }
        let key = match letter {
            'r' => "r",
            'c' => "c",
            _ => "l",
        };
        let mut scale = 1.0;
        if vals.len() == 2 {
            let k = vals.iter().position(|v| eval(v, env).is_err()).ok_or_else(|| format!("{} `{}` carries two values", letter.to_ascii_uppercase(), rest.join(" ")))?;
            let mname = vals.remove(k).to_ascii_lowercase();
            let (mtype, params) = self.model_params(&mname, scope, 0)?;
            if !matches!((letter, mtype.as_str()), ('r', "R" | "RES") | ('c', "C" | "CAP") | ('l', "L" | "IND")) {
                return Err(format!("{} model {mname} of type {mtype}", letter.to_ascii_uppercase()).into());
            }
            let nums = crate::map::numeric(&params, env).map_err(|k| format!("{} model {mname}: {k} is not a constant", letter.to_ascii_uppercase()))?;
            let tnom = nums.get("tnom").or_else(|| nums.get("t_measured")).copied().unwrap_or(27.0);
            let temp = nums.get("t_abs").copied().unwrap_or(27.0);
            let dt = temp - tnom;
            for (k, v) in &nums {
                match k.as_str() {
                    "tc1" | "tc2" | "tce" | "tnom" | "t_measured" | "t_abs" | "kf" | "af" | "noisy" => {}
                    "r" | "c" | "l" => scale = *v,
                    _ => return Err(format!("{} model {mname} parameter {k}", letter.to_ascii_uppercase()).into()),
                }
            }
            if dt != 0.0 {
                if nums.contains_key("tce") {
                    return Err(format!("{} model {mname}: an exponential temperature coefficient away from TNOM", letter.to_ascii_uppercase()).into());
                }
                if letter != 'l' {
                    scale *= 1.0 + nums.get("tc1").copied().unwrap_or(0.0) * dt + nums.get("tc2").copied().unwrap_or(0.0) * dt * dt;
                }
            }
        }
        let txt = kv.iter().find(|(k, _)| k == key || k == "value").map(|(_, v)| v.clone()).or_else(|| vals.first().cloned()).ok_or_else(|| format!("a {} without a value", letter.to_ascii_uppercase()))?;
        if vals.len() > 1 {
            return Err(format!("{} `{}` carries a model or extra values", letter.to_ascii_uppercase(), rest.join(" ")).into());
        }
        let mut x = self.ev(&txt, env).map_err(|_| format!("the {} value `{txt}` is not a constant", letter.to_ascii_uppercase()))? * scale;
        let mut out = Rcl { val: x, ..Default::default() };
        for (k, v) in &kv {
            match k.as_str() {
                "m" | "mult" => {
                    let m = eval(v, env).map_err(|_| format!("m={v} is not a constant"))?;
                    if m <= 0.0 {
                        return Err(format!("m={v}").into());
                    }
                    x = if letter == 'c' { x * m } else { x / m };
                }
                "rser" | "rpar" | "cpar" => {
                    let y = self.ev(v, env).map_err(|_| format!("{k}={v} is not a constant"))?;
                    if y < 0.0 || !y.is_finite() {
                        return Err(format!("{k}={v}").into());
                    }
                    match k.as_str() {
                        "rser" => out.rser = y,
                        "rpar" if letter != 'r' => out.rpar = y,
                        "cpar" if letter == 'l' => out.cpar = y,
                        _ => return Err(format!("{} parameter `{k}`", letter.to_ascii_uppercase()).into()),
                    }
                }
                "ic" | "tc" | "tc1" | "tc2" | "tce" | "tnom" | "temp" | "dtemp" | "t_abs" | "t_measured" => {}
                k if k == key || k == "value" => {}
                _ => return Err(format!("{} parameter `{k}`", letter.to_ascii_uppercase()).into()),
            }
        }
        if !x.is_finite() || x < 0.0 {
            return Err(format!("{} = {x}", letter.to_ascii_uppercase()).into());
        }
        out.val = x;
        // LTspice reads Rser=0 / Rpar=0 / Cpar=0 as "not there"
        if out.rser == 0.0 {
            out.rser = 0.0;
        }
        Ok(out)
    }

    fn global_env(&self) -> HashMap<String, f64> {
        let mut env = HashMap::new();
        env.insert("temp".into(), 27.0);
        param_lines(self.lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".param")), &mut env);
        env
    }

    /// The `.model` card of a name: the innermost subcircuit that defines it, else the deck's.
    fn model_card(&self, name: &str, scope: &[String]) -> Option<&String> {
        for s in scope.iter().rev() {
            if let Some(m) = self.lib.subs.get(s).and_then(|s| s.models.get(name)) {
                return Some(m);
            }
        }
        self.lib.models.get(name)
    }

    /// The `.model` parameters with an `AKO:` base folded in (base first, the card's own after).
    fn model_params(&self, name: &str, scope: &[String], depth: usize) -> Result<(String, Vec<Param>), FitError> {
        let card = self.model_card(name, scope).ok_or_else(|| format!("no .model {name}"))?;
        let (_, mtype, ako, params) = parse_model_card(card).ok_or_else(|| format!("the .model card of {name} does not read"))?;
        let Some(base) = ako else { return Ok((mtype.to_ascii_uppercase(), params)) };
        if depth > 4 {
            return Err(format!("AKO chain of {name} too deep").into());
        }
        let (bt, mut bp) = self.model_params(&base.to_ascii_lowercase(), scope, depth + 1)?;
        bp.extend(params);
        Ok((if mtype.is_empty() { bt } else { mtype.to_ascii_uppercase() }, bp))
    }

    /// An `O` line's `LTRA` `.model`: R, L, C, G per unit length and LEN.
    fn ltra_of(&self, mname: &str, scope: &[String], env: &HashMap<String, f64>) -> Result<(f64, f64, f64, f64, f64), FitError> {
        let (mtype, params) = self.model_params(mname, scope, 0)?;
        if mtype != "LTRA" {
            return Err(format!("lossy line model {mname} of type {mtype} (only LTRA is translated)").into());
        }
        let get = |key: &str| -> Result<Option<f64>, FitError> {
            let Some(p) = params.iter().rev().find(|p| p.key == key) else { return Ok(None) };
            let Some(v) = &p.value else { return Ok(None) };
            self.ev(v, env).map(Some).map_err(|_| format!("LTRA model {mname}: {key} = {v} is not a constant").into())
        };
        let (r, l, c, g, len) = (get("r")?.unwrap_or(0.0), get("l")?, get("c")?, get("g")?.unwrap_or(0.0), get("len")?.unwrap_or(1.0));
        let (Some(l), Some(c)) = (l, c) else { return Err(format!("LTRA model {mname} has no L or C").into()) };
        if !(l > 0.0 && c > 0.0) {
            return Err(format!("LTRA model {mname}: L = {l} H/m and C = {c} F/m must be above 0").into());
        }
        if !(r >= 0.0 && g >= 0.0 && len > 0.0) || ![r, g, len].iter().all(|x| x.is_finite()) {
            return Err(format!("LTRA model {mname}: R = {r}, G = {g}, LEN = {len} are not usable").into());
        }
        Ok((r, l, c, g, len))
    }

    /// The errors of the `walk` below: an element this family does not translate, or a card it cannot evaluate.
    fn magnetic(&self) -> bool {
        self.has_k || self.has_o || self.has_t
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(&mut self, name: &str, map: &HashMap<String, String>, env: &HashMap<String, f64>, prefix: &str, scope: &[String], depth: usize, funcs: &HashMap<String, Func>) -> Result<(), FlatErr> {
        let mag = |f: &Flat, msg: String| FlatErr::new(msg, f.magnetic());
        if depth > 8 {
            return Err(mag(self, "subcircuits nested more than 8 deep".into()));
        }
        let sub = self.lib.subs.get(name).ok_or_else(|| FlatErr::new(format!("no .subckt {name}"), self.magnetic()))?.clone();
        // a failure on a model that carries a K / T / O card anywhere in its text is the magnetics family's to
        // name, even when the card it could not read comes before the magnetic one
        let hint = self.magnetic() || self.lib.subs.values().any(|s| s.body.iter().any(|l| is_magnetic_card(l)));
        let mut env = env.clone();
        param_lines(sub.body.iter().filter(|l| l.to_ascii_lowercase().starts_with(".param")), &mut env);
        let mut scope = scope.to_vec();
        scope.push(name.to_string());
        let mut funcs = funcs.clone();
        for l in sub.body.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
            let (n, f) = parse_func(l).ok_or_else(|| mag(self, format!("the `.func` card `{}` does not read", shorten(l))))?;
            funcs.insert(n, f);
        }
        let funcs = &funcs;
        for l in &sub.body {
            let toks = crate::deck::inst_tokens(l);
            let Some(first) = toks.first() else { continue };
            if first.starts_with('.') {
                let d = first.to_ascii_lowercase();
                if matches!(d.as_str(), ".param" | ".ic" | ".nodeset" | ".options" | ".option" | ".temp" | ".end" | ".func" | ".title" | ".backanno" | ".save" | ".probe" | ".plot" | ".print" | ".meas" | ".measure") {
                    continue;
                }
                return Err(mag(self, format!("the `{d}` card inside the subcircuit")));
            }
            let Some(letter) = first.chars().next().map(|c| c.to_ascii_lowercase()) else { continue };
            let need = |n: usize| -> Result<(), FlatErr> { if toks.len() < n { Err(FlatErr::new(format!("a short card `{l}`"), hint)) } else { Ok(()) } };
            let short = |m: String| FlatErr::new(m, hint);
            match letter {
                'r' | 'c' | 'l' => {
                    need(4)?;
                    let (a, b) = (self.node(&toks[1], map, prefix, &env).map_err(|m| short(m.into()))?, self.node(&toks[2], map, prefix, &env).map_err(|m| short(m.into()))?);
                    let vals: Result<Vec<String>, FitError> = toks[3..].iter().map(|t| if t.contains('(') { inline_funcs(t, funcs, 0) } else { Ok(t.clone()) }).collect();
                    let x = self.rcl(letter, &vals.map_err(|m| short(m.into()))?, &env, &scope).map_err(|m| short(m.into()))?;
                    self.els.push(match letter {
                        'r' => Mel::R { a, b, r: x.val },
                        'c' => Mel::C { a, b, c: x.val, rser: x.rser, rpar: x.rpar },
                        _ => Mel::L { name: format!("{prefix}{}", first.to_ascii_lowercase()), a, b, l: x.val, rser: x.rser, rpar: x.rpar, cpar: x.cpar },
                    });
                }
                'k' => {
                    self.has_k = true;
                    need(4)?;
                    let (vals, kv) = split_inst(&toks[1..]);
                    let (refs, kval) = match kv.iter().find(|(k, _)| k == "k" || k == "value") {
                        Some((_, v)) => (vals.as_slice(), v.clone()),
                        None => {
                            if vals.is_empty() {
                                return Err(short(format!("K card `{}` without a coefficient", shorten(l))));
                            }
                            (&vals[..vals.len() - 1], vals[vals.len() - 1].clone())
                        }
                    };
                    if refs.len() < 2 {
                        return Err(short(format!("K card `{}` couples fewer than two inductors", shorten(l))));
                    }
                    let mut names = vec![];
                    for r in refs {
                        if !r.to_ascii_lowercase().starts_with('l') {
                            return Err(short(format!("K card `{}` names `{r}`, which is not an inductor", shorten(l))));
                        }
                        names.push(format!("{prefix}{}", r.to_ascii_lowercase()));
                    }
                    let k = self.ev(&kval, &env).map_err(|_| short(format!("the coupling of `{}` (`{kval}`) is not a constant", shorten(l))))?;
                    if !k.is_finite() || k.abs() > 1.0 + 1e-9 {
                        return Err(short(format!("the coupling of `{}` is {k} (outside -1 to 1)", shorten(l))));
                    }
                    self.has_k = true;
                    self.els.push(Mel::K { name: format!("{prefix}{}", first.to_ascii_lowercase()), refs: names, k: k.clamp(-1.0, 1.0) });
                }
                't' => {
                    self.has_t = true;
                    need(5)?;
                    let nodes: Result<Vec<String>, FitError> = toks[1..5].iter().map(|t| self.node(t, map, prefix, &env)).collect();
                    let n = nodes.map_err(|m| short(m.into()))?;
                    let (vals, kv) = split_inst(&toks[5..]);
                    if !vals.is_empty() {
                        return Err(short(format!("the line `{}` carries values without keys", shorten(l))));
                    }
                    let mut z0 = None;
                    let mut td = None;
                    for (k, v) in kv {
                        let x = self.ev(&v, &env).map_err(|_| short(format!("line {k}={v} is not a constant")))?;
                        match k.as_str() {
                            "z0" | "zo" => z0 = Some(x),
                            "td" => td = Some(x),
                            _ => return Err(short(format!("the line parameter `{k}` (a line given by F / NL or a TRN model)"))),
                        }
                    }
                    let (Some(z0), Some(td)) = (z0, td) else { return Err(short(format!("the line `{}` without Z0 and TD", shorten(l)))) };
                    if !(z0 > 0.0 && td > 0.0) {
                        return Err(short(format!("the line `{}`: Z0 = {z0}, TD = {td}", shorten(l))));
                    }
                    self.has_t = true;
                    self.els.push(Mel::T { a: n[0].clone(), b: n[1].clone(), c: n[2].clone(), d: n[3].clone(), z0, td });
                }
                'o' => {
                    self.has_o = true;
                    need(6)?;
                    let nodes: Result<Vec<String>, FitError> = toks[1..5].iter().map(|t| self.node(t, map, prefix, &env)).collect();
                    let n = nodes.map_err(|m| short(m.into()))?;
                    // a `.model` name is scoped by the subcircuit that defines it, not by the instance path
                    let mname = toks[5].to_ascii_lowercase();
                    let (r, l, c, g, len) = self.ltra_of(&mname, &scope, &env).map_err(|m| short(m.into()))?;
                    self.has_o = true;
                    self.els.push(Mel::O { a: n[0].clone(), b: n[1].clone(), c: n[2].clone(), d: n[3].clone(), r, l, c_per: c, g, len });
                }
                'x' => {
                    let mut args: Vec<String> = vec![];
                    let mut kv: Vec<(String, String)> = vec![];
                    let mut in_params = false;
                    for t in &toks[1..] {
                        if t.eq_ignore_ascii_case("params:") || t.eq_ignore_ascii_case("params") {
                            in_params = true;
                            continue;
                        }
                        match t.split_once('=') {
                            Some((k, v)) if !t.starts_with('{') => kv.push((k.trim().to_ascii_lowercase(), v.trim().to_string())),
                            _ if !in_params => args.push(t.clone()),
                            _ => {}
                        }
                    }
                    let subname = args.pop().ok_or_else(|| short("an X card without a subcircuit".into()))?.to_ascii_lowercase();
                    let child = self.lib.subs.get(&subname).ok_or_else(|| short(format!("no .subckt {subname} for `{}`", shorten(l))))?;
                    if child.pins.len() != args.len() {
                        return Err(short(format!("`{}` has {} nodes for the {} pins of {subname}", shorten(l), args.len(), child.pins.len())));
                    }
                    let iname = toks[0].to_ascii_lowercase();
                    let mut cmap: HashMap<String, String> = HashMap::new();
                    for (p, n) in child.pins.iter().zip(&args) {
                        cmap.insert(p.to_ascii_lowercase(), self.node(n, map, prefix, &env).map_err(|m| short(m.into()))?);
                    }
                    let mut cenv = self.global_env();
                    for p in &child.params {
                        if let Some(v) = &p.value {
                            if let Ok(x) = eval(v, &cenv) {
                                cenv.insert(p.key.clone(), x);
                            }
                        }
                    }
                    for (k, v) in kv {
                        let x = self.ev(&v, &env).map_err(|_| short(format!("instance parameter {k}={v} is not a constant")))?;
                        cenv.insert(k, x);
                    }
                    let cp = format!("{prefix}{iname}.");
                    self.walk(&subname, &cmap, &cenv, &cp, &scope, depth + 1, funcs)?;
                }
                _ => {
                    return Err(short(format!("the element `{}` ({} cards have no live part in the magnetics network)", shorten(l), letter.to_ascii_uppercase())));
                }
            }
        }
        Ok(())
    }
}

/// Flatten the named subcircuit of `deck` into its elements; the pins are the subcircuit's pins in order.
pub fn flatten(deck: &Deck, model: &str) -> Result<FlatNet, FlatErr> {
    let lib = read_deck(deck);
    let name = model.to_ascii_lowercase();
    let sub = lib.subs.get(&name).cloned().ok_or_else(|| FlatErr::new(format!("no .subckt {model} in the deck"), false))?;
    let pins: Vec<String> = sub.pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let globals: Vec<String> = lib
        .globals
        .iter()
        .filter(|l| l.to_ascii_lowercase().starts_with(".global"))
        .flat_map(|l| l.split_whitespace().skip(1).map(|s| s.to_ascii_lowercase()).collect::<Vec<_>>())
        .collect();
    let mut f = Flat { lib: &lib, els: vec![], globals, has_k: false, has_o: false, has_t: false, expr_nodes: std::cell::Cell::new(0) };
    let mut env = f.global_env();
    for _ in 0..2 {
        for p in &sub.params {
            if let Some(v) = &p.value {
                if let Ok(x) = f.ev(v, &env) {
                    env.insert(p.key.clone(), x);
                }
            }
        }
    }
    let map: HashMap<String, String> = pins.iter().map(|p| (p.clone(), format!("pin:{p}"))).collect();
    let mut funcs: HashMap<String, Func> = HashMap::new();
    for l in lib.globals.iter().filter(|l| l.to_ascii_lowercase().starts_with(".func")) {
        if let Some((n, fu)) = parse_func(l) {
            funcs.insert(n, fu);
        }
    }
    f.walk(&name, &map, &env, "", &[], 0, &funcs)?;
    if f.els.is_empty() {
        return Err(FlatErr::new("the subcircuit has no element", f.magnetic()));
    }
    let has_k = f.has_k;
    let has_o = f.has_o;
    let has_t = f.has_t;
    Ok(FlatNet { elements: f.els, pins, has_k, has_o, has_t, expr_nodes: f.expr_nodes.get() })
}

fn shorten(s: &str) -> String {
    crate::parse::shorten(s, 70)
}

/// A card line whose letter is a coupled inductor (`K`), a transmission line (`T`) or a lossy line (`O`).
fn is_magnetic_card(l: &str) -> bool {
    let s = l.trim_start();
    let mut ch = s.chars();
    let Some(c) = ch.next() else { return false };
    // element cards carry the letter first (K1, T1, O1 or K ...): K, T and O are only these three element kinds
    matches!(c.to_ascii_lowercase(), 'k' | 't' | 'o')
}
