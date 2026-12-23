//! Expression rewriting between dialects and a small evaluator for constant / rational-in-s
//! expressions (LAPLACE transfer functions, numeric `.param` values).

use crate::fit_error::FitError;
use std::collections::HashMap;

/// Dialect function mapping applied to an expression (text inside `{}` or a B-source right side).
/// Returns the rewritten text and the rule ids applied; unsupported functions are reported in `bad`.
pub fn rewrite_functions(s: &str, rules: &mut Vec<&'static str>, bad: &mut Vec<String>) -> String {
    rewrite_nested(s, rules, bad, 0)
}

/// Calls nested deeper than this are left as written (a pathological `f(f(f(...` must not overflow the stack).
const MAX_CALL_DEPTH: usize = 100;

fn rewrite_nested(s: &str, rules: &mut Vec<&'static str>, bad: &mut Vec<String>, depth: usize) -> String {
    if depth > MAX_CALL_DEPTH {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.') {
                i += 1;
            }
            let name: String = chars[st..i].iter().collect();
            // previous char must not make this part of a longer token (e.g. a node name `a.if`)
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                if let Some((args, end)) = call_args(&chars, j) {
                    let lname = name.to_ascii_lowercase();
                    let args: Vec<String> = args.iter().map(|a| rewrite_nested(a, rules, bad, depth + 1)).collect();
                    if let Some(r) = map_call(&lname, &args, rules, bad) {
                        out.push_str(&r);
                    } else {
                        out.push_str(&name);
                        out.push('(');
                        out.push_str(&args.join(","));
                        out.push(')');
                    }
                    i = end + 1;
                    continue;
                }
            }
            out.push_str(&name);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A lookup table `x -> (x1,y1) (x2,y2) ...` (LTspice `table()`, PSpice `TABLE`) as an ngspice expression.
/// Both dialects hold the end values outside the table; ngspice's `pwl()` extrapolates the end segments
/// (measured: pwl(5, 0,0, 1,1, 2,3) = 9) and accepts only literal points ("PWL(expr, points...) only *literal*
/// points are supported": Wolfspeed SiC MOSFETs, whose tables hold `.func` calls and parameters). Literal
/// tables become `pwl()` of the clamped input; others a chain of ternaries that interpolates the same way.
pub fn table_expr(x: &str, pts: &[String]) -> String {
    let unbrace = |p: &str| -> String {
        let t = p.trim();
        if t.starts_with('{') && t.ends_with('}') {
            format!("({})", &t[1..t.len() - 1])
        } else {
            t.to_string()
        }
    };
    // points written as pairs, `table(x, (-10,-1p), (0,0), ...)` (TPS63000): one coordinate each
    let mut flat: Vec<String> = vec![];
    for p in pts {
        let t = p.trim();
        match t.strip_prefix('(').and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once(',')) {
            Some((a, b)) if !b.contains(',') && !a.contains(['(', ')']) && !b.contains(['(', ')']) => {
                flat.push(a.trim().to_string());
                flat.push(b.trim().to_string());
            }
            _ => flat.push(p.clone()),
        }
    }
    let pts: Vec<String> = flat.iter().map(|p| unbrace(p)).collect();
    let x = unlimited(x, &pts);
    if pts.len() < 2 || pts.len() % 2 != 0 {
        return format!("pwl({}, {})", x, pts.join(", "));
    }
    let nums: Vec<Option<f64>> = pts.iter().map(|p| crate::text::spice_num(p.trim_matches(|c| c == '(' || c == ')'))).collect();
    let n = pts.len() / 2;
    // points that are neither ascending nor descending (TI TMUX72xx `Delay_SW_S1D1`: x = 12, 44, 15, 20) are put in order:
    // ngspice's pwl() stops with "the abscissa of points must be ascending"
    if nums.iter().all(|v| v.is_some()) && n > 1 {
        let xs: Vec<f64> = nums.iter().step_by(2).map(|v| v.unwrap()).collect();
        let asc = xs.windows(2).all(|w| w[0] <= w[1]);
        let desc = xs.windows(2).all(|w| w[0] >= w[1]);
        if !asc && !desc {
            let mut idx: Vec<usize> = (0..n).collect();
            idx.sort_by(|a, b| xs[*a].partial_cmp(&xs[*b]).unwrap_or(std::cmp::Ordering::Equal));
            let sorted: Vec<String> = idx.iter().flat_map(|i| [pts[2 * i].clone(), pts[2 * i + 1].clone()]).collect();
            return table_expr(x, &sorted);
        }
    }
    if nums.iter().all(|v| v.is_some()) {
        let x0 = nums[0].unwrap();
        let xn = nums[2 * (n - 1)].unwrap();
        let (lo, hi) = if x0 <= xn { (&pts[0], &pts[2 * (n - 1)]) } else { (&pts[2 * (n - 1)], &pts[0]) };
        return format!("pwl(min(max({x}, {lo}), {hi}), {})", pts.join(", "));
    }
    table_chain(x, &pts)
}

/// `x` without the limits at the table's own ends that the deck rules put around it ([`crate::ngmath`]): the forms written here hold the ends themselves.
fn unlimited<'a>(x: &'a str, pts: &[String]) -> &'a str {
    let (Some(lo), Some(hi)) = (pts.first(), pts.len().checked_sub(2).and_then(|k| pts.get(k))) else { return x };
    x.strip_prefix("min(max(").and_then(|t| t.strip_suffix(&format!(", min({lo}, {hi})), max({lo}, {hi}))"))).unwrap_or(x)
}

