//! Behavioural source (`bsrc`): SPICE's `B` source, and an `E` / `G` with a `VALUE` expression or a `TABLE`, as a part
//! of the live engine. `bspice models equiv --family multi` writes one for every behavioural element of a vendor network
//! (bs-models `equiv_multi/network.rs`); the JS fallback has the same part (ui/src/engine/js/bsrc.ts).
//!
//! * pins: `+ -` (the output), then the control pins the expression reads, then one `s+ s-` pair per sensed current;
//! * `out`: `"i"` (a current source: `expr` flows from + through the source to -, SPICE's `B n+ n- I=`) or `"v"` (a
//!   voltage source: V(+) - V(-) = `expr`, a branch current of its own);
//! * `ns`: the number of sense branches (0 V sources from s+ to s-, at the end of the pins);
//! * `expr`: the expression, in the grammar below.
//!
//! The expression grammar is ngspice's B-source grammar as ngspice-47 reads it (precedence measured on the dll, lowest
//! first): `c ? a : b` (right associative), `||`, `&&`, `== !=`, `< > <= >=`, `+ -`, `* /`, unary `- + !`, `^` (also
//! `**`; left associative and binding tighter than a unary minus: -2^2 = -4, 3^2^0.5 = 3, 2^-1 = 0.5). Operands are numbers
//! (no scale letters), `v(k)` (the voltage of the part's pin k to ground), `v(j,k)` (= v(j) - v(k)), `i(k)` (the current of
//! sense branch k, from s+ to s-), `time` (the transient time, 0 at a DC point) and the constants `pi` and `e`. Functions: abs sqrt exp ln log log10
//! sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh floor ceil int nint sgn u uramp, expl (ngspice's exp in its
//! LTspice compatibility, Simulate's mode: exp(14) (1 + x - 14) above 14, measured on the dll), min max pow pwr, limit,
//! if(c, a, b), and pwl(x, x1, y1, x2, y2, ...) with number points.
//!
//! Numbers follow ngspice-47's B source where it differs from plain IEEE arithmetic (each measured on the dll): a / b
//! divides by b + 1e-32 (b >= 0) or b - 1e-32 (1/0 = 1e32, 0/0 = 0); x^y and pow(x, y) of a negative x are pow(x, round(y))
//! when y is within 4.5e-11 of an integer and 0 otherwise ((-2)^1.5 = 0), pow(0, -1) = 0; u(0) = 0.5; nint rounds half to
//! even; ln(0) = -1e99; pwl() holds the slope of its end segments beyond them. Where ngspice stops the run (a logarithm or
//! square root of a negative number, 0^-1, an overflow), the engine goes on with a finite number (-1e99, 0, 0, +-1e300):
//! the live view must not stop.
//!
//! Each Newton iteration evaluates the expression with its derivatives (forward mode over the controls) and stamps the
//! linearisation, as [`super::poly::PolySrc`] does: the operating point, the transient and the AC analysis (the slope at
//! the operating point) all use the one stamp.

use crate::circuit::Part;
use crate::device::Device;
use crate::diag::{codes, Diag};
use crate::engine::{LoadCtx, Setup, States};
use crate::math::CrMath as _;

/// Most operations of one expression (a stored record is checked against it; vendor expressions are a few hundred).
pub const MAX_OPS: usize = 20_000;
/// Most variables (control pins + sense branches) of one source.
pub const MAX_VARS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum F1 {
    Abs,
    Sqrt,
    Exp,
    /// ngspice's exp() in its LTspice compatibility (ngbehavior lt / ltpsa, Simulate's mode): exp(14) (1 + x - 14) above 14
    Expl,
    Ln,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Floor,
    Ceil,
    Int,
    Nint,
    Sgn,
    U,
    Uramp,
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum F2 {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Min,
    Max,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

/// One step of the compiled expression (a stack machine).
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Num(f64),
    /// variable k (a control pin's voltage, then the sense currents)
    Var(usize),
    Time,
    F1(F1),
    F2(F2),
    /// c a b -> c != 0 ? a : b
    Cond,
    /// x -> pwl(x, points)
    Pwl(Vec<(f64, f64)>),
}

/// The expression tree the parser builds.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Num(f64),
    /// v(j) or v(j, k): pin indices
    V(usize, Option<usize>),
    I(usize),
    Time,
    F1(F1, Box<Node>),
    F2(F2, Box<Node>, Box<Node>),
    Cond(Box<Node>, Box<Node>, Box<Node>),
    Pwl(Box<Node>, Vec<(f64, f64)>),
}

// ------------------------------------------------------------------------------------------------------ parsing

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(&'static str),
    LP,
    RP,
    Comma,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
                let mut j = i + 1;
                if j < c.len() && (c[j] == '+' || c[j] == '-') {
                    j += 1;
                }
                if j < c.len() && c[j].is_ascii_digit() {
                    i = j;
                    while i < c.len() && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let t: String = c[st..i].iter().collect();
            out.push(Tok::Num(t.parse::<f64>().map_err(|_| format!("the number `{t}` does not read"))?));
            if i < c.len() && (c[i].is_ascii_alphabetic() || c[i] == '_') {
                return Err(format!("a letter after the number `{t}` (the expression takes plain numbers)"));
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Id(c[st..i].iter().collect::<String>().to_ascii_lowercase()));
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let op2 = ["**", "<=", ">=", "==", "!=", "&&", "||"].iter().find(|o| **o == two);
        if let Some(o) = op2 {
            out.push(Tok::Op(if *o == "**" { "^" } else { o }));
            i += 2;
            continue;
        }
        let t = match ch {
            '(' => Tok::LP,
            ')' => Tok::RP,
            ',' => Tok::Comma,
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '^' => Tok::Op("^"),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '!' => Tok::Op("!"),
            '?' => Tok::Op("?"),
            ':' => Tok::Op(":"),
            _ => return Err(format!("the character `{ch}`")),
        };
        out.push(t);
        i += 1;
    }
    Ok(out)
}

