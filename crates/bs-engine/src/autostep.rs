//! The transient's maximum step when a run gives none (no `maxStep` in the call or the file): chosen from the circuit.
//!
//! The same rule as the app's Auto maximum step (ui/src/panels/analysis/autoStep.ts), so `bspice tran`, the MCP
//! server, the agent tools and the app's Simulate give one answer for a file without a saved step. The old default,
//! the stop time / 1000, read the Colpitts example 1.1 % slow (986.5 kHz for 997.7 kHz) and the Wien bridge 0.7 %
//! slow. The step is the smallest of:
//!   - a period of a source (sine, square, pulse, function generator, a block's switching frequency) / 50; a narrow
//!     pulse uses twice its short part
//!   - a slow edge of a source (a pulse's or square's rise or fall when set, a PWL source's shortest ramp) / 5, when
//!     that asks for no more than 50 000 steps (a shorter edge is crossed corner to corner, as a sharp one)
//!   - the PWM frequency a microcontroller's or control block's code sets / 50
//!   - an RC time constant / 20, an LC period / 50 (parts sharing a net that moves), the L / R of a series pair / 20;
//!     a transformer's windings count as inductors
//!   - the stop time / 1000
//!
//! rounded down to 1, 1.5, 2, 2.5, 3, 4, 5, 6 or 8 of a decade. Time constants are guesses from neighbouring parts and
//! never ask for more than 50 000 steps; a source's own scale goes down to the stop time / 10 000 000.

use crate::math::CrMath as _;
use crate::circuit::{Circuit, Part};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub const PTS_PER_SOURCE_PERIOD: f64 = 50.0;
pub const PTS_PER_TIME_CONSTANT: f64 = 20.0;
pub const PTS_PER_LC_PERIOD: f64 = 50.0;
pub const PTS_PER_RUN: f64 = 1000.0;
pub const PTS_PER_EDGE: f64 = 5.0;
/// Points per period of an inductor's ring with the device capacitance on its node: the trapezoidal rule reads a ring
/// (2 pi / N)^2 / 12 slow, 0.5 % at 25 points (the ring of the inductive-load example: 1.2 % slow at 16 points).
pub const PTS_PER_RING: f64 = 25.0;
/// A ring the step budget resolves with fewer points than this is not chased (3 % slow at 10 points).
pub const MIN_PTS_PER_RING: f64 = 10.0;
pub const MAX_GUESSED_STEPS: f64 = 50_000.0;
pub const MAX_SOURCE_STEPS: f64 = 10_000_000.0;
/// The step the 0.3.8 app used when none was set; an ngspice run's Auto step is never coarser.
pub const STEP_038_APP: f64 = 1e-6;

/// What set the step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Source,
    Rc,
    Rl,
    Lc,
    Ring,
    Stop,
}

#[derive(Clone, Debug)]
pub struct AutoStep {
    /// The maximum step (s).
    pub value: f64,
    pub kind: Kind,
    /// The parts that set it (empty for the stop time).
    pub parts: Vec<String>,
    /// In words: "50 points per period of V2's 100 kHz source".
    pub reason: String,
}

/// A parameter as a plain number, as the app reads it (a JSON number, or text that is a whole number): NaN otherwise.
fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}
fn pos(x: f64) -> bool {
    x.is_finite() && x > 0.0
}
fn has(p: &Part, k: &str) -> bool {
    matches!(p.p.get(k), Some(v) if !v.is_null() && v.as_str() != Some(""))
}
fn value(p: &Part, k: &str, def: f64) -> f64 {
    let v = num(p.p.get(k));
    if pos(v) {
        v
    } else {
        def
    }
}
fn eng(v: f64, unit: &str) -> String {
    crate::diag::eng(v, unit)
}

/// The time scale a source or block drives the circuit at: (scale, narrow pulse), or None when it sets none.
pub fn source_scale(p: &Part) -> Option<(f64, bool)> {
    let default_freq = match p.kind.as_str() {
        "vsin" | "isin" => 50.0,
        "vsquare" | "vfunc" | "ifunc" => 1e3,
        "pwmgen" => 1e5,
        _ => f64::NAN,
    };
    let (period, mut short);
    if p.kind == "vpulse" {
        let per = num(p.p.get("period"));
        let w = num(p.p.get("width"));
        period = if pos(per) { per } else { 1e-5 };
        short = if pos(w) { w.min(period - w) } else { f64::NAN };
    } else {
        let mut f = num(p.p.get("freq"));
        if !pos(f) {
            f = num(p.p.get("fsw"));
        }
        if !pos(f) {
            f = default_freq;
        }
        if !pos(f) {
            return None;
        }
        period = 1.0 / f;
        short = f64::NAN;
        let duty = num(p.p.get("duty"));
        if matches!(p.kind.as_str(), "vsquare" | "vfunc" | "ifunc") && pos(duty) && duty < 1.0 {
            short = duty.min(1.0 - duty) * period;
        }
    }
    if pos(short) && short < period / 4.0 {
        return Some(((2.0 * short).max(period / 50.0), true));
    }
    Some((period, false))
}