/// [`table_expr`] as a chain of ternaries (also for literal points).
pub fn table_chain(x: &str, pts: &[String]) -> String {
    let pts: Vec<String> = pts.iter().map(|p| {
        let t = p.trim();
        if t.starts_with('{') && t.ends_with('}') { format!("({})", &t[1..t.len() - 1]) } else { t.to_string() }
    }).collect();
    if pts.len() < 2 || pts.len() % 2 != 0 {
        return format!("pwl({}, {})", x, pts.join(", "));
    }
    let n = pts.len() / 2;
    let xs: Vec<&String> = pts.iter().step_by(2).collect();
    let ys: Vec<&String> = pts.iter().skip(1).step_by(2).collect();
    let mut e = format!("({})", ys[n - 1]);
    for i in (1..n).rev() {
        let seg = format!("(({y0}) + (({y1}) - ({y0})) * (({x}) - ({x0})) / (({x1}) - ({x0})))", y0 = ys[i - 1], y1 = ys[i], x0 = xs[i - 1], x1 = xs[i]);
        e = format!("((({x}) <= ({})) ? {seg} : {e})", xs[i]);
    }
    format!("((({x}) <= ({})) ? ({}) : {e})", xs[0], ys[0])
}

/// Split the arguments of a call whose '(' is at `open`. Returns (args, index of ')').
fn call_args(chars: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut depth = 0i32;
    let mut args = Vec::new();
    let mut cur = String::new();
    for k in open..chars.len() {
        let c = chars[k];
        match c {
            '(' | '{' | '[' => {
                depth += 1;
                if depth > 1 {
                    cur.push(c);
                }
            }
            ')' | '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    args.push(cur.trim().to_string());
                    return Some((args, k));
                }
                cur.push(c);
            }
            ',' if depth == 1 => args.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    None
}

fn map_call(name: &str, a: &[String], rules: &mut Vec<&'static str>, bad: &mut Vec<String>) -> Option<String> {
    let r = match (name, a.len()) {
        // SIMetrix `iff(c, a, b)` (ferrite core transformers `tx_3B8_184`)
        ("if" | "iff", 3) => {
            rules.push("if->ternary");
            format!("(({}) ? ({}) : ({}))", a[0], a[1], a[2])
        }
        ("limit", 3) => {
            rules.push("limit->min/max");
            format!("min(max({}, min({}, {})), max({}, {}))", a[0], a[1], a[2], a[1], a[2])
        }
        // Micro-Cap `expl(x, y)` (ON Semiconductor CS517x): the exponential whose exponent is limited to y, continued by its
        // tangent beyond (value and slope continuous; the exact Micro-Cap definition is taken from its name, not from a manual)
        ("expl", 2) => {
            rules.push("expl->limited exp");
            format!("(exp(min({0}, {1})) * (1 + max(({0}) - ({1}), 0)))", a[0], a[1])
        }
        ("pwr", 2) => {
            rules.push("pwr->pow(abs)");
            // the base never reaches 0: PWR(x, -0.25) at x = 0 stops ngspice ("0, -0.25 out of range for ^", Infineon
            // OptiMOS models), where PSpice goes on
            format!("pow(max(abs({}), 1e-30), {})", a[0], a[1])
        }
        ("pwrs", 2) => {
            rules.push("pwrs->sgn*pow");
            format!("(sgn({0})*pow(max(abs({0}), 1e-30), {1}))", a[0], a[1])
        }
        // PSpice ARCTAN / LTspice atan2: 318 + 12 broken catalog entries ("no such function 'arctan'")
        ("arctan", 1) => {
            rules.push("arctan->atan");
            format!("atan({})", a[0])
        }
        // PSpice / Micro-Cap ARCSIN / ARCCOS (the LM2678 family models: "no such function 'arcsin'")
        ("arcsin", 1) => {
            rules.push("arcsin->asin");
            format!("asin({})", a[0])
        }
        ("arccos", 1) => {
            rules.push("arccos->acos");
            format!("acos({})", a[0])
        }
        ("atan2", 2) => {
            rules.push("atan2->expression");
            // quadrant-correct atan2(y, x) from atan (ngspice has no atan2)
            let (y, x) = (&a[0], &a[1]);
            format!("((({x}) > 0) ? atan(({y})/({x})) : ((({x}) < 0) ? (atan(({y})/({x})) + ((({y}) >= 0) ? 3.141592653589793 : -3.141592653589793)) : ((({y}) >= 0) ? 1.5707963267948966 : -1.5707963267948966)))")
        }
        // ngspice stops on sqrt of a negative number ("-2.48e-11 out of range for sqrt", Wolfspeed SiC
        // modules whose gate-charge networks reach -1e-11 V during gmin stepping); PSpice / LTspice go on
        ("sqrt", 1) if !a[0].starts_with("max(") => {
            rules.push("sqrt(x)->sqrt(max(x,0))");
            format!("sqrt(max({},0))", a[0])
        }
        ("stp", 1) => {
            rules.push("stp->ternary");
            format!("(({}) >= 0 ? 1 : 0)", a[0])
        }
        ("buf", 1) => {
            rules.push("buf->ternary");
            format!("(({}) > 0.5 ? 1 : 0)", a[0])
        }
        ("inv", 1) => {
            rules.push("inv->ternary");
            format!("(({}) > 0.5 ? 0 : 1)", a[0])
        }
        // `tbl()` is LTspice's other name for table()
        ("table" | "tbl", n) if n >= 3 => {
            rules.push("table()->pwl()");
            table_expr(&a[0], &a[1..])
        }
        // a table in a `.param` (numparam has no pwl(): "Undefined parameter [pwl]"): always the ternary chain
        ("tablechain", n) if n >= 3 => {
            rules.push("table() in .param->ternaries");
            table_chain(&a[0], &a[1..])
        }
        ("uplim", 3) => {
            // LTspice soft upper limit (formula of ngspice's ltspice_compat, BSD-3)
            rules.push("uplim->expression");
            // every argument in parentheses: `uplim(53m, 71.9m-6.4m*V(3,2), 1m)` (LT1584 / LT1585 / LT1587) read `x - p` as
            // 53m - 71.9m - 6.4m*V(3,2), the sign of the limit's slope flipped and the regulator followed its input
            let (x, p, z) = (format!("({})", a[0]), format!("({})", a[1]), format!("({})", a[2]));
            format!("(min({x}, {p} - {z}) + (1 - pow(min(max(0, {x} - {p} + {z}) / (2 * {z}), 1) - 1, 2)) * {z})")
        }
        ("dnlim", 3) => {
            rules.push("dnlim->expression");
            let (x, n, z) = (format!("({})", a[0]), format!("({})", a[1]), format!("({})", a[2]));
            format!("(max({x}, {n} + {z}) - (1 - pow(min(max(0, -{x} + {n} + {z}) / (2 * {z}), 1) - 1, 2)) * {z})")
        }
        ("uramp", 1) => {
            rules.push("uramp->max");
            format!("max({}, 0)", a[0])
        }
        // Monte-Carlo / tolerance functions -> their nominal value (what a single, non-statistical run uses):
        // LTspice mc(val, tol) = val·(1 ± tol) (Vishay / EPCOS PTC and NTC thermistors, 176 entries), gauss(σ) has
        // mean 0 (sky130 / GF180 mismatch parameters `{0 + (1/3)*gauss(3)}`, 151 entries), HSPICE / ngspice
        // agauss(nom, var, σ), gauss(nom, rel, σ), aunif(nom, var), unif(nom, rel) have mean nom, flat(x) mean 0.
        // ngspice would draw random values here, which makes runs irreproducible.
        ("mc", 2) | ("agauss", 3) | ("gauss", 3) | ("aunif", 2) | ("unif", 2) => {
            rules.push("Monte-Carlo functions->nominal value");
            format!("({})", a[0])
        }
        ("gauss", 1) | ("flat", 1) => {
            rules.push("Monte-Carlo functions->nominal value");
            "0".to_string()
        }
        ("delay" | "absdelay" | "idt" | "sdt" | "idtmod" | "white" | "rand" | "random" | "flat" | "gauss" | "mc" | "unif" | "aunif", _) => {
            bad.push(format!("{name}()"));
            return None;
        }
        _ => return None,
    };
    Some(r)
}