struct P {
    t: Vec<Tok>,
    k: usize,
    depth: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.k)
    }
    fn is_op(&self, o: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(x)) if *x == o)
    }
    fn eat(&mut self, o: &str) -> Result<(), String> {
        if self.is_op(o) {
            self.k += 1;
            Ok(())
        } else {
            Err(format!("`{o}` expected"))
        }
    }
    fn expr(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > 200 {
            return Err("the expression is nested too deep".into());
        }
        let c = self.or()?;
        let r = if self.is_op("?") {
            self.k += 1;
            let a = self.expr()?;
            self.eat(":")?;
            let b = self.expr()?;
            Node::Cond(Box::new(c), Box::new(a), Box::new(b))
        } else {
            c
        };
        self.depth -= 1;
        Ok(r)
    }
    fn bin(&mut self, ops: &[(&str, F2)], next: fn(&mut P) -> Result<Node, String>) -> Result<Node, String> {
        let mut l = next(self)?;
        'outer: loop {
            for (o, f) in ops {
                if self.is_op(o) {
                    self.k += 1;
                    let r = next(self)?;
                    l = Node::F2(*f, Box::new(l), Box::new(r));
                    continue 'outer;
                }
            }
            return Ok(l);
        }
    }
    fn or(&mut self) -> Result<Node, String> {
        self.bin(&[("||", F2::Or)], P::and)
    }
    fn and(&mut self) -> Result<Node, String> {
        self.bin(&[("&&", F2::And)], P::eq)
    }
    fn eq(&mut self) -> Result<Node, String> {
        self.bin(&[("==", F2::Eq), ("!=", F2::Ne)], P::rel)
    }
    fn rel(&mut self) -> Result<Node, String> {
        self.bin(&[("<=", F2::Le), (">=", F2::Ge), ("<", F2::Lt), (">", F2::Gt)], P::add)
    }
    fn add(&mut self) -> Result<Node, String> {
        self.bin(&[("+", F2::Add), ("-", F2::Sub)], P::mul)
    }
    fn mul(&mut self) -> Result<Node, String> {
        self.bin(&[("*", F2::Mul), ("/", F2::Div)], P::unary)
    }
    fn unary(&mut self) -> Result<Node, String> {
        if self.is_op("-") {
            self.k += 1;
            return Ok(Node::F1(F1::Neg, Box::new(self.unary()?)));
        }
        if self.is_op("+") {
            self.k += 1;
            return self.unary();
        }
        if self.is_op("!") {
            self.k += 1;
            return Ok(Node::F1(F1::Not, Box::new(self.unary()?)));
        }
        self.pow()
    }
    /// `a ^ b ^ c` = (a ^ b) ^ c; an exponent may carry its own sign (`2^-1`)
    fn pow(&mut self) -> Result<Node, String> {
        let mut l = self.atom()?;
        while self.is_op("^") {
            self.k += 1;
            let r = if self.is_op("-") || self.is_op("+") || self.is_op("!") { self.unary_atom()? } else { self.atom()? };
            l = Node::F2(F2::Pow, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn unary_atom(&mut self) -> Result<Node, String> {
        if self.is_op("-") {
            self.k += 1;
            return Ok(Node::F1(F1::Neg, Box::new(self.unary_atom()?)));
        }
        if self.is_op("+") {
            self.k += 1;
            return self.unary_atom();
        }
        if self.is_op("!") {
            self.k += 1;
            return Ok(Node::F1(F1::Not, Box::new(self.unary_atom()?)));
        }
        self.atom()
    }
    fn args(&mut self) -> Result<Vec<Node>, String> {
        // after the name: `(` a, b, ... `)`
        if self.peek() != Some(&Tok::LP) {
            return Err("`(` expected".into());
        }
        self.k += 1;
        let mut a = vec![];
        if self.peek() == Some(&Tok::RP) {
            self.k += 1;
            return Ok(a);
        }
        loop {
            a.push(self.expr()?);
            match self.peek() {
                Some(Tok::Comma) => self.k += 1,
                Some(Tok::RP) => {
                    self.k += 1;
                    return Ok(a);
                }
                _ => return Err("`,` or `)` expected".into()),
            }
        }
    }
    fn index(n: &Node) -> Result<usize, String> {
        match n {
            Node::Num(x) if *x >= 0.0 && x.fract() == 0.0 && *x < 1e6 => Ok(*x as usize),
            _ => Err("v() and i() take pin / branch numbers".into()),
        }
    }
    fn atom(&mut self) -> Result<Node, String> {
        let t = self.peek().cloned().ok_or("the expression ends early")?;
        self.k += 1;
        match t {
            Tok::Num(x) => Ok(Node::Num(x)),
            Tok::LP => {
                let e = self.expr()?;
                if self.peek() != Some(&Tok::RP) {
                    return Err("`)` expected".into());
                }
                self.k += 1;
                Ok(e)
            }
            Tok::Id(id) => {
                if id == "time" {
                    return Ok(Node::Time);
                }
                // the constants of ngspice-47's B source (checked on the dll: V=2*pi*e gives 17.0794684), a name without `(`
                if self.peek() != Some(&Tok::LP) && (id == "pi" || id == "e") {
                    return Ok(Node::Num(if id == "pi" { std::f64::consts::PI } else { std::f64::consts::E }));
                }
                let a = self.args()?;
                let n = a.len();
                let one = |f: F1, mut a: Vec<Node>| -> Result<Node, String> {
                    if a.len() != 1 {
                        return Err(format!("{id}() takes one argument"));
                    }
                    Ok(Node::F1(f, Box::new(a.remove(0))))
                };
                let two = |f: F2, mut a: Vec<Node>| -> Result<Node, String> {
                    if a.len() != 2 {
                        return Err(format!("{id}() takes two arguments"));
                    }
                    let b = a.remove(1);
                    Ok(Node::F2(f, Box::new(a.remove(0)), Box::new(b)))
                };
                match id.as_str() {
                    "v" => match n {
                        1 => Ok(Node::V(P::index(&a[0])?, None)),
                        2 => Ok(Node::V(P::index(&a[0])?, Some(P::index(&a[1])?))),
                        _ => Err("v() takes one or two pins".into()),
                    },
                    "i" if n == 1 => Ok(Node::I(P::index(&a[0])?)),
                    "abs" => one(F1::Abs, a),
                    "sqrt" => one(F1::Sqrt, a),
                    "exp" => one(F1::Exp, a),
                    "expl" => one(F1::Expl, a),
                    "ln" | "log" => one(F1::Ln, a),
                    "log10" => one(F1::Log10, a),
                    "sin" => one(F1::Sin, a),
                    "cos" => one(F1::Cos, a),
                    "tan" => one(F1::Tan, a),
                    "asin" => one(F1::Asin, a),
                    "acos" => one(F1::Acos, a),
                    "atan" => one(F1::Atan, a),
                    "sinh" => one(F1::Sinh, a),
                    "cosh" => one(F1::Cosh, a),
                    "tanh" => one(F1::Tanh, a),
                    "asinh" => one(F1::Asinh, a),
                    "acosh" => one(F1::Acosh, a),
                    "atanh" => one(F1::Atanh, a),
                    "floor" => one(F1::Floor, a),
                    "ceil" => one(F1::Ceil, a),
                    "int" => one(F1::Int, a),
                    "nint" => one(F1::Nint, a),
                    "sgn" => one(F1::Sgn, a),
                    "u" => one(F1::U, a),
                    "uramp" => one(F1::Uramp, a),
                    "min" => two(F2::Min, a),
                    "max" => two(F2::Max, a),
                    "pow" | "pwr" => two(F2::Pow, a),
                    "if" if n == 3 => {
                        let mut a = a;
                        let c = a.remove(2);
                        let b = a.remove(1);
                        Ok(Node::Cond(Box::new(a.remove(0)), Box::new(b), Box::new(c)))
                    }
                    // limit(x, a, b): x held between the smaller and the larger of a and b
                    "limit" if n == 3 => {
                        let mut a = a;
                        let hi = a.remove(2);
                        let lo = a.remove(1);
                        let x = a.remove(0);
                        let lo2 = Node::F2(F2::Min, Box::new(lo.clone()), Box::new(hi.clone()));
                        let hi2 = Node::F2(F2::Max, Box::new(lo), Box::new(hi));
                        Ok(Node::F2(F2::Min, Box::new(Node::F2(F2::Max, Box::new(x), Box::new(lo2))), Box::new(hi2)))
                    }
                    "pwl" if n >= 3 && n % 2 == 1 => {
                        let mut a = a;
                        let x = a.remove(0);
                        let mut pts = Vec::with_capacity(a.len() / 2);
                        for c in a.chunks(2) {
                            match (num_of(&c[0]), num_of(&c[1])) {
                                (Some(px), Some(py)) => pts.push((px, py)),
                                _ => return Err("pwl() takes number points".into()),
                            }
                        }
                        if pts.windows(2).any(|w| !(w[0].0 < w[1].0)) {
                            return Err("the pwl() points must be in ascending x".into());
                        }
                        Ok(Node::Pwl(Box::new(x), pts))
                    }
                    _ => Err(format!("the function `{id}` with {n} argument{}", if n == 1 { "" } else { "s" })),
                }
            }
            t => Err(format!("`{t:?}` where an operand belongs")),
        }
    }
}

/// A number, or a negated one (`-1`).
fn num_of(n: &Node) -> Option<f64> {
    match n {
        Node::Num(x) => Some(*x),
        Node::F1(F1::Neg, a) => num_of(a).map(|x| -x),
        _ => None,
    }
}

/// Parse an expression of the grammar in the module text.
pub fn parse(s: &str) -> Result<Node, String> {
    let t = lex(s)?;
    if t.is_empty() {
        return Err("the expression is empty".into());
    }
    let mut p = P { t, k: 0, depth: 0 };
    let e = p.expr()?;
    if p.k != p.t.len() {
        return Err(format!("text after the end of the expression (`{:?}`)", p.t[p.k]));
    }
    Ok(e)
}

/// The compiled expression: the variables it reads (pins, then sense branches) and its stack program.
#[derive(Clone, Debug, Default)]
pub struct Prog {
    /// pin index of each voltage variable, in order of first use
    pub pins: Vec<usize>,
    /// sense branches used (variables after the pins: `pins.len() + k`)
    pub senses: usize,
    pub ops: Vec<Op>,
    pub uses_time: bool,
}

impl Prog {
    fn var_pin(&mut self, p: usize) -> usize {
        match self.pins.iter().position(|&x| x == p) {
            Some(k) => k,
            None => {
                self.pins.push(p);
                self.pins.len() - 1
            }
        }
    }
    fn emit(&mut self, n: &Node, senses: &mut Vec<usize>) {
        match n {
            Node::Num(x) => self.ops.push(Op::Num(*x)),
            Node::V(a, b) => {
                let k = self.var_pin(*a);
                self.ops.push(Op::Var(k));
                if let Some(b) = b {
                    let k = self.var_pin(*b);
                    self.ops.push(Op::Var(k));
                    self.ops.push(Op::F2(F2::Sub));
                }
            }
            Node::I(s) => {
                senses.push(*s);
                // placed after the pins once they are all known (fixed up in compile)
                self.ops.push(Op::Var(usize::MAX - *s));
            }
            Node::Time => {
                self.uses_time = true;
                self.ops.push(Op::Time)
            }
            Node::F1(f, a) => {
                self.emit(a, senses);
                self.ops.push(Op::F1(*f));
            }
            Node::F2(f, a, b) => {
                self.emit(a, senses);
                self.emit(b, senses);
                self.ops.push(Op::F2(*f));
            }
            Node::Cond(c, a, b) => {
                self.emit(c, senses);
                self.emit(a, senses);
                self.emit(b, senses);
                self.ops.push(Op::Cond);
            }
            Node::Pwl(x, pts) => {
                self.emit(x, senses);
                self.ops.push(Op::Pwl(pts.clone()));
            }
        }
    }
    /// Compile the expression of a source with `npins` pins (`ns` of the pairs at the end are sense branches).
    pub fn compile(src: &str, npins: usize, ns: usize) -> Result<Prog, String> {
        let n = parse(src)?;
        let mut p = Prog::default();
        let mut senses = vec![];
        p.emit(&n, &mut senses);
        let ctl_end = npins.checked_sub(2 * ns).ok_or("more sense branches than pins")?;
        if let Some(&k) = p.pins.iter().find(|&&k| k >= ctl_end) {
            return Err(format!("v({k}) refers past the control pins (the part has {npins} pins, {ns} sense branch{})", if ns == 1 { "" } else { "es" }));
        }
        if let Some(&s) = senses.iter().find(|&&s| s >= ns) {
            return Err(format!("i({s}) refers past the {ns} sense branch{}", if ns == 1 { "" } else { "es" }));
        }
        p.senses = ns;
        let np = p.pins.len();
        for op in p.ops.iter_mut() {
            if let Op::Var(k) = op {
                if *k > usize::MAX / 2 {
                    *k = np + (usize::MAX - *k);
                }
            }
        }
        if p.ops.len() > MAX_OPS {
            return Err(format!("{} operations ({MAX_OPS} are handled)", p.ops.len()));
        }
        if np + ns > MAX_VARS {
            return Err(format!("{} variables ({MAX_VARS} are handled)", np + ns));
        }
        Ok(p)
    }
    pub fn nvars(&self) -> usize {
        self.pins.len() + self.senses
    }
}

// ------------------------------------------------------------------------------------------------------ evaluation

/// The largest number the source gives out (in place of ngspice's overflow errors).
const BIG: f64 = 1e300;

fn fin(x: f64) -> f64 {
    if x.is_nan() {
        0.0
    } else {
        x.clamp(-BIG, BIG)
    }
}

/// ngspice's x^y (PTpower in lt compatibility, measured): a negative base takes an integer exponent only.
fn power(x: f64, y: f64) -> (f64, f64, f64) {
    if x > 0.0 {
        let v = x.cr_powf(y);
        return (v, y * x.cr_powf(y - 1.0), v * x.cr_ln());
    }
    if x == 0.0 {
        if y > 0.0 {
            // d/dx of x^y at 0: y x^(y-1): 0 for y > 1, y for y = 1, unbounded below (held at 0)
            return (0.0, if y == 1.0 { 1.0 } else { 0.0 }, 0.0);
        }
        // 0^0 = 1, 0^-y: 0 (ngspice pow(0, -1) = 0)
        return (if y == 0.0 { 1.0 } else { 0.0 }, 0.0, 0.0);
    }
    let r = y.round();
    // an exponent within 4.5e-11 of an integer counts as that integer (measured on the dll: (-2)^2.00000000004 = 4,
    // (-2)^2.00000000005 = 0, (-2)^4.00000000004 = 16, (-2)^4.00000000006 = 0)
    if (y - r).abs() <= 4.5e-11 {
        let n = r as i32;
        let v = x.cr_powi(n);
        return (v, r * x.cr_powi(n - 1), 0.0);
    }
    (0.0, 0.0, 0.0)
}

/// Round half to even (ngspice nint).
fn nint(x: f64) -> f64 {
    x.round_ties_even()
}

/// ngspice's division (PTdivide, measured): b moved 1e-32 away from 0.
fn div_den(b: f64) -> f64 {
    if b >= 0.0 {
        b + 1e-32
    } else {
        b - 1e-32
    }
}

/// The smallest divisor a division's slope is taken at: the value keeps ngspice's PTdivide (1/0 = 1e32), but a slope of
/// 1e32 on a node row next to the circuit's ohms cancels in double precision and reads as a singular matrix. A divisor
/// below a nanovolt is zero for the solve; the slopes are taken there (1e9 at most) and the next iterate has the real
/// divisor. (Vishay's voltage-driven NTC: G_G5 RP RN VALUE {V(RP,RN)/V(AOUT)}, AOUT = 0 at the first iterate.)
const DIV_SLOPE_FLOOR: f64 = 1e-9;

/// The largest slope at a divisor under the floor, `1 / DIV_SLOPE_FLOOR` (a little under 1e9 in f64): every row a zero
/// divisor touches stays next to the circuit's ohms (1e32, or -a/1e-18 for a nonzero numerator, do not).
const DIV_SLOPE_MAX: f64 = 1.0 / DIV_SLOPE_FLOOR;

fn div_slope_den(b: f64) -> f64 {
    if b.abs() < DIV_SLOPE_FLOOR {
        if b < 0.0 {
            -DIV_SLOPE_FLOOR
        } else {
            DIV_SLOPE_FLOOR
        }
    } else {
        b
    }
}

/// Evaluate `prog` at the variables `x` and time `t`: the value, and its gradient in `grad` (one entry per variable).
/// `stack` / `gs` are scratch (kept by the caller between calls).
pub fn eval(prog: &Prog, x: &[f64], t: f64, grad: &mut [f64], stack: &mut Vec<f64>, gs: &mut Vec<f64>) -> f64 {
    let nv = prog.nvars();
    stack.clear();
    gs.clear();
    for op in &prog.ops {
        match op {
            Op::Num(v) => {
                stack.push(*v);
                gs.extend(std::iter::repeat_n(0.0, nv));
            }
            Op::Var(k) => {
                stack.push(x[*k]);
                let base = gs.len();
                gs.extend(std::iter::repeat_n(0.0, nv));
                gs[base + *k] = 1.0;
            }
            Op::Time => {
                stack.push(t);
                gs.extend(std::iter::repeat_n(0.0, nv));
            }
            Op::F1(f) => {
                let k = stack.len() - 1;
                let a = stack[k];
                let (v, d) = f1(*f, a);
                stack[k] = v;
                let g = &mut gs[k * nv..(k + 1) * nv];
                for e in g.iter_mut() {
                    *e = fin(*e * d);
                }
            }
            Op::F2(f) => {
                let k = stack.len() - 2;
                let (a, b) = (stack[k], stack[k + 1]);
                let (v, da, db) = f2(*f, a, b);
                stack[k] = v;
                stack.pop();
                let (ga, gb) = gs[k * nv..(k + 2) * nv].split_at_mut(nv);
                for j in 0..nv {
                    ga[j] = fin(da * ga[j] + db * gb[j]);
                }
                gs.truncate((k + 1) * nv);
            }
            Op::Cond => {
                let k = stack.len() - 3;
                let c = stack[k];
                let pick = if c != 0.0 { k + 1 } else { k + 2 };
                stack[k] = stack[pick];
                stack.truncate(k + 1);
                gs.copy_within(pick * nv..(pick + 1) * nv, k * nv);
                gs.truncate((k + 1) * nv);
            }
            Op::Pwl(pts) => {
                let k = stack.len() - 1;
                let (v, d) = pwl(pts, stack[k]);
                stack[k] = v;
                for e in gs[k * nv..(k + 1) * nv].iter_mut() {
                    *e = fin(*e * d);
                }
            }
        }
    }
    grad.copy_from_slice(&gs[..nv]);
    fin(stack[0])
}

/// pwl(x, points): linear between the points, the end segments continued beyond them (ngspice B-source pwl).
fn pwl(p: &[(f64, f64)], x: f64) -> (f64, f64) {
    if p.len() == 1 {
        return (p[0].1, 0.0);
    }
    let n = p.len();
    let k = if x <= p[0].0 {
        0
    } else if x >= p[n - 1].0 {
        n - 2
    } else {
        // the segment [k, k+1] holding x
        let mut lo = 0;
        let mut hi = n - 1;
        while hi - lo > 1 {
            let m = (lo + hi) / 2;
            if p[m].0 <= x {
                lo = m;
            } else {
                hi = m;
            }
        }
        lo
    };
    let (x0, y0, x1, y1) = (p[k].0, p[k].1, p[k + 1].0, p[k + 1].1);
    let s = (y1 - y0) / (x1 - x0);
    (y0 + s * (x - x0), s)
}

fn f1(f: F1, a: f64) -> (f64, f64) {
    match f {
        F1::Neg => (-a, -1.0),
        F1::Not => ((a == 0.0) as i32 as f64, 0.0),
        F1::Abs => (a.abs(), if a > 0.0 { 1.0 } else if a < 0.0 { -1.0 } else { 0.0 }),
        F1::Sqrt => {
            if a > 0.0 {
                let s = a.sqrt();
                (s, 0.5 / s)
            } else {
                (0.0, 0.0)
            }
        }
        F1::Exp => {
            let v = a.min(700.0).cr_exp();
            (v, if a > 700.0 { 0.0 } else { v })
        }
        F1::Expl => {
            if a > 14.0 {
                let e14 = 14f64.cr_exp();
                (e14 * (1.0 + a - 14.0), e14)
            } else {
                let v = a.cr_exp();
                (v, v)
            }
        }
        F1::Ln => {
            if a > 0.0 {
                (a.cr_ln(), 1.0 / a)
            } else {
                (-1e99, 0.0)
            }
        }
        F1::Log10 => {
            if a > 0.0 {
                (a.cr_log10(), 1.0 / (a * std::f64::consts::LN_10))
            } else {
                (-1e99, 0.0)
            }
        }
        F1::Sin => (a.cr_sin(), a.cr_cos()),
        F1::Cos => (a.cr_cos(), -a.cr_sin()),
        F1::Tan => {
            let t = a.cr_tan();
            (t, 1.0 + t * t)
        }
        F1::Asin => {
            if a.abs() < 1.0 {
                (a.cr_asin(), 1.0 / (1.0 - a * a).sqrt())
            } else {
                (a.clamp(-1.0, 1.0).cr_asin(), 0.0)
            }
        }
        F1::Acos => {
            if a.abs() < 1.0 {
                (a.cr_acos(), -1.0 / (1.0 - a * a).sqrt())
            } else {
                (a.clamp(-1.0, 1.0).cr_acos(), 0.0)
            }
        }
        F1::Atan => (a.cr_atan(), 1.0 / (1.0 + a * a)),
        F1::Sinh => {
            let b = a.clamp(-700.0, 700.0);
            (b.cr_sinh(), b.cr_cosh())
        }
        F1::Cosh => {
            let b = a.clamp(-700.0, 700.0);
            (b.cr_cosh(), b.cr_sinh())
        }
        F1::Tanh => {
            let t = a.cr_tanh();
            (t, 1.0 - t * t)
        }
        F1::Asinh => (a.cr_asinh(), 1.0 / (a * a + 1.0).sqrt()),
        F1::Acosh => {
            if a > 1.0 {
                (a.cr_acosh(), 1.0 / (a * a - 1.0).sqrt())
            } else {
                (0.0, 0.0)
            }
        }
        F1::Atanh => {
            if a.abs() < 1.0 {
                (a.cr_atanh(), 1.0 / (1.0 - a * a))
            } else {
                (if a > 0.0 { BIG } else { -BIG }, 0.0)
            }
        }
        F1::Floor => (a.floor(), 0.0),
        F1::Ceil => (a.ceil(), 0.0),
        F1::Int => (a.trunc(), 0.0),
        F1::Nint => (nint(a), 0.0),
        F1::Sgn => (if a > 0.0 { 1.0 } else if a < 0.0 { -1.0 } else { 0.0 }, 0.0),
        F1::U => (if a > 0.0 { 1.0 } else if a < 0.0 { 0.0 } else { 0.5 }, 0.0),
        F1::Uramp => {
            if a > 0.0 {
                (a, 1.0)
            } else {
                (0.0, 0.0)
            }
        }
    }
}

fn f2(f: F2, a: f64, b: f64) -> (f64, f64, f64) {
    let bool_ = |c: bool| (c as i32 as f64, 0.0, 0.0);
    match f {
        F2::Add => (a + b, 1.0, 1.0),
        F2::Sub => (a - b, 1.0, -1.0),
        F2::Mul => (a * b, b, a),
        F2::Div => {
            let d = div_den(b);
            let q = a / d;
            let ds = div_slope_den(b);
            let db = -a / (ds * ds);
            // a divisor under the floor is zero for the solve: the value is ngspice's PTdivide, the slopes are taken at
            // the floor and kept within DIV_SLOPE_MAX (a nonzero numerator over a zero divisor gives -a/1e-18 unclamped)
            (q, 1.0 / ds, if b.abs() < DIV_SLOPE_FLOOR { db.clamp(-DIV_SLOPE_MAX, DIV_SLOPE_MAX) } else { db })
        }
        F2::Pow => power(a, b),
        F2::Min => {
            if a <= b {
                (a, 1.0, 0.0)
            } else {
                (b, 0.0, 1.0)
            }
        }
        F2::Max => {
            if a >= b {
                (a, 1.0, 0.0)
            } else {
                (b, 0.0, 1.0)
            }
        }
        F2::Lt => bool_(a < b),
        F2::Gt => bool_(a > b),
        F2::Le => bool_(a <= b),
        F2::Ge => bool_(a >= b),
        F2::Eq => bool_(a == b),
        F2::Ne => bool_(a != b),
        F2::And => bool_(a != 0.0 && b != 0.0),
        F2::Or => bool_(a != 0.0 || b != 0.0),
    }
}

// ------------------------------------------------------------------------------------------------------ device

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    V,
    I,
}

/// The `bsrc` part.
pub struct BSrc {
    out: Out,
    nets: Vec<usize>,
    prog: Prog,
    ns: usize,
    /// output branch (out = v)
    br: usize,
    /// sense branches
    sb: Vec<usize>,
    /// output handles: v: (a, br) (b, br) (br, a) (br, b); i: unused
    h_out: [usize; 4],
    /// per variable: v: (br, col); i: (a, col) (b, col)
    h_var: Vec<[usize; 2]>,
    h_sense: Vec<[usize; 4]>,
    xv: Vec<f64>,
    g: Vec<f64>,
    st: Vec<f64>,
    gs: Vec<f64>,
    /// time of the last load
    t_load: f64,
}

/// Number of sense branches of a part (`ns`).
pub fn senses_of(p: &Part) -> usize {
    p.num("ns", 0.0).round().clamp(0.0, 64.0) as usize
}

/// The output kind of a part: "v" or "i" (anything else is refused).
fn out_of(p: &Part) -> Option<Out> {
    match p.str("out").map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "v" => Some(Out::V),
        Some(s) if s == "i" => Some(Out::I),
        None => Some(Out::I),
        _ => None,
    }
}

