//! Arithmetic of behavioural expressions that ngspice runs and gets wrong. [`apply`] rewrites it in every extracted deck, so Simulate, the benches and the
//! live network read the same text. Measured on ngspice 47:
//!
//! - `ddt capacitor`: `ddt(x)` has no part in an AC analysis and is one step late in a transient (LTspice and PSpice give j w x). It becomes the current of
//!   a 1 F capacitor on x.
//! - `tiny divisor`: ngspice pastes a `{}` group into a behavioural expression as text and divides by b + 1e-32 there: `{1.4e-60/2e-61}` reads 1.4e-28,
//!   in a `.param`, an R or a V value 7. Laser models divide by the electron charge squared times an active volume and never lased. The group becomes a
//!   `.param`.
//! - `function braces`: PSpice takes `{}` for the brackets of a function call (`LIMIT{V(A,K),0,2000}`, `LIMIT({V(A,K),0,2000})`, Duncan Munro's tube
//!   models); ngspice cuts the group out of the call. They become round brackets.
//! - `tube cutoff`: the screen current of Norman Koren's pentode, `EXP(EX*LOG(V(2,4)/MU+V(3,4)))/KG2`. His equation 3 ("Improved vacuum tube models for SPICE
//!   simulations", part 1) is (EG + EG2/mu)^x / kG2 for a sum of 0 and more, and 0 below it; the listing left the condition out. A grid below cutoff made
//!   ngspice stop ("-0.3 out of range for log"). The condition is written back; above cutoff the vendor's expression stands as it is.
//! - `uramp sqrt`: `uramp(x)*sqrt(x)`, a rectifier tube's x^1.5. Below 0 the ramp makes the product 0 whatever the root is, but ngspice stops at the root
//!   ("out of range for sqrt"). The root is taken of the same ramp, which is x wherever the product is not 0.
//! - `signed power`: PSpice's PWR(x,y) is |x|^y and PWRS(x,y) is sign(x) |x|^y. In ngspice's PSpice mode both are 0 for a negative x with a broken y, and
//!   have the wrong sign for an odd one. The absolute value and the sign are written out.
//! - `table ends`: TABLE(x, x1, y1, ...) holds its end values outside x1 to xn; ngspice's PSpice mode runs on along the last slope. x is limited to the ends.

use crate::deck::Deck;
use bs_engine::devices::bsrc::{parse, Node, F1, F2};
use std::collections::HashMap;