/// TI exports contain `IF(V(SDWN)< 0 .5, ...)`: the number `0.5` with a blank after its integer part (PSpice reads it
/// as 0.5, ngspice stops with a syntax error: LM604xx / LM736xx / LM760xx, ~7 regulators). Two numbers never follow
/// each other in an expression, so a pure integer, blanks and `.digit` is one number.
pub fn join_split_numbers(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if (b[i] == ' ' || b[i] == '\t') && !out.is_empty() {
            let mut j = i;
            while j < b.len() && (b[j] == ' ' || b[j] == '\t') {
                j += 1;
            }
            let digits_before = {
                let tail: Vec<char> = out.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.').collect();
                !tail.is_empty() && tail.iter().all(|c| c.is_ascii_digit())
            };
            if digits_before && j + 1 < b.len() && b[j] == '.' && b[j + 1].is_ascii_digit() {
                i = j;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// PSpice boolean `&` / `|` (single) -> `&&` / `||`, and PSpice's logical NOT `~x` / `~(x)` / `~=` -> ngspice's `!x` /
/// `!=` (TI switcher models: `IF(~((V(1)>1.5)&(V(2)>1.5)),3.5,0.3)` in every gate block, "no such function '~'").
/// A `~` inside a signal reference (`V(~RESET)`, a node of that name) or glued to a name (`a~b`) is left alone.
pub fn fix_booleans(s: &str, rules: &mut Vec<&'static str>) -> String {
    let joined = join_split_numbers(s);
    if joined != s {
        rules.push("split number joined (0 .5->0.5)");
    }
    let s = joined.as_str();
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let mut tilde = false;
    // open parentheses: true = argument list of a signal reference (V(..), I(..), VDB(..) ...)
    let mut stack: Vec<bool> = vec![];
    for i in 0..b.len() {
        let c = b[i];
        if c == '(' {
            let mut j = i;
            while j > 0 && b[j - 1].is_ascii_alphanumeric() {
                j -= 1;
            }
            let id: String = b[j..i].iter().collect::<String>().to_ascii_lowercase();
            stack.push(matches!(id.as_str(), "v" | "i" | "vm" | "vp" | "vr" | "vi" | "vdb" | "im" | "ip" | "ir" | "ii" | "idb" | "ph" | "ib" | "ic" | "ie" | "id" | "ig" | "is"));
        } else if c == ')' {
            stack.pop();
        }
        if (c == '&' || c == '|') && (i == 0 || b[i - 1] != c) && (i + 1 >= b.len() || b[i + 1] != c) {
            out.push(c);
            out.push(c);
            changed = true;
        } else if c == '~' && !stack.last().copied().unwrap_or(false) && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == '_') || b.get(i + 1) == Some(&'=')) {
            out.push('!');
            tilde = true;
        } else {
            out.push(c);
        }
    }
    if changed {
        rules.push("&/|->&&/||");
    }
    if tilde {
        rules.push("~->!");
    }
    out
}

// ---------------------------------------------------------------- evaluator

/// Polynomial in s, ascending coefficients.
#[derive(Clone, Debug, PartialEq)]
pub struct Poly(pub Vec<f64>);

impl Poly {
    fn c(x: f64) -> Poly {
        Poly(vec![x])
    }
    fn trim(mut self) -> Poly {
        while self.0.len() > 1 && *self.0.last().unwrap() == 0.0 {
            self.0.pop();
        }
        self
    }
    fn add(&self, o: &Poly) -> Poly {
        let n = self.0.len().max(o.0.len());
        Poly((0..n).map(|i| self.0.get(i).unwrap_or(&0.0) + o.0.get(i).unwrap_or(&0.0)).collect()).trim()
    }
    fn mul(&self, o: &Poly) -> Poly {
        let mut v = vec![0.0; self.0.len() + o.0.len() - 1];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in o.0.iter().enumerate() {
                v[i + j] += a * b;
            }
        }
        Poly(v).trim()
    }
    fn scale(&self, k: f64) -> Poly {
        Poly(self.0.iter().map(|x| x * k).collect()).trim()
    }
    pub fn degree(&self) -> usize {
        self.0.len() - 1
    }
    pub fn is_const(&self) -> bool {
        self.0.len() == 1
    }
}