impl BSrc {
    pub fn new(p: &Part) -> Result<BSrc, Diag> {
        let bad = |m: String| Diag::error(codes::E_PARAM, format!("{} (bsrc): {m}.", p.id), "Write expr in the grammar of DEVICES.md (bsrc), out = \"v\" or \"i\".").with_parts([p.id.clone()]);
        let out = out_of(p).ok_or_else(|| bad("out must be \"v\" or \"i\"".into()))?;
        let ns = senses_of(p);
        if p.nets.len() < 2 + 2 * ns {
            return Err(bad(format!("{} pins for the output and {ns} sense branches", p.nets.len())));
        }
        let src = p.str("expr").ok_or_else(|| bad("has no expr".into()))?;
        let prog = Prog::compile(src, p.nets.len(), ns).map_err(|m| bad(format!("the expression does not read: {m}")))?;
        let nv = prog.nvars();
        Ok(BSrc { out, nets: p.nets.clone(), prog, ns, br: 0, sb: vec![], h_out: [0; 4], h_var: vec![], h_sense: vec![], xv: vec![0.0; nv], g: vec![0.0; nv], st: vec![], gs: vec![], t_load: 0.0 })
    }
    fn sense_pins(&self, k: usize) -> (usize, usize) {
        let base = self.nets.len() - 2 * self.ns;
        (self.nets[base + 2 * k], self.nets[base + 2 * k + 1])
    }
    fn vars(&self, x: &[f64], out: &mut [f64]) {
        let np = self.prog.pins.len();
        for (k, &pin) in self.prog.pins.iter().enumerate() {
            out[k] = x[self.nets[pin]];
        }
        for k in 0..self.ns {
            out[np + k] = x[self.sb[k]];
        }
    }
    fn value(&mut self, x: &[f64], t: f64) -> f64 {
        let mut xv = std::mem::take(&mut self.xv);
        let mut g = std::mem::take(&mut self.g);
        self.vars(x, &mut xv);
        let f = eval(&self.prog, &xv, t, &mut g, &mut self.st, &mut self.gs);
        self.xv = xv;
        self.g = g;
        f
    }
}