/// Rewrite the behavioural cards of `deck`.
pub fn apply(deck: &mut Deck) {
    for l in deck.lines.iter_mut() {
        if let Some(t) = Some(crate::convert::first_lower(l)).filter(|f| f.starts_with(['e', 'g', 'b']) || f == ".func").and_then(|_| call_braces(l)) {
            *l = t;
            *deck.compat.entry("function braces".to_string()).or_insert(0) += 1;
        }
        if !matches!(crate::convert::first_lower(l).as_bytes().first(), Some(b'e' | b'g' | b'b')) {
            continue;
        }
        for (what, f) in [("tube cutoff", tube_cutoff as fn(&str) -> Option<String>), ("uramp sqrt", uramp_sqrt), ("signed power", signed_power), ("table ends", table_ends)] {
            if let Some(t) = f(l) {
                *l = t;
                *deck.compat.entry(what.to_string()).or_insert(0) += 1;
            }
        }
    }
    let plain = |l: &str| !l.contains('/') && !l.to_ascii_lowercase().contains("ddt");
    if deck.lines.iter().all(|l| plain(l)) {
        return;
    }
    let mut globals: HashMap<String, f64> = HashMap::from([("pi".to_string(), std::f64::consts::PI)]);
    let mut envs: Vec<HashMap<String, f64>> = vec![];
    let mut out: Vec<(String, Option<(usize, usize)>)> = Vec::with_capacity(deck.lines.len());
    let mut n = 0;
    let mut hits: Vec<&'static str> = vec![];
    for (k, l) in deck.lines.iter().enumerate() {
        let origin = deck.origin.get(k).copied().flatten();
        let first = crate::convert::first_lower(l);
        match first.as_str() {
            ".subckt" => {
                let mut env = envs.last().unwrap_or(&globals).clone();
                read_params(l, &mut env);
                envs.push(env);
            }
            ".ends" => {
                envs.pop();
            }
            ".param" => read_params(l, envs.last_mut().unwrap_or(&mut globals)),
            _ => {}
        }
        if !first.starts_with(['e', 'g', 'b']) || plain(l) {
            out.push((l.clone(), origin));
            continue;
        }
        let env = envs.last().unwrap_or(&globals);
        let mut line = l.clone();
        // nested derivatives: the argument of the outer one is a card of its own, read again
        let mut todo = vec![];
        while let Some((l2, card)) = take_ddt(&line, &mut n) {
            line = l2;
            todo.push(card);
            hits.push("ddt capacitor");
        }
        while let Some(card) = todo.pop() {
            let mut c = card;
            while let Some((c2, inner)) = take_ddt(&c, &mut n) {
                c = c2;
                todo.push(inner);
            }
            let (c, params) = take_divisions(&c, env, &mut n);
            out.extend(params.into_iter().map(|p| (p, origin)));
            let node = c.split_whitespace().nth(1).unwrap_or("").to_string();
            out.push((c, origin));
            out.push((format!("C{node} {node} {node}i 1"), origin));
            out.push((format!("V{node} {node}i 0 0"), origin));
        }
        let (line, params) = take_divisions(&line, env, &mut n);
        if !params.is_empty() {
            hits.push("tiny divisor");
        }
        out.extend(params.into_iter().map(|p| (p, origin)));
        out.push((line, origin));
    }
    if hits.is_empty() {
        return;
    }
    for h in hits {
        *deck.compat.entry(h.to_string()).or_insert(0) += 1;
    }
    (deck.lines, deck.origin) = out.into_iter().unzip();
}

/// The calls of `names` in a card: (start of the name, its opening bracket, its closing bracket), ASCII offsets of `low`.
fn calls(low: &str, names: &[&str]) -> Vec<(usize, usize, usize)> {
    let b = low.as_bytes();
    let mut out = vec![];
    for name in names {
        for (st, _) in low.match_indices(name) {
            let word = st == 0 || !(b[st - 1].is_ascii_alphanumeric() || matches!(b[st - 1], b'_' | b'.'));
            let open = st + name.len() + low[st + name.len()..].len() - low[st + name.len()..].trim_start().len();
            if !word || b.get(open) != Some(&b'(') {
                continue;
            }
            let mut d = 0i32;
            if let Some(n) = b[open..].iter().position(|c| {
                d += (*c == b'(') as i32 - (*c == b')') as i32;
                d == 0
            }) {
                out.push((st, open, open + n));
            }
        }
    }
    out.sort_unstable();
    out
}

/// `t` without white space and without brackets around all of it.
fn bare(t: &str) -> String {
    let mut s: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    loop {
        let mut d = 0i32;
        let whole = s.starts_with('(')
            && s.char_indices().find_map(|(i, c)| {
                d += (c == '(') as i32 - (c == ')') as i32;
                (d == 0).then_some(i)
            }) == Some(s.len() - 1);
        if !whole {
            return s;
        }
        s = s[1..s.len() - 1].to_string();
    }
}