/// num(s) / den(s).
#[derive(Clone, Debug, PartialEq)]
pub struct Rational {
    pub num: Poly,
    pub den: Poly,
}

impl Rational {
    fn c(x: f64) -> Rational {
        Rational { num: Poly::c(x), den: Poly::c(1.0) }
    }
    fn s() -> Rational {
        Rational { num: Poly(vec![0.0, 1.0]), den: Poly::c(1.0) }
    }
    pub fn constant(&self) -> Option<f64> {
        if self.num.is_const() && self.den.is_const() {
            Some(self.num.0[0] / self.den.0[0])
        } else {
            None
        }
    }
    fn add(&self, o: &Rational) -> Rational {
        if self.den == o.den {
            return Rational { num: self.num.add(&o.num), den: self.den.clone() };
        }
        Rational { num: self.num.mul(&o.den).add(&o.num.mul(&self.den)), den: self.den.mul(&o.den) }
    }
    fn neg(&self) -> Rational {
        Rational { num: self.num.scale(-1.0), den: self.den.clone() }
    }
    fn mul(&self, o: &Rational) -> Rational {
        Rational { num: self.num.mul(&o.num), den: self.den.mul(&o.den) }
    }
    fn div(&self, o: &Rational) -> Option<Rational> {
        if o.num.0.iter().all(|x| *x == 0.0) {
            return None;
        }
        Some(Rational { num: self.num.mul(&o.den), den: self.den.mul(&o.num) })
    }
}

/// Evaluate an expression to a rational function of `s` (with `allow_s`) or a constant, using the
/// numeric parameters in `env` (lower-case names). Errors name the offending token.
pub fn eval_rational(src: &str, env: &HashMap<String, f64>, allow_s: bool) -> Result<Rational, FitError> {
    let toks = lex(src)?;
    let mut p = Parser { t: toks, i: 0, env, allow_s, depth: 0 };
    let r = p.expr()?;
    if p.i < p.t.len() {
        return Err(format!("unexpected `{}`", p.t[p.i].text()).into());
    }
    Ok(r)
}

/// Evaluate a constant expression.
pub fn eval_const(src: &str, env: &HashMap<String, f64>) -> Result<f64, FitError> {
    let r = eval_rational(src.trim().trim_matches(|c| c == '{' || c == '}' || c == '\''), env, false)?;
    r.constant().ok_or_else(|| "not a constant".into())
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(char),
    Pow,
    LP,
    RP,
    Comma,
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Num(x) => x.to_string(),
            Tok::Id(s) => s.clone(),
            Tok::Op(c) => c.to_string(),
            Tok::Pow => "**".into(),
            Tok::LP => "(".into(),
            Tok::RP => ")".into(),
            Tok::Comma => ",".into(),
        }
    }
}