impl Device for BSrc {
    fn setup(&mut self, s: &mut Setup) {
        let (a, b) = (self.nets[0], self.nets[1]);
        if self.out == Out::V {
            self.br = s.branch("output");
            self.h_out = [s.entry(a, self.br), s.entry(b, self.br), s.entry(self.br, a), s.entry(self.br, b)];
        }
        for k in 0..self.ns {
            let (c, d) = self.sense_pins(k);
            let bs = s.branch("sense");
            self.sb.push(bs);
            self.h_sense.push([s.entry(c, bs), s.entry(d, bs), s.entry(bs, c), s.entry(bs, d)]);
        }
        let np = self.prog.pins.len();
        for v in 0..self.prog.nvars() {
            let col = if v < np { self.nets[self.prog.pins[v]] } else { self.sb[v - np] };
            self.h_var.push(match self.out {
                Out::V => [s.entry(self.br, col), 0],
                Out::I => [s.entry(a, col), s.entry(b, col)],
            });
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.t_load = cx.t;
        let f = self.value(cx.x, cx.t);
        let c0 = f - self.g.iter().zip(&self.xv).map(|(a, b)| a * b).sum::<f64>();
        match self.out {
            Out::V => {
                cx.m[self.h_out[0]] += 1.0;
                cx.m[self.h_out[1]] -= 1.0;
                cx.m[self.h_out[2]] += 1.0;
                cx.m[self.h_out[3]] -= 1.0;
                cx.rhs[self.br] += c0;
                for (k, h) in self.h_var.iter().enumerate() {
                    cx.m[h[0]] -= self.g[k];
                }
            }
            Out::I => {
                let (a, b) = (self.nets[0], self.nets[1]);
                cx.rhs[a] -= c0;
                cx.rhs[b] += c0;
                for (k, h) in self.h_var.iter().enumerate() {
                    cx.m[h[0]] += self.g[k];
                    cx.m[h[1]] -= self.g[k];
                }
            }
        }
        for h in &self.h_sense {
            cx.m[h[0]] += 1.0;
            cx.m[h[1]] -= 1.0;
            cx.m[h[2]] += 1.0;
            cx.m[h[3]] -= 1.0;
        }
    }
    fn has_breakpoints(&self) -> bool {
        false
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let _ = st;
        let i = match self.out {
            Out::V => x[self.br],
            Out::I => {
                let mut xv = vec![0.0; self.prog.nvars()];
                let mut g = vec![0.0; self.prog.nvars()];
                self.vars(x, &mut xv);
                // the time of the solution is not passed here: a time-dependent source reports its value at the time of
                // its last load, the one the solution was solved at
                let (mut s, mut gs) = (vec![], vec![]);
                eval(&self.prog, &xv, self.t_load, &mut g, &mut s, &mut gs)
            }
        };
        out.iter_mut().for_each(|o| *o = 0.0);
        out[0] = i;
        out[1] = -i;
        let base = self.nets.len() - 2 * self.ns;
        for k in 0..self.ns {
            out[base + 2 * k] = x[self.sb[k]];
            out[base + 2 * k + 1] = -x[self.sb[k]];
        }
    }
}

/// Pin names of a `bsrc` with `n` pins and `ns` sense branches.
pub fn pin_names(p: &Part) -> Vec<String> {
    let n = p.pins.len().max(2);
    let ns = senses_of(p).min((n - 2) / 2);
    let mut v = vec!["+".to_string(), "-".to_string()];
    for k in 0..n - 2 - 2 * ns {
        v.push(format!("c{k}"));
    }
    for k in 0..ns {
        v.push(format!("s{k}+"));
        v.push(format!("s{k}-"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(s: &str) -> f64 {
        let p = Prog::compile(s, 2, 0).unwrap();
        let (mut st, mut gs) = (vec![], vec![]);
        eval(&p, &[], 0.0, &mut [], &mut st, &mut gs)
    }

    /// Every value of the table was printed by ngspice-47 (vendor dll, ngbehavior=ltpsa) for `b1 n1 0 v=<expr>`.
    #[test]
    fn numbers_and_precedence_are_ngspices() {
        for (e, want) in [
            ("-2^2", -4.0),
            ("2^-1", 0.5),
            ("(-8)^(1/3)", 0.0),
            ("(-2)^2", 4.0),
            ("(-2)^3", -8.0),
            ("(-2)^1.5", 0.0),
            ("2**3", 8.0),
            ("pow(-2,2)", 4.0),
            ("pow(0,-1)", 0.0),
            ("u(0)", 0.5),
            ("u(-1)", 0.0),
            ("uramp(-1)", 0.0),
            ("sgn(0)", 0.0),
            ("1>0?2:3", 2.0),
            ("2-1>0?5:6", 5.0),
            ("1/0", 1e32),
            ("-1/0", -1e32),
            ("0/0", 0.0),
            ("1/(-1e-40)", -1e32),
            ("1 && 0", 0.0),
            ("!2", 0.0),
            ("floor(-2.5)", -3.0),
            ("int(-2.7)", -2.0),
            ("nint(2.5)", 2.0),
            ("nint(3.5)", 4.0),
            ("nint(-2.5)", -2.0),
            ("2*-3^2", -18.0),
            ("-3^2*2", -18.0),
            ("1+2*3^2^0.5", 7.0),
            ("(1?2:3)+1", 3.0),
            ("1+(0?2:3)", 4.0),
            ("2>1==1", 1.0),
            ("limit(5,0,3)", 3.0),
            ("if(1,2,3)", 2.0),
            ("1--1", 2.0),
            ("ln(0)", -1e99),
            ("(-2)^2.00000000000001", 4.0),
            ("(-2)^2.00000000004", 4.0),
            ("(-2)^2.00000000005", 0.0),
            ("(-2)^4.00000000006", 0.0),
            ("(-2)^2.0000000001", 0.0),
            ("pwl(5, 0,0, 1,1, 2,3)", 9.0),
            // ngbehavior=ltpsa: exp(15) = 2.405209e6, exp(1000) = 1.186970e9
            ("expl(15)", 2.405209e6),
            ("expl(1000)", 1.186970e9),
            ("expl(14)", 1.202604e6),
        ] {
            let got = val(e);
            // ngspice prints 7 significant digits
            assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "{e}: {got} (ngspice {want})");
        }
        assert!((val("1/(-1e-30)") / -9.90099e29 - 1.0).abs() < 1e-6);
        assert!((val("tanh(1)") - 0.7615942).abs() < 1e-7);
    }

    #[test]
    fn derivatives_are_the_slopes() {
        // f(v0, v1) at a grid of points against central differences
        let exprs = [
            "exp(2*v(2,3))*v(3)",
            "uramp(v(2,3))^1.5/2133.33",
            "(1+tanh(20*(v(2,3)-1.56)))/2",
            "v(2)/v(3)",
            "max(v(2),v(3))-min(v(2),2*v(3))",
            "pwl(v(2), -1,0, 0,1, 2,5)",
            "ln(1+exp(3*v(2)))/sqrt(4+v(3)*v(3))",
            "atan(v(2,3)/0.7)*pow(abs(v(3)),1.2)",
            "v(2)>0.3 ? v(2)*v(2) : 3*v(3)",
            "expl(9*v(2))",
            "expl(30*v(3))*1e-6",
        ];
        for e in exprs {
            let p = Prog::compile(e, 4, 0).unwrap();
            for &(a, b) in &[(0.37, 1.21), (-0.8, 0.45), (1.9, -0.6), (0.05, 2.5)] {
                let (mut st, mut gs) = (vec![], vec![]);
                let mut g = vec![0.0; p.nvars()];
                let x: Vec<f64> = [a, b][..p.nvars()].to_vec();
                eval(&p, &x, 0.0, &mut g, &mut st, &mut gs);
                for k in 0..p.nvars() {
                    let h = 1e-6;
                    let (mut xp, mut xm) = (x.clone(), x.clone());
                    xp[k] += h;
                    xm[k] -= h;
                    let mut gg = vec![0.0; p.nvars()];
                    let fp = eval(&p, &xp, 0.0, &mut gg, &mut st, &mut gs);
                    let fm = eval(&p, &xm, 0.0, &mut gg, &mut st, &mut gs);
                    let d = (fp - fm) / (2.0 * h);
                    assert!((d - g[k]).abs() <= 1e-5 * d.abs().max(1.0), "{e} at {x:?}: d/dx{k} {} vs difference {d}", g[k]);
                }
            }
        }
    }

    /// A divisor at zero: the value stays ngspice's PTdivide (the `1/0` = 1e32 of the value table), the slopes are taken
    /// at the 1 nV floor and kept within 1e9, so the Jacobian stays finite. (Vishay's voltage-driven NTC:
    /// `G_G5 RP RN VALUE {V(RP,RN)/V(AOUT)}` with AOUT = 0 at the first iterate: the value is 0/1e-32 and the slopes 1e9
    /// and 0 instead of 1e32 on the RP and RN rows.) Away from the floor the slopes are the exact derivatives.
    #[test]
    fn a_zero_divisor_keeps_ngspices_value_and_a_bounded_slope() {
        let p = Prog::compile("v(2)/v(3)", 4, 0).unwrap();
        let at = |a: f64, b: f64| {
            let x = [a, b];
            let mut g = vec![0.0; p.nvars()];
            let (mut st, mut gs) = (vec![], vec![]);
            let v = eval(&p, &x, 0.0, &mut g, &mut st, &mut gs);
            (v, g)
        };
        let m = DIV_SLOPE_MAX;
        assert!(m <= 1e9, "{m}");
        // the first iterate of the NTC: both 0, so the value is 0/1e-32 and the slopes are 1e9 and 0
        assert_eq!(at(0.0, 0.0), (0.0, vec![m, 0.0]));
        // a nonzero numerator over a zero divisor: the value is ngspice's PTdivide and the slopes stay within 1e9
        assert_eq!(at(1.0, 0.0), (1.0 / 1e-32, vec![m, -m]));
        assert_eq!(at(-2.0, 0.0), (-2.0 / 1e-32, vec![m, m]));
        // a divisor just under the floor on the negative side takes the negative floor
        let (v, g) = at(0.5, -1e-10);
        assert!((v + 5e9).abs() <= 1e-6 * 5e9, "{v}");
        assert_eq!(g, vec![-m, -m]);
        // a divisor under the floor with a nonzero numerator does not get the 1e18 slope: the largest entry stays m
        let (v, g) = at(1.0, 1e-12);
        assert!((v - 1e12).abs() <= 1e-6 * 1e12, "{v}");
        assert_eq!(g, vec![m, -m]);
        // away from the floor: a/b with the exact derivatives 1/b and -a/b^2
        assert_eq!(at(1.0, 2.0), (0.5, vec![0.5, -0.25]));
        assert_eq!(at(3.0, -0.5), (-6.0, vec![-2.0, -12.0]));
    }

    #[test]
    fn bad_expressions_are_refused() {
        for e in ["", "v(9)", "foo(1)", "1 +", "2.5k", "i(0)", "max(1,2,3)", "pwl(v(2), 1,0, 0,1)"] {
            assert!(Prog::compile(e, 4, 0).is_err(), "{e}");
        }
        assert!(Prog::compile("i(0)*2", 4, 1).is_ok());
        assert!(Prog::compile("v(2)", 4, 1).is_err(), "v(2) is a sense pin");
    }
}