/// `V(s,k)/MU+V(g,k)`, the sum Koren's screen current is a power of; with two control grids (his hexode) `V(s,k)/MU+(V(g1,k)+V(g3,k))`.
fn koren_sum(x: &str) -> bool {
    let volt = |s: &str| s.strip_prefix("v(").and_then(|r| r.strip_suffix(')')).is_some_and(|r| !r.contains(['(', ')']));
    let mut d = 0i32;
    let Some(i) = x.char_indices().find_map(|(i, c)| {
        d += (c == '(') as i32 - (c == ')') as i32;
        (d == 0 && c == '+').then_some(i)
    }) else {
        return false;
    };
    let (a, g) = (bare(&x[..i]), bare(&x[i + 1..]));
    let grids: Vec<&str> = g.split('+').collect();
    grids.len() <= 2 && grids.iter().all(|g| volt(g)) && a.split_once(")/").is_some_and(|(v, mu)| volt(&format!("{v})")) && !mu.is_empty() && mu.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '{' | '}')))
}

/// `EXP(EX*LOG(sum))` of a Koren screen current as `(sum > 0 ? EXP(EX*LOG(sum)) : 0)`; None when the card has none.
fn tube_cutoff(l: &str) -> Option<String> {
    let low = l.to_ascii_lowercase();
    let mut out = l.to_string();
    let mut hit = false;
    for (st, open, close) in calls(&low, &["exp"]).into_iter().rev() {
        let Some((ls, lo, lc)) = calls(&low[open + 1..close], &["log", "ln"]).first().map(|&(a, b, c)| (open + 1 + a, open + 1 + b, open + 1 + c)) else { continue };
        // the exponent is one constant in front of the logarithm: EX* or EX*( with its bracket closed right behind
        let before = bare(&low[open + 1..ls]);
        let after = bare(&low[lc + 1..close]);
        let k = before.trim_end_matches('(').strip_suffix('*').map(|k| k.trim_start_matches('(')).unwrap_or("");
        let constant = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '{' | '}'));
        if !constant || !after.chars().all(|c| c == ')') || !koren_sum(&bare(&low[lo + 1..lc])) {
            continue;
        }
        out = format!("{}(({}) > 0 ? {} : 0){}", &out[..st], &l[lo + 1..lc], &l[st..=close], &out[close + 1..]);
        hit = true;
    }
    hit.then_some(out)
}

/// `uramp(x)*sqrt(x)` as `uramp(x)*sqrt(uramp(x))`; None when the card has none.
fn uramp_sqrt(l: &str) -> Option<String> {
    let low = l.to_ascii_lowercase();
    let mut out = l.to_string();
    let mut hit = false;
    let ramps = calls(&low, &["uramp"]);
    for (st, open, close) in calls(&low, &["sqrt"]).into_iter().rev() {
        let x = bare(&low[open + 1..close]);
        if ramps.iter().any(|&(_, o, c)| c < st && low[c + 1..st].trim() == "*" && bare(&low[o + 1..c]) == x) {
            out = format!("{}(uramp({})){}", &out[..open], &l[open + 1..close], &out[close + 1..]);
            hit = true;
        }
    }
    hit.then_some(out)
}

/// The arguments of the call whose brackets are at `open` and `close`.
fn arguments(l: &str, open: usize, close: usize) -> Vec<&str> {
    let (mut out, mut d, mut st) = (vec![], 0i32, open + 1);
    for (i, c) in l[open + 1..close].char_indices() {
        match c {
            '(' | '{' => d += 1,
            ')' | '}' => d -= 1,
            ',' if d == 0 => {
                out.push(&l[st..open + 1 + i]);
                st = open + 2 + i;
            }
            _ => {}
        }
    }
    out.push(&l[st..close]);
    out
}

/// `t` is one call of `name` and nothing else.
fn is_call(t: &str, name: &str) -> bool {
    let t = bare(&t.to_ascii_lowercase());
    calls(&t, &[name]).first().is_some_and(|&(st, _, close)| st == 0 && close == t.len() - 1)
}