fn lex(s: &str) -> Result<Vec<Tok>, FitError> {
    let c: Vec<char> = s.chars().collect();
    let mut v = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || c[i] == 'µ' || ((c[i] == '+' || c[i] == '-') && (c[i - 1] == 'e' || c[i - 1] == 'E') && c[st..i].iter().all(|x| x.is_ascii_digit() || *x == '.' || *x == 'e' || *x == 'E'))) {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            v.push(Tok::Num(crate::text::spice_num(&t).ok_or_else(|| format!("bad number `{t}`"))?));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            v.push(Tok::Id(c[st..i].iter().collect::<String>().to_ascii_lowercase()));
            continue;
        }
        match ch {
            '*' if i + 1 < c.len() && c[i + 1] == '*' => {
                v.push(Tok::Pow);
                i += 2;
                continue;
            }
            '^' => v.push(Tok::Pow),
            '+' | '-' | '*' | '/' => v.push(Tok::Op(ch)),
            '(' | '{' => v.push(Tok::LP),
            ')' | '}' => v.push(Tok::RP),
            ',' => v.push(Tok::Comma),
            _ => return Err(format!("unsupported character `{ch}`").into()),
        }
        i += 1;
    }
    Ok(v)
}

/// Deepest expression nesting the evaluator accepts (real models stay below ten).
const MAX_NEST: usize = 100;

struct Parser<'a> {
    t: Vec<Tok>,
    i: usize,
    env: &'a HashMap<String, f64>,
    allow_s: bool,
    /// Nesting of `unary` calls (parentheses, function arguments, chains of signs).
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Result<Rational, FitError> {
        let mut a = self.term()?;
        while let Some(Tok::Op(c)) = self.peek().cloned() {
            if c != '+' && c != '-' {
                break;
            }
            self.i += 1;
            let b = self.term()?;
            a = if c == '+' { a.add(&b) } else { a.add(&b.neg()) };
        }
        Ok(a)
    }
    fn term(&mut self) -> Result<Rational, FitError> {
        let mut a = self.unary()?;
        while let Some(Tok::Op(c)) = self.peek().cloned() {
            if c != '*' && c != '/' {
                break;
            }
            self.i += 1;
            let b = self.unary()?;
            a = if c == '*' { a.mul(&b) } else { a.div(&b).ok_or("division by zero")? };
        }
        Ok(a)
    }
    fn unary(&mut self) -> Result<Rational, FitError> {
        // every nesting level goes through here: a pathological `((((...` must not overflow the stack
        self.depth += 1;
        if self.depth > MAX_NEST {
            return Err("expression has too many nested levels".into());
        }
        let r = self.unary_inner();
        self.depth -= 1;
        r
    }
    fn unary_inner(&mut self) -> Result<Rational, FitError> {
        if let Some(Tok::Op('-')) = self.peek() {
            self.i += 1;
            return Ok(self.unary()?.neg());
        }
        if let Some(Tok::Op('+')) = self.peek() {
            self.i += 1;
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> Result<Rational, FitError> {
        let base = self.primary()?;
        if let Some(Tok::Pow) = self.peek() {
            self.i += 1;
            let e = self.unary()?;
            let e = e.constant().ok_or("exponent depends on s")?;
            if let Some(b) = base.constant() {
                return Ok(Rational::c(b.powf(e)));
            }
            if e.fract() != 0.0 || e.abs() > 32.0 {
                return Err(format!("s raised to the non-integer power {e}").into());
            }
            let mut r = Rational::c(1.0);
            for _ in 0..(e.abs() as i32) {
                r = r.mul(&base);
            }
            if e < 0.0 {
                r = Rational::c(1.0).div(&r).ok_or("division by zero")?;
            }
            return Ok(r);
        }
        Ok(base)
    }
    fn primary(&mut self) -> Result<Rational, FitError> {
        let t = self.peek().cloned().ok_or("expression ends early")?;
        self.i += 1;
        match t {
            Tok::Num(x) => Ok(Rational::c(x)),
            Tok::LP => {
                let r = self.expr()?;
                match self.peek() {
                    Some(Tok::RP) => {
                        self.i += 1;
                        Ok(r)
                    }
                    _ => Err("missing `)`".into()),
                }
            }
            Tok::Id(name) => {
                if let Some(Tok::LP) = self.peek() {
                    self.i += 1;
                    let mut args = vec![];
                    loop {
                        args.push(self.expr()?);
                        match self.peek() {
                            Some(Tok::Comma) => self.i += 1,
                            Some(Tok::RP) => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err(format!("bad arguments of {name}()").into()),
                        }
                    }
                    let c: Option<Vec<f64>> = args.iter().map(|a| a.constant()).collect();
                    let c = c.ok_or_else(|| format!("{name}() of s is not rational"))?;
                    let v = match (name.as_str(), c.len()) {
                        ("sqrt", 1) => c[0].sqrt(),
                        ("exp", 1) => c[0].exp(),
                        ("log" | "ln", 1) => c[0].ln(),
                        ("log10", 1) => c[0].log10(),
                        ("abs", 1) => c[0].abs(),
                        ("pow", 2) => c[0].powf(c[1]),
                        ("pwr", 2) => c[0].abs().powf(c[1]),
                        ("min", 2) => c[0].min(c[1]),
                        ("max", 2) => c[0].max(c[1]),
                        ("sin", 1) => c[0].sin(),
                        ("cos", 1) => c[0].cos(),
                        ("tan", 1) => c[0].tan(),
                        ("atan" | "arctan", 1) => c[0].atan(),
                        ("asin", 1) => c[0].asin(),
                        ("acos", 1) => c[0].acos(),
                        ("sinh", 1) => c[0].sinh(),
                        ("cosh", 1) => c[0].cosh(),
                        ("tanh", 1) => c[0].tanh(),
                        ("pwrs", 2) => c[0].signum() * c[0].abs().powf(c[1]),
                        ("limit", 3) => c[0].max(c[1].min(c[2])).min(c[1].max(c[2])),
                        _ => return Err(format!("function {name}() is not supported here").into()),
                    };
                    return Ok(Rational::c(v));
                }
                if name == "s" && self.allow_s {
                    return Ok(Rational::s());
                }
                if name == "pi" {
                    return Ok(Rational::c(std::f64::consts::PI));
                }
                self.env.get(&name).map(|v| Rational::c(*v)).ok_or_else(|| format!("unknown parameter `{name}`").into())
            }
            other => Err(format!("unexpected `{}`", other.text()).into()),
        }
    }
}

// ---------------------------------------------------------------- symbolic evaluator (LAPLACE of subcircuit parameters)

/// A coefficient of a polynomial in s that depends on subcircuit parameters: a number, or an ngspice expression of the
/// parameters. A LAPLACE inside `.subckt S_XFER 1 2 PARAMS: c2_den=.. c1_den=..` is instantiated with other values
/// (`XA1 IL ILS S_XFER PARAMS: c2_den=6.48e-14 c1_den=0.0`, TI LMR14203X), so its coefficients cannot be numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum Sym {
    N(f64),
    E(String),
}