/// The slow edges of a source: (seconds, words). A pulse's or square's rise and fall when set, a PWL's shortest ramp.
pub fn source_edges(p: &Part) -> Vec<(f64, &'static str)> {
    let mut out = vec![];
    let edges = |out: &mut Vec<(f64, &'static str)>| {
        for (k, w) in [("rise", "rising edge"), ("fall", "falling edge")] {
            let v = num(p.p.get(k));
            if has(p, k) && pos(v) {
                out.push((v, w));
            }
        }
    };
    let wave = match p.p.get("wave") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    };
    if p.kind == "vpulse" || p.kind == "vsquare" {
        edges(&mut out);
    } else if (p.kind == "vfunc" || p.kind == "ifunc") && (wave.is_empty() || wave.eq_ignore_ascii_case("square") || wave.eq_ignore_ascii_case("sq")) {
        edges(&mut out);
    } else if p.kind == "vpwl" {
        if let Some(a) = p.p.get("points").and_then(|v| v.as_array()) {
            let mut pts: Vec<(f64, f64)> = a
                .iter()
                .filter_map(|q| q.as_array())
                .map(|q| (num(q.first()), num(q.get(1))))
                .filter(|q| q.0.is_finite() && q.1.is_finite())
                .collect();
            pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut best = f64::INFINITY;
            for w in pts.windows(2) {
                let dt = w[1].0 - w[0].0;
                if dt > 0.0 && w[1].1 != w[0].1 && dt < best {
                    best = dt;
                }
            }
            if pos(best) {
                out.push((best, "shortest ramp"));
            }
        }
    }
    out
}