/// `PWR` with the absolute value of its base and `PWRS` with its sign written out; None when the card has none that can go wrong.
fn signed_power(l: &str) -> Option<String> {
    let mut out = l.to_string();
    let mut hit = false;
    // one call at a time: a base may hold another one. The bound stops a card that would grow without end
    for _ in 0..64 {
        let low = out.to_ascii_lowercase();
        let next = calls(&low, &["pwr", "pwrs"]).into_iter().find_map(|(st, open, close)| {
            let a = arguments(&out, open, close);
            let (x, y) = (a.first()?.trim(), a.get(1)?.trim());
            let signed = low[st..].starts_with("pwrs");
            if a.len() != 2 || (!signed && is_call(x, "abs")) {
                return None;
            }
            Some((st, close, if signed { format!("(SGN({x})*PWR(ABS({x}),{y}))") } else { format!("PWR(ABS({x}),{y})") }))
        });
        let Some((st, close, t)) = next else { break };
        out = format!("{}{t}{}", &out[..st], &out[close + 1..]);
        hit = true;
    }
    hit.then_some(out)
}

/// `TABLE(x, x1, y1, ... xn, yn)` with x limited to x1 and xn; None when the card has none.
fn table_ends(l: &str) -> Option<String> {
    let mut out = l.to_string();
    let mut hit = false;
    for _ in 0..64 {
        let low = out.to_ascii_lowercase();
        let next = calls(&low, &["table", "tbl"]).into_iter().find_map(|(_, open, close)| {
            let a = arguments(&out, open, close);
            // `TABLE (x) = (x1,y1) ...` is the card form, which holds its ends already
            if a.len() < 5 || a.len() % 2 == 0 || is_call(a[0], "limit") || low[close + 1..].trim_start().starts_with('=') {
                return None;
            }
            Some((open + 1, open + 1 + a[0].len(), format!("LIMIT({},{},{})", a[0].trim(), a[1].trim(), a[a.len() - 2].trim())))
        });
        let Some((st, end, t)) = next else { break };
        out = format!("{}{t}{}", &out[..st], &out[end..]);
        hit = true;
    }
    hit.then_some(out)
}

/// Functions PSpice writes with `{}` around their arguments (not TABLE, LAPLACE, VALUE or FREQ, whose group is no argument list).
const CALLS: &[&str] = &["limit", "pwr", "pwrs", "pow", "abs", "exp", "ln", "log", "log10", "sqrt", "min", "max", "if", "sgn", "stp", "u", "uramp", "atan", "arctan", "tanh", "sin", "cos", "tan"];

/// The card with the `{}` of its function calls as round brackets; None when it has none.
fn call_braces(l: &str) -> Option<String> {
    let mut c: Vec<char> = l.chars().collect();
    let mut hit = false;
    let mut i = 0;
    while i < c.len() {
        if c[i] != '{' {
            i += 1;
            continue;
        }
        let Some(j) = brace_end(&c, i) else { break };
        // the name in front, through one opening bracket: `LIMIT{` or `LIMIT({`
        let mut e = i;
        let inner = i > 0 && c[i - 1] == '(';
        if inner {
            e -= 1;
        }
        let st = c[..e].iter().rposition(|x| !(x.is_ascii_alphanumeric() || *x == '_')).map_or(0, |k| k + 1);
        let name = c[st..e].iter().collect::<String>().to_ascii_lowercase();
        // `LIMIT({a,lo,hi})`: the group is the whole argument list; `LIMIT({a},lo,hi)` is one argument and reads right
        if CALLS.contains(&name.as_str()) && (!inner || (top_comma(&c[i + 1..j]) && c[j + 1..].iter().find(|x| !x.is_whitespace()) == Some(&')'))) {
            (c[i], c[j]) = if inner { (' ', ' ') } else { ('(', ')') };
            hit = true;
        }
        i += 1;
    }
    hit.then(|| c.into_iter().collect())
}

fn brace_end(c: &[char], i: usize) -> Option<usize> {
    let mut d = 0i32;
    (i..c.len()).find(|&k| {
        d += (c[k] == '{') as i32 - (c[k] == '}') as i32;
        d == 0
    })
}