impl Sym {
    /// The coefficient as ngspice expression text (a number in the shortest form that reads back as the same f64).
    pub fn expr(&self) -> String {
        match self {
            Sym::N(x) if *x < 0.0 => format!("({x:e})"),
            Sym::N(x) => format!("{x:e}"),
            Sym::E(e) => e.clone(),
        }
    }
    fn is_zero(&self) -> bool {
        matches!(self, Sym::N(x) if *x == 0.0)
    }
    pub fn add(&self, o: &Sym) -> Sym {
        match (self, o) {
            (Sym::N(a), Sym::N(b)) => Sym::N(a + b),
            _ if self.is_zero() => o.clone(),
            _ if o.is_zero() => self.clone(),
            _ => Sym::E(format!("({}+{})", self.expr(), o.expr())),
        }
    }
    pub fn neg(&self) -> Sym {
        match self {
            Sym::N(a) => Sym::N(-a),
            Sym::E(e) => Sym::E(format!("(-{e})")),
        }
    }
    pub fn mul(&self, o: &Sym) -> Sym {
        match (self, o) {
            (Sym::N(a), Sym::N(b)) => Sym::N(a * b),
            _ if self.is_zero() || o.is_zero() => Sym::N(0.0),
            (Sym::N(a), _) if *a == 1.0 => o.clone(),
            (_, Sym::N(b)) if *b == 1.0 => self.clone(),
            _ => Sym::E(format!("({}*{})", self.expr(), o.expr())),
        }
    }
    pub fn div(&self, o: &Sym) -> Sym {
        match (self, o) {
            (Sym::N(a), Sym::N(b)) => Sym::N(a / b),
            (_, Sym::N(b)) if *b == 1.0 => self.clone(),
            _ if self.is_zero() => Sym::N(0.0),
            _ => Sym::E(format!("({}/{})", self.expr(), o.expr())),
        }
    }
    fn call(name: &str, a: &[Sym]) -> Result<Sym, FitError> {
        if let Some(c) = a.iter().map(|x| if let Sym::N(v) = x { Some(*v) } else { None }).collect::<Option<Vec<f64>>>() {
            let v = match (name, c.len()) {
                ("sqrt", 1) => c[0].sqrt(),
                ("exp", 1) => c[0].exp(),
                ("log" | "ln", 1) => c[0].ln(),
                ("log10", 1) => c[0].log10(),
                ("abs", 1) => c[0].abs(),
                ("pow", 2) => c[0].powf(c[1]),
                        ("pwr", 2) => c[0].abs().powf(c[1]),
                ("min", 2) => c[0].min(c[1]),
                ("max", 2) => c[0].max(c[1]),
                ("sin", 1) => c[0].sin(),
                ("cos", 1) => c[0].cos(),
                ("tan", 1) => c[0].tan(),
                ("atan", 1) => c[0].atan(),
                _ => return Err(format!("function {name}() is not supported here").into()),
            };
            return Ok(Sym::N(v));
        }
        // the names ngspice's numparam knows
        let f = match (name, a.len()) {
            ("sqrt" | "exp" | "log10" | "abs" | "sin" | "cos" | "tan" | "atan", 1) => name,
            ("log" | "ln", 1) => "ln",
            ("pow", 2) => "pow",
            ("pwr", 2) => return Ok(Sym::E(format!("pow(abs({}),{})", a[0].expr(), a[1].expr()))),
            ("min" | "max", 2) => name,
            _ => return Err(format!("function {name}() is not supported here").into()),
        };
        Ok(Sym::E(format!("{f}({})", a.iter().map(|x| x.expr()).collect::<Vec<_>>().join(","))))
    }
}

/// Polynomial in s with [`Sym`] coefficients, ascending.
#[derive(Clone, Debug, PartialEq)]
pub struct SymPoly(pub Vec<Sym>);