/// A frequency as code writes it: 25kHz, 1.5 MHz, 20000.0, 200e3 (NaN when it is no number).
pub fn code_freq(text: &str) -> f64 {
    let s: Vec<char> = text.trim().chars().collect();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let a = *i;
        while *i < s.len() && s[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > a
    };
    // [0-9]*\.?[0-9]+
    let start = i;
    let int = digits(&mut i);
    if i < s.len() && s[i] == '.' {
        i += 1;
        if !digits(&mut i) {
            return f64::NAN;
        }
    } else if !int {
        return f64::NAN;
    }
    // (e[+-]?[0-9]+)?
    if i < s.len() && (s[i] == 'e' || s[i] == 'E') {
        let mut j = i + 1;
        if j < s.len() && (s[j] == '+' || s[j] == '-') {
            j += 1;
        }
        let k = j;
        while j < s.len() && s[j].is_ascii_digit() {
            j += 1;
        }
        if j > k {
            i = j;
        }
    }
    let number: String = s[start..i].iter().collect();
    let skip_ws = |i: &mut usize| {
        while *i < s.len() && s[*i].is_whitespace() {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    let rest: String = s[i..].iter().collect();
    let low = rest.to_ascii_lowercase();
    let mult = if low.starts_with("meg") {
        i += 3;
        1e6
    } else if i < s.len() && matches!(s[i], 'G' | 'g' | 'M' | 'm' | 'K' | 'k') {
        let c = s[i];
        i += 1;
        match c {
            'k' | 'K' => 1e3,
            'M' => 1e6,
            'G' => 1e9,
            'm' => 1e-3,
            _ => 1.0,
        }
    } else {
        1.0
    };
    skip_ws(&mut i);
    if i + 2 <= s.len() && s[i].eq_ignore_ascii_case(&'h') && s[i + 1].eq_ignore_ascii_case(&'z') {
        i += 2;
    }
    if i != s.len() {
        return f64::NAN;
    }
    number.parse::<f64>().map(|x| x * mult).unwrap_or(f64::NAN)
}

/// The number token after `pwm` in code: `[0-9][0-9.eE+-]*\s*[a-zA-Z]*` starting at `i`, and where it ends.
fn freq_token(s: &[char], mut i: usize) -> Option<(String, usize)> {
    if i >= s.len() || !s[i].is_ascii_digit() {
        return None;
    }
    let a = i;
    i += 1;
    while i < s.len() && (s[i].is_ascii_digit() || matches!(s[i], '.' | 'e' | 'E' | '+' | '-')) {
        i += 1;
    }
    while i < s.len() && s[i].is_whitespace() {
        i += 1;
    }
    while i < s.len() && s[i].is_ascii_alphabetic() {
        i += 1;
    }
    Some((s[a..i].iter().collect(), i))
}

/// The PWM frequencies the code of a microcontroller (`pin X pwm 25kHz`, `pwm(X, 25kHz, d)`; `analogWrite` on its own
/// is 490 Hz) or a control block (`pwm(0, 20000.0, d)`, `timer_pwm(0, 100e3, d)`) sets, in Hz.
pub fn code_freqs(p: &Part) -> Vec<f64> {
    if p.kind != "mcu" && p.kind != "ctrl" {
        return vec![];
    }
    let code: String = p.p.get("code").and_then(|v| v.as_str()).unwrap_or("").split('\n').map(|l| l.find("//").map_or(l, |k| &l[..k])).collect::<Vec<_>>().join("\n");
    let s: Vec<char> = code.chars().collect();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let boundary = |i: usize| i == 0 || !word(s[i - 1]);
    let at = |i: usize, w: &str| w.chars().enumerate().all(|(k, c)| s.get(i + k) == Some(&c));
    let ws = |mut i: usize| {
        while i < s.len() && s[i].is_whitespace() {
            i += 1;
        }
        i
    };
    let mut out = vec![];
    // pwm 25kHz (a pin declaration)
    for i in 0..s.len() {
        if at(i, "pwm") && boundary(i) {
            let j = ws(i + 3);
            if j > i + 3 {
                if let Some((t, _)) = freq_token(&s, j) {
                    out.push(code_freq(&t));
                }
            }
        }
    }
    // pwm(ch, 25kHz, d) and timer_pwm(ch, 100e3, d)
    for i in 0..s.len() {
        let k = if at(i, "timer_pwm") && boundary(i) {
            i + 9
        } else if at(i, "pwm") && boundary(i) {
            i + 3
        } else {
            continue;
        };
        let mut j = ws(k);
        if s.get(j) != Some(&'(') {
            continue;
        }
        j = ws(j + 1);
        let a = j;
        while j < s.len() && !matches!(s[j], ',' | '(' | ')') {
            j += 1;
        }
        if j == a || s.get(j) != Some(&',') {
            continue;
        }
        j = ws(j + 1);
        if let Some((t, e)) = freq_token(&s, j) {
            let e = ws(e);
            if matches!(s.get(e), Some(',') | Some(')')) {
                out.push(code_freq(&t));
            }
        }
    }
    if p.kind == "mcu" && out.is_empty() {
        let has_aw = (0..s.len()).any(|i| at(i, "analogWrite") && boundary(i) && s.get(ws(i + 11)) == Some(&'('));
        if has_aw {
            out.push(490.0);
        }
    }
    out.into_iter().filter(|f| pos(*f)).collect()
}

/// The windings of a transformer (`xfmr`: p1, p2, s1, s2) as inductors: (inductance, nets); lp, and lp times ratio squared.
pub fn windings(q: &Part) -> Vec<(f64, [usize; 2])> {
    if q.kind != "xfmr" || q.nets.len() < 4 {
        return vec![];
    }
    let lp = num(q.p.get("lp"));
    let ratio = num(q.p.get("ratio"));
    let l = if pos(lp) { lp } else { 1e-3 };
    let k = if pos(ratio) { ratio } else { 1.0 };
    vec![(l, [q.nets[0], q.nets[1]]), (l * k * k, [q.nets[2], q.nets[3]])]
}

/// The capacitance a semiconductor puts on each of its pins (F), from its own parameters (docs/DEVICES.md): a diode's or
/// LED's cj0 on both pins; a MOSFET's cgd and cbd (and a VDMOS body diode's cjo) on the drain, cgs + cgd on the gate, cgs
/// and cbs on the source; a BJT's cjc (+ cjs) on the collector, cje + cjc on the base, cje on the emitter; an IGBT's and
/// a JFET's cgd / cgs like a MOSFET's. Zero-bias values: the most a junction has.
pub fn pin_caps(q: &Part) -> Vec<f64> {
    // a loss model is an ideal switch: its part's capacitances take no part in the run
    if crate::devices::loss::wants(q) {
        return vec![];
    }
    let c = |keys: &[&str]| {
        keys.iter().map(|k| num(q.p.get(*k))).filter(|v| pos(*v)).sum::<f64>()
    };
    let or = |a: f64, b: f64| if a != 0.0 { a } else { b };
    match q.kind.as_str() {
        "diode" | "led" => {
            let j = or(c(&["cj0"]), c(&["cjo"]));
            vec![j, j]
        }
        "nmos" | "pmos" => {
            let body = or(c(&["cj0"]), c(&["cjo"]));
            // the gate-drain curve of a level 1 to 3 part stands in for its `cgd`
            let level1 = !crate::devices::semi::is_vdmos(q) && !crate::devices::semi::bsim3::is_bsim3(q);
            let gd = if level1 && c(&["cgdmax"]) > 0.0 { "cgdmax" } else { "cgd" };
            vec![c(&[gd, "cbd"]) + body, c(&["cgs", gd]), c(&["cgs", "cbs"]) + body, 0.0]
        }
        "igbt" | "njf" | "pjf" => vec![c(&["cgd"]), c(&["cgs", "cgd"]), c(&["cgs"])],
        "npn" | "pnp" => vec![c(&["cjc", "cjs"]), c(&["cje", "cjc"]), c(&["cje"])],
        _ => vec![],
    }
}

/// Nets that never move: ground and the far side of DC supplies tied to it (through stacked supplies).
pub fn fixed_nets(c: &Circuit) -> HashSet<usize> {
    let mut fixed: HashSet<usize> = HashSet::from([0]);
    let mut grew = true;
    while grew {
        grew = false;
        for q in &c.parts {
            if !matches!(q.kind.as_str(), "vdc" | "battery") || q.nets.len() < 2 {
                continue;
            }
            let (a, b) = (q.nets[0], q.nets[1]);
            if fixed.contains(&a) && !fixed.contains(&b) {
                fixed.insert(b);
                grew = true;
            } else if fixed.contains(&b) && !fixed.contains(&a) {
                fixed.insert(a);
                grew = true;
            }
        }
    }
    fixed
}

/// Round down to 1, 1.5, 2, 2.5, 3, 4, 5, 6 or 8 times a power of ten (three significant digits).
pub fn nice_down(x: f64) -> f64 {
    if !pos(x) {
        return x;
    }
    let e = x.cr_log10().floor();
    let m = x / 10f64.cr_powf(e);
    const STEPS: [f64; 10] = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0];
    let mut k = 0;
    while k + 1 < STEPS.len() && STEPS[k + 1] <= m * (1.0 + 1e-9) {
        k += 1;
    }
    format!("{:.2e}", STEPS[k] * 10f64.cr_powf(e)).parse().unwrap_or(STEPS[k] * 10f64.cr_powf(e))
}

struct Cand {
    step: f64,
    kind: Kind,
    parts: Vec<String>,
    reason: String,
}

/// The Auto maximum step of `c` for a transient to `stop` seconds, or None for a stop time that is no time.
pub fn auto_max_step(c: &Circuit, stop: f64) -> Option<AutoStep> {
    auto_max_step_for(c, stop, false)
}

/// The Auto maximum step for a run that goes through ngspice (vendor models): only the source-derived limits (period,
/// edges, PWM) and the stop time count. ngspice picks its own internal steps, and a guessed RC limit (40 ns on the
/// LM5116 buck example) made a vendor model fail there that ran at 0.3.8's 1 us.
pub fn auto_max_step_ngspice(c: &Circuit, stop: f64) -> Option<AutoStep> {
    auto_max_step_for(c, stop, true)
}

fn auto_max_step_for(c: &Circuit, stop: f64, ngspice: bool) -> Option<AutoStep> {
    if !pos(stop) {
        return None;
    }
    // without a ground part net 0 is an ordinary net (the app shifts the nets so that no pin reads as ground)
    let fixed = if c.has_ground { fixed_nets(c) } else { HashSet::new() };
    let mut cands: Vec<Cand> = vec![];
    for q in &c.parts {
        if let Some((s, pulse)) = source_scale(q) {
            if !pos(s) {
                continue;
            }
            let what = if matches!(q.kind.as_str(), "vsin" | "isin" | "vpulse" | "vsquare" | "vfunc" | "ifunc") { "source" } else { "frequency" };
            let reason = if pulse {
                format!("50 points per {} of {}'s narrow pulse", eng(s, "s"), q.id)
            } else {
                format!("50 points per period of {}'s {} {what}", q.id, eng(1.0 / s, "Hz"))
            };
            cands.push(Cand { step: s / PTS_PER_SOURCE_PERIOD, kind: Kind::Source, parts: vec![q.id.clone()], reason });
        }
    }
    for q in &c.parts {
        for (e, what) in source_edges(q) {
            let step = e / PTS_PER_EDGE;
            if step < stop / MAX_GUESSED_STEPS {
                continue;
            }
            cands.push(Cand { step, kind: Kind::Source, parts: vec![q.id.clone()], reason: format!("5 points across the {} {what} of {}", eng(e, "s"), q.id) });
        }
    }
    for q in &c.parts {
        let fs = code_freqs(q);
        if fs.is_empty() {
            continue;
        }
        let f = fs.iter().cloned().fold(f64::MIN, f64::max);
        cands.push(Cand { step: 1.0 / f / PTS_PER_SOURCE_PERIOD, kind: Kind::Source, parts: vec![q.id.clone()], reason: format!("50 points per period of {}'s {} PWM", q.id, eng(f, "Hz")) });
    }
    // the parts on each net that moves, in the circuit's order
    let mut on_net: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, q) in c.parts.iter().enumerate() {
        let mut seen = HashSet::new();
        for &n in &q.nets {
            if fixed.contains(&n) || !seen.insert(n) {
                continue;
            }
            on_net.entry(n).or_default().push(i);
        }
    }
    let uniq = |q: &Part| {
        let mut v: Vec<usize> = vec![];
        for &n in &q.nets {
            if !v.contains(&n) {
                v.push(n);
            }
        }
        v
    };
    let neighbours = |qi: usize, kind: &str| {
        let q = &c.parts[qi];
        let mut out: Vec<usize> = vec![];
        for n in uniq(q) {
            for &o in on_net.get(&n).map(|v| v.as_slice()).unwrap_or(&[]) {
                if o != qi && c.parts[o].kind == kind && !out.iter().any(|&x| c.parts[x].id == c.parts[o].id) {
                    out.push(o);
                }
            }
        }
        out
    };
    for (ci, cp) in c.parts.iter().enumerate() {
        if cp.kind != "cap" || cp.nets.iter().all(|n| fixed.contains(n)) {
            continue;
        }
        let cap = value(cp, "c", 1e-6);
        for ri in neighbours(ci, "res") {
            let r = &c.parts[ri];
            let tau = value(r, "r", 1000.0) * cap;
            cands.push(Cand { step: tau / PTS_PER_TIME_CONSTANT, kind: Kind::Rc, parts: vec![cp.id.clone(), r.id.clone()], reason: format!("20 points per time constant of {} and {} ({})", cp.id, r.id, eng(tau, "s")) });
        }
        for li in neighbours(ci, "ind") {
            let l = &c.parts[li];
            let per = 2.0 * std::f64::consts::PI * (value(l, "l", 1e-3) * cap).sqrt();
            cands.push(Cand { step: per / PTS_PER_LC_PERIOD, kind: Kind::Lc, parts: vec![l.id.clone(), cp.id.clone()], reason: format!("50 points per period of {} with {} ({})", l.id, cp.id, eng(1.0 / per, "Hz")) });
        }
        // a transformer's winding is an inductor too
        for x in &c.parts {
            for (wl, wn) in windings(x) {
                if !wn.iter().any(|n| !fixed.contains(n) && cp.nets.contains(n)) {
                    continue;
                }
                let per = 2.0 * std::f64::consts::PI * (wl * cap).sqrt();
                cands.push(Cand { step: per / PTS_PER_LC_PERIOD, kind: Kind::Lc, parts: vec![x.id.clone(), cp.id.clone()], reason: format!("50 points per period of {} with {} ({})", x.id, cp.id, eng(1.0 / per, "Hz")) });
            }
        }
    }
    // L / R only for a resistor in series with the inductor (a net with just the two)
    for (li, l) in c.parts.iter().enumerate() {
        if l.kind != "ind" || l.nets.iter().all(|n| fixed.contains(n)) {
            continue;
        }
        let ind = value(l, "l", 1e-3);
        for n in uniq(l) {
            let on = on_net.get(&n).map(|v| v.as_slice()).unwrap_or(&[]);
            let r = if on.len() == 2 { on.iter().copied().find(|&o| o != li && c.parts[o].kind == "res") } else { None };
            let Some(ri) = r else { continue };
            let r = &c.parts[ri];
            let tau = ind / value(r, "r", 1000.0);
            cands.push(Cand { step: tau / PTS_PER_TIME_CONSTANT, kind: Kind::Rl, parts: vec![l.id.clone(), r.id.clone()], reason: format!("20 points per time constant of {} and {} ({})", l.id, r.id, eng(tau, "s")) });
        }
    }
    for (xi, x) in c.parts.iter().enumerate() {
        for (wl, wn) in windings(x) {
            let mut seen = vec![];
            for n in wn {
                if seen.contains(&n) || fixed.contains(&n) {
                    continue;
                }
                seen.push(n);
                let on = on_net.get(&n).map(|v| v.as_slice()).unwrap_or(&[]);
                let r = if on.len() == 2 { on.iter().copied().find(|&o| o != xi && c.parts[o].kind == "res") } else { None };
                let Some(ri) = r else { continue };
                let r = &c.parts[ri];
                let tau = wl / value(r, "r", 1000.0);
                cands.push(Cand { step: tau / PTS_PER_TIME_CONSTANT, kind: Kind::Rl, parts: vec![x.id.clone(), r.id.clone()], reason: format!("20 points per time constant of {} and {} ({})", x.id, r.id, eng(tau, "s")) });
            }
        }
    }
    // the ring of an inductor with the capacitance of the semiconductors on its node, or on the far side of a resistor in
    // series with it: a switch that turns off leaves that node ringing at 1 / (2 pi sqrt(L C)) (two 100 mH relay coils
    // with a MOSFET's 150 pF cgd ring at 41.1 kHz; at the stop time / 1000 = 20 us it read 38.7 kHz)
    let mut coils: Vec<(usize, f64, f64, Vec<usize>)> = vec![];
    for (qi, q) in c.parts.iter().enumerate() {
        if q.kind == "ind" && q.nets.len() >= 2 {
            let dcr = num(q.p.get("dcr"));
            coils.push((qi, value(q, "l", 1e-3), if pos(dcr) { dcr } else { 0.0 }, q.nets[..2].to_vec()));
        }
        for (wl, wn) in windings(q) {
            coils.push((qi, wl, 0.0, wn.to_vec()));
        }
    }
    for (li, ind, dcr, nets) in coils {
        let mut seen = vec![];
        for n in nets {
            if seen.contains(&n) || fixed.contains(&n) {
                continue;
            }
            seen.push(n);
            let mut nodes: Vec<(usize, f64)> = vec![(n, 0.0)];
            let on = on_net.get(&n).map(|v| v.as_slice()).unwrap_or(&[]);
            let r = if on.len() == 2 { on.iter().copied().find(|&o| o != li && c.parts[o].kind == "res") } else { None };
            if let Some(ri) = r {
                if let Some(&far) = c.parts[ri].nets.iter().find(|&&m| m != n) {
                    if !fixed.contains(&far) {
                        nodes.push((far, value(&c.parts[ri], "r", 1000.0)));
                    }
                }
            }
            for (net, rs) in nodes {
                let (mut c_dev, mut c_all) = (0.0, 0.0);
                let mut who: Vec<String> = vec![];
                for &qi in on_net.get(&net).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if qi == li {
                        continue;
                    }
                    let q = &c.parts[qi];
                    if q.kind == "cap" {
                        if q.nets.contains(&net) && !q.nets.iter().all(|&m| m == net) {
                            c_all += value(q, "c", 1e-6);
                        }
                        continue;
                    }
                    let pc = pin_caps(q);
                    let cq: f64 = q.nets.iter().enumerate().filter(|(_, &m)| m == net).map(|(k, _)| pc.get(k).copied().unwrap_or(0.0)).sum();
                    if cq > 0.0 {
                        c_dev += cq;
                        who.push(q.id.clone());
                    }
                }
                if !(c_dev > 0.0) {
                    continue;
                }
                let cap = c_dev + c_all;
                let per = 2.0 * std::f64::consts::PI * (ind * cap).sqrt();
                // a series resistance (with the coil's own dcr) above 2 sqrt(L / C) damps the node: no ring
                if rs + dcr >= 2.0 * (ind / cap).sqrt() {
                    continue;
                }
                // a ring the step budget cannot resolve with MIN_PTS_PER_RING points is left alone, like a sharp edge: a
                // step that still misses it costs time and reads it no better (a 318 kHz motor ring over 60 ms, 50 000
                // steps of 1.2 us: 7.9x the run time, the same result)
                if per / MIN_PTS_PER_RING < stop / MAX_GUESSED_STEPS {
                    continue;
                }
                let lid = c.parts[li].id.clone();
                let reason = format!("25 points per period of the ring of {lid} with the capacitance of {} ({})", who.join(", "), eng(1.0 / per, "Hz"));
                let mut ps = vec![lid];
                ps.extend(who);
                cands.push(Cand { step: per / PTS_PER_RING, kind: Kind::Ring, parts: ps, reason });
            }
        }
    }
    // an ngspice run's Auto step is never coarser than the 0.3.8 app's 1 us: a coarser maximum step made ngspice
    // slower on a vendor-model boost converter (UC3843: 29.2 s at 10 us, 24.4 s at 1 us)
    let cap038 = ngspice && stop / PTS_PER_RUN > STEP_038_APP;
    let reason = if cap038 {
        format!("{}, the step 0.3.8 used: no source in the circuit asks for a finer one, and ngspice takes smaller steps where the vendor models need them", eng(STEP_038_APP, "s"))
    } else if ngspice {
        "1000 points over the stop time: no source in the circuit is faster, and ngspice takes smaller steps where the vendor models need them".into()
    } else {
        "1000 points over the stop time: no source or time constant in the circuit is faster".into()
    };
    let mut best = Cand { step: if cap038 { STEP_038_APP } else { stop / PTS_PER_RUN }, kind: Kind::Stop, parts: vec![], reason };
    let mut limited = false;
    for cd in cands {
        if ngspice && cd.kind != Kind::Source {
            continue;
        }
        let floor = if cd.kind == Kind::Source { stop / MAX_SOURCE_STEPS } else { stop / MAX_GUESSED_STEPS };
        let s = cd.step.max(floor);
        if s < best.step * (1.0 + 1e-9) && (s < best.step * (1.0 - 1e-9) || best.kind == Kind::Stop) {
            limited = s > cd.step;
            best = Cand { step: s, ..cd };
        }
    }
    let mut reason = best.reason;
    if limited {
        reason.push_str(&format!(", limited to {} steps over the stop time", if best.kind == Kind::Source { "10,000,000" } else { "50,000" }));
    }
    Some(AutoStep { value: nice_down(best.step), kind: best.kind, parts: best.parts, reason })
}