fn top_comma(c: &[char]) -> bool {
    let mut d = 0i32;
    c.iter().any(|x| {
        d += matches!(x, '(' | '{') as i32 - matches!(x, ')' | '}') as i32;
        d == 0 && *x == ','
    })
}

/// The parameters a `.param` or `.subckt` card defines, those that are numbers here.
fn read_params(l: &str, env: &mut HashMap<String, f64>) {
    // PSpice / SIMetrix `.SUBCKT QWLAS13 P N PF {NE=1E12 N=2 ...}`: the group holds the assignments
    let c: Vec<char> = l.chars().collect();
    let group = c.iter().position(|x| *x == '{').and_then(|i| brace_end(&c, i).map(|j| (i, j))).filter(|&(i, j)| c[i + 1..j].contains(&'='));
    let l: String = match group {
        Some((i, j)) => c.iter().enumerate().map(|(k, x)| if k == i || k == j { ' ' } else { *x }).collect(),
        None => l.to_string(),
    };
    for (n, v) in crate::convert::param_assignments(&l) {
        if let Ok(x) = crate::expr::eval_const(&v, env) {
            env.insert(n.to_ascii_lowercase(), x);
        }
    }
}

/// The first `ddt(x)` of a behavioural card: the card with `I(V<node>)` in its place, and the card that puts x on `<node>`.
fn take_ddt(l: &str, n: &mut usize) -> Option<(String, String)> {
    let low = l.to_ascii_lowercase();
    let b = low.as_bytes();
    let word = |i: usize| i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.');
    let mut from = 0;
    let (st, open) = loop {
        let i = from + low[from..].find("ddt")?;
        let open = i + 3 + low[i + 3..].len() - low[i + 3..].trim_start().len();
        if word(i) && b.get(open) == Some(&b'(') {
            break (i, open);
        }
        from = i + 3;
    };
    let mut depth = 0i32;
    let close = open
        + low[open..].char_indices().find_map(|(i, c)| {
            depth += matches!(c, '(' | '{') as i32 - matches!(c, ')' | '}') as i32;
            (depth == 0).then_some(i)
        })?;
    let (node, arg) = (format!("ddt{n}"), l[open + 1..close].trim());
    *n += 1;
    let card = match b[0] {
        b'b' => format!("B{node} {node} 0 V={arg}"),
        _ => format!("E{node} {node} 0 VALUE={{{arg}}}"),
    };
    Some((format!("{}I(V{node}){}", &l[..st], &l[close + 1..]), card))
}

/// The constant `{}` groups of a behavioural card that divide by a tiny number, as `.param` cards.
fn take_divisions(l: &str, env: &HashMap<String, f64>, n: &mut usize) -> (String, Vec<String>) {
    let mut out = String::with_capacity(l.len());
    let mut params = vec![];
    let mut rest = l;
    // an innermost group: no brace inside
    while let Some(i) = rest.find('{') {
        let (head, tail) = rest.split_at(i + 1);
        out.push_str(head);
        rest = tail;
        let Some(j) = tail.find(['{', '}']).filter(|&j| tail[j..].starts_with('}')) else { continue };
        if loses_divisor(&tail[..j], env) {
            out.push_str(&format!("tinydiv{n}}}"));
            params.push(format!(".param tinydiv{n}={{{}}}", &tail[..j]));
            *n += 1;
            rest = &tail[j + 1..];
        }
    }
    out.push_str(rest);
    (out, params)
}

/// Below this the 1e-32 ngspice adds is more than 1e-9 of the divisor.
const SMALL: f64 = 1e-23;

/// True when the constant expression `e` divides by a number so small that a B source would divide by something else.
fn loses_divisor(e: &str, env: &HashMap<String, f64>) -> bool {
    if !e.contains('/') {
        return false;
    }
    numbers(e, env).and_then(|t| parse(&t).ok()).is_some_and(|n| value(&n).1)
}