impl SymPoly {
    fn trim(mut self) -> SymPoly {
        while self.0.len() > 1 && self.0.last().is_some_and(|c| c.is_zero()) {
            self.0.pop();
        }
        self
    }
    fn add(&self, o: &SymPoly) -> SymPoly {
        let n = self.0.len().max(o.0.len());
        let z = Sym::N(0.0);
        SymPoly((0..n).map(|i| self.0.get(i).unwrap_or(&z).add(o.0.get(i).unwrap_or(&z))).collect()).trim()
    }
    fn mul(&self, o: &SymPoly) -> SymPoly {
        let mut v = vec![Sym::N(0.0); self.0.len() + o.0.len() - 1];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in o.0.iter().enumerate() {
                v[i + j] = v[i + j].add(&a.mul(b));
            }
        }
        SymPoly(v).trim()
    }
    fn neg(&self) -> SymPoly {
        SymPoly(self.0.iter().map(|c| c.neg()).collect())
    }
    fn constant(&self) -> Option<&Sym> {
        if self.0.len() == 1 {
            self.0.first()
        } else {
            None
        }
    }
}

/// num(s) / den(s) with [`Sym`] coefficients.
#[derive(Clone, Debug, PartialEq)]
pub struct SymRational {
    pub num: SymPoly,
    pub den: SymPoly,
}

impl SymRational {
    fn c(x: Sym) -> SymRational {
        SymRational { num: SymPoly(vec![x]), den: SymPoly(vec![Sym::N(1.0)]) }
    }
    fn constant(&self) -> Option<Sym> {
        Some(self.num.constant()?.div(self.den.constant()?))
    }
    fn add(&self, o: &SymRational) -> SymRational {
        if self.den == o.den {
            return SymRational { num: self.num.add(&o.num), den: self.den.clone() };
        }
        SymRational { num: self.num.mul(&o.den).add(&o.num.mul(&self.den)), den: self.den.mul(&o.den) }
    }
    fn neg(&self) -> SymRational {
        SymRational { num: self.num.neg(), den: self.den.clone() }
    }
    fn mul(&self, o: &SymRational) -> SymRational {
        SymRational { num: self.num.mul(&o.num), den: self.den.mul(&o.den) }
    }
    fn div(&self, o: &SymRational) -> Option<SymRational> {
        if o.num.0.iter().all(|x| x.is_zero()) {
            return None;
        }
        Some(SymRational { num: self.num.mul(&o.den), den: self.den.mul(&o.num) })
    }
}

/// [`eval_rational`] with the names in `keep` (lower case: the open subcircuit's own parameters) left as names, so the
/// coefficients are expressions that ngspice evaluates per instance. Other names come from `env` as numbers.
pub fn eval_rational_sym(src: &str, env: &HashMap<String, f64>, keep: &std::collections::HashSet<String>) -> Result<SymRational, FitError> {
    let toks = lex(src)?;
    let mut p = SymParser { t: toks, i: 0, env, keep, depth: 0 };
    let r = p.expr()?;
    if p.i < p.t.len() {
        return Err(format!("unexpected `{}`", p.t[p.i].text()).into());
    }
    Ok(r)
}

struct SymParser<'a> {
    t: Vec<Tok>,
    i: usize,
    env: &'a HashMap<String, f64>,
    keep: &'a std::collections::HashSet<String>,
    depth: usize,
}