/// The maximum step a transient to `stop` uses when neither the call nor the file gives one.
pub fn default_max_step(c: &Circuit, stop: f64) -> f64 {
    auto_max_step(c, stop).map(|a| a.value).filter(|v| pos(*v)).unwrap_or(stop / PTS_PER_RUN)
}

/// The same for a run in ngspice (vendor models): source limits and the stop time only.
pub fn default_max_step_ngspice(c: &Circuit, stop: f64) -> f64 {
    auto_max_step_ngspice(c, stop).map(|a| a.value).filter(|v| pos(*v)).unwrap_or(stop / PTS_PER_RUN)
}

/// The step BetterSPICE 0.3.8 used when none was given (the app's 1 us, or the stop time / 1000 when that is longer):
/// an Auto run that fails in ngspice runs once more at it.
pub fn step_038(stop: f64) -> f64 {
    STEP_038_APP.max(stop / PTS_PER_RUN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circuit(parts: &str, stop: f64) -> Circuit {
        let j = format!(r#"{{"bsc":1,"name":"t","sim":{{"simulate":{{"stop":{stop}}}}},"parts":[{parts}],"wires":[],"labels":[],"probes":[]}}"#);
        crate::parse(&j).unwrap()
    }

    #[test]
    fn nothing_sets_a_time_then_the_stop_time() {
        let c = circuit(r#"{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}"#, 0.2);
        let a = auto_max_step(&c, 0.2).unwrap();
        assert_eq!(a.kind, Kind::Stop);
        assert_eq!(a.value, 2e-4);
        assert!(auto_max_step(&c, 0.0).is_none());
        assert_eq!(default_max_step(&c, 0.2), 2e-4);
    }

    #[test]
    fn a_source_and_an_rc() {
        // 100 kHz square: 200 ns
        let c = circuit(r#"{"id":"V2","type":"vsquare","pins":[[0,0],[0,4]],"p":{"freq":100000}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}"#, 0.025);
        let a = auto_max_step(&c, 0.025).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Source, 2e-7));
        assert!(a.reason.contains("V2"), "{}", a.reason);
        // 10 k into 100 nF from a sine: tau 1 ms / 20 = 50 us (the 50 Hz sine asks 400 us)
        let c = circuit(r#"{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":1}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R","type":"res","pins":[[0,0],[8,0]],"p":{"r":10000}},{"id":"C1","type":"cap","pins":[[8,0],[8,4]],"p":{"c":1e-7}},{"id":"G2","type":"gnd","pins":[[8,4]]}"#, 0.2);
        let a = auto_max_step(&c, 0.2).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Rc, 5e-5));
    }

    #[test]
    fn a_slow_edge_and_a_sharp_one() {
        // a 1 ms rise in a 2 s run: 200 us; the same pulse with 1 ns edges is left to its breakpoints (stop / 1000)
        let slow = r#"{"id":"V1","type":"vpulse","pins":[[0,0],[0,4]],"p":{"v1":0,"v2":3.3,"width":0.5,"period":1,"rise":0.001,"fall":0.001}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}}"#;
        let a = auto_max_step(&circuit(slow, 2.0), 2.0).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Source, 2e-4));
        let sharp = slow.replace("\"rise\":0.001,\"fall\":0.001", "\"rise\":1e-9,\"fall\":1e-9");
        assert_eq!(auto_max_step(&circuit(&sharp, 2.0), 2.0).unwrap().kind, Kind::Stop);
    }

    #[test]
    fn code_frequencies() {
        for (t, f) in [("25kHz", 25e3), ("5 kHz", 5e3), ("20000.0", 2e4), ("200e3", 2e5), ("1MHz", 1e6), ("1meg", 1e6)] {
            assert!((code_freq(t) - f).abs() <= f * 1e-12, "{t}");
        }
        assert!(code_freq("x").is_nan());
        let mut p = Part { id: "U1".into(), kind: "mcu".into(), variant: None, pins: vec![], nets: vec![], p: Default::default() };
        let mut set = |code: &str| {
            p.p.insert("code".into(), Value::String(code.into()));
            code_freqs(&p)
        };
        assert_eq!(set("pin TACH = PA0 analog 12bit\npin GATE = PA8 pwm 5kHz\nevery(1ms) { duty(GATE, 0.5) }"), vec![5e3]);
        assert_eq!(set("setup() { pwm(FAN, 25kHz, 0.4) }"), vec![25e3]);
        assert_eq!(set("loop() { analogWrite(LED, 128) }"), vec![490.0]);
        assert_eq!(set("// pwm 99kHz is in a comment\nloop() { }"), Vec::<f64>::new());
        p.kind = "ctrl".into();
        p.p.insert("code".into(), Value::String("fn step(s, t, ain) { pwm(0, 20000.0, d); timer_pwm(1, 100e3, 0.5); }".into()));
        assert_eq!(code_freqs(&p), vec![2e4, 1e5]);
    }

    #[test]
    fn a_transformer_winding_is_an_inductor() {
        // the Joule thief: 1 mH winding in series with the 1 k base resistor, L / R = 1 us, 50 ns
        let c = circuit(r#"{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1.2}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"T1","type":"xfmr","pins":[[0,0],[4,0],[0,8],[4,8]],"p":{"lp":0.001,"ratio":1,"k":0.98}},{"id":"R1","type":"res","pins":[[4,8],[8,8]],"p":{"r":1000}},{"id":"Q1","type":"npn","pins":[[4,0],[8,8],[0,4]]}"#, 0.002);
        let a = auto_max_step(&c, 0.002).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Rl, 5e-8), "{}", a.reason);
        assert!(a.reason.contains("T1 and R1"), "{}", a.reason);
    }

    #[test]
    fn an_ngspice_run_uses_only_source_limits() {
        // a 10 k / 10 pF time constant (5 ns, limited to 40 ns) under a 100 kHz sine: the built-in engine takes 40 ns, an
        // ngspice run the sine's 200 ns
        let c = circuit(r#"{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":1,"freq":100000}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R","type":"res","pins":[[0,0],[8,0]],"p":{"r":10000}},{"id":"C1","type":"cap","pins":[[8,0],[8,4]],"p":{"c":1e-11}},{"id":"G2","type":"gnd","pins":[[8,4]]}"#, 0.002);
        assert_eq!(auto_max_step(&c, 0.002).unwrap().value, 4e-8);
        let a = auto_max_step_ngspice(&c, 0.002).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Source, 2e-7));
        assert_eq!(default_max_step_ngspice(&c, 0.002), 2e-7);
        // nothing but time constants: the stop time / 1000
        let c = circuit(r#"{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"G","type":"gnd","pins":[[0,4]]},{"id":"R","type":"res","pins":[[0,0],[8,0]],"p":{"r":10000}},{"id":"C1","type":"cap","pins":[[8,0],[8,4]],"p":{"c":1e-9}},{"id":"G2","type":"gnd","pins":[[8,4]]}"#, 0.002);
        assert_eq!(auto_max_step_ngspice(&c, 0.002).unwrap().kind, Kind::Stop);
        // a long run: never coarser than the 0.3.8 app's 1 us (stop / 1000 would be 2 ms)
        let a = auto_max_step_ngspice(&c, 2.0).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Stop, 1e-6));
        assert!(a.reason.contains("0.3.8"), "{}", a.reason);
        assert_eq!((step_038(0.002), step_038(2.0)), (2e-6, 2e-3));
        assert_eq!(step_038(1e-4), 1e-6);
    }

    #[test]
    fn device_capacitance_per_pin() {
        let mk = |kind: &str, p: &str| {
            let c = circuit(&format!(r#"{{"id":"X","type":"{kind}","pins":[[0,0],[0,4],[4,4]],"p":{p}}}"#), 1.0);
            pin_caps(&c.parts[0])
        };
        assert_eq!(mk("diode", r#"{"cj0":4e-12}"#)[..2], [4e-12, 4e-12]);
        assert_eq!(mk("diode", r#"{"cjo":"5e-12"}"#)[..2], [5e-12, 5e-12]);
        let m = mk("nmos", r#"{"cgs":1.5e-9,"cgd":1.5e-10}"#);
        assert!((m[0] - 1.5e-10).abs() < 1e-22 && (m[1] - 1.65e-9).abs() < 1e-21 && (m[2] - 1.5e-9).abs() < 1e-21, "{m:?}");
        let q = mk("npn", r#"{"cjc":2e-12,"cje":5e-12}"#);
        assert!((q[0] - 2e-12).abs() < 1e-24 && (q[1] - 7e-12).abs() < 1e-24 && (q[2] - 5e-12).abs() < 1e-24, "{q:?}");
    }

    /// examples/power-and-drives/inductive-load-flyback without its saved step: a 100 mH coil, 100 R, a MOSFET with cgd
    /// 150 pF. At the stop time / 1000 = 20 us the drain ring read 38.7 kHz; converged 41.08 kHz.
    const COIL: &str = r#"{"id":"VCC","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":12}},{"id":"G","type":"gnd","pins":[[0,4]]},
        {"id":"L2","type":"ind","pins":[[0,0],[4,0]],"p":{"l":0.1}},{"id":"R2","type":"res","pins":[[4,0],[8,0]],"p":{"r":100}},
        {"id":"M2","type":"nmos","pins":[[8,0],[12,4],[0,4]],"p":{"vto":1.5,"kp":11.4,"cgs":1.5e-9,"cgd":1.5e-10}},
        {"id":"VG","type":"vpulse","pins":[[12,4],[0,4]],"p":{"v1":0,"v2":5,"delay":0.001,"width":0.005,"period":0.01,"rise":1e-6,"fall":1e-6}}"#;

    #[test]
    fn an_inductor_rings_with_the_device_capacitance() {
        let a = auto_max_step(&circuit(COIL, 0.02), 0.02).unwrap();
        assert_eq!((a.kind, a.value), (Kind::Ring, 8e-7), "{}", a.reason);
        assert_eq!(a.parts, vec!["L2".to_string(), "M2".to_string()]);
        assert!(a.reason.starts_with("25 points per period of the ring of L2 with the capacitance of M2 (41"), "{}", a.reason);
        // no device capacitance: the stop time / 1000
        let bare = COIL.replace(r#","cgs":1.5e-9,"cgd":1.5e-10"#, "");
        assert_eq!(auto_max_step(&circuit(&bare, 0.02), 0.02).unwrap().kind, Kind::Stop);
        // 100 k in series is above 2 sqrt(L / C) = 51.6 k: overdamped, no ring
        let damped = COIL.replace(r#""r":100}"#, r#""r":100000}"#);
        assert_ne!(auto_max_step(&circuit(&damped, 0.02), 0.02).unwrap().kind, Kind::Ring);
        // the coil's own dcr counts in series
        let lossy = COIL.replace(r#""l":0.1}"#, r#""l":0.1,"dcr":100000}"#);
        assert_ne!(auto_max_step(&circuit(&lossy, 0.02), 0.02).unwrap().kind, Kind::Ring);
        // an ngspice run takes source limits only
        assert_ne!(auto_max_step_ngspice(&circuit(COIL, 0.02), 0.02).unwrap().kind, Kind::Ring);
    }

    #[test]
    fn a_ring_the_budget_cannot_resolve_is_left_alone() {
        // a 10 uH motor winding with 25 nF of MOSFET capacitance (318 kHz) over 60 ms: 50 000 steps give it 2.6 points
        let motor = r#"{"id":"VCC","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":12}},{"id":"G","type":"gnd","pins":[[0,4]]},
            {"id":"M1","type":"nmos","pins":[[4,0],[8,4],[0,4]],"p":{"cgd":2.5e-8}},{"id":"LM","type":"ind","pins":[[4,0],[0,0]],"p":{"l":1e-5}},
            {"id":"VG","type":"vpulse","pins":[[8,4],[0,4]],"p":{"width":0.01,"period":0.02}}"#;
        assert_ne!(auto_max_step(&circuit(motor, 0.06), 0.06).unwrap().kind, Kind::Ring);
        // a run short enough for 10 points per ring: resolved, limited to 50 000 steps
        let per = 2.0 * std::f64::consts::PI * (1e-5f64 * 2.5e-8).sqrt();
        let stop = per / MIN_PTS_PER_RING * MAX_GUESSED_STEPS * 0.99;
        let short = motor.replace(r#""width":0.01,"period":0.02"#, &format!(r#""width":{},"period":{}"#, stop / 4.0, stop / 2.0));
        let b = auto_max_step(&circuit(&short, stop), stop).unwrap();
        assert_eq!(b.kind, Kind::Ring, "{}", b.reason);
        assert!(b.reason.contains("limited to 50,000 steps"), "{}", b.reason);
    }

    /// The Auto step of every example, for the comparison with the app's rule (ui/src/panels/analysis/autoStep.ts):
    /// `BSPICE_AUTOSTEP_DUMP=<out.json> cargo test -p bs-engine --lib autostep::tests::dump_examples -- --ignored`.
    #[test]
    #[ignore]
    fn dump_examples() {
        let Ok(out) = std::env::var("BSPICE_AUTOSTEP_DUMP") else { return };
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut files = vec![];
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p.is_dir() {
                    if !name.starts_with('_') {
                        stack.push(p);
                    }
                } else if name.ends_with(".bsc") {
                    files.push(p);
                }
            }
        }
        let mut rows = serde_json::Map::new();
        for f in files {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            let Ok(c) = crate::load(&text) else { continue };
            let stop = c.file.sim.simulate.as_ref().and_then(|s| s.stop).unwrap_or(0.2);
            if let Some(a) = auto_max_step(&c, stop) {
                rows.insert(rel, serde_json::json!({ "auto": a.value, "kind": format!("{:?}", a.kind), "reason": a.reason }));
            }
        }
        std::fs::write(out, serde_json::to_string_pretty(&rows).unwrap()).unwrap();
    }

    #[test]
    fn nice_numbers() {
        assert_eq!(nice_down(9.4e-6), 8e-6);
        assert_eq!(nice_down(2e-5), 2e-5);
        assert_eq!(nice_down(1.99e-7), 1.5e-7);
        assert_eq!(nice_down(3.3e-9), 3e-9);
        assert_eq!(nice_down(1.0), 1.0);
    }
}