/// The expression with its parameters and scaled numbers written as plain numbers.
fn numbers(e: &str, env: &HashMap<String, f64>) -> Option<String> {
    let c: Vec<char> = e.chars().collect();
    let mut out = String::with_capacity(e.len());
    let mut i = 0;
    while i < c.len() {
        let st = i;
        if c[i].is_ascii_digit() || (c[i] == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || (matches!(c[i], '+' | '-') && matches!(c[i - 1], 'e' | 'E') && c[st..i - 1].iter().all(|x| x.is_ascii_digit() || *x == '.'))) {
                i += 1;
            }
            let x = crate::text::spice_num(&c[st..i].iter().collect::<String>())?;
            out.push_str(&format!("{x:e}"));
        } else if c[i].is_ascii_alphabetic() || c[i] == '_' {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w = c[st..i].iter().collect::<String>().to_ascii_lowercase();
            match env.get(&w) {
                Some(x) if c.get(i) != Some(&'(') => out.push_str(&format!("({x:e})")),
                _ => out.push_str(&w),
            }
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    Some(out)
}

/// (the value where plain arithmetic gives one, a divisor below [`SMALL`] was met)
fn value(n: &Node) -> (Option<f64>, bool) {
    match n {
        Node::Num(x) => (Some(*x), false),
        Node::F1(f, a) => {
            let (x, s) = value(a);
            let y = x.and_then(|x| match f {
                F1::Neg => Some(-x),
                F1::Sqrt => Some(x.sqrt()),
                F1::Exp => Some(x.exp()),
                F1::Ln => Some(x.ln()),
                F1::Abs => Some(x.abs()),
                _ => None,
            });
            (y, s)
        }
        Node::F2(f, a, b) => {
            let ((x, s), (y, t)) = (value(a), value(b));
            let small = matches!((f, y), (F2::Div, Some(y)) if y != 0.0 && y.abs() < SMALL);
            let z = x.zip(y).and_then(|(x, y)| match f {
                F2::Add => Some(x + y),
                F2::Sub => Some(x - y),
                F2::Mul => Some(x * y),
                F2::Div => Some(x / y),
                F2::Pow => Some(x.powf(y)),
                _ => None,
            });
            (z, s || t || small)
        }
        Node::Cond(a, b, c) => (None, value(a).1 || value(b).1 || value(c).1),
        _ => (None, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_around_a_functions_arguments_are_its_brackets() {
        let t = |s: &str| call_braces(s);
        assert_eq!(t("Gg G K VALUE={PWR(LIMIT{V(G,K)+1,0,1E6},1.5)*(1.25-V(at))}").unwrap(), "Gg G K VALUE={PWR(LIMIT(V(G,K)+1,0,1E6),1.5)*(1.25-V(at))}");
        assert_eq!(t("E1 cc 0 VALUE={LIMIT({V(g)*V(a),0,V(me)})}").unwrap(), "E1 cc 0 VALUE={LIMIT( V(g)*V(a),0,V(me) )}");
        assert!(t("E1 1 0 VALUE={LIMIT({A*2},0,{B})}").is_none() && t("E1 1 0 TABLE{V(1)}=(0,0)(1,1)").is_none());
    }

    #[test]
    fn a_hexode_has_two_control_grids_and_a_group_holds_parameters() {
        let t = tube_cutoff("G2 2 4 VALUE={(EXP(EX*(LOG((V(2,4)/MU)+(V(3,4)+V(5,4))))))/KG2}").unwrap();
        assert!(t.contains("((V(2,4)/MU)+(V(3,4)+V(5,4))) > 0 ? EXP("), "{t}");
        assert!(tube_cutoff("G2 2 4 VALUE={EXP(EX*LOG(V(2,4)/MU+2*V(3,4)))}").is_none());
        let mut env = HashMap::new();
        read_params(".SUBCKT QW P N PF {NE=1E12 N=2 VACT=1E-17}", &mut env);
        assert_eq!((env.get("ne"), env.get("vact")), (Some(&1e12), Some(&1e-17)));
    }

    #[test]
    fn a_power_keeps_its_sign_and_a_table_its_ends() {
        assert_eq!(signed_power("E1 mu 0 VALUE={PWRS(V(G,K),1-(LIMIT(-V(G,K),30,9999)-30)/2000)}").unwrap(), "E1 mu 0 VALUE={(SGN(V(G,K))*PWR(ABS(V(G,K)),1-(LIMIT(-V(G,K),30,9999)-30)/2000))}");
        assert_eq!(signed_power("G1 a b VALUE={PWR(PWR(V(a),2)-1,1.5)}").unwrap(), "G1 a b VALUE={PWR(ABS(PWR(ABS(V(a)),2)-1),1.5)}");
        assert!(signed_power("G1 a b VALUE={PWR(ABS(V(a)),1.5)}").is_none());
        assert_eq!(table_ends("E1 o 0 VALUE={TABLE(V(a),-1,0,1,4)}").unwrap(), "E1 o 0 VALUE={TABLE(LIMIT(V(a),-1,1),-1,0,1,4)}");
        assert!(table_ends("E1 o 0 TABLE (V(a)) = (-1,0) (1,4)").is_none());
        assert!(table_ends("E1 o 0 VALUE={TABLE(LIMIT(V(a),-1,1),-1,0,1,4)}").is_none());
    }

    #[test]
    fn korens_screen_current_gets_its_cutoff_back() {
        assert_eq!(
            tube_cutoff("G2 2 4 VALUE={(EXP(EX*(LOG((V(2,4)/MU)+V(3,4)))))/KG2}").unwrap(),
            "G2 2 4 VALUE={((((V(2,4)/MU)+V(3,4)) > 0 ? EXP(EX*(LOG((V(2,4)/MU)+V(3,4)))) : 0))/KG2}"
        );
        assert!(tube_cutoff("G1 1 4 VALUE={((EXP(1.35*(LN((V(2,4)/8.7)+V(3,4)))))/1460)*ATAN(V(1,4)/12)}").unwrap().contains("> 0 ? EXP(1.35*"));
        // the plate law and any other logarithm keep their form
        assert!(tube_cutoff("E1 7 0 VALUE={V(2,4)/KP*LOG(1+EXP((1/MU+V(3,4)/V(2,4))*KP))}").is_none());
        assert!(tube_cutoff("G1 1 0 VALUE={EXP(EX*LOG(V(1)))}").is_none() && tube_cutoff("G1 1 0 VALUE={EXP(V(5)*LOG(V(2,4)/MU+V(3,4)))}").is_none());
        assert_eq!(uramp_sqrt("B1 1 2 I=2m*uramp(V(1,2))*sqrt(V(1,2))").unwrap(), "B1 1 2 I=2m*uramp(V(1,2))*sqrt(uramp(V(1,2)))");
        assert!(uramp_sqrt("B1 1 2 I=uramp(V(1,2))*sqrt(V(3,2))").is_none());
    }

    #[test]
    fn a_divisor_of_physical_constants_is_found_and_an_ordinary_one_is_not() {
        let env = HashMap::from([("vact".to_string(), 1e-17), ("r".to_string(), 1e3)]);
        assert!(loses_divisor("4*1.98786E-25/((1.60219E-19)^2*850n*VACT)", &env));
        assert!(!loses_divisor("5/(2*R)", &env));
        assert!(!loses_divisor("1e-40*VACT", &env));
        // zero is ngspice's own case, and an unknown name says nothing
        assert!(!loses_divisor("1/0", &env) && !loses_divisor("1/(q*VACT)", &env));
    }
}