impl SymParser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Result<SymRational, FitError> {
        let mut a = self.term()?;
        while let Some(Tok::Op(c)) = self.peek().cloned() {
            if c != '+' && c != '-' {
                break;
            }
            self.i += 1;
            let b = self.term()?;
            a = if c == '+' { a.add(&b) } else { a.add(&b.neg()) };
        }
        Ok(a)
    }
    fn term(&mut self) -> Result<SymRational, FitError> {
        let mut a = self.unary()?;
        while let Some(Tok::Op(c)) = self.peek().cloned() {
            if c != '*' && c != '/' {
                break;
            }
            self.i += 1;
            let b = self.unary()?;
            a = if c == '*' { a.mul(&b) } else { a.div(&b).ok_or("division by zero")? };
        }
        Ok(a)
    }
    fn unary(&mut self) -> Result<SymRational, FitError> {
        self.depth += 1;
        if self.depth > MAX_NEST {
            return Err("expression has too many nested levels".into());
        }
        let r = match self.peek() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                self.unary().map(|x| x.neg())
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            _ => self.power(),
        };
        self.depth -= 1;
        r
    }
    fn power(&mut self) -> Result<SymRational, FitError> {
        let base = self.primary()?;
        if let Some(Tok::Pow) = self.peek() {
            self.i += 1;
            let e = self.unary()?;
            let e = e.constant().ok_or("exponent depends on s")?;
            if let Some(b) = base.constant() {
                return Sym::call("pow", &[b, e]).map(SymRational::c);
            }
            let Sym::N(e) = e else { return Err("s raised to a parameter power".into()) };
            if e.fract() != 0.0 || e.abs() > 32.0 {
                return Err(format!("s raised to the non-integer power {e}").into());
            }
            let mut r = SymRational::c(Sym::N(1.0));
            for _ in 0..(e.abs() as i32) {
                r = r.mul(&base);
            }
            if e < 0.0 {
                r = SymRational::c(Sym::N(1.0)).div(&r).ok_or("division by zero")?;
            }
            return Ok(r);
        }
        Ok(base)
    }
    fn primary(&mut self) -> Result<SymRational, FitError> {
        let t = self.peek().cloned().ok_or("expression ends early")?;
        self.i += 1;
        match t {
            Tok::Num(x) => Ok(SymRational::c(Sym::N(x))),
            Tok::LP => {
                let r = self.expr()?;
                match self.peek() {
                    Some(Tok::RP) => {
                        self.i += 1;
                        Ok(r)
                    }
                    _ => Err("missing `)`".into()),
                }
            }
            Tok::Id(name) => {
                if let Some(Tok::LP) = self.peek() {
                    self.i += 1;
                    let mut args = vec![];
                    loop {
                        args.push(self.expr()?.constant().ok_or_else(|| format!("{name}() of s is not rational"))?);
                        match self.peek() {
                            Some(Tok::Comma) => self.i += 1,
                            Some(Tok::RP) => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err(format!("bad arguments of {name}()").into()),
                        }
                    }
                    return Sym::call(&name, &args).map(SymRational::c);
                }
                if name == "s" {
                    return Ok(SymRational { num: SymPoly(vec![Sym::N(0.0), Sym::N(1.0)]), den: SymPoly(vec![Sym::N(1.0)]) });
                }
                if self.keep.contains(&name) {
                    return Ok(SymRational::c(Sym::E(name)));
                }
                if name == "pi" {
                    return Ok(SymRational::c(Sym::N(std::f64::consts::PI)));
                }
                self.env.get(&name).map(|v| SymRational::c(Sym::N(*v))).ok_or_else(|| format!("unknown parameter `{name}`").into())
            }
            other => Err(format!("unexpected `{}`", other.text()).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_points_out_of_order_are_sorted() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // TI TMUX72xx Delay_SW_S1D1: (12,a) (44,a) (15,b) (20,c)
        let e = table_expr("V(vdd)", &p(&["12", "0.01", "44", "0.02", "15", "0.03", "20", "0.04"]));
        assert_eq!(e, "pwl(min(max(V(vdd), 12), 44), 12, 0.01, 15, 0.03, 20, 0.04, 44, 0.02)");
        // already ascending: untouched
        assert_eq!(table_expr("x", &p(&["0", "0", "1", "2"])), "pwl(min(max(x, 0), 1), 0, 0, 1, 2)");
    }

    #[test]
    fn rewrites_dialect_functions() {
        let mut r = vec![];
        let mut bad = vec![];
        let s = rewrite_functions("IF(V(a)>1, LIMIT(x, 0, 5), 2)", &mut r, &mut bad);
        assert_eq!(s, "((V(a)>1) ? (min(max(x, min(0, 5)), max(0, 5))) : (2))");
        assert!(r.contains(&"if->ternary"));
        let s = rewrite_functions("table(V(in), 0, 0, 1, 2)", &mut r, &mut bad);
        // LTspice holds the end values; ngspice's pwl() would extrapolate
        assert_eq!(s, "pwl(min(max(V(in), 0), 1), 0, 0, 1, 2)");
        let s = rewrite_functions("expl(2*x, 1)", &mut r, &mut bad);
        assert_eq!(s, "(exp(min(2*x, 1)) * (1 + max((2*x) - (1), 0)))");
        rewrite_functions("delay(V(a), 1n)", &mut r, &mut bad);
        assert_eq!(bad, vec!["delay()"]);
        assert_eq!(fix_booleans("a & b | c && d", &mut r), "a && b || c && d");
        assert_eq!(fix_booleans("IF(~((V(1)>1.5)&(V(~EN)>1.5)),3.5,0.3)", &mut r), "IF(!((V(1)>1.5)&&(V(~EN)>1.5)),3.5,0.3)");
        assert_eq!(fix_booleans("a ~= b", &mut r), "a != b");
        assert_eq!(fix_booleans("IF(V(SDWN)< 0 .5, 1, 0) + 10 .25*x2 .5", &mut r), "IF(V(SDWN)< 0.5, 1, 0) + 10.25*x2 .5");
        // uplim / dnlim with an expression as the limit (LT1584: `uplim(53m, 71.9m-6.4m*V(3,2), 1m)`): x above the limit
        // comes out at the limit, not at x - (a limit with its slope's sign flipped)
        let env = HashMap::new();
        let up = eval_const(&rewrite_functions("uplim(0.06, 0.08-0.01*3, 0.001)", &mut r, &mut bad), &env).unwrap();
        assert!((up - 0.05).abs() < 2e-3, "{up}");
        let dn = eval_const(&rewrite_functions("dnlim(0.01, 0.08-0.01*3, 0.001)", &mut r, &mut bad), &env).unwrap();
        assert!((dn - 0.05).abs() < 2e-3, "{dn}");
    }

    #[test]
    fn rational_laplace() {
        let mut env = HashMap::new();
        env.insert("wp".to_string(), 1e3);
        let r = eval_rational("10/(1+s/wp)", &env, true).unwrap();
        // 10 / ((wp + s)/wp) = 10 wp / (wp + s)
        let k = r.den.0[0];
        assert!((r.num.0[0] / k - 10.0).abs() < 1e-12);
        assert!((r.den.0[1] / k - 1e-3).abs() < 1e-15);
        let r = eval_rational("1/(s**2 + 2*s + 1)", &env, true).unwrap();
        assert_eq!(r.den.degree(), 2);
        assert!(eval_rational("exp(-s*1n)", &env, true).is_err());
        assert_eq!(eval_const("{2*wp}", &env).unwrap(), 2e3);
        assert!(eval_rational("q+1", &env, false).unwrap_err().contains("`q`"));
    }
}
